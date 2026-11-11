//! LanceDB contains only live records. SQLite is the crash-safe source for replay.
use arrow_array::{
    types::Float32Type, FixedSizeListArray, Float32Array, Int64Array, RecordBatch, RecordBatchIterator, StringArray,
};
use arrow_schema::{DataType, Field, Schema};
use futures_util::TryStreamExt;
use lancedb::{
    query::{ExecutableQuery, QueryBase},
    DistanceType, Table,
};
use std::{path::Path, sync::Arc};

use super::types::{Record, SearchHit, VectorConfig};
use crate::error::{AppError, AppResult};

pub struct LocalStore {
    table: Table,
    schema: Arc<Schema>,
}

fn error(e: impl std::fmt::Display) -> AppError {
    AppError::Database(crate::security::redact::redact(&format!("local vector store: {e}")))
}

fn schema(dimension: u32) -> Arc<Schema> {
    Arc::new(Schema::new_with_metadata(
        vec![
            Field::new("id", DataType::Utf8, false),
            Field::new(
                "vector",
                DataType::FixedSizeList(Arc::new(Field::new("item", DataType::Float32, true)), dimension as i32),
                false,
            ),
            Field::new("text", DataType::Utf8, false),
            Field::new("source", DataType::Utf8, false),
            Field::new("updated_at_ms", DataType::Int64, false),
        ],
        [("distance".into(), "cosine".into())].into(),
    ))
}

impl LocalStore {
    pub async fn open(path: &Path, config: &VectorConfig) -> AppResult<Self> {
        let path = path.to_str().ok_or_else(|| AppError::InvalidInput("vector store path must be Unicode".into()))?;
        let connection = lancedb::connect(path).execute().await.map_err(error)?;
        let expected = schema(config.dimension);
        let table = match connection.open_table("embeddings").execute().await {
            Ok(table) => table,
            Err(lancedb::Error::TableNotFound { .. }) => {
                connection.create_empty_table("embeddings", expected.clone()).execute().await.map_err(error)?
            }
            Err(e) => return Err(error(e)),
        };
        if table.schema().await.map_err(error)?.as_ref() != expected.as_ref() {
            return Err(AppError::Database(
                "LanceDB schema or distance does not match the configured vector store".into(),
            ));
        }
        Ok(Self { table, schema: expected })
    }

    /// Called at session startup after all canonical records have been marked dirty.
    pub async fn clear_projection(&self) -> AppResult<()> {
        self.table.delete("true").await.map_err(error)?;
        Ok(())
    }

    pub async fn apply(&self, records: &[Record]) -> AppResult<()> {
        for r in records.iter().filter(|r| r.deleted) {
            // IDs have already been canonicalized to UUIDs; no user SQL expressions.
            self.table.delete(&format!("id = '{}'", r.id)).await.map_err(error)?;
        }
        let live: Vec<_> = records.iter().filter(|r| !r.deleted).collect();
        if live.is_empty() {
            return Ok(());
        }
        let batch = RecordBatch::try_new(
            self.schema.clone(),
            vec![
                Arc::new(StringArray::from(live.iter().map(|r| r.id.as_str()).collect::<Vec<_>>())),
                Arc::new(FixedSizeListArray::from_iter_primitive::<Float32Type, _, _>(
                    live.iter().map(|r| Some(r.vector.iter().copied().map(Some).collect::<Vec<_>>())),
                    live[0].vector.len() as i32,
                )),
                Arc::new(StringArray::from(live.iter().map(|r| r.text.as_str()).collect::<Vec<_>>())),
                Arc::new(StringArray::from(live.iter().map(|r| r.source.as_str()).collect::<Vec<_>>())),
                Arc::new(Int64Array::from(live.iter().map(|r| r.updated_at_ms).collect::<Vec<_>>())),
            ],
        )
        .map_err(error)?;
        let data = RecordBatchIterator::new(vec![Ok(batch)], self.schema.clone());
        let mut merge = self.table.merge_insert(&["id"]);
        merge.when_matched_update_all(None).when_not_matched_insert_all();
        merge.execute(Box::new(data)).await.map_err(error)?;
        Ok(())
    }

    pub async fn search(&self, vector: &[f32], limit: u32) -> AppResult<Vec<SearchHit>> {
        self.search_filtered(vector, limit, None).await
    }

    async fn search_filtered(
        &self,
        vector: &[f32],
        limit: u32,
        predicate: Option<String>,
    ) -> AppResult<Vec<SearchHit>> {
        let query = self.table.query();
        // Lance's default is prefilter=true. Never call postfilter here: membership must
        // be enforced before nearest-neighbor selection, including when limit is one.
        let query = match predicate {
            Some(predicate) => query.only_if(predicate),
            None => query,
        };
        let batches = query
            .nearest_to(vector)
            .map_err(error)?
            .distance_type(DistanceType::Cosine)
            .limit(limit as usize)
            .execute()
            .await
            .map_err(error)?
            .try_collect::<Vec<_>>()
            .await
            .map_err(error)?;
        let mut hits = Vec::new();
        for batch in batches {
            let strings = |name: &str| -> AppResult<&StringArray> {
                batch
                    .column_by_name(name)
                    .and_then(|c| c.as_any().downcast_ref())
                    .ok_or_else(|| error("unexpected string column"))
            };
            let ids = strings("id")?;
            let text = strings("text")?;
            let sources = strings("source")?;
            let times = batch
                .column_by_name("updated_at_ms")
                .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
                .ok_or_else(|| error("missing timestamp"))?;
            let distances = batch
                .column_by_name("_distance")
                .and_then(|c| c.as_any().downcast_ref::<Float32Array>())
                .ok_or_else(|| error("missing distance"))?;
            for i in 0..batch.num_rows() {
                hits.push(SearchHit {
                    id: ids.value(i).into(),
                    text: text.value(i).into(),
                    source: sources.value(i).into(),
                    updated_at_ms: times.value(i),
                    distance: distances.value(i),
                });
            }
        }
        Ok(hits)
    }

    /// Nearest records whose source label starts with a fixed, code-owned prefix. The label is
    /// only a prefilter: callers still confirm membership against SQLite before using a hit.
    pub(crate) async fn search_labelled(
        &self,
        vector: &[f32],
        limit: u32,
        prefix: &'static str,
    ) -> AppResult<Vec<SearchHit>> {
        if !(1..=100).contains(&limit)
            || prefix.is_empty()
            || !prefix.bytes().all(|b| b.is_ascii_lowercase() || b == b'-' || b == b':')
        {
            return Err(AppError::InvalidInput("Labelled vector search requires a bounded limit and label.".into()));
        }
        self.search_filtered(vector, limit, Some(format!("source LIKE '{prefix}%'"))).await
    }

    pub(crate) async fn search_scoped(
        &self,
        vector: &[f32],
        limit: u32,
        allowed_ids: &[String],
    ) -> AppResult<Vec<SearchHit>> {
        if !(1..=100).contains(&limit) || allowed_ids.len() > 1024 {
            return Err(AppError::InvalidInput(
                "Scoped vector search requires a bounded limit and at most 1024 canonical record IDs.".into(),
            ));
        }
        if allowed_ids.is_empty() {
            return Ok(vec![]);
        }
        let mut literals = Vec::with_capacity(allowed_ids.len());
        for id in allowed_ids {
            if super::types::canonical_id(id)? != *id {
                return Err(AppError::InvalidInput("Scoped vector IDs must be canonical UUIDs.".into()));
            }
            literals.push(format!("'{id}'")); // Canonical UUIDs contain no SQL quotes or expressions.
        }
        self.search_filtered(vector, limit, Some(format!("id IN ({})", literals.join(",")))).await
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::Distance;
    use super::*;

    #[tokio::test]
    async fn scoped_lance_filters_before_top_k_and_never_searches_an_empty_or_untrusted_scope() {
        let dir = tempfile::tempdir().unwrap();
        let config = VectorConfig { dimension: 2, distance: Distance::Cosine, embedding: None, remote: None };
        let forbidden = Record {
            id: uuid::Uuid::new_v4().to_string(),
            vector: vec![1., 0.],
            text: "Other profile".into(),
            source: "fixture".into(),
            updated_at_ms: 1,
            deleted: false,
            memory: None,
        };
        let allowed = Record {
            id: uuid::Uuid::new_v4().to_string(),
            vector: vec![0., 1.],
            text: "Current approved revision".into(),
            ..forbidden.clone()
        };
        let store = LocalStore::open(dir.path(), &config).await.unwrap();
        store.apply(&[forbidden.clone(), allowed.clone()]).await.unwrap();
        let hits = store.search_scoped(&[1., 0.], 1, std::slice::from_ref(&allowed.id)).await.unwrap();
        assert_eq!(hits.len(), 1, "post-filtering after top-k would incorrectly produce zero results");
        assert_eq!(
            hits[0].id, allowed.id,
            "the closer foreign record must be excluded before nearest-neighbor selection"
        );
        assert!(store.search_scoped(&[1., 0.], 1, &[]).await.unwrap().is_empty());
        assert!(store.search_scoped(&[1., 0.], 1, &["x' OR true --".into()]).await.is_err());
    }

    #[tokio::test]
    async fn real_lance_persists_updates_deletes_and_cosine_order() {
        let dir = tempfile::tempdir().unwrap();
        let config = VectorConfig { dimension: 2, distance: Distance::Cosine, embedding: None, remote: None };
        let a = Record {
            id: uuid::Uuid::new_v4().to_string(),
            vector: vec![10., 0.],
            text: "first".into(),
            source: "test".into(),
            updated_at_ms: 1,
            deleted: false,
            memory: None,
        };
        let mut b =
            Record { id: uuid::Uuid::new_v4().to_string(), vector: vec![0., 1.], text: "second".into(), ..a.clone() };
        let store = LocalStore::open(dir.path(), &config).await.unwrap();
        store.apply(&[a.clone(), b.clone()]).await.unwrap();
        assert_eq!(store.search(&[1., 0.], 2).await.unwrap()[0].id, a.id);
        b.text = "changed".into();
        b.updated_at_ms = 2;
        store.apply(&[b.clone()]).await.unwrap();
        drop(store);
        let store = LocalStore::open(dir.path(), &config).await.unwrap();
        assert_eq!(store.search(&[0., 1.], 1).await.unwrap()[0].text, "changed");
        b.deleted = true;
        store.apply(&[b]).await.unwrap();
        assert_eq!(store.search(&[1., 0.], 10).await.unwrap().len(), 1);
        let bad = VectorConfig { dimension: 3, ..config };
        assert!(LocalStore::open(dir.path(), &bad).await.is_err());
    }
}

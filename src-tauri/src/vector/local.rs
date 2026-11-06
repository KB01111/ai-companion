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
    #[cfg(test)]
    pub async fn version(&self) -> AppResult<u64> {
        self.table.version().await.map_err(error)
    }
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
        let batches = self
            .table
            .query()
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
}

#[cfg(test)]
mod tests {
    use super::super::types::Distance;
    use super::*;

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

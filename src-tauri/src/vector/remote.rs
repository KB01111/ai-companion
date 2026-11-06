//! Qdrant Cloud gRPC transport. Only a SecretStore account name is durable.
use super::types::{Record, RemoteConfig, VectorConfig};
use crate::{
    error::{AppError, AppResult},
    security::{endpoint::validate_endpoint, redact::redact_with, secrets::SecretStore},
};
use qdrant_client::{
    qdrant::{
        point_id::PointIdOptions, vector_output::Vector, vectors_config::Config, Condition, CreateCollectionBuilder,
        Distance, Filter, PointStruct, Range, ReadConsistencyType, ScrollPointsBuilder, UpdateStatus,
        UpsertPointsBuilder, VectorParamsBuilder, WriteOrdering, WriteOrderingType,
    },
    Payload, Qdrant, QdrantError,
};
use std::sync::Arc;

pub const KEY_ACCOUNT: &str = "vector:qdrant:api-key";

pub fn validate_config(config: &RemoteConfig) -> AppResult<()> {
    let url = validate_endpoint(&config.endpoint)?;
    if url.scheme() != "https" || url.query().is_some() || url.fragment().is_some() || url.path() != "/" {
        return Err(AppError::Security("Qdrant requires an HTTPS origin without a path, query or fragment".into()));
    }
    if config.collection.is_empty()
        || config.collection.len() > 128
        || !config.collection.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(AppError::InvalidInput(
            "Qdrant collection must contain 1-128 letters, digits, hyphens or underscores".into(),
        ));
    }
    Ok(())
}

pub async fn save_key(store: Arc<dyn SecretStore>, key: String) -> AppResult<()> {
    if key.len() < 6 || key.len() > 512 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(AppError::InvalidInput("Qdrant API key must contain 6-512 visible ASCII characters".into()));
    }
    tokio::task::spawn_blocking(move || store.set(KEY_ACCOUNT, &key))
        .await
        .map_err(|_| AppError::Internal("credential task failed".into()))?
}

pub struct RemoteStore {
    client: Qdrant,
    collection: String,
    key: String,
    schema_checked: tokio::sync::Mutex<Option<(VectorConfig, tokio::time::Instant)>>,
}

impl RemoteStore {
    pub async fn connect(config: &RemoteConfig, secrets: Arc<dyn SecretStore>) -> AppResult<Self> {
        validate_config(config)?;
        let key = tokio::task::spawn_blocking(move || secrets.get(KEY_ACCOUNT))
            .await
            .map_err(|_| AppError::Internal("credential task failed".into()))??
            .ok_or_else(|| AppError::NotConfigured("save a Qdrant API key to enable vector sync".into()))?;
        Self::build(config, &key)
    }

    fn build(config: &RemoteConfig, key: &str) -> AppResult<Self> {
        let client = Qdrant::from_url(config.endpoint.trim())
            .api_key(key)
            .timeout(20)
            .connect_timeout(10)
            .skip_compatibility_check()
            .build()
            .map_err(|_| AppError::InvalidInput("could not configure Qdrant client".into()))?;
        Ok(Self {
            client,
            collection: config.collection.clone(),
            key: key.into(),
            schema_checked: tokio::sync::Mutex::new(None),
        })
    }

    fn error(&self, e: QdrantError) -> AppError {
        // gRPC error messages/metadata may echo arbitrary peer payloads or headers. Retain
        // only the status code, then apply the shared redactor as a second boundary.
        let message = match e {
            QdrantError::ResponseError { status } => format!("Qdrant request failed: {}", status.code()),
            QdrantError::ResourceExhaustedError { .. } => "Qdrant rate limit exceeded".into(),
            _ => "Qdrant request or connection failed".into(),
        };
        AppError::Internal(redact_with(&message, &[&self.key]))
    }

    pub async fn ensure_schema(&self, config: &VectorConfig) -> AppResult<()> {
        let mut checked = self.schema_checked.lock().await;
        if checked
            .as_ref()
            .is_some_and(|(previous, at)| previous == config && at.elapsed() < std::time::Duration::from_secs(60))
        {
            return Ok(());
        }
        // Older protobuf servers can silently ignore update_filter, which would turn a
        // timestamp-conditional write into an unconditional overwrite. Fail before writes.
        let health = self.client.health_check().await.map_err(|e| self.error(e))?;
        let version = semver::Version::parse(health.version.trim_start_matches('v'))
            .map_err(|_| AppError::InvalidInput("Qdrant returned an unrecognized server version".into()))?;
        if version < semver::Version::new(1, 17, 0) || !version.pre.is_empty() {
            return Err(AppError::InvalidInput(
                "Qdrant 1.17 or newer is required for timestamp-conditional sync".into(),
            ));
        }
        if !self.client.collection_exists(&self.collection).await.map_err(|e| self.error(e))? {
            let create = self
                .client
                .create_collection(
                    CreateCollectionBuilder::new(&self.collection)
                        .vectors_config(VectorParamsBuilder::new(config.dimension as u64, Distance::Cosine)),
                )
                .await;
            // Another peer may have created it. Always validate the resulting schema.
            if let Err(e) = create {
                if !self.client.collection_exists(&self.collection).await.map_err(|e| self.error(e))? {
                    return Err(self.error(e));
                }
            }
        }
        let info = self.client.collection_info(&self.collection).await.map_err(|e| self.error(e))?;
        let info = info.result.ok_or_else(|| AppError::InvalidInput("Qdrant returned no collection schema".into()))?;
        let timestamp_index = info.payload_schema.get("updated_at_ms").map(|field| field.data_type);
        let params = info.config.and_then(|c| c.params).and_then(|p| p.vectors_config).and_then(|v| v.config);
        match params {
            Some(Config::Params(p)) if p.size == config.dimension as u64 && p.distance == Distance::Cosine as i32 => {
                // Continue with payload-index validation below.
            }
            _ => {
                return Err(AppError::InvalidInput(
                    "Qdrant collection dimension/distance does not match the local vector configuration".into(),
                ))
            }
        }
        match timestamp_index {
            Some(kind) if kind == qdrant_client::qdrant::PayloadSchemaType::Integer as i32 => {}
            Some(_) => return Err(AppError::InvalidInput("Qdrant updated_at_ms index must use integer values".into())),
            None => {
                // Cloud strict mode rejects conditional updates on an unindexed payload key.
                let response = self
                    .client
                    .create_field_index(qdrant_client::qdrant::CreateFieldIndexCollection {
                        collection_name: self.collection.clone(),
                        field_name: "updated_at_ms".into(),
                        field_type: Some(qdrant_client::qdrant::FieldType::Integer as i32),
                        wait: Some(true),
                        ordering: Some(WriteOrdering { r#type: WriteOrderingType::Strong as i32 }),
                        ..Default::default()
                    })
                    .await
                    .map_err(|e| self.error(e))?;
                if response.result.is_none_or(|r| r.status != UpdateStatus::Completed as i32) {
                    return Err(AppError::Internal("Qdrant did not confirm the timestamp index".into()));
                }
            }
        }
        *checked = Some((config.clone(), tokio::time::Instant::now()));
        Ok(())
    }

    pub async fn apply(&self, record: &Record) -> AppResult<()> {
        let payload: Payload = serde_json::json!({
            "text":record.text,"source":record.source,"updated_at_ms":record.updated_at_ms,"deleted":record.deleted,
        })
        .try_into()
        .map_err(|_| AppError::Internal("invalid Qdrant payload".into()))?;
        let point = PointStruct::new(record.id.clone(), record.vector.clone(), payload);
        // Atomic compare-and-set at the server: a delayed offline write cannot overwrite a
        // newer point. Tombstones use the same operation so every peer can observe deletion.
        let response = self
            .client
            .upsert_points(
                UpsertPointsBuilder::new(&self.collection, vec![point])
                    .wait(true)
                    .ordering(WriteOrdering { r#type: WriteOrderingType::Strong as i32 })
                    .update_filter(Filter::all([Condition::range(
                        "updated_at_ms",
                        Range { lt: Some(record.updated_at_ms as f64), ..Default::default() },
                    )])),
            )
            .await
            .map_err(|e| self.error(e))?;
        if response.result.is_none_or(|r| r.status != UpdateStatus::Completed as i32) {
            return Err(AppError::Internal("Qdrant did not confirm a completed write".into()));
        }
        Ok(())
    }

    pub async fn scroll(
        &self,
        cursor: Option<String>,
        config: &VectorConfig,
    ) -> AppResult<(Vec<Record>, Option<String>)> {
        let mut request = ScrollPointsBuilder::new(&self.collection)
            .limit(128)
            .with_payload(true)
            .with_vectors(true)
            .read_consistency(qdrant_client::qdrant::read_consistency::Value::Type(ReadConsistencyType::All as i32));
        if let Some(cursor) = cursor {
            request = request.offset(cursor);
        }
        let page = self.client.scroll(request).await.map_err(|e| self.error(e))?;
        let mut records = Vec::new();
        for point in page.result {
            let id = point
                .id
                .and_then(|p| p.point_id_options)
                .and_then(|id| match id {
                    PointIdOptions::Uuid(id) => Some(id),
                    _ => None,
                })
                .ok_or_else(|| AppError::InvalidInput("Qdrant point must have a UUID id".into()))?;
            let vector = point
                .vectors
                .and_then(|v| v.get_vector())
                .and_then(|v| match v {
                    Vector::Dense(v) => Some(v.data),
                    _ => None,
                })
                .ok_or_else(|| AppError::InvalidInput("Qdrant point must contain an unnamed dense vector".into()))?;
            let mut json = serde_json::Map::new();
            for (key, value) in point.payload {
                json.insert(key, value.into_json());
            }
            json.insert("id".into(), id.into());
            json.insert("vector".into(), serde_json::to_value(vector)?);
            let record: Record = serde_json::from_value(json.into())
                .map_err(|_| AppError::InvalidInput("Qdrant point has an invalid vector payload".into()))?;
            record.validate(config)?;
            records.push(record);
        }
        let cursor = page
            .next_page_offset
            .map(|p| match p.point_id_options {
                Some(PointIdOptions::Uuid(id)) => super::types::canonical_id(&id),
                _ => Err(AppError::InvalidInput("Qdrant scroll cursor must be a UUID".into())),
            })
            .transpose()?;
        Ok((records, cursor))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use prost::Message;
    use qdrant_client::qdrant;
    use wiremock::{
        matchers::{header, path},
        Mock, MockServer, ResponseTemplate,
    };

    #[tokio::test]
    async fn schema_cache_reuses_validation_but_rechecks_changed_configuration() {
        let server = MockServer::start().await;
        schema_mock(&server, 2).await;
        let client = remote(&server);
        let config = VectorConfig {
            dimension: 2,
            distance: super::super::types::Distance::Cosine,
            embedding: None,
            remote: None,
        };
        client.ensure_schema(&config).await.unwrap();
        let calls = server.received_requests().await.unwrap().len();
        client.ensure_schema(&config).await.unwrap();
        assert_eq!(server.received_requests().await.unwrap().len(), calls);
        *client.schema_checked.lock().await =
            Some((config.clone(), tokio::time::Instant::now() - std::time::Duration::from_secs(61)));
        client.ensure_schema(&config).await.unwrap();
        assert!(server.received_requests().await.unwrap().len() > calls);
        let calls = server.received_requests().await.unwrap().len();
        assert!(client.ensure_schema(&VectorConfig { dimension: 3, ..config }).await.is_err());
        assert!(server.received_requests().await.unwrap().len() > calls);
    }

    pub fn grpc(message: impl Message) -> ResponseTemplate {
        let body = message.encode_to_vec();
        let mut frame = vec![0];
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(&body);
        ResponseTemplate::new(200)
            .insert_header("content-type", "application/grpc")
            .insert_header("grpc-status", "0")
            .set_body_bytes(frame)
    }

    pub fn record(at: i64) -> Record {
        Record {
            id: "15c6fb14-537a-4a91-95fc-187ed64bd458".into(),
            vector: vec![1., 0.],
            text: "example".into(),
            source: "fixture".into(),
            updated_at_ms: at,
            deleted: false,
        }
    }

    pub fn remote(server: &MockServer) -> RemoteStore {
        RemoteStore::build(
            &RemoteConfig { endpoint: server.uri(), collection: "embeddings".into() },
            "test-qdrant-secret",
        )
        .unwrap()
    }

    pub async fn schema_mock(server: &MockServer, dimension: u64) {
        schema_mock_with_index(server, dimension, true).await;
    }

    async fn schema_mock_with_index(server: &MockServer, dimension: u64, indexed: bool) {
        Mock::given(path("/qdrant.Qdrant/HealthCheck"))
            .respond_with(grpc(qdrant::HealthCheckReply { version: "1.20.0".into(), ..Default::default() }))
            .mount(server)
            .await;
        Mock::given(path("/qdrant.Collections/CollectionExists"))
            .respond_with(grpc(qdrant::CollectionExistsResponse {
                result: Some(qdrant::CollectionExists { exists: true }),
                ..Default::default()
            }))
            .mount(server)
            .await;
        Mock::given(path("/qdrant.Collections/Get"))
            .respond_with(grpc(qdrant::GetCollectionInfoResponse {
                result: Some(qdrant::CollectionInfo {
                    payload_schema: if indexed {
                        [(
                            "updated_at_ms".into(),
                            qdrant::PayloadSchemaInfo {
                                data_type: qdrant::PayloadSchemaType::Integer as i32,
                                ..Default::default()
                            },
                        )]
                        .into()
                    } else {
                        Default::default()
                    },
                    config: Some(qdrant::CollectionConfig {
                        params: Some(qdrant::CollectionParams {
                            vectors_config: Some(qdrant::VectorsConfig {
                                config: Some(Config::Params(qdrant::VectorParams {
                                    size: dimension,
                                    distance: Distance::Cosine as i32,
                                    ..Default::default()
                                })),
                            }),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }))
            .mount(server)
            .await;
    }

    pub async fn upsert_mock(server: &MockServer) {
        Mock::given(path("/qdrant.Points/Upsert"))
            .and(header("api-key", "test-qdrant-secret"))
            .respond_with(grpc(qdrant::PointsOperationResponse {
                result: Some(qdrant::UpdateResult { status: UpdateStatus::Completed as i32, ..Default::default() }),
                ..Default::default()
            }))
            .mount(server)
            .await;
    }

    pub async fn scroll_mock(server: &MockServer, r: &Record, cursor: Option<String>) {
        let point = PointStruct::new(
            r.id.clone(),
            r.vector.clone(),
            Payload::try_from(serde_json::json!({
                "text":r.text,"source":r.source,"updated_at_ms":r.updated_at_ms,"deleted":r.deleted
            }))
            .unwrap(),
        );
        let vector = qdrant::VectorOutput {
            vector: Some(Vector::Dense(qdrant::DenseVector { data: r.vector.clone() })),
            ..Default::default()
        };
        Mock::given(path("/qdrant.Points/Scroll"))
            .respond_with(grpc(qdrant::ScrollResponse {
                result: vec![qdrant::RetrievedPoint {
                    id: point.id,
                    payload: point.payload,
                    vectors: Some(qdrant::VectorsOutput {
                        vectors_options: Some(qdrant::vectors_output::VectorsOptions::Vector(vector)),
                    }),
                    ..Default::default()
                }],
                next_page_offset: cursor.map(Into::into),
                ..Default::default()
            }))
            .mount(server)
            .await;
    }

    #[tokio::test]
    async fn grpc_client_sends_conditional_timestamp_and_tombstone() {
        let server = MockServer::start().await;
        upsert_mock(&server).await;
        let mut record = record(42);
        record.deleted = true;
        remote(&server).apply(&record).await.unwrap();
        let requests = server.received_requests().await.unwrap();
        let request = qdrant::UpsertPoints::decode(&requests[0].body[5..]).unwrap();
        assert_eq!(request.wait, Some(true));
        assert!(request.update_filter.is_some());
        assert_eq!(request.points[0].payload["deleted"].clone().into_json(), true);
        assert_eq!(request.points[0].payload["updated_at_ms"].clone().into_json(), 42);
        let condition = request.update_filter.unwrap().must.pop().unwrap().condition_one_of.unwrap();
        match condition {
            qdrant::condition::ConditionOneOf::Field(field) => assert_eq!(field.range.unwrap().lt, Some(42.)),
            _ => panic!("timestamp range condition required"),
        }
    }

    #[tokio::test]
    async fn grpc_errors_never_echo_secret_headers_or_peer_messages() {
        let server = MockServer::start().await;
        Mock::given(path("/qdrant.Points/Upsert"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "application/grpc")
                    .insert_header("grpc-status", "16")
                    .insert_header("grpc-message", "test-qdrant-secret%20private-document-text"),
            )
            .mount(&server)
            .await;
        let error = remote(&server).apply(&record(42)).await.unwrap_err().to_string();
        assert!(!error.contains("test-qdrant-secret") && !error.contains("private-document-text"), "{error}");
    }

    #[tokio::test]
    async fn old_server_is_rejected_before_any_collection_or_point_mutation() {
        let server = MockServer::start().await;
        Mock::given(path("/qdrant.Qdrant/HealthCheck"))
            .respond_with(grpc(qdrant::HealthCheckReply { version: "1.16.0".into(), ..Default::default() }))
            .expect(1)
            .mount(&server)
            .await;
        let config = VectorConfig {
            dimension: 2,
            distance: super::super::types::Distance::Cosine,
            embedding: None,
            remote: None,
        };
        assert!(remote(&server).ensure_schema(&config).await.is_err());
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cloud_sync_creates_a_missing_timestamp_index_before_conditional_writes() {
        let server = MockServer::start().await;
        schema_mock_with_index(&server, 2, false).await;
        Mock::given(path("/qdrant.Points/CreateFieldIndex"))
            .respond_with(grpc(qdrant::PointsOperationResponse {
                result: Some(qdrant::UpdateResult { status: UpdateStatus::Completed as i32, ..Default::default() }),
                ..Default::default()
            }))
            .expect(1)
            .mount(&server)
            .await;
        let config = VectorConfig {
            dimension: 2,
            distance: super::super::types::Distance::Cosine,
            embedding: None,
            remote: None,
        };
        remote(&server).ensure_schema(&config).await.unwrap();
        let requests = server.received_requests().await.unwrap();
        let index_request = requests.iter().find(|r| r.url.path() == "/qdrant.Points/CreateFieldIndex").unwrap();
        let index = qdrant::CreateFieldIndexCollection::decode(&index_request.body[5..]).unwrap();
        assert_eq!(index.field_name, "updated_at_ms");
        assert_eq!(index.field_type, Some(qdrant::FieldType::Integer as i32));
        assert_eq!(index.wait, Some(true));
    }

    #[tokio::test]
    async fn scroll_reads_vectors_payload_and_next_cursor_through_the_real_client() {
        let server = MockServer::start().await;
        let r = record(42);
        scroll_mock(&server, &r, Some(r.id.clone())).await;
        let config = VectorConfig {
            dimension: 2,
            distance: super::super::types::Distance::Cosine,
            embedding: None,
            remote: None,
        };
        let (records, cursor) = remote(&server).scroll(None, &config).await.unwrap();
        assert_eq!(records, vec![r.clone()]);
        assert_eq!(cursor, Some(r.id));
    }

    #[test]
    fn cloud_rejects_http_credentials_paths_and_queries() {
        for endpoint in [
            "http://127.0.0.1:6334",
            "http://example.com",
            "https://user:secret@example.com",
            "https://example.com/?api-key=secret",
            "https://example.com/path",
            "https://example.com/#secret",
        ] {
            assert!(validate_config(&RemoteConfig { endpoint: endpoint.into(), collection: "vectors".into() }).is_err());
        }
    }
}

use crate::{
    error::CmdResult,
    vector::{types::*, VectorStore},
};
use std::sync::Arc;
use tauri::State;

#[tauri::command]
#[specta::specta]
pub async fn vector_configure(store: State<'_, Arc<VectorStore>>, request: ConfigureRequest) -> CmdResult<SyncStatus> {
    Ok(store.configure(request).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn vector_upsert(store: State<'_, Arc<VectorStore>>, request: UpsertRequest) -> CmdResult<WriteResult> {
    Ok(store.upsert(request).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn vector_search(store: State<'_, Arc<VectorStore>>, request: SearchRequest) -> CmdResult<Vec<SearchHit>> {
    Ok(store.search(request).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn vector_delete(store: State<'_, Arc<VectorStore>>, request: DeleteRequest) -> CmdResult<WriteResult> {
    Ok(store.delete(request).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn vector_sync_status(store: State<'_, Arc<VectorStore>>) -> CmdResult<SyncStatus> {
    Ok(store.status().await?)
}

//! The knowledge base page: choose an embedding model, add or remove documents, try a search.
use std::sync::Arc;

use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;

use crate::{
    error::{AppError, CmdResult},
    settings::SettingsStore,
    storage::assets::{mime_for, MAX_ASSET_BYTES},
    vector::{
        knowledge::{KnowledgeHit, KnowledgeSetup, KnowledgeState, MAX_RESULTS},
        VectorStore,
    },
    windows::companion::WindowController,
};

/// Formats the local document reader turns into text. Images and audio have no text to index.
const DOCUMENTS: &[&str] = &[
    "txt", "md", "markdown", "csv", "json", "log", "html", "xml", "yaml", "yml", "toml", "rs", "ts", "tsx", "js",
    "jsx", "py", "css", "c", "cpp", "h", "cs", "go", "java", "sql", "sh", "ps1", "docx", "xlsx", "pdf",
];

#[tauri::command]
#[specta::specta]
pub async fn knowledge_state(store: State<'_, Arc<VectorStore>>) -> CmdResult<KnowledgeState> {
    Ok(store.knowledge_state().await?)
}

#[tauri::command]
#[specta::specta]
pub async fn knowledge_configure(
    store: State<'_, Arc<VectorStore>>,
    setup: KnowledgeSetup,
) -> CmdResult<KnowledgeState> {
    Ok(store.knowledge_configure(setup).await?)
}

#[tauri::command]
#[specta::specta]
pub async fn knowledge_add_note(
    store: State<'_, Arc<VectorStore>>,
    title: String,
    text: String,
) -> CmdResult<KnowledgeState> {
    Ok(store.knowledge_add(&title, "note", &text).await?)
}

/// Opens the native file picker. The webview never sees a path; `None` means the user cancelled.
#[tauri::command]
#[specta::specta]
pub async fn knowledge_add_file(
    app: AppHandle,
    store: State<'_, Arc<VectorStore>>,
    window: State<'_, Arc<WindowController>>,
    caller: WebviewWindow,
) -> CmdResult<Option<KnowledgeState>> {
    let state = window.state(caller.label());
    let picked = {
        let _guard = state.native_dialog();
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.dialog().file().set_parent(&caller).add_filter("Documents", DOCUMENTS).pick_file(move |file| {
            let _ = tx.send(file);
        });
        rx.await.ok().flatten().and_then(|file| file.into_path().ok())
    };
    let Some(path) = picked else {
        return Ok(None);
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AppError::InvalidInput("Unsupported filename.".into()))?
        .to_string();
    let extension = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    if !DOCUMENTS.contains(&extension.as_str()) {
        return Err(AppError::InvalidInput("Choose a text, source, Word, Excel or PDF document.".into()).into());
    }
    let mime = mime_for(&name)?;
    let title = name.clone();
    let text = tokio::task::spawn_blocking(move || {
        let unreadable = || AppError::InvalidInput("Could not read the selected file. Choose it again.".into());
        // Read at most one byte past the limit, so a file that grows after it was chosen cannot
        // be buffered whole.
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(std::fs::File::open(&path).map_err(|_| unreadable())?, MAX_ASSET_BYTES + 1),
            &mut bytes,
        )
        .map_err(|_| unreadable())?;
        if bytes.len() as u64 > MAX_ASSET_BYTES {
            return Err(AppError::InvalidInput("That file is too large to index.".into()));
        }
        let text = crate::documents::extract(&name, mime, &bytes, &CancellationToken::new())?;
        // The reader prefixes one provenance line meant for chat context; the title carries it here.
        Ok(text.split_once('\n').map(|(_, body)| body.to_string()).unwrap_or(text))
    })
    .await
    .map_err(|_| AppError::Internal("document task failed".into()))??;
    Ok(Some(store.knowledge_add(&title, "file", &text).await?))
}

#[tauri::command]
#[specta::specta]
pub async fn knowledge_remove(store: State<'_, Arc<VectorStore>>, id: String) -> CmdResult<KnowledgeState> {
    Ok(store.knowledge_remove(&id).await?)
}

/// The page's "try a search" box: the same lookup, and the same result count, the assistant gets.
#[tauri::command]
#[specta::specta]
pub async fn knowledge_search(
    store: State<'_, Arc<VectorStore>>,
    settings: State<'_, Arc<SettingsStore>>,
    query: String,
) -> CmdResult<Vec<KnowledgeHit>> {
    let limit = u32::from(settings.get().knowledge_base_results).clamp(1, MAX_RESULTS);
    Ok(store.knowledge_search(&query, limit).await?)
}

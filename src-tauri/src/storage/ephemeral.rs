//! Temporary chats have no durable rows. A missing temporary ID never falls back to the profile.
use super::{conversations, models::ConversationSummary, Db};
use crate::error::{AppError, AppResult};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) struct Temporary {
    pub db: Db,
    pub owner: String,
}

impl Db {
    pub fn is_temporary(&self, id: &str) -> bool {
        id.starts_with("temporary-")
    }

    pub fn for_conversation(&self, id: &str) -> AppResult<Db> {
        if !self.is_temporary(id) {
            return Ok(self.clone());
        }
        self.ephemeral
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(id)
            .map(|t| t.db.clone())
            .ok_or_else(|| AppError::NotFound("Temporary chat has closed. Start a new temporary chat.".into()))
    }

    pub fn profile_for(&self, id: &str, durable: &Path) -> AppResult<PathBuf> {
        Ok(self.for_conversation(id)?.ephemeral_root.unwrap_or_else(|| durable.to_path_buf()))
    }

    pub fn profile_path(&self) -> AppResult<Option<PathBuf>> {
        if self.ephemeral_root.is_some() {
            return Ok(self.ephemeral_root.clone());
        }
        self.with(|c| Ok(c.path().and_then(|p| Path::new(p).parent()).map(Path::to_path_buf)))
    }

    /// One fixed namespace per resolved profile; other profiles are never cleaned up here.
    pub fn ephemeral_namespace(&self) -> AppResult<PathBuf> {
        let identity = self
            .profile_path()?
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("memory-{:p}", Arc::as_ptr(&self.ephemeral)));
        Ok(std::env::temp_dir().join("helios-ai-temporary").join(hex::encode(Sha256::digest(identity.as_bytes()))))
    }

    pub fn cleanup_stale_temporary(&self) -> AppResult<()> {
        let namespace = self.ephemeral_namespace()?;
        if !namespace.exists() {
            return Ok(());
        }
        if std::fs::symlink_metadata(&namespace)?.file_type().is_symlink()
            || !dunce::canonicalize(&namespace)?.starts_with(dunce::canonicalize(std::env::temp_dir())?)
        {
            return Err(AppError::Security("Temporary namespace cannot be a link.".into()));
        }
        for entry in std::fs::read_dir(&namespace)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if uuid::Uuid::parse_str(&name).is_ok()
                && entry.file_type()?.is_dir()
                && entry.path().join(".helios-owned").is_file()
            {
                remove_owned(&namespace, &entry.path())?;
            }
        }
        Ok(())
    }

    pub fn create_temporary(
        &self,
        owner: &str,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> AppResult<ConversationSummary> {
        let mut entries = self.ephemeral.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if entries.len() >= 8 {
            return Err(AppError::InvalidInput("Close a temporary chat before opening another.".into()));
        }
        let uuid = uuid::Uuid::new_v4().to_string();
        let id = format!("temporary-{uuid}");
        let namespace = self.ephemeral_namespace()?;
        std::fs::create_dir_all(&namespace)?;
        if !dunce::canonicalize(&namespace)?.starts_with(dunce::canonicalize(std::env::temp_dir())?)
            || std::fs::symlink_metadata(&namespace)?.file_type().is_symlink()
        {
            return Err(AppError::Security("Temporary namespace leaves the system temporary folder.".into()));
        }
        let root = namespace.join(uuid);
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join(".helios-owned"), b"Helios temporary assets v1")?;
        let mut db = Db::open_in_memory()?;
        db.ephemeral_root = Some(root);
        // Only non-secret configuration is copied. Writes and all operational records stay here.
        self.copy_configuration(&db)?;
        let conversation = db.with(|c| conversations::create(c, &id, provider, model, None))?;
        entries.insert(id, Temporary { db, owner: owner.into() });
        Ok(conversation)
    }

    pub fn copy_configuration(&self, target: &Db) -> AppResult<()> {
        let profiles = self.with(|c| super::agent_profiles::list(c))?;
        let settings = self.with(|c| {
            let mut s = c.prepare("SELECT key,value_json FROM settings")?;
            let rows = s
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let catalogue = self.with(|c| {
            let mut statement = c.prepare("SELECT provider,fetched_at,models_json FROM model_cache")?;
            let rows = statement
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        target.with(|c| {
            let tx = c.transaction()?;
            // Configuration only: no memory, journal, vector or checkpoint rows cross this boundary.
            for profile in profiles {
                tx.execute("UPDATE agent_profiles SET name=?2,instructions=?3,tools_json=?4,approval_mode=?5,provider=?6,model=?7,remote_embeddings_enabled=?8,sync_enabled=?9,revision=?10,updated_at=?11 WHERE id=?1",
                    rusqlite::params![profile.id.as_str(),profile.name,profile.instructions,serde_json::to_string(&profile.tools)?,profile.approval_mode.as_str(),profile.provider,profile.model,profile.remote_embeddings_enabled,profile.sync_enabled,profile.revision,super::now_ms()])?;
            }
            for (k, v) in settings {
                tx.execute(
                    "INSERT OR REPLACE INTO settings(key,value_json,updated_at) VALUES(?1,?2,?3)",
                    rusqlite::params![k, v, super::now_ms()],
                )?;
            }
            tx.execute("DELETE FROM model_cache", [])?;
            for (provider, at, json) in catalogue {
                tx.execute(
                    "INSERT INTO model_cache(provider,fetched_at,models_json) VALUES(?1,?2,?3)",
                    rusqlite::params![provider, at, json],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn temporary_ids(&self, owner: Option<&str>) -> Vec<String> {
        self.ephemeral
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .filter(|(_, t)| owner.is_none_or(|o| t.owner == o))
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn temporary_databases(&self) -> Vec<Db> {
        self.ephemeral
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|t| t.db.clone())
            .collect()
    }

    pub fn discard_temporary(&self, id: &str) -> AppResult<()> {
        let Some(temporary) = self.ephemeral.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id)
        else {
            return Ok(());
        };
        if let Some(root) = &temporary.db.ephemeral_root {
            remove_owned(root.parent().unwrap(), root)?;
        }
        Ok(())
    }
}

fn remove_owned(namespace: &Path, root: &Path) -> AppResult<()> {
    let namespace = dunce::canonicalize(namespace)?;
    let resolved = dunce::canonicalize(root)?;
    if resolved.parent() != Some(namespace.as_path()) || std::fs::symlink_metadata(root)?.file_type().is_symlink() {
        return Err(AppError::Security("Temporary folder leaves its owned namespace.".into()));
    }
    // Reject nested links too: cleanup must never traverse a user-controlled target.
    fn check(path: &Path) -> AppResult<()> {
        for e in std::fs::read_dir(path)? {
            let e = e?;
            let t = e.file_type()?;
            if t.is_symlink() {
                return Err(AppError::Security("Temporary folder contains a link.".into()));
            }
            if t.is_dir() {
                check(&e.path())?;
            }
        }
        Ok(())
    }
    check(&resolved)?;
    std::fs::remove_dir_all(resolved)?;
    Ok(())
}

//! Profile policy replacement seals admission before revoking the previous run leases.
use super::*;
use crate::storage::agent_profiles::{self, AgentProfile, AgentProfileId, ProfileUpdate};

struct ProfileChange {
    inner: Arc<Inner>,
    profile: AgentProfileId,
}
impl Drop for ProfileChange {
    fn drop(&mut self) {
        self.inner.changing_profiles.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.profile);
    }
}

impl AgentRuntime {
    pub(crate) async fn apply_memory_transfer(
        &self,
        conversation: String,
        kind: crate::storage::memory_transfers::TransferKind,
        enabled: bool,
        expected_revision: i64,
        review_hash: String,
    ) -> AppResult<AgentProfile> {
        let profile = self
            .inner
            .db
            .for_conversation(&conversation)?
            .with(|conn| agent_profiles::conversation_profile(conn, &conversation))?;
        let (validation_owner, validation_hash) = (conversation.clone(), review_hash.clone());
        self.mutate_profile_owned(
            conversation.clone(),
            profile,
            expected_revision,
            move |conn| {
                if crate::storage::memory_transfers::preview(conn, &validation_owner, kind, enabled)?.review_hash
                    != validation_hash
                {
                    return Err(AppError::InvalidInput(
                        "Memory transfer review changed. Refresh it before enabling transfers.".into(),
                    ));
                }
                Ok(())
            },
            move |conn| crate::storage::memory_transfers::apply(conn, &conversation, kind, enabled, &review_hash),
        )
        .await
    }
    pub(crate) fn set_vector_store(&self, vectors: Arc<crate::vector::VectorStore>) -> AppResult<()> {
        let mut current = self.inner.vectors.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if current.is_some() {
            return Err(AppError::Internal("The native memory service is already attached.".into()));
        }
        *current = Some(vectors);
        Ok(())
    }
    pub async fn profile_context_state(
        &self,
        conversation: String,
    ) -> AppResult<crate::storage::context::ContextState> {
        self.inner
            .db
            .for_conversation(&conversation)?
            .call(move |conn| crate::storage::context::state(conn, &conversation))
            .await
    }
    pub(super) fn check_profile_admission(&self, conversation: &str) -> AppResult<()> {
        let profile = self
            .inner
            .db
            .for_conversation(conversation)?
            .with(|conn| agent_profiles::conversation_profile(conn, conversation))?;
        if self.inner.changing_profiles.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&profile) {
            return Err(AppError::InvalidInput(
                "This profile is stopping its previous operations. Try again shortly.".into(),
            ));
        }
        Ok(())
    }

    /// Detached from the IPC future: closing a window cannot reopen admission before draining.
    pub async fn update_agent_profile(
        &self,
        conversation: String,
        update: ProfileUpdate,
        tools: Vec<String>,
    ) -> AppResult<AgentProfile> {
        let validation = update.clone();
        let validation_tools = tools.clone();
        self.mutate_profile_owned(
            conversation,
            update.id,
            update.expected_revision,
            move |_| agent_profiles::validate_update(&validation, &validation_tools),
            move |conn| agent_profiles::save_policy(conn, update, &tools),
        )
        .await
    }

    /// One host-only lifecycle boundary for policy and separately reviewed transfer grants.
    pub(crate) async fn mutate_profile_owned<T: Send + 'static>(
        &self,
        conversation: String,
        profile: AgentProfileId,
        expected_revision: i64,
        validate: impl Fn(&rusqlite::Connection) -> AppResult<()> + Send + 'static,
        commit: impl FnOnce(&mut rusqlite::Connection) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let runtime = self.clone();
        tokio::spawn(async move {
            runtime.replace_profile(conversation, profile, expected_revision, validate, commit).await
        })
        .await
        .map_err(|_| AppError::Internal("Profile update stopped unexpectedly.".into()))?
    }

    async fn replace_profile<T: Send + 'static>(
        &self,
        conversation: String,
        profile: AgentProfileId,
        expected_revision: i64,
        validate: impl Fn(&rusqlite::Connection) -> AppResult<()> + Send + 'static,
        commit: impl FnOnce(&mut rusqlite::Connection) -> AppResult<T> + Send + 'static,
    ) -> AppResult<T> {
        let admission = self.inner.lifecycle.lock().await;
        if self.inner.stopping.load(Ordering::SeqCst) || self.inner.db.is_temporary(&conversation) {
            return Err(AppError::Security(
                "Saved profiles cannot be replaced from a temporary chat or during shutdown.".into(),
            ));
        }
        self.inner.db.with(|conn| {
            if crate::storage::context::is_library(conn, &conversation)? {
                return Err(AppError::Security("Project libraries cannot replace agent profiles.".into()));
            }
            if agent_profiles::conversation_profile(conn, &conversation)? != profile {
                return Err(AppError::Security("Profile review belongs to another conversation.".into()));
            }
            if agent_profiles::get(conn, profile)?.revision != expected_revision {
                return Err(AppError::InvalidInput(
                    "Profile changed since this review. Refresh it before saving.".into(),
                ));
            }
            validate(conn)
        })?;
        if !self.inner.changing_profiles.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(profile) {
            return Err(AppError::InvalidInput("This profile is already being updated.".into()));
        }
        let _change = ProfileChange { inner: self.inner.clone(), profile };
        let mut candidates: HashSet<String> = self
            .inner
            .runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|run| run.conversation_id.clone())
            .collect();
        candidates.extend(
            self.inner
                .jobs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .filter_map(|job| job.snapshot.conversation_id.clone()),
        );
        let mut affected = HashSet::new();
        for id in candidates {
            if self.inner.db.for_conversation(&id)?.with(|conn| agent_profiles::conversation_profile(conn, &id))?
                == profile
            {
                affected.insert(id);
            }
        }
        for id in &affected {
            self.cancel_conversation(id);
        }
        let jobs: Vec<_> = self
            .inner
            .jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .filter(|job| job.snapshot.conversation_id.as_ref().is_some_and(|id| affected.contains(id)))
            .map(|job| job.snapshot.id.clone())
            .collect();
        for job in jobs {
            self.cancel_capability_job(&job);
        }
        drop(admission); // Finalization needs this same lock; admission stays sealed by _change.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let running = self
                .inner
                .runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .values()
                .any(|run| affected.contains(&run.conversation_id));
            let working =
                self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(|job| {
                    !job.finished && job.snapshot.conversation_id.as_ref().is_some_and(|id| affected.contains(id))
                });
            if !running && !working {
                break;
            }
            if Instant::now() >= deadline {
                return Err(AppError::InvalidInput(
                    "Profile operations are still stopping. The policy was not changed.".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        for id in &affected {
            self.inner.mcp.drain(Some(id), None).await?;
            self.inner.automation.drain(Some(id)).await;
        }
        let _admission = self.inner.lifecycle.lock().await;
        if self.inner.stopping.load(Ordering::SeqCst) {
            return Err(AppError::InvalidInput("The app is preparing to restart. The policy was not changed.".into()));
        }
        if self
            .inner
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|pending| affected.contains(&pending.result.message.conversation_id))
            || self.inner.jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().any(|job| {
                job.finished && job.snapshot.conversation_id.as_ref().is_some_and(|id| affected.contains(id))
            })
        {
            return Err(AppError::InvalidInput(
                "Save or discard the affected result before replacing its profile.".into(),
            ));
        }
        self.inner
            .db
            .call(move |conn| {
                // The review's source may have been deleted while its other operations drained.
                if agent_profiles::conversation_profile(conn, &conversation)? != profile {
                    return Err(AppError::Security(
                        "The profile review's conversation no longer owns this policy.".into(),
                    ));
                }
                if agent_profiles::get(conn, profile)?.revision != expected_revision {
                    return Err(AppError::InvalidInput(
                        "Profile changed while previous operations stopped. Refresh the review.".into(),
                    ));
                }
                validate(conn)?;
                commit(conn)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replacement_drains_original_work_and_blocks_new_starts_without_stopping_other_profiles() {
        replacement_case(false).await;
    }

    #[tokio::test]
    async fn deleting_the_review_conversation_during_drain_cannot_commit_a_late_profile_replacement() {
        replacement_case(true).await;
    }

    async fn replacement_case(delete_review: bool) {
        let db = Db::open_in_memory().unwrap();
        db.with(|conn| {
            conversations::create(conn, "personal", None, None, None)?;
            conversations::create(conn, "fresh-personal", None, None, None)?;
            conversations::create(conn, "review-source", None, None, None)?;
            conversations::create_for_profile(conn, "coding", None, None, None, AgentProfileId::Coding)?;
            Ok(())
        })
        .unwrap();
        let runtime = AgentRuntime::new(
            db.clone(),
            Arc::new(crate::security::secrets::MemoryStore::default()),
            Arc::new(ToolRegistry::builtin()),
            None,
            RuntimeConfig::default(),
        );
        let (cancelled_tx, cancelled_rx) = oneshot::channel();
        let (entered_tx, entered_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();
        runtime
            .start_capability_job("fixture", Some("personal".into()), None, move |ctx| async move {
                let token = ctx.token.clone();
                ctx.owned(async move {
                    let _ = entered_tx.send(());
                    token.cancelled().await;
                    let _ = cancelled_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await?;
                Ok(jobs::CapabilityResult::Connection { models: vec![] })
            })
            .await
            .unwrap();
        entered_rx.await.unwrap();
        let (other_tx, other_rx) = oneshot::channel();
        let (other_entered_tx, other_entered_rx) = oneshot::channel();
        let (other_done_tx, other_done_rx) = oneshot::channel();
        runtime
            .start_capability_job("fixture", Some("coding".into()), None, move |ctx| async move {
                let _ = other_entered_tx.send(());
                other_rx.await.unwrap();
                assert!(!ctx.token.is_cancelled(), "the other profile retains its original authority");
                let _ = other_done_tx.send(());
                Ok(jobs::CapabilityResult::Connection { models: vec![] })
            })
            .await
            .unwrap();
        other_entered_rx.await.unwrap();
        let update = ProfileUpdate {
            id: AgentProfileId::Personal,
            expected_revision: 1,
            instructions: "Replacement".into(),
            tools: Some(vec![]),
            approval_mode: agent_profiles::ApprovalMode::TaskApproval,
            provider: None,
            model: None,
        };
        let owner = runtime.clone();
        let save =
            tokio::spawn(async move { owner.update_agent_profile("review-source".into(), update, vec![]).await });
        tokio::time::timeout(Duration::from_secs(3), cancelled_rx).await.unwrap().unwrap();
        assert!(!save.is_finished());
        assert_eq!(db.with(|conn| agent_profiles::get(conn, AgentProfileId::Personal)).unwrap().revision, 1);
        assert!(runtime.check_profile_admission("personal").is_err());
        assert!(runtime.check_profile_admission("coding").is_ok());
        let refused_job = runtime
            .start_capability_job("fixture", Some("fresh-personal".into()), None, |_| async {
                panic!("a new capability must not enter the replacing profile")
            })
            .await;
        assert!(refused_job.unwrap_err().to_string().contains("profile is stopping"));
        let refused_run = runtime
            .start_run_owned(
                StartRunRequest {
                    run_id: "blocked-start".into(),
                    conversation_id: "fresh-personal".into(),
                    assistant_message_id: "blocked-answer".into(),
                    user_message: UserMessageInput {
                        id: "blocked-user".into(),
                        parent_id: None,
                        text: "Must not start".into(),
                        parts: None,
                    },
                    frontend_tools: vec![],
                    context: vec![],
                },
                Arc::new(crate::agent::events::VecSink::default()),
                "main",
            )
            .await;
        assert!(refused_run.unwrap_err().to_string().contains("profile is stopping"));
        if delete_review {
            db.with(|conn| conversations::delete(conn, "review-source")).unwrap();
        }
        let _ = release_tx.send(());
        let saved = tokio::time::timeout(Duration::from_secs(3), save).await.unwrap().unwrap();
        if delete_review {
            assert!(saved.is_err());
            assert_eq!(db.with(|conn| agent_profiles::get(conn, AgentProfileId::Personal)).unwrap().revision, 1);
        } else {
            assert_eq!(saved.unwrap().revision, 2);
            assert!(runtime.check_profile_admission("personal").is_ok());
        }
        let _ = other_tx.send(());
        tokio::time::timeout(Duration::from_secs(3), other_done_rx).await.unwrap().unwrap();
    }
}

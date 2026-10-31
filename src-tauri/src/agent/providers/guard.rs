//! A guard in front of each LLM provider, built on tokio-prompt-orchestrator's resilience
//! primitives.
//!
//! * [`CircuitBreaker`]: after several consecutive provider-health failures (network down,
//!   timeouts, server errors, provider-side throttling) requests stop for a while instead of
//!   making the user sit through retries against a provider that is plainly down. One breaker per
//!   provider, since an outage is not specific to a model.
//! * [`RateLimiterRegistry`]: a token bucket plus a sliding window per provider. It is a local
//!   seatbelt against runaway loops and surprise bills, not an emulation of the provider's quota,
//!   so the defaults are generous.
//!
//! The orchestrator's full pipeline (retrieve, assemble, inference, post-process, stream) is text
//! in, text out. This app's agent loop needs structured tool calls and an approval round-trip in
//! the middle of a stream, so only the primitives are used, not the pipeline.
//!
//! Errors that are the user's to fix (bad key, unknown model, malformed request) never count
//! against a provider: a wrong API key must not make the app declare OpenAI down.

use std::{collections::HashMap, future::Future, time::Duration};

use tokio_prompt_orchestrator::{
    enhanced::{circuit_breaker::CircuitBreakerError, CircuitBreaker, CircuitStatus},
    rate_limiter::{RateLimitError, RateLimiterConfig, RateLimiterRegistry},
};

use super::{ProviderError, ProviderErrorKind, ProviderId};
use crate::error::AppError;

#[derive(Debug, Clone)]
pub struct GuardConfig {
    pub enabled: bool,
    /// Consecutive provider-health failures that open the circuit.
    pub failure_threshold: usize,
    /// Success rate over the recent window needed to close it again after a probe.
    pub success_threshold: f64,
    /// How long the circuit stays open before a probe request is allowed (doubles after each
    /// failed probe, up to 64x).
    pub open_for: Duration,
    /// How many recent outcomes the success rate is computed over.
    pub window: usize,
    pub requests_per_minute: u32,
    pub tokens_per_minute: u64,
    /// Bucket capacity as a multiple of `tokens_per_minute`.
    pub burst_multiplier: f64,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            failure_threshold: 5,
            success_threshold: 0.6,
            open_for: Duration::from_secs(30),
            window: 10,
            requests_per_minute: 60,
            tokens_per_minute: 2_000_000,
            burst_multiplier: 2.0,
        }
    }
}

impl GuardConfig {
    pub fn disabled() -> Self {
        Self { enabled: false, ..Self::default() }
    }

    fn bucket_capacity(&self) -> u64 {
        (self.tokens_per_minute as f64 * self.burst_multiplier) as u64
    }
}

/// Whether a failed attempt says something about the provider's health (as opposed to the request).
pub fn counts_against_provider(error: &AppError) -> bool {
    matches!(
        error,
        AppError::Provider(ProviderError {
            kind: ProviderErrorKind::Network
                | ProviderErrorKind::Timeout
                | ProviderErrorKind::Server
                | ProviderErrorKind::Protocol
                | ProviderErrorKind::RateLimited { .. },
            ..
        })
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitState {
    Closed,
    /// Requests are being refused.
    Open,
    /// Probing: requests are let through to see whether the provider recovered.
    HalfOpen,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderHealth {
    pub provider: ProviderId,
    pub circuit: CircuitState,
    /// When the circuit is open: how long until a probe is allowed.
    pub retry_after: Option<Duration>,
    pub throttled_requests: u64,
}

pub struct ProviderGuard {
    config: GuardConfig,
    breakers: HashMap<ProviderId, CircuitBreaker>,
    limits: RateLimiterRegistry,
}

/// Why an attempt did not produce a result.
#[derive(Debug)]
pub enum GuardError {
    /// The guard refused to send anything (circuit open or paced). Retrying right away is pointless.
    Refused(ProviderError),
    /// The attempt ran and failed.
    Failed(AppError),
}

fn wait_message(what: &str, wait: Duration) -> ProviderError {
    // Round up so the message never promises a wait shorter than the real one.
    let secs = (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1);
    ProviderError::new(
        ProviderErrorKind::RateLimited { retry_after_secs: Some(secs) },
        format!("{what} Try again in about {secs} s."),
    )
}

impl ProviderGuard {
    pub fn new(config: GuardConfig) -> Self {
        let limits = RateLimiterRegistry::new();
        let mut breakers = HashMap::new();
        for provider in ProviderId::ALL {
            breakers.insert(
                provider,
                CircuitBreaker::new(config.failure_threshold.max(1), config.success_threshold, config.open_for)
                    .with_window_size(config.window.max(1)),
            );
            limits.register(
                provider.as_str().to_string(),
                RateLimiterConfig {
                    requests_per_minute: config.requests_per_minute.max(1),
                    tokens_per_minute: config.tokens_per_minute.max(1),
                    burst_multiplier: config.burst_multiplier.max(1.0),
                },
            );
        }
        Self { config, breakers, limits }
    }

    /// Admission control for one run: the local rate limit, and a fast refusal while the provider's
    /// circuit is open. `estimated_tokens` is a rough size of the request, clamped to what the
    /// bucket can ever hold so one large request cannot be refused forever.
    pub fn admit(&self, provider: ProviderId, estimated_tokens: u64) -> Result<(), ProviderError> {
        if !self.config.enabled {
            return Ok(());
        }
        let breaker = &self.breakers[&provider];
        if breaker.is_open_sync() {
            if let Some(wait) = breaker.retry_after_sync().filter(|w| !w.is_zero()) {
                return Err(self.open_error(provider, wait));
            }
        }
        let tokens = estimated_tokens.clamp(1, self.config.bucket_capacity().max(1));
        self.limits.check(provider.as_str(), tokens).map_err(|e| match e {
            RateLimitError::TokenBucketExhausted { retry_after_ms } => wait_message(
                "You are sending a lot of text to the model in a short time; the app is pacing requests to protect your quota.",
                Duration::from_millis(retry_after_ms),
            ),
            RateLimitError::WindowLimitExceeded { reset_at_ms } => wait_message(
                "You are sending requests very quickly; the app is pacing them to protect your quota.",
                Duration::from_millis(reset_at_ms),
            ),
            RateLimitError::UnknownModel(_) => ProviderError::protocol("internal error: no rate limiter for this provider"),
        })
    }

    fn open_error(&self, provider: ProviderId, wait: Duration) -> ProviderError {
        wait_message(
            &format!(
                "{} did not respond properly to the last few requests, so new ones are paused to avoid making things worse.",
                provider.label()
            ),
            wait,
        )
    }

    /// Run one attempt through the provider's circuit breaker. Only failures that say something
    /// about the provider's health are recorded as failures; any other outcome, including a user
    /// error such as a rejected key, counts as the provider having answered.
    pub async fn attempt<T, F, Fut>(&self, provider: ProviderId, run: F) -> Result<T, GuardError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, AppError>>,
    {
        if !self.config.enabled {
            return run().await.map_err(GuardError::Failed);
        }
        let outcome = self.breakers[&provider]
            .call(|| async {
                match run().await {
                    Err(e) if counts_against_provider(&e) => Err(e),
                    other => Ok(other),
                }
            })
            .await;
        match outcome {
            Ok(inner) => inner.map_err(GuardError::Failed),
            Err(CircuitBreakerError::Failed(e)) => Err(GuardError::Failed(e)),
            Err(CircuitBreakerError::Open) => {
                let wait = self.breakers[&provider].retry_after_sync().unwrap_or(self.config.open_for);
                Err(GuardError::Refused(self.open_error(provider, wait)))
            }
        }
    }

    pub async fn health(&self, provider: ProviderId) -> ProviderHealth {
        let breaker = &self.breakers[&provider];
        let circuit = match breaker.status().await {
            CircuitStatus::Closed => CircuitState::Closed,
            CircuitStatus::Open => CircuitState::Open,
            CircuitStatus::HalfOpen => CircuitState::HalfOpen,
        };
        let throttled_requests =
            self.limits.stats().into_iter().find(|(id, _)| id == provider.as_str()).map(|(_, n)| n).unwrap_or(0);
        ProviderHealth { provider, circuit, retry_after: breaker.retry_after_sync(), throttled_requests }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn fail(kind: ProviderErrorKind) -> AppError {
        ProviderError::new(kind, "boom").into()
    }

    fn config() -> GuardConfig {
        GuardConfig { failure_threshold: 3, open_for: Duration::from_millis(80), ..GuardConfig::default() }
    }

    /// Runs `n` attempts that fail with `kind`; returns how many actually reached the closure.
    async fn drive_failures(g: &ProviderGuard, p: ProviderId, kind: ProviderErrorKind, n: usize) -> usize {
        let calls = AtomicUsize::new(0);
        for _ in 0..n {
            let _ = g
                .attempt(p, || async {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err::<(), _>(fail(kind.clone()))
                })
                .await;
        }
        calls.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn repeated_provider_failures_open_the_circuit_and_stop_calling_the_provider() {
        let g = ProviderGuard::new(config());
        let reached = drive_failures(&g, ProviderId::OpenAi, ProviderErrorKind::Server, 10).await;
        assert_eq!(reached, 3, "after three failures nothing else may reach the provider");

        let calls = AtomicUsize::new(0);
        let err = g
            .attempt(ProviderId::OpenAi, || async {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, AppError>(())
            })
            .await
            .unwrap_err();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let GuardError::Refused(p) = &err else { panic!("expected a refusal, got {err:?}") };
        assert!(p.retry_after().is_some() && p.message.contains("OpenAI"), "{}", p.message);
        assert_eq!(g.health(ProviderId::OpenAi).await.circuit, CircuitState::Open);

        // The cheap pre-check refuses too, before any request is built.
        assert!(g.admit(ProviderId::OpenAi, 100).is_err());
    }

    #[tokio::test]
    async fn problems_that_are_the_users_to_fix_never_trip_the_circuit() {
        let g = ProviderGuard::new(config());
        for kind in [
            ProviderErrorKind::Auth,
            ProviderErrorKind::BadRequest,
            ProviderErrorKind::ModelNotFound,
            ProviderErrorKind::NotConfigured,
            ProviderErrorKind::Cancelled,
        ] {
            let reached = drive_failures(&g, ProviderId::OpenAi, kind.clone(), 6).await;
            assert_eq!(reached, 6, "{kind:?} must not count against the provider");
        }
        assert_eq!(g.health(ProviderId::OpenAi).await.circuit, CircuitState::Closed);
        assert!(g.admit(ProviderId::OpenAi, 100).is_ok());
    }

    #[tokio::test]
    async fn a_success_resets_the_run_of_failures() {
        let g = ProviderGuard::new(config());
        for _ in 0..4 {
            drive_failures(&g, ProviderId::Anthropic, ProviderErrorKind::Network, 2).await;
            g.attempt(ProviderId::Anthropic, || async { Ok::<_, AppError>(()) }).await.unwrap();
        }
        assert_eq!(g.health(ProviderId::Anthropic).await.circuit, CircuitState::Closed);
    }

    #[tokio::test]
    async fn providers_are_independent() {
        let g = ProviderGuard::new(config());
        drive_failures(&g, ProviderId::OpenAi, ProviderErrorKind::Timeout, 3).await;
        assert_eq!(g.health(ProviderId::OpenAi).await.circuit, CircuitState::Open);
        assert_eq!(g.health(ProviderId::Anthropic).await.circuit, CircuitState::Closed);
        assert!(g.admit(ProviderId::Anthropic, 100).is_ok());
        assert!(g.admit(ProviderId::OpenRouter, 100).is_ok());
    }

    #[tokio::test]
    async fn the_circuit_recovers_after_the_wait_when_the_provider_answers_again() {
        let g = ProviderGuard::new(config());
        drive_failures(&g, ProviderId::OpenRouter, ProviderErrorKind::Server, 3).await;
        assert!(g.admit(ProviderId::OpenRouter, 10).is_err());

        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(g.admit(ProviderId::OpenRouter, 10).is_ok(), "the probe is allowed once the wait is over");
        for _ in 0..3 {
            g.attempt(ProviderId::OpenRouter, || async { Ok::<_, AppError>(()) }).await.unwrap();
        }
        assert_eq!(g.health(ProviderId::OpenRouter).await.circuit, CircuitState::Closed);
    }

    #[tokio::test]
    async fn a_failed_probe_reopens_the_circuit() {
        let g = ProviderGuard::new(config());
        drive_failures(&g, ProviderId::OpenAi, ProviderErrorKind::Server, 3).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
        let reached = drive_failures(&g, ProviderId::OpenAi, ProviderErrorKind::Server, 1).await;
        assert_eq!(reached, 1, "the probe goes through");
        assert_eq!(g.health(ProviderId::OpenAi).await.circuit, CircuitState::Open);
    }

    #[test]
    fn the_request_rate_is_limited_per_provider() {
        let g = ProviderGuard::new(GuardConfig { requests_per_minute: 2, ..GuardConfig::default() });
        assert!(g.admit(ProviderId::OpenAi, 10).is_ok());
        assert!(g.admit(ProviderId::OpenAi, 10).is_ok());
        let err = g.admit(ProviderId::OpenAi, 10).unwrap_err();
        assert!(err.retry_after().is_some_and(|d| d.as_secs() >= 1), "{err:?}");
        assert!(err.message.contains("pacing"), "{}", err.message);
        // Another provider has its own allowance.
        assert!(g.admit(ProviderId::Anthropic, 10).is_ok());
    }

    #[test]
    fn the_token_rate_is_limited_and_one_huge_request_cannot_be_refused_forever() {
        let g = ProviderGuard::new(GuardConfig {
            tokens_per_minute: 1000,
            burst_multiplier: 1.0,
            requests_per_minute: 1000,
            ..GuardConfig::default()
        });
        // Larger than the bucket: clamped, so the first one is admitted...
        assert!(g.admit(ProviderId::OpenAi, 5_000_000).is_ok());
        // ...and the bucket is then empty.
        let err = g.admit(ProviderId::OpenAi, 500).unwrap_err();
        assert!(err.retry_after().is_some(), "{err:?}");
    }

    #[tokio::test]
    async fn a_disabled_guard_never_interferes() {
        let g = ProviderGuard::new(GuardConfig { requests_per_minute: 1, ..GuardConfig::disabled() });
        for _ in 0..20 {
            assert!(g.admit(ProviderId::OpenAi, u64::MAX).is_ok());
        }
        let reached = drive_failures(&g, ProviderId::OpenAi, ProviderErrorKind::Server, 20).await;
        assert_eq!(reached, 20);
    }

    #[test]
    fn only_provider_health_failures_are_counted() {
        for kind in [
            ProviderErrorKind::Network,
            ProviderErrorKind::Timeout,
            ProviderErrorKind::Server,
            ProviderErrorKind::Protocol,
            ProviderErrorKind::RateLimited { retry_after_secs: None },
        ] {
            assert!(counts_against_provider(&fail(kind.clone())), "{kind:?}");
        }
        assert!(!counts_against_provider(&fail(ProviderErrorKind::Auth)));
        assert!(!counts_against_provider(&AppError::InvalidInput("x".into())));
    }
}

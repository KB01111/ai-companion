# Final review fix wave

Scope: both Important findings and the isolated-vault wording correction from final-review.md. Read approved plan and TDD, Ponytail, verification, Context7 and implementer instructions. No frontend source changes, provider calls, GUI control, release linking, vault writes or publication.

Design investigation: frontend futures are directly dropped by the biased outer cancellation select; SQLite blocking work survives, but its error continuation does not. A dispatched-action drop guard can synchronously preserve uncertainty through this cancellation without waiting for an absent UI. Native owned work remains unchanged. Exit must observe active runs before pending answers once admission is sealed, because finalization publishes pending before removing active.

Status: implementation and verification complete; committing this focused wave. Controller-owned progress ledger is excluded.

## RED evidence (progressive)

All Rust commands below run from `src-tauri` with `CARGO_TARGET_DIR=D:/D-Projekt/KB-LLM/src-tauri/target`, prefixed by `rtk`.

- `cargo test --lib cancellation_tests -- --nocapture`: 3 passed, 2 failed. Exit regression reached the real three-second deadline and failed with `exit must refuse an answer published between lifecycle observations`. A test-only observation callback deterministically publishes a failed final save and removes the active run between the readiness observations. The updated fixture invokes real `retain_final` with an injected SQLite finalization trigger failure.
- Frontend unit setup initially returned early because its assistant checkpoint referenced a missing user message; corrected fixture by adding that user row. This initial setup failure is not claimed as behavioral RED.
- `cargo test --test runtime cancelling_while_the_ui_is_working -- --nocapture`: 0 passed, 1 failed, 43 filtered; expected `RunFailed` with uncertain outcome, existing behavior emitted cancellation instead. Test also requires saved error state, no provider replay, bounded completion without a UI reply, and rejection of late replies.
- Corrected-fixture `cargo test --lib cancellation_tests -- --nocapture`: **3 passed, 2 failed**, 174 filtered, 3.04s. Both failures are now behavioral: `dropping the audit continuation must retain uncertain outcome` and `exit must refuse an answer published between lifecycle observations` (RTK log `1793488629_cargo_test.log`). The frontend future is manually polled after receiving an outcome while SQLite is held by a channel barrier; dropping it deterministically loses the old error continuation.

## Implementation

- Exit now reads active count before pending after admission is sealed. A nonzero observed active count refuses exit even when that run completes immediately afterward; a zero count guarantees every failed final save was already published.
- A scoped frontend dispatch guard synchronously records the existing uncertain-action warning if cancellation, timeout, or a dropped stream removes the continuation before the post-action audit completes. The normal audit error path retains the original database error. Successful durable audits disarm the guard. No replay, rollback, new UI wait, or change to native owned-work draining.
- Corrected qualification wording: public fake values are written/read/deleted only in generated isolated E2E credential services; default-vault namespace is not mutated.

## GREEN evidence (progressive)

- `cargo fmt` succeeded.
- `cargo test --lib cancellation_tests -- --nocapture`: **5 passed**, 174 filtered, 3.07s. Both deterministic final-review regressions now pass alongside the existing admission/data-change/cancellation tests.
- `cargo test --test runtime cancelling_while_the_ui_is_working -- --nocapture`: **1 passed**, 43 filtered, 0.07s. Cancellation with no UI reply completes inside the two-second bound, persists the uncertain-outcome error, rejects late UI results and makes only one mock-provider request.
- `cargo nextest run`: **245 passed, 4 skipped**, 8 binaries, 18.243s. This includes all normal runtime/frontend/native ownership regression suites; opt-in tests were not enabled.
- `cargo fmt -- --check`: exit 0.
- `cargo clippy --all-targets --all-features -- -D warnings`: exit 0, `No issues found`.
- `git diff --check`: exit 0.

## Files and self-review

- `src-tauri/src/agent/runtime/mod.rs`: ordering fix, frontend dispatched-action guard, two deterministic unit regressions. The deadline observation callback is `cfg(test)` only and absent from production builds. It coordinates real failed finalization rather than relying on repeated timing races. The frontend test polls the real action into a channel-blocked SQLite audit and drops the future; no source-string assertions or real UI/provider effects.
- `src-tauri/tests/runtime.rs`: updated cancellation integration contract, saved warning, no replay and bounded missing-UI behavior.
- `docs/release-qualification.md`: accurate isolated fake-vault description.
- This report records the RED/GREEN evidence. Controller progress ledger is intentionally excluded.

Self-review found no unrelated changes. Existing final-save transaction/retry/admission, native blocking-work drain, settings queues, workspace leases, context trimming, data recovery and frontend authority are unchanged. Existing frontend success/failure round trips and native audit cancellation regressions pass in the full suite.

## Limits and remaining owner gates

No frontend source changed, so frontend suites were not duplicated. No release linking, desktop/E2E launch, real provider call, OS vault mutation, default-user data change, push, merge or publication was performed. The four skipped tests remain opt-in credential-store/live-provider/slow isolation qualifications. Controller must rebuild and test the amended release candidate; pre-fix GUI/CPU evidence is not final-source acceptance.

Cancellation or timeout after dispatch can conservatively report uncertainty even if the UI action or SQLite write completed but its acknowledgment was lost. This is intentional: it preserves the warning without replaying an action or waiting for an absent UI. It does not roll back a committed interface action.

Not production qualified: hosted billing/final-source execution, two strict notice provenance blockers, real Authenticode/updater signing, live providers, signed installed lifecycle/update acceptance, and remaining hardware/accessibility/native qualification remain owner/controller gates.

# Local data and recovery

Settings → About → Data and recovery offers readable conversation export, SQLite backup,
restore, reset, and diagnostics. File selection and confirmation belong to native dialogs.
Exports and backups are unencrypted. Protect them as you would your conversations.
Backups contain conversations, message branches, settings, and operational records; saved API
keys stay in Windows Credential Manager. Diagnostics contain app/WebView/OS/schema versions,
the resolved data folder, and error codes with error descriptions removed. They contain no
prompts, responses, file contents, credentials, or raw provider errors.

History loads 50 conversations per page in descending last activity order, with ID as a stable
tie break. Search examines all stored conversations and message text and has its own pages.
Conversations are kept until explicit deletion. Operational runs, tools, approvals, and audit
records older than 90 days are pruned at startup after interrupted runs have been reconciled,
and every 24 hours while the app remains open. Missed daily sweeps are skipped after sleep;
there is no catch-up burst. A failed sweep retries the next day and records only an error code.
Deleting a conversation transactionally deletes its messages and owned operational records.

## Backup and restore

Backups use SQLite's online backup API, including committed WAL data. They are validated and
flushed to a temporary sibling before an atomic replacement. Saving over the active app data
folder is refused. Restore validates SQLite integrity, supported schema version, and required
tables before staging `restore-pending.sqlite` in the resolved profile. Nothing replaces the
current database while the app is running. Stop active responses and save or discard retained
answers first. The native runtime rejects a replacement while a run or unsaved answer exists.

At restart, the staged copy is upgraded if needed and workspace paths/approvals are cleared.
The current database is kept as `pre-restore.sqlite`, then the validated copy replaces
`companion.db`. Select workspace folders again before using file tools. One pre-restore copy is
kept; a later restore replaces that copy. A flushed `restore-transaction.json` identifies the
staged and prepared images before installation. Interrupted installation resumes from that record;
an already-installed image only needs cleanup, so retries never recapture the recovery copy.
The transaction record is removed after the pending files. If cleanup is blocked, close other apps
using the data folder and restart before choosing another backup. Before schema upgrades, `pre-upgrade.sqlite` keeps a
consistent copy of the previous schema. A later upgrade first moves the earlier copy aside as
`pre-upgrade-<unix_ms>.sqlite` (the three newest are kept), so it is never overwritten; reset deletes all of them.
Future schema versions are refused.

If the primary database is corrupt or newer than this app supports, startup shows a native
recovery dialog and preserves the data. Choose a valid SQLite backup to stage recovery and
restart, or cancel and install a compatible newer app. No empty or in-memory replacement is
silently substituted. Failed validation leaves the original database unchanged. A malformed
staged copy also enters this recovery flow; choosing another valid backup replaces the stage.
For corrupt/newer primaries, the recovery copy preserves the original bytes and any WAL/SHM
sidecars; keep those together for manual repair. If recovery cannot proceed because of a locked
file, close other instances and retry. Never delete the only copy of your database.

Reset requires native confirmation and restarts into a fresh database. It clears conversations,
settings, model cache, operational records, internal recovery copies, and sandbox scratch data.
Saved API keys are kept unless the explicit delete-credentials option is selected. External
exports/backups are not reset.

## Isolated test and portable profiles

`HELIOS_AI_DATA_DIR` must be an absolute folder. SQLite, recovery files, scratch data,
App Info, and diagnostics all use that resolved folder. This variable alone does **not**
isolate Windows credentials.

For tests that save or delete keys, also set `HELIOS_AI_CREDENTIAL_NAMESPACE` **before app
launch** to a unique 1–80 character ASCII letter/digit/hyphen/underscore value. The service is
`ai-companion:profile:<namespace>` and accounts are `provider:openai:api-key`,
`provider:anthropic:api-key`, and `provider:openrouter:api-key`. Missing isolated keys never fall
back to the user's default service. An invalid namespace fails startup. With the variable
absent, the existing `ai-companion` service remains unchanged.

Clean up by removing each provider key through the app while that same isolated namespace is
active, or use confirmed Reset with the delete-credentials option in that isolated process.
After exiting, remove only the test's owned temporary profile. Do not execute reset, restore,
or credential cleanup against the actual default user profile in automated tests.

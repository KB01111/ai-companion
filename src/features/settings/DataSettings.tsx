import { useAuiState } from "@assistant-ui/react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";

import { Field } from "./Field";
import { SettingsGroup } from "./SettingsGroup";

export function DataSettings() {
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const [deleteCredentials, setDeleteCredentials] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [failed, setFailed] = useState(false);
  async function run(action: () => Promise<boolean>) {
    setBusy(true);
    setMessage("");
    setFailed(false);
    try {
      if (await action()) setMessage("Saved successfully.");
    } catch (error) {
      setFailed(true);
      setMessage(errorMessage(error));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div aria-label="Data and recovery" role="group" className="space-y-6 pb-4">
      {message && (
        <p
          role={failed ? "alert" : "status"}
          className={
            failed
              ? "rounded-lg border border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive"
              : "rounded-lg border border-success/30 bg-success/10 px-3 py-2 text-xs text-success"
          }
        >
          {message}
        </p>
      )}
      <SettingsGroup
        title="Export"
        description="Conversations stay until you delete them. Operational records expire after 90 days. Exports are unencrypted."
      >
        <Field
          id="export-conversation"
          label="This conversation"
          hint={id ? "Save the open conversation as a file." : "Open a conversation to export it."}
          control={
            <Button
              size="sm"
              variant="outline"
              disabled={busy || !id}
              onClick={() => void run(() => api.exportConversation(id!))}
            >
              Export current conversation
            </Button>
          }
        />
        <Field
          id="export-diagnostics"
          label="Diagnostics"
          hint="Versions and error codes, with error details removed for privacy."
          control={
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void run(api.exportDiagnostics)}
            >
              Export diagnostics
            </Button>
          }
        />
      </SettingsGroup>
      <SettingsGroup title="Backup" description="Backups are unencrypted.">
        <Field
          id="backup-data"
          label="Back up everything"
          hint="A complete ZIP with settings and attachments, never saved API keys."
          control={
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void run(api.backupData)}
            >
              Back up data
            </Button>
          }
        />
        <Field
          id="restore-data"
          label="Restore a backup"
          hint="Validates the backup, restarts the app, clears workspace access, and keeps one pre-restore recovery copy. Save or discard unsaved answers first. Legacy SQLite backups can still be restored."
          control={
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              onClick={() => void run(api.restoreData)}
            >
              Restore backup…
            </Button>
          }
        />
      </SettingsGroup>
      <SettingsGroup title="Reset">
        <Field
          id="reset-data"
          label="Reset app data"
          hint="Deletes your conversations and settings from this device."
          control={
            <Button
              size="sm"
              variant="destructive"
              disabled={busy}
              onClick={() => void run(() => api.resetData(deleteCredentials))}
            >
              Reset app data…
            </Button>
          }
        >
          <label className="flex items-center gap-2 text-xs text-muted-foreground">
            <input
              type="checkbox"
              checked={deleteCredentials}
              disabled={busy}
              onChange={(e) => setDeleteCredentials(e.target.checked)}
            />
            Also delete saved API keys when resetting
          </label>
        </Field>
      </SettingsGroup>
    </div>
  );
}

import { useAuiState } from "@assistant-ui/react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";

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
    <section aria-label="Data and recovery" className="space-y-3 py-3 text-sm">
      <h3 className="font-medium">Data and recovery</h3>
      <p className="text-xs text-muted-foreground">
        Conversations stay until you delete them. Operational records expire after 90 days. Exports
        and backups are unencrypted. Complete ZIP backups include settings and attachments, never
        saved API keys. Legacy SQLite backups can still be restored.
      </p>
      <div className="flex flex-wrap gap-2">
        <Button
          size="sm"
          variant="outline"
          disabled={busy || !id}
          onClick={() => void run(() => api.exportConversation(id!))}
        >
          Export current conversation
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => void run(api.backupData)}
        >
          Back up data
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => void run(api.restoreData)}
        >
          Restore backup…
        </Button>
        <Button
          size="sm"
          variant="outline"
          disabled={busy}
          onClick={() => void run(api.exportDiagnostics)}
        >
          Export diagnostics
        </Button>
      </div>
      <p className="text-xs text-muted-foreground">
        Restore validates the backup, restarts the app, clears workspace access, and keeps one
        pre-restore recovery copy. Save or discard unsaved answers first. Diagnostics contain
        versions and error codes, with error details removed for privacy.
      </p>
      <label className="flex items-center gap-2 text-xs">
        <input
          type="checkbox"
          checked={deleteCredentials}
          disabled={busy}
          onChange={(e) => setDeleteCredentials(e.target.checked)}
        />
        Also delete saved API keys when resetting
      </label>
      <Button
        size="sm"
        variant="destructive"
        disabled={busy}
        onClick={() => void run(() => api.resetData(deleteCredentials))}
      >
        Reset app data…
      </Button>
      {message && (
        <p
          role={failed ? "alert" : "status"}
          className={failed ? "text-xs text-destructive" : "text-xs text-success"}
        >
          {message}
        </p>
      )}
    </section>
  );
}

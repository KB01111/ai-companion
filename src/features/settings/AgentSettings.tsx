import { Switch } from "@/components/ui/switch";
import { notify } from "@/features/notices/notice-store";
import { errorMessage } from "@/lib/tauri";
import { Field } from "./Field";
import { updateSettings, useSettings } from "./settings-store";

export function AgentSettings() {
  const settings = useSettings();
  const change = (patch: Parameters<typeof updateSettings>[0]) => {
    void updateSettings(patch).catch((error: unknown) => notify("error", errorMessage(error)));
  };
  return (
    <div className="divide-y">
      <Field
        id="agent-prime"
        label="Agent runtime"
        hint="Prime runs chat, companion, voice and explicitly configured schedules."
      >
        <p role="status">Prime (Rust)</p>
        <p className="text-xs text-muted-foreground">
          Your history, credentials, workspace grants and approvals stay in Helios. Interrupted
          legacy results remain available for inspection; continuing starts a fresh Prime run.
        </p>
      </Field>
      <Field
        id="web-search-enabled"
        label="Allow web search"
        hint="Lets the assistant ask to search the web or read a public page. You approve every request, and private or local addresses are always blocked. Needs a Tavily key under Providers."
        control={
          <Switch
            id="web-search-enabled"
            checked={settings.webSearchEnabled}
            onCheckedChange={(value) => change({ webSearchEnabled: value })}
          />
        }
      />
    </div>
  );
}

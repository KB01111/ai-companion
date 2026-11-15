import { useState } from "react";
import type { AgentProfile, ApprovalMode, ContextAction } from "@/bindings";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";

export function ProfileEditor({
  profile,
  tools,
  busy,
  save,
}: {
  profile: AgentProfile;
  tools: readonly string[];
  busy: boolean;
  save: (action: ContextAction) => Promise<unknown>;
}) {
  const [instructions, setInstructions] = useState(profile.instructions);
  const [mode, setMode] = useState(profile.approvalMode);
  const [grants, setGrants] = useState(profile.tools);
  const [provider, setProvider] = useState(profile.provider ?? "");
  const [model, setModel] = useState(profile.model ?? "");
  const available = [...new Set([...tools, ...(grants ?? [])])].sort();
  return (
    <section className="space-y-3 border-t pt-3" aria-label={`${profile.name} profile settings`}>
      <h3 className="font-medium">{profile.name} profile</h3>
      <p className="text-xs text-muted-foreground">
        Saving stops this profile’s active tasks before replacing its settings. Conversation model
        choices take precedence over these defaults.
      </p>
      <label className="grid gap-1">
        Profile instructions
        <Textarea
          value={instructions}
          maxLength={16000}
          onChange={(event) => setInstructions(event.target.value)}
        />
      </label>
      <label className="grid gap-1">
        Approval mode
        <select value={mode} onChange={(event) => setMode(event.target.value as ApprovalMode)}>
          <option value="review-each-action">Review each action</option>
          <option value="task-approval">Task approval</option>
          <option value="full-accept">Full accept</option>
        </select>
      </label>
      <p className="text-xs text-muted-foreground">
        Applying changes to the original repository, pushing, publishing, approving memories, and
        expanding grants always require your explicit action.
      </p>
      {mode !== "review-each-action" && (
        <p role="note" className="text-xs text-muted-foreground">
          This mode also covers computer use:{" "}
          {mode === "full-accept"
            ? "the assistant may operate apps and browser pages on this computer without asking."
            : "after you approve the first action, the assistant may keep operating apps and browser pages for the rest of that task."}{" "}
          You can stop a run at any time.
        </p>
      )}
      <label className="flex items-center gap-2">
        <input
          type="checkbox"
          checked={grants === null}
          onChange={(event) => setGrants(event.target.checked ? null : [])}
        />
        Use available host tool grants
      </label>
      {grants !== null && (
        <fieldset className="flex max-h-40 flex-wrap gap-3 overflow-y-auto">
          <legend className="sr-only">Profile tool grants</legend>
          {available.map((name) => (
            <label className="flex items-center gap-1 text-xs" key={name}>
              <input
                type="checkbox"
                checked={grants.includes(name)}
                onChange={(event) =>
                  setGrants(
                    event.target.checked
                      ? [...grants, name]
                      : grants.filter((tool) => tool !== name),
                  )
                }
              />
              {name}
            </label>
          ))}
        </fieldset>
      )}
      <div className="grid grid-cols-2 gap-2">
        <label className="grid gap-1">
          Default provider (optional)
          <Input
            value={provider}
            maxLength={200}
            onChange={(event) => setProvider(event.target.value)}
          />
        </label>
        <label className="grid gap-1">
          Default model (optional)
          <Input value={model} maxLength={200} onChange={(event) => setModel(event.target.value)} />
        </label>
      </div>
      <Button
        disabled={busy}
        onClick={() =>
          void save({
            type: "saveProfile",
            profile: {
              id: profile.id,
              expectedRevision: profile.revision,
              instructions,
              tools: grants,
              approvalMode: mode,
              provider: provider.trim() || null,
              model: model.trim() || null,
            },
          })
        }
      >
        Save profile settings and grants
      </Button>
    </section>
  );
}

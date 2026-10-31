import { KeyRound, Sparkles } from "lucide-react";

import { Button } from "@/components/ui/button";
import { useProviders } from "@/features/settings/providers-store";
import { useSettings } from "@/features/settings/settings-store";
import { openSettings } from "@/features/window-controls/window-state";

/** Empty-conversation state. Doubles as first-run onboarding while no provider has a key. */
export function Welcome() {
  const providers = useProviders();
  const { shortcut } = useSettings();
  const ready = providers.some((p) => p.hasKey);

  return (
    <div className="animate-enter mx-auto flex max-w-sm flex-col items-center gap-3 py-8 text-center">
      <div
        aria-hidden
        className="grid size-12 place-items-center rounded-2xl border bg-card/70 shadow-soft"
        style={{
          backgroundImage:
            "radial-gradient(circle at 30% 25%, color-mix(in oklch, var(--aurora-1) 55%, transparent), transparent 60%), radial-gradient(circle at 75% 80%, color-mix(in oklch, var(--aurora-2) 55%, transparent), transparent 60%)",
        }}
      >
        <Sparkles className="size-5 text-foreground/90" />
      </div>
      <h2 className="text-lg font-semibold tracking-tight">How can I help?</h2>
      {ready ? (
        <p className="text-sm text-muted-foreground">
          Ask anything. Press{" "}
          <kbd className="rounded border bg-muted px-1.5 py-0.5 font-mono text-[11px]">
            {shortcut}
          </kbd>{" "}
          from any app to bring me back.
        </p>
      ) : (
        <>
          <p className="text-sm text-muted-foreground">
            Connect an AI provider to get started. Your API key is stored in Windows Credential
            Manager and never leaves this device except to call the provider.
          </p>
          <Button size="sm" onClick={() => openSettings("providers")}>
            <KeyRound /> Add an API key
          </Button>
        </>
      )}
    </div>
  );
}

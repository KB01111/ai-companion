import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { SparkleIcon as Sparkles } from "@phosphor-icons/react/dist/csr/Sparkle";
import { Button } from "@/components/ui/button";
import {
  refreshProviders,
  useProviders,
  useProviderLoadState,
} from "@/features/settings/providers-store";
import { openSettings } from "@/features/window-controls/window-state";

export function Welcome() {
  const providers = useProviders();
  const load = useProviderLoadState();
  const ready = providers.some((p) => p.hasKey);
  return (
    <div className="animate-enter mx-auto flex w-full max-w-md flex-col items-center gap-4 px-3 py-10 text-center">
      <div
        aria-hidden
        className="grid size-14 place-items-center rounded-2xl border bg-card shadow-soft"
        style={{
          backgroundImage:
            "radial-gradient(circle at 25% 20%, color-mix(in oklch, var(--aurora-1) 20%, transparent), transparent 65%),radial-gradient(circle at 80% 85%, color-mix(in oklch, var(--aurora-2) 22%, transparent), transparent 65%)",
        }}
      >
        <Sparkles className="size-6 text-foreground/90" />
      </div>
      <div>
        <p className="mb-2 text-[11px] font-medium tracking-[0.16em] text-muted-foreground uppercase">
          A little space to think
        </p>
        <h2 className="text-2xl font-semibold tracking-tight">How can I help?</h2>
      </div>
      {load.error ? (
        <>
          <p role="alert" className="text-sm text-destructive">
            {load.error}
          </p>
          <Button
            size="sm"
            variant="outline"
            onClick={() => void refreshProviders().catch(() => undefined)}
          >
            Try again
          </Button>
        </>
      ) : load.loading && providers.length === 0 ? (
        <p role="status" className="text-sm text-muted-foreground">
          Loading your providers…
        </p>
      ) : ready ? (
        <p className="max-w-xs text-sm leading-6 text-muted-foreground">
          A question, an idea, a project. Start here, or call up the companion from any app with
          your activation shortcut.
        </p>
      ) : (
        <>
          <p className="max-w-xs text-sm leading-6 text-muted-foreground">
            Connect an AI provider to begin. Choose your own model and keep your conversations on
            this device.
          </p>
          <Button
            className="mt-1 rounded-lg px-4"
            size="sm"
            onClick={() => openSettings("providers")}
          >
            <KeyRound />
            Add an API key
          </Button>
          <p className="text-[11px] text-muted-foreground">
            Your key is stored in Windows Credential Manager.
          </p>
        </>
      )}
    </div>
  );
}

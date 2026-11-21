import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { LogoTile } from "@/components/brand/Logo";
import { Button } from "@/components/ui/button";
import {
  refreshProviders,
  useProviders,
  useProviderLoadState,
} from "@/features/settings/providers-store";
import { openSettings } from "@/features/window-controls/window-state";

import { greeting } from "./greeting";
import { StarterPrompts } from "./StarterPrompts";

export function Welcome() {
  const providers = useProviders();
  const load = useProviderLoadState();
  const ready = providers.some((p) => p.hasKey);
  return (
    <div className="stagger mx-auto flex w-full max-w-xl flex-col items-center gap-5 px-3 py-10 text-center">
      <div className="border-border/70 bg-card/60 dark:border-white/[0.08] dark:bg-[#0F1623]/80 relative flex items-center justify-center rounded-2xl border p-1.5 shadow-md backdrop-blur-md">
        <LogoTile intro interactive className="size-12 rounded-xl" />
      </div>
      <h2 className="text-[1.75rem] leading-tight font-light tracking-tight">
        {greeting(new Date().getHours())}{" "}
        <span className="text-muted-foreground">How can I help?</span>
      </h2>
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
        <StarterPrompts />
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

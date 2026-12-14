import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { HeliosOrb } from "@/components/brand/HeliosOrb";
import { Button } from "@/components/ui/button";
import { TextReveal } from "@/components/ui/text-reveal";
import {
  refreshProviders,
  useProviders,
  useProviderLoadState,
} from "@/features/settings/providers-store";
import { openSettings } from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { cn } from "@/lib/utils";

import { greeting } from "./greeting";

export function Welcome() {
  const providers = useProviders();
  const load = useProviderLoadState();
  const ready = providers.some((p) => p.hasKey);
  const compact = windowRole() === "companion";
  return (
    <div
      className={cn(
        "flex w-full flex-col items-center text-center",
        compact ? "gap-3" : "gap-4 pb-2",
      )}
    >
      {!compact && <HeliosOrb className="w-16" />}
      <h2
        className={cn(
          "text-balance leading-tight font-semibold tracking-[-0.03em]",
          compact ? "text-2xl" : "text-[2rem]",
        )}
      >
        <TextReveal text={compact ? "How can I help?" : greeting(new Date().getHours())} />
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
      ) : ready ? null : (
        <>
          <p className="max-w-md text-sm leading-6 text-muted-foreground">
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
          <p className="text-caption text-muted-foreground">
            Your key is stored in Windows Credential Manager.
          </p>
        </>
      )}
    </div>
  );
}

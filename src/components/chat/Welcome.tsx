import { KeyIcon as KeyRound } from "@phosphor-icons/react/dist/csr/Key";
import { HeliosOrb } from "@/components/brand/HeliosOrb";
import { LogoTile } from "@/components/brand/Logo";
import { Button } from "@/components/ui/button";
import { BlurredText } from "@/components/ui/streaming-text";
import {
  refreshProviders,
  useProviders,
  useProviderLoadState,
} from "@/features/settings/providers-store";
import { openSettings } from "@/features/window-controls/window-state";
import { windowRole } from "@/features/window-controls/window-role";
import { cn } from "@/lib/utils";

import { greeting } from "./greeting";
import { StarterPrompts } from "./StarterPrompts";

export function Welcome() {
  const providers = useProviders();
  const load = useProviderLoadState();
  const ready = providers.some((p) => p.hasKey);
  // The companion is a quick question, not a home screen: the dot already is the mascot, so the
  // welcome is just the greeting, the question and the starters.
  const compact = windowRole() === "companion";
  return (
    <div className={cn("stagger flex w-full flex-col items-start", compact ? "gap-3" : "gap-4")}>
      {!compact && <HeliosOrb className="w-[4.5rem]" />}
      <div className="flex items-center gap-2.5 text-sm font-medium text-muted-foreground">
        {!compact && <LogoTile intro interactive className="size-8" />}
        {greeting(new Date().getHours())}
      </div>
      <BlurredText
        as="h2"
        text="How can I help?"
        delayChildren={0.12}
        className={cn(
          "leading-[1.12] font-medium tracking-[-0.045em]",
          compact ? "text-[1.625rem]" : "text-[clamp(1.75rem,5cqw,2.75rem)]",
        )}
      />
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

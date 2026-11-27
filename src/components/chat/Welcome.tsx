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
    <div className="stagger flex w-full flex-col items-start gap-4">
      <div className="flex items-center gap-2.5 text-sm font-medium text-muted-foreground">
        <LogoTile intro interactive className="size-8" />
        {greeting(new Date().getHours())}
      </div>
      <h2 className="text-[clamp(1.75rem,5cqw,2.75rem)] leading-[1.12] font-medium tracking-[-0.045em]">
        How can I help?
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

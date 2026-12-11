import { SparkleIcon } from "@phosphor-icons/react/dist/csr/Sparkle";
import { StethoscopeIcon } from "@phosphor-icons/react/dist/csr/Stethoscope";

import { Button } from "@/components/ui/button";
import { PageFrame } from "@/features/workspace/PageFrame";

import { DeployTaskCard } from "./DeployTaskCard";
import { DokployConnectCard } from "./DokployConnectCard";
import { ASSIST_ACTIONS } from "./devops-prompts";
import { hasEnabledDokployTools } from "./dokploy";
import { useDevopsLaunch } from "./use-devops-thread";
import { useDokployConnection } from "./use-dokploy-connection";

/** Ready-made questions for the DevOps assistant. Each starts a chat; nothing changes unasked. */
export function DevOpsPage() {
  const { connection, error, refresh } = useDokployConnection();
  const { launch, busy } = useDevopsLaunch();
  const ready = connection.state === "ready";
  return (
    <PageFrame
      label="DevOps"
      title="DevOps"
      description="Ask your assistant to diagnose, audit and plan work on your server."
      icon={StethoscopeIcon}
    >
      {!ready && <DokployConnectCard connection={connection} onChanged={refresh} />}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      <DeployTaskCard />
      <ul aria-label="DevOps actions" className="grid gap-3 @min-[42rem]/page:grid-cols-2">
        {ASSIST_ACTIONS.map((action) => (
          <li
            key={action.id}
            className="flex flex-col justify-between gap-4 rounded-xl border bg-card p-4"
          >
            <div className="space-y-1">
              <h2 className="text-sm font-semibold">{action.title}</h2>
              <p className="text-xs leading-5 text-muted-foreground">{action.description}</p>
            </div>
            <div>
              <Button
                size="sm"
                variant="outline"
                disabled={
                  busy ||
                  (action.tools.length > 0 &&
                    (!ready || !hasEnabledDokployTools(connection.connector, ...action.tools)))
                }
                onClick={() => launch({ kind: "assist", label: action.title }, action.prompt)}
              >
                <SparkleIcon /> Ask AI
              </Button>
            </div>
          </li>
        ))}
      </ul>
    </PageFrame>
  );
}

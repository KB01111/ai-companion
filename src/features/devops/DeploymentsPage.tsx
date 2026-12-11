import { useMemo } from "react";
import { ArrowsClockwiseIcon } from "@phosphor-icons/react/dist/csr/ArrowsClockwise";
import { RocketLaunchIcon } from "@phosphor-icons/react/dist/csr/RocketLaunch";
import { SparkleIcon } from "@phosphor-icons/react/dist/csr/Sparkle";
import { StethoscopeIcon } from "@phosphor-icons/react/dist/csr/Stethoscope";

import { Badge, type BadgeTone } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { PageFrame } from "@/features/workspace/PageFrame";

import { DeployTaskCard } from "./DeployTaskCard";
import { DokployConnectCard } from "./DokployConnectCard";
import { deployPrompt, diagnosePrompt, SYNC_PROMPT } from "./devops-prompts";
import { useDevops } from "./devops-store";
import {
  hasEnabledDokployTools,
  summarizeServices,
  type DeploymentStatus,
  type ServiceSummary,
} from "./dokploy";
import { ago } from "./format";
import { useDevopsLaunch } from "./use-devops-thread";
import { useDokployConnection } from "./use-dokploy-connection";

const STATUS: Record<DeploymentStatus, readonly [BadgeTone, string]> = {
  done: ["done", "Succeeded"],
  running: ["live", "Deploying"],
  queued: ["warn", "Queued"],
  error: ["fail", "Failed"],
  cancelled: ["off", "Cancelled"],
};

function Stat({ label, value }: { label: string; value: number }) {
  return (
    <div className="rounded-xl border bg-card px-4 py-3">
      <p className="text-2xl font-semibold tabular-nums">{value}</p>
      <p className="text-xs text-muted-foreground">{label}</p>
    </div>
  );
}

function ServiceRow({
  service,
  busy,
  canDeploy,
  canDiagnose,
  onDeploy,
  onDiagnose,
}: {
  service: ServiceSummary;
  busy: boolean;
  canDeploy: boolean;
  canDiagnose: boolean;
  onDeploy: () => void;
  onDiagnose: () => void;
}) {
  const [tone, text] = STATUS[service.latest.status];
  return (
    <li className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
      <div className="min-w-0 flex-1 space-y-0.5">
        <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
          <p className="min-w-0 truncate text-sm font-medium">{service.name}</p>
          <Badge dot tone={tone}>
            {text}
          </Badge>
        </div>
        <p className="truncate text-xs text-muted-foreground">
          {service.kind === "compose" ? "Compose stack" : "Application"} ·{" "}
          {ago(service.latest.createdAt)} · {service.latest.title}
          {service.failed > 0 && ` · ${service.failed} failed of ${service.total}`}
        </p>
      </div>
      <div className="flex gap-1.5">
        {service.latest.status === "error" && (
          <Button size="sm" variant="ghost" disabled={busy || !canDiagnose} onClick={onDiagnose}>
            <StethoscopeIcon /> Diagnose
          </Button>
        )}
        <Button size="sm" variant="outline" disabled={busy || !canDeploy} onClick={onDeploy}>
          <RocketLaunchIcon /> Redeploy
        </Button>
      </div>
    </li>
  );
}

export function DeploymentsPage() {
  const { connection, error, refresh } = useDokployConnection();
  const { connectorId, deployments, syncedAt } = useDevops();
  const { launch, busy } = useDevopsLaunch();
  const services = useMemo(() => summarizeServices(deployments), [deployments]);
  const ready = connection.state === "ready";
  const hasListing = ready && connection.connector.id === connectorId;
  const canStartDeploy =
    ready &&
    hasEnabledDokployTools(connection.connector, "project-all") &&
    (hasEnabledDokployTools(connection.connector, "application-deploy") ||
      hasEnabledDokployTools(connection.connector, "compose-deploy"));
  const succeeded = services.filter((s) => s.latest.status === "done").length;
  const failing = services.filter((s) => s.latest.status === "error").length;
  const building = services.filter(
    (s) => s.latest.status === "running" || s.latest.status === "queued",
  ).length;

  return (
    <PageFrame
      label="Deployments"
      title="Deployments"
      description="Check recent deployment results and start a deployment."
      icon={RocketLaunchIcon}
      actions={
        ready && (
          <>
            <Button
              variant="outline"
              size="sm"
              disabled={busy}
              onClick={() => launch({ kind: "sync", label: "Refreshing deployments" }, SYNC_PROMPT)}
            >
              <ArrowsClockwiseIcon /> Refresh
            </Button>
            <Button
              size="sm"
              disabled={busy || !canStartDeploy}
              onClick={() => launch({ kind: "deploy", label: "Deploying with AI" }, deployPrompt())}
            >
              <SparkleIcon /> Deploy with AI
            </Button>
          </>
        )
      }
    >
      {!ready && <DokployConnectCard connection={connection} onChanged={refresh} />}
      {ready && !canStartDeploy && (
        <p className="text-sm text-muted-foreground">
          Enable project listing and an application or compose deploy tool in Settings → Plugins to
          use Deploy with AI.
        </p>
      )}
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
      <DeployTaskCard />
      {hasListing && services.length > 0 && (
        <>
          <div className="grid grid-cols-3 gap-3">
            <Stat label="Succeeded" value={succeeded} />
            <Stat label="Deploying" value={building} />
            <Stat label="Failing" value={failing} />
          </div>
          <section aria-label="Services" className="space-y-2">
            <div className="flex items-baseline justify-between px-1">
              <h2 className="text-sm font-semibold">Services</h2>
              {syncedAt && (
                <p className="text-xs text-muted-foreground">
                  Updated {ago(new Date(syncedAt).toISOString())}
                </p>
              )}
            </div>
            <ul aria-label="Services" className="divide-y rounded-xl border bg-card">
              {services.map((service) => (
                <ServiceRow
                  key={service.key}
                  service={service}
                  busy={busy}
                  canDeploy={hasEnabledDokployTools(
                    connection.connector,
                    `${service.kind}-redeploy`,
                  )}
                  canDiagnose={hasEnabledDokployTools(connection.connector, "deployment-readLogs")}
                  onDeploy={() =>
                    launch(
                      {
                        kind: "deploy",
                        label: `Redeploying ${service.name}`,
                        target: { kind: service.kind, id: service.id },
                      },
                      deployPrompt(service),
                    )
                  }
                  onDiagnose={() =>
                    launch(
                      {
                        kind: "assist",
                        label: `Diagnosing ${service.name}`,
                        target: { kind: service.kind, id: service.id },
                      },
                      diagnosePrompt(service),
                    )
                  }
                />
              ))}
            </ul>
          </section>
        </>
      )}
      {ready && (!hasListing || services.length === 0) && (
        <p className="rounded-xl border border-dashed px-4 py-10 text-center text-sm text-muted-foreground">
          No deployments loaded yet. Choose Refresh and your assistant will read them from Dokploy.
        </p>
      )}
    </PageFrame>
  );
}

import { StethoscopeIcon } from "@phosphor-icons/react/dist/csr/Stethoscope";

import { Button } from "@/components/ui/button";
import { PageFrame } from "@/features/workspace/PageFrame";

import { DeployTaskCard } from "./DeployTaskCard";
import { DokployConnectCard } from "./DokployConnectCard";
import { ASSIST_ACTIONS, type AssistAction } from "./devops-prompts";
import { hasEnabledDokployTools } from "./dokploy";
import { useDevopsLaunch } from "./use-devops-thread";
import { useDokployConnection } from "./use-dokploy-connection";

/**
 * The rest of the starting points, grouped by what it costs you to be wrong about them. The
 * question people actually open this page for stands alone above them, so it is never one tile
 * among six.
 */
const GROUPS: readonly {
  id: string;
  title: string;
  note: string;
  actions: readonly string[];
}[] = [
  {
    id: "look",
    title: "Look things over",
    note: "Reads your server and services. Nothing changes.",
    actions: ["health", "audit", "env"],
  },
  {
    id: "plan",
    title: "Plan a change",
    note: "Drafts plans and files for you to review. Nothing is deployed.",
    actions: ["rollback", "compose"],
  },
];

function byId(id: string): AssistAction | undefined {
  return ASSIST_ACTIONS.find((action) => action.id === id);
}

/** The one question this page exists to answer. It leads; everything else is a row beneath it. */
const FAILED = byId("failed");

export function DevOpsPage() {
  const { connection, error, refresh } = useDokployConnection();
  const { launch, busy } = useDevopsLaunch();
  const ready = connection.state === "ready";
  const blocked = (action: AssistAction) =>
    busy ||
    (action.tools.length > 0 &&
      (!ready || !hasEnabledDokployTools(connection.connector, ...action.tools)));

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

      {FAILED && (
        <section
          aria-labelledby="devops-failed"
          className="rounded-xl border bg-card p-4 @min-[42rem]/page:p-5"
        >
          <h2 id="devops-failed" className="text-base font-semibold">
            {FAILED.title}
          </h2>
          <p className="mt-1 max-w-prose text-sm leading-6 text-muted-foreground">
            {FAILED.description}
          </p>
          <Button
            className="mt-3"
            size="sm"
            disabled={blocked(FAILED)}
            onClick={() => launch({ kind: "assist", label: FAILED.title }, FAILED.prompt)}
          >
            {FAILED.verb}
          </Button>
        </section>
      )}

      {GROUPS.map((group) => {
        const actions = group.actions
          .map(byId)
          .filter((action): action is AssistAction => action !== undefined);
        if (actions.length === 0) return null;
        return (
          <section key={group.id} aria-labelledby={`devops-${group.id}`}>
            <div className="mb-2">
              <h2 id={`devops-${group.id}`} className="text-sm font-semibold">
                {group.title}
              </h2>
              <p className="text-xs text-muted-foreground">{group.note}</p>
            </div>
            <ul className="divide-y rounded-xl border bg-card">
              {actions.map((action) => (
                <li
                  key={action.id}
                  className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3"
                >
                  <div className="min-w-0 flex-1">
                    <p className="text-sm font-medium">{action.title}</p>
                    <p className="text-ui leading-5 text-muted-foreground">{action.description}</p>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={blocked(action)}
                    onClick={() => launch({ kind: "assist", label: action.title }, action.prompt)}
                  >
                    {action.verb}
                  </Button>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </PageFrame>
  );
}

import { lazy, Suspense } from "react";

import { Skeleton } from "@/components/ui/skeleton";

import { useWorkspacePage, type WorkspacePage } from "./workspace-page";

/** Pages load on first visit so the chat's first paint carries none of their code. */
const DeploymentsPage = lazy(() =>
  import("@/features/devops/DeploymentsPage").then((m) => ({ default: m.DeploymentsPage })),
);
const DevOpsPage = lazy(() =>
  import("@/features/devops/DevOpsPage").then((m) => ({ default: m.DevOpsPage })),
);

const PAGES: Record<Exclude<WorkspacePage, "chat">, typeof DeploymentsPage> = {
  deployments: DeploymentsPage,
  devops: DevOpsPage,
};

/** The page in the main window, or nothing while the chat is current. */
export function WorkspacePageHost() {
  const page = useWorkspacePage();
  if (page === "chat") return null;
  const Page = PAGES[page];
  return (
    <Suspense fallback={<Skeleton className="m-6 h-40 flex-1 rounded-xl" />}>
      <Page />
    </Suspense>
  );
}

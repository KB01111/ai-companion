import { useEffect } from "react";

import type { Connector, ConnectorView } from "@/bindings";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";
import { Store, useStore } from "@/lib/store";
import { unchanged } from "@/lib/unchanged";

import { findDokployConnector, findPendingDokployConnector } from "./dokploy";

export type DokployConnection =
  | { state: "loading" }
  | { state: "unavailable" }
  | { state: "missing" }
  | { state: "pending"; view: ConnectorView }
  | { state: "ready"; connector: Connector };

interface ConnectionState {
  connection: DokployConnection;
  error: string;
}
const connectionStore = new Store<ConnectionState>({ connection: { state: "loading" }, error: "" });

let sequence = 0;
async function refresh(): Promise<void> {
  const request = ++sequence;
  try {
    const views = await api.integrationState();
    if (request !== sequence) return;
    const ready = findDokployConnector(views);
    const pending = findPendingDokployConnector(views);
    const connection: DokployConnection = ready
      ? { state: "ready", connector: ready.config }
      : pending
        ? { state: "pending", view: pending }
        : { state: "missing" };
    connectionStore.update(unchanged<ConnectionState>({ connection, error: "" }));
  } catch (error) {
    if (request === sequence) {
      connectionStore.set({ connection: { state: "unavailable" }, error: errorMessage(error) });
    }
  }
}

/** Mount once in the workspace so pages and transcript readers use the same connector catalog. */
export function useDokployPolling(): void {
  const visible = useWindowVisible();
  useEffect(() => {
    if (!visible) return;
    void refresh();
    const timer = setInterval(() => void refresh(), 3000);
    return () => clearInterval(timer);
  }, [visible]);
}

export function useDokployConnection() {
  return { ...useStore(connectionStore), refresh };
}

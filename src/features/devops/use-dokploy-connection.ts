import { useCallback, useEffect, useRef, useState } from "react";

import type { Connector, ConnectorView } from "@/bindings";
import { useWindowVisible } from "@/features/window-controls/window-state";
import { api, errorMessage } from "@/lib/tauri";
import { unchanged } from "@/lib/unchanged";

import { findDokployConnector, findPendingDokployConnector } from "./dokploy";

export type DokployConnection =
  | { state: "loading" }
  | { state: "missing" }
  | { state: "pending"; connector: Connector; keySet: boolean }
  | { state: "ready"; connector: Connector };

/** Where the user's Dokploy MCP connector stands; polls while the window is visible. */
export function useDokployConnection(): {
  connection: DokployConnection;
  error: string;
  refresh: () => Promise<void>;
} {
  const [views, setViews] = useState<ConnectorView[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const visible = useWindowVisible();
  const sequence = useRef(0);
  const refresh = useCallback(async () => {
    const mine = (sequence.current += 1);
    try {
      const next = await api.integrationState();
      if (sequence.current !== mine) return; // a newer refresh already landed; drop the stale one
      setViews(unchanged(next));
      setLoaded(true);
      setError("");
    } catch (e) {
      if (sequence.current === mine) setError(errorMessage(e));
    }
  }, []);
  useEffect(() => {
    // refresh() only sets state after its request resolves, never during the effect itself.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    void refresh();
    const timer = visible ? setInterval(() => void refresh(), 3000) : undefined;
    return () => clearInterval(timer);
  }, [refresh, visible]);

  let connection: DokployConnection = { state: "loading" };
  if (loaded) {
    const ready = findDokployConnector(views);
    const pending = findPendingDokployConnector(views);
    if (ready) connection = { state: "ready", connector: ready.config };
    else if (pending)
      connection = { state: "pending", connector: pending.config, keySet: pending.keySet };
    else connection = { state: "missing" };
  }
  return { connection, error, refresh };
}

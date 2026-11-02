import type { AgentEventPayload } from "@/bindings";
import { Store } from "@/lib/store";

type Notice = Extract<AgentEventPayload, { type: "context.updated" }>;
export const contextNotices = new Store<Record<string, Omit<Notice, "type">>>({});

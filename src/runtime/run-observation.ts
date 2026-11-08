import type { ActiveRunSnapshot, AgentObservation } from "@/bindings";
type Subscribe = (receive: (event: AgentObservation) => void) => Promise<() => void>;
const terminalEvent = (observation: AgentObservation) =>
  observation.event.payload.type.startsWith("run.") &&
  observation.event.payload.type !== "run.started";

function reduceObservation(
  previous: ActiveRunSnapshot | null,
  observation: AgentObservation,
): ActiveRunSnapshot | null {
  const { event, ownerWindow } = observation;
  const p = event.payload;
  if (p.type === "run.started" && previous?.runId !== event.runId) {
    return {
      runId: event.runId,
      conversationId: event.conversationId,
      ownerWindow,
      assistantMessageId: p.assistantMessageId,
      userMessageId: p.userMessageId,
      provider: p.provider,
      model: p.model,
      lastSeq: event.seq,
      parts: [],
      approvals: [],
      context: null,
      runtime: null,
      usage: null,
      terminal: null,
    };
  }
  if (!previous || previous.runId !== event.runId || event.seq <= (previous.lastSeq ?? -1))
    return previous;
  const next = { ...previous, lastSeq: event.seq, parts: [...previous.parts] };
  switch (p.type) {
    case "run.started":
      next.provider = p.provider;
      next.model = p.model;
      next.assistantMessageId = p.assistantMessageId;
      next.userMessageId = p.userMessageId;
      next.ownerWindow = ownerWindow;
      break;
    case "message.delta": {
      const last = next.parts.at(-1);
      if (last?.type === "text")
        next.parts[next.parts.length - 1] = { type: "text", text: last.text + p.text };
      else next.parts.push({ type: "text", text: p.text });
      break;
    }
    case "tool.proposed":
      next.parts.push({
        type: "tool-call",
        toolCallId: p.toolCallId,
        toolName: p.toolName,
        args: p.args,
        argsText: p.argsText,
        result: null,
        isError: false,
      });
      break;
    case "tool.approval_required":
      next.approvals = [...next.approvals, p];
      break;
    case "tool.started":
    case "tool.completed":
    case "tool.failed":
      next.approvals = next.approvals.filter(
        (a) => a.type !== "tool.approval_required" || a.toolCallId !== p.toolCallId,
      );
      next.parts = next.parts.map((part) => {
        if (part.type !== "tool-call" || part.toolCallId !== p.toolCallId) return part;
        if (p.type === "tool.completed") return { ...part, result: p.result };
        if (p.type === "tool.failed")
          return {
            ...part,
            isError: true,
            result: p.result === undefined ? { error: p.message } : p.result,
          };
        return part;
      });
      break;
    case "context.updated":
      next.context = p;
      break;
    case "runtime.updated":
      next.runtime = p.runtime;
      break;
    case "usage.updated":
      next.usage = p.usage;
      break;
    case "run.completed":
    case "run.cancelled":
    case "run.failed":
    case "run.unsaved":
      next.parts = p.parts;
      next.terminal = p;
      next.approvals = [];
      break;
  }
  return next;
}

/** Installs the subscription before loading. A snapshot and buffered events form one sequence. */
export class RunAttachment {
  private current: ActiveRunSnapshot | null = null;
  private buffer: AgentObservation[] = [];
  private pending: Promise<void> | undefined;
  private unlisten: (() => void) | undefined;
  private subscribe: Subscribe | undefined;
  private disposed = false;
  private attaching = true;
  constructor(
    private load: () => Promise<ActiveRunSnapshot | null>,
    private publish: (snapshot: ActiveRunSnapshot | null) => void,
  ) {}
  async start(subscribe: Subscribe): Promise<void> {
    this.subscribe = subscribe;
    await this.refresh();
  }
  refresh = (): Promise<void> => {
    if (this.disposed || !this.subscribe) return Promise.resolve();
    if (this.pending) return this.pending;
    this.attaching = true;
    const reconcile = async () => {
      if (!this.unlisten) {
        const unlisten = await this.subscribe!(this.receive);
        if (this.disposed) {
          unlisten();
          return;
        }
        this.unlisten = unlisten;
      }
      for (let attempt = 0; attempt < 3; attempt++) {
        const snapshot = await this.load();
        if (this.disposed) return;
        this.current = snapshot;
        const events = this.buffer;
        this.buffer = [];
        let refetch = false;
        for (let i = 0; i < events.length; i++) {
          const observation = events[i]!;
          const event = observation.event;
          if (event.runId !== this.current?.runId) {
            // A new run can start after the snapshot was read; ask again instead of applying
            // an old run's delayed start over an authoritative newer snapshot.
            if (event.payload.type === "run.started") refetch = true;
            continue;
          }
          if (!terminalEvent(observation) && event.seq > (this.current.lastSeq ?? -1) + 1) {
            this.buffer.push(...events.slice(i));
            refetch = true;
            break;
          }
          this.current = reduceObservation(this.current, observation);
        }
        this.publish(this.current);
        if (!refetch) return;
      }
      throw new Error("The response observation could not be reconciled. Reconnect to refresh it.");
    };
    this.pending = reconcile().finally(() => {
      this.pending = undefined;
      this.attaching = false;
    });
    return this.pending;
  };
  private receive = (observation: AgentObservation): void => {
    if (this.disposed) return;
    if (this.attaching) {
      this.buffer.push(observation);
      return;
    }
    const { event } = observation;
    const terminal = terminalEvent(observation);
    if (
      !terminal &&
      (!this.current ||
        this.current.runId !== event.runId ||
        event.seq > (this.current.lastSeq ?? -1) + 1)
    ) {
      this.buffer.push(observation);
      void this.refresh().catch(() => undefined);
      return;
    }
    const next = reduceObservation(this.current, observation);
    if (next !== this.current) {
      this.current = next;
      this.publish(next);
    }
  };
  settled(): Promise<void> {
    return this.pending ?? Promise.resolve();
  }
  dispose(): void {
    this.disposed = true;
    this.buffer = [];
    this.unlisten?.();
  }
}

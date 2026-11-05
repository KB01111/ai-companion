import { Store } from "@/lib/store";

/** A closed temporary ID is never reused. Late reads/events cannot resurrect its content. */
export const closedTemporaryChats = new Store<ReadonlySet<string>>(new Set());
export function forgetTemporaryChat(id: string) {
  if (id.startsWith("temporary-"))
    closedTemporaryChats.update((previous) => new Set([...previous, id]));
}

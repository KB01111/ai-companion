import { Store, useStore } from "@/lib/store";

export interface Notice {
  id: number;
  kind: "error" | "info";
  text: string;
}

export const noticeStore = new Store<readonly Notice[]>([]);

let nextId = 1;

/** Show a short message over the conversation. Errors stay longer than information. */
export function notify(kind: Notice["kind"], text: string): void {
  const notice: Notice = { id: nextId++, kind, text };
  noticeStore.update((all) => [...all.slice(-2), notice]);
  window.setTimeout(() => dismiss(notice.id), kind === "error" ? 9000 : 4000);
}

export function dismiss(id: number): void {
  noticeStore.update((all) => all.filter((n) => n.id !== id));
}

export function useNotices(): readonly Notice[] {
  return useStore(noticeStore);
}

import { noticeStore } from "./notice-store";

/** Small helpers for tests that need to look at, or reset, the app's transient notices. */
export const notice = {
  clear: () => noticeStore.set([]),
  texts: () => noticeStore.get().map((n) => n.text),
};

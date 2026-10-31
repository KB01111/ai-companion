import { Store } from "@/lib/store";

/**
 * Whether the model picker is open. A store rather than component state so other parts of the UI
 * (the compact launcher, which has no room for the picker) can ask for it to be opened.
 */
export const modelPickerOpenStore = new Store(false);

export function setModelPickerOpen(open: boolean): void {
  modelPickerOpenStore.set(open);
}

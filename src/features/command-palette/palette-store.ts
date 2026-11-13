import { Store, useStore } from "@/lib/store";

/** Whether the command palette is open. A store, so the sidebar and the shortcut share it. */
export const paletteStore = new Store<boolean>(false);

export const openPalette = () => paletteStore.set(true);
export const closePalette = () => paletteStore.set(false);
export const usePaletteOpen = () => useStore(paletteStore);

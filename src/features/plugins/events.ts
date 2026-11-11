/** Fired on `window` after plugins are installed, changed or removed, so the composer can reload presets. */
export const PLUGINS_CHANGED = "helios:plugins-changed";

export function notifyPluginsChanged() {
  window.dispatchEvent(new Event(PLUGINS_CHANGED));
}

/** The keyboard reference shown in Settings > Shortcuts, the companion's help dialog and the palette. */
export const PALETTE_SHORTCUT = "Ctrl+Shift+P";

export interface ShortcutItem {
  keys: string;
  label: string;
}

export const SHORTCUT_GROUPS: readonly { title: string; items: readonly ShortcutItem[] }[] = [
  {
    title: "Conversations",
    items: [
      { keys: "Ctrl+N", label: "New chat" },
      { keys: "Ctrl+K", label: "Search conversations" },
      { keys: "Ctrl+L", label: "Focus message" },
      { keys: "Ctrl+B", label: "Toggle sidebar" },
    ],
  },
  {
    title: "Message",
    items: [
      { keys: "Enter", label: "Send" },
      { keys: "Shift+Enter", label: "New line" },
    ],
  },
  {
    title: "App",
    items: [
      { keys: PALETTE_SHORTCUT, label: "Command palette" },
      { keys: "Ctrl+Shift+S", label: "Snapshot: capture the screen into the chat" },
      { keys: "Ctrl+/", label: "Shortcut help" },
      { keys: "Esc", label: "Back to chat, or hide the companion" },
    ],
  },
];

/** "Ctrl+Shift+P" as its separate keys, for one <kbd> each. */
export function splitKeys(keys: string): string[] {
  return keys.split("+");
}

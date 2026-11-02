import { getCurrentWindow } from "@tauri-apps/api/window";

export type WindowRole = "main" | "companion";

/** Tauri supplies the role; URL parameters and model input never choose a native caller. */
export function windowRole(): WindowRole {
  try {
    return getCurrentWindow().label === "companion" ? "companion" : "main";
  } catch {
    return "main";
  }
}

export function conversationSelectionKey():
  "lastMainConversationId" | "lastCompanionConversationId" {
  return windowRole() === "main" ? "lastMainConversationId" : "lastCompanionConversationId";
}

/** Native events emitted to a window must be listened to on that window, not the app bus. */
export function nativeEventWindow() {
  return getCurrentWindow();
}

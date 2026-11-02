import { beforeEach, expect, it, vi } from "vitest";

const current = vi.hoisted(() => ({ label: "main", unavailable: false }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => {
    if (current.unavailable) throw new Error("desktop bridge unavailable");
    return { label: current.label };
  },
}));

import { conversationSelectionKey, nativeEventWindow, windowRole } from "./window-role";

beforeEach(() => {
  current.label = "main";
  current.unavailable = false;
});

it("uses native webview identity for role, event target and saved selection", () => {
  expect(windowRole()).toBe("main");
  expect(conversationSelectionKey()).toBe("lastMainConversationId");
  current.label = "companion";
  expect(windowRole()).toBe("companion");
  expect(conversationSelectionKey()).toBe("lastCompanionConversationId");
  expect(nativeEventWindow()).toEqual({ label: "companion" });
});

it("uses the main error screen when the desktop identity is unavailable", () => {
  current.unavailable = true;
  expect(windowRole()).toBe("main");
});

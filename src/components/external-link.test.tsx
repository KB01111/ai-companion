import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
const openExternal = vi.hoisted(() => vi.fn());
vi.mock("@/lib/tauri", () => ({ api: { openExternal }, errorMessage: String }));
import { ExternalLink } from "./external-link";

it("cancels webview navigation and ignores synthetic clicks even for HTTP links", () => {
  render(<ExternalLink href="https://example.com/path">link</ExternalLink>);
  expect(fireEvent.click(screen.getByRole("link"))).toBe(false);
  expect(openExternal).not.toHaveBeenCalled();
});

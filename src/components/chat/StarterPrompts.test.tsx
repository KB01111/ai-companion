import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

vi.mock("@/features/settings/providers-store", () => ({ useProviders: () => [{ hasKey: true }] }));
const setText = vi.hoisted(() => vi.fn());
vi.mock("@assistant-ui/react", () => ({ useAui: () => ({ composer: () => ({ setText }) }) }));

import { StarterPrompts } from "./StarterPrompts";

it("fills the message field with the start of a request, and sends nothing", async () => {
  render(<StarterPrompts />);
  expect(screen.getAllByRole("listitem")).toHaveLength(4);
  await userEvent.click(screen.getByRole("button", { name: "Think it through" }));
  expect(setText).toHaveBeenCalledExactlyOnceWith("Help me think through ");
});

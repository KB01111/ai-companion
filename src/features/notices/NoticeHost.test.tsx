import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NoticeHost } from "./NoticeHost";
import { notify } from "./notice-store";
import { notice } from "./helpers.test-util";

beforeEach(() => notice.clear());
afterEach(() => vi.useRealTimers());

describe("NoticeHost", () => {
  it("shows a message and lets the user dismiss it", async () => {
    render(<NoticeHost />);
    act(() => notify("error", "Something broke"));
    expect(screen.getByText("Something broke")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("Something broke")).not.toBeInTheDocument();
  });

  it("removes information after a few seconds, but keeps errors longer", () => {
    vi.useFakeTimers();
    render(<NoticeHost />);
    act(() => {
      notify("info", "FYI");
      notify("error", "Failure");
    });
    act(() => {
      vi.advanceTimersByTime(4_100);
    });
    expect(screen.queryByText("FYI")).not.toBeInTheDocument();
    expect(screen.getByText("Failure")).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(5_000);
    });
    expect(screen.queryByText("Failure")).not.toBeInTheDocument();
  });

  it("shows at most three messages, dropping the oldest", () => {
    render(<NoticeHost />);
    act(() => {
      for (const text of ["one", "two", "three", "four"]) notify("info", text);
    });
    expect(screen.queryByText("one")).not.toBeInTheDocument();
    for (const text of ["two", "three", "four"]) expect(screen.getByText(text)).toBeInTheDocument();
  });

  it("announces messages politely to screen readers", () => {
    render(<NoticeHost />);
    expect(screen.getByRole("status")).toHaveAttribute("aria-live", "polite");
  });
});

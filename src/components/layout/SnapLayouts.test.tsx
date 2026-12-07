import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { SnapLayouts } from "./SnapLayouts";

afterEach(() => {
  vi.useRealTimers();
});

describe("SnapLayouts", () => {
  it("toggles maximize/restore on click and reflects the maximized state label", () => {
    const onToggle = vi.fn();
    const onSnap = vi.fn();
    const { rerender } = render(
      <SnapLayouts maximized={false} onToggle={onToggle} onSnap={onSnap} />,
    );

    const button = screen.getByRole("button", { name: "Maximize" });
    fireEvent.click(button);
    expect(onToggle).toHaveBeenCalledTimes(1);

    rerender(<SnapLayouts maximized={true} onToggle={onToggle} onSnap={onSnap} />);
    expect(screen.getByRole("button", { name: "Restore" })).toBeInTheDocument();
  });

  it("opens snap layout choices after hover dwell and invokes onSnap when a zone is chosen", () => {
    vi.useFakeTimers();
    const onToggle = vi.fn();
    const onSnap = vi.fn();
    render(<SnapLayouts maximized={false} onToggle={onToggle} onSnap={onSnap} />);

    const trigger = screen.getByRole("button", { name: "Maximize" });
    fireEvent.mouseEnter(trigger);
    expect(screen.queryByRole("button", { name: "Snap left" })).not.toBeInTheDocument();

    act(() => {
      vi.advanceTimersByTime(450);
    });
    const snapLeft = screen.getByRole("button", { name: "Snap left" });
    expect(snapLeft).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Snap right" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Snap to top-left corner" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Snap to bottom-right corner" })).toBeInTheDocument();

    fireEvent.click(snapLeft);
    expect(onSnap).toHaveBeenCalledWith("snapLeft");
    expect(screen.queryByRole("button", { name: "Snap left" })).not.toBeInTheDocument();
  });

  it("cancels opening if the pointer leaves before the dwell period elapses", () => {
    vi.useFakeTimers();
    render(<SnapLayouts maximized={false} onToggle={vi.fn()} onSnap={vi.fn()} />);

    const trigger = screen.getByRole("button", { name: "Maximize" });
    fireEvent.mouseEnter(trigger);
    act(() => {
      vi.advanceTimersByTime(200);
    });
    fireEvent.mouseLeave(trigger);
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(screen.queryByRole("button", { name: "Snap left" })).not.toBeInTheDocument();
  });
});

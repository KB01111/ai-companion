import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import { ErrorBoundary } from "./ErrorBoundary";

function Bomb({ explode }: { explode: boolean }) {
  if (explode) throw new Error("kaboom");
  return <p>fine</p>;
}

describe("ErrorBoundary", () => {
  it("renders its children when nothing fails", () => {
    render(
      <ErrorBoundary fallback={<p>fallback</p>}>
        <Bomb explode={false} />
      </ErrorBoundary>,
    );
    expect(screen.getByText("fine")).toBeInTheDocument();
  });

  it("shows a static fallback and reports the error", () => {
    const onError = vi.fn();
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <ErrorBoundary fallback={<p>fallback</p>} onError={onError}>
        <Bomb explode />
      </ErrorBoundary>,
    );
    expect(screen.getByText("fallback")).toBeInTheDocument();
    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: "kaboom" }),
      expect.anything(),
    );
    log.mockRestore();
  });

  it("passes the error and a reset to a render-prop fallback, which can recover", async () => {
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    function Harness() {
      const [explode, setExplode] = useState(true);
      return (
        <ErrorBoundary
          fallback={(error, reset) => (
            <button
              onClick={() => {
                setExplode(false);
                reset();
              }}
            >
              {error.message}: retry
            </button>
          )}
        >
          <Bomb explode={explode} />
        </ErrorBoundary>
      );
    }
    render(<Harness />);
    await userEvent.click(screen.getByRole("button", { name: "kaboom: retry" }));
    expect(screen.getByText("fine")).toBeInTheDocument();
    log.mockRestore();
  });

  it("contains a failure to the subtree that caused it", () => {
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    render(
      <div>
        <p>sibling</p>
        <ErrorBoundary fallback={null}>
          <Bomb explode />
        </ErrorBoundary>
      </div>,
    );
    expect(screen.getByText("sibling")).toBeInTheDocument();
    log.mockRestore();
  });
});

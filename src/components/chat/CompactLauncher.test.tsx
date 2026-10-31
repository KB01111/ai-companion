import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  Children,
  cloneElement,
  type FormEvent,
  type MouseEvent,
  type ReactElement,
  type ReactNode,
} from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ send: vi.fn(), setPresentation: vi.fn() }));

// assistant-ui's composer parts, reduced to how they behave where it matters here: the Send
// button sends directly and prevents the form from submitting (so a form `onSubmit` only runs for
// the Enter key, which submits the form), exactly as the real primitive does.
vi.mock("@assistant-ui/react", () => ({
  ComposerPrimitive: {
    Root: ({
      onSubmit,
      children,
      className,
    }: {
      onSubmit?: (e: FormEvent) => void;
      children: ReactNode;
      className?: string;
    }) => (
      <form
        className={className}
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit?.(e);
          h.send();
        }}
      >
        {children}
      </form>
    ),
    Input: (props: Record<string, unknown>) => <textarea {...props} />,
    Send: ({ children }: { children: ReactElement<{ onClick?: (e: MouseEvent) => void }> }) => {
      const child = Children.only(children);
      return cloneElement(child, {
        onClick: (e: MouseEvent) => {
          child.props.onClick?.(e);
          e.preventDefault();
          h.send();
        },
      });
    },
  },
}));
vi.mock("@/features/model-selector/ModelSelector", () => ({
  ModelSelector: () => <span>model</span>,
}));
vi.mock("@/features/window-controls/window-state", () => ({
  setPresentation: (mode: string) => h.setPresentation(mode),
}));
// The real icon button, not a stand-in: whether it submits the surrounding form is the point.
import { CompactLauncher } from "./CompactLauncher";

beforeEach(() => {
  h.send.mockReset();
  h.setPresentation.mockReset();
});

describe("CompactLauncher", () => {
  it("grows the window into the conversation when the Send button is clicked", async () => {
    render(<CompactLauncher />);
    await userEvent.type(screen.getByLabelText("Message input"), "hello");
    await userEvent.click(screen.getByRole("button", { name: "Send message" }));
    expect(h.send).toHaveBeenCalledTimes(1);
    expect(h.setPresentation).toHaveBeenCalledWith("expanded");
  });

  it("grows the window when the message is sent with Enter (a form submit)", async () => {
    render(<CompactLauncher />);
    await userEvent.type(screen.getByLabelText("Message input"), "hello");
    screen.getByLabelText("Message input").closest("form")!.requestSubmit();
    expect(h.send).toHaveBeenCalledTimes(1);
    expect(h.setPresentation).toHaveBeenCalledWith("expanded");
  });

  it("opens the conversation without sending a half-typed draft", async () => {
    render(<CompactLauncher />);
    await userEvent.type(screen.getByLabelText("Message input"), "draft not ready yet");
    await userEvent.click(screen.getByRole("button", { name: "Open conversation" }));
    expect(h.setPresentation).toHaveBeenCalledWith("expanded");
    expect(h.send).not.toHaveBeenCalled();
    expect(screen.getByLabelText("Message input")).toHaveValue("draft not ready yet");
  });

  it("can open the conversation without sending anything", async () => {
    render(<CompactLauncher />);
    await userEvent.click(screen.getByRole("button", { name: "Open conversation" }));
    expect(h.setPresentation).toHaveBeenCalledWith("expanded");
    expect(h.send).not.toHaveBeenCalled();
  });
});

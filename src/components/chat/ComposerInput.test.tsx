import { fireEvent, render, screen } from "@testing-library/react";
import { AssistantRuntimeProvider, ComposerPrimitive, useLocalRuntime } from "@assistant-ui/react";
import { createRef, type Ref } from "react";
import { expect, it, vi } from "vitest";

function Composer({ inputRef }: { inputRef: Ref<HTMLTextAreaElement> }) {
  const runtime = useLocalRuntime({ run: async () => ({ content: [] }) });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ComposerPrimitive.Root>
        <ComposerPrimitive.Input aria-label="Message" ref={inputRef} />
      </ComposerPrimitive.Root>
    </AssistantRuntimeProvider>
  );
}

it("preserves the message and updates forwarded refs when the autosizing textarea is reused", () => {
  const inputRef = createRef<HTMLTextAreaElement>();
  const cleanup = vi.fn();
  const callbackRef = vi.fn(() => cleanup);
  const { rerender, unmount } = render(<Composer inputRef={inputRef} />);
  const input = screen.getByRole("textbox", { name: "Message" });
  expect(inputRef.current).toBe(input);
  fireEvent.change(input, { target: { value: "First line\nSecond line" } });

  rerender(<Composer inputRef={callbackRef} />);
  expect(inputRef.current).toBeNull();
  expect(callbackRef).toHaveBeenCalledWith(input);
  expect(input).toHaveValue("First line\nSecond line");

  unmount();
  expect(cleanup).toHaveBeenCalledTimes(1);
});

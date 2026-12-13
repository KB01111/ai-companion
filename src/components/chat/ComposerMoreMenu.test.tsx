import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { expect, it, vi } from "vitest";

import { ComposerMoreMenu, ComposerTool } from "./ComposerMoreMenu";

function Tool({ onOpen }: { onOpen: () => void }) {
  // The tool's own state lives outside the menu, like a dialog it opens.
  const [count, setCount] = useState(0);
  return (
    <>
      <ComposerTool
        label="Images"
        menuLabel="Image studio"
        icon={<span />}
        onClick={() => {
          setCount((c) => c + 1);
          onOpen();
        }}
      />
      <output aria-label="Opened">{count}</output>
    </>
  );
}

it("renders a tool as an icon button outside the menu", () => {
  const onOpen = vi.fn();
  render(<Tool onOpen={onOpen} />);
  fireEvent.click(screen.getByRole("button", { name: "Images" }));
  expect(onOpen).toHaveBeenCalledOnce();
});

it("lists tools in the menu only while it is open and keeps their state when it closes", async () => {
  const onOpen = vi.fn();
  render(
    <ComposerMoreMenu>
      <Tool onOpen={onOpen} />
    </ComposerMoreMenu>,
  );
  expect(screen.queryByRole("button", { name: "Image studio" })).not.toBeInTheDocument();
  const more = screen.getByRole("button", { name: "Add files and tools" });
  fireEvent.click(more);
  fireEvent.click(await screen.findByRole("button", { name: "Image studio" }));
  expect(onOpen).toHaveBeenCalledOnce();
  await waitFor(() =>
    expect(screen.queryByRole("button", { name: "Image studio" })).not.toBeInTheDocument(),
  );
  expect(screen.getByLabelText("Opened")).toHaveTextContent("1");
  expect(more).toHaveFocus();
});

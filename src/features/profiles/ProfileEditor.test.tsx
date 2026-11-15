import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { AgentProfile } from "@/bindings";
import { ProfileEditor } from "./ProfileEditor";

const profile: AgentProfile = {
  id: "personal",
  name: "Personal",
  instructions: "Original",
  tools: null,
  approvalMode: "review-each-action",
  provider: null,
  model: null,
  remoteEmbeddingsEnabled: false,
  syncEnabled: false,
  revision: 7,
};
it("saves the displayed profile revision, mode and explicit tool grants without remote consent", async () => {
  const save = vi.fn().mockResolvedValue(undefined);
  render(
    <ProfileEditor
      profile={profile}
      tools={["read_file", "write_file"]}
      busy={false}
      save={save}
    />,
  );
  fireEvent.change(screen.getByLabelText("Profile instructions"), {
    target: { value: "Reviewed instructions" },
  });
  fireEvent.change(screen.getByLabelText("Approval mode"), { target: { value: "task-approval" } });
  fireEvent.click(screen.getByLabelText("Use available host tool grants"));
  fireEvent.click(screen.getByLabelText("read_file"));
  fireEvent.click(screen.getByRole("button", { name: "Save profile settings and grants" }));
  await waitFor(() =>
    expect(save).toHaveBeenCalledWith({
      type: "saveProfile",
      profile: {
        id: "personal",
        expectedRevision: 7,
        instructions: "Reviewed instructions",
        tools: ["read_file"],
        approvalMode: "task-approval",
        provider: null,
        model: null,
      },
    }),
  );
});
it("says what the approval mode means for computer use", () => {
  render(<ProfileEditor profile={profile} tools={[]} busy={false} save={vi.fn()} />);
  expect(screen.queryByRole("note")).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Approval mode"), { target: { value: "full-accept" } });
  expect(screen.getByRole("note")).toHaveTextContent("without asking");
  fireEvent.change(screen.getByLabelText("Approval mode"), { target: { value: "task-approval" } });
  expect(screen.getByRole("note")).toHaveTextContent("after you approve the first action");
});
it("does not allow overlapping replacements while the host drains previous work", () => {
  render(<ProfileEditor profile={profile} tools={[]} busy={true} save={vi.fn()} />);
  expect(screen.getByRole("button", { name: "Save profile settings and grants" })).toBeDisabled();
});

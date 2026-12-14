import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { FileTree } from "./file-tree";
import { buildTree } from "./file-tree-data";

it("builds folders before files, alphabetically, from slash or backslash paths", () => {
  const tree = buildTree(["src/b.ts", "README.md", "src\\a.ts", "src/lib/x.ts"]);
  expect(tree.map((node) => node.name)).toEqual(["src", "README.md"]);
  expect(tree[0]?.children?.map((node) => node.name)).toEqual(["lib", "a.ts", "b.ts"]);
  expect(tree[0]?.children?.[1]?.id).toBe("src\\a.ts");
});

it("follows the tree pattern: one tab stop, arrows move, Left closes and Enter selects", () => {
  const select = vi.fn();
  render(
    <FileTree
      label="Changed files"
      paths={["src/a.ts", "src/b.ts", "c.md"]}
      onValueChange={select}
    />,
  );
  const rows = screen.getAllByRole("treeitem");
  expect(rows.map((row) => row.textContent)).toEqual(["src", "a.ts", "b.ts", "c.md"]);
  expect(rows.filter((row) => row.tabIndex === 0)).toHaveLength(1);
  expect(rows[0]).toHaveAttribute("aria-expanded", "true");

  rows[0]!.focus();
  fireEvent.keyDown(rows[0]!, { key: "ArrowDown" });
  expect(document.activeElement).toBe(rows[1]);
  fireEvent.keyDown(rows[1]!, { key: "Enter" });
  expect(select).toHaveBeenCalledWith("src/a.ts");
  fireEvent.keyDown(rows[1]!, { key: "ArrowLeft" });
  expect(document.activeElement).toBe(rows[0]);
  fireEvent.keyDown(rows[0]!, { key: "ArrowLeft" });
  expect(screen.getByRole("treeitem", { name: "src" })).toHaveAttribute("aria-expanded", "false");
});

import { render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

import { ToolKindIcon, ToolScene } from "./ToolActivity";
import {
  activityLabel,
  activityTarget,
  summarizeGroup,
  toolKind,
  type ToolKind,
} from "./tool-labels";
import { greeting } from "./greeting";

const KINDS: Record<ToolKind, string> = {
  web: "tavily_search",
  read: "read_text_file",
  write: "write_text_file",
  folder: "list_directory",
  command: "run_sandboxed_command",
  analysis: "run_python_analysis",
  knowledge: "search_knowledge_base",
  image: "generate_image",
  memory: "propose_memory",
  app: "app_set_theme",
  generic: "github__list_issues",
};

describe("tool kinds", () => {
  it.each(Object.entries(KINDS))("classifies a %s tool", (kind, name) => {
    expect(toolKind(name)).toBe(kind);
  });

  it("recognises the image-edit and Python tools", () => {
    expect(toolKind("edit_image")).toBe("image");
    expect(toolKind("python_repl")).toBe("analysis");
    expect(activityLabel("edit_image")).toBe("Editing an image");
  });

  it("says what a running call is doing", () => {
    expect(activityLabel("tavily_search")).toBe("Searching the web");
    expect(activityLabel("tavily_extract")).toBe("Reading a web page");
    expect(activityLabel("run_sandboxed_command")).toBe("Running a command");
    expect(activityLabel("github__list_issues")).toBe("Using github list issues");
  });

  it("finds what a call is acting on, and keeps it short", () => {
    expect(activityTarget({ query: " tauri updater " })).toBe("tauri updater");
    expect(activityTarget({ path: "notes/a.md", content: "x" })).toBe("notes/a.md");
    expect(activityTarget({ limit: 3 })).toBeUndefined();
    expect(activityTarget("not an object")).toBeUndefined();
    expect(activityTarget({ command: "x".repeat(200) })).toHaveLength(121);
  });
});

describe("group summary", () => {
  const ok = (toolName: string) => ({ toolName, ok: true });

  it("describes what finished calls did, in the order they first happened", () => {
    expect(summarizeGroup([ok("tavily_search"), ok("read_text_file"), ok("read_text_file")])).toBe(
      "Searched the web, read 2 files",
    );
    expect(summarizeGroup([ok("run_shell")])).toBe("Ran 1 command");
  });

  it("never claims a call that did not succeed", () => {
    expect(summarizeGroup([ok("read_text_file"), { toolName: "write_text_file", ok: false }])).toBe(
      "Read 1 file, 1 not completed",
    );
    expect(summarizeGroup([{ toolName: "write_text_file", ok: false }])).toBe("1 not completed");
  });

  it("folds a long mix into a count", () => {
    expect(
      summarizeGroup(
        ["tavily_search", "read_file", "write_file", "run_shell", "generate_image"].map(ok),
      ),
    ).toBe("Searched the web, read 1 file, wrote 1 file, 2 more");
  });
});

describe("tool scenes", () => {
  // Vitest does not load CSS, so check the stylesheet itself: a scene whose class has no rule
  // would silently sit still.
  const css = readFileSync(resolve(process.cwd(), "src/styles/index.css"), "utf8");

  it.each(Object.entries(KINDS))(
    "draws a decorative %s scene whose motion is styled",
    (kind, name) => {
      const { container } = render(<ToolScene toolName={name} />);
      const svg = container.querySelector("svg")!;
      expect(svg).toHaveAttribute("data-activity", kind);
      expect(svg).toHaveAttribute("aria-hidden", "true");
      const classes = new Set(
        [...svg.querySelectorAll("[class]")].flatMap((el) =>
          (el.getAttribute("class") ?? "").split(/\s+/).filter((c) => c.startsWith("act-")),
        ),
      );
      expect(classes.size).toBeGreaterThan(0);
      for (const name of classes) expect(css).toContain(`.${name}`);
    },
  );

  it("has a still icon for every kind", () => {
    for (const name of Object.values(KINDS)) {
      const { container, unmount } = render(<ToolKindIcon toolName={name} />);
      expect(container.querySelector("svg")).not.toBeNull();
      unmount();
    }
  });
});

describe("welcome greeting", () => {
  it("follows the hour", () => {
    expect(greeting(2)).toBe("Still up?");
    expect(greeting(8)).toBe("Good morning.");
    expect(greeting(14)).toBe("Good afternoon.");
    expect(greeting(21)).toBe("Good evening.");
  });
});

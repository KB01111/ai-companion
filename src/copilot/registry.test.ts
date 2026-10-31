import { describe, expect, it, vi } from "vitest";
import { createInterfaceRegistry } from "./registry";
import companionContext from "../../tests/companion-context.fixture.json";

function setup() {
  const controls = {
    setTheme: vi.fn().mockResolvedValue(undefined),
    setWindowMode: vi.fn().mockResolvedValue(undefined),
    openSettings: vi.fn(),
    newConversation: vi.fn(),
    renameConversation: vi.fn().mockResolvedValue(undefined),
  };
  const registry = createInterfaceRegistry(controls, [{ description: "Theme", value: "dark" }]);
  const run = (
    name: string,
    args: Record<string, unknown>,
    signal = new AbortController().signal,
  ) => registry.runFrontendTool("call", name, args, signal);
  return { controls, registry, run };
}

describe("local interface registry", () => {
  it("keeps the native full-context request fixture aligned with actual interface schemas", () => {
    expect(setup().registry.runExtras().tools).toEqual(companionContext.tools);
  });
  it.each([
    ["app_set_theme", { theme: "light" }, "setTheme", "light", { theme: "light" }],
    [
      "app_set_window_mode",
      { mode: "expanded" },
      "setWindowMode",
      "expanded",
      { mode: "expanded" },
    ],
    [
      "app_open_settings",
      { section: "providers" },
      "openSettings",
      "providers",
      { opened: "providers" },
    ],
    [
      "app_rename_conversation",
      { title: "  Plan  " },
      "renameConversation",
      "Plan",
      { title: "Plan" },
    ],
  ] as const)(
    "executes %s with validated arguments",
    async (name, args, handler, value, result) => {
      const { controls, run } = setup();
      expect(await run(name, args)).toEqual({ ok: true, value: result, error: null });
      expect(controls[handler]).toHaveBeenCalledExactlyOnceWith(value);
    },
  );
  it("starts a new conversation and defaults settings to general", async () => {
    const { controls, run } = setup();
    expect(await run("app_new_conversation", {})).toEqual({
      ok: true,
      value: { started: true },
      error: null,
    });
    expect(controls.newConversation).toHaveBeenCalledExactlyOnceWith();
    expect(await run("app_open_settings", {})).toEqual({
      ok: true,
      value: { opened: "general" },
      error: null,
    });
  });
  it.each([
    ["app_set_theme", { theme: "invalid" }],
    ["app_set_window_mode", { mode: "invalid" }],
    ["app_open_settings", { section: "../admin" }],
    ["app_rename_conversation", { title: " " }],
    ["app_rename_conversation", { title: "x".repeat(121) }],
    ["app_new_conversation", { extra: true }],
    ["missing", {}],
    ["toString", {}],
  ])("rejects invalid %s without side effects", async (name, args) => {
    const { controls, run } = setup();
    expect((await run(name, args as Record<string, unknown>)).ok).toBe(false);
    for (const handler of Object.values(controls)) expect(handler).not.toHaveBeenCalled();
  });
  it("does not execute cancelled actions", async () => {
    const { controls, run } = setup();
    const abort = new AbortController();
    abort.abort();
    expect((await run("app_new_conversation", {}, abort.signal)).ok).toBe(false);
    expect(controls.newConversation).not.toHaveBeenCalled();
  });
  it("returns cancellation promptly while an asynchronous control is still pending", async () => {
    const { controls, run } = setup();
    let finish!: () => void;
    controls.setTheme.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    );
    const abort = new AbortController();
    const pending = run("app_set_theme", { theme: "dark" }, abort.signal);
    abort.abort();
    const result = await Promise.race([
      pending,
      new Promise((resolve) => setTimeout(() => resolve("still pending"), 20)),
    ]);
    finish();
    expect(result).toMatchObject({ ok: false, value: null });
  });
  it.each([null, [], "{}", 1])("rejects malformed empty-action arguments %j", async (args) => {
    const { controls, registry } = setup();
    expect(
      (
        await registry.runFrontendTool(
          "call",
          "app_new_conversation",
          args as never,
          new AbortController().signal,
        )
      ).ok,
    ).toBe(false);
    expect(controls.newConversation).not.toHaveBeenCalled();
  });
  it("reports handler failures and cancellation during execution", async () => {
    const { controls, run } = setup();
    controls.setTheme.mockRejectedValueOnce(new Error("Save failed"));
    expect(await run("app_set_theme", { theme: "dark" })).toEqual({
      ok: false,
      value: null,
      error: "Save failed",
    });
    const abort = new AbortController();
    controls.setTheme.mockImplementationOnce(async () => {
      abort.abort();
    });
    expect((await run("app_set_theme", { theme: "dark" }, abort.signal)).ok).toBe(false);
  });
  it("advertises all schemas and only supplied context", () => {
    const { registry } = setup();
    const { tools, context } = registry.runExtras();
    expect(tools).toHaveLength(5);
    expect(tools.every((t) => t.parameters.type === "object")).toBe(true);
    expect(context).toEqual([{ description: "Theme", value: "dark" }]);
  });
});

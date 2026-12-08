import { describe, expect, it } from "vitest";

import { bootstrapHarness } from "../src/index.js";

describe("embedding hooks", () => {
	it("registers host tool packs last, so a host pack named like a built-in pack replaces it", async () => {
		const runtime = await bootstrapHarness({
			sleepCycleScheduler: false,
			improvements: false,
			autoResume: false,
			extraToolPacks: [{ name: "subagents", description: "host", tools: [] }],
			config: { piDbPath: ":memory:", appDbPath: ":memory:", useMockModels: true, subagentsEnabled: true },
		});
		try {
			const packs = runtime.harness.listToolPacks().filter((pack) => pack.name === "subagents");
			expect(packs).toEqual([{ name: "subagents", enabled: true, tools: [] }]);
		} finally {
			await runtime.close();
		}
	});
});

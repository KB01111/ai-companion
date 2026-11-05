import { test } from "node:test";
import assert from "node:assert/strict";
import { compatibleEnvironment } from "./environment.mjs";

test("legacy profile variables are available under both names", () => {
  const original = { AI_COMPANION_DATA_DIR: "C:/owned", PATH: "retained" };
  const result = compatibleEnvironment(original);
  assert.equal(result.HELIOS_AI_DATA_DIR, "C:/owned");
  assert.equal(result.AI_COMPANION_DATA_DIR, "C:/owned");
  assert.equal(result.PATH, "retained");
  assert.equal(original.HELIOS_AI_DATA_DIR, undefined);
});

test("canonical profile variables remain available to legacy helpers", () => {
  assert.equal(
    compatibleEnvironment({ HELIOS_AI_DATA_DIR: "C:/owned" }).AI_COMPANION_DATA_DIR,
    "C:/owned",
  );
});

test("equal aliases and explicit empty values are accepted without mutation", () => {
  const original = { HELIOS_AI_DATA_DIR: "", AI_COMPANION_DATA_DIR: "" };
  assert.deepEqual(compatibleEnvironment(original), original);
  assert.deepEqual(compatibleEnvironment({}), {});
});

test("conflicting aliases fail without revealing their values", () => {
  assert.throws(
    () =>
      compatibleEnvironment({
        HELIOS_AI_DATA_DIR: "private-new",
        AI_COMPANION_DATA_DIR: "private-old",
      }),
    (error) => {
      assert.match(error.message, /Conflicting.*HELIOS_AI_DATA_DIR/);
      assert.doesNotMatch(error.message, /private-new|private-old/);
      return true;
    },
  );
});

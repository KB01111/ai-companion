import assert from "node:assert/strict";
import test from "node:test";
import { managedDesktopEnvironment } from "./desktop-environment.mjs";

const paths = ["C:\\Node\\node.exe", "C:\\Cargo\\bin\\tauri-driver.exe", "C:\\Windows"];

test("desktop acceptance excludes inherited executable search paths under every spelling", () => {
  const environment = Object.freeze({
    PATH: "C:\\AmbientPython",
    Path: "C:\\AmbientGit\\bin",
    pAtH: ".;;C:\\unreviewed",
    HELIOS_AI_DATA_DIR: "C:\\Temp\\owned-profile",
    HELIOS_AI_CREDENTIAL_NAMESPACE: "e2e-owned",
  });
  const result = managedDesktopEnvironment(environment, ...paths);
  assert.deepEqual(
    Object.keys(result).filter((name) => name.toLowerCase() === "path"),
    ["PATH"],
  );
  assert.doesNotMatch(result.PATH, /Ambient|unreviewed/);
  assert.ok(result.PATH.split(";").every((entry) => entry && entry !== "."));
  assert.equal(result.HELIOS_AI_DATA_DIR, environment.HELIOS_AI_DATA_DIR);
  assert.equal(result.HELIOS_AI_CREDENTIAL_NAMESPACE, environment.HELIOS_AI_CREDENTIAL_NAMESPACE);
  assert.equal(environment.Path, "C:\\AmbientGit\\bin");
});

test("desktop acceptance rejects relative or delimiter-bearing executable directories", () => {
  for (const unsafe of [
    "node.exe",
    "\\Tools\\node.exe",
    "",
    "C:\\Tools;C:\\Ambient\\node.exe",
    "C:\\bad\npath",
  ]) {
    assert.throws(() => managedDesktopEnvironment({}, unsafe, paths[1], paths[2]), /absolute/);
  }
  assert.throws(
    () => managedDesktopEnvironment({}, paths[0], "tauri-driver.exe", paths[2]),
    /absolute/,
  );
  assert.throws(() => managedDesktopEnvironment({}, paths[0], paths[1], "Windows"), /absolute/);
});

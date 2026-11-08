import { win32 } from "node:path";

/** Desktop acceptance must not discover user-installed Python or Git through PATH. */
export function managedDesktopEnvironment(environment, nodeBinary, driverBinary, windowsDirectory) {
  for (const path of [nodeBinary, driverBinary, windowsDirectory]) {
    if (
      typeof path !== "string" ||
      !win32.isAbsolute(path) ||
      win32.parse(path).root.length <= 1 ||
      /[;"]/.test(path) ||
      [...path].some((character) => character.charCodeAt(0) < 32)
    )
      throw new Error("Desktop acceptance needs absolute executable and Windows directory paths");
  }
  const executableDirectories = [
    win32.dirname(nodeBinary),
    win32.dirname(driverBinary),
    win32.join(windowsDirectory, "System32"),
    win32.join(windowsDirectory, "System32", "WindowsPowerShell", "v1.0"),
    windowsDirectory,
  ];
  // Windows treats these names case-insensitively; keeping a second spelling can
  // make child_process select the inherited value instead of this reviewed list.
  const next = Object.fromEntries(
    Object.entries(environment).filter(([name]) => name.toLowerCase() !== "path"),
  );
  next.PATH = executableDirectories.join(";");
  return next;
}

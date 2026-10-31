// typescript-eslint needs the classic TypeScript JS compiler API, which the native
// TypeScript 7 package (tsgo) does not provide. The project type-checks with
// typescript@7 (`tsc --noEmit`), while the lint toolchain gets its own private
// typescript@6 copy so both can coexist.
const LINT_TYPESCRIPT = "npm:typescript@6.0.3";

function readPackage(pkg) {
  const isLintTool =
    pkg.name === "typescript-eslint" ||
    pkg.name === "ts-api-utils" ||
    (pkg.name ?? "").startsWith("@typescript-eslint/");
  if (isLintTool) {
    if (pkg.peerDependencies?.typescript) {
      delete pkg.peerDependencies.typescript;
    }
    if (pkg.peerDependenciesMeta?.typescript) {
      delete pkg.peerDependenciesMeta.typescript;
    }
    pkg.dependencies = { ...pkg.dependencies, typescript: LINT_TYPESCRIPT };
  }
  return pkg;
}

module.exports = { hooks: { readPackage } };

/**
 * `@openuidev/react-lang` mounts its "OpenUI Inspect" widget on every page in development unless
 * this flag is already set. It would float over the companion, so claim the flag first. Imported
 * before anything that can load the library; production builds never include the widget anyway.
 */
(globalThis as Record<symbol, unknown>)[Symbol.for("openui.devtools.autoMount")] = true;

export {};

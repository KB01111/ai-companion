import { browser } from "@wdio/globals";

export async function waitForDesktopWindows(): Promise<Map<string, string>> {
  const handles = new Map<string, string>();
  const observed = new Map<
    string,
    { url: string; ready: DocumentReadyState; role: string | null }
  >();
  try {
    await browser.waitUntil(
      async () => {
        handles.clear();
        observed.clear();
        for (const handle of await browser.getWindowHandles()) {
          await browser.switchToWindow(handle);
          const window = await browser.execute(() => ({
            url: location.href,
            ready: document.readyState,
            role:
              document.querySelector("[data-window-role]")?.getAttribute("data-window-role") ??
              null,
          }));
          observed.set(handle, window);
          if (window.role === "main" || window.role === "companion")
            handles.set(window.role, handle);
        }
        return handles.has("main") && handles.has("companion");
      },
      { timeout: 45_000, timeoutMsg: "Both native windows must render" },
    );
  } catch (error) {
    throw new Error(
      `Could not attach to both native windows. Observed: ${JSON.stringify([...observed.values()])}`,
      {
        cause: error,
      },
    );
  }
  return handles;
}

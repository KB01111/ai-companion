import { browser } from "@wdio/globals";

type Role = "main" | "companion";
type Page = { socket: WebSocket; send: (method: string, params?: object) => Promise<unknown> };
const pages = new Map<Role, Page>();
let sequence = 0;

async function page(role: Role): Promise<Page> {
  if (!pages.size) {
    const options = (
      browser.capabilities as unknown as { "ms:edgeOptions"?: { debuggerAddress?: string } }
    )["ms:edgeOptions"];
    if (
      !options?.debuggerAddress ||
      !/^(localhost|127\.0\.0\.1):\d+$/.test(options.debuggerAddress)
    )
      throw new Error("Owned Edge debugger address unavailable for media/viewport emulation");
    const targets = (await (await fetch(`http://${options.debuggerAddress}/json/list`)).json()) as {
      type: string;
      webSocketDebuggerUrl?: string;
    }[];
    for (const target of targets.filter(
      (entry) => entry.type === "page" && entry.webSocketDebuggerUrl,
    )) {
      const socket = new WebSocket(target.webSocketDebuggerUrl!);
      await new Promise<void>((done, reject) => {
        const timer = setTimeout(() => {
          socket.close();
          reject(new Error("Owned debugger connection timed out"));
        }, 5000);
        socket.onopen = () => {
          clearTimeout(timer);
          done();
        };
        socket.onerror = () => {
          clearTimeout(timer);
          reject(new Error("Owned debugger connection failed"));
        };
      });
      const send: Page["send"] = (method, params = {}) =>
        new Promise((done, reject) => {
          const id = ++sequence;
          const cleanup = () => {
            clearTimeout(timer);
            socket.removeEventListener("message", receive);
          };
          const timer = setTimeout(() => {
            cleanup();
            reject(new Error(`Owned debugger ${method} timed out`));
          }, 5000);
          const receive = (event: MessageEvent) => {
            const result = JSON.parse(String(event.data)) as {
              id?: number;
              result?: unknown;
              error?: unknown;
            };
            if (result.id !== id) return;
            cleanup();
            if (result.error) reject(new Error(`Owned debugger refused ${method}`));
            else done(result.result);
          };
          socket.addEventListener("message", receive);
          socket.send(JSON.stringify({ id, method, params }));
        });
      try {
        const result = (await send("Runtime.evaluate", {
          expression: "document.querySelector('[data-window-role]')?.dataset.windowRole",
          returnByValue: true,
        })) as { result?: { value?: unknown } };
        const windowRole = result.result?.value;
        if ((windowRole === "main" || windowRole === "companion") && !pages.has(windowRole)) {
          pages.set(windowRole, { socket, send });
        } else socket.close();
      } catch (error) {
        socket.close();
        throw error;
      }
    }
  }
  const result = pages.get(role);
  if (!result) throw new Error(`Owned ${role} debugger target unavailable`);
  return result;
}

// EdgeDriver's window rect targets the WebView2 child HWND, offsetting it inside the Tauri
// frame. Emulate responsive viewports instead; native maximize/restore is tested via app controls.
export async function viewport(role: Role, width?: number, height?: number) {
  const target = await page(role);
  await target.send(
    width ? "Emulation.setDeviceMetricsOverride" : "Emulation.clearDeviceMetricsOverride",
    width ? { width, height, deviceScaleFactor: 0, mobile: false } : {},
  );
}

export async function reducedMotion(value: boolean) {
  for (const role of ["main", "companion"] as const) {
    await (
      await page(role)
    ).send("Emulation.setEmulatedMedia", {
      features: value ? [{ name: "prefers-reduced-motion", value: "reduce" }] : [],
    });
  }
}

export function closeEmulation() {
  // Overrides live for the debugger session and disappear when it disconnects.
  for (const { socket } of pages.values()) socket.close();
  pages.clear();
}

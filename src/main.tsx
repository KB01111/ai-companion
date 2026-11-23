import "./styles/index.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { IconContext } from "@phosphor-icons/react/dist/lib/context";

import { App } from "./app/App";
import { initializeNativeRuntime, markBoot, measureBoot } from "./runtime/bootstrap";
import { api, errorMessage } from "./lib/tauri";

const root = document.getElementById("root");
if (!root) throw new Error("#root element is missing");

const renderer = createRoot(root);
const nativeStart = markBoot("native-runtime");
void initializeNativeRuntime()
  .then(() => {
    measureBoot("native-runtime", nativeStart, markBoot("native-runtime"));
    const renderStart = markBoot("first-render");
    renderer.render(
      <StrictMode>
        <IconContext.Provider value={{ "aria-hidden": true }}>
          <App />
        </IconContext.Provider>
      </StrictMode>,
    );
    // The first frame the user sees is the one the compositor presents after the initial
    // commit, so the mark lands in the next animation frame rather than at the render call.
    requestAnimationFrame(() => measureBoot("first-render", renderStart, markBoot("first-render")));
  })
  .catch((error: unknown) => {
    measureBoot("native-runtime", nativeStart, markBoot("native-runtime"));
    renderer.render(
      <main className="p-6 text-sm" aria-label="Runtime setup">
        <h1 className="font-medium">Runtime setup could not be loaded</h1>
        <p role="alert">{errorMessage(error)}</p>
        <button className="mt-3 rounded border px-3 py-2" onClick={() => window.location.reload()}>
          Retry setup
        </button>
      </main>,
    );
    void Promise.resolve(api.appReady()).catch(() => undefined);
  });

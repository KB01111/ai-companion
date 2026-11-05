import "./styles/index.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { IconContext } from "@phosphor-icons/react/dist/lib/context";

import { App } from "./app/App";
import { registerPiHarness } from "./runtime/harness/pi/register";

registerPiHarness();

const root = document.getElementById("root");
if (!root) throw new Error("#root element is missing");

createRoot(root).render(
  <StrictMode>
    <IconContext.Provider value={{ "aria-hidden": true }}>
      <App />
    </IconContext.Provider>
  </StrictMode>,
);

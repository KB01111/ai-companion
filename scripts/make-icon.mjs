// Generates the app's raster icons and favicon from the shared mark geometry
// (src/components/brand/mark-geometry.mjs), with no dependencies. `pnpm icons` runs three steps:
//
//   node scripts/make-icon.mjs            1024px master, tray icon, MSIX assets, favicon, brand SVGs
//   tauri icon src-tauri/app-icon.png     the full icon set from the master
//   node scripts/make-icon.mjs --finish   hand-built icon.ico and the small-size PNGs
//
// `tauri icon` resamples the master for every size, which turns the thin full-size mark soft at
// 16-32px. The finish step therefore overwrites the Windows icon and the small PNGs with frames
// rendered natively at each size: the small, heavier variant up to 32px, the full mark above.
import { mkdirSync, rmSync, writeFileSync } from "node:fs";

import { markSvg } from "../src/components/brand/mark-geometry.mjs";
import { encodeIco, renderPng } from "./icon-render.mjs";

const root = new URL("../", import.meta.url);
const write = (path, data) => {
  const url = new URL(path, root);
  mkdirSync(new URL("./", url), { recursive: true });
  writeFileSync(url, data);
  console.log(`wrote ${path}`);
};

if (process.argv.includes("--finish")) {
  // Which variant serves which size: the small mark only where the full one would blur.
  const variantFor = (size) => (size <= 32 ? "small" : "full");
  const frames = [16, 24, 32, 48, 64, 256].map((size) => ({
    size,
    png: renderPng({ size, variant: variantFor(size), plated: false }),
  }));
  write("src-tauri/icons/icon.ico", encodeIco(frames));
  // `tauri icon` also emits mobile sets; this is a desktop-only app.
  for (const dir of ["android", "ios"]) {
    rmSync(new URL(`src-tauri/icons/${dir}`, root), { recursive: true, force: true });
  }
  for (const [name, size] of [
    ["32x32.png", 32],
    ["Square30x30Logo.png", 30],
  ]) {
    write(`src-tauri/icons/${name}`, renderPng({ size, variant: variantFor(size), plated: false }));
  }
} else {
  write("src-tauri/app-icon.png", renderPng({ size: 1024, variant: "full", plated: false }));
  // Tray: the mark alone (the OS draws its own background), heavy variant for 16px at 100% DPI.
  write("src-tauri/icons/tray.png", renderPng({ size: 32, variant: "small", plated: false }));
  // MSIX identity assets: unplated, so Windows can place them on any tile colour.
  for (const [name, size, variant] of [
    ["StoreLogo.png", 50, "small"],
    ["Square44x44Logo.png", 44, "small"],
    ["Square150x150Logo.png", 150, "full"],
  ]) {
    write(`src-tauri/copilot-key/assets/${name}`, renderPng({ size, variant, plated: false }));
  }
  write("public/favicon.svg", `${markSvg("small")}\n`);
  // Vector brand files for docs and anywhere outside the app: the app icon and the bare mark.
  write("docs/brand/helios-logo.svg", `${markSvg("full", { tile: true, size: 512 })}\n`);
  write("docs/brand/helios-mark.svg", `${markSvg("full", { size: 512 })}\n`);
}

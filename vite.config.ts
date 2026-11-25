/// <reference types="vitest/config" />
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";

// Tauri sets TAURI_DEV_HOST when developing for a remote device; on desktop it is unset.
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  // Keep Tauri's Rust compiler output visible in the terminal.
  clearScreen: false,
  // Pre-bundling starts from the app page only; the default crawls every .html in the repository,
  // including the thousands under src-tauri/target.
  optimizeDeps: { entries: ["index.html"] },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    // WebView2 is evergreen Chromium; no need to transpile for old engines.
    target: "chrome120",
    sourcemap: false,
    // The app imports all of this upfront; after real splitting the largest chunk is app code,
    // so a lower limit than the old 900 kB monolith budget keeps future growth visible.
    chunkSizeWarningLimit: 700,
    rolldownOptions: {
      output: {
        // Conservative vendor islands. Everything is still loaded at startup in the same
        // order — only cache granularity and per-chunk compile units change — because the app
        // statically imports all three groups.
        codeSplitting: {
          groups: [
            {
              // The React island: react, react-dom and their scheduler.
              name: "react",
              test: /[\\/]node_modules[\\/](react|react-dom|scheduler)[\\/]/,
              priority: 30,
            },
            {
              // The markdown pipeline: react-markdown, the remark/rehype/hast/mdast/micromark
              // ecosystem, rehype-sanitize → highlight (lowlight/highlight.js) → katex.
              name: "markdown",
              test: /[\\/]node_modules[\\/](react-markdown|remark-[\w.-]+|rehype-[\w.-]+|micromark[\w.-]*|mdast-[\w.-]+|hast-[\w.-]+|unist-[\w.-]+|unified|vfile[\w.-]*|katex|lowlight|highlight\.js|property-information|comma-separated-tokens|space-separated-tokens|markdown-table|ccount|zwitch|bail|is-plain-obj|devlop|trough|html-url-encoding|web-namespaces|decode-named-character-reference|character-entities[\w.-]*|parse-entities|entities|trim-lines|unherit|mdurl|github-slugger)[\\/]/,
              priority: 20,
            },
            {
              // The chat runtime (assistant-ui) separate from the overlay primitives it builds
              // on (radix, cmdk), because together they are the largest group.
              name: "assistant-ui",
              test: /[\\/]node_modules[\\/](@assistant-ui|assistant-stream)[\\/]/,
              priority: 15,
            },
            {
              name: "radix",
              test: /[\\/]node_modules[\\/](radix-ui|@radix-ui|cmdk)[\\/]/,
              priority: 10,
            },
            {
              // Everything else from node_modules (zod, phosphor icons, tauri, …) so the app
              // chunk is only app code.
              name: "vendor",
              test: /[\\/]node_modules[\\/]/,
              priority: 1,
            },
          ],
        },
      },
    },
  },
  worker: { format: "es" },
  test: {
    environment: "jsdom",
    setupFiles: ["./tests/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "tests/**/*.test.{ts,tsx}"],
    css: false,
    restoreMocks: true,
  },
});

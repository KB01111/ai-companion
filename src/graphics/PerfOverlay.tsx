import { useEffect, useState } from "react";

import { useGraphicsStatus } from "./status";

/**
 * Development-only metrics, toggled with Ctrl+Shift+G. Compiled out of production builds.
 *
 * Numbers are CPU-side: "frame rate" is the measured frame-to-frame rate, "encode" is the time
 * spent recording and submitting a frame on the CPU. GPU execution time is not measured (no
 * timestamp queries), and this overlay says so rather than guessing.
 */
export function PerfOverlay() {
  if (!import.meta.env.DEV) return null;
  return <PerfOverlayDev />;
}

function PerfOverlayDev() {
  const [shown, setShown] = useState(false);
  const g = useGraphicsStatus();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "g") setShown((v) => !v);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!shown) return null;
  return (
    <pre className="pointer-events-none absolute top-10 right-2 z-50 rounded-md border bg-black/70 p-2 font-mono text-[10px] leading-4 text-green-300">
      {[
        `renderer    ${g.mode}${g.suspended ? " (suspended)" : ""}`,
        `webgpu      ${g.webgpuAvailable ? "yes" : "no"}`,
        `adapter     ${g.adapter ?? "-"}`,
        `profile     ${g.effectiveProfile} (${g.targetFps} fps target)`,
        `frame rate  ${g.fps.toFixed(1)} fps  (CPU-side)`,
        `encode      ${g.frameMs.toFixed(2)} ms/frame (CPU-side)`,
        g.failure ? `failure     ${g.failure}` : "gpu time    not measured",
      ].join("\n")}
    </pre>
  );
}

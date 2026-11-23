/** The Windows-style caption glyphs drawn as strokes, one per window control. */
export function CaptionGlyph({ kind }: { kind: "minimize" | "maximize" | "restore" | "close" }) {
  return (
    <svg
      aria-hidden="true"
      width="12"
      height="12"
      viewBox="0 0 12 12"
      fill="none"
      stroke="currentColor"
      strokeWidth="1"
      className="size-3"
    >
      {kind === "minimize" && <path d="M1 6.5h10" />}
      {kind === "maximize" && <rect x="1.5" y="1.5" width="9" height="9" />}
      {kind === "restore" && (
        <>
          <path d="M3.5 3.5v-2h7v7h-2" />
          <rect x="1.5" y="3.5" width="7" height="7" />
        </>
      )}
      {kind === "close" && <path d="m1.5 1.5 9 9m0-9-9 9" />}
    </svg>
  );
}

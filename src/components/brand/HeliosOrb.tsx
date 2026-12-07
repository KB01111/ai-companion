import { AiOrb } from "@/components/ui/ai-orb";
import { useSettings } from "@/features/settings/settings-store";
import { useAgentVisual } from "@/graphics/agent-state";
import { useAuroraPalette } from "@/graphics/palette";
import type { Rgb } from "@/lib/color";
import { cn } from "@/lib/utils";

const css = ([r, g, b]: Rgb) =>
  `rgb(${Math.round(r * 255)}, ${Math.round(g * 255)}, ${Math.round(b * 255)})`;

/**
 * Helios' plasma orb (skecher-ui AI Orb) drawn in the live accent: aurora-1 and aurora-3 wind
 * around each other, at rest a slow drift and quicker and brighter while the assistant works.
 * With UI effects or graphics off it is a still gradient sphere, so no WebGL context is created;
 * under reduced motion the orb itself holds one frame.
 */
export function HeliosOrb({ className }: { className?: string }) {
  const { graphicsEnabled, uiEffects } = useSettings();
  const [glow, , depth] = useAuroraPalette();
  const agent = useAgentVisual();
  const working = agent === "thinking" || agent === "streaming" || agent === "tool";
  const size = cn("helios-orb aspect-square shrink-0 rounded-full", className);

  if (!graphicsEnabled || !uiEffects) {
    return (
      <div
        aria-hidden
        data-still=""
        className={size}
        style={{
          background: `radial-gradient(circle at 50% 38%, ${css(glow)} 0%, ${css(depth)} 48%, var(--orb-surface) 74%)`,
        }}
      />
    );
  }

  return (
    <AiOrb
      ariaLabel="Helios"
      className={size}
      backgroundColor="var(--orb-surface)"
      primaryColor={css(glow)}
      secondaryColor={css(depth)}
      intensity={working ? 1.6 : 1.15}
      speed={working ? 0.9 : 0.32}
      strandWidth={0.42}
      twist={4}
      pointerStrength={0.6}
    />
  );
}

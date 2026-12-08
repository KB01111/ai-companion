import { AnimatePresence, LayoutGroup, motion, useReducedMotion, type Transition } from "motion/react";
import { useId, useMemo, type CSSProperties, type ElementType } from "react";

import { cn } from "@/lib/utils";

/*
 * Vendored from skecher-ui "Text Morphing" (CoDesign-Spa27/skecher-ui/text-morphing) and adapted:
 * letters shared by the old and new text glide to their new place while the rest blur in and out,
 * on Helios' durations; reduced motion swaps the text without animating.
 */

type TextMorphProps = {
  children: string;
  as?: ElementType;
  className?: string;
  style?: CSSProperties;
};

const PRESENCE: Transition = { duration: 0.2, ease: "easeOut" };
const LAYOUT: Transition = { type: "spring", bounce: 0.12, duration: 0.36 };

/** One token per character; the nth "a" keeps the same id across texts, so it can glide. */
function characterTokens(text: string, scope: string) {
  const counts = new Map<string, number>();
  return Array.from(text).map((character) => {
    const normalized = character.toLowerCase();
    const occurrence = (counts.get(normalized) ?? 0) + 1;
    counts.set(normalized, occurrence);
    return {
      id: `${scope}-${normalized}-${occurrence}`,
      display: character === " " ? " " : character,
    };
  });
}

export function TextMorph({ children, as: Component = "span", className, style }: TextMorphProps) {
  const scope = useId();
  const reduceMotion = useReducedMotion();
  const characters = useMemo(() => characterTokens(children, scope), [children, scope]);

  if (reduceMotion) {
    return (
      <Component className={cn("whitespace-pre", className)} style={style}>
        {children}
      </Component>
    );
  }

  return (
    <Component
      aria-label={children}
      className={cn("relative isolate inline-flex whitespace-pre", className)}
      style={style}
    >
      <LayoutGroup id={scope}>
        <AnimatePresence initial={false} mode="popLayout">
          {characters.map((character) => (
            <motion.span
              aria-hidden
              className="inline-block"
              key={character.id}
              layoutId={character.id}
              layout="position"
              initial={{ opacity: 0, filter: "blur(4px)", y: 4 }}
              animate={{ opacity: 1, filter: "blur(0px)", y: 0 }}
              exit={{ opacity: 0, filter: "blur(4px)", y: -4 }}
              transition={{ ...PRESENCE, layout: LAYOUT }}
            >
              {character.display}
            </motion.span>
          ))}
        </AnimatePresence>
      </LayoutGroup>
    </Component>
  );
}

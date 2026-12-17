import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { type ReactNode, useId, useState } from "react";
import { cn } from "@/lib/utils";
import { DURATION, EASE_FLOW, INSTANT, SPRING_LAYOUT } from "./springs";

export interface PreviewRailItem {
  id: string;
  /** The tick's accessible name and the card's title. */
  label: string;
  /** Muted text under the title in the card. */
  description?: ReactNode;
}

/**
 * A slim vertical rail of tick marks. The tick under the pointer or keyboard focus grows to
 * full length while its neighbours step down, forming a small pyramid, and a preview card
 * glides alongside. Adapted from beUI's Preview Rail (https://beui.dev, MIT), vertical only.
 *
 * Each tick is a real button; the card is decoration and hidden from assistive technology,
 * because the tick's own name already says where it goes.
 */
export function PreviewRail({
  items,
  activeId,
  onSelect,
  label,
  side = "before",
  itemSize = 24,
  className,
}: {
  items: readonly PreviewRailItem[];
  /** The item that is currently in view; its tick stays lit at rest. */
  activeId?: string | null;
  onSelect: (item: PreviewRailItem) => void;
  label: string;
  /** Which side of the rail the card sits on. */
  side?: "before" | "after";
  /** Length of each tick's slot along the rail, in pixels. */
  itemSize?: number;
  className?: string;
}) {
  const reduce = useReducedMotion();
  const uid = useId();
  const [hovered, setHovered] = useState<string | null>(null);
  const [focused, setFocused] = useState<string | null>(null);
  const shown = hovered ?? focused;
  const lit = shown ?? activeId ?? null;
  const litIndex = items.findIndex((item) => item.id === lit);
  const template = `repeat(${items.length}, ${itemSize}px)`;

  return (
    <div className={cn("preview-rail", className)} data-side={side}>
      <nav
        aria-label={label}
        className="preview-rail__ticks"
        style={{ gridTemplateRows: template }}
        onPointerLeave={() => setHovered(null)}
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget)) setFocused(null);
        }}
      >
        {items.map((item, index) => {
          const distance = litIndex < 0 ? Infinity : Math.abs(index - litIndex);
          const scale = distance === 0 ? 1 : distance === 1 ? 0.68 : distance === 2 ? 0.44 : 0.25;
          return (
            <button
              key={item.id}
              type="button"
              aria-label={item.label}
              aria-current={item.id === activeId ? "location" : undefined}
              data-lit={distance === 0 || undefined}
              className="preview-rail__item"
              style={{ height: itemSize }}
              onPointerEnter={() => setHovered(item.id)}
              onFocus={(event) => {
                if (event.currentTarget.matches(":focus-visible")) setFocused(item.id);
              }}
              onClick={() => onSelect(item)}
            >
              <motion.span
                aria-hidden
                className="preview-rail__tick"
                initial={false}
                animate={{ scaleX: scale }}
                transition={reduce ? INSTANT : SPRING_LAYOUT}
              />
            </button>
          );
        })}
      </nav>

      <div aria-hidden className="preview-rail__cards" style={{ gridTemplateRows: template }}>
        {items.map((item) => (
          <div key={item.id} className="preview-rail__slot" style={{ height: itemSize }}>
            {item.id === shown && (
              <motion.div
                layoutId={`preview-rail-card-${uid}`}
                className="preview-rail__card"
                transition={reduce ? INSTANT : SPRING_LAYOUT}
              >
                <AnimatePresence mode="wait" initial={false}>
                  <motion.div
                    key={item.id}
                    initial={reduce ? { opacity: 0 } : { opacity: 0, y: 4, filter: "blur(6px)" }}
                    animate={reduce ? { opacity: 1 } : { opacity: 1, y: 0, filter: "blur(0px)" }}
                    exit={
                      reduce
                        ? { opacity: 0 }
                        : {
                            opacity: 0,
                            y: -2,
                            filter: "blur(4px)",
                            transition: { duration: DURATION.fast, ease: EASE_FLOW },
                          }
                    }
                    transition={{ duration: reduce ? 0 : DURATION.base, ease: EASE_FLOW }}
                  >
                    <p className="preview-rail__title">{item.label}</p>
                    {item.description && (
                      <div className="preview-rail__description">{item.description}</div>
                    )}
                  </motion.div>
                </AnimatePresence>
              </motion.div>
            )}
          </div>
        ))}
      </div>
    </div>
  );
}

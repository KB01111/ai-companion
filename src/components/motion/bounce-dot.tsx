import { arc, useAnimate, useReducedMotion } from "motion/react";
import { type RefObject, useLayoutEffect, useRef } from "react";
import { cn } from "@/lib/utils";

const DOT = 6;
const MAX_BULGE = 16;

/**
 * A small dot that marks the active row of a vertical list and hops to the next one on a
 * curved, springy path. Adapted from beUI's Bounce Sidebar (https://beui.dev, MIT).
 *
 * The list keeps its own semantics (here Radix tabs); the dot only reads where the active
 * row is, so it can sit inside any list without taking over selection or focus.
 */
export function BounceDot({
  container,
  activeKey,
  activeSelector,
  className,
}: {
  /** Positioned element that holds the rows and the dot. */
  container: RefObject<HTMLElement | null>;
  /** Changes whenever the active row changes. */
  activeKey: string;
  /** Finds the active row inside the container. */
  activeSelector: string;
  className?: string;
}) {
  const reduce = useReducedMotion();
  const [dot, animate] = useAnimate<HTMLSpanElement>();
  const placed = useRef(false);
  const y = useRef(0);

  useLayoutEffect(() => {
    // On the first mount this effect runs before the parent's ref is attached (React attaches
    // refs child-first), so fall back to the dot's own parent. Without it, opening the view
    // straight onto a later section left the dot parked beside the first row.
    const root = container.current ?? dot.current?.parentElement ?? null;
    const row = root?.querySelector<HTMLElement>(activeSelector);
    if (!root || !row || !dot.current) return;
    const target = () => row.offsetTop + (row.offsetHeight - DOT) / 2;
    const place = (value: number) => {
      if (dot.current) void animate(dot.current, { y: value }, { duration: 0 });
    };
    const to = target();
    const travel = Math.abs(to - y.current);
    if (!placed.current || reduce || travel < 1) {
      place(to);
    } else {
      // A long jump gets a heavier, slower spring so it lands instead of snapping.
      const long = Math.min(1, Math.max(0, (travel - 48) / 120));
      void animate(
        dot.current,
        { x: 0, y: to },
        {
          type: "spring",
          stiffness: 280 - 60 * long,
          damping: 18 + long,
          mass: 0.3 + 0.15 * long,
          // Bulge away from the labels, toward the rail's edge, and never further than
          // the padding beside the list so the dot is not clipped mid-hop.
          path: arc({
            strength: Math.min(0.26, MAX_BULGE / travel),
            direction: to > y.current ? "ccw" : "cw",
          }),
        },
      );
    }
    y.current = to;
    placed.current = true;
    if (typeof ResizeObserver === "undefined") return;
    // Rows can move without the selection changing (fonts load, the window narrows).
    const observer = new ResizeObserver(() => {
      y.current = target();
      place(y.current);
    });
    observer.observe(root);
    return () => observer.disconnect();
  }, [activeKey, activeSelector, animate, container, dot, reduce]);

  return (
    <span
      ref={dot}
      aria-hidden
      data-slot="bounce-dot"
      className={cn("pointer-events-none absolute top-0 size-1.5 rounded-full", className)}
    />
  );
}

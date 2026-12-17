import { AnimatePresence, motion, useIsPresent, useReducedMotion } from "motion/react";
import type { ReactNode } from "react";
import { DURATION, EASE_FLOW, INSTANT, SPRING_CLOSE, SPRING_OPEN } from "./springs";

/**
 * The body of a disclosure that opens with a weighted spring and closes on a quicker one
 * with no overshoot. Adapted from beUI's Bouncy Accordion (https://beui.dev, MIT).
 *
 * The content unmounts once closed, and is inert while it animates out, so a closing panel
 * cannot be tabbed into.
 * Single-open behaviour stays with the caller, which already knows which row is open.
 */
function Body({ className, children }: { className?: string; children: ReactNode }) {
  const present = useIsPresent();
  return (
    <div className={className} inert={!present}>
      {children}
    </div>
  );
}

export function BouncyPanel({
  open,
  id,
  className,
  children,
}: {
  open: boolean;
  id?: string;
  className?: string;
  children: ReactNode;
}) {
  const reduce = useReducedMotion();
  return (
    <AnimatePresence initial={false}>
      {open && (
        <motion.div
          key="panel"
          id={id}
          data-slot="bouncy-panel"
          initial={{ height: 0, opacity: 0 }}
          animate={{
            height: "auto",
            opacity: 1,
            transition: reduce
              ? INSTANT
              : { height: SPRING_OPEN, opacity: { duration: DURATION.base, ease: EASE_FLOW } },
          }}
          exit={{
            height: 0,
            opacity: 0,
            transition: reduce
              ? INSTANT
              : { height: SPRING_CLOSE, opacity: { duration: DURATION.fast, ease: EASE_FLOW } },
          }}
          // Clip only while the height moves, so focus rings inside are not cut at rest.
          style={{ overflow: "hidden" }}
        >
          <Body className={className}>{children}</Body>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

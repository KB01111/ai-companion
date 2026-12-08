import { motion, useReducedMotion } from "motion/react";
import { createElement, useMemo, type ElementType } from "react";

import { cn } from "@/lib/utils";

/*
 * Vendored from skecher-ui "Streaming Text" (CoDesign-Spa27/skecher-ui/streaming-text) and adapted:
 * the motion element is created once per tag (not on every render, which remounted the words),
 * repeated words keep distinct keys, the whole sentence stays one accessible string, and reduced
 * motion renders the text as is.
 */

type BlurredTextProps = {
  text: string;
  className?: string;
  wordClassName?: string;
  /** Seconds between one word and the next. */
  staggerChildren?: number;
  /** Seconds before the first word starts. */
  delayChildren?: number;
  blurFrom?: string;
  /** Seconds each word takes to settle. */
  duration?: number;
  as?: ElementType;
};

/** Helios' arrival curve (`--ease-flow`), so the words settle the same way a reply does. */
const EASE_FLOW = [0.16, 1, 0.3, 1] as const;

export function BlurredText({
  text,
  className,
  wordClassName,
  staggerChildren = 0.06,
  delayChildren = 0.1,
  blurFrom = "6px",
  duration = 0.56,
  as: Tag = "p",
}: BlurredTextProps) {
  const reduceMotion = useReducedMotion();
  const MotionTag = useMemo(() => motion.create(Tag), [Tag]);
  const words = text.split(" ");

  if (reduceMotion) return createElement(Tag, { className }, text);

  return (
    <MotionTag
      aria-label={text}
      className={cn("flex flex-wrap", className)}
      initial="hidden"
      animate="visible"
      variants={{ visible: { transition: { staggerChildren, delayChildren } }, hidden: {} }}
    >
      {words.map((word, i) => (
        <motion.span
          key={`${i}-${word}`}
          aria-hidden
          className={cn("inline-block whitespace-pre", wordClassName)}
          variants={{
            hidden: { y: 4, filter: `blur(${blurFrom})`, opacity: 0 },
            visible: { y: 0, filter: "blur(0px)", opacity: 1 },
          }}
          transition={{ duration, ease: EASE_FLOW }}
        >
          {word + (i < words.length - 1 ? " " : "")}
        </motion.span>
      ))}
    </MotionTag>
  );
}

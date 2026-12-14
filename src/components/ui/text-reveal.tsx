import type { CSSProperties, ElementType } from "react";

import { cn } from "@/lib/utils";

/*
 * Adapted from affectUI "Text Reveal" (flohoeller/affectui, MIT): the words of a line arrive one
 * after another, each rising a little out of a soft blur, the way a reply condenses in the thread.
 * Styles live in styles/motion-kit.css on Helios' easing; under reduced motion the text is simply
 * there. Screen readers get the whole sentence once; the moving words are hidden from them.
 */

type TextRevealProps = {
  text: string;
  as?: ElementType;
  /** Time between two words, in ms. */
  stagger?: number;
  /** Wait before the first word, in ms. */
  delay?: number;
  className?: string;
};

export function TextReveal({
  text,
  as: Tag = "span",
  stagger = 45,
  delay = 0,
  className,
}: TextRevealProps) {
  let index = 0;
  const parts = text.split(/(\s+)/).map((part, key) => {
    if (part === "") return null;
    if (/^\s+$/.test(part)) return part;
    return (
      <span key={key} className="text-reveal__word" style={{ "--i": index++ } as CSSProperties}>
        {part}
      </span>
    );
  });

  return (
    <Tag
      className={cn("text-reveal", className)}
      style={
        { "--text-reveal-stagger": `${stagger}ms`, "--text-reveal-delay": `${delay}ms` } as CSSProperties
      }
    >
      <span className="sr-only">{text}</span>
      <span aria-hidden="true">{parts}</span>
    </Tag>
  );
}

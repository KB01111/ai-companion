import { motion, useReducedMotion, useSpring, useTransform, useVelocity } from "motion/react";
import { useEffect, type CSSProperties, type ReactNode } from "react";

import { useWindowVisible } from "@/features/window-controls/window-state";
import { useForcedColors } from "@/graphics/hooks";
import { cn } from "@/lib/utils";

interface SegmentedOption<T extends string | number> {
  value: T;
  label: ReactNode;
  /** A second, quieter line under the label. */
  hint?: ReactNode;
  /** Accessible name when the label is not plain text. */
  name?: string;
  /** This option alone cannot be chosen right now. */
  disabled?: boolean;
}

interface SegmentedProps<T extends string | number> {
  label: string;
  options: readonly SegmentedOption<T>[];
  /** The selected value; anything not among the options shows no selection. */
  value: T | null;
  onChange: (value: T) => void;
  disabled?: boolean;
  className?: string;
}

/** The thumb's spring, from skecher-ui Velocity Tabs: quick, settled, no visible overshoot. */
const SPRING = { damping: 34, mass: 0.8, stiffness: 420 } as const;
/** Spring speed (options per second) at which the thumb stretches and softens the most. */
const SPEED = [-12, -3, 0, 3, 12];

/**
 * A single-choice control whose highlight springs between the options instead of jumping. While it
 * travels it stretches and softens with its speed (skecher-ui Velocity Tabs), then settles crisp;
 * under reduced motion it moves straight to the choice.
 */
export function Segmented<T extends string | number>({
  label,
  options,
  value,
  onChange,
  disabled,
  className,
}: SegmentedProps<T>) {
  const index = options.findIndex((option) => option.value === value);
  const target = Math.max(index, 0);
  const reduceMotion = useReducedMotion();
  const forcedColors = useForcedColors();
  const visible = useWindowVisible();
  // A hidden window has nobody to watch the spring, so it lands at once instead of animating on.
  const still = reduceMotion || forcedColors || !visible;
  const position = useSpring(target, SPRING);
  const velocity = useVelocity(position);
  const x = useTransform(position, (i) => `${i * 100}%`);
  const scaleX = useTransform(velocity, SPEED, [1.18, 1.06, 1, 1.06, 1.18]);
  const filter = useTransform(velocity, SPEED, [
    "blur(1px)",
    "blur(0.3px)",
    "none",
    "blur(0.3px)",
    "blur(1px)",
  ]);
  useEffect(() => {
    if (still) position.jump(target);
    else position.set(target);
  }, [position, still, target]);
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className={cn("segmented", className)}
      style={{ "--count": options.length } as CSSProperties}
    >
      <motion.span
        aria-hidden
        className="segmented-thumb"
        data-hidden={index < 0 ? "" : undefined}
        style={still ? { x } : { x, scaleX, filter }}
      />
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          aria-label={option.name}
          disabled={disabled || option.disabled}
          className="segmented-option"
          onClick={() => {
            if (option.value !== value) onChange(option.value);
          }}
        >
          <span className="text-xs font-medium">{option.label}</span>
          {option.hint && (
            <span className="text-2xs leading-4 font-normal text-muted-foreground">
              {option.hint}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}

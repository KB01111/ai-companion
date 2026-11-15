import type { CSSProperties, ReactNode } from "react";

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

/**
 * A single-choice control whose highlight slides between the options instead of jumping. The
 * motion is CSS (styles/index.css), so reduced motion and a hidden window still stop it.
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
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className={cn("segmented", className)}
      style={{ "--count": options.length, "--index": Math.max(index, 0) } as CSSProperties}
    >
      <span aria-hidden className="segmented-thumb" data-hidden={index < 0 ? "" : undefined} />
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
            <span className="text-[10px] leading-4 font-normal text-muted-foreground">
              {option.hint}
            </span>
          )}
        </button>
      ))}
    </div>
  );
}

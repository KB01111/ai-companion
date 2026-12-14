import type { ReactNode } from "react";

import { Label } from "@/components/ui/label";

interface FieldProps {
  id: string;
  label: string;
  hint?: ReactNode;
  /** Controls to the right of the label (switches, small selects). */
  control?: ReactNode;
  children?: ReactNode;
}

/** A labelled settings row: label and hint on the left, a control on the right, content below. */
export function Field({ id, label, hint, control, children }: FieldProps) {
  return (
    <div className="space-y-2 py-4">
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <div className="min-w-[min(12rem,100%)] flex-1">
          <Label htmlFor={id} className="text-sm font-medium">
            {label}
          </Label>
          {hint && (
            <p className="mt-1 max-w-prose text-ui leading-5 text-muted-foreground">{hint}</p>
          )}
        </div>
        {control && <div className="max-w-full [&>*]:max-w-full">{control}</div>}
      </div>
      {children}
    </div>
  );
}

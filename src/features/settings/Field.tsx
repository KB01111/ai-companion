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
    <div className="space-y-2 py-3">
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <Label htmlFor={id} className="text-sm font-medium">
            {label}
          </Label>
          {hint && <p className="mt-0.5 text-xs text-muted-foreground">{hint}</p>}
        </div>
        {control && <div className="shrink-0">{control}</div>}
      </div>
      {children}
    </div>
  );
}

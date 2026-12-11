import type { ReactNode } from "react";
import type { ComponentType } from "react";

/** The common shell of a workspace page: a heading with its actions, then a scrolling body. */
export function PageFrame({
  label,
  title,
  description,
  icon: Icon,
  actions,
  children,
}: {
  label: string;
  title: string;
  description: string;
  icon: ComponentType<{ className?: string }>;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section
      aria-label={label}
      className="workspace-page @container/page animate-fade flex min-h-0 flex-1 flex-col"
    >
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-5 @min-[42rem]/page:px-6">
        <div className="mx-auto w-full max-w-4xl space-y-6">
          <header className="flex flex-wrap items-start justify-between gap-3">
            <div className="flex min-w-0 items-center gap-3">
              <span
                aria-hidden
                className="grid size-9 shrink-0 place-items-center rounded-lg border bg-card"
              >
                <Icon className="size-[18px]" />
              </span>
              <div className="min-w-0">
                <h1 className="text-2xl leading-tight font-semibold tracking-tight">{title}</h1>
                <p className="text-sm text-muted-foreground">{description}</p>
              </div>
            </div>
            {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
          </header>
          {children}
        </div>
      </div>
    </section>
  );
}

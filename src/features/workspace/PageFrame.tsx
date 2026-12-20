import type { ComponentType, ReactNode } from "react";
import { ArrowLeftIcon as ArrowLeft } from "@phosphor-icons/react/dist/csr/ArrowLeft";

import { Button } from "@/components/ui/button";

import { workspacePageStore } from "./workspace-page";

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
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-6 @min-[42rem]/page:px-8">
        <div className="mx-auto w-full max-w-4xl space-y-6">
          <div className="space-y-3 border-b pb-5">
            <Button
              variant="ghost"
              size="sm"
              className="-ms-2 h-8 justify-start gap-2 px-2 text-muted-foreground hover:text-foreground"
              onClick={() => workspacePageStore.set("chat")}
            >
              <ArrowLeft className="size-4" />
              Back to chat
            </Button>
            <header className="flex flex-wrap items-start justify-between gap-3">
              <div className="flex min-w-0 items-start gap-3">
                <span aria-hidden className="mt-1.5 shrink-0 text-link">
                  <Icon className="size-5" />
                </span>
                <div className="min-w-0">
                  <h1 className="text-2xl leading-tight font-semibold tracking-tight">{title}</h1>
                  <p className="mt-1 text-sm text-muted-foreground">{description}</p>
                </div>
              </div>
              {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
            </header>
          </div>
          {children}
        </div>
      </div>
    </section>
  );
}

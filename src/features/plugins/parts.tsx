import type { ReactNode } from "react";
import { CaretDownIcon as CaretDown } from "@phosphor-icons/react/dist/csr/CaretDown";
import { CheckCircleIcon as CheckCircle } from "@phosphor-icons/react/dist/csr/CheckCircle";
import { MinusCircleIcon as MinusCircle } from "@phosphor-icons/react/dist/csr/MinusCircle";

import type { ComponentReport } from "@/bindings";
import { Badge } from "@/components/ui/badge";
import { cn } from "@/lib/utils";

type Kind = ComponentReport["kind"];

/** Singular and plural names for what a plugin can contain, in the app's own words. */
const KIND: Record<Kind, readonly [one: string, many: string]> = {
  skill: ["Skill", "skills"],
  command: ["Prompt", "prompts"],
  mcpServer: ["Connector", "connectors"],
  agent: ["Agent", "agents"],
  hook: ["Hook", "hooks"],
  executable: ["Program", "programs"],
  other: ["File", "files"],
};
const INSTALLABLE: readonly Kind[] = ["skill", "command", "mcpServer"];

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** A plugin's monogram. The tint comes from the aurora trio, picked by name so it stays put. */
export function PluginTile({ name, className }: { name: string; className?: string }) {
  let sum = 0;
  for (const char of name) sum += char.codePointAt(0) ?? 0;
  return (
    <span aria-hidden data-hue={sum % 3} className={cn("plugin-tile", className)}>
      {(name.match(/[\p{L}\p{N}]/u)?.[0] ?? "?").toUpperCase()}
    </span>
  );
}

/** A quiet label badge for plugin facts (counts, formats, notes). */
export function Chip({ tone, children }: { tone?: "ok" | "warn" | "accent"; children: ReactNode }) {
  return <Badge tone={tone}>{children}</Badge>;
}

/** What a plugin adds at a glance: one chip per kind that installs, one for everything left out. */
export function ComponentChips({ components }: { components: ComponentReport[] }) {
  const installs = components.filter((c) => c.status === "installs");
  const skipped = components.length - installs.length;
  if (components.length === 0) return null;
  return (
    <div className="flex flex-wrap gap-1.5">
      {INSTALLABLE.map((kind) => {
        const n = installs.filter((c) => c.kind === kind).length;
        return (
          n > 0 && (
            <Chip key={kind} tone="ok">
              {plural(n, KIND[kind][0].toLowerCase(), KIND[kind][1])}
            </Chip>
          )
        );
      })}
      {skipped > 0 && <Chip tone="warn">{skipped} left out</Chip>}
    </div>
  );
}

/** The full compatibility report: every part, whether it installs, and why not when it does not. */
export function Report({
  components,
  warnings,
}: {
  components: ComponentReport[];
  warnings: string[];
}) {
  return (
    <div className="space-y-2 text-xs">
      {components.length === 0 && warnings.length === 0 && (
        <p className="text-muted-foreground">No parts found.</p>
      )}
      {components.length > 0 && (
        <ul className="space-y-1.5">
          {components.map((c, i) => {
            const ok = c.status === "installs";
            const Icon = ok ? CheckCircle : MinusCircle;
            return (
              <li key={`${c.kind}-${c.name}-${i}`} className="flex gap-2">
                <Icon
                  aria-hidden
                  weight="fill"
                  className={cn("mt-0.5 size-3.5 shrink-0", ok ? "text-success" : "text-warning")}
                />
                <span className="min-w-0">
                  <span className="font-medium">
                    {KIND[c.kind][0]} · {c.name}
                  </span>{" "}
                  <span className={ok ? "text-success" : "text-warning"}>
                    {ok ? "Installs" : "Skipped"}
                  </span>
                  <span className="block break-words text-muted-foreground">{c.detail}</span>
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {warnings.map((warning) => (
        <p key={warning} className="text-warning">
          {warning}
        </p>
      ))}
    </div>
  );
}

/** A quiet "Details" toggle whose caret turns over as the panel opens. */
export function Disclosure({
  open,
  onToggle,
  label,
  children,
}: {
  open: boolean;
  onToggle: () => void;
  /** Accessible name: says what the details belong to. */
  label: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-expanded={open}
      aria-label={label}
      className="plugin-disclosure"
      onClick={onToggle}
    >
      {children}
      <CaretDown aria-hidden className="size-3" />
    </button>
  );
}

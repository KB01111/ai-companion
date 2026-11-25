import { createContext, useContext, type ReactNode } from "react";
import { createLibrary, defineComponent } from "@openuidev/react-lang";
import { z } from "zod/v4";

import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

/**
 * What a model-authored interface may do to the app. Deliberately tiny: post a visible message
 * as the user would, or open an http(s) link. There is no file, provider, tool or settings
 * access, and no way to run script: the renderer only instantiates the components below.
 */
export interface GenerativeUiActions {
  sendMessage(text: string): void;
  openUrl(url: string): void;
}

const noActions: GenerativeUiActions = { sendMessage: () => {}, openUrl: () => {} };
export const GenerativeUiActionsContext = createContext<GenerativeUiActions>(noActions);

const MAX_ACTION_TEXT = 2000;

function useActions() {
  const actions = useContext(GenerativeUiActionsContext);
  return {
    send: (text: string) => {
      const clean = text.trim();
      if (clean && clean.length <= MAX_ACTION_TEXT) actions.sendMessage(clean);
    },
    open: (url: string) => actions.openUrl(url),
  };
}

const GAPS = { s: "gap-1.5", m: "gap-3", l: "gap-5" } as const;
const TONES = {
  info: "border-link/40 bg-link/10",
  success: "border-emerald-500/40 bg-emerald-500/10",
  warning: "border-amber-500/40 bg-amber-500/10",
  error: "border-destructive/40 bg-destructive/10",
} as const;

const Cell = z.union([z.string(), z.number()]);

const Text = defineComponent({
  name: "Text",
  description: "A paragraph of plain text. Use tone muted for secondary text.",
  props: z.object({
    text: z.string(),
    tone: z.enum(["default", "muted"]).optional(),
  }),
  component: ({ props }) => (
    <p className={cn("leading-relaxed", props.tone === "muted" && "text-muted-foreground text-sm")}>
      {props.text}
    </p>
  ),
});

const Heading = defineComponent({
  name: "Heading",
  description: "A section heading. level 1 is largest, 3 is smallest (default 2).",
  props: z.object({
    text: z.string(),
    level: z.union([z.literal(1), z.literal(2), z.literal(3)]).optional(),
  }),
  component: ({ props }) => {
    const level = props.level ?? 2;
    return (
      <p
        role="heading"
        aria-level={level + 1}
        className={cn(
          "font-semibold",
          level === 1 && "text-xl",
          level === 2 && "text-lg",
          level === 3 && "text-base",
        )}
      >
        {props.text}
      </p>
    );
  },
});

const Badge = defineComponent({
  name: "Badge",
  description: "A short status label such as a tag or state.",
  props: z.object({
    label: z.string(),
    tone: z.enum(["info", "success", "warning", "error"]).optional(),
  }),
  component: ({ props }) => (
    <span
      className={cn(
        "inline-flex w-fit items-center rounded-full border px-2 py-0.5 text-xs font-medium",
        props.tone ? TONES[props.tone] : "border-border bg-muted",
      )}
    >
      {props.label}
    </span>
  ),
});

const Callout = defineComponent({
  name: "Callout",
  description: "A highlighted note. Use for tips, warnings and results worth noticing.",
  props: z.object({
    variant: z.enum(["info", "success", "warning", "error"]),
    text: z.string(),
    title: z.string().optional(),
  }),
  component: ({ props }) => (
    <div
      role="note"
      className={cn("rounded-xl border px-3.5 py-2.5 text-sm", TONES[props.variant])}
    >
      {props.title && <p className="mb-0.5 font-semibold">{props.title}</p>}
      <p className="leading-relaxed">{props.text}</p>
    </div>
  ),
});

const Stat = defineComponent({
  name: "Stat",
  description: "One headline figure with a label, and an optional hint such as a change or unit.",
  props: z.object({
    label: z.string(),
    value: z.union([z.string(), z.number()]),
    hint: z.string().optional(),
  }),
  component: ({ props }) => (
    <div className="border-border/60 bg-muted/30 min-w-28 rounded-xl border px-3.5 py-2.5">
      <p className="text-muted-foreground text-xs">{props.label}</p>
      <p className="text-xl font-semibold tabular-nums">{props.value}</p>
      {props.hint && <p className="text-muted-foreground text-xs">{props.hint}</p>}
    </div>
  ),
});

const List = defineComponent({
  name: "List",
  description: "A bulleted list, or a numbered list when ordered is true.",
  props: z.object({ items: z.array(z.string()), ordered: z.boolean().optional() }),
  component: ({ props }) => {
    const Tag = props.ordered ? "ol" : "ul";
    return (
      <Tag
        className={cn(
          "marker:text-muted-foreground ms-5 [&>li]:mt-1",
          props.ordered ? "list-decimal" : "list-disc",
        )}
      >
        {props.items.map((item, index) => (
          <li key={index} className="leading-relaxed">
            {item}
          </li>
        ))}
      </Tag>
    );
  },
});

const Table = defineComponent({
  name: "Table",
  description: "A table. columns are header labels; every row has one cell per column.",
  props: z.object({
    columns: z.array(z.string()),
    rows: z.array(z.array(Cell)),
    caption: z.string().optional(),
  }),
  component: ({ props }) => (
    <div className="border-border/60 overflow-x-auto rounded-xl border">
      <table className="w-full border-collapse text-sm">
        {props.caption && (
          <caption className="text-muted-foreground px-3 py-1.5 text-start text-xs">
            {props.caption}
          </caption>
        )}
        <thead className="bg-muted">
          <tr>
            {props.columns.map((column, index) => (
              <th key={index} scope="col" className="px-3 py-1.5 text-start font-medium">
                {column}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {props.rows.map((row, rowIndex) => (
            <tr key={rowIndex} className="border-border/50 border-t">
              {row.map((cell, cellIndex) => (
                <td key={cellIndex} className="px-3 py-1.5 tabular-nums">
                  {cell}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  ),
});

const BarChart = defineComponent({
  name: "BarChart",
  description:
    "Horizontal bars comparing values across categories. Values must be non-negative numbers.",
  props: z.object({
    title: z.string().optional(),
    items: z.array(z.object({ label: z.string(), value: z.number() })),
  }),
  component: ({ props }) => {
    const max = Math.max(1e-9, ...props.items.map((item) => Math.max(0, item.value)));
    return (
      <figure className="flex flex-col gap-1.5">
        {props.title && <figcaption className="text-sm font-medium">{props.title}</figcaption>}
        {props.items.map((item, index) => {
          const percent = Math.min(100, (Math.max(0, item.value) / max) * 100);
          return (
            <div
              key={index}
              className="grid grid-cols-[minmax(5rem,10rem)_1fr_auto] items-center gap-2 text-sm"
            >
              <span className="text-muted-foreground truncate">{item.label}</span>
              <span
                role="img"
                aria-label={`${item.label}: ${item.value}`}
                className="bg-muted h-2.5 overflow-hidden rounded-full"
              >
                <span
                  className="bg-primary block h-full rounded-full"
                  style={{ width: `${percent}%` }}
                />
              </span>
              <span className="tabular-nums">{item.value}</span>
            </div>
          );
        })}
      </figure>
    );
  },
});

const ActionButton = defineComponent({
  name: "Button",
  description:
    "A button. With message it posts that text as the user's next message; with url it opens an http(s) link. Give exactly one of the two.",
  props: z.object({
    label: z.string(),
    message: z.string().optional(),
    url: z.string().optional(),
    variant: z.enum(["primary", "secondary"]).optional(),
  }),
  component: function GenerativeButton({ props }) {
    const { send, open } = useActions();
    return (
      <Button
        type="button"
        size="sm"
        variant={props.variant === "secondary" ? "secondary" : "default"}
        onClick={(event) => {
          // Model-authored UI acts only on a real user gesture.
          if (!event.isTrusted) return;
          if (props.message) send(props.message);
          else if (props.url) open(props.url);
        }}
      >
        {props.label}
      </Button>
    );
  },
});

const FollowUps = defineComponent({
  name: "FollowUps",
  description:
    "Two to four short suggested next questions. Clicking one posts it as the user's next message. Use at most once, at the end.",
  props: z.object({ suggestions: z.array(z.string()) }),
  component: function GenerativeFollowUps({ props }) {
    const { send } = useActions();
    return (
      <div className="flex flex-wrap gap-2">
        {props.suggestions.slice(0, 4).map((suggestion, index) => (
          <Button
            key={index}
            type="button"
            size="xs"
            variant="outline"
            onClick={(event) => {
              if (event.isTrusted) send(suggestion);
            }}
          >
            {suggestion}
          </Button>
        ))}
      </div>
    );
  },
});

function Layout({
  direction,
  gap,
  children,
}: {
  direction: "row" | "column";
  gap?: keyof typeof GAPS | undefined;
  children: ReactNode;
}) {
  return (
    <div
      className={cn(
        "flex",
        direction === "row" ? "flex-row flex-wrap items-stretch" : "flex-col",
        GAPS[gap ?? "m"],
      )}
    >
      {children}
    </div>
  );
}

const Leaf = z.union([
  Text.ref,
  Heading.ref,
  Badge.ref,
  Callout.ref,
  Stat.ref,
  List.ref,
  Table.ref,
  BarChart.ref,
  ActionButton.ref,
  FollowUps.ref,
]);

const Row = defineComponent({
  name: "Row",
  description: "Lay children out side by side, wrapping when narrow. Good for Stats and Buttons.",
  props: z.object({ children: z.array(Leaf), gap: z.enum(["s", "m", "l"]).optional() }),
  component: ({ props, renderNode }) => (
    <Layout direction="row" gap={props.gap}>
      {renderNode(props.children)}
    </Layout>
  ),
});

const Card = defineComponent({
  name: "Card",
  description: "A titled panel grouping related content.",
  props: z.object({
    title: z.string().optional(),
    children: z.array(z.union([Leaf, Row.ref])),
  }),
  component: ({ props, renderNode }) => (
    <section className="border-border/60 bg-card/50 flex flex-col gap-3 rounded-2xl border p-4">
      {props.title && <p className="font-semibold">{props.title}</p>}
      {renderNode(props.children)}
    </section>
  ),
});

const Stack = defineComponent({
  name: "Stack",
  description: "The root layout: stacks cards, rows and content vertically.",
  props: z.object({
    children: z.array(z.union([Card.ref, Row.ref, Leaf])),
    gap: z.enum(["s", "m", "l"]).optional(),
  }),
  component: ({ props, renderNode }) => (
    <Layout direction="column" gap={props.gap}>
      {renderNode(props.children)}
    </Layout>
  ),
});

export const generativeUiLibrary = createLibrary({
  root: "Stack",
  components: [
    Stack,
    Card,
    Row,
    Heading,
    Text,
    Callout,
    Badge,
    Stat,
    List,
    Table,
    BarChart,
    ActionButton,
    FollowUps,
  ],
});

/** The fence language the OpenUI prompt asks the model to use. */
export const GENERATIVE_UI_FENCE = "openui-lang";

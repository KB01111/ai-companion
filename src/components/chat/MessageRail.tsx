import { useAuiState } from "@assistant-ui/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { PreviewRail, type PreviewRailItem } from "@/components/motion/preview-rail";

/** A rail is only worth its space once a conversation has a few turns to jump between. */
const MIN_PROMPTS = 3;
const USER_ROOT = '[data-slot="aui_user-message-root"]';

type Part = { type: string; text?: string };

function promptText(content: unknown): string {
  if (!Array.isArray(content)) return "";
  return (content as Part[])
    .flatMap((part) => (part.type === "text" && part.text ? [part.text] : []))
    .join(" ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * One tick per message you sent, on the thread's right edge. Pointing at a tick previews the
 * prompt; clicking scrolls to it. The tick of the prompt at the top of the view stays lit.
 */
export function MessageRail() {
  const messages = useAuiState((s) => s.thread.messages);
  const items = useMemo<PreviewRailItem[]>(() => {
    const prompts = messages.filter((m) => m.role === "user" && m.metadata?.modality !== "voice");
    return prompts.map((m, index) => {
      const text = promptText(m.content) || "Attachment";
      return {
        id: m.id,
        label: text.length > 140 ? `${text.slice(0, 139)}…` : text,
        description: `Message ${index + 1} of ${prompts.length}`,
      };
    });
  }, [messages]);
  const root = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState<string | null>(null);
  const enough = items.length >= MIN_PROMPTS;

  const viewport = () =>
    root.current
      ?.closest(".aui-thread-root")
      ?.querySelector<HTMLElement>('[data-slot="aui_thread-viewport"]') ?? null;
  const target = (id: string) =>
    viewport()?.querySelector<HTMLElement>(`${USER_ROOT}[data-message-id="${CSS.escape(id)}"]`);

  useEffect(() => {
    if (!enough) return;
    const scroller = root.current
      ?.closest(".aui-thread-root")
      ?.querySelector<HTMLElement>('[data-slot="aui_thread-viewport"]');
    if (!scroller) return;
    let frame = 0;
    const sync = () => {
      frame = 0;
      // The prompt that last crossed the upper third of the view is the one being read.
      const line = scroller.getBoundingClientRect().top + scroller.clientHeight / 3;
      let current: string | null = null;
      for (const node of scroller.querySelectorAll<HTMLElement>(USER_ROOT)) {
        if (node.getBoundingClientRect().top > line) break;
        current = node.dataset.messageId ?? current;
      }
      setActive(current ?? items[0]?.id ?? null);
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(sync);
    };
    sync();
    scroller.addEventListener("scroll", schedule, { passive: true });
    return () => {
      scroller.removeEventListener("scroll", schedule);
      cancelAnimationFrame(frame);
    };
  }, [enough, items]);

  if (!enough) return <div ref={root} hidden />;
  return (
    <div ref={root} className="message-rail">
      <PreviewRail
        label="Your messages"
        items={items}
        activeId={active}
        onSelect={(item) => {
          const node = target(item.id);
          if (!node) return;
          const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
          node.scrollIntoView({ block: "start", behavior: reduce ? "auto" : "smooth" });
          setActive(item.id);
        }}
      />
    </div>
  );
}

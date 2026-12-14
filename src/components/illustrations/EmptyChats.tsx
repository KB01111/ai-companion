import { cn } from "@/lib/utils";

/*
 * Adapted from affectUI "Ghosted Chat" (flohoeller/affectui, MIT) for an empty conversation list:
 * a few questions arrive one after another, the last carries the brand glow and a light sweeping
 * through it, and on hover Helios answers. Drawn in the app's own surfaces and accent (see
 * styles/motion-kit.css), so every accent preset and both themes restyle it. Decoration only.
 */
export function EmptyChats({ className }: { className?: string }) {
  return (
    <div className={cn("empty-chats", className)} aria-hidden="true">
      <div className="empty-chats__bubbles">
        <span className="empty-chats__bubble">Plan my week</span>
        <span className="empty-chats__bubble">Summarize this article</span>
        <span className="empty-chats__bubble empty-chats__bubble--last">
          <span className="empty-chats__shine">Explain this error?</span>
        </span>
      </div>
      <span className="empty-chats__reply">
        <span className="empty-chats__dot" />
        <span className="empty-chats__dot" />
        <span className="empty-chats__dot" />
      </span>
    </div>
  );
}

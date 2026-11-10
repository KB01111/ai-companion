import { useAuiState } from "@assistant-ui/react";
import { useStore } from "@/lib/store";
import { contextNotices } from "./context-notices";
export function ContextNotice() {
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const notices = useStore(contextNotices);
  const notice = id ? notices[id] : undefined;
  if (!notice || (!notice.fallback && !notice.omittedMessages && !notice.runtimeNotice))
    return null;
  return (
    <p role="status" className="mb-3 text-xs text-muted-foreground">
      {notice.fallback && (
        <>
          Using a {notice.contextWindow}-token fallback because model capacity is unknown. Set the
          supported limit in model Parameters.{" "}
        </>
      )}
      {notice.omittedMessages > 0 && (
        <>Older messages omitted from model context. Full history remains saved.</>
      )}
      {notice.runtimeNotice && <> {notice.runtimeNotice}</>}
    </p>
  );
}

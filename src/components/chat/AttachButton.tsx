import { useAui } from "@assistant-ui/react";
import { PaperclipIcon } from "@phosphor-icons/react/dist/csr/Paperclip";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import { assetAttachment } from "@/runtime/asset-attachments";

export function AttachButton() {
  const aui = useAui();
  const [busy, setBusy] = useState(false);
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      className="h-7 rounded-full px-2.5 text-xs text-muted-foreground"
      disabled={busy}
      aria-label="Attach file"
      onClick={() => {
        setBusy(true);
        void (async () => {
          const item = aui.threadListItem();
          const owner = item.getState().remoteId ?? (await item.initialize()).remoteId;
          const asset = await api.pickAsset(owner);
          if (asset && aui.threadListItem().getState().remoteId !== owner)
            throw new Error(
              "The conversation changed while choosing the file. Attach it again in the intended conversation.",
            );
          if (asset) await aui.composer().addAttachment(assetAttachment(asset));
        })()
          .catch((e) => notify("error", errorMessage(e)))
          .finally(() => setBusy(false));
      }}
    >
      <PaperclipIcon className="size-4" />
      <span className="sr-only">Attach file</span>
    </Button>
  );
}

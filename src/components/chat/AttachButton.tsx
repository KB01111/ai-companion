import { useAui } from "@assistant-ui/react";
import { PaperclipIcon } from "@phosphor-icons/react/dist/csr/Paperclip";
import { useState } from "react";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import { assetAttachment } from "@/runtime/asset-attachments";
import { resolveThreadOwner } from "@/runtime/thread-owner";
import { ComposerTool } from "./ComposerMoreMenu";

/** Attaches a file from disk: the first item in the composer's "+" menu. */
export function AttachButton() {
  const aui = useAui();
  const [busy, setBusy] = useState(false);
  return (
    <ComposerTool
      label="Attach file"
      menuLabel="Attach a file"
      disabled={busy}
      icon={<PaperclipIcon className="size-4" />}
      onClick={() => {
        setBusy(true);
        void (async () => {
          const owner = await resolveThreadOwner(aui);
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
    />
  );
}

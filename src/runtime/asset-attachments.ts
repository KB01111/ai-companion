import type { AttachmentAdapter, CompleteAttachment } from "@assistant-ui/react";
import type { AssetRef, MessagePart } from "@/bindings";
import { api } from "@/lib/tauri";

export function assetAttachment(asset: AssetRef): CompleteAttachment {
  return {
    id: asset.id,
    type: "document",
    name: asset.filename,
    contentType: asset.mime,
    status: { type: "complete" },
    content: [{ type: "data", name: "helios-content", data: { type: "asset", asset } }],
  };
}

export function storedAttachments(parts: readonly MessagePart[]): CompleteAttachment[] {
  return parts.flatMap((p) => (p.type === "asset" ? [assetAttachment(p.asset)] : []));
}

/** Browser drops/pastes have a strict 4 MiB cap before any array allocation or IPC. */
export function createAssetAdapter(owner: () => Promise<string>): AttachmentAdapter {
  let imports: Promise<void> = Promise.resolve();
  return {
    accept:
      ".txt,.md,.markdown,.csv,.json,.rs,.ts,.tsx,.js,.jsx,.py,.css,.html,.xml,.yaml,.yml,.toml,.cs,.cpp,.h,.go,.java,.sql,.sh,.ps1,.docx,.xlsx,.png,.jpg,.jpeg,.webp,.pdf,.wav,.mp3",
    async add({ file }) {
      if (!file.size || file.size > 4 * 1024 * 1024)
        throw new Error("Drop or paste files up to 4 MiB. Use Attach file for up to 32 MiB.");
      const id = await owner();
      const pending = imports.then(async () => {
        const asset = await api.importAssetBytes(
          id,
          file.name,
          Array.from(new Uint8Array(await file.arrayBuffer())),
        );
        return {
          ...assetAttachment(asset),
          file,
          status: { type: "requires-action" as const, reason: "composer-send" as const },
        };
      });
      imports = pending.then(
        () => undefined,
        () => undefined,
      );
      return pending;
    },
    send(attachment) {
      return Promise.resolve({
        ...attachment,
        status: { type: "complete" as const },
        content: attachment.content ?? [],
      });
    },
    async remove() {
      /* Immutable imports remain owned by this chat; deleting the chat releases them. */
    },
  };
}

import { useEffect, useState } from "react";
import { useAuiState } from "@assistant-ui/react";
import type { AssetRef, MessagePart } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";
import { Button } from "@/components/ui/button";

function AssetCard({ asset }: { asset: AssetRef }) {
  const [preview, setPreview] = useState<string>();
  const [error, setError] = useState<string>();
  useEffect(() => {
    let alive = true;
    let url: string | undefined;
    if (asset.mime.startsWith("image/") || asset.mime.startsWith("audio/")) {
      void (async () => {
        const chunks: Uint8Array<ArrayBuffer>[] = [];
        if (asset.mime.startsWith("image/")) {
          chunks.push(new Uint8Array(await api.readAssetPreview(asset.conversationId, asset.id)));
        } else {
          for (let offset = 0; offset < asset.size && alive;) {
            const bytes = await api.readAsset(asset.conversationId, asset.id, offset);
            if (!bytes.length) throw new Error("Attachment ended unexpectedly.");
            chunks.push(new Uint8Array(bytes));
            offset += bytes.length;
          }
        }
        if (alive) {
          url = URL.createObjectURL(
            new Blob(chunks, { type: asset.mime.startsWith("image/") ? "image/png" : asset.mime }),
          );
          setPreview(url);
        }
      })().catch((e) => {
        if (alive) setError(errorMessage(e));
      });
    }
    return () => {
      alive = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [asset.id, asset.conversationId, asset.mime, asset.size]);
  return (
    <div className="my-2 max-w-sm rounded-lg border border-border p-3 text-sm">
      {preview && asset.mime.startsWith("image/") && (
        <img src={preview} alt={asset.filename} className="max-h-64 rounded object-contain" />
      )}
      {preview && asset.mime.startsWith("audio/") && (
        <audio src={preview} controls preload="metadata" />
      )}
      <p className="truncate">{asset.filename}</p>
      <span className="text-muted-foreground">{Math.ceil(asset.size / 1024)} KiB</span>
      <Button
        variant="ghost"
        size="sm"
        onClick={() => {
          void api
            .exportAsset(asset.conversationId, asset.id)
            .catch((e) => setError(errorMessage(e)));
        }}
      >
        Save file
      </Button>
      {error && <p role="alert">{error}</p>}
    </div>
  );
}

export function ContentData({ data }: { data: MessagePart }) {
  switch (data.type) {
    case "asset":
      return <AssetCard key={data.asset.id} asset={data.asset} />;
    case "audio":
      return (
        <>
          <AssetCard key={data.asset.id} asset={data.asset} />
          {data.transcript && <p>{data.transcript}</p>}
        </>
      );
    case "artifact":
      return (
        <section>
          <p>
            {data.artifact.title} · Version {data.artifact.version}
          </p>
          <AssetCard key={data.artifact.asset.id} asset={data.artifact.asset} />
        </section>
      );
    case "reasoning-summary":
      return (
        <details className="my-2 text-sm">
          <summary>Reasoning summary</summary>
          <p className="whitespace-pre-wrap">{data.text}</p>
        </details>
      );
    case "citation":
      return (
        <blockquote className="my-2 border-l-2 border-primary pl-3 text-sm">
          <button
            className="text-primary underline"
            onClick={() => {
              void api.openExternal(data.citation.url).catch(() => undefined);
            }}
          >
            {data.citation.title}
          </button>
          <p>{data.citation.excerpt}</p>
        </blockquote>
      );
    default:
      return null;
  }
}

export function OwnedUserAttachments() {
  const attachments = useAuiState((s) => (s.message.role === "user" ? s.message.attachments : []));
  return (
    <>
      {attachments
        .flatMap((a) => a.content)
        .map((p, i) =>
          p.type === "data" && p.name === "helios-content" ? (
            <ContentData key={i} data={p.data as MessagePart} />
          ) : null,
        )}
    </>
  );
}

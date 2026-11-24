import { useEffect, useState } from "react";
import { useAuiState } from "@assistant-ui/react";
import { CaretRightIcon } from "@phosphor-icons/react/dist/csr/CaretRight";
import type { AssetRef, MessagePart } from "@/bindings";
import { api, errorMessage } from "@/lib/tauri";
import { Button } from "@/components/ui/button";
import { SourcePanel } from "./SourcePanel";
import { closedTemporaryChats } from "@/runtime/temporary-lifecycle";
import { ArtifactInspector } from "@/features/analysis/AnalysisControls";
import { AudioTranscription } from "./AudioTranscription";

function AssetCard({ asset }: { asset: AssetRef }) {
  const [preview, setPreview] = useState<string>();
  const [error, setError] = useState<string>();
  const [working, setWorking] = useState(false);
  const [context, setContext] = useState<string>();
  const [added, setAdded] = useState(false);
  useEffect(() => {
    let alive = true;
    let url: string | undefined;
    const unsubscribeClosed = closedTemporaryChats.subscribe(() => {
      if (closedTemporaryChats.get().has(asset.conversationId)) {
        alive = false;
        if (url) URL.revokeObjectURL(url);
        setPreview(undefined);
        setContext(undefined);
      }
    });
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
      unsubscribeClosed();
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
      {asset.mime.startsWith("audio/") && <AudioTranscription key={asset.id} asset={asset} />}
      {(asset.mime === "text/plain" ||
        asset.mime === "application/pdf" ||
        asset.mime.includes("officedocument")) && (
        <Button
          variant="ghost"
          size="sm"
          disabled={working}
          onClick={() => {
            setWorking(true);
            void api
              .readAssetContext(asset.conversationId, asset.id)
              .then(
                (text) =>
                  !closedTemporaryChats.get().has(asset.conversationId) &&
                  setContext(
                    text ??
                      "No saved document context. Attach this document again to extract local context.",
                  ),
              )
              .catch((e) => setError(errorMessage(e)))
              .finally(() => setWorking(false));
          }}
        >
          Preview document context
        </Button>
      )}
      {context && (
        <details open className="my-2">
          <summary>Document context</summary>
          <p className="max-h-64 overflow-auto whitespace-pre-wrap text-xs">{context}</p>
        </details>
      )}
      {(asset.mime.startsWith("image/") || asset.mime === "application/pdf") && (
        <Button
          variant="ghost"
          size="sm"
          disabled={working}
          onClick={() => {
            setWorking(true);
            void api
              .describeAttachment(asset.conversationId, asset.id)
              .catch((e) => setError(errorMessage(e)))
              .finally(() => setWorking(false));
          }}
        >
          Describe attachment
        </Button>
      )}
      {asset.provenance !== "user" && (
        <p className="text-xs text-muted-foreground">
          {asset.provenance === "explicit-primary-display-screenshot"
            ? "Explicit primary display capture"
            : asset.provenance === "explicit-display-screenshot"
              ? "Explicit display capture"
              : asset.provenance}
        </p>
      )}
      {!asset.conversationId.startsWith("temporary-") && (
        <Button
          variant="ghost"
          size="sm"
          disabled={working || added}
          onClick={() => {
            setWorking(true);
            void api
              .editContext(asset.conversationId, { type: "addKnowledge", assetId: asset.id })
              .then(() => setAdded(true))
              .catch((e) => setError(errorMessage(e)))
              .finally(() => setWorking(false));
          }}
        >
          {added ? "Added to project knowledge" : "Add to project knowledge"}
        </Button>
      )}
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
          <ArtifactInspector artifact={data.artifact} />
        </section>
      );
    case "reasoning-summary":
      return (
        <details className="group/reasoning my-1.5">
          <summary className="flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-sm text-xs text-muted-foreground transition-colors outline-none select-none hover:text-foreground focus-visible:ring-1 focus-visible:ring-ring motion-reduce:transition-none [&::-webkit-details-marker]:hidden">
            Reasoning summary
            <CaretRightIcon
              aria-hidden
              className="size-3 transition-transform group-open/reasoning:rotate-90 motion-reduce:transition-none"
            />
          </summary>
          <p className="mt-1.5 border-l border-border pl-3 text-sm whitespace-pre-wrap text-muted-foreground">
            {data.text}
          </p>
        </details>
      );
    case "citation":
      return <SourcePanel sources={[data.citation]} />;
    default:
      return null;
  }
}

// Selectors must never return a fresh array literal (the store re-renders on every new identity),
// so the empty case shares one constant.
const NO_ATTACHMENTS: never[] = [];

export function OwnedUserAttachments() {
  const attachments = useAuiState((s) =>
    s.message.role === "user" ? s.message.attachments : NO_ATTACHMENTS,
  );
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

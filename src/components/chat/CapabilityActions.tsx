import { useAui } from "@assistant-ui/react";
import { useState } from "react";
import { MagnifyingGlassIcon } from "@phosphor-icons/react/dist/csr/MagnifyingGlass";
import { CameraIcon } from "@phosphor-icons/react/dist/csr/Camera";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import { assetAttachment } from "@/runtime/asset-attachments";

export function CapabilityActions() {
  const aui = useAui();
  const [open, setOpen] = useState(false);
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  async function owner() {
    const item = aui.threadListItem();
    return item.getState().remoteId ?? (await item.initialize()).remoteId;
  }
  async function research(extract: boolean) {
    setBusy(true);
    setError(undefined);
    try {
      await api.researchAction(await owner(), input, extract);
      setOpen(false);
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="size-7 rounded-full p-0 text-muted-foreground"
        disabled={busy}
        aria-label="Research"
        title="Research the web: search a query or read a public URL"
        onClick={() => {
          setInput(aui.composer().getState().text);
          setError(undefined);
          setOpen(true);
        }}
      >
        <MagnifyingGlassIcon className="size-4" />
      </Button>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="size-7 rounded-full p-0 text-muted-foreground"
        disabled={busy}
        aria-label="Attach screenshot of primary display"
        title="Capture the primary display, including visible windows. Review the attachment before sending."
        onClick={() => {
          setBusy(true);
          void (async () => {
            const id = await owner();
            const asset = await api.captureScreenshot(id);
            if (aui.threadListItem().getState().remoteId !== id)
              throw new Error(
                "The conversation changed during capture. Capture again in the intended conversation.",
              );
            await aui.composer().addAttachment(assetAttachment(asset));
          })()
            .catch((e) => notify("error", errorMessage(e)))
            .finally(() => setBusy(false));
        }}
      >
        <CameraIcon className="size-4" />
        <span className="sr-only">Screenshot</span>
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent className="sm:max-w-lg">
          <DialogHeader>
            <DialogTitle>Research the web</DialogTitle>
            <DialogDescription>
              Send a query or public source URL to Tavily. Results and source excerpts are saved in
              this chat. Private and local sites are blocked.
            </DialogDescription>
          </DialogHeader>
          <label className="space-y-2 text-sm">
            Search query or public URL
            <input
              aria-label="Search query or public URL"
              className="w-full rounded-md border bg-background px-3 py-2"
              value={input}
              maxLength={2000}
              onChange={(e) => setInput(e.target.value)}
            />
          </label>
          <div className="flex gap-2">
            <Button disabled={busy || !input.trim()} onClick={() => void research(false)}>
              Search web
            </Button>
            <Button
              variant="outline"
              disabled={busy || !/^https?:\/\//i.test(input.trim())}
              onClick={() => void research(true)}
            >
              Extract source
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            Progress and Cancel operation appear below the composer. You can continue in either
            window.
          </p>
          {error && (
            <p role="alert" className="text-sm text-destructive">
              {error}
            </p>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}

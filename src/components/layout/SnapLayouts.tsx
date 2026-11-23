"use client";

import { useCallback, useEffect, useRef, useState } from "react";

import { CaptionGlyph } from "@/components/layout/caption-glyph";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { SNAP_ZONES, type SnapZone } from "@/features/window-controls/window-state";
import { cn } from "@/lib/utils";

/** How long the pointer must rest on the maximize button before the layouts appear. */
const DWELL_MS = 400;
/** Leaving the button or the flyout closes it after this grace, so moving between them is safe. */
const CLOSE_GRACE_MS = 300;

const ZONE_LABELS: Record<SnapZone, string> = {
  snapLeft: "Snap left",
  snapRight: "Snap right",
  snapTopLeft: "Snap to top-left corner",
  snapTopRight: "Snap to top-right corner",
  snapBottomLeft: "Snap to bottom-left corner",
  snapBottomRight: "Snap to bottom-right corner",
};

/** Where a zone's filled area sits inside its little window preview. */
const ZONE_FILL: Record<SnapZone, string> = {
  snapLeft: "top-0 bottom-0 left-0 w-1/2",
  snapRight: "top-0 bottom-0 right-0 w-1/2",
  snapTopLeft: "top-0 left-0 h-1/2 w-1/2",
  snapTopRight: "top-0 right-0 h-1/2 w-1/2",
  snapBottomLeft: "bottom-0 left-0 h-1/2 w-1/2",
  snapBottomRight: "bottom-0 right-0 h-1/2 w-1/2",
};

function ZoneButton({ zone, onSnap }: { zone: SnapZone; onSnap: (zone: SnapZone) => void }) {
  return (
    <button
      type="button"
      aria-label={ZONE_LABELS[zone]}
      onClick={() => onSnap(zone)}
      className="aui-snap-zone hover:bg-accent/60 focus-visible:ring-ring focus-visible:bg-accent/60 active:scale-95 rounded-md p-1 outline-none focus-visible:ring-1 motion-reduce:active:scale-100"
    >
      <span
        aria-hidden
        className="border-border/70 bg-muted/40 relative block h-7 w-10 rounded-[4px] border"
      >
        <span className={cn("bg-primary/70 absolute rounded-[2px]", ZONE_FILL[zone])} />
      </span>
    </button>
  );
}

/**
 * The main window's maximize button with the Windows 11 snap-layouts flyout: rest the pointer on
 * it (or focus it with the keyboard) and both halves plus the four corners appear below. Picking a
 * zone moves the window through `control_main`; clicking the button itself still maximizes.
 */
export function SnapLayouts({
  maximized,
  onToggle,
  onSnap,
}: {
  maximized: boolean;
  onToggle: () => void;
  onSnap: (zone: SnapZone) => void;
}) {
  const [open, setOpen] = useState(false);
  const openTimer = useRef(0);
  const closeTimer = useRef(0);
  const triggerRef = useRef<HTMLButtonElement>(null);
  /** Opened from the keyboard, so the flyout may take focus (a pointer hover must not). */
  const openedByKeyboard = useRef(false);
  /** Only a close that happens while focus is inside the flyout should restore the trigger. */
  const focusInside = useRef(false);
  /** Guards the trigger's focus handler while focus is being restored programmatically. */
  const suppressFocusOpen = useRef(false);

  const clearTimers = useCallback(() => {
    clearTimeout(openTimer.current);
    clearTimeout(closeTimer.current);
  }, []);
  useEffect(() => clearTimers, [clearTimers]);

  const closeNow = useCallback(() => {
    clearTimers();
    setOpen(false);
  }, [clearTimers]);
  const openNow = useCallback(
    (byKeyboard = false) => {
      clearTimers();
      openedByKeyboard.current = byKeyboard;
      setOpen(true);
    },
    [clearTimers],
  );
  const scheduleOpen = useCallback(() => {
    clearTimeout(closeTimer.current);
    if (open) return;
    clearTimeout(openTimer.current);
    openTimer.current = window.setTimeout(() => openNow(false), DWELL_MS);
  }, [open, openNow]);
  const scheduleClose = useCallback(() => {
    clearTimeout(openTimer.current);
    if (!open) return;
    clearTimeout(closeTimer.current);
    closeTimer.current = window.setTimeout(() => setOpen(false), CLOSE_GRACE_MS);
  }, [open]);

  // Radix closes on Escape and on clicks outside the flyout; both arrive as `false` here.
  const handleOpenChange = useCallback(
    (next: boolean) => {
      if (!next) closeNow();
    },
    [closeNow],
  );

  const snap = useCallback(
    (zone: SnapZone) => {
      closeNow();
      onSnap(zone);
    },
    [closeNow, onSnap],
  );

  return (
    <Popover open={open} onOpenChange={handleOpenChange}>
      <PopoverAnchor asChild>
        <TooltipIconButton
          ref={triggerRef}
          tooltip={maximized ? "Restore" : "Maximize"}
          aria-haspopup="dialog"
          aria-expanded={open}
          className="no-drag window-caption"
          onMouseEnter={scheduleOpen}
          onMouseLeave={scheduleClose}
          onFocus={(event) => {
            // A mouse click also focuses the button; only keyboard focus opens the flyout.
            // A focus restored after closing the flyout must not reopen it.
            if (suppressFocusOpen.current) return;
            if (event.currentTarget.matches(":focus-visible")) openNow(true);
          }}
          onClick={() => {
            // Clicking the button maximizes; it never leaves the flyout dangling.
            closeNow();
            onToggle();
          }}
        >
          <CaptionGlyph kind={maximized ? "restore" : "maximize"} />
        </TooltipIconButton>
      </PopoverAnchor>
      <PopoverContent
        side="bottom"
        align="end"
        sideOffset={6}
        aria-label="Snap layouts"
        onMouseEnter={() => clearTimeout(closeTimer.current)}
        onMouseLeave={scheduleClose}
        // A hover flyout must not steal focus; a keyboard open puts focus in the first zone.
        onOpenAutoFocus={(event) => {
          if (!openedByKeyboard.current) event.preventDefault();
        }}
        onFocusCapture={() => {
          focusInside.current = true;
        }}
        onBlurCapture={() => {
          focusInside.current = false;
        }}
        // Escape and keyboard activation close while focus is inside, so return it to the
        // maximize button. Pointer hovers and outside clicks leave focus where the user put it.
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (!focusInside.current) return;
          focusInside.current = false;
          suppressFocusOpen.current = true;
          triggerRef.current?.focus();
          // focus() dispatches synchronously; clear the guard for the next real focus.
          window.setTimeout(() => {
            suppressFocusOpen.current = false;
          }, 0);
        }}
        className="aui-snap-layouts bg-popover text-popover-foreground dark:border-white/[0.08] dark:bg-[#0F1623] data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[state=open]:animate-in data-[state=open]:fade-in-0 data-[state=open]:zoom-in-95 z-50 flex w-auto gap-2 rounded-xl border p-2 shadow-lg"
      >
        <div role="group" aria-label="Halves" className="flex gap-1">
          {SNAP_ZONES.slice(0, 2).map((zone) => (
            <ZoneButton key={zone} zone={zone} onSnap={snap} />
          ))}
        </div>
        <div role="group" aria-label="Corners" className="grid grid-cols-2 gap-1">
          {SNAP_ZONES.slice(2).map((zone) => (
            <ZoneButton key={zone} zone={zone} onSnap={snap} />
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}

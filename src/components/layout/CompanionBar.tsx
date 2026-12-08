import { Logo } from "@/components/brand/Logo";

/** The Helios mark at the start of the bar: the handle that moves the window. */
export function CompanionBarGrip() {
  return (
    <div className="companion-bar-grip" data-tauri-drag-region aria-hidden>
      <Logo variant="small" className="companion-bar-grip__mark" />
    </div>
  );
}

import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { PlusIcon } from "@phosphor-icons/react/dist/csr/Plus";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";

interface MoreMenu {
  /** The open menu's list, or null while it is closed. */
  target: HTMLElement | null;
  /** Closes the menu after an item was chosen, handing focus back to the menu button. */
  chosen: () => void;
}

const MoreMenuContext = createContext<MoreMenu | null>(null);

/** The "+" button's size: the panel opens over it and closes back into it. */
const MORPH_TRIGGER_SIZE = 28;

/**
 * The composer's "+" menu, as a morph menu after skecher-ui "Morph Menu" (CoDesign-Spa27/skecher-ui):
 * the round button itself grows into the panel, anchored over it, and its "+" turns into the close
 * "×" in the same spot (styles/motion-kit.css). The composer's "+" menu: attachments and the less frequent tools behind one button, so the
 * row under the message keeps only what is used on most messages. The tools themselves stay mounted
 * in the composer, so their dialogs, running work and state survive the menu closing; only their
 * triggers render inside the menu (see `ComposerTool`).
 */
export function ComposerMoreMenu({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [list, setList] = useState<HTMLElement | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const choosing = useRef(false);
  const chosen = useCallback(() => {
    // Move focus first: a dialog the item opens returns focus to whatever had it when it opened,
    // and the item itself disappears with the menu.
    choosing.current = true;
    button.current?.focus();
    setOpen(false);
  }, []);
  const menu = useMemo(() => ({ target: open ? list : null, chosen }), [open, list, chosen]);
  return (
    <MoreMenuContext value={menu}>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button
            ref={button}
            type="button"
            variant="ghost"
            size="sm"
            className="composer-add size-7 rounded-full p-0 text-muted-foreground data-[state=open]:bg-foreground/[0.08] data-[state=open]:text-foreground"
            aria-label="Add files and tools"
            title="Add files and tools"
          >
            <PlusIcon
              weight="bold"
              className="size-4 transition-transform duration-200 ease-(--ease-out) in-data-[state=open]:rotate-45 motion-reduce:transition-none"
            />
          </Button>
        </PopoverTrigger>
        <PopoverContent
          side="top"
          align="start"
          // Cover the button exactly: the panel's bottom-left corner is the button's.
          sideOffset={-MORPH_TRIGGER_SIZE}
          avoidCollisions={false}
          className="composer-morph-menu w-64 rounded-2xl p-0"
          onCloseAutoFocus={(event) => {
            // The chosen item already placed focus; do not pull it back out of its dialog.
            if (choosing.current) event.preventDefault();
            choosing.current = false;
          }}
        >
          <div className="composer-morph-menu__body">
            <div
              ref={setList}
              role="group"
              aria-label="Add files and tools"
              className="flex flex-col p-1"
            />
          </div>
          <div className="composer-morph-menu__footer">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              className="composer-morph-menu__close focus-ring size-7 rounded-full p-0 has-[>svg]:px-0 hover:bg-transparent hover:text-foreground active:scale-100"
              aria-label="Close menu"
              onClick={() => setOpen(false)}
            >
              <PlusIcon weight="bold" className="size-4" />
            </Button>
            <span className="composer-morph-menu__title">Add files and tools</span>
          </div>
        </PopoverContent>
      </Popover>
      {children}
    </MoreMenuContext>
  );
}

interface ComposerToolProps {
  /** The accessible name of the icon button, and the item's text inside the menu. */
  label: string;
  /** A shorter text for the menu item when `label` is long. */
  menuLabel?: string;
  title?: string;
  icon: ReactNode;
  disabled?: boolean;
  onClick: () => void;
}

/**
 * A tool trigger: an item in the surrounding `ComposerMoreMenu`, or a round icon button when
 * rendered on its own.
 */
export function ComposerTool({
  label,
  menuLabel,
  title,
  icon,
  disabled,
  onClick,
}: ComposerToolProps) {
  const menu = useContext(MoreMenuContext);
  if (!menu) {
    return (
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="size-7 rounded-full p-0 text-muted-foreground"
        disabled={disabled}
        aria-label={label}
        title={title ?? label}
        onClick={onClick}
      >
        {icon}
      </Button>
    );
  }
  if (!menu.target) return null;
  return createPortal(
    <Button
      type="button"
      variant="ghost"
      size="sm"
      disabled={disabled}
      title={title}
      className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm text-foreground outline-none transition-colors hover:bg-foreground/[0.06] focus-visible:bg-foreground/[0.06] focus-ring disabled:opacity-50 motion-reduce:transition-none [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-muted-foreground justify-start h-auto font-normal whitespace-normal transition-colors hover:text-foreground active:scale-100"
      onClick={() => {
        menu.chosen();
        onClick();
      }}
    >
      {icon}
      {menuLabel ?? label}
    </Button>,
    menu.target,
  );
}

import { AppWindowIcon } from "@phosphor-icons/react/dist/csr/AppWindow";
import { BookmarkSimpleIcon } from "@phosphor-icons/react/dist/csr/BookmarkSimple";
import { BooksIcon } from "@phosphor-icons/react/dist/csr/Books";
import { ChartBarIcon } from "@phosphor-icons/react/dist/csr/ChartBar";
import { FileTextIcon } from "@phosphor-icons/react/dist/csr/FileText";
import { FolderOpenIcon } from "@phosphor-icons/react/dist/csr/FolderOpen";
import { GlobeIcon } from "@phosphor-icons/react/dist/csr/Globe";
import { ImageIcon } from "@phosphor-icons/react/dist/csr/Image";
import { PencilSimpleLineIcon } from "@phosphor-icons/react/dist/csr/PencilSimpleLine";
import { PlugsConnectedIcon } from "@phosphor-icons/react/dist/csr/PlugsConnected";
import { TerminalWindowIcon } from "@phosphor-icons/react/dist/csr/TerminalWindow";
import type { ComponentType, ReactNode } from "react";

import { cn } from "@/lib/utils";

import { toolKind, type ToolKind } from "./tool-labels";

const ICONS: Record<ToolKind, ComponentType<{ className?: string }>> = {
  web: GlobeIcon,
  read: FileTextIcon,
  write: PencilSimpleLineIcon,
  folder: FolderOpenIcon,
  command: TerminalWindowIcon,
  analysis: ChartBarIcon,
  knowledge: BooksIcon,
  image: ImageIcon,
  memory: BookmarkSimpleIcon,
  app: AppWindowIcon,
  generic: PlugsConnectedIcon,
};

/** The still icon for a kind of tool call, used once the call has finished. */
export function ToolKindIcon({ toolName, className }: { toolName: string; className?: string }) {
  const Icon = ICONS[toolKind(toolName)];
  return <Icon className={className} />;
}

const delay = (seconds: number) => ({ animationDelay: `${seconds}s` });

/*
 * Each scene is drawn on a 40 x 28 grid in the muted text colour, with the aurora colours marking
 * the part that moves. The motion is CSS (styles/index.css, "Tool activity"), so it pauses with a
 * hidden window and stops under reduced motion and forced colours, leaving a complete still icon.
 */
const SCENES: Record<ToolKind, ReactNode> = {
  // A lens sweeping across result lines.
  web: (
    <>
      {[7, 13, 19].map((y, i) => (
        <rect
          key={y}
          x="5"
          y={y}
          width={i === 1 ? 20 : 28}
          height="2.2"
          rx="1.1"
          className="act-line fill-current"
          style={delay(i * 0.22)}
        />
      ))}
      <g className="act-sweep">
        <circle cx="20" cy="12" r="5.6" className="act-accent-stroke fill-background/70" />
        <path d="m24.2 16.2 3.8 3.8" className="act-accent-stroke" />
      </g>
    </>
  ),
  // A page with a highlight travelling down its lines.
  read: (
    <>
      <rect x="9" y="2.5" width="22" height="23" rx="3" className="act-stroke" />
      {[8, 12, 16, 20].map((y, i) => (
        <rect
          key={y}
          x="13"
          y={y}
          width={i === 3 ? 8 : 14}
          height="1.8"
          rx="0.9"
          className="fill-current opacity-45"
        />
      ))}
      <rect x="11" y="6.6" width="18" height="4.6" rx="1.6" className="act-scan act-accent-fill" />
    </>
  ),
  // Lines writing themselves, one after another, behind a moving nib.
  write: (
    <>
      <rect x="6" y="2.5" width="22" height="23" rx="3" className="act-stroke" />
      {[9, 14, 19].map((y, i) => (
        <path
          key={y}
          d={`M10 ${y}h${i === 2 ? 8 : 14}`}
          pathLength={1}
          className="act-write act-accent-stroke"
          style={delay(i * 0.5)}
        />
      ))}
      <g className="act-nib">
        <path d="m27 17 6-6 3 3-6 6-4 1z" className="act-stroke fill-background" />
      </g>
    </>
  ),
  // Files lifting out of an open folder.
  folder: (
    <>
      {[12, 19, 26].map((x, i) => (
        <rect
          key={x}
          x={x - 2.5}
          y="5"
          width="5"
          height="7"
          rx="1"
          className="act-rise act-accent-fill"
          style={delay(i * 0.28)}
        />
      ))}
      <path
        d="M5 11.5a2 2 0 0 1 2-2h7l2.5 2.5H33a2 2 0 0 1 2 2V22a2.5 2.5 0 0 1-2.5 2.5h-25A2.5 2.5 0 0 1 5 22z"
        className="act-stroke fill-background"
      />
    </>
  ),
  // A terminal typing a command, with a blinking cursor.
  command: (
    <>
      <rect x="4" y="3" width="32" height="22" rx="3.2" className="act-stroke" />
      <path d="m9 10 3.5 3L9 16" className="act-accent-stroke" />
      <rect x="15" y="12" width="14" height="2" rx="1" className="act-type fill-current" />
      <rect
        x="15"
        y="17.5"
        width="9"
        height="2"
        rx="1"
        className="act-type fill-current opacity-50"
        style={delay(0.7)}
      />
      <rect x="30.5" y="11" width="1.8" height="4" rx="0.6" className="act-blink act-accent-fill" />
    </>
  ),
  // Bars finding their height under a trend line.
  analysis: (
    <>
      <path d="M5 24.5h30" className="act-stroke" />
      {[
        [8, 10],
        [15, 16],
        [22, 8],
        [29, 19],
      ].map(([x, h], i) => (
        <rect
          key={x}
          x={x}
          y={23 - h!}
          width="4.5"
          height={h}
          rx="1.4"
          className="act-bar act-accent-fill"
          style={delay(i * 0.18)}
        />
      ))}
    </>
  ),
  // Related notes lighting up around the one being looked for.
  knowledge: (
    <>
      {[
        [8, 7],
        [32, 6],
        [7, 22],
        [33, 21],
      ].map(([x, y], i) => (
        <g key={`${x}-${y}`}>
          <path
            d={`M${x} ${y}L20 14`}
            pathLength={1}
            className="act-link act-stroke"
            style={delay(i * 0.3)}
          />
          <circle cx={x} cy={y} r="2.6" className="act-node fill-current" style={delay(i * 0.3)} />
        </g>
      ))}
      <circle cx="20" cy="14" r="4.2" className="act-core act-accent-fill" />
    </>
  ),
  // A picture developing inside its frame.
  image: (
    <>
      <rect x="5" y="3" width="30" height="22" rx="3.2" className="act-stroke" />
      <g className="act-develop">
        <circle cx="13" cy="10" r="2.6" className="act-accent-fill" />
        <path d="m7 22 8-8 5 5 4-4 9 7z" className="act-accent-fill opacity-70" />
      </g>
      <rect x="6" y="4" width="3" height="20" rx="1.5" className="act-wipe fill-current" />
    </>
  ),
  // A note settling into the stack that is kept.
  memory: (
    <>
      <path d="M9 17v5.5a2 2 0 0 0 2 2h18a2 2 0 0 0 2-2V17" className="act-stroke" />
      <rect x="12" y="16" width="16" height="2" rx="1" className="fill-current opacity-45" />
      <rect x="13" y="3" width="14" height="9" rx="2" className="act-drop act-accent-fill" />
    </>
  ),
  // A pointer clicking a control in a small window.
  app: (
    <>
      <rect x="4" y="3" width="32" height="22" rx="3.2" className="act-stroke" />
      <path d="M4 9h32" className="act-stroke" />
      <rect x="9" y="13.5" width="12" height="6" rx="3" className="act-press act-accent-fill" />
      <path d="m24 13 8 3-3.4 1.4L27 21z" className="act-pointer act-stroke fill-background" />
    </>
  ),
  // A request going out to another service and its answer coming back.
  generic: (
    <>
      <rect x="3.5" y="9" width="10" height="10" rx="3" className="act-stroke" />
      <rect x="26.5" y="9" width="10" height="10" rx="3" className="act-stroke" />
      <path d="M14 14h12" className="act-stroke opacity-40" />
      <circle cx="15" cy="14" r="1.8" className="act-packet act-accent-fill" />
      <circle cx="15" cy="14" r="1.8" className="act-packet act-accent-fill" style={delay(0.8)} />
    </>
  ),
};

/**
 * A small looping illustration of what a running tool call is doing: searching, reading, writing,
 * running a command and so on. Decorative; the text beside it carries the meaning.
 */
export function ToolScene({ toolName, className }: { toolName: string; className?: string }) {
  const kind = toolKind(toolName);
  return (
    <svg
      viewBox="0 0 40 28"
      fill="none"
      aria-hidden
      focusable="false"
      data-activity={kind}
      className={cn("tool-scene shrink-0 text-muted-foreground", className)}
    >
      {SCENES[kind]}
    </svg>
  );
}

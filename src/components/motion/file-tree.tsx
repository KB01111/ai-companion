import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { type KeyboardEvent, useCallback, useId, useMemo, useRef, useState } from "react";
import { CaretRightIcon } from "@phosphor-icons/react/dist/csr/CaretRight";
import { FileIcon } from "@phosphor-icons/react/dist/csr/File";
import { FolderIcon } from "@phosphor-icons/react/dist/csr/Folder";
import { FolderOpenIcon } from "@phosphor-icons/react/dist/csr/FolderOpen";
import { cn } from "@/lib/utils";
import { buildTree, folderIds, type TreeNode } from "./file-tree-data";
import { EASE_FLOW, INSTANT, SPRING_LAYOUT, SPRING_SWAP } from "./springs";

type Row = { node: TreeNode; depth: number; parent: string | null; pos: number; size: number };

function flatten(
  nodes: readonly TreeNode[],
  open: ReadonlySet<string>,
  depth = 0,
  parent: string | null = null,
): Row[] {
  return nodes.flatMap((node, index) => {
    const row = { node, depth, parent, pos: index + 1, size: nodes.length };
    return node.children && open.has(node.id)
      ? [row, ...flatten(node.children, open, depth + 1, node.id)]
      : [row];
  });
}

const INDENT = 14;

/**
 * A file and folder tree built from slash-separated paths. Folders spring open, their branch
 * lines draw in, folder icons swap between closed and open, and a highlight glides under the
 * pointer. Adapted from beUI's File Tree (https://beui.dev, MIT).
 *
 * It follows the WAI-ARIA tree pattern: one row in the tab order, Arrow Up/Down between
 * visible rows, Right opens a folder or enters it, Left closes it or goes to its parent,
 * Home/End jump to the ends, and Enter or Space selects.
 */
export function FileTree({
  paths,
  value,
  onValueChange,
  label = "Files",
  className,
}: {
  paths: readonly string[];
  /** The selected file's path. */
  value?: string | null;
  onValueChange?: (path: string) => void;
  label?: string;
  className?: string;
}) {
  const reduce = useReducedMotion() ?? false;
  const uid = useId();
  const nodes = useMemo(() => buildTree(paths), [paths]);
  // A review is short, so every folder starts open: nothing changed is hidden at first.
  const [open, setOpen] = useState(() => new Set(folderIds(nodes)));
  const [focused, setFocused] = useState<string | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const rows = useMemo(() => flatten(nodes, open), [nodes, open]);
  const tabbable = rows.some((row) => row.node.id === focused)
    ? focused
    : (rows.find((row) => row.node.id === value)?.node.id ?? rows[0]?.node.id);

  const focus = useCallback((id: string) => {
    setFocused(id);
    const row = refs.current.get(id);
    if (row) row.focus();
    else requestAnimationFrame(() => refs.current.get(id)?.focus());
  }, []);

  const toggle = useCallback((id: string) => {
    setOpen((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);

  const activate = (node: TreeNode) => {
    if (node.children) toggle(node.id);
    else onValueChange?.(node.id);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, row: Row) => {
    const index = rows.indexOf(row);
    const next = rows[index + 1];
    const isOpen = !!row.node.children && open.has(row.node.id);
    const go = (target: Row | undefined) => {
      event.preventDefault();
      if (target) focus(target.node.id);
    };
    switch (event.key) {
      case "ArrowDown":
        return go(next);
      case "ArrowUp":
        return go(rows[index - 1]);
      case "Home":
        return go(rows[0]);
      case "End":
        return go(rows.at(-1));
      case "ArrowRight":
        event.preventDefault();
        if (!row.node.children) return;
        if (!isOpen) toggle(row.node.id);
        else if (next?.parent === row.node.id) focus(next.node.id);
        return;
      case "ArrowLeft":
        event.preventDefault();
        if (isOpen) toggle(row.node.id);
        else if (row.parent) focus(row.parent);
        return;
      case "Enter":
      case " ":
        event.preventDefault();
        return activate(row.node);
    }
  };

  return (
    <div
      role="tree"
      aria-label={label}
      className={cn("file-tree min-w-0", className)}
      onPointerLeave={() => setHovered(null)}
    >
      <AnimatePresence initial={false}>
        {rows.map((row) => {
          const folder = !!row.node.children;
          const isOpen = folder && open.has(row.node.id);
          const selected = !folder && row.node.id === value;
          return (
            <motion.div
              key={row.node.id}
              layout={reduce ? false : "position"}
              initial={reduce ? false : { opacity: 0, y: -6 }}
              animate={{
                opacity: 1,
                y: 0,
                transition: reduce
                  ? INSTANT
                  : { duration: 0.22, ease: EASE_FLOW, delay: Math.min(row.pos * 0.025, 0.1) },
              }}
              exit={{ opacity: 0, transition: reduce ? INSTANT : { duration: 0.12 } }}
              transition={reduce ? INSTANT : SPRING_LAYOUT}
              className="relative"
            >
              {hovered === row.node.id && (
                <motion.span
                  aria-hidden
                  layoutId={`file-tree-hover-${uid}`}
                  transition={reduce ? INSTANT : SPRING_LAYOUT}
                  className="file-tree__hover"
                />
              )}
              <button
                ref={(node) => {
                  if (node) refs.current.set(row.node.id, node);
                  else refs.current.delete(row.node.id);
                }}
                type="button"
                role="treeitem"
                aria-level={row.depth + 1}
                aria-posinset={row.pos}
                aria-setsize={row.size}
                aria-selected={selected}
                aria-expanded={folder ? isOpen : undefined}
                title={row.node.id.replace(/\/$/, "")}
                tabIndex={tabbable === row.node.id ? 0 : -1}
                data-selected={selected || undefined}
                className="file-tree__row"
                style={{ paddingInlineStart: 6 + row.depth * INDENT }}
                onFocus={() => setFocused(row.node.id)}
                onPointerEnter={() => setHovered(row.node.id)}
                onKeyDown={(event) => onKeyDown(event, row)}
                onClick={() => activate(row.node)}
              >
                {Array.from({ length: row.depth }, (_, level) => (
                  <motion.span
                    key={level}
                    aria-hidden
                    initial={reduce ? false : { scaleY: 0, opacity: 0 }}
                    animate={{ scaleY: 1, opacity: 1 }}
                    transition={reduce ? INSTANT : { duration: 0.3, ease: EASE_FLOW }}
                    className="file-tree__branch"
                    style={{ insetInlineStart: 13 + level * INDENT }}
                  />
                ))}
                <motion.span
                  aria-hidden
                  animate={{ rotate: isOpen ? 90 : 0 }}
                  transition={reduce ? INSTANT : SPRING_SWAP}
                  className={cn("file-tree__caret", !folder && "invisible")}
                >
                  <CaretRightIcon className="size-3" />
                </motion.span>
                <span aria-hidden className="file-tree__icon">
                  {folder ? (
                    <AnimatePresence initial={false} mode="popLayout">
                      <motion.span
                        key={isOpen ? "open" : "closed"}
                        initial={
                          reduce ? false : { opacity: 0, scale: 0.75, rotate: isOpen ? -8 : 8 }
                        }
                        animate={{ opacity: 1, scale: 1, rotate: 0 }}
                        exit={
                          reduce ? undefined : { opacity: 0, scale: 0.75, rotate: isOpen ? 8 : -8 }
                        }
                        transition={reduce ? INSTANT : SPRING_SWAP}
                        className="grid place-items-center"
                      >
                        {isOpen ? (
                          <FolderOpenIcon className="size-4" />
                        ) : (
                          <FolderIcon className="size-4" />
                        )}
                      </motion.span>
                    </AnimatePresence>
                  ) : (
                    <FileIcon className="size-4" />
                  )}
                </span>
                <span className="min-w-0 flex-1 truncate">{row.node.name}</span>
              </button>
            </motion.div>
          );
        })}
      </AnimatePresence>
    </div>
  );
}

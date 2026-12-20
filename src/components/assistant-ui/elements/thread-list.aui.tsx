"use client";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Skeleton } from "@/components/ui/skeleton";
import { TooltipIconButton } from "@/components/tooltip-icon-button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";
import { EmptyChats } from "@/components/illustrations/EmptyChats";
import { ConversationSearch } from "@/features/conversations/ConversationSearch";
import { api, errorMessage } from "@/lib/tauri";
import { notify } from "@/features/notices/notice-store";
import {
  conversationStore,
  useConversation,
  putConversation,
} from "@/features/conversations/conversation-store";
import { useStore } from "@/lib/store";
import {
  AuiIf,
  ThreadListItemMorePrimitive,
  ThreadListItemPrimitive,
  ThreadListPrimitive,
  useAui,
  useAuiState,
} from "@assistant-ui/react";
import { ArchiveIcon } from "@phosphor-icons/react/dist/csr/Archive";
import { CircleNotchIcon as Loader2Icon } from "@phosphor-icons/react/dist/csr/CircleNotch";
import { DotsThreeIcon as MoreHorizontalIcon } from "@phosphor-icons/react/dist/csr/DotsThree";
import { PencilSimpleIcon as PencilIcon } from "@phosphor-icons/react/dist/csr/PencilSimple";
import { PlusIcon } from "@phosphor-icons/react/dist/csr/Plus";
import { MagnifyingGlassIcon as SearchIcon } from "@phosphor-icons/react/dist/csr/MagnifyingGlass";
import { TrashIcon } from "@phosphor-icons/react/dist/csr/Trash";
import { ChatCircleIcon } from "@phosphor-icons/react/dist/csr/ChatCircle";
import { PushPinIcon } from "@phosphor-icons/react/dist/csr/PushPin";
import { PushPinSlashIcon as PinSlashIcon } from "@phosphor-icons/react/dist/csr/PushPinSlash";
import {
  forwardRef,
  createContext,
  useContext,
  Fragment,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ComponentPropsWithoutRef,
  type FC,
  type KeyboardEvent,
} from "react";

const CollapsedContext = createContext(false);

export const ThreadList: FC<{
  collapsed?: boolean;
  onExpand?: () => void;
  /** The workspace sidebar places "New conversation" in its own header row. */
  hideNew?: boolean;
}> = ({ collapsed = false, onExpand, hideNew = false }) => {
  const [search, setSearch] = useState("");
  const [newTooltipOpen, setNewTooltipOpen] = useState(false);
  const searchRef = useRef<HTMLInputElement>(null);
  const pendingSearchFocus = useRef(false);
  const [archived, setArchived] = useState(false);
  const hasThreads = useAuiState((s) => s.threads.threadIds.length > 0);
  const loading = useAuiState((s) => s.threads.isLoading);
  const error = useAuiState((s) => s.threads.loadError);
  const switchError = useAuiState((s) => s.threads.switchError);
  const aui = useAui();

  useEffect(() => {
    if (collapsed || !pendingSearchFocus.current) return;
    pendingSearchFocus.current = false;
    searchRef.current?.focus();
  }, [collapsed]);

  return (
    <CollapsedContext value={collapsed}>
      <TooltipProvider delayDuration={150}>
        <ThreadListRoot>
          {!hideNew && (
            <Tooltip open={collapsed && newTooltipOpen} onOpenChange={setNewTooltipOpen}>
              <TooltipTrigger asChild>
                <ThreadListNew
                  aria-label="New conversation"
                  labelClassName="sidebar-label"
                  className="overflow-hidden motion-reduce:transition-none"
                />
              </TooltipTrigger>
              {collapsed && (
                <TooltipContent side="right" sideOffset={8} className="motion-reduce:animate-none">
                  New conversation
                </TooltipContent>
              )}
            </Tooltip>
          )}
          {collapsed && (
            <TooltipIconButton
              tooltip="Search conversations"
              side="right"
              className="sidebar-icon w-full motion-reduce:transition-none"
              onClick={() => {
                pendingSearchFocus.current = true;
                onExpand?.();
              }}
            >
              <SearchIcon className="size-4" />
            </TooltipIconButton>
          )}
          <div hidden={collapsed} className="flex items-center gap-1">
            <ThreadListSearch
              ref={searchRef}
              value={search}
              onValueChange={(value) => {
                setSearch(value);
                setArchived(false);
              }}
            />
            <TooltipIconButton
              tooltip={archived ? "Back to conversations" : "Archived conversations"}
              side="bottom"
              aria-pressed={archived}
              className={cn("sidebar-icon shrink-0", archived && "bg-muted text-foreground")}
              onClick={() => {
                setArchived((v) => !v);
                setSearch("");
              }}
            >
              <ArchiveIcon className="size-4" />
            </TooltipIconButton>
          </div>
          {!archived && !search.trim() && error != null && (
            <div className="space-y-2 px-2.5 py-3">
              <p role="alert" className="text-xs text-destructive">
                {errorMessage(error)}
              </p>
              <Button
                size="sm"
                variant="outline"
                onClick={() =>
                  void Promise.resolve()
                    .then(() => aui.threads().reload())
                    .catch(() => undefined)
                }
              >
                Try again
              </Button>
            </div>
          )}
          {switchError && (
            <div className="space-y-2 px-2.5 py-3">
              <p role="alert" className="text-xs text-destructive">
                {errorMessage(switchError.error)}
              </p>
              <Button
                size="sm"
                variant="outline"
                onClick={() => void aui.threads().switchToThread(switchError.threadId)}
              >
                Try opening again
              </Button>
            </div>
          )}
          {!collapsed && archived ? (
            <ConversationSearch query="" archived />
          ) : (
            <ThreadListItems searchQuery={collapsed ? "" : search} />
          )}
          {!archived && !search.trim() && !hasThreads && !loading && error == null && (
            <div className={cn("px-2.5 py-6", collapsed && "sr-only")}>
              {!collapsed && <EmptyChats />}
              <p className="text-center text-xs leading-5 text-muted-foreground">
                Conversations you start are kept here, newest first.
              </p>
            </div>
          )}
          {!archived && !search.trim() && <LoadMoreThreads />}
        </ThreadListRoot>
      </TooltipProvider>
    </CollapsedContext>
  );
};

function LoadMoreThreads() {
  const collapsed = useContext(CollapsedContext);
  const aui = useAui();
  const more = useAuiState((s) => s.threads.hasMore);
  const loading = useAuiState((s) => s.threads.isLoadingMore);
  return more ? (
    <Button
      variant="outline"
      aria-label={loading ? "Loading conversations" : "Load older conversations"}
      title={collapsed ? "Load older conversations" : undefined}
      className="overflow-hidden px-2.5 motion-reduce:transition-none"
      disabled={loading}
      onClick={() =>
        void aui
          .threads()
          .loadMore()
          .catch(() => undefined)
      }
    >
      {collapsed ? (
        loading ? (
          <Loader2Icon className="size-4 animate-spin motion-reduce:animate-none" />
        ) : (
          <PlusIcon className="size-4" />
        )
      ) : loading ? (
        "Loading…"
      ) : (
        "Load older conversations"
      )}
    </Button>
  ) : null;
}

export const ThreadListSearch = forwardRef<
  HTMLInputElement,
  Omit<ComponentPropsWithoutRef<typeof Input>, "value" | "onChange"> & {
    value: string;
    onValueChange: (value: string) => void;
  }
>(({ className, value, onValueChange, ...props }, ref) => {
  return (
    <div data-slot="aui_thread-list-search" className="relative min-w-0 flex-1">
      <SearchIcon
        data-slot="aui_thread-list-search-icon"
        className="text-muted-foreground pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2"
      />
      <Input
        ref={ref}
        type="search"
        value={value}
        onChange={(event) => onValueChange(event.target.value)}
        aria-label="Search threads"
        placeholder="Search conversations"
        className={cn("sidebar-search h-8 ps-8 text-ui", className)}
        {...props}
      />
    </div>
  );
});

ThreadListSearch.displayName = "ThreadListSearch";

export const ThreadListRoot: FC<ComponentPropsWithoutRef<typeof ThreadListPrimitive.Root>> = ({
  className,
  ...props
}) => {
  return (
    <ThreadListPrimitive.Root
      data-slot="aui_thread-list-root"
      className={cn("flex flex-col gap-0.5", className)}
      {...props}
    />
  );
};

const ROW_TRIGGER = '[data-slot="aui_thread-list-item-trigger"]';

/** Arrow keys walk the conversation rows like a tree (after beui's AI Sidebar); Home/End jump. */
function moveBetweenRows(event: KeyboardEvent<HTMLDivElement>) {
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
  const current = (event.target as Element).closest(ROW_TRIGGER);
  if (!current) return;
  const rows = Array.from(event.currentTarget.querySelectorAll<HTMLElement>(ROW_TRIGGER));
  const at = rows.indexOf(current as HTMLElement);
  const next =
    event.key === "ArrowDown"
      ? rows[at + 1]
      : event.key === "ArrowUp"
        ? rows[at - 1]
        : event.key === "Home"
          ? rows[0]
          : event.key === "End"
            ? rows[rows.length - 1]
            : undefined;
  if (!next) return;
  event.preventDefault();
  next.focus();
}

/**
 * A long title glides sideways while its row is hovered, so it can be read without a tooltip
 * (after beui's AI Sidebar marquee label). Measured on entry, so nothing observes idle rows.
 */
function measureMarquee(row: HTMLElement) {
  requestAnimationFrame(() => {
    const title = row.querySelector<HTMLElement>('[data-slot="aui_thread-list-item-title"]');
    if (!title) return;
    const distance = title.scrollWidth - title.clientWidth;
    if (distance > 1) {
      title.dataset.overflow = "true";
      title.style.setProperty("--marquee-distance", `${-distance - 8}px`);
      title.style.setProperty("--marquee-duration", `${Math.max(2, distance / 40) + 1.6}s`);
    } else delete title.dataset.overflow;
  });
}

export const ThreadListItems: FC<ComponentPropsWithoutRef<"div"> & { searchQuery?: string }> = ({
  className,
  searchQuery = "",
  ...props
}) => {
  return (
    <div
      data-slot="aui_thread-list-items"
      className={cn("flex flex-col gap-0.5", className)}
      onKeyDown={moveBetweenRows}
      {...props}
    >
      <AuiIf condition={(s) => s.threads.isLoading}>
        <ThreadListSkeleton />
      </AuiIf>
      <AuiIf condition={(s) => !s.threads.isLoading}>
        {searchQuery.trim() ? (
          <ConversationSearch query={searchQuery.trim()} />
        ) : (
          <ThreadListItemGroups />
        )}
      </AuiIf>
    </div>
  );
};

const dateGroupLabel = (
  date: Date | undefined,
  startOfToday: number,
  startOfYesterday: number,
): string => {
  if (!date || date.getTime() >= startOfToday) return "Today";
  if (date.getTime() >= startOfYesterday) return "Yesterday";
  return "Earlier";
};

const startOfLocalDay = (date: Date) =>
  new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();

const subscribeToNextDay = (onDayChange: () => void) => {
  let timeout: number;
  const scheduleNextDay = () => {
    const now = new Date();
    const startOfTomorrow = new Date(
      now.getFullYear(),
      now.getMonth(),
      now.getDate() + 1,
    ).getTime();
    timeout = window.setTimeout(() => {
      onDayChange();
      scheduleNextDay();
    }, startOfTomorrow - now.getTime());
  };
  scheduleNextDay();
  return () => window.clearTimeout(timeout);
};

const getStartOfToday = () => startOfLocalDay(new Date());

// A server render and hydration see no day start, so a prerender never reads
// the clock; a client-only mount groups on its first render.
const getServerStartOfToday = () => undefined;

const useStartOfToday = () =>
  useSyncExternalStore<number | undefined>(
    subscribeToNextDay,
    getStartOfToday,
    getServerStartOfToday,
  );

export type ThreadListGroup = { label: string; indices: number[] };

/**
 * Filters the thread list by title and buckets the matches by last activity
 * (Today, Yesterday, Earlier). `groups` is null when no thread carries a date
 * or while the local day start is unknown during server render and hydration,
 * in which case `filteredIndices` keeps the runtime order.
 */
export const useThreadListGroups = (searchQuery = "") => {
  const threadIds = useAuiState((s) => s.threads.threadIds);
  const threadItems = useAuiState((s) => s.threads.threadItems);
  const conversations = useStore(conversationStore);

  const query = searchQuery.trim().toLowerCase();
  const startOfToday = useStartOfToday();

  return useMemo(() => {
    const itemsById = new Map(threadItems.map((item) => [item.id, item]));
    const dates = threadIds.map((id) => itemsById.get(id)?.lastMessageAt);
    const filteredIndices = threadIds
      .map((id, index) => ({ id, index }))
      .filter(({ id }) => {
        if (!query) return true;
        const item = itemsById.get(id);
        const titleMatch = (item?.title || "New Chat").toLowerCase().includes(query);
        return titleMatch;
      })
      .map(({ index }) => index);
    if (startOfToday === undefined || !filteredIndices.some((index) => dates[index])) {
      return { threadIds, filteredIndices, groups: null };
    }

    const yesterday = new Date(startOfToday);
    yesterday.setDate(yesterday.getDate() - 1);
    const startOfYesterday = yesterday.getTime();
    const time = (index: number) => dates[index]?.getTime() ?? Number.MAX_SAFE_INTEGER;
    const pinned = (index: number) =>
      !!conversations[itemsById.get(threadIds[index]!)?.remoteId ?? ""]?.pinned;
    const sorted = [...filteredIndices].sort(
      (a, b) => Number(pinned(b)) - Number(pinned(a)) || time(b) - time(a),
    );

    const result: ThreadListGroup[] = [];
    for (const index of sorted) {
      const label = pinned(index)
        ? "Pinned"
        : dateGroupLabel(dates[index], startOfToday, startOfYesterday);
      const lastGroup = result[result.length - 1];
      if (lastGroup?.label === label) {
        lastGroup.indices.push(index);
      } else {
        result.push({ label, indices: [index] });
      }
    }
    return { threadIds, filteredIndices, groups: result };
  }, [threadIds, threadItems, conversations, query, startOfToday]);
};

const ThreadListItemGroups: FC<{ searchQuery?: string }> = ({ searchQuery = "" }) => {
  const collapsed = useContext(CollapsedContext);
  const { threadIds, filteredIndices, groups } = useThreadListGroups(searchQuery);
  const query = searchQuery.trim();

  if (query && filteredIndices.length === 0) {
    return (
      <div data-slot="aui_thread-list-empty" className="text-muted-foreground px-2.5 py-4 text-sm">
        No conversation titles match.
      </div>
    );
  }

  if (!groups) {
    return filteredIndices.map((index) => (
      <ThreadListPrimitive.ItemByIndex
        key={threadIds[index]}
        index={index}
        components={{ ThreadListItem }}
      />
    ));
  }

  return groups.map((group) => (
    <Fragment key={group.label}>
      <div
        data-slot="aui_thread-list-group-label"
        hidden={collapsed}
        className="text-muted-foreground px-2.5 pt-3 pb-1 text-caption font-medium"
      >
        {group.label}
      </div>
      {group.indices.map((index) => (
        <ThreadListPrimitive.ItemByIndex
          key={threadIds[index]}
          index={index}
          components={{ ThreadListItem }}
        />
      ))}
    </Fragment>
  ));
};

export const ThreadListNew = forwardRef<
  HTMLButtonElement,
  ComponentPropsWithoutRef<typeof Button> & { labelClassName?: string }
>(({ className, labelClassName, children, ...props }, ref) => {
  return (
    <ThreadListPrimitive.New asChild>
      <Button
        ref={ref}
        variant="ghost"
        data-slot="aui_thread-list-new"
        className={cn(
          "hover:bg-muted data-active:bg-muted h-8 justify-start gap-2 rounded-md px-2.5 text-sm font-normal",
          className,
        )}
        {...props}
      >
        {children ?? (
          <>
            <PlusIcon data-slot="aui_thread-list-new-icon" className="size-4 shrink-0" />
            <span
              data-slot="aui_thread-list-new-label"
              className={cn("whitespace-nowrap", labelClassName)}
            >
              New conversation
            </span>
          </>
        )}
      </Button>
    </ThreadListPrimitive.New>
  );
});

ThreadListNew.displayName = "ThreadListNew";

const ThreadListSkeleton: FC = () => {
  return (
    <div role="status" aria-label="Loading threads" className="flex flex-col gap-0.5">
      {Array.from({ length: 5 }, (_, i) => (
        <div
          key={i}
          aria-hidden="true"
          data-slot="aui_thread-list-skeleton-wrapper"
          className="flex h-8 items-center px-2.5"
        >
          <Skeleton data-slot="aui_thread-list-skeleton" className="h-3.5 w-full" />
        </div>
      ))}
    </div>
  );
};

export const ThreadListItem: FC = () => {
  const collapsed = useContext(CollapsedContext);
  const [tooltipOpen, setTooltipOpen] = useState(false);
  const title = useAuiState((s) => s.threadListItem.title) || "New Chat";
  const isRunning = useAuiState((s) => s.threadListItem.isRunning);
  const [isRenaming, setIsRenaming] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const restoreFocusRef = useRef(false);

  useEffect(() => {
    if (isRenaming || !restoreFocusRef.current) return;
    restoreFocusRef.current = false;
    triggerRef.current?.focus();
  }, [isRenaming]);

  return (
    <ThreadListItemPrimitive.Root
      data-slot="aui_thread-list-item"
      onPointerEnter={(event) => {
        if (!collapsed && !isRenaming) measureMarquee(event.currentTarget);
      }}
      className="group hover:bg-muted focus-visible:bg-muted data-active:bg-muted has-focus-visible:bg-muted has-data-[state=open]:bg-muted relative flex h-8 items-center rounded-md transition-colors motion-reduce:transition-none focus-visible:outline-none"
    >
      {isRenaming ? (
        <ThreadListItemRename
          onDone={(restoreFocus) => {
            restoreFocusRef.current = restoreFocus;
            setIsRenaming(false);
          }}
        />
      ) : (
        <Tooltip open={collapsed && tooltipOpen} onOpenChange={setTooltipOpen}>
          <TooltipTrigger asChild>
            <ThreadListItemPrimitive.Trigger
              ref={triggerRef}
              aria-label={title}
              aria-keyshortcuts={collapsed ? undefined : "F2"}
              data-slot="aui_thread-list-item-trigger"
              onDoubleClick={() => {
                if (!collapsed) setIsRenaming(true);
              }}
              onKeyDown={(event) => {
                if (event.key === "F2" && !collapsed) {
                  event.preventDefault();
                  setIsRenaming(true);
                }
              }}
              className={cn(
                "focus-ring flex h-full min-w-0 flex-1 items-center overflow-hidden rounded-md px-2.5 text-start text-sm outline-none",
                !collapsed &&
                  "group-hover:pe-9 group-has-focus-visible:pe-9 group-has-data-[state=open]:pe-9 group-data-active:pe-9",
              )}
            >
              {collapsed && !isRunning && (
                <ChatCircleIcon
                  className="size-4 shrink-0 text-muted-foreground group-data-active:text-foreground"
                  aria-hidden
                />
              )}
              {isRunning && (
                <Loader2Icon
                  aria-hidden
                  data-slot="aui_thread-list-item-running"
                  className={cn(
                    "text-muted-foreground size-4 shrink-0 animate-spin motion-reduce:animate-none",
                    !collapsed && "me-1.5",
                  )}
                />
              )}
              <span
                aria-hidden={collapsed}
                data-slot="aui_thread-list-item-title"
                className="sidebar-label min-w-0 flex-1 truncate"
              >
                <span className="thread-title-marquee">
                  <ThreadListItemPrimitive.Title fallback="New Chat" />
                </span>
              </span>
              {isRunning && <span className="sr-only">Running</span>}
            </ThreadListItemPrimitive.Trigger>
          </TooltipTrigger>
          {collapsed && (
            <TooltipContent side="right" sideOffset={8} className="motion-reduce:animate-none">
              {title}
            </TooltipContent>
          )}
        </Tooltip>
      )}
      {!collapsed && <ThreadListItemMore onRename={() => setIsRenaming(true)} />}
    </ThreadListItemPrimitive.Root>
  );
};

const ThreadListItemRename: FC<{
  onDone: (restoreFocus: boolean) => void;
}> = ({ onDone }) => {
  const aui = useAui();
  const title = useAuiState((s) => s.threadListItem.title) ?? "";
  const [value, setValue] = useState(title);
  const inputRef = useRef<HTMLInputElement>(null);
  const settledRef = useRef(false);

  useEffect(() => {
    inputRef.current?.select();
  }, []);

  const commit = (restoreFocus: boolean) => {
    if (settledRef.current) return;
    settledRef.current = true;

    const next = value.trim();
    if (!next || next === title) {
      onDone(restoreFocus);
      return;
    }

    // Deferred so a synchronous throw lands on the rejection path too.
    Promise.resolve()
      .then(() => aui.threadListItem.rename(next))
      .then(
        () => onDone(restoreFocus),
        () => {
          settledRef.current = false;
          if (restoreFocus) inputRef.current?.focus();
        },
      );
  };

  const cancel = () => {
    if (settledRef.current) return;
    settledRef.current = true;
    onDone(true);
  };

  return (
    <Input
      ref={inputRef}
      autoFocus
      data-slot="aui_thread-list-item-rename"
      aria-label="Rename thread"
      value={value}
      className="h-7 min-w-0 flex-1 ps-2.5 pe-9 text-sm"
      onChange={(event) => setValue(event.target.value)}
      onBlur={() => commit(false)}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229) return;
        if (event.key === "Enter") {
          event.preventDefault();
          commit(true);
        } else if (event.key === "Escape") {
          event.preventDefault();
          cancel();
        }
      }}
    />
  );
};

const ThreadListItemMore: FC<{ onRename: () => void }> = ({ onRename }) => {
  const aui = useAui();
  const id = useAuiState((s) => s.threadListItem.remoteId);
  const conversation = useConversation(id);
  return (
    <ThreadListItemMorePrimitive.Root sharedFocusGroup>
      <ThreadListItemMorePrimitive.Trigger asChild>
        <Button
          variant="ghost"
          size="icon"
          data-slot="aui_thread-list-item-more"
          className="data-[state=open]:bg-accent absolute end-1.5 top-1/2 size-6 -translate-y-1/2 p-0 opacity-0 group-hover:opacity-100 group-has-focus-visible:opacity-100 group-data-active:opacity-100 data-[state=open]:opacity-100"
        >
          <MoreHorizontalIcon className="size-3.5" />
          <span className="sr-only">More options</span>
        </Button>
      </ThreadListItemMorePrimitive.Trigger>
      <ThreadListItemMorePrimitive.Content
        side="right"
        align="start"
        sideOffset={6}
        data-slot="aui_thread-list-item-more-content"
        className="bg-popover text-popover-foreground data-[state=open]:fade-in-0 data-[state=open]:zoom-in-95 data-[state=open]:animate-in data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 data-[state=closed]:animate-out data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 z-50 min-w-32 overflow-hidden rounded-xl border p-1.5"
      >
        <ThreadListItemMorePrimitive.Item
          data-slot="aui_thread-list-item-more-item"
          className="hover:bg-accent hover:text-accent-foreground focus:bg-accent focus:text-accent-foreground flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm outline-none select-none"
          onSelect={onRename}
        >
          <PencilIcon className="size-4" />
          Rename
        </ThreadListItemMorePrimitive.Item>
        <ThreadListItemMorePrimitive.Item
          data-slot="aui_thread-list-item-more-item"
          className="hover:bg-accent focus:bg-accent flex cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm outline-none select-none"
          onSelect={() => {
            if (!id || !conversation) return;
            void api
              .setConversationPinned(id, !conversation.pinned)
              .then(() => {
                putConversation({ ...conversation, pinned: !conversation.pinned });
                return aui.threads().reload();
              })
              .catch((e: unknown) => notify("error", errorMessage(e)));
          }}
        >
          {conversation?.pinned ? (
            <PinSlashIcon className="size-4" />
          ) : (
            <PushPinIcon className="size-4" />
          )}
          {conversation?.pinned ? "Unpin" : "Pin"}
        </ThreadListItemMorePrimitive.Item>
        <ThreadListItemPrimitive.Archive asChild>
          <ThreadListItemMorePrimitive.Item
            data-slot="aui_thread-list-item-more-item"
            className="hover:bg-accent focus:bg-accent flex cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm outline-none select-none"
          >
            <ArchiveIcon className="size-4" />
            Archive
          </ThreadListItemMorePrimitive.Item>
        </ThreadListItemPrimitive.Archive>
        <ThreadListItemPrimitive.Delete asChild>
          <ThreadListItemMorePrimitive.Item
            data-slot="aui_thread-list-item-more-item"
            className="text-destructive hover:bg-destructive/10 hover:text-destructive focus:bg-destructive/10 focus:text-destructive flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm outline-none select-none"
          >
            <TrashIcon className="size-4" />
            Delete
          </ThreadListItemMorePrimitive.Item>
        </ThreadListItemPrimitive.Delete>
      </ThreadListItemMorePrimitive.Content>
    </ThreadListItemMorePrimitive.Root>
  );
};

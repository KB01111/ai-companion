import type { ComponentType } from "react";
import { ChatCircleIcon } from "@phosphor-icons/react/dist/csr/ChatCircle";
import { RocketLaunchIcon } from "@phosphor-icons/react/dist/csr/RocketLaunch";
import { StethoscopeIcon } from "@phosphor-icons/react/dist/csr/Stethoscope";

import { Store, useStore } from "@/lib/store";
import { closeSettings } from "@/features/window-controls/window-state";

/**
 * The workspace's top-level destinations, shown as the icon rail on the left of the main window.
 * `chat` is the conversation itself; every other page replaces the thread's view without
 * unmounting it, so a draft and a running reply survive a trip to another page.
 */
export const workspacePages = {
  chat: { label: "Chat", icon: ChatCircleIcon },
  deployments: { label: "Deployments", icon: RocketLaunchIcon },
  devops: { label: "DevOps", icon: StethoscopeIcon },
} satisfies Record<string, { label: string; icon: ComponentType<{ className?: string }> }>;

export type WorkspacePage = keyof typeof workspacePages;
export const workspacePageIds = Object.keys(workspacePages) as WorkspacePage[];

export const workspacePageStore = new Store<WorkspacePage>("chat");

/** Opens a page in the main window. Settings is a view of its own, so it steps aside first. */
export function openWorkspacePage(page: WorkspacePage): void {
  closeSettings();
  workspacePageStore.set(page);
}

export function useWorkspacePage(): WorkspacePage {
  return useStore(workspacePageStore);
}

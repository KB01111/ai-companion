import type { SharedStateChanged } from "@/bindings";
import { Store } from "@/lib/store";
import { acceptCommittedSettings } from "@/features/settings/settings-store";
import { refreshProviders, providerMetadataRevision } from "@/features/settings/providers-store";
import { removeConversation } from "@/features/conversations/conversation-store";

export const historyRevision = new Store(0);
export const unsavedRevision = new Store(0);
export const historyChanges = new Store<{ revision: number; id: string; deleted: boolean } | null>(
  null,
);

export function acceptSharedState(change: SharedStateChanged): void {
  switch (change.kind) {
    case "settings":
      acceptCommittedSettings(change.revision, change.settings);
      break;
    case "providers":
      providerMetadataRevision.update((n) => n + 1);
      void refreshProviders().catch(() => undefined);
      break;
    case "history": {
      if (change.deleted) removeConversation(change.conversationId);
      const revision = historyRevision.get() + 1;
      historyChanges.set({ revision, id: change.conversationId, deleted: change.deleted });
      historyRevision.set(revision);
      break;
    }
    case "unsaved":
      unsavedRevision.update((n) => n + 1);
      break;
  }
}

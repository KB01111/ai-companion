export interface ThreadOwnerSource {
  threadListItem: () => {
    getState?: () => { remoteId?: string | undefined };
    initialize: () => Promise<{ remoteId: string }>;
  };
}

/**
 * Returns the active thread's remote conversation id, initializing the thread in the backend if it
 * is still an unsaved draft. Passing an already-known id avoids an extra state read.
 */
export async function resolveThreadOwner(
  aui: ThreadOwnerSource,
  knownId?: string,
): Promise<string> {
  if (knownId) return knownId;
  const item = aui.threadListItem();
  const remoteId = item.getState?.().remoteId;
  return remoteId ?? (await item.initialize()).remoteId;
}

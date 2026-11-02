type Actions = {
  newChat: () => void;
  search: () => void;
  composer: () => void;
  sidebar: () => void;
  help: () => void;
};
export function handleChatShortcut(event: KeyboardEvent, actions: Actions): void {
  if (
    event.defaultPrevented ||
    event.isComposing ||
    event.repeat ||
    !event.ctrlKey ||
    event.altKey ||
    event.metaKey
  )
    return;
  if (document.querySelector('[role="dialog"],[role="alertdialog"],[role="menu"],[role="listbox"]'))
    return;
  const target = event.target;
  const editable =
    target instanceof HTMLElement &&
    !!target.closest('input,textarea,select,[contenteditable="true"],[role="textbox"]');
  const key = event.key.toLowerCase();
  const chatComposer = target instanceof HTMLElement && target.matches(".aui-composer-input");
  if (editable && (!chatComposer || !["n", "k", "l"].includes(key))) return;
  const action = (
    {
      n: actions.newChat,
      k: actions.search,
      l: actions.composer,
      b: actions.sidebar,
      "/": actions.help,
    } as Record<string, (() => void) | undefined>
  )[key];
  if (!action || event.shiftKey) return;
  event.preventDefault();
  action();
}

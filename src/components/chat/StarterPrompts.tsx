import { useAui } from "@assistant-ui/react";
import { CodeIcon } from "@phosphor-icons/react/dist/csr/Code";
import { LightbulbIcon } from "@phosphor-icons/react/dist/csr/Lightbulb";
import { ListChecksIcon } from "@phosphor-icons/react/dist/csr/ListChecks";
import { PencilLineIcon } from "@phosphor-icons/react/dist/csr/PencilLine";
import { useProviders } from "@/features/settings/providers-store";
import type { ReactNode } from "react";

/** Each starter is the opening of a message; the user finishes the sentence and sends it. */
const STARTERS: readonly { label: string; prompt: string; icon: ReactNode }[] = [
  { label: "Draft something", prompt: "Help me write ", icon: <PencilLineIcon /> },
  { label: "Think it through", prompt: "Help me think through ", icon: <LightbulbIcon /> },
  { label: "Plan my day", prompt: "Help me plan ", icon: <ListChecksIcon /> },
  { label: "Explain some code", prompt: "Explain this code:\n\n", icon: <CodeIcon /> },
];

/**
 * Starting points for an empty conversation. They only fill the message field: nothing is sent
 * until the user has said what they actually want.
 */
export function StarterPrompts() {
  const aui = useAui();
  const providers = useProviders();
  if (!providers.some((p) => p.hasKey)) return null;
  return (
    <ul
      aria-label="Ways to start"
      // Narrow windows (the companion) get an even two-by-two grid instead of three plus one.
      className="grid w-full grid-cols-2 justify-items-center gap-1 sm:flex sm:flex-wrap sm:justify-center"
    >
      {STARTERS.map((starter) => (
        <li key={starter.label}>
          <button
            type="button"
            className="starter-prompt focus-ring flex h-9 items-center gap-2 rounded-xl px-3 text-ui text-muted-foreground outline-none transition-colors duration-150 hover:bg-(--row-hover) hover:text-foreground motion-reduce:transition-none [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:text-link"
            onClick={() => {
              aui.composer().setText(starter.prompt);
              requestAnimationFrame(() => {
                const input = document.querySelector<HTMLTextAreaElement>(".aui-composer-input");
                if (!input) return;
                input.focus();
                input.setSelectionRange(input.value.length, input.value.length);
              });
            }}
          >
            {starter.icon}
            {starter.label}
          </button>
        </li>
      ))}
    </ul>
  );
}

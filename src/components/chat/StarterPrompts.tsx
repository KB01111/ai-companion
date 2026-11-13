import { useAui } from "@assistant-ui/react";
import { CodeIcon } from "@phosphor-icons/react/dist/csr/Code";
import { LightbulbIcon } from "@phosphor-icons/react/dist/csr/Lightbulb";
import { ListChecksIcon } from "@phosphor-icons/react/dist/csr/ListChecks";
import { PencilLineIcon } from "@phosphor-icons/react/dist/csr/PencilLine";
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
  return (
    <ul aria-label="Ways to start" className="flex flex-wrap justify-center gap-2">
      {STARTERS.map((starter) => (
        <li key={starter.label}>
          <button
            type="button"
            className="starter-prompt focus-visible:ring-ring/60 flex items-center gap-1.5 rounded-full border bg-card/70 px-3 py-1.5 text-xs text-muted-foreground transition-[background-color,border-color,color,transform] duration-200 outline-none hover:border-foreground/20 hover:bg-card hover:text-foreground focus-visible:ring-2 active:scale-[0.97] motion-reduce:transition-none [&_svg]:size-3.5"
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

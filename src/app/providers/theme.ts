import { useEffect } from "react";

import type { Accent, Theme } from "@/bindings";

/** Apply the colour accent to the document; the presets live in tokens.css under `data-accent`. */
export function useApplyAccent(accent: Accent): void {
  useEffect(() => {
    if (accent === "aurora") delete document.documentElement.dataset.accent;
    else document.documentElement.dataset.accent = accent;
  }, [accent]);
}

/** Apply the theme to the document: a `dark` class (Tailwind/shadcn) and a `data-theme` attribute. */
export function useApplyTheme(theme: Theme): void {
  useEffect(() => {
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark = theme === "dark" || (theme === "system" && query.matches);
      document.documentElement.classList.toggle("dark", dark);
      document.documentElement.dataset.theme = dark ? "dark" : "light";
    };
    apply();
    query.addEventListener("change", apply);
    return () => query.removeEventListener("change", apply);
  }, [theme]);
}

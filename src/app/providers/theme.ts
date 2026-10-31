import { useEffect } from "react";

import type { Theme } from "@/bindings";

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

/*
 * Apply the cached theme and accent before first paint. This is a same-origin file rather than an
 * inline script because the production CSP allows only 'self' scripts. The keys are written by
 * src/app/providers/theme.ts; the static dark/midnight attributes in index.html are the fallback
 * when storage is empty or blocked.
 */
(function () {
  try {
    const root = document.documentElement;
    const theme = localStorage.getItem("helios-theme");
    const accent = localStorage.getItem("helios-accent");
    const dark =
      theme === "light"
        ? false
        : theme === "system"
          ? matchMedia("(prefers-color-scheme: dark)").matches
          : true;
    root.classList.toggle("dark", dark);
    root.dataset.theme = dark ? "dark" : "light";
    const accents = ["clean", "midnight", "aurora", "ember", "forest", "rose", "graphite"];
    if (accent && accents.includes(accent)) root.dataset.accent = accent;
  } catch {
    // Storage can be blocked; keep the static defaults in index.html.
  }
})();

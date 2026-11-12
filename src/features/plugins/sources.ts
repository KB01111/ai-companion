/** A marketplace the page can open in one click. */
export interface Source {
  url: string;
  name: string;
  /** A short badge, such as who publishes it. */
  note?: string;
}

/**
 * Marketplaces offered before the user has opened any. Listing one here grants it nothing: it is
 * fetched, pinned and reported exactly like an address the user typed. Only list a marketplace whose
 * plugins the importer reads correctly: it ignores per-entry `skills` lists, so repositories that
 * point many plugins at one root (such as anthropics/skills) must not be suggested.
 */
export const SUGGESTED: readonly Source[] = [
  {
    url: "https://github.com/anthropics/claude-plugins-official",
    name: "Claude plugins",
    note: "Official",
  },
];

const RECENT_KEY = "helios.plugin-marketplaces";
const RECENT_MAX = 4;

/** `owner/repo`, or the address itself when it is not a GitHub repository URL. */
export function repoPath(url: string): string {
  return url.replace(/^https:\/\/github\.com\//i, "").replace(/\/+$/, "");
}

/** Storage can be unavailable or hold anything, so reads never throw and keep only valid entries. */
export function loadRecent(): Source[] {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    if (!Array.isArray(raw)) return [];
    return raw
      .filter(
        (item): item is Source =>
          typeof item === "object" &&
          item !== null &&
          typeof (item as Source).url === "string" &&
          typeof (item as Source).name === "string" &&
          (item as Source).url.startsWith("https://github.com/"),
      )
      .slice(0, RECENT_MAX)
      .map(({ url, name }) => ({ url, name: name.slice(0, 80) }));
  } catch {
    return [];
  }
}

/** Put a marketplace that just opened at the front of the list, and return the new list. */
export function rememberRecent(source: Source): Source[] {
  const key = source.url.toLowerCase();
  const next = [
    { url: source.url, name: source.name },
    ...loadRecent().filter((item) => item.url.toLowerCase() !== key),
  ].slice(0, RECENT_MAX);
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Remembering is a convenience; the marketplace is open either way.
  }
  return next;
}

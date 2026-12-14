/**
 * The Snap label's letter morph, ported from the transitions.dev Snapshot Toolbar: the shared
 * start and end of the old and new text stay put, the changed middle swaps letter by letter
 * (old letters blur up and out, new ones rise in), and the label's width eases to its new size.
 * Timings come from the --text-morph-* custom properties in snapshot.css.
 */

const ms = (root: Element, name: string) =>
  parseFloat(getComputedStyle(root).getPropertyValue(name)) || 0;

function fill(host: HTMLElement, text: string, reverse = false) {
  [...text].forEach((char, index) => {
    const span = document.createElement("span");
    span.className = "t-morph-ch";
    span.style.setProperty("--i", String(reverse ? text.length - 1 - index : index));
    span.textContent = char;
    host.append(span);
  });
}

type Morphing = HTMLElement & { morphTimer?: number };

/** Total time a morph of `n` changed letters takes, so callers can wait for it. */
function morphDuration(root: Element, n: number, shrinkDelay = 0): number {
  return (
    Math.max(
      ms(root, "--text-morph-dur") + ms(root, "--text-morph-stagger") * Math.max(n - 1, 0),
      ms(root, "--text-morph-resize-dur"),
    ) + shrinkDelay
  );
}

/** Morph the element's text to `next`. Returns how long the morph runs, in milliseconds. */
export function morphText(el: HTMLElement, next: string): number {
  const node = el as Morphing;
  const prev = node.dataset.text ?? node.textContent ?? "";
  if (prev === next) return 0;
  node.dataset.text = next;
  window.clearTimeout(node.morphTimer);
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
    node.textContent = next;
    return 0;
  }
  let a = 0;
  while (a < prev.length && a < next.length && prev[a] === next[a]) a++;
  let b = 0;
  while (
    b < prev.length - a &&
    b < next.length - a &&
    prev[prev.length - 1 - b] === next[next.length - 1 - b]
  )
    b++;
  const oldLength = prev.length - a - b;
  const newLength = next.length - a - b;
  const shrinking = newLength < oldLength;
  const shrinkDelay = shrinking
    ? Math.min(
        ms(node, "--text-morph-shrink-lag"),
        ms(node, "--text-morph-dur") +
          ms(node, "--text-morph-stagger") * Math.max(oldLength - 1, 0),
      )
    : 0;
  (node.closest<HTMLElement>(".snap-cap") ?? node).style.setProperty(
    "--text-morph-shrink-delay",
    `${shrinkDelay}ms`,
  );
  const swap = document.createElement("span");
  swap.className = "t-morph-swap";
  const out = document.createElement("span");
  out.className = "t-morph-old";
  out.setAttribute("aria-hidden", "true");
  fill(out, prev.slice(a, prev.length - b), shrinking);
  const incoming = document.createElement("span");
  incoming.className = "t-morph-new";
  incoming.setAttribute("aria-hidden", "true");
  fill(incoming, next.slice(a, next.length - b));
  swap.append(out, incoming);
  node.textContent = "";
  node.append(next.slice(0, a), swap, next.slice(next.length - b));
  swap.style.width = `${out.getBoundingClientRect().width}px`;
  void swap.offsetWidth;
  swap.classList.add("is-morphing");
  swap.style.width = `${incoming.getBoundingClientRect().width}px`;
  const total = morphDuration(node, Math.max(prev.length, next.length) - a - b, shrinkDelay);
  node.morphTimer = window.setTimeout(() => {
    node.textContent = next;
  }, total + 40);
  return total;
}

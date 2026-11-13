/**
 * A state updater for polled data: keeps the previous value when the poll returned the same thing,
 * so React skips the re-render. Backend snapshots are small plain JSON, so comparing them as text
 * is cheaper than rendering the component that shows them once or twice a second.
 */
export function unchanged<T>(next: T): (previous: T) => T {
  return (previous) => (JSON.stringify(previous) === JSON.stringify(next) ? previous : next);
}

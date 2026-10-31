/** Ids the backend accepts: letters, digits, `-` and `_` (UUIDs qualify). */
export function newId(): string {
  return crypto.randomUUID();
}

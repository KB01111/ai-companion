export function desktopBusy(rows) {
  return rows.some((p) =>
    /^(helios-ai|ai-companion|tauri-driver|msedgedriver)\.exe$/i.test(p.name),
  );
}

export function descendants(rows, root, owned = new Map()) {
  const current = new Map(rows.map((row) => [row.pid, row.started]));
  let changed = true;
  while (changed) {
    changed = false;
    for (const row of rows) {
      if (
        !owned.has(row.pid) &&
        (row.parent === root ||
          (owned.has(row.parent) && owned.get(row.parent) === current.get(row.parent)))
      ) {
        owned.set(row.pid, row.started);
        changed = true;
      }
    }
  }
  return rows.filter((row) => owned.get(row.pid) === row.started);
}

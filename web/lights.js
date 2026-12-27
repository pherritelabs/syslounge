import { tint } from "./feed.js";

export function light(d, row) {
  const id = row?.owner.session;
  const valid = id && ["certain", "likely"].includes(row.confidence) && d.sessions.some((s) => s.key === id);
  return { color: valid ? tint(d, id) : "#f1f8ff", stripe: !!valid && row.confidence === "likely" };
}
// Sample each cell at its illuminated midpoint. Any unassigned tail stays white.
export function meter(d, count, total, rows) {
  const bands = [];
  let end = 0;
  for (const [row, amount] of rows) {
    if (amount > 0) bands.push({ ...light(d, row), owner: attributable(row), end: end += amount });
  }
  return Array.from({ length: count }, (_, i) => {
    const level = Math.min(1, Math.max(0, total * count - i));
    const band = bands.find((b) => b.end * count > i + level / 2);
    return { ...band || light(d), level };
  });
}

export function thread(d, i, n) {
  const { load, by } = d.threads[i] ?? { load: 0, by: [] };
  return meter(d, n, load, by.map(([id, v]) => [d.usage.find((u) => u.owner.session === id), v]));
}

export function memory(d, n) {
  const max = d.machine.memory_total;
  return meter(d, n, max ? d.memory_used / max : 0, d.usage.map((u) => [u, max ? u.memory_bytes / max : 0]));
}

// A shared server belongs to the named program. A connected session
// cannot claim any part of it, even when that session is in focus.
export function intensity(selected, owner) {
  if (!selected) return 1;
  const same = selected.session != null
    ? owner?.session === selected.session
    : selected.program != null && owner?.program === selected.program;
  return same ? 1 : 0.045;
}

export function attributable(row) {
  if (row?.owner.program != null || ["certain", "likely"].includes(row?.confidence)) return row.owner;
}

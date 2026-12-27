import {cpu, gb, name, pct, rate} from "./feed.js";
import {light} from "./lights.js";
import { ownerKey } from "./live.js";

// The wall and the phone use identical units, rankings and owner labels.
// A row keeps its place until another one is 1.3 times as large for 3
// seconds. The places live here, in one place, as in live.js.
const GROWTH = 1.3, HOLD = 3000;
// When the owner of a row changes, the row fades out and in within 0.4 s.
// The fade clock is the wall one the screens paint with, so the places and
// their fades live together here.
const FADE = 400;
export const fade = (since, now) => Math.min(1, Math.max(0, (now - since) / FADE));
const boards = new Map();
export function resetBoards() { boards.clear(); }

function state(id, now) {
  let st = boards.get(id);
  // An older reading than the last one starts the places over.
  if (!st || now < st.now) { st = { slots: [], holds: [], now, since: [], left: [] }; boards.set(id, st); }
  st.now = now;
  return st;
}

// When every row is under the small mark, the listed rows order themselves
// among themselves by the same rule: a row keeps its place until another is
// 1.3 times as large for three seconds, then moves there once and never
// appears twice.
function smallRows(entries, score, st, small, now, places, fadeNow) {
  const larger = (e) => entries.reduce((n, o) => n + (score(o) > score(e) ? 1 : 0), 0);
  const eligible = entries.filter((e) => !(score(e) < small && larger(e) >= 3));
  const byKey = new Map(entries.map((e) => [ownerKey(e.owner), e]));
  // The previous order leads; new rows join by their score.
  const known = st.slots.map((k) => byKey.get(k)).filter((e) => e && eligible.includes(e));
  const rest = eligible.filter((e) => !known.includes(e)).sort((a, b) => score(b) - score(a));
  const order = known.concat(rest).slice(0, places);
  st.holdsSmall ??= new Map();
  // A pass lets each row climb one neighbour; passes repeat so a row that
  // clears every neighbour climbs as far as it deserves in this reading.
  for (let moved = true; moved;) {
    moved = false;
    for (let i = 1; i < order.length; i++) {
      const key = ownerKey(order[i].owner);
      // A row of nothing never climbs, so two empty rows cannot trade places for ever.
      if (!(score(order[i]) > 0 && score(order[i]) >= GROWTH * score(order[i - 1]))) {
        st.holdsSmall.delete(key);
        continue;
      }
      const since = st.holdsSmall.get(key) ?? now;
      st.holdsSmall.set(key, since);
      if (now - since >= HOLD) {
        [order[i - 1], order[i]] = [order[i], order[i - 1]];
        moved = true;
      }
    }
  }
  const keys = order.map((e) => ownerKey(e.owner));
  keys.forEach((k, i) => {
    if (st.slots[i] !== k) {
      st.left[i] = byKey.get(st.slots[i]) ?? st.left[i];
      st.since[i] = fadeNow;
    }
  });
  st.slots = keys;
  st.since.length = st.left.length = keys.length;
  return order;
}

// The ordered entries: a listed row keeps its place until a challenger has
// been 1.3 times as large for three seconds and takes it. A free place is
// filled at once. Rows under the small mark are not listed when three are
// larger, and never take a place from a listed row — unless all are small,
// which then order themselves by the same rule.
function ordered(entries, score, id, now, small, places = 3, fadeNow = now) {
  const st = state(id, now);
  if (small != null && entries.length && entries.every((e) => score(e) < small)) {
    return smallRows(entries, score, st, small, now, places, fadeNow);
  }
  const byKey = new Map(entries.map((e) => [ownerKey(e.owner), e]));
  const larger = (e) => entries.reduce((n, o) => n + (score(o) > score(e) ? 1 : 0), 0);
  const excluded = (e) => small != null && score(e) < small && larger(e) >= 3;
  // The places keep their times and their leaving row as they keep their place.
  const kept = st.slots.map((_, i) => i).filter((i) => byKey.has(st.slots[i]) && !excluded(byKey.get(st.slots[i])));
  const slots = kept.map((i) => st.slots[i]);
  st.since = kept.map((i) => st.since[i] ?? null);
  st.left = kept.map((i) => st.left[i] ?? null);
  const free = entries.filter((e) => !slots.includes(ownerKey(e.owner)) && !excluded(e));
  free.sort((a, b) => score(b) - score(a));
  while (slots.length < places && free.length) {
    slots.push(ownerKey(free.shift().owner));
    st.since.push(null);
    st.left.push(null);
  }
  slots.forEach((holder, i) => {
    const holds = st.holds[i] ?? (st.holds[i] = new Map());
    const bar = GROWTH * score(byKey.get(holder));
    for (const [key, since] of holds) {
      const e = byKey.get(key);
      if (!e || excluded(e) || score(e) < bar) holds.delete(key);
    }
    let best = null;
    for (const e of free) {
      // A small row never displaces a listed row.
      if (small != null && score(e) < small) continue;
      const key = ownerKey(e.owner);
      if (score(e) >= bar) {
        if (!holds.has(key)) holds.set(key, now);
        if (best == null || holds.get(key) < holds.get(best)) best = key;
      } else holds.delete(key);
    }
    if (best != null && now - holds.get(best) >= HOLD) {
      const old = slots[i];
      slots[i] = best;
      st.left[i] = byKey.get(old) ?? st.left[i];
      st.since[i] = fadeNow;
      free.splice(free.indexOf(byKey.get(best)), 1);
      for (const h of st.holds) h.delete(best);
    }
  });
  st.slots = slots;
  return slots.map((k) => byKey.get(k));
}

// The name on a card's sign follows the same rule.
export function topKey(users, id, now) {
  const top = ordered(users, (u) => u.load, id, now, null, 1);
  return top.length ? ownerKey(top[0].owner) : null;
}

// The wall and the phone use identical units, rankings and owner labels. With
// a screen's sticky formatter, the numbers glide without flickering digits.
// The screens paint with the wall clock so a fade runs between readings;
// node and the browser both have performance.
export function readings(d, id, say, now = performance.now()) {
  const share = d.threads.length || 1;
  // The kind of number this board shows, and its raw total and row values.
  const kind = id === "Processor" ? "pct" : id === "Memory" ? "gb" : "rate";
  const [rawTotal, rowValue] = {
    Processor: [cpu(d), (row) => row.cpu_threads / share],
    Memory: [d.memory_used, (row) => row.memory_bytes],
    Internet: [d.network.received_per_s, (row) => row.received_per_s],
    Storage: [d.drives.reduce((n, v) => n + v.read_per_s + v.written_per_s, 0), (row) => row.read_per_s + row.written_per_s]
  }[id];
  const entries = id === "Internet" ? d.network.programs : id === "Storage" ? d.disk : d.usage;
  const score = id === "Storage" ? rowValue : id === "Processor" ? (row) => row.cpu_threads
    : id === "Memory" ? (row) => row.memory_bytes : rowValue;
  // The small mark: half a percent of the PC, or one kilobyte a second.
  const small = id === "Processor" ? 0.005 * share
    : id === "Memory" ? 0.005 * d.machine.memory_total
    : id === "Internet" || id === "Storage" ? 1000 : null;
  // The three boards on the wall share one formatter, so each names its own.
  const show = say ?? { pct: (slot, v) => pct(v), gb: (slot, v) => gb(v), rate: (slot, v) => rate(v) };
  const plain = { pct, gb, rate };
  const st = boards.get(id);
  const words = (row) => ({
    kind: row.owner.program != null ? "App" : "Agent",
    label: name(d, row.owner),
    likely: row.confidence === "likely",
    color: light(d, id === "Internet" ? {...row, confidence:"certain"} : row).color
  });
  const rows = ordered(entries, score, id, d.at_ms, small, 3, now).map((row, i) => {
    const left = st?.left[i] ?? null;
    return {
      ...words(row),
      owner: row.owner,
      amount: show[kind](id + " row" + i, rowValue(row)),
      a: left ? fade(st.since[i], now) : 1,
      left: left && { owner: left.owner, ...words(left), amount: plain[kind](rowValue(left)) }
    };
  });
  return {total: show[kind](id + " total", rawTotal), rows};
}

export const dividerAt = id => id === "Internet" ? .39 : .33;
export const rowY = index => .43 + index * .56;

export function screenOwner(id, rows, uv) {
  if (uv.x < dividerAt(id)) return;
  return rows.find((_, i) => Math.abs((1 - uv.y) * 1.98 - rowY(i)) < .28)?.owner;
}

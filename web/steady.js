// Glides every measured number toward the newest reading, so the room never
// jumps. It sits between live.js and the room: aim() takes a shaped reading,
// at(dt) lets time pass and returns the reading to draw. Pure: no DOM, no
// clock of its own. at() changes its own objects in place, so drawing 60
// times a second makes no garbage worth speaking of.
import { ownerKey } from "./live.js";

// One tau per kind, so that the parts still add up to the total.
const TAU = { cpu: 1.2, mem: 1.5, traffic: 2.5, heat: 3 };
const GAP = 5;       // a silence longer than this is taken over at once
const GONE = 6;      // a row that is gone leaves after this many seconds
const SMALL = 0.001; // ... or once it is under a thousandth of the total

// A goal is never NaN and never below 0. A reading that holds no number stays
// null, and a number that comes after null is taken over at once.
const num = (x) => (typeof x === "number" && Number.isFinite(x) ? Math.max(0, x) : 0);
const soft = (x) => (typeof x === "number" && Number.isFinite(x) ? Math.max(0, x) : null);

export function steady() {
  let out = null, since = 0, fresh = true, batteryFresh = true;
  let glide = [], sync = [], leaving = [];
  const keyed = new Map(); // family -> { items, name }
  const slots = new Map(); // family -> { rows, fields, subs }

  const track = (v, tau) => ({ v, g: v, tau });
  // Sets a goal; a snap, or a value that was null, takes it over at once.
  const set = (t, g, snap) => {
    t.g = g;
    if (g === null) t.v = null;
    else if (snap || t.v === null) t.v = g;
  };
  const family = (name) => {
    if (!keyed.has(name)) keyed.set(name, { items: new Map(), name });
    return keyed.get(name);
  };
  // One row of a family: the drawn object, its smoothed fields, the array it
  // sits in and how long it has been gone from the readings.
  const grow = (fam, list, key, make, fields, at, total) => {
    let rec = fam.items.get(key);
    if (!rec) {
      rec = { row: make(), fields, gone: null, key, list, fam, at, entries: Object.entries(fields),
        total: total ?? ((f) => {
          let s = 0;
          for (const o of fam.items.values()) s += o.fields[f].v ?? 0;
          return s;
        }) };
      fam.items.set(key, rec);
      list.push(rec.row);
    }
    return rec;
  };
  const drop = (rec) => {
    rec.list.splice(rec.list.indexOf(rec.row), 1);
    rec.fam.items.delete(rec.key);
  };
  // A row gone from the reading glides to 0 and leaves later on.
  const vanish = (rec) => {
    rec.gone ??= 0;
    for (const t of Object.values(rec.fields)) if (t.v !== null) t.g = 0;
  };
  // Slots keep their place: threads, cards, drives. Their counts are fixed by
  // the furniture; a change in place reloads the page within three readings.
  const slot = (name, length, make, fields, sub) => {
    let s = slots.get(name);
    if (!s) { s = { rows: [], fields: [], subs: [] }; slots.set(name, s); }
    while (s.rows.length > length) { s.rows.pop(); s.fields.pop(); s.subs.pop(); }
    while (s.rows.length < length) { s.rows.push(make()); s.fields.push(fields()); s.subs.push(sub ? family(name + s.rows.length) : null); }
    return s;
  };

  function aim(d) {
    const snap = fresh || since > GAP;
    since = 0;
    fresh = false;
    if (!out) out = {
      version: 1, at_ms: 0, machine: null, memory_used: 0, threads: [], usage: [], gpus: [],
      cpu: { temperature_c: null, slowed: false }, drives: [], disk: [], servers: [], hasServers: false,
      battery: null, network: { received_per_s: 0, sent_per_s: 0, programs: [], places: [] },
      sessions: [], colors: {}, agents: null, residents: [], resting: 0, empty: false,
      arrived: [], left: []
    };
    // What is not measured is taken over at once.
    out.version = d.version;
    out.at_ms = d.at_ms;
    out.machine = d.machine;
    out.sessions = d.sessions;
    out.colors = d.colors;
    out.agents = d.agents ?? null;
    out.residents = d.residents ?? [];
    out.resting = d.resting ?? 0;
    out.empty = d.empty ?? false;
    out.arrived = d.arrived ?? [];
    out.left = d.left ?? [];
    out.servers = d.servers;
    out.hasServers = d.hasServers;
    out.cpu.slowed = d.cpu.slowed;
    // The single numbers, each with the tau of its kind.
    set(m("memory_used"), num(d.memory_used), snap);
    set(m("cpuTemp"), soft(d.cpu.temperature_c), snap);
    set(m("netRecv"), num(d.network.received_per_s), snap);
    set(m("netSent"), num(d.network.sent_per_s), snap);
    // Threads and what they carry.
    const threads = slot("threads", d.threads.length, () => ({ load: 0, by: [] }), () => ({ load: track(0, TAU.cpu) }));
    out.threads = threads.rows;
    d.threads.forEach((r, i) => {
      set(threads.fields[i].load, num(r.load), snap);
      const by = family("by" + i), seen = new Set();
      for (const [key, v] of r.by) {
        seen.add(key);
        const rec = grow(by, threads.rows[i].by, key, () => [key, 0], { v: track(0, TAU.cpu) }, 1,
          () => threads.fields[i].load.v);
        set(rec.fields.v, num(v), snap);
        rec.gone = null;
      }
      for (const rec of by.items.values()) if (!seen.has(rec.key)) vanish(rec);
    });
    // What each owner uses of the processor and of the memory.
    const usage = family("usage"), usageSeen = new Set();
    for (const u of d.usage) {
      const key = ownerKey(u.owner);
      usageSeen.add(key);
      const rec = grow(usage, out.usage, key,
        () => ({ owner: u.owner, confidence: u.confidence, cpu_threads: 0, memory_bytes: 0, programs: u.programs }),
        { cpu_threads: track(0, TAU.cpu), memory_bytes: track(0, TAU.mem) });
      rec.row.owner = u.owner;
      rec.row.confidence = u.confidence;
      rec.row.programs = u.programs;
      set(rec.fields.cpu_threads, num(u.cpu_threads), snap);
      set(rec.fields.memory_bytes, num(u.memory_bytes), snap);
      rec.gone = null;
    }
    for (const rec of usage.items.values()) if (!usageSeen.has(rec.key)) vanish(rec);
    // The cards and their users.
    const cards = slot("gpus", d.gpus.length,
      () => ({ name: "", load: 0, memory_used: 0, memory_total: 0, temperature_c: null, watts: null, slowed: false, users: [] }),
      () => ({ load: track(0, TAU.cpu), memory_used: track(0, TAU.mem), temperature_c: track(null, TAU.heat), watts: track(null, TAU.heat) }),
      true);
    out.gpus = cards.rows;
    d.gpus.forEach((g, i) => {
      const row = cards.rows[i];
      row.name = g.name;
      row.memory_total = g.memory_total;
      row.slowed = g.slowed;
      set(cards.fields[i].load, num(g.load), snap);
      set(cards.fields[i].memory_used, num(g.memory_used), snap);
      set(cards.fields[i].temperature_c, soft(g.temperature_c), snap);
      set(cards.fields[i].watts, soft(g.watts), snap);
      const users = family("users" + i), seen = new Set();
      for (const u of g.users) {
        const key = ownerKey(u.owner);
        seen.add(key);
        const rec = grow(users, row.users, key,
          () => ({ owner: u.owner, confidence: u.confidence, through: u.through, shared_with: u.shared_with, load: 0, memory_bytes: 0 }),
          { load: track(0, TAU.cpu), memory_bytes: track(0, TAU.mem) });
        rec.row.owner = u.owner;
        rec.row.confidence = u.confidence;
        rec.row.through = u.through;
        rec.row.shared_with = u.shared_with;
        set(rec.fields.load, num(u.load), snap);
        set(rec.fields.memory_bytes, num(u.memory_bytes), snap);
        rec.gone = null;
      }
      for (const rec of users.items.values()) if (!seen.has(rec.key)) vanish(rec);
    });
    // The drives and who causes their traffic.
    const drives = slot("drives", d.drives.length,
      () => ({ name: "", kind: "ssd", used: 0, total: 0, read_per_s: 0, written_per_s: 0 }),
      () => ({ read_per_s: track(0, TAU.traffic), written_per_s: track(0, TAU.traffic) }));
    out.drives = drives.rows;
    d.drives.forEach((v, i) => {
      const row = drives.rows[i];
      row.name = v.name;
      row.kind = v.kind;
      row.used = v.used;
      row.total = v.total;
      set(drives.fields[i].read_per_s, num(v.read_per_s), snap);
      set(drives.fields[i].written_per_s, num(v.written_per_s), snap);
    });
    const disk = family("disk"), diskSeen = new Set();
    for (const r of d.disk) {
      const key = ownerKey(r.owner);
      diskSeen.add(key);
      const rec = grow(disk, out.disk, key,
        () => ({ owner: r.owner, confidence: r.confidence, read_per_s: 0, written_per_s: 0 }),
        { read_per_s: track(0, TAU.traffic), written_per_s: track(0, TAU.traffic) });
      rec.row.owner = r.owner;
      rec.row.confidence = r.confidence;
      set(rec.fields.read_per_s, num(r.read_per_s), snap);
      set(rec.fields.written_per_s, num(r.written_per_s), snap);
      rec.gone = null;
    }
    for (const rec of disk.items.values()) if (!diskSeen.has(rec.key)) vanish(rec);
    // The network: the totals, the programs and the four places, which are
    // the smoothed program rows themselves.
    const net = family("net"), netSeen = new Set();
    for (const p of d.network.programs) {
      const key = ownerKey(p.owner);
      netSeen.add(key);
      const rec = grow(net, out.network.programs, key,
        () => ({ owner: p.owner, connections: p.connections, received_per_s: 0, sent_per_s: 0 }),
        { received_per_s: track(0, TAU.traffic), sent_per_s: track(0, TAU.traffic) });
      rec.row.owner = p.owner;
      rec.row.connections = p.connections;
      set(rec.fields.received_per_s, num(p.received_per_s), snap);
      set(rec.fields.sent_per_s, num(p.sent_per_s), snap);
      rec.gone = null;
    }
    for (const rec of net.items.values()) if (!netSeen.has(rec.key)) vanish(rec);
    out.network.places.length = d.network.places.length;
    d.network.places.forEach((p, i) => {
      out.network.places[i] = p ? net.items.get(ownerKey(p.owner))?.row ?? null : null;
    });
    // The battery: its state is taken over, its numbers glide.
    if (d.battery) {
      const b = d.battery, snapB = snap || batteryFresh;
      batteryFresh = false;
      if (!out.battery) out.battery = { level: 0, state: b.state, watts: null, minutes_left: null, by: [] };
      out.battery.state = b.state;
      set(m("battLevel"), num(b.level), snapB);
      set(m("battWatts"), soft(b.watts), snapB);
      set(m("battMins"), soft(b.minutes_left), snapB);
      const by = family("battBy"), seen = new Set();
      for (const x of b.by ?? []) {
        const key = ownerKey(x.owner);
        seen.add(key);
        const rec = grow(by, out.battery.by, key,
          () => ({ owner: x.owner, confidence: x.confidence, share: 0 }),
          { share: track(0, TAU.mem) });
        rec.row.owner = x.owner;
        rec.row.confidence = x.confidence;
        set(rec.fields.share, num(x.share), snapB);
        rec.gone = null;
      }
      for (const rec of by.items.values()) if (!seen.has(rec.key)) vanish(rec);
    } else {
      out.battery = null;
      batteryFresh = true;
    }
    // After a silence the newest reading is shown as it is: the rows that are
    // gone do not glide out, they are not there.
    if (snap) for (const fam of keyed.values()) for (const rec of [...fam.items.values()]) if (rec.gone !== null) drop(rec);
    rebuild();
  }

  const singles = new Map();
  function m(name) {
    if (!singles.has(name)) singles.set(name, track(0, name === "cpuTemp" || name === "battWatts" || name === "battMins" ? TAU.heat : name === "memory_used" || name === "battLevel" ? TAU.mem : TAU.traffic));
    return singles.get(name);
  }

  // The flat lists at() walks. They change with the shape of the readings,
  // not with time, so rebuilding them costs nothing per frame.
  function rebuild() {
    glide = [];
    sync = [];
    leaving = [];
    const put = (t, row, field) => { glide.push(t); sync.push([row, field, t]); };
    put(m("memory_used"), out, "memory_used");
    put(m("cpuTemp"), out.cpu, "temperature_c");
    put(m("netRecv"), out.network, "received_per_s");
    put(m("netSent"), out.network, "sent_per_s");
    for (const s of slots.values()) s.rows.forEach((row, i) => {
      for (const [field, t] of Object.entries(s.fields[i])) put(t, row, field);
    });
    for (const fam of keyed.values()) for (const rec of fam.items.values()) {
      for (const [field, t] of rec.entries) put(t, rec.row, rec.at ?? field);
      if (rec.gone !== null) leaving.push(rec);
    }
    if (out.battery) {
      put(m("battLevel"), out.battery, "level");
      put(m("battWatts"), out.battery, "watts");
      put(m("battMins"), out.battery, "minutes_left");
    }
  }

  function at(dt) {
    since += dt;
    for (let i = 0; i < glide.length; i++) {
      const t = glide[i];
      if (t.v !== null) t.v += (t.g - t.v) * (1 - Math.exp(-dt / t.tau));
    }
    for (let i = 0; i < sync.length; i++) sync[i][0][sync[i][1]] = sync[i][2].v;
    let dropped = false;
    for (let i = leaving.length - 1; i >= 0; i--) {
      const rec = leaving[i];
      rec.gone += dt;
      if (rec.gone > GONE || rec.entries.every(([f, t]) => t.v === null || t.v <= SMALL * rec.total(f))) {
        drop(rec);
        leaving.splice(i, 1);
        dropped = true;
      }
    }
    if (dropped) rebuild();
    return out;
  }

  return { aim, at, view: () => out };
}

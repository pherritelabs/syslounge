// Shapes one parsed reading into the shape the room knows. Pure: no DOM, no
// network, so node can test it. State lives between readings: colours, private
// numbers, the four internet places and the residents of the room.
import { residents } from "./residents.js";

export const PALETTE = ["#ff7735", "#17d4c4", "#a68bff", "#ffd047", "#56d364", "#58a6ff", "#ff5da2", "#d455e8"];

export const ownerKey = (owner) => owner.session ?? "program:" + owner.program;
// One place held by a program outside the first four stays with it until a
// challenger is clearly stronger (1.5 times) for five seconds; empty places go
// at once, so the first reading fills them in feed order.
const WAIT_MS = 5000;
const WINDOW = 10;

// A local model is a GPU workload, never an extra agent session.
const engines = new Set(["Qwen 4", "llama-server", "ollama", "basalt"]);
export const localProgram = u => u?.confidence === "unknown" && engines.has(u.owner.program);
const hermes = key => key?.startsWith("hermes:");
function localModel(cards) {
  const rows = [];
  for (const card of cards) for (const u of card.users ?? []) {
    const label = u.through || u.owner.program;
    if (!engines.has(label) || hermes(u.owner.session) || u.shared_with?.some(hermes)) continue;
    rows.push({ card: card.name, label, load: u.load, memory: u.memory_bytes });
  }
  if (!rows.length) return null;
  const labels = new Set(rows.map(r => r.label));
  const name = labels.size === 1 ? rows[0].label : "Local models";
  return { rows, name, load: rows.reduce((sum, r) => sum + r.load, 0) };
}

export function shaper() {
  const colors = new Map(), samples = new Map(), waiting = new Map();
  const places = [null, null, null, null];
  const res = residents();
  let filled = false, hadLocal = false, busyUntil = -Infinity;

  function shape(d) {
    const shown = new Set(d.sessions.map((s) => s.key));
    const colorOf = {};
    for (const key of colors.keys()) if (!shown.has(key)) colors.delete(key);
    for (const s of d.sessions) {
      if (!colors.has(s.key)) {
        const used = new Set(colors.values());
        let i = 0;
        while (used.has(i)) i++;
        colors.set(s.key, i);
      }
      colorOf[s.key] = PALETTE[colors.get(s.key)];
    }
    const sessions = d.sessions.map((s) => ({ ...s, n: colors.get(s.key) + 1 }));
    const people = res.reconcile({ agents: d.agents ?? null, sessions: d.sessions, at_ms: d.at_ms });
    const local = localModel(d.gpus.slice(0, 2));
    if (local) {
      if (local.load >= .01) busyUntil = d.at_ms + 5000;
      local.busy = d.at_ms < busyUntil;
      people.bots.push({ key: "local", agent: "local", local, s: null, guest: false,
        state: local.busy ? "working" : "resting" });
      if (!hadLocal) people.arrived.push("local");
      people.empty = false;
    } else if (hadLocal) {
      people.left.push("local");
      busyUntil = -Infinity;
    }
    hadLocal = !!local;
    return {
      version: d.version, at_ms: d.at_ms, machine: d.machine, memory_used: d.memory_used,
      threads: d.threads, usage: d.usage,
      gpus: d.gpus.slice(0, 2).map((g) => ({ ...g, slowed: g.slowed ?? false })),
      cpu: d.cpu,
      drives: d.drives.slice(0, 4),
      disk: d.disk ?? [],
      servers: d.servers ?? [],
      hasServers: d.servers != null,
      battery: d.battery ? { ...d.battery, by: d.battery.by ?? [] } : null,
      network: { ...d.network, places: internet(d) },
      sessions, colors: colorOf,
      agents: d.agents ?? null, residents: people.bots, resting: people.resting, empty: people.empty,
      arrived: people.arrived, left: people.left
    };
  }

  // The four programs with the most traffic, smoothed over about ten readings.
  function internet(d) {
    const live = new Set();
    for (const p of d.network.programs) {
      const key = ownerKey(p.owner);
      live.add(key);
      sample(key, p.received_per_s + p.sent_per_s);
    }
    for (const [key, a] of samples) {
      if (live.has(key)) continue;
      sample(key, 0);
      if (!a.some((v) => v > 0)) samples.delete(key);
    }
    const smooth = (key) => {
      const a = samples.get(key) ?? [];
      return a.length ? a.reduce((s, v) => s + v, 0) / a.length : 0;
    };
    const ranked = d.network.programs
      .map((p, i) => ({ key: ownerKey(p.owner), i, s: smooth(ownerKey(p.owner)) }))
      .sort((a, b) => b.s - a.s || a.i - b.i).slice(0, 4);
    const top = new Set(ranked.map((r) => r.key));
    if (filled) hold(top, d.at_ms, smooth, d.network.programs);
    else {
      filled = true;
      const free = places.map((p, i) => p ? -1 : i).filter((i) => i >= 0);
      const feedOrder = d.network.programs.map((p) => ownerKey(p.owner)).filter((key) => top.has(key));
      for (const key of feedOrder) {
        if (!free.length) break;
        places[free.shift()] = key;
      }
    }
    return places.map((key) => {
      const p = key == null ? null : d.network.programs.find((q) => ownerKey(q.owner) === key);
      return p ? { owner: p.owner, connections: p.connections, received_per_s: p.received_per_s, sent_per_s: p.sent_per_s } : null;
    });
  }

  function hold(top, now, smooth, programs) {
    const eligible = [];
    for (let i = 0; i < 4; i++) if (!places[i] || !top.has(places[i])) eligible.push(i);
    const waitingFor = new Set(programs
      .filter((p) => top.has(ownerKey(p.owner)) && !places.includes(ownerKey(p.owner)))
      .map((p) => ownerKey(p.owner)));
    for (const key of [...waiting.keys()]) if (!waitingFor.has(key)) waiting.delete(key);
    for (const i of eligible) {
      const bar = places[i] == null ? 0 : 1.5 * smooth(places[i]);
      const key = [...waitingFor].find((k) => ready(k, bar, now, smooth));
      if (key != null) {
        places[i] = key;
        waiting.delete(key);
        waitingFor.delete(key);
      }
    }
  }

  function ready(key, bar, now, smooth) {
    if (bar === 0) return true;
    if (smooth(key) < bar) {
      waiting.delete(key);
      return false;
    }
    const since = waiting.get(key) ?? now;
    waiting.set(key, since);
    return now - since >= WAIT_MS;
  }

  function sample(key, value) {
    const a = samples.get(key) ?? [];
    a.push(value);
    if (a.length > WINDOW) a.shift();
    samples.set(key, a);
  }

  return { shape, remembered: () => colors.size + samples.size + waiting.size + res.remembered() };
}

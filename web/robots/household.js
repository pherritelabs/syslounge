import { assign } from "./stations.js";
import { advance, distance, room, shortest } from "./paths.js";
import { noise } from "./poses.js";
import { place } from "../feed.js";
import { DOOR } from "../room/door.js";

// Who comes in, settles, gets up and goes: residents and guests, without
// drawing. Helpers are in the same list of robots, because everybody walks
// around everybody, but they belong to their session.
export const GAP = 0.7;        // seconds between two walks in at the beginning
const FADE = 0.45;             // seconds to grow out of the door's dark
const NEAR = 1.484;            // two walking robots side by side
const PATIENCE = 6;            // seconds on the way before it squeezes past the others
const SHELF = [-8.08, 1.82, Math.PI, "stand"];
const still = (b) => distance(b.pos, b.goal) < 0.01;
export const hidden = (b) => b.vis < 0.05;

// A session's work, or a place to rest. One whose agent is opened gets up
// from the sofa, and it may sit down again when the agent is closed.
export function settle(b, s, bots, plan, walls) {
  const type = s ? place(s) : "lounge";
  const up = !s && b.state === "open";
  if (b.type === type && (s || b.up === up)) return;
  b.up = up;
  b.late = 0;
  assign(b, type, bots, plan, walls);
}

export function household({ bots, plan, walls, instant, create }) {
  let pending = [], entered = -1e9;
  const life = smallLife(bots, plan, walls);

  function update(d) {
    const people = d.residents ?? [];
    const session = (r) => d.sessions.find((s) => s.key === r.s) ?? null;
    const rank = new Map((d.arrived ?? []).map((key, i) => [key, i]));
    // Someone who has gone again before its turn does not come in at all.
    pending = pending.filter((key) => people.some((r) => r.key === key && r.state !== "leaving"));
    pending.push(...people
      .filter((r) => r.state !== "leaving" && !pending.includes(r.key) && !bots.some((b) => b.key === r.key))
      .map((r) => r.key).sort((a, b) => (rank.get(a) ?? 99) - (rank.get(b) ?? 99)));
    for (const b of bots) {
      if (b.helper) continue;
      const r = people.find((o) => o.key === b.key);
      b.gone = !r;
      b.state = r?.state ?? "leaving";
      b.s = r ? session(r) : null;
      if (b.state === "leaving") leave(b);
      else settle(b, b.s, bots, plan, walls);
    }
    waiting = (key) => {
      const r = people.find((o) => o.key === key);
      return { r, s: session(r) };
    };
    if (instant) while (pending.length) {
      const b = come(pending.shift());
      b.pos = b.goal.slice(0, 2);
      b.vis = 1;
    }
  }
  let waiting;

  function come(key) {
    const { r, s } = waiting(key);
    const b = create(r, s);
    b.state = r.state;
    b.s = s;
    b.pos = [...DOOR];
    b.goal = [...DOOR];
    b.vis = 0;
    settle(b, s, bots, plan, walls);
    return b;
  }

  function leave(b) {
    if (b.type === "door") return;
    b.type = "door";
    b.late = 0;
    b.overflow = null;
    b.path = null;
    b.goal = [...DOOR];
  }

  // Nobody appears where another one is just passing.
  const doorFree = (b) => bots.every((o) => o === b || hidden(o) || distance(o.pos, DOOR) >= NEAR);

  function step(dt, t, { calm = false, quiet = false } = {}) {
    if (calm) for (const b of bots) b.pos = b.goal.slice(0, 2);
    else {
      const n = Math.max(1, Math.ceil(dt * 60));
      for (let i = 0; i < n; i++) advance(bots, walls, dt / n);
    }
    if (pending.length && t - entered >= GAP && doorFree(null)) {
      entered = t;
      life.greet(t);
      come(pending.shift());
    }
    for (const b of bots) {
      if (b.helper) continue;
      if (b.type === "door") {
        if (distance(b.pos, DOOR) < 0.01) b.vis = Math.max(0, b.vis - dt / FADE);
        if (b.gone && hidden(b)) b.done = true;
      } else if (b.vis > 0 || doorFree(b) || distance(b.pos, DOOR) >= NEAR) {
        b.vis = Math.min(1, b.vis + dt / FADE);
      }
      // Others can close a way for as long as they work there. The longer one
      // is stuck the closer it passes, and it always gets through; it keeps
      // its distance again as soon as it has room.
      b.late = still(b) ? 0 : (b.late ?? 0) + dt;
      if (b.late > PATIENCE) b.keep = Math.min(b.keep ?? 1, Math.max(0, 0.7 - (b.late - PATIENCE) * 0.1));
      else if (b.keep < 1 && !bots.some((o) => o !== b && !hidden(o) && distance(o.pos, b.pos) < b.radius + o.radius)) b.keep = 1;
    }
    life.step(t, calm || quiet || pending.length > 0);
  }

  return { update, step, waiting: () => pending.length };
}

// The small life of those at rest: each does something every 20 to 60 s,
// seeded, never two at once. At most one walks for it, and nobody while others
// work or in a crowded room. A robot that gets work simply drops what it was doing.
export function smallLife(bots, plan, walls) {
  const due = new Map();
  let walk = null;        // { key, kind, there }
  const resting = (b) => !b.helper && b.type === "lounge" && !b.s && !b.done;

  // Nobody strolls about where others work: it would be in their way.
  const busy = () => bots.length > 8 || bots.some((b) => b.s && b.type !== "rest");

  function greet(t) {
    const b = bots.find((o) => resting(o) && still(o) && !o.life);
    if (b) b.life = { kind: "wave", until: t + 2.6 };
  }
  function home(b) {
    walk = null;
    assign(b, "lounge", bots, plan, walls);
  }
  function step(t, off) {
    for (const key of due.keys()) if (!bots.some((b) => b.key === key && resting(b))) due.delete(key);
    for (const b of bots) if (b.life && (off || !resting(b) || t >= b.life.until)) b.life = null;
    const walker = walk && bots.find((b) => b.key === walk.key && resting(b));
    if (walk && !walker) walk = null;
    if (walker) {
      if (off || busy()) return home(walker);
      if (!still(walker)) return;
      if (walk.kind === "swap") walk = null;
      else if (!walk.there) {
        walk.there = true;
        walker.life = { kind: "book", until: t + 8 };
      } else if (!walker.life) home(walker);
      return;
    }
    if (off || bots.some((b) => resting(b) && !still(b))) return;
    for (const b of bots) {
      if (!resting(b)) continue;
      let q = due.get(b.key);
      if (!q) due.set(b.key, q = { n: 0, at: t + 20 + 40 * noise(b.seed, 900) });
      if (t < q.at || !still(b) || bots.some((o) => o.life)) continue;
      q.n++;
      q.at = t + 20 + 40 * noise(b.seed, 900 + q.n);
      return start(b, ["head", "stretch", "swap", "head", "book"][Math.floor(noise(b.seed, 1900 + q.n) * 5)], t);
    }
  }
  function start(b, kind, t) {
    const free = (p) => bots.every((o) => o === b || distance(p, o.goal) >= b.radius + o.radius);
    const spot = busy() ? null : kind === "book" ? [SHELF].find(free)
      : kind === "swap" ? (b.up ? plan.slots.lounge : [...plan.slots.rest, ...plan.slots.lounge])
        .find((p) => distance(p, b.goal) > 0.5 && free(p)) : null;
    // It stays where it is when the others leave it no way through.
    const others = bots.filter((o) => o !== b && !hidden(o)).map((o) => [o.pos, room(o, b)]);
    if (!spot || !shortest(b.pos, spot, walls, others)) {
      b.life = { kind: kind === "stretch" ? kind : "head", until: t + 3 };
      return;
    }
    b.goal = spot;
    b.path = null;
    walk = { key: b.key, kind, there: false };
  }
  return { greet, step };
}

import { DOOR } from "../room/door.js";

export const distance = ([x, z], [u, v]) => Math.hypot(x - u, z - v);
export const grow = ([l, r, b, f], p) => [l - p, r + p, b - p, f + p];
export const inside = ([x, z]) => Math.abs(x) <= 12.23 && Math.abs(z) <= 6.78;
// Intersect open slabs. Travelling along an inflated edge is safe.
export function crosses(a, b, rect) {
  let enter = 0, exit = 1;
  for (let i = 0; i < 2; i++) {
    const lo = rect[i * 2] + 1e-7, hi = rect[i * 2 + 1] - 1e-7, v = b[i] - a[i];
    if (Math.abs(v) < 1e-9) {
      if (a[i] <= lo || a[i] >= hi) return false;
    } else {
      const p = (lo - a[i]) / v, q = (hi - a[i]) / v;
      enter = Math.max(enter, Math.min(p, q));
      exit = Math.min(exit, Math.max(p, q));
    }
  }
  return exit > enter;
}

function passes(a, b, center, r) {
  const x = b[0] - a[0], z = b[1] - a[1], dx = center[0] - a[0], dz = center[1] - a[1];
  const u = Math.min(1, Math.max(0, (x * dx + z * dz) / (x * x + z * z || 1)));
  return Math.hypot(dx - u * x, dz - u * z) >= r - 1e-6;
}
// Use exact furniture corners and sample clearance around passing robots.
export function shortest(start, end, walls, discs = []) {
  const clear = (a, b) => !walls.some((w) => crosses(a, b, w)) && discs.every(([p, r]) => passes(a, b, p, r));
  if (clear(start, end)) return [end];
  const nodes = [start, end];
  for (const [l, r, b, f] of walls) for (const x of [l, r]) for (const z of [b, f]) {
    // Use the landing for turns, but leave it out of inside() so overflow
    // places and robots backing away from each other stay off the mat.
    const landing = x > 0 && x <= DOOR[0] && Math.abs(z) < 1.25;
    if ((inside([x, z]) || landing) && clear([x, z], [x, z])) nodes.push([x, z]);
  }
  for (const [p, r] of discs) for (let i = 0; i < 16; i++) {
    const a = i * Math.PI / 8;
    const q = [p[0] + r * 1.03 * Math.cos(a), p[1] + r * 1.03 * Math.sin(a)];
    if (inside(q) && clear(q, q)) nodes.push(q);
  }
  const scores = nodes.map(() => Infinity), prev = [], done = new Set();
  scores[0] = 0;
  while (true) {
    let i = -1, best = Infinity;
    nodes.forEach((p, j) => {
      const cost = scores[j] + distance(p, end);
      if (!done.has(j) && cost < best) {
        best = cost;
        i = j;
      }
    });
    if (i < 0) return null;
    if (i === 1) break;
    done.add(i);
    nodes.forEach((p, j) => {
      const cost = scores[i] + distance(p, nodes[i]);
      if (!done.has(j) && cost < scores[j] && clear(nodes[i], p)) {
        scores[j] = cost;
        prev[j] = i;
      }
    });
  }
  const path = [];
  for (let i = 1; i; i = prev[i]) path.unshift(nodes[i]);
  return path;
}

// How far two robots keep apart. One that is stuck squeezes past, see household.js.
export const room = (a, b) => (a.radius + b.radius) * Math.min(a.keep ?? 1, b.keep ?? 1);

export function route(bot, others, blocks) {
  const obstacles = others.map((o) => [o.pos, room(o, bot)]);
  return shortest(bot.pos, bot.goal, blocks, obstacles) || shortest(bot.pos, bot.goal, blocks) || [];
}

export function advance(all, blocks, dt) {
  for (const [rank, b] of all.entries()) {
    b.speed = 0;
    // Finish growing in the doorway before taking the first step.
    if (b.vis < 1 && distance(b.pos, DOOR) < 0.001) continue;
    if (distance(b.pos, b.goal) < 1e-3) continue;
    // One in the dark of the door is not in anybody's way.
    const others = all.filter((o) => o !== b && !(o.vis < 0.05));
    if (!b.path?.length) b.path = route(b, others, blocks);
    const p = b.path[0];
    if (!p) continue;
    const len = distance(p, b.pos), step = Math.min(len, dt * 4.35);
    const next = b.pos.map((v, i) => v + (p[i] - v) * step / (len || 1));
    const hit = others.find((o) => !passes(b.pos, next, o.pos, room(o, b)));
    if (hit) {
      b.wait = (b.wait || 0) + dt;
      if (b.wait > 0.14 + rank * 0.05) {
        b.path = route(b, others, blocks);
        // Back away into a free lane if a direct swap blocks both routes.
        if (b.wait > 0.48 + rank * 0.13) {
          const choices = [];
          for (let i = 0; i < 16; i++) {
            const q = [b.pos[0] + 1.72 * Math.cos(i * Math.PI / 8), b.pos[1] + 1.72 * Math.sin(i * Math.PI / 8)];
            if (!inside(q) || blocks.some((w) => crosses(b.pos, q, w))) continue;
            // One already inside another's room is backed out of it: that
            // other is not counted as a wall on the way out.
            if (others.some((o) => distance(b.pos, o.pos) >= room(o, b) &&
              !passes(b.pos, q, o.pos, room(o, b)))) continue;
            choices.push(q);
          }
          choices.sort((a, c) => distance(c, hit.goal) - distance(a, hit.goal));
          if (choices.length) b.path = [choices[0]];
          b.wait = 0;
        }
      }
      continue;
    }
    b.wait = 0;
    b.speed = step / dt;
    if (len > 1e-3) b.angle = Math.atan2(p[0] - b.pos[0], p[1] - b.pos[1]);
    b.pos = next;
    if (len <= step) b.path.shift();
  }
}

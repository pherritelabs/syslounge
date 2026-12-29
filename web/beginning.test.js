// The beginning of a page: the walk in, its times, and when it is not walked
// at all. The order of the walk in is tested with the residents; here the
// spacing and the gate.
import { test } from "node:test";
import assert from "node:assert/strict";
import { walkedRecently } from "./boot.js";
import { GAP } from "./robots/household.js";
import { layout } from "./layout.js";
import { grow, advance, distance } from "./robots/paths.js";
import { assign } from "./robots/stations.js";
import { DOOR } from "./room/door.js";
import { snapshot } from "./dev/made-up.js";

test("the walk in is 0.7 s apart and over within about ten seconds", () => {
  const plan = layout(snapshot(0)), walls = plan.blocks.map((r) => grow(r, 0.74));
  const bots = [], at = new Map();
  let t = 0, spawned = 0;
  while (spawned < 6 || bots.some((b) => at.get(b) === null)) {
    if (spawned < 6 && t >= spawned * GAP) {
      const b = { radius: 0.742, pos: [...DOOR], goal: [...DOOR] };
      bots.push(b);
      assign(b, spawned < 3 ? "lounge" : "command", bots, plan, walls);
      at.set(b, null);
      spawned++;
    }
    t += 1 / 60;
    advance(bots, walls, 1 / 60);
    for (const b of bots) if (at.get(b) === null && distance(b.pos, b.goal) < 1e-3) at.set(b, t);
    assert(t < 11, "the walk in is not over");
  }
  assert.equal(GAP, 0.7);
  assert(Math.max(...bots.map((b) => at.get(b))) <= 10, "the last one takes over ten seconds");
});

test("the walk in is not walked again after a reload within ten minutes", () => {
  const now = 1798300800000;
  // Never walked in this tab: the walk in happens.
  assert.equal(walkedRecently(now, 0, false), false);
  // Within ten minutes of a walk in: everybody is at their place at once.
  assert.equal(walkedRecently(now, now - 600000 + 1, false), true);
  assert.equal(walkedRecently(now + 600000, now, false), false);
  // With reduced motion the same, whatever the last walk in was.
  assert.equal(walkedRecently(now, 0, true), true);
});

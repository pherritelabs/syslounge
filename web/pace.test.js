import { test } from "node:test";
import assert from "node:assert/strict";
import { frameClock, isLively, resolution } from "./pace.js";

for (const hz of [59.94, 60, 75, 90, 120, 144, 165, 240]) {
  test("active and resting cadence at " + hz + " Hz", () => {
    for (const active of [true, false]) {
      const due = frameClock();
      let n = 0;
      for (let i = 0; i < 10 * hz; i++) {
        if (due(i * 1000 / hz, active, false)) n++;
      }
      assert(Math.abs(n - (active ? 600 : 150)) <= 2, String(n));
    }
  });
}
test("activity holds for one second, new readings draw immediately, no catch-up after sleep", () => {
  assert(isLively(false, 999, 0));
  assert(!isLively(false, 1000, 0));
  const due = frameClock();
  assert(due(0, false));
  assert(due(5, false, true));
  assert(!due(10, false));
  assert(due(15, true));
  assert(due(5000, true));
  assert(!due(5001, true));
});
test("resolution adapts only to sustained slow motion and restores after rest", () => {
  const ratio = resolution(1);
  assert.equal(ratio(0, true), 1);
  assert.equal(ratio(100, true), 1);
  let scale;
  for (let t = 130; t <= 3100; t += 30) scale = ratio(t, true);
  assert(scale < 1 && scale >= .75);
  assert.equal(ratio(3200, false), 1);
});

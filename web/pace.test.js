import { test } from "node:test";
import assert from "node:assert/strict";
import { evenly, isLively, pace, LIVELY_HOLD_MS, tooSoon } from "./pace.js";

test("evenly picks whole refresh strides for lively and calm on common screens", () => {
  for (const [hz, wantLively, wantCalm] of [
    [60, 1, 3],
    [59.94, 1, 3],
    [60.1, 1, 3],
    [120, 2, 5],
    [144, 2, 6],
    [165, 2, 7],
  ]) {
    const ms = 1000 / hz;
    assert.equal(evenly(ms, true), wantLively, `lively at ${hz} Hz`);
    assert.equal(evenly(ms, false), wantCalm, `calm at ${hz} Hz`);
    const calmFps = hz / wantCalm;
    assert(calmFps >= 19.5 && calmFps <= 25, `calm fps at ${hz} Hz: ${calmFps}`);
  }
  assert.equal(evenly(0, true), 1);
  assert.equal(evenly(0, false), 1);
  assert.equal(evenly(-5, false), 1);
});

test("isLively holds lively pace for one second after the last activity", () => {
  assert.equal(isLively(true, 5000, null), true);
  assert.equal(isLively(false, 5000, null), false);
  assert.equal(isLively(false, 5000, 4500), true);
  assert.equal(isLively(false, 5000, 5000 - LIVELY_HOLD_MS + 1), true);
  assert.equal(isLively(false, 5000, 5000 - LIVELY_HOLD_MS), false);
  assert.equal(isLively(false, 8000, 5000), false);
});

test("pace switches cleanly between lively, calm, and immediate events", () => {
  const gap144 = 1000 / 144;
  assert.equal(pace({ gapMs: gap144, active: true, now: 1000, lastActive: 1000 }), 2);
  assert.equal(pace({ gapMs: gap144, active: false, now: 1500, lastActive: 1000 }), 2);
  assert.equal(pace({ gapMs: gap144, active: false, now: 2000, lastActive: 1000 }), 6);
  // Resize, a new reading, or a click draws on the next refresh immediately.
  assert.equal(pace({ gapMs: gap144, active: false, now: 5000, lastActive: 1000, immediate: true }), 1);
});

// A refresh after a drawn frame comes late when drawing takes the browser long.
const framesPerSecond = (screenMs, busyMs, active) => {
  const gaps = [];
  let now = 0, gap = busyMs, skipped = 0, drawn = -1e9, frames = 0;
  while (now < 20000) {
    now += gap;
    gaps.push(gap);
    if (gaps.length > 31) gaps.shift();
    const usual = [...gaps].sort((a, b) => a - b)[gaps.length >> 1];
    const at = { active, now, lastActive: active ? now : -1e9 };
    gap = screenMs;
    if (++skipped < pace({ gapMs: usual, ...at }) || tooSoon({ ...at, drawn })) continue;
    skipped = 0;
    drawn = now;
    gap = Math.max(screenMs, busyMs);
    if (now > 10000) frames++;
  }
  return frames / 10;
};

test("a browser that is slow to draw still gets the calm pace", () => {
  for (const hz of [60, 120, 144, 165]) {
    for (const busyMs of [1, 20, 25, 30, 34]) {
      const fps = framesPerSecond(1000 / hz, busyMs, false);
      assert(fps >= 12 && fps <= 25, `${fps} fps at ${hz} Hz when a frame takes ${busyMs} ms`);
    }
  }
  assert(framesPerSecond(1000 / 60, 1, true) > 58, "lively stays at the full rate");
});

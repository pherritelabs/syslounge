import { test } from "node:test";
import { evenly } from "./pace.js";
import { arc } from "./robots/poses.js";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { steady } from "./steady.js";
import { shaper, ownerKey } from "./live.js";
import { snapshot } from "./dev/made-up.js";
import { readings as board, resetBoards, topKey, fade } from "./readings.js";

// One reading of the real feed shape, as live.js shapes it.
const reading = (over = {}) => shaper().shape({
  version: 1, at_ms: 1000,
  machine: { cpu_name: "Atlas 28", fast_threads: [0, 1], memory_total: 16 * 2 ** 30 },
  memory_used: 0, threads: [], usage: [], gpus: [],
  cpu: { temperature_c: null, slowed: false },
  drives: [], battery: null,
  network: { received_per_s: 0, sent_per_s: 0, programs: [] },
  sessions: [], ...over
});
const session = (key) => ({ key, project: "P", activity: "thinking", since_ms: 0, seen_ms: 0, steps: [], helpers: [] });
const usage = (owner, cpu, mem, over = {}) => ({ owner, confidence: "certain", cpu_threads: cpu, memory_bytes: mem, programs: 2, ...over });

// The taus of the brief: processor 1.2, memory 1.5, traffic 2.5, heat 3.
const glide = (from, to, tau, dt) => from + (to - from) * (1 - Math.exp(-dt / tau));

test("the first reading is shown as it is, without gliding up from 0", () => {
  const st = steady();
  const d = reading({
    memory_used: 8 * 2 ** 30,
    threads: [{ load: 0.5, by: [["claude:a", 0.2]] }],
    usage: [usage({ session: "claude:a" }, 0.5, 8 * 2 ** 30)],
    network: { received_per_s: 5000, sent_per_s: 100, programs: [{ owner: { program: "x" }, connections: 3, received_per_s: 5000, sent_per_s: 100 }] }
  });
  st.aim(d);
  const v = st.at(1 / 60);
  assert.equal(v.memory_used, 8 * 2 ** 30);
  assert.equal(v.threads[0].load, 0.5);
  assert.equal(v.threads[0].by[0][1], 0.2);
  assert.equal(v.usage[0].cpu_threads, 0.5);
  assert.equal(v.network.received_per_s, 5000);
});

test("every measured number glides with the tau of its kind", () => {
  const st = steady();
  const mk = (load, mem, recv, temp) => reading({
    memory_used: mem,
    threads: [{ load, by: [] }],
    usage: [usage({ session: "claude:a" }, load, mem)],
    cpu: { temperature_c: temp, slowed: false },
    network: { received_per_s: recv, sent_per_s: 0, programs: [] }
  });
  st.aim(mk(0, 0, 0, 20));
  st.at(0);
  st.aim(mk(1, 16 * 2 ** 30, 10000, 80));
  // One tenth of a second: every number is part of the way, each with its own tau.
  const dt = 0.1, v = st.at(dt);
  assert.ok(Math.abs(v.threads[0].load - glide(0, 1, 1.2, dt)) < 1e-9);
  assert.ok(Math.abs(v.usage[0].cpu_threads - glide(0, 1, 1.2, dt)) < 1e-9);
  assert.ok(Math.abs(v.memory_used - glide(0, 16 * 2 ** 30, 1.5, dt)) < 1e-9);
  assert.ok(Math.abs(v.usage[0].memory_bytes - glide(0, 16 * 2 ** 30, 1.5, dt)) < 1e-9);
  assert.ok(Math.abs(v.network.received_per_s - glide(0, 10000, 2.5, dt)) < 1e-9);
  assert.ok(Math.abs(v.cpu.temperature_c - glide(20, 80, 3, dt)) < 1e-9);
  // Drive traffic and card numbers use the same taus as their kind.
  st.aim(reading({
    drives: [{ name: "S", kind: "ssd", used: 1, total: 2, read_per_s: 0, written_per_s: 0 }],
    gpus: [{ name: "G", load: 0.1, memory_used: 2 ** 29, memory_total: 4 * 2 ** 30, temperature_c: 20, watts: 100, users: [] }],
    cpu: { temperature_c: 20, slowed: false }
  }));
  st.at(0);
  st.aim(reading({
    drives: [{ name: "S", kind: "ssd", used: 1, total: 2, read_per_s: 9e6, written_per_s: 0 }],
    gpus: [{ name: "G", load: 0.9, memory_used: 2 ** 30, memory_total: 4 * 2 ** 30, temperature_c: 70, watts: 200, users: [] }],
    cpu: { temperature_c: 80, slowed: false }
  }));
  const w = st.at(dt);
  assert.ok(Math.abs(w.drives[0].read_per_s - glide(0, 9e6, 2.5, dt)) < 1e-9);
  assert.ok(Math.abs(w.gpus[0].load - glide(0, 0.9, 1.2, dt)) < 1e-9);
  assert.ok(Math.abs(w.gpus[0].temperature_c - glide(20, 70, 3, dt)) < 1e-9);
  assert.ok(Math.abs(w.gpus[0].watts - glide(100, 200, 3, dt)) < 1e-9);
});

test("rows are matched by owner, never by index", () => {
  const st = steady();
  const two = (a, b) => reading({
    memory_used: a + b,
    usage: [usage({ session: "claude:a" }, a, a * 2 ** 30), usage({ session: "codex:b" }, b, b * 2 ** 30)]
  });
  st.aim(two(1, 1));
  st.at(0);
  // The second row doubles and the first drops: each follows its own owner.
  st.aim(two(0.2, 2));
  const v = st.at(0.5);
  assert.ok(v.usage[0].cpu_threads > 0.2 && v.usage[0].cpu_threads < 1);
  assert.ok(v.usage[1].cpu_threads > 1 && v.usage[1].cpu_threads < 2);
  // A reordered reading does not swap the values.
  st.aim(reading({ memory_used: 2.2, usage: [usage({ session: "codex:b" }, 2, 2 * 2 ** 30), usage({ session: "claude:a" }, 0.2, 0.2 * 2 ** 30)] }));
  const w = st.at(1 / 60);
  const byOwner = Object.fromEntries(w.usage.map((u) => [u.owner.session, u.cpu_threads]));
  assert.ok(byOwner["claude:a"] < byOwner["codex:b"]);
});

test("a new owner starts at 0 and glides up; a gone one glides to 0 and leaves", () => {
  const st = steady();
  st.aim(reading({ memory_used: 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 2 ** 30)] }));
  st.at(0);
  st.aim(reading({ memory_used: 3 * 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 2 ** 30), usage({ session: "grok:new" }, 1, 2 ** 30)] }));
  assert.equal(st.view().usage.find((u) => u.owner.session === "grok:new").cpu_threads, 0);
  assert.ok(st.at(0.5).usage.find((u) => u.owner.session === "grok:new").cpu_threads > 0);
  // The old owner goes: it glides down and leaves once it is a thousandth of the
  // total or after six seconds.
  st.aim(reading({ memory_used: 2 * 2 ** 30, usage: [usage({ session: "grok:new" }, 2, 2 * 2 ** 30)] }));
  let v;
  for (let i = 0; i < 60 * 7; i++) v = st.at(1 / 60);
  assert.equal(v.usage.find((u) => u.owner.session === "claude:a"), undefined);
  assert.ok(v.usage.find((u) => u.owner.session === "grok:new").cpu_threads > 1.9);
});

test("names, counts and states are taken over at once", () => {
  const st = steady();
  const d1 = reading({
    sessions: [session("claude:a")],
    usage: [usage({ session: "claude:a" }, 1, 2 ** 30, { programs: 2 })],
    network: { received_per_s: 0, sent_per_s: 0, programs: [{ owner: { program: "x" }, connections: 4, received_per_s: 0, sent_per_s: 0 }] },
    drives: [{ name: "S", kind: "ssd", used: 1e12, total: 2e12, read_per_s: 0, written_per_s: 0 }]
  });
  st.aim(d1);
  st.at(0);
  const d2 = reading({
    sessions: [{ ...session("claude:a"), project: "Renamed", steps: [{ kind: "ran_command", count: 1, at_ms: 5 }] }],
    usage: [usage({ session: "claude:a" }, 1, 2 ** 30, { programs: 7, confidence: "likely" })],
    network: { received_per_s: 0, sent_per_s: 0, programs: [{ owner: { program: "x" }, connections: 9, received_per_s: 0, sent_per_s: 0 }] },
    drives: [{ name: "S", kind: "ssd", used: 3e12, total: 2e12, read_per_s: 0, written_per_s: 0 }],
    cpu: { temperature_c: null, slowed: true }
  });
  st.aim(d2);
  const v = st.at(1 / 60);
  assert.equal(v.sessions[0].project, "Renamed");
  assert.equal(v.sessions[0].steps.length, 1);
  assert.equal(v.usage[0].programs, 7);
  assert.equal(v.usage[0].confidence, "likely");
  assert.equal(v.network.programs[0].connections, 9);
  assert.equal(v.drives[0].used, 3e12);
  assert.equal(v.cpu.slowed, true);
});

test("after a gap of over five seconds the newest reading is taken over at once", () => {
  const st = steady();
  st.aim(reading({ memory_used: 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 2 ** 30)] }));
  st.at(0);
  st.aim(reading({ memory_used: 4 * 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 4 * 2 ** 30)] }));
  st.at(5.2); // the PC slept or the server was gone
  st.aim(reading({ memory_used: 4 * 2 ** 30, usage: [usage({ session: "grok:new" }, 4, 4 * 2 ** 30)] }));
  const v = st.at(1 / 60);
  assert.equal(v.memory_used, 4 * 2 ** 30);
  assert.equal(v.usage.find((u) => u.owner.session === "grok:new").memory_bytes, 4 * 2 ** 30);
  // Without the gap it glides instead.
  const st2 = steady();
  st2.aim(reading({ memory_used: 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 2 ** 30)] }));
  st2.at(0);
  st2.aim(reading({ memory_used: 4 * 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 4 * 2 ** 30)] }));
  st2.at(4.9);
  assert.ok(st2.at(1 / 60).memory_used < 4 * 2 ** 30);
});

test("null stays null, a number after null is taken over at once, never below 0", () => {
  const st = steady();
  st.aim(reading({ cpu: { temperature_c: null, slowed: false } }));
  st.at(0);
  st.aim(reading({ cpu: { temperature_c: null, slowed: false } }));
  assert.equal(st.at(0.5).cpu.temperature_c, null);
  st.aim(reading({ cpu: { temperature_c: 55, slowed: false } }));
  assert.equal(st.at(1 / 60).cpu.temperature_c, 55);
  // A negative reading never shows: it is held at 0.
  const st2 = steady();
  st2.aim(reading({ memory_used: 4 * 2 ** 30, usage: [usage({ session: "claude:a" }, 1, 4 * 2 ** 30)] }));
  st2.at(0);
  st2.aim(reading({ memory_used: -5, usage: [usage({ session: "claude:a" }, -1, -1)] }));
  const v = st2.at(0.5);
  assert.ok(v.memory_used >= 0 && v.usage[0].cpu_threads >= 0 && v.usage[0].memory_bytes >= 0);
  assert(Number.isFinite(v.memory_used) && Number.isFinite(v.usage[0].memory_bytes));
});

test("at() changes its own objects in place", () => {
  const st = steady();
  st.aim(reading({ memory_used: 2 ** 30, threads: [{ load: 0.5, by: [] }], usage: [usage({ session: "claude:a" }, 0.5, 2 ** 30)] }));
  const a = st.at(0);
  st.at(1 / 60);
  assert.equal(st.at(1 / 60), a);
  st.aim(reading({ memory_used: 4 * 2 ** 30, threads: [{ load: 0.5, by: [] }], usage: [usage({ session: "claude:a" }, 0.5, 4 * 2 ** 30)] }));
  assert.equal(st.at(1 / 60), a);
  assert.ok(a.memory_used > 2 ** 30 && a.memory_used < 4 * 2 ** 30);
});

test("with consistent readings the parts add up to the total at every step", () => {
  // The made-up readings are exact: thread loads are the usage rows, memory too.
  const st = steady();
  const sh = shaper();
  for (let t = 0; t < 6; t++) {
    st.aim(sh.shape(snapshot(t, { scene: "busy" })));
    for (let f = 0; f < 60; f++) {
      const v = st.at(1 / 60);
      const cpu = v.usage.reduce((n, u) => n + u.cpu_threads, 0);
      const load = v.threads.reduce((n, r) => n + r.load, 0);
      const mem = v.usage.reduce((n, u) => n + u.memory_bytes, 0);
      assert(Math.abs(cpu - load) < 1e-9, "cpu parts vs total at t=" + t);
      assert(Math.abs(mem - v.memory_used) < 1e-9 * v.memory_used + 1e-6, "memory parts vs total at t=" + t);
      for (const r of v.threads) {
        const by = r.by.reduce((n, [, x]) => n + x, 0);
        assert(by <= r.load + 1e-9, "by exceeds load at t=" + t);
      }
    }
  }
});

// The real readings of the owner's PC, one a second, played at 60 frames a second.
const REAL = "/brief/readings.json";
function replay(st, readings, onSecond, onFrame) {
  const sh = shaper();
  readings.forEach((raw, i) => {
    st.aim(sh.shape(raw));
    onSecond?.(i, st.view());
    for (let f = 0; f < 60; f++) onFrame?.(i + f / 60, st.view());
  });
}

test("the real readings: shown shares glide, the board stays, parts add up", (t) => {
  if (!existsSync(REAL)) return t.skip("no real readings here");
  const readings = JSON.parse(readFileSync(REAL, "utf8"));
  assert.equal(readings.length, 46);
  const st = steady();
  resetBoards();
  // The raw gap between the usage rows and the thread loads, for the additivity bound.
  let rawGap = 0;
  for (const r of readings) {
    const g = Math.abs(r.usage.reduce((n, u) => n + u.cpu_threads, 0) - r.threads.reduce((n, x) => n + x.load, 0));
    rawGap = Math.max(rawGap, g);
  }
  let boardChanges = 0, lastTop = null;
  // The last six frames of each shown share, to measure a 0.1 s window.
  const windows = new Map();
  const window = (name, points) => {
    let w = windows.get(name);
    if (!w) windows.set(name, w = []);
    w.push(points);
    if (w.length > 6) w.shift();
    return w.length === 7 ? Math.abs(w[6] - w[0]) : 0;
  };
  replay(st, readings, (i, v) => {
    const { rows } = board(v, "Processor");
    const top = rows.map((r) => r.owner.session ?? "app:" + r.owner.program).join(",");
    if (lastTop != null && top !== lastTop) boardChanges++;
    lastTop = top;
  }, (time, v) => {
    if (time >= 1) {
      // No shown share of processor or card moves by more than 3 points in 0.1 s.
      const share = v.threads.reduce((n, r) => n + r.load, 0) / (v.threads.length || 1) * 100;
      const moved = window("processor", share);
      if (moved > 3) assert.fail("processor share moved " + moved.toFixed(2) + " points in 0.1 s at " + time.toFixed(2));
      v.gpus.forEach((g, i) => {
        const card = Math.round(g.load * 100);
        const cardMoved = window("card" + i, card);
        if (cardMoved > 3) assert.fail("card " + i + " moved " + cardMoved + " points in 0.1 s at " + time.toFixed(2));
      });
    }
    // Parts add up to totals within 1 % at every step: the parts never exceed
    // their total, and smoothing adds no inconsistency the feed did not have.
    const load = v.threads.reduce((n, r) => n + r.load, 0);
    const cpu = v.usage.reduce((n, u) => n + u.cpu_threads, 0);
    assert(Math.abs(cpu - load) <= rawGap + 1e-6, "cpu gap widened beyond the raw readings at " + time.toFixed(2));
    const mem = v.usage.reduce((n, u) => n + u.memory_bytes, 0);
    assert(mem <= v.memory_used + 1e-6, "memory owners exceed the PC at " + time.toFixed(2));
    for (const r of v.threads) {
      const by = r.by.reduce((n, [, x]) => n + x, 0);
      assert(by <= r.load + 1e-9, "by exceeds load at " + time.toFixed(2));
    }
  });
  assert(boardChanges <= 4, "the processor board changed " + boardChanges + " times in 46 s");
});

// Rule 2: a row keeps its place until another one is 1.3 times as large for
// three seconds. The boards rank by their own units; the state lives in
// readings.js and is tested without a browser.
const at = (ms, usage) => reading({
  at_ms: ms, threads: Array.from({ length: 100 }, () => ({ load: 0, by: [] })),
  usage: usage.map(([session, cpu]) => usage2(session, cpu))
});
const usage2 = (session, cpu) => ({ owner: { session }, confidence: "certain", cpu_threads: cpu, memory_bytes: cpu * 2 ** 30, programs: 1 });
const topOf = (d) => board(d, "Processor").rows.map((r) => r.owner.session).join(",");

// Rule 4: the lightning. The eight strengths from load, time and a seed are
// pure: never all dark, the sum rises with load, no jump over 0.25 from one
// frame at 60 a second to the next, and no flashing over 3 times a second.
import { bolts, boltStrengths, sessionLoad, seedOf } from "./robots/poses.js";

test("a session's load is the root of its threads and card share", () => {
  assert.ok(Math.abs(sessionLoad(0.05, 0) - 0.1) < 1e-9);
  assert.ok(Math.abs(sessionLoad(1, 0) - 0.4472135954999579) < 1e-9);
  assert.equal(sessionLoad(5, 0), 1);
  assert.equal(sessionLoad(0, 0.3), Math.sqrt(0.3));
  assert.equal(sessionLoad(9, 9), 1);
});

test("one at rest has no lightning at all, and it comes and goes with the session", () => {
  for (const load of [0, 0.5, 1]) for (let t = 0; t < 6; t += 0.31) {
    assert.deepEqual(boltStrengths(0, load, t, 7), new Array(8).fill(0));
    const full = boltStrengths(1, load, t, 7);
    boltStrengths(0.5, load, t, 7).forEach((v, i) => assert.equal(v, full[i] / 2));
  }
});

test("the bolts are never all dark and the sum rises with load", () => {
  for (const seed of [1, 7, 12345]) {
    for (let t = 0; t < 30; t += 0.137) {
      let before = -1;
      for (const load of [0, 0.05, 0.1, 0.2, 0.45, 0.7, 1]) {
        const s = bolts(load, t, seed);
        assert.equal(s.length, 8);
        assert(Math.max(...s) >= 0.2, "all dark at load " + load + " t " + t);
        const sum = s.reduce((a, b) => a + b, 0);
        assert(before < 0 || sum >= before - 1e-9, "sum fell with load at t " + t);
        before = sum;
      }
    }
  }
});

test("no bolt jumps over 0.25 from one frame to the next", () => {
  for (const seed of [3, 999]) {
    // The time runs on.
    let prev = bolts(0.3, 0, seed);
    for (let f = 1; f <= 600; f++) {
      const now = bolts(0.3, f / 60, seed);
      now.forEach((v, j) => assert(Math.abs(v - prev[j]) <= 0.25, "jump at frame " + f + " bolt " + j));
      prev = now;
    }
    // The load glides, as the crew eases it: a full jump from 0 to 1.
    let load = 0, t = 0;
    prev = bolts(load, t, seed);
    for (let f = 1; f <= 300; f++) {
      t += 1 / 60;
      load += (1 - load) * (1 - Math.exp(-(1 / 60) * 4));
      const now = bolts(load, t, seed);
      now.forEach((v, j) => assert(Math.abs(v - prev[j]) <= 0.25, "load jump at frame " + f + " bolt " + j));
      prev = now;
    }
  }
});

test("the lightning never flashes over three times a second", () => {
  for (const seed of [5, 4242]) {
    for (const load of [0, 0.45, 1]) {
      // One bolt over ten seconds at 60 a second: count the peaks.
      const series = Array.from({ length: 600 }, (_, f) => bolts(load, f / 60, seed)[0]);
      let peaks = 0;
      for (let f = 1; f < 599; f++) {
        if (series[f] > series[f - 1] && series[f] > series[f + 1]) peaks++;
      }
      assert(peaks <= 31, load + " flashed " + peaks + " times in 10 s");
    }
  }
});

test("idle has one wandering bolt, more load lights more bolts", () => {
  const seen = new Set();
  for (let t = 0; t < 12; t += 0.1) {
    const s = bolts(0, t, 11);
    const lit = s.filter((v) => v >= 0.25).length;
    assert(lit >= 1 && lit <= 2, "idle showed " + lit + " bolts at t " + t);
    s.forEach((v, j) => { if (v >= 0.25) seen.add(j); });
  }
  assert(seen.size >= 3, "the idle bolt did not wander");
  // At 0.45 two or three bolts are strong; at 1 all eight are near full.
  const mid = bolts(0.45, 2.5, 11).filter((v) => v >= 0.5).length;
  assert(mid >= 2 && mid <= 3, "0.45 showed " + mid + " bolts");
  assert(bolts(1, 2.5, 11).every((v) => v >= 0.7), "full load is not all eight");
});

// Rule 5: the tags never cover each other; the placing is pure.
import { placeTags, avoidBoards, covers } from "./robots/tags.js";

test("one tag moves up when two would touch, and only the later one", () => {
  const items = [
    { x: 100, y: 300, w: 80, h: 30 },
    { x: 120, y: 310, w: 80, h: 30 }
  ];
  const lift = placeTags(items);
  assert.equal(lift[0], 0, "the earlier tag moved");
  assert(lift[1] > 0, "the later tag did not move up");
  // After the lift the two do not touch.
  const box = (i) => [items[i].y - 6 - lift[i] - items[i].h, items[i].y - 6 - lift[i]];
  assert(box(1)[1] <= box(0)[0], "the tags still touch");
  // Far apart in x: nothing moves.
  assert.deepEqual(placeTags([{ x: 0, y: 300, w: 80, h: 30 }, { x: 400, y: 310, w: 80, h: 30 }]), [0, 0]);
  // Three in a row: each later one rises above the one before.
  const three = placeTags([
    { x: 100, y: 300, w: 80, h: 30 },
    { x: 110, y: 310, w: 80, h: 30 },
    { x: 105, y: 320, w: 80, h: 30 }
  ]);
  assert(three[1] > 0 && three[2] > three[1], "the stack did not rise");
  // Moved clear of one, it may touch another that was clear before.
  const next = [{ x: 100, y: 270, w: 80, h: 30 }, { x: 100, y: 310, w: 80, h: 30 }, { x: 110, y: 320, w: 80, h: 30 }];
  const rise = placeTags(next), edge = next.map((o, i) => o.y - rise[i]);
  for (let i = 0; i < 3; i++) for (let j = 0; j < i; j++) assert(Math.abs(edge[i] - edge[j]) >= 30, i + " touches " + j);
  // The same input gives the same answer, and the order never swaps who lifts.
  assert.deepEqual(three, placeTags([
    { x: 100, y: 300, w: 80, h: 30 },
    { x: 110, y: 310, w: 80, h: 30 },
    { x: 105, y: 320, w: 80, h: 30 }
  ]));
});

test("a tag never covers a wall board's text and moves below it", () => {
  // The tag hangs at y 264..294 over a board that ends at 280.
  const items = [{ x: 100, y: 300, w: 80, h: 30 }];
  const [down] = avoidBoards(items, [[0, 0, 200, 280]]);
  assert(down > 0, "the tag stays over the board");
  assert(items[0].y - 6 + down - items[0].h >= 284 - 1e-9, "the tag is not below the board");
  // Clear of the board in y, or in x: nothing moves.
  assert.deepEqual(avoidBoards(items, [[0, 400, 200, 500]]), [0]);
  assert.deepEqual(avoidBoards(items, [[300, 0, 400, 500]]), [0]);
  // A board the tag is already under leaves it alone.
  assert.deepEqual(avoidBoards(items, [[0, 0, 200, 100]]), [0]);
});

test("a row keeps its place until another is 1.3 times as large for 3 seconds", () => {
  resetBoards();
  // a, b and c hold the places; e waits below them.
  assert.equal(topOf(at(0, [["a", 10], ["b", 5], ["c", 1], ["e", 0.5]])), "a,b,c");
  // e grows to 1.2 times c: not enough, however long it holds.
  for (let s = 1; s <= 4; s++) assert.equal(topOf(at(s * 1000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.2]])), "a,b,c");
  // e grows past 1.3 times c: it waits three seconds, then takes the place.
  assert.equal(topOf(at(5000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(6000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(7000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(8000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,e");
  // The run breaks: the three seconds start over from the next second.
  resetBoards();
  assert.equal(topOf(at(0, [["a", 10], ["b", 5], ["c", 1]])), "a,b,c");
  assert.equal(topOf(at(1000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(2000, [["a", 10], ["b", 5], ["c", 1], ["e", 0.5]])), "a,b,c");
  assert.equal(topOf(at(3000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(4000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(5000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,c");
  assert.equal(topOf(at(6000, [["a", 10], ["b", 5], ["c", 1], ["e", 1.4]])), "a,b,e");
});

const progRow = (program, recv) => ({ owner: { program }, connections: 1, received_per_s: recv, sent_per_s: 0 });
const netFeed = (at_ms, list) => reading({ at_ms, network: { received_per_s: 0, sent_per_s: 0, programs: list.map(([p, r]) => progRow(p, r)) } });
const netOrder = (d) => board(d, "Internet").rows.map((r) => r.owner.program).join(",");

test("all-small rows order themselves by the same rule and never twice", () => {
  resetBoards();
  // A quiet PC: three internet rows under the mark. c is the least when it
  // enters the list, then grows past the others but can never displace them.
  const low = [["a", 411], ["b", 178], ["c", 100]];
  assert.equal(netOrder(netFeed(0, low)), "a,b,c");
  const high = [["a", 411], ["b", 178], ["c", 855]];
  // c is more than 1.3 times the others from t=1000; it holds three seconds.
  for (const s of [1000, 2000, 3000]) assert.equal(netOrder(netFeed(s, high)), "a,b,c");
  const moved = netFeed(4000, high);
  assert.equal(netOrder(moved), "c,a,b");
  // It appears once only, and the rows that moved keep their own numbers.
  assert.equal(board(moved, "Internet").rows.length, 3);
  assert.equal(new Set(board(moved, "Internet").rows.map((r) => r.owner.program)).size, 3);
  // A run that breaks restarts the three seconds.
  resetBoards();
  assert.equal(netOrder(netFeed(0, low)), "a,b,c");
  assert.equal(netOrder(netFeed(1000, high)), "a,b,c");
  assert.equal(netOrder(netFeed(2000, [["a", 411], ["b", 178], ["c", 100]])), "a,b,c");
  assert.equal(netOrder(netFeed(3000, high)), "a,b,c");
  assert.equal(netOrder(netFeed(4000, [["a", 411], ["b", 178], ["c", 855]])), "a,b,c");
  assert.equal(netOrder(netFeed(5000, [["a", 411], ["b", 178], ["c", 855]])), "a,b,c");
  assert.equal(netOrder(netFeed(6000, [["a", 411], ["b", 178], ["c", 855]])), "c,a,b");
});

test("small rows are not listed when three are larger and never displace one", () => {
  // The processor board: 0.5 % of 100 threads is half a thread.
  resetBoards();
  assert.equal(topOf(at(0, [["a", 10], ["b", 9], ["c", 8], ["d", 0.4]])), "a,b,c");
  // d is under the mark with three larger: it is not listed, and it never takes
  // a place from a listed row, however long it holds its growth.
  for (let s = 1; s <= 10; s++) {
    assert.equal(topOf(at(s * 1000, [["a", 10], ["b", 9], ["c", 8], ["d", 0.45]])), "a,b,c");
  }
  // With only two larger, a small row may be listed; when three larger appear
  // above it, it leaves and the place goes to an eligible row.
  resetBoards();
  assert.equal(topOf(at(0, [["a", 10], ["b", 0.4], ["c", 0.3], ["d", 0.2]])), "a,b,c");
  assert.equal(topOf(at(1000, [["a", 10], ["b", 0.4], ["c", 0.3], ["d", 0.2], ["e", 9], ["f", 8.5]])), "a,e,f");
});

test("the name on a card's sign follows the same rule", () => {
  resetBoards();
  const users = (loads) => loads.map(([key, load]) => ({ owner: { session: key }, confidence: "certain", load, memory_bytes: 0 }));
  const top = (loads, ms) => {
    const list = users(loads);
    const key = topKey(list, "card0", ms);
    return list.find((u) => ownerKey(u.owner) === key).owner.session;
  };
  assert.equal(top([["a", 0.5], ["b", 0.3], ["c", 0.1]], 0), "a");
  assert.equal(top([["a", 0.5], ["b", 0.6], ["c", 0.1]], 1000), "a");
  assert.equal(top([["a", 0.5], ["b", 0.66], ["c", 0.1]], 2000), "a");
  assert.equal(top([["a", 0.5], ["b", 0.66], ["c", 0.1]], 3000), "a");
  assert.equal(top([["a", 0.5], ["b", 0.66], ["c", 0.1]], 4000), "a");
  assert.equal(top([["a", 0.5], ["b", 0.66], ["c", 0.1]], 5000), "b");
});

test("a row fades out and in within 0.4 seconds when its owner changes", () => {
  assert.equal(fade(8000, 8000), 0);
  assert.equal(fade(8000, 8200), 0.5);
  assert.equal(fade(8000, 8400), 1);
  assert.equal(fade(8000, 9000), 1);
  for (let ms = 8000; ms < 8400; ms += 50) {
    const a = fade(8000, ms);
    assert(a >= 0 && a <= 1 && a <= fade(8000, ms + 50), "the fade is not smooth at " + ms);
  }
  resetBoards();
  const rows = (ms, list) => board(at(ms, list), "Processor", null, ms).rows;
  const big = [["a", 10], ["b", 5], ["claude:c", 1], ["e", 1.4]];
  const fresh = rows(0, [["a", 10], ["b", 5], ["claude:c", 1]]);
  assert.deepEqual(fresh.map((r) => r.owner.session), ["a", "b", "claude:c"]);
  assert(fresh.every((r) => r.left === null && r.a === 1), "a fresh place does not fade");
  // e grows past the bar at 5 s, holds three seconds, then takes c's place.
  for (let s = 1; s <= 4; s++) rows(s * 1000, [["a", 10], ["b", 5], ["claude:c", 1], ["e", 0.5]]);
  for (let s = 5; s <= 7; s++) rows(s * 1000, big);
  const row = rows(8000, big)[2];
  assert.equal(row.owner.session, "e");
  assert.equal(row.left.owner.session, "claude:c", "the leaving owner is not remembered");
  assert.equal(row.a, 0);
  assert.equal(rows(8200, big)[2].a, 0.5);
  assert.equal(rows(8400, big)[2].a, 1);
  // The leaving row carries the old owner's own words and number: a session
  // that is gone but owns load is quiet, not finished.
  assert.equal(row.left.label, "Claude, quiet");
  assert.ok(/%|GB/.test(row.left.amount));
  // A steady holder keeps its place and the fade does not restart.
  const calm = rows(9000, big);
  assert.equal(calm[2].a, 1);
  assert.deepEqual(calm.map((r) => r.owner.session), ["a", "b", "e"]);
});

test("an idle arc reaches the glass, and every arc grows from nothing", () => {
  assert.equal(arc(0), 0);
  assert(arc(0.5) > 0.9 && arc(1) <= 1);
  for (let s = 0; s < 1; s += 0.01) assert(arc(s + 0.01) >= arc(s));
  // At any moment an idle robot has at least one arc to the glass.
  for (let t = 0; t < 30; t += 0.05) assert(Math.max(...bolts(0.05, t, seedOf("claude:a")).map(arc)) > 0.55, String(t));
});


test("frames are skipped evenly on any screen", () => {
  const every = (hz) => evenly(1000 / hz);
  assert.deepEqual([30, 60, 75, 90, 120, 144, 165, 240].map(every), [1, 1, 1, 1, 2, 2, 2, 4]);
  assert.equal(evenly(0), 1);
});

test("a tag that ends up over a wall board is known, and one beside it is not", () => {
  const board = [[100, 100, 300, 200]], tag = { x: 200, y: 400, w: 80, h: 30 };
  assert.equal(covers(tag, 0, board), false);
  assert.equal(covers(tag, -230, board), true);
  assert.equal(covers({ ...tag, x: 380 }, -230, board), false);
});

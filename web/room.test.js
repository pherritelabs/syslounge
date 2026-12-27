import { test } from "node:test";
import assert from "node:assert/strict";
import { snapshot } from "./dev/made-up.js";
import { light, thread, memory } from "./lights.js";
import { palette } from "./feed.js";
import { layout } from "./layout.js";
import { distance, shortest, grow, crosses, advance, inside } from "./robots/paths.js";
import { DOOR } from "./room/door.js";
test("seeded wire format, activity tags and totals", () => {
  for (const scene of ["normal", "quiet", "busy"]) for (const opts of [{ small: false }, { small: true }, { pc: "laptop" }]) {
    const d = snapshot(3, { seed: 123, scene, ...opts });
    assert.deepEqual(d, snapshot(3, { seed: 123, scene, ...opts }));
    assert.equal(d.version, 1);
    assert.equal(d.threads.length, opts.pc === "laptop" ? 12 : opts.small ? 8 : 28);
    assert.equal(d.machine.fast_threads.length, opts.small ? 4 : opts.pc === "laptop" ? 6 : 16);
    assert.equal(d.gpus.length, opts.small ? 0 : opts.pc === "laptop" ? 1 : 2);
    // The quiet PC keeps one session; the others keep their four.
    assert.equal(d.sessions.length, scene === "quiet" ? 1 : 4);
    if (scene !== "quiet") assert.equal(d.sessions[2].key, "opencode:14");
    assert.equal(d.memory_used, d.usage.reduce((sum, u) => sum + u.memory_bytes, 0));
    assert(d.memory_used <= d.machine.memory_total);
    if (scene !== "quiet") assert.deepEqual(d.sessions[1].activity, { online: "search" });
    assert(Math.abs(d.threads.reduce((sum, r) => sum + r.load, 0) - d.usage.reduce((sum, u) => sum + u.cpu_threads, 0)) < 1e-6);
    for (const g of d.gpus) assert.equal(g.memory_used, g.users.reduce((v, u) => v + u.memory_bytes, 0));
  }
});

test("drives, disk traffic, heat, servers and battery keep their shapes", () => {
  for (const scene of ["normal", "quiet", "busy"]) for (const mode of [{}, { small: true }, { pc: "laptop" }]) {
    assert.equal(snapshot(5, { scene, ...mode }).servers, undefined);
    const d = snapshot(5, { scene, servers: true, ...mode });
    assert(d.drives.length >= 1 && d.drives.length <= 4);
    for (const v of d.drives) {
      assert(["ssd", "hdd"].includes(v.kind));
      assert(v.used > 0 && v.used <= v.total);
      assert(v.read_per_s >= 0 && v.written_per_s >= 0);
    }
    // Per-owner disk rows add up to the drive totals exactly.
    assert.equal(d.disk.reduce((n, r) => n + r.read_per_s, 0), d.drives.reduce((n, v) => n + v.read_per_s, 0));
    assert.equal(d.disk.reduce((n, r) => n + r.written_per_s, 0), d.drives.reduce((n, v) => n + v.written_per_s, 0));
    for (const r of d.disk) {
      assert(["certain", "likely", "shared", "unknown"].includes(r.confidence));
      assert(r.owner.session != null || r.owner.program != null);
    }
    assert(d.cpu.temperature_c === null || (d.cpu.temperature_c > 20 && d.cpu.temperature_c < 110));
    assert.equal(typeof d.cpu.slowed, "boolean");
    for (const g of d.gpus) {
      assert.equal(typeof g.slowed, "boolean");
      assert.equal(typeof g.temperature_c, "number");
    }
    assert(d.servers.length <= 12);
    for (const s of d.servers) {
      assert.equal(typeof s.port, "number");
      assert.equal(typeof s.session_over, "boolean");
      assert.equal(typeof s.name, "string");
    }
    if (d.battery) {
      assert(d.battery.level >= 0 && d.battery.level <= 1);
      assert(["draining", "charging", "full"].includes(d.battery.state));
      assert(d.battery.minutes_left >= 0 && d.battery.watts >= 0);
      assert(d.battery.by.length <= 3);
      assert(d.battery.by.reduce((n, b) => n + b.share, 0) <= 1);
    }
    if (mode.pc === "laptop") {
      assert.equal(d.drives.length, 1);
      assert.equal(d.gpus.length, 1);
      assert.equal(d.machine.memory_total, 16 * 2 ** 30);
      assert(d.battery && d.battery.state === "draining");
    } else assert.equal(d.battery, null);
  }
});
test("shared, unknown and absent owners stay white, likely is striped", () => {
  const d = snapshot();
  const white = light(d);
  for (const confidence of ["unknown", "shared"]) assert.deepEqual(light(d, { owner: d.usage[0].owner, confidence }), white);
  assert.deepEqual(light(d, d.gpus[1].users[0]), white);
  assert.deepEqual(light(d, d.usage[2]), { color: palette[2], stripe: true });
  d.threads[0] = { load: 0.85, by: [[d.sessions[0].key, 0.25], [d.sessions[2].key, 0.25]] };
  const bands = thread(d, 0, 8);
  assert.equal(bands[1].color, palette[0]);
  assert(bands[2].stripe);
  assert.equal(bands[4].color, white.color);
  assert.equal(bands[7].level, 0);
  assert.equal(memory(d, 64).reduce((s, b) => s + b.level, 0), 43);
});
test("direct and shortest detour", () => {
  assert.deepEqual(shortest([0, 0], [3, 4], []), [[3, 4]]);
  const path = shortest([0, 0], [4, 0], [[1, 3, -1, 2]]);
  assert.deepEqual(path, [[1, -1], [3, -1], [4, 0]]);
});
for (const small of [false, true]) test("every station is reachable, small=" + small, () => {
  const { slots, blocks } = layout(snapshot(0, { small }));
  const walls = blocks.map((r) => grow(r, 0.74));
  for (const a of Object.values(slots).flat()) for (const b of Object.values(slots).flat()) {
    const path = shortest(a, b, walls);
    assert(path, a + " to " + b);
    let p = a;
    for (const q of path) {
      assert(!walls.some((w) => crosses(p, q, w)));
      p = q;
    }
  }
});
test("two opposing robots exchange places", () => {
  const bots = [{ pos: [-4, 0], goal: [4, 0], radius: 0.742 }, { pos: [4, 0], goal: [-4, 0], radius: 0.742 }];
  for (let i = 0; i < 480; i++) {
    advance(bots, [], 1 / 60);
    assert(distance(...bots.map((b) => b.pos)) >= 1.484 - 1e-6);
  }
  for (const b of bots) assert(distance(b.pos, b.goal) < 0.01, JSON.stringify(bots));
});
import { assign } from "./robots/stations.js";
import { place } from "./feed.js";
for (const small of [true, false]) test("full activity cycle without overlaps or stalled arrivals, small=" + small, () => {
  const plan = layout(snapshot(0, { small })), walls = plan.blocks.map((b) => grow(b, 0.74)), bots = [];
  for (let t = 0; t < 144; t++) {
    const active = new Set();
    for (const s of snapshot(t, { small, scene: "busy" }).sessions) for (const a of [s, ...s.helpers]) {
      const key = s.key + (a.id || "");
      active.add(key);
      let b = bots.find((o) => o.key === key);
      if (!b) {
        b = { radius: a.id ? 0.475 : 0.742, key, parent: s.key };
        bots.push(b);
      }
      if (b.type !== place(a)) assign(b, place(a), bots, plan, walls);
    }
    for (const b of bots) if (!active.has(b.key) && b.type !== "report") assign(b, "report", bots, plan, walls, bots.find((o) => o.key === b.parent).goal);
    for (let i = 0; i < 60; i++) {
      advance(bots, walls, 1 / 60);
      for (const b of bots) {
        assert(!walls.some((w) => crosses(b.pos, b.pos, w)));
        for (const o of bots) if (o !== b) assert(distance(o.pos, b.pos) >= o.radius + b.radius - 1e-6);
      }
    }
    for (const b of [...bots]) {
      if (distance(b.goal, b.pos) < 0.01) {
        b.late = 0;
        if (b.type === "report") bots.splice(bots.indexOf(b), 1);
      } else {
        b.late = (b.late || 0) + 1;
        assert(b.late < 13, t + " " + JSON.stringify(bots));
      }
    }
  }
});
for (const small of [true, false]) test("eight sessions and six helpers at once, every activity, small=" + small, () => {
  const plan = layout(snapshot(0, { small })), walls = plan.blocks.map((b) => grow(b, 0.74));
  for (const type of ["command", "files", "online", "thinking", "waiting", "rest"]) {
    const bots = [];
    for (const [radius, key] of [...Array(8).fill(0.742).map((_, i) => [0.742, "s" + i]), ...Array(6).fill(0.475).map((_, i) => [0.475, "h" + i])]) {
      const b = { radius, key, pos: [0, 0], goal: [0, 0] };
      bots.push(b);
      assign(b, type, bots, plan, walls);
    }
    for (const b of bots) {
      assert(!walls.some((w) => crosses(b.goal, b.goal, w)), type + " " + b.key + " stands in furniture");
      assert(shortest([0, 0], b.goal, walls), type + " " + b.key + " cannot be reached");
      for (const o of bots) if (o !== b) assert(distance(o.goal, b.goal) >= o.radius + b.radius - 1e-6, type + " overlap");
    }
  }
});

// The places to rest for residents without a session: on every PC they are
// free of furniture, reachable from the door and apart from each other and
// from every place of work.
test("the places to rest are free of furniture, reachable and apart, on every PC", () => {
  for (const opts of [{}, { small: true }, { pc: "laptop" }]) {
    const plan = layout(snapshot(0, opts));
    const walls = plan.blocks.map((r) => grow(r, 0.74));
    const all = Object.values(plan.slots).flat();
    for (const p of plan.slots.lounge) {
      assert(inside(p), "outside the room");
      assert(!walls.some((w) => crosses(p, p, w)), "inside furniture");
      assert(shortest(DOOR, p, walls), "cannot be reached");
      for (const q of all) if (q !== p) assert(distance(p, q) >= 1.484 - 1e-9, "too close: " + p + " and " + q);
    }
  }
});

test("six at rest take the sofa and then the floor, and block no way", () => {
  for (const opts of [{}, { small: true }, { pc: "laptop" }]) {
    const plan = layout(snapshot(0, opts)), walls = plan.blocks.map((r) => grow(r, 0.74));
    const bots = [];
    for (let i = 0; i < 6; i++) {
      const b = { radius: 0.742, pos: [...DOOR], goal: [...DOOR] };
      bots.push(b);
      assign(b, "lounge", bots, plan, walls);
      assert((i < 3 ? plan.slots.rest : plan.slots.lounge).includes(b.goal), "resident " + i);
    }
    // With all six places on the floor taken, all work stays within reach.
    const discs = plan.slots.lounge.map((p) => [p, 0.742]);
    const goals = Object.entries(plan.slots).filter(([k]) => k !== "lounge").flatMap(([, v]) => v);
    for (const g of goals) assert(shortest(DOOR, g, walls, discs.filter(([p]) => distance(p, g) >= 1.484)), "blocked: " + g);
  }
});

test("finished sessions use separate sofa seats", () => {
  const d = snapshot(0), plan = layout(d), walls = plan.blocks.map((w) => grow(w, 0.74)), bots = [];
  const sessions = ["claude:1", "codex:2", "opencode:3"].map((key) => ({
    ...d.sessions[0], key, steps: [{ kind: "finished", at_ms: 0, count: 1 }]
  }));
  for (const s of sessions) {
    assert.equal(place(s), "rest");
    const b = { radius: 0.742 };
    bots.push(b);
    assign(b, place(s), bots, plan, walls);
    assert(plan.slots[place(s)].includes(b.goal));
  }
  assert.equal(new Set(bots.map((b) => b.goal)).size, 3);
});

import {readings} from "./readings.js";
test("the boards on the wall never take each other's units", () => {
  const d = snapshot(4), seen = [];
  const note = (unit) => (slot) => { seen.push([slot, unit]); return unit; };
  const say = { pct: note("pct"), gb: note("gb"), rate: note("rate") };
  for (const id of ["Processor", "Memory", "Internet"]) readings(d, id, say);
  for (const [slot, unit] of seen) for (const [other, u] of seen) assert(slot !== other || unit === u, slot + " is " + unit + " and " + u);
});
test("wall and phone rank apps and agents by their own units", () => {
  const d = snapshot(4);
  d.sessions[0].project = "Cirrus";
  const memory = readings(d, "Memory");
  assert.equal(memory.total, "43 GB");
  assert.deepEqual(memory.rows.map(r => r.kind), ["Agent", "App", "App"]);
  assert.deepEqual(memory.rows.map(r => r.amount), ["10 GB", "10 GB", "9 GB"]);
  assert.equal(readings(d, "Internet").rows[0].owner.session, d.sessions[1].key);
  assert.equal(readings(d, "Processor").rows.find(r => r.owner.program === "Cirrus").kind, "App");
});

import { signs, tint } from "./room/servers.js";
import { bead } from "./room/beads.js";
import { fillOf, almost, beadRate, beadCount, beadSpeed, WAY, channel, storageLines, cause } from "./room/storage.js";
import { heatLevel, heatColor } from "./room/heat.js";
import { cellsLit, stateInfo, marks } from "./room/battery.js";
test("heat glows from 60 °C, full at 90 and null stays cold", () => {
  assert.equal(heatLevel(null), 0);
  assert.equal(heatLevel(30), 0);
  assert.equal(heatLevel(60), 0);
  assert.equal(heatLevel(90), 1);
  assert.equal(heatLevel(120), 1);
  assert.equal(heatColor(0), "#5e1206");
  assert.equal(heatColor(1), "#ffb545");
  const busy = snapshot(0, { scene: "busy" });
  assert(busy.cpu.slowed);
  assert(busy.cpu.temperature_c > 85);
  for (const g of busy.gpus) assert(g.slowed);
  const quiet = snapshot(0, { scene: "quiet" });
  assert.equal(quiet.cpu.slowed, false);
  assert(quiet.cpu.temperature_c < 60);
});
test("battery cells, words and marks", () => {
  assert.equal(cellsLit(0), 0);
  assert.equal(cellsLit(0.64), 6);
  assert.equal(cellsLit(1), 9);
  const d = snapshot(0, { pc: "laptop" });
  assert.equal(stateInfo(d.battery).sub, "95 min left");
  assert.equal(marks(d.battery).length, 3);
});
test("signs cap at eight named plus one overflow, tint fades left-running", () => {
  const servers = Array.from({ length: 12 }, (_, i) => ({ name: "s" + i, port: i, owner: {}, confidence: "certain",
  session_over: i === 3 }));
  const list = signs(servers);
  assert.equal(list.length, 9);
  assert.equal(list[8].over, 4);
  assert.equal(list[8].s, null);
  assert.equal(signs(servers.slice(0, 8)).length, 8);
  const d = snapshot(0);
  const certain = tint(d, { owner: { session: d.sessions[0].key }, confidence: "certain" });
  assert.equal(certain.color, "#ff7735");
  const over = tint(d, { owner: { session: d.sessions[0].key }, confidence: "certain", session_over: true });
  assert.notEqual(over.color, certain.color);
  assert.equal(tint(d, { owner: { session: d.sessions[2].key }, confidence: "likely" }).stripe, true);
});
test("the fill bar turns amber at ninety and the sign says almost full", () => {
  assert.equal(fillOf(5e11, 1e12), 0.5);
  assert.equal(fillOf(2e12, 1e12), 1);
  assert.equal(fillOf(0, 0), 0);
  assert.equal(almost(fillOf(0.89e12, 1e12)), false);
  assert.equal(almost(fillOf(0.9e12, 1e12)), true);
  assert.equal(almost(fillOf(1e12, 1e12)), true);
});

test("beads and their way come from the traffic, and nothing from a fault", () => {
  assert.equal(beadRate(0), 0);
  assert.equal(beadCount(0), 0);
  assert.equal(beadSpeed(0), 0.05);
  assert.equal(beadRate(NaN), 0);
  assert.equal(beadCount(NaN), 0);
  assert.equal(beadSpeed(NaN), 0.05);
  assert.equal(beadCount(-5), 0);
  assert(beadCount(1e6) > beadCount(1e3));
  assert.equal(beadCount(1e6), 4);
  assert(beadSpeed(1e6) > beadSpeed(1e3));
  // Reading leaves the drive and writing enters it: opposite ways.
  assert.equal(WAY.read, 1);
  assert.equal(WAY.write, -1);
});

test("the light has room between the word and the speed, with one to four drives", () => {
  for (const pc of [{}, { pc: "laptop" }, { small: true }]) for (let n = 1; n <= 4; n++) {
    const d = snapshot(0, pc);
    d.drives = Array.from({ length: n }, () => d.drives[0]);
    for (const { w } of layout(d).front.drives) {
      const run = channel(w - .22);
      assert(run.to - run.from > .4, n + " drives, " + w + " wide");
      // The speed stands beside the light, or above it.
      assert(run.narrow ? run.rows.read_per_s.lane > run.rows.read_per_s.text : run.to <= w - .22 - 1.5);
    }
  }
});

test("beads do not jump when the traffic changes", () => {
  const places = [];
  const mesh = { setMatrixAt: (_, m) => places.push(m.elements[12]), setColorAt() {} };
  const lane = { path: { getPoint: (q) => ({ x: q, y: 0, z: 0, isVector3: true }) }, off: 0, ease: 5, v: 1 };
  const at = (t, speed) => bead(mesh, lane, 0, 1 / 60, t, false, 1, 1, null, speed);
  at(3600, .3);
  at(3600.02, .31);
  assert(Math.abs(places[1] - places[0]) < .02, places.join(" to "));
});

test("the storage board falls back to the whole PC's read and write", () => {
  const d = snapshot(0);
  const rows = storageLines(d, { rate: (slot, v) => v });
  assert.equal(rows.length, 3);
  assert.equal(rows[0].label, d.sessions[0].project);
  const empty = { ...d, disk: [] };
  const fallback = storageLines(empty, { rate: (slot, v) => v });
  assert.deepEqual(fallback.map((r) => r.word), ["Read", "Write"]);
  assert.equal(fallback[0].amount, d.drives.reduce((n, v) => n + v.read_per_s, 0));
  assert.equal(fallback[1].amount, d.drives.reduce((n, v) => n + v.written_per_s, 0));
});

test("a drive unit is built for one to four drives of both kinds", () => {
  for (const n of [1, 2, 3, 4]) {
    const d = snapshot(0, { scene: "busy" });
    const plan = layout({ ...d, drives: d.drives.slice(0, n) });
    const { drives } = plan.front;
    assert.equal(drives.length, n);
    for (const { x, w } of drives) assert(w > 1 && x - w / 2 > -13 && x + w / 2 < 13);
  }
  for (const scene of ["normal", "quiet", "busy", "laptop"]) {
    const d = snapshot(0, { scene, pc: scene === "laptop" ? "laptop" : "" });
    for (const v of d.drives) assert(["ssd", "hdd"].includes(v.kind));
  }
});

import { workingPose } from "./robots/stations.js";
test("work poses face furniture, leaving the backpack facing the aisle", () => {
  const {slots} = layout(snapshot());
  for (const type of ["files", "online", "thinking"]) {
    for (const slot of slots[type]) for (const scale of [1, .64]) {
      const pose = workingPose(type, slot, scale, 0);
      assert(Math.cos(pose.yaw) < -.9);
      if (type === "online") {
        const reach = pose.z - (-1.18);
        assert(reach >= scale * .3 && reach <= scale * .75);
        assert(Math.abs(pose.lift + 1.45 * scale - 1.4) < .1);
      }
    }
  }
  // The command desks face away from the camera on the far row and towards
  // it on the near row; each pose stands within reach of its desk edge.
  for (const slot of slots.command) for (const scale of [1, .64]) {
    const pose = workingPose("command", slot, scale, 0);
    const helper = scale < 1;
    if (slot[1] > 3) {
      assert(Math.cos(pose.yaw) < -.9);
      const edge = 4.15;
      const reach = pose.z - edge;
      assert(reach >= scale * .3 && reach <= scale * .75);
    } else {
      assert(Math.cos(pose.yaw) > .9, "the new row faces the camera");
      const reach = 1.62 - pose.z;
      assert(reach >= scale * .3 && reach <= scale * .75);
    }
    assert(Math.abs(pose.lift + 1.45 * scale - 1.4) < .1 || (helper && Math.abs(pose.lift - .44) < .01));
  }
  assert(Math.cos(workingPose("waiting", slots.waiting[0], 1, Math.PI).yaw) > .95);
});

test("four computers with cards, six without, all in a sensible order", () => {
  const withCards = layout(snapshot(0));
  assert.equal(withCards.slots.command.length, 4);
  const without = layout(snapshot(0, { small: true }));
  assert.equal(without.slots.command.length, 6);
  // The island: two users with their backs to the camera, two facing it.
  const near = withCards.slots.command.filter(([, z]) => z < 3);
  const far = withCards.slots.command.filter(([, z]) => z > 3);
  assert.equal(near.length, 2);
  assert.equal(far.length, 2);
  assert.equal(new Set(near.map(([x]) => x)).size, 2);
  assert.equal(new Set(far.map(([x]) => x)).size, 2);
});

test("two robots meet and exchange places in the aisle behind the island", () => {
  const { blocks } = layout(snapshot(0));
  const walls = blocks.map((r) => grow(r, 0.74));
  const bots = [{ pos: [-4.4, 0.13], goal: [-1.75, 0.13], radius: 0.742 }, { pos: [-1.75, 0.13], goal: [-4.4, 0.13], radius: 0.742 }];
  for (let i = 0; i < 900; i++) {
    advance(bots, walls, 1 / 60);
    assert(distance(...bots.map((b) => b.pos)) >= 1.484 - 1e-6);
    for (const b of bots) assert(!walls.some((w) => crosses(b.pos, b.pos, w)));
  }
  for (const b of bots) assert(distance(b.pos, b.goal) < 0.01, JSON.stringify(bots));
});

import {intensity, meter} from "./lights.js";
test("follow uses owner identity, never colour or a shared connection", () => {
  const d = snapshot(), session = d.usage[0].owner, app = d.usage[5].owner;
  const cells = memory(d, 64);
  assert.equal(intensity(session, cells[0].owner), 1);
  assert(intensity(session, cells[10].owner) < .1);
  assert.equal(intensity(d.usage[2].owner, cells[18].owner), 1);
  assert.equal(intensity(null, undefined), 1);
  const shared = d.gpus[1].users[0];
  const ring = meter(d, 64, 1, [[shared, 1]]);
  assert(shared.shared_with.includes(session.session));
  assert(intensity(session, ring[0].owner) < .1);
  assert.equal(intensity(app, ring[0].owner), 1);
  assert(intensity(app, cells[25].owner) < .1);
  assert(intensity(session, undefined) < .1);
  assert.equal(intensity(session, d.network.programs[0].owner), 1);
});

import {screenOwner} from "./readings.js";
test("wall picks follow the displayed rankings and leave totals selectable", () => {
  for (const id of ["Processor", "Memory", "Internet"]) {
    const {rows} = readings(snapshot(), id);
    assert.equal(screenOwner(id, rows, {x:.2,y:.5}), undefined);
    for (const [i,y] of [.78,.5,.22].entries()) {
      assert.deepEqual(screenOwner(id, rows, {x:.6,y}), rows[i].owner);
    }
  }
});

import { boardLayout } from "./room/servers.js";

test("server overflow prioritises abandoned listeners and preserves click indices", () => {
  const d = snapshot(0,{scene:"busy",servers:true});
  assert.equal(signs(d.servers).at(-1).over,2);
  const width = layout(d).front.board.w - .22;
  const cells = boardLayout(d.servers,width);
  assert.equal(cells.length,8);
  assert.equal(cells[0].s.session_over,true);
  assert.equal(new Set(cells.map(c => [c.x,c.y].join())).size,8);
  for (const c of cells) {
    assert.equal(d.servers[c.i],c.s);
    assert(c.x+c.w <= width+1e-6 && c.y+c.h <= 1.98+1e-6);
  }
  assert.deepEqual(boardLayout([],width),[]);
});

test("front instruments clear one another and shadow only installed cards", () => {
  for (const servers of [false, true]) for (const options of [{},{scene:"busy"},{scene:"quiet"},{pc:"laptop"},{small:true}]) {
    const d = snapshot(0,{...options,servers});
    const {contacts,front:{meter,drives,board,battery}} = layout(d);
    assert.equal(contacts.filter(([,z]) => z < 7.5).length,2*d.gpus.length);
    const objects = [meter,...drives,...(board ? [board] : [])];
    let edge = -13;
    for (const {x,w} of objects) {
      assert(x-w/2 > edge && w > 2);
      edge = x+w/2;
    }
    assert(edge < 13);
    if (!servers) {
      assert.equal(board, null);
      const rightEdge = battery ? battery.x + 1.36 : edge;
      assert(Math.abs((meter.x - meter.w / 2) + rightEdge) < 0.05, "front group should be centred");
    }
    if (drives.length > 1) assert.equal(d.drives[1].name,"Drive 2");
  }
});

test("battery estimates are likely and internet uses session colours", () => {
  const d = snapshot(0,{pc:"laptop"});
  assert(marks(d.battery).every(m=>m.confidence==="likely"));
  for (const row of readings(d,"Internet").rows) {
    const index = d.sessions.findIndex(s=>s.key===row.owner.session);
    assert.equal(row.color,index<0 ? "#f1f8ff" : palette[index]);
  }
});

test("the door opens onto a clear turn and spare stands leave the entrance aisle free", () => {
  for (const opts of [{}, { small: true }, { pc: "laptop" }]) {
    const { blocks, stands } = layout(snapshot(0, opts));
    const walls = blocks.map((b) => grow(b, 0.74));
    const occupied = Object.values(stands).flat().map((p) => [p, 1.484]);
    const path = shortest(DOOR, [4, 0.8], walls, occupied);
    assert(path);
    assert(path[0][1] > DOOR[1] + 0.5);
    assert(Math.abs(path[0][0] - DOOR[0]) < 0.3);
  }
});

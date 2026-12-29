// The household as the page runs it: readings go through the residents, and
// the robots walk, frame after frame.
import { test } from "node:test";
import assert from "node:assert/strict";
import { residents } from "./residents.js";
import { household, hidden } from "./robots/household.js";
import { assign } from "./robots/stations.js";
import { activeHelper } from "./robots/crew.js";
import { seedOf } from "./robots/poses.js";
import { layout } from "./layout.js";
import { grow, crosses, distance } from "./robots/paths.js";
import { DOOR } from "./room/door.js";
import { snapshot } from "./dev/made-up.js";

const AGENTS = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"];
const work = (key, activity = "command", kind = "ran_command") => ({ key, project: "Quarry", activity, helpers: [],
  steps: [{ kind, count: 1, at_ms: 0 }] });

function room({ instant = false, opts = {} } = {}) {
  const plan = layout(snapshot(0, opts)), walls = plan.blocks.map((r) => grow(r, 0.74)), bots = [], res = residents();
  const create = (r) => {
    const b = { key: r.key, agent: r.agent, radius: 0.742, seed: seedOf(r.key), helper: false };
    bots.push(b);
    return b;
  };
  const house = household({ bots, plan, walls, instant, create });
  const self = { plan, bots, t: 0, watch: null, calm: false, frames: 0, close: 0,
    // Only one that was stuck comes closer, until both have room again.
    squeezed: (a, b) => a.keep < 1 || b.keep < 1,
    get: (key) => bots.find((b) => b.key === key),
    // One reading a second, sixty frames in between.
    run(seconds, sessions = [], agents = AGENTS, open = []) {
      for (let i = 0; i < seconds; i++) {
        const view = res.reconcile({ at_ms: self.t * 1000, sessions, agents: agents.map((agent) => ({ agent, is_open: open.includes(agent) })) });
        house.update({ sessions, residents: view.bots, arrived: view.arrived });
        for (let f = 0; f < 60; f++) {
          self.t += 1 / 60;
          house.step(1 / 60, self.t, { calm: self.calm });
          for (const b of [...bots]) if (b.done) bots.splice(bots.indexOf(b), 1);
          self.frames++;
          for (const b of bots) {
            assert(!walls.some((w) => crosses(b.pos, b.pos, w)), b.key + " in furniture");
            for (const o of bots) if (o !== b && !hidden(o) && !hidden(b)) {
              const d = distance(o.pos, b.pos);
              assert(d >= 1.484 - 1e-6 || self.squeezed(b, o), b.key + " runs into " + o.key + " at " + self.t);
              if (d < 1) self.close++;
            }
          }
          self.watch?.();
        }
      }
    } };
  return self;
}
const there = (b) => distance(b.pos, b.goal) < 0.01;

test("only three idle robots walk in and all sit on the sofa", () => {
  const r = room();
  r.run(12);
  assert.equal(r.bots.length, 3);
  for (const b of r.bots) assert(there(b) && b.vis === 1, b.key + " is not there");
  assert.equal(r.bots.filter((b) => r.plan.slots.rest.includes(b.goal)).length, 3);
});

test("six residents and eight guests in a row through the door, on every PC", () => {
  for (const opts of [{ scene: "busy" }, { small: true }, { pc: "laptop" }]) {
    const r = room({ opts });
    r.run(8);
    const all = Array.from({ length: 14 }, (_, i) => work(AGENTS[i % 6] + ":" + i,
      ["command", "files", { online: "search" }, "thinking", "waiting", "command", { online: "page" }][i % 7], i % 7 === 5 ? "finished" : "ran_command"));
    r.run(45, all);
    assert.equal(r.bots.length, 14);
    for (const b of r.bots) assert(there(b), b.key + " stands at " + b.pos + " and wants to " + b.goal);
  }
});

test("after a reload, and with reduced motion, everybody is there at once", () => {
  const r = room({ instant: true });
  r.run(1, [work("claude:a")]);
  assert.equal(r.bots.length, 4);
  for (const b of r.bots) assert(there(b));
});

test("a resident gets up from the sofa for a session that has finished", () => {
  const r = room({ instant: true });
  r.run(1);
  const done = ["hermes:1", "grok:2", "antigravity:3"].map((key) => work(key, "command", "finished"));
  r.run(20, done);
  for (const s of done) {
    const b = r.bots.find((o) => o.s === s);
    assert(there(b) && r.plan.slots.rest.includes(b.goal), s.key + " has no seat");
  }
  for (const key of ["claude", "codex", "opencode"]) assert.equal(r.get(key), undefined);
});

test("opening an agent gives it priority for a seat", () => {
  const r = room({ instant: true });
  r.run(1);
  assert(r.plan.slots.rest.includes(r.get("claude").goal));
  r.run(12, [], AGENTS, ["grok"]);
  assert(r.plan.slots.rest.includes(r.get("grok").goal));
  r.run(8);
  assert(r.plan.slots.rest.includes(r.get("claude").goal));
});

test("an agent that goes and comes back is not left standing in the door", () => {
  const r = room({ instant: true });
  r.run(1);
  r.run(4, [], AGENTS.slice(1));
  assert.equal(r.get("claude").type, "door");
  r.run(12, [work("claude:back")]);
  assert(there(r.get("claude")) && distance(r.get("claude").pos, DOOR) > 2);
  r.run(20, [], AGENTS.slice(1));
  assert.equal(r.get("claude"), undefined);
});

test("a guest leaves through the door, and its session gets it back within ten seconds", () => {
  const r = room({ instant: true });
  const two = [work("claude:a"), work("claude:b", "files")];
  r.run(12, two);
  const guest = r.bots.find((b) => b.s === two[1]);
  r.run(7, two.slice(0, 1));
  assert.equal(guest.type, "door");
  r.run(12, two);
  assert.equal(guest.s, two[1]);
  assert(there(guest) && guest.vis === 1 && guest.type === "files");
  r.run(25, two.slice(0, 1));
  assert(!r.bots.includes(guest));
});

test("the small life: rare, one at a time, one walker at most, and nobody gets stuck", () => {
  const r = room({ instant: true }), kinds = new Set();
  let before = null, began = 0, walks = 0, wasWalking = false;
  r.watch = () => {
    const busy = r.bots.filter((b) => b.life);
    assert(busy.length <= 1, "two at once");
    const walking = r.bots.filter((b) => !there(b));
    assert(walking.length <= 1, "two walk");
    if (walking.length && !wasWalking) walks++;
    wasWalking = walking.length > 0;
    if (busy[0]?.life && busy[0].life !== before) { began++; kinds.add(busy[0].life.kind); }
    before = busy[0]?.life ?? null;
  };
  r.run(1800);
  for (const kind of ["head", "stretch", "book"]) assert(kinds.has(kind), "never: " + kind);
  assert(walks > 20, "they walk " + walks + " times in half an hour");
  assert(began < 600, "too restless: " + began);
  r.watch = null;
  r.calm = true;
  r.run(30);
  const places = r.plan.slots.rest;
  for (const b of r.bots) assert(!b.life && places.includes(b.goal), b.key + " is stuck at " + b.goal);
});

// As on a real PC, a change now and then; and far wilder than any.
for (const [pace, rounds, limit] of [[60, 60, 0.03], [10, 200, 0.1]]) test("sessions come and go every " + pace + " s: everybody arrives, and nobody is left over", () => {
  let seed = Number(process.env.SEED) || 7;
  const random = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const r = room({ opts: { scene: "busy" } }), late = new Map();
  let sessions = [], n = 0;
  for (let i = 0; i < rounds; i++) {
    if (random() < 0.5) sessions = sessions.filter(() => random() > 0.3);
    if (sessions.length < 6 && random() < 0.6) sessions = [...sessions, work(AGENTS[Math.floor(random() * 6)] + ":" + n++,
      ["command", "files", { online: "search" }, "thinking", "waiting"][Math.floor(random() * 5)], random() < 0.2 ? "finished" : "ran_command")];
    const open = AGENTS.filter(() => random() < 0.2);
    for (let part = 0; part < pace; part += 10) {
    r.run(10, sessions, AGENTS, open);
    for (const b of r.bots) {
      // Ten seconds each, for as long as it wants to the same place.
      const last = late.get(b.key);
      late.set(b.key, there(b) ? null : last?.goal === String(b.goal) ? { ...last, n: last.n + 1 } : { goal: String(b.goal), n: 1 });
      assert(!(late.get(b.key)?.n > 2), b.key + " never arrives, " + i + " " + JSON.stringify(
        [b, ...r.bots.filter((o) => o !== b && distance(o.pos, b.pos) < 3)].map((o) => [o.key, o.type, o.pos, o.goal, o.late, o.keep, o.vis])));
    }
    }
    for (const s of sessions) assert.equal(r.bots.filter((b) => b.s === s).length <= 1, true);
  }
  r.run(40);
  if (process.env.SEED) console.log("close", pace, (100 * r.close / r.frames).toFixed(2) + "%");
  assert.equal(r.bots.length, 3);
  assert(r.close < r.frames * limit, "too close in " + r.close + " of " + r.frames + " frames");
});

test("residents grow and shrink only in the doorway, including a group departure", () => {
  const r = room(), arrived = new Set(), departed = new Set();
  r.watch = () => {
    for (const b of r.bots) {
      if (b.vis <= 0 || b.vis >= 1) continue;
      assert(distance(b.pos, DOOR) < 0.01, b.key + " fades in the open");
      (b.type === "door" ? departed : arrived).add(b.key);
    }
  };
  r.run(12);
  assert.equal(arrived.size, 3);
  r.run(30, [], []);
  assert.equal(departed.size, 3);
  assert.equal(r.bots.length, 0);
});

test("in the demo, an agent without a session stays open or closed, and rests", () => {
  for (const opts of [{}, { scene: "busy" }, { scene: "quiet" }, { pc: "laptop" }]) {
    const first = new Map(snapshot(0, opts).agents.map((a) => [a.agent, a.is_open]));
    for (let t = 1; t < 180; t++) {
      for (const a of snapshot(t, opts).agents) assert.equal(a.is_open, first.get(a.agent), `${a.agent} at ${t} s`);
    }
  }
});

test("nobody at rest strolls about while others work, or without a way through", () => {
  const busy = room();
  busy.run(30, [work("claude:1")]);
  const places = new Map(busy.bots.map((b) => [b.key, b.goal]));
  busy.run(300, [work("claude:1")]);
  for (const b of busy.bots) assert.equal(b.goal, places.get(b.key), b.key + " left its place");

  const free = room();
  free.run(30);
  let walked = 0, late = 0;
  free.watch = () => {
    walked += free.bots.filter((b) => !there(b)).length;
    late = Math.max(late, ...free.bots.map((b) => b.late ?? 0));
  };
  free.run(600);
  assert(walked > 0, "nobody ever strolls");
  assert(late < 6, "someone was on the way for " + late + " s");
});

test("a local model has a sofa seat, walks to the GPU and exits on handoff", () => {
  const plan = layout(snapshot(0)), bots = [];
  const house = household({ bots, plan, instant: true, walls: plan.blocks.map(r => grow(r, .74)),
    create(r) {
      const b = { key:r.key, radius:.742, seed:seedOf(r.key) };
      bots.push(b);
      return b;
    } });
  const agents = AGENTS.map(key => ({ key, state:"resting" }));
  const update = busy => house.update({ sessions:[], residents: [...agents, {
    key:"local", local:{busy}, state:busy ? "working" : "resting"
  }] });
  update(false);
  const model = bots.find(b => b.key === "local");
  assert.equal(bots.length, 3);
  assert(plan.slots.rest.includes(model.goal));
  update(true);
  assert(plan.slots.gpu.includes(model.goal));
  house.update({ sessions:[], residents:agents });
  assert.equal(model.type, "door");
});

test("extra robots take café seats and leave through the door when switched off", () => {
  const plan = layout(snapshot(0)), bots = [];
  const house = household({ bots, plan, instant: true, walls: plan.blocks.map(r => grow(r,.74)),
    create(r) {
      const b = {key:r.key, radius:.742, seed:seedOf(r.key)};
      bots.push(b);
      return b;
    } });
  const d = {sessions:[], residents:AGENTS.map(key => ({key,state:"resting"}))};
  house.update(d, true);
  assert.equal(bots.length,6);
  assert.equal(bots.filter(b=>b.type==="cafe").length,3);
  house.update(d, false);
  assert.equal(bots.filter(b=>b.type==="door").length,3);
  assert.equal(bots.filter(b=>b.type==="lounge").length,3);
});

test("seven robots reach the lounge from the door without standing in the desk aisle", () => {
  const plan = layout(snapshot(0)), bots = [];
  const walls = plan.blocks.map(r=>grow(r,.74));
  const house = household({bots, plan, walls, instant:false, create(r) {
    const b={key:r.key, radius:.742, seed:seedOf(r.key)};
    bots.push(b);
    return b;
  }});
  const d = {sessions:[], residents:[...AGENTS,"local"].map(key=>({key,state:"resting"}))};
  for(let i=0;i<60*24;i++) {
    if(i%60===0) house.update(d,true);
    house.step(1/60,i/60,{quiet:true});
  }
  assert.equal(bots.length,7);
  for(const b of bots) {
    assert(there(b),b.key+" "+b.pos+" to "+b.goal);
    assert([...plan.slots.rest,...plan.slots.cafe].includes(b.goal));
    assert(!walls.some(w=>crosses(b.goal,b.goal,w)));
  }
});

test("the waiting rug stays free for agents awaiting a response with extras on or off", () => {
  const plan = layout(snapshot(0));
  for (const extras of [true,false]) {
    const bots = [];
    const house = household({bots, plan, instant:true, walls:plan.blocks.map(r=>grow(r,.74)), create(r) {
      const b={key:r.key,radius:.742,seed:seedOf(r.key)};
      bots.push(b);
      return b;
    }});
    const session = work("codex:waiting","waiting","asked_user");
    house.update({sessions:[session],residents:AGENTS.map(key=>({key,state:key==="codex"?"working":"resting",
      s:key==="codex"?session.key:null}))},extras);
    for (const b of bots) {
      if (b.key==="codex") assert(plan.slots.waiting.includes(b.goal));
      else if (!plan.slots.rest.includes(b.goal)) assert(distance(b.goal,[-8.11,4.8])>2.74);
    }
  }
});

test("an arriving robot clears the door rug promptly while others walk out", () => {
  const plan = layout(snapshot(0, { pc: "laptop" }));
  const walls = plan.blocks.map((r) => grow(r, 0.74));
  for (const nOut of [1, 2, 3]) {
    for (let delay = 0; delay <= 300; delay += 10) {
      const bots = [];
      const house = household({
        bots, plan, walls, instant: true,
        create(r) {
          const b = { key: r.key, agent: r.agent, radius: 0.742, seed: seedOf(r.key), helper: false };
          bots.push(b);
          return b;
        }
      });
      const outKeys = ["claude", "hermes", "grok"].slice(0, nOut);
      house.update({ sessions: [], residents: outKeys.map((key) => ({ key, agent: key, state: "resting" })) }, true);
      house.update({ sessions: [], residents: [] }, true);
      let t = 0, spawnIn = null, leaveDoorIn = null;
      for (let f = 0; f < 60 * 30; f++) {
        t += 1 / 60;
        if (f === delay) {
          house.update({ sessions: [], residents: [{ key: "codex", agent: "codex", state: "resting" }], arrived: ["codex"] }, true);
        }
        house.step(1 / 60, t);
        for (const b of [...bots]) if (b.done) bots.splice(bots.indexOf(b), 1);
        const b2 = bots.find((b) => b.key === "codex");
        if (b2 && spawnIn === null) spawnIn = t;
        if (b2 && leaveDoorIn === null && distance(b2.pos, DOOR) > 2.5) leaveDoorIn = t;
      }
      assert(spawnIn !== null, `nOut=${nOut} delay=${delay}: codex never spawned`);
      assert(leaveDoorIn !== null, `nOut=${nOut} delay=${delay}: codex never cleared door rug`);
      assert(leaveDoorIn - spawnIn <= 3, `nOut=${nOut} delay=${delay}: stalled on rug for ${(leaveDoorIn - spawnIn).toFixed(2)}s`);
    }
  }
});

test("a slow first frame never spawns overlapping robots in the doorway", () => {
  const plan = layout(snapshot(0, { pc: "laptop" }));
  const walls = plan.blocks.map((r) => grow(r, 0.74));
  const bots = [];
  const house = household({
    bots, plan, walls, instant: false,
    create(r) {
      const b = { key: r.key, agent: r.agent, radius: 0.742, seed: seedOf(r.key), helper: false };
      bots.push(b);
      return b;
    }
  });
  const list = ["claude", "codex", "grok", "antigravity"].map((key) => ({ key, agent: key, state: "resting" }));
  house.update({ sessions: [], residents: list, arrived: list.map((r) => r.key) }, true);

  const spawnedAt = new Map();
  const clearedAt = new Map();
  const check = (t) => {
    const nearDoor = bots.filter((b) => b.type !== "door" && distance(b.pos, DOOR) < 1.484);
    assert(nearDoor.length <= 1, `t=${t.toFixed(2)}: multiple bots merged at door: ${nearDoor.map((b) => b.key).join(", ")}`);
    for (let i = 0; i < bots.length; i++) {
      const a = bots[i];
      if (!spawnedAt.has(a.key)) spawnedAt.set(a.key, t);
      if (!clearedAt.has(a.key) && distance(a.pos, DOOR) > 2.5) clearedAt.set(a.key, t);
      if (hidden(a)) continue;
      for (let j = i + 1; j < bots.length; j++) {
        const b = bots[j];
        if (hidden(b)) continue;
        assert(distance(a.pos, b.pos) >= 1.484 - 1e-6 || a.keep < 1 || b.keep < 1, `t=${t.toFixed(2)}: ${a.key} overlaps ${b.key}`);
      }
    }
  };

  // Cold WebGL frame 1 followed by a 0.85s shader-compile stall (dt clamped to 0.15 as in boot.js).
  house.step(0.016, 0.016);
  check(0.016);
  let t = 0.866;
  house.step(0.15, t);
  check(t);
  while (t < 15) {
    t += 1 / 60;
    house.step(1 / 60, t);
    check(t);
  }
  assert.equal(bots.length, 4);
  for (const b of bots) {
    assert(there(b), `${b.key} did not reach seat: pos=${b.pos} goal=${b.goal}`);
    const clear = clearedAt.get(b.key) - spawnedAt.get(b.key);
    assert(clear <= 3, `${b.key} took ${clear.toFixed(2)}s to clear the door rug`);
  }
});

test("resting helpers count toward sofa capacity so extra residents sit at cafe or leave", () => {
  const plan = layout(snapshot(0, {}));
  const walls = plan.blocks.map((r) => grow(r, 0.74));
  const makeFixture = (extras, pastime = "mix") => {
    const bots = [];
    const house = household({
      bots, plan, walls, instant: true,
      create(r) {
        const b = { key: r.key, agent: r.agent, radius: 0.742, seed: seedOf(r.key), helper: false };
        bots.push(b);
        return b;
      }
    });
    const session = {
      key: "codex:1",
      project: "Quarry",
      activity: "rest",
      steps: [{ kind: "finished", count: 1, at_ms: 0 }],
      helpers: [
        { id: "h1", activity: "rest", steps: [{ kind: "finished", count: 1, at_ms: 0 }] },
        { id: "h2", activity: "rest", steps: [{ kind: "finished", count: 1, at_ms: 0 }] }
      ]
    };
    const d = {
      sessions: [session],
      residents: [
        { key: "codex", agent: "codex", state: "working", s: "codex:1" },
        { key: "opencode", agent: "opencode", state: "open" },
        { key: "claude", agent: "claude", state: "open" }
      ],
      arrived: ["codex", "opencode", "claude"]
    };
    // Add the two resting helpers on the sofa just as crew.js does.
    for (const a of session.helpers) {
      const hb = { key: `${session.key}/${a.id}`, agent: "codex", radius: 0.475, seed: seedOf(a.id), helper: true, s: session, a, vis: 1 };
      bots.push(hb);
      assign(hb, "rest", bots, plan, walls);
    }
    house.update(d, extras, pastime);
    for (let f = 0; f < 60 * 25; f++) {
      house.step(1 / 60, f / 60);
      for (const b of [...bots]) if (b.done) bots.splice(bots.indexOf(b), 1);
    }
    return bots;
  };

  // Case A: extras off — open residents leave instead of standing in overflow.
  const withoutExtras = makeFixture(false);
  assert.equal(withoutExtras.find((b) => b.key === "opencode"), undefined, "opencode should leave when sofa is full and extras are off");
  assert.equal(withoutExtras.find((b) => b.key === "claude"), undefined, "claude should leave when sofa is full and extras are off");
  assert(withoutExtras.find((b) => b.key === "codex"), "finished session stays on sofa");
  for (const b of withoutExtras) {
    assert(!b.overflow, `${b.key} should not stand in overflow`);
  }

  // Case B: extras on — open residents move to cafe seats, never overflow.
  const withExtras = makeFixture(true, "mix");
  for (const key of ["opencode", "claude"]) {
    const b = withExtras.find((o) => o.key === key);
    assert(b, `${key} should remain in cafe when extras are on`);
    assert.equal(b.type, "cafe", `${key} should sit at cafe`);
    assert(!b.overflow, `${key} should not stand in overflow`);
  }

  // Finished helpers are filtered out by crew.js so they report back instead of occupying the sofa.
  assert.equal(activeHelper({ activity: "rest", steps: [{ kind: "finished", count: 1, at_ms: 0 }] }), false);
  assert.equal(activeHelper({ activity: "command", steps: [{ kind: "ran_command", count: 1, at_ms: 0 }] }), true);
});

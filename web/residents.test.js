// Who lives in the room: one resident per agent, guests for extra sessions.
// Every rule of the brief as a sequence of readings, then a day of them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { residents } from "./residents.js";

// One reading of the feed's agent and session lists.
const reading = (agents, sessions, at_ms = 0) => ({ agents, sessions, at_ms });
const open = (...agents) => agents.map((agent) => ({ agent, is_open: true }));
const shut = (...agents) => agents.map((agent) => ({ agent, is_open: false }));
const session = (key, over = {}) => ({ key, project: "P", activity: "thinking", since_ms: 0, seen_ms: 0, steps: [], helpers: [], ...over });
const keys = (view) => view.bots.map((b) => b.key).sort();
const byKey = (view, key) => view.bots.find((b) => b.key === key);

test("one resident per agent, the same robot while the page is open", () => {
  const res = residents();
  let view = res.reconcile(reading(open("claude", "codex"), []));
  assert.deepEqual(keys(view), ["claude", "codex"]);
  assert.equal(view.bots.every((b) => !b.guest), true);
  // The agent order of the readings never changes who is who.
  view = res.reconcile(reading(shut("codex", "claude"), []));
  assert.deepEqual(keys(view), ["claude", "codex"]);
  // A new agent in the list walks in; the old one stays.
  view = res.reconcile(reading(shut("claude", "codex", "hermes"), []));
  assert.deepEqual(keys(view), ["claude", "codex", "hermes"]);
  assert.deepEqual(view.arrived, ["hermes"]);
});

test("a session is taken by its free resident, else a guest comes in", () => {
  const res = residents();
  res.reconcile(reading(open("claude"), [session("claude:1")]));
  let view = res.reconcile(reading(open("claude"), [session("claude:1")]));
  assert.equal(byKey(view, "claude").s, "claude:1");
  // A second session of the same agent: the resident is busy, a guest takes it.
  view = res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  const guest = view.bots.find((b) => b.guest);
  assert(guest, "no guest for the second session");
  assert.equal(guest.s, "claude:2");
  assert.equal(byKey(view, "claude").s, "claude:1");
  // Another agent's session waits for its own resident, not for a guest.
  view = res.reconcile(reading(open("claude", "codex"), [session("claude:1"), session("claude:2"), session("codex:3")]));
  assert.equal(byKey(view, "codex").s, "codex:3");
  assert.equal(view.bots.filter((b) => b.guest).length, 1);
});

test("a session leaves: the resident rests, the guest walks out", () => {
  const res = residents();
  res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  let view = res.reconcile(reading(open("claude"), [session("claude:1")]));
  // The guest of claude:2 is on its way out but kept for ten seconds.
  assert.equal(view.bots.filter((b) => b.guest).length, 1);
  assert.equal(byKey(view, "claude").s, "claude:1");
  assert.equal(view.bots.find((b) => b.guest).s, null);
  view = res.reconcile(reading(open("claude"), [session("claude:1")], 11000));
  assert.equal(view.bots.filter((b) => b.guest).length, 0, "the guest left after ten seconds");
  // A resident with its session gone rests.
  const res2 = residents();
  res2.reconcile(reading(shut("claude"), [session("claude:1")]));
  view = res2.reconcile(reading(shut("claude"), []));
  assert.equal(byKey(view, "claude").s, null);
  assert.equal(byKey(view, "claude").state, "resting");
});

test("a robot never changes its session while it has one, and nobody swaps", () => {
  const res = residents();
  res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  // claude:1 ends, claude:2 has a guest; the resident is free now but does not swap.
  let view = res.reconcile(reading(open("claude"), [session("claude:2")]));
  assert.equal(view.bots.find((b) => b.guest).s, "claude:2");
  assert.equal(byKey(view, "claude").s, null);
  // A third session of the agent: the resident is free, so it takes this one;
  // the guest keeps claude:2 and is not swapped out.
  view = res.reconcile(reading(open("claude"), [session("claude:2"), session("claude:3")]));
  assert.equal(view.bots.filter((b) => b.guest).length, 1);
  assert.equal(view.bots.find((b) => b.guest).s, "claude:2");
  assert.equal(byKey(view, "claude").s, "claude:3");
});

test("a session that comes back within ten seconds keeps its robot", () => {
  const res = residents();
  res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  const guestKey = res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")])).bots.find((b) => b.guest).key;
  res.reconcile(reading(open("claude"), [session("claude:1")], 1000));
  // Back within ten seconds: the same guest, not a new one.
  let view = res.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")], 6000));
  assert.equal(view.bots.find((b) => b.guest).key, guestKey);
  assert.equal(view.arrived.length, 0, "the guest never left, so nobody arrived");
  // A resident likewise: its session ends and returns within ten seconds.
  const res2 = residents();
  res2.reconcile(reading(open("claude"), [session("claude:1")]));
  res2.reconcile(reading(open("claude"), [], 1000));
  view = res2.reconcile(reading(open("claude"), [session("claude:1")], 5000));
  assert.equal(byKey(view, "claude").s, "claude:1");
  // After ten seconds the guest is gone and a new one comes in.
  const res3 = residents();
  res3.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  res3.reconcile(reading(open("claude"), [session("claude:1")], 1000));
  view = res3.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")], 12000));
  assert.equal(view.bots.filter((b) => b.guest).length, 1);
  assert(view.arrived.length >= 1, "a new guest arrived after the window");
});

test("an agent gone for three readings leaves, and a new one walks in", () => {
  const res = residents();
  res.reconcile(reading(open("claude", "codex"), [session("claude:1")]));
  // Two readings without codex: it stays.
  res.reconcile(reading(open("claude"), [session("claude:1")], 1000));
  res.reconcile(reading(open("claude"), [session("claude:1")], 2000));
  let view = res.reconcile(reading(open("claude"), [session("claude:1")], 3000));
  assert.equal(byKey(view, "codex"), undefined, "codex left after three readings");
  assert.deepEqual(view.left, ["codex"]);
  // Back in the list: it walks in again.
  view = res.reconcile(reading(open("claude", "codex"), [session("claude:1")], 3000));
  assert.deepEqual(view.arrived, ["codex"]);
  // An agent with a session is never counted away.
  const res2 = residents();
  res2.reconcile(reading(open("claude"), [session("claude:1")]));
  for (let t = 1; t <= 5; t++) res2.reconcile(reading([], [session("claude:1")], t * 1000));
  assert.equal(byKey(res2.reconcile(reading([], [session("claude:1")], 6000)), "claude").s, "claude:1");
});

test("at the beginning those with a session walk in first", () => {
  const res = residents();
  const view = res.reconcile(reading(open("claude", "codex", "hermes"), [session("hermes:1")]));
  assert.deepEqual(view.arrived, ["hermes", "claude", "codex"]);
  // A guest of a session walks in with it, before the resting ones.
  const res2 = residents();
  res2.reconcile(reading(open("claude"), [session("claude:1")]));
  const view2 = res2.reconcile(reading(open("claude"), [session("claude:1"), session("claude:2")]));
  assert.equal(view2.arrived.length, 1);
  assert.equal(view2.bots.find((b) => b.guest).key, view2.arrived[0]);
});

test("resting and open are the two states without a session", () => {
  const res = residents();
  let view = res.reconcile(reading([...shut("claude"), ...open("hermes")], []));
  assert.equal(byKey(view, "claude").state, "resting");
  assert.equal(byKey(view, "hermes").state, "open");
  // Open with a session is working, like any other.
  view = res.reconcile(reading(open("hermes"), [session("hermes:9")]));
  assert.equal(byKey(view, "hermes").state, "working");
  // The count for the header: every resident without a session.
  const res2 = residents();
  view = res2.reconcile(reading(shut("claude", "codex", "hermes", "grok"), [session("claude:1")]));
  assert.equal(view.resting, 3);
});

test("without an agents field only the agents of the sessions are there", () => {
  const res = residents();
  let view = res.reconcile(reading(undefined, [session("claude:1")]));
  assert.deepEqual(keys(view), ["claude"]);
  // The session ends: nothing is left of the agent.
  view = res.reconcile(reading(undefined, []));
  assert.deepEqual(keys(view), []);
  // A second session of the agent still gets a guest.
  res.reconcile(reading(undefined, [session("claude:1"), session("claude:2")]));
  view = res.reconcile(reading(undefined, [session("claude:1"), session("claude:2")]));
  assert.equal(view.bots.length, 2);
});

test("an empty room is empty, and the card's condition is said", () => {
  const res = residents();
  let view = res.reconcile(reading([], []));
  assert.deepEqual(view.bots, []);
  assert.equal(view.empty, true);
  view = res.reconcile(reading(shut("claude"), []));
  assert.equal(view.empty, false);
  view = res.reconcile(reading([], [session("claude:1")], 1000));
  assert.equal(view.empty, false);
});

// A day of random readings, seeded: the invariants of the room hold.
test("a day of random readings never breaks who is who", () => {
  const res = residents();
  let seed = 7;
  const random = () => (seed = Math.imul(1664525, seed) + 1013904223 >>> 0) / 2 ** 32;
  const agents = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"];
  let now = 0;
  for (let i = 0; i < 10000; i++) {
    now += 1000;
    const list = agents.filter(() => random() < 0.75).map((agent) => ({ agent, is_open: random() < 0.5 }));
    const sessions = [];
    for (const { agent } of list) if (random() < 0.4) sessions.push(session(agent + ":" + Math.floor(random() * 4)));
    // Sessions may also belong to agents outside the list.
    if (random() < 0.2) sessions.push(session("wren:" + Math.floor(random() * 3)));
    const view = res.reconcile(reading(list, sessions, now));
    // Never two robots for one session, and one session key at most per robot.
    const taken = new Map();
    for (const b of view.bots) {
      assert(b.s === null || typeof b.s === "string", "s is not a key at " + i);
      if (!b.s) continue;
      assert.equal(taken.has(b.s), false, "two robots for " + b.s + " at " + i);
      taken.set(b.s, b.key);
    }
    // Never more than one resident per agent.
    const agentsSeen = new Set();
    for (const b of view.bots) {
      if (b.guest) continue;
      assert.equal(agentsSeen.has(b.agent), false, "two residents of " + b.agent + " at " + i);
      agentsSeen.add(b.agent);
    }
    // Helpers are not robots of this module; memory stays small.
    assert(res.remembered() < 60, "memory grew at " + i + ": " + res.remembered());
    for (const k of keys(view)) assert(view.bots.filter((b) => b.key === k).length === 1);
  }
});

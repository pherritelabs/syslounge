import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { shaper, PALETTE } from "./live.js";
import { snapshot } from "./dev/made-up.js";

// One reading of the real feed: no disk, no servers, no slowed, no battery.by.
const reading = (over = {}) => ({
  version: 1, at_ms: 1000,
  machine: { cpu_name: "Atlas 28", fast_threads: [0, 1], memory_total: 16 * 2 ** 30 },
  memory_used: 0, threads: [], usage: [], gpus: [],
  cpu: { temperature_c: null, slowed: false },
  drives: [], battery: null,
  network: { received_per_s: 0, sent_per_s: 0, programs: [] },
  sessions: [], ...over
});
const session = (key, over = {}) => ({
  key, project: "P", activity: "thinking", since_ms: 0, seen_ms: 0, steps: [], helpers: [], ...over
});
const program = (owner, over = {}) => ({ owner, connections: 1, received_per_s: 0, sent_per_s: 0, ...over });

test("what is missing is filled in", () => {
  const d = shaper().shape(reading({
    gpus: [{ name: "Card 1", load: 0.2, memory_used: 1, memory_total: 2, temperature_c: null, watts: null, users: [] }],
    battery: { level: 0.5, state: "draining", watts: null, minutes_left: null }
  }));
  assert.deepEqual(d.disk, []);
  assert.deepEqual(d.servers, []);
  assert.equal(d.gpus[0].slowed, false);
  assert.deepEqual(d.battery.by, []);
  // A reading that already carries them keeps them.
  const kept = shaper().shape(reading({ disk: [{ owner: { program: "x" } }], servers: [{ name: "vite", port: 1 }] }));
  assert.equal(kept.disk.length, 1);
  assert.equal(kept.servers.length, 1);
});

test("eight colours, kept by the session, first free for a new one", () => {
  const sh = shaper();
  const keys = ["claude:a", "codex:b", "opencode:c", "grok:d"];
  let d = sh.shape(reading({ sessions: keys.map((key) => session(key)) }));
  assert.deepEqual(keys.map((key) => d.colors[key]), PALETTE.slice(0, 4));
  // The order of the sessions never moves a colour.
  d = sh.shape(reading({ sessions: [...keys].reverse().map((key) => session(key)) }));
  assert.deepEqual(keys.map((key) => d.colors[key]), PALETTE.slice(0, 4));
  // A session that goes frees its colour for the next one.
  d = sh.shape(reading({ sessions: keys.slice(1).map((key) => session(key)) }));
  assert.equal(d.colors["claude:a"], undefined);
  d = sh.shape(reading({ sessions: [session("hermes:e"), ...keys.slice(1).map(session)] }));
  assert.equal(d.colors["hermes:e"], PALETTE[0]);
  // Eight at once take all eight, and stay distinct.
  d = sh.shape(reading({ sessions: Array.from({ length: 8 }, (_, i) => session("agent:" + i)) }));
  const shown = Object.values(d.colors);
  assert.equal(shown.length, 8);
  assert.equal(new Set(shown).size, 8);
  assert.deepEqual(shown, PALETTE);
});

test("four drives and two cards at most, the first ones", () => {
  const drives = Array.from({ length: 5 }, (_, i) => ({ name: "D" + i, kind: "ssd", used: 1, total: 2, read_per_s: 0, written_per_s: 0 }));
  const gpus = Array.from({ length: 3 }, (_, i) => ({ name: "G" + i, load: 0, memory_used: 0, memory_total: 1, temperature_c: null, watts: null, users: [] }));
  const d = shaper().shape(reading({ drives, gpus }));
  assert.deepEqual(d.drives.map((v) => v.name), ["D0", "D1", "D2", "D3"]);
  assert.deepEqual(d.gpus.map((g) => g.name), ["G0", "G1"]);
});

const net = (programs, over = {}) => ({ received_per_s: 5, sent_per_s: 7, programs, ...over });
const prog = (name, recv) => program({ program: name }, { received_per_s: recv });
const shown = (d) => d.network.places.map((p) => p && p.owner.program);

test("four places in feed order, kept while among the first four", () => {
  const sh = shaper();
  const four = (at_ms, rates) => reading({ at_ms, network: net(rates.map(([name, recv]) => prog(name, recv))) });
  let d = sh.shape(four(0, [["a", 10], ["b", 20], ["c", 30], ["d", 40]]));
  assert.deepEqual(shown(d), ["a", "b", "c", "d"]);
  // The order of the traffic never shuffles the places of the first four.
  d = sh.shape(four(1000, [["a", 10], ["b", 100], ["c", 30], ["d", 40]]));
  assert.deepEqual(shown(d), ["a", "b", "c", "d"]);
  // The totals stay those of the PC.
  assert.equal(d.network.received_per_s, 5);
  assert.equal(d.network.sent_per_s, 7);
});

test("fewer than four programs leave the places empty", () => {
  const d = shaper().shape(reading({ network: net([prog("a", 1), prog("b", 2)]) }));
  assert.deepEqual(shown(d), ["a", "b", null, null]);
  const none = shaper().shape(reading({}));
  assert.deepEqual(shown(none), [null, null, null, null]);
});

test("a fifth needs 1.5 times the traffic for 5 seconds before it comes in", () => {
  const sh = shaper();
  const five = (at_ms, e) => reading({ at_ms, network: net([["a", 10], ["b", 20], ["c", 30], ["d", 40], ["e", e]].map(([n, r]) => prog(n, r))) });
  sh.shape(five(0, 0));
  // e passes d, so a falls out of the first four and waits to be replaced.
  sh.shape(five(1000, 11));
  for (const t of [2000, 3000, 4000, 5000, 6000, 7000]) sh.shape(five(t, 11));
  assert.deepEqual(shown(sh.shape(five(8000, 11))), ["a", "b", "c", "d"]);
  // Clearly more (1.5 times 10), held for five seconds: it takes the place.
  const sh2 = shaper();
  sh2.shape(five(0, 0));
  sh2.shape(five(1000, 41));
  for (const t of [2000, 3000, 4000, 5000]) sh2.shape(five(t, 41));
  assert.deepEqual(shown(sh2.shape(five(6000, 41))), ["e", "b", "c", "d"]);
  // Break the run: the five seconds start over from the next reading.
  const sh3 = shaper();
  sh3.shape(five(0, 0));
  sh3.shape(five(1000, 41));
  sh3.shape(five(2000, 41));
  const without = (at_ms) => reading({ at_ms, network: net([["a", 10], ["b", 20], ["c", 30], ["d", 40]].map(([n, r]) => prog(n, r))) });
  sh3.shape(without(3000));
  sh3.shape(without(4000));
  sh3.shape(without(5000));
  for (const t of [6000, 7000, 8000, 9000, 10000]) sh3.shape(five(t, 41));
  assert.deepEqual(shown(sh3.shape(five(11000, 41))), ["e", "b", "c", "d"]);
});

test("private numbers stay with the session", () => {
  const sh = shaper();
  const keys = ["claude:a", "codex:b", "opencode:c"];
  let d = sh.shape(reading({ sessions: keys.map(session) }));
  assert.deepEqual(hideNames(d).sessions.map((s) => s.project), ["Project 1", "Project 2", "Project 3"]);
  // Reordered and one gone: the numbers stay with the sessions.
  d = sh.shape(reading({ sessions: [session("codex:b"), session("claude:a")] }));
  assert.deepEqual(hideNames(d).sessions.map((s) => s.project), ["Project 2", "Project 1"]);
  // A new session takes the first free number, like its colour.
  d = sh.shape(reading({ sessions: [session("grok:d"), session("claude:a")] }));
  assert.deepEqual(hideNames(d).sessions.map((s) => s.project), ["Project 2", "Project 1"]);
  assert.equal(d.sessions[0].project, "P");
});

import { connection, summaryText, hideNames, liveSource } from "./feed.js";

test("tint reads the colours in the data and names every agent", () => {
  const d = shaper().shape(reading({ sessions: ["claude:a", "hermes:b", "grok:c", "wren:d"].map(session) }));
  assert.equal(tint(d, "claude:a"), "#ff7735");
  assert.equal(tint(d, "wren:d"), PALETTE[3]);
  assert.equal(tint(d, "codex:zz"), "#ecf5ff");
  assert.equal(agent({ key: "claude:a" }), "Claude");
  assert.equal(agent({ key: "codex:a" }), "Codex");
  assert.equal(agent({ key: "opencode:a" }), "OpenCode");
  assert.equal(agent({ key: "hermes:a" }), "Hermes");
  assert.equal(agent({ key: "grok:a" }), "Grok");
  assert.equal(agent({ key: "wren:d" }), "Wren");
});

test("the live states over time and events", () => {
  const c = connection();
  assert.equal(c.status(0), "connecting");
  assert.equal(summaryText(null, c.status(0), "Live"), "Connecting…");
  assert.deepEqual(c.reading(reading(), 1000), { kind: "draw" });
  assert.equal(c.status(1000), "live");
  assert.equal(c.status(8999), "live");
  // No reading for eight seconds, or an error: not connected.
  assert.equal(c.status(9001), "stale");
  c.error();
  assert.equal(c.status(9001), "stale");
  c.reading(reading(), 9500);
  assert.equal(c.status(9500), "live");
  // A version this page does not know is said, and nothing is drawn from it.
  assert.equal(c.reading({ ...reading(), version: 2 }, 9600).kind, "version");
  assert.equal(c.status(9600), "version");
  c.reading(reading(), 9700);
  assert.equal(c.status(9700), "live");
  assert.equal(summaryText(reading({ sessions: [session("claude:a")] }), c.status(9700), "Live"), "Live  ·  1 session");
  assert.equal(summaryText(reading({}), c.status(9700), "Live"), "Live  ·  No sessions");
  assert.equal(summaryText(reading({ sessions: [session("claude:a"), session("codex:b")] }), c.status(9700), "Live"), "Live  ·  2 sessions");
  assert.equal(summaryText(reading({ sessions: [session("claude:a"), { ...session("codex:b"), helpers: [{ id: "h" }] }] }), "live", "Live"), "Live  ·  2 sessions  ·  1 helper");
});

test("hardware that differs in three readings reloads, and the start resets it", () => {
  const c = connection();
  const two = reading({ drives: [{}, {}] });
  const three = reading({ drives: [{}, {}, {}] });
  c.reading(two, 0);
  assert.deepEqual(c.reading(three, 1000), { kind: "draw" });
  assert.deepEqual(c.reading(three, 2000), { kind: "draw" });
  assert.deepEqual(c.reading(three, 3000), { kind: "reload" });
  assert.deepEqual(c.reading(two, 4000), { kind: "draw" });
  assert.deepEqual(c.reading(three, 5000), { kind: "draw" });
  assert.deepEqual(c.reading(three, 6000), { kind: "draw" });
  assert.deepEqual(c.reading(three, 7000), { kind: "reload" });
});

import { cpu, name, tint, place, agent, size, shortCard, doing } from "./feed.js";
import { light, thread, memory, meter } from "./lights.js";
import { readings, screenOwner } from "./readings.js";
import { layout, frontLayout } from "./layout.js";
import { signs, boardLayout } from "./room/servers.js";
import { fillOf, almost, cause, beadRate, beadCount, beadSpeed, channel, storageLines } from "./room/storage.js";
import { cellsLit, marks } from "./room/battery.js";
import { heatLevel, heatColor } from "./room/heat.js";

// Nothing a piece computes may be NaN, whatever the reading holds.
const finite = (v, path) => {
  if (typeof v === "number") assert(Number.isFinite(v), path + " is " + v);
  else if (v && typeof v === "object") for (const [k, x] of Object.entries(v)) finite(x, path + "." + k);
};

function throughEveryPiece(d) {
  finite(d, "shape");
  for (const s of d.sessions) {
    finite(place(s), "place");
    finite(agent(s), "agent");
    finite(tint(d, s.key), "tint");
  }
  finite(cpu(d), "cpu");
  for (const u of d.usage) {
    finite(light(d, u), "light");
    finite(name(d, u.owner), "name");
  }
  d.threads.forEach((_, i) => finite(thread(d, i, 8), "thread" + i));
  finite(memory(d, 64), "memory");
  finite(meter(d, 8, 0.5, d.usage.slice(0, 3).map((u) => [u, u.memory_bytes / d.machine.memory_total])), "meter");
  for (const id of ["Processor", "Memory", "Internet", "Storage"]) {
    const { rows } = readings(d, id);
    finite(rows, "readings " + id);
    for (const [i, y] of [.78, .5, .22].entries()) finite(screenOwner(id, rows, { x: .6, y }), "screenOwner");
  }
  const plan = layout(d);
  finite(plan, "layout");
  finite(frontLayout(d), "front");
  finite(signs(d.servers), "signs");
  if (plan.front.board) finite(boardLayout(d.servers, plan.front.board.w - .22), "boardLayout");
  finite(d.battery ? marks(d.battery) : [], "marks");
  finite(cellsLit(0.5), "cellsLit");
  finite(cause(d, "read_per_s"), "cause");
  finite(fillOf(1, 2), "fillOf");
  finite(almost(0.9), "almost");
  finite(beadRate(1e6), "beadRate");
  finite(beadCount(NaN), "beadCount");
  finite(beadSpeed(NaN), "beadSpeed");
  finite(channel(4), "channel");
  finite(storageLines(d), "storageLines");
  finite(heatLevel(d.cpu.temperature_c), "heatLevel");
  finite(heatColor(heatLevel(d.cpu.temperature_c)), "heatColor");
  for (const type of ["command", "files", "online", "thinking", "waiting", "rest"]) {
    for (const slot of plan.slots[type]) finite(Object.values(workingPoseOf(type, slot)), "pose " + type);
  }
  return d;
}

import { workingPose } from "./robots/stations.js";
const workingPoseOf = (type, slot) => workingPose(type, slot, 1, 0);

test("the real reading of /brief/live.json goes through every piece", (t) => {
  const file = "/brief/live.json";
  if (!existsSync(file)) return t.skip("no live reading here");
  const d = throughEveryPiece(shaper().shape(JSON.parse(readFileSync(file, "utf8"))));
  assert.equal(d.version, 1);
  assert.deepEqual(d.disk, []);
  assert.deepEqual(d.servers, []);
  assert(d.sessions.length >= 1 && d.sessions.length <= 8);
  for (const g of d.gpus) assert.equal(typeof g.slowed, "boolean");
});

test("an empty room with nulls in everything goes through every piece", () => {
  const d = throughEveryPiece(shaper().shape(reading({
    machine: { cpu_name: "Pico 8", fast_threads: [], memory_total: 16 * 2 ** 30 },
    threads: [], cpu: { temperature_c: null, slowed: false },
    network: { received_per_s: 0, sent_per_s: 0, programs: [] }
  })));
  assert.equal(cpu(d), 0);
  assert.deepEqual(d.network.places, [null, null, null, null]);
  assert.equal(readings(d, "Internet").rows.length, 0);
});

test("the crowd: eight sessions, six helpers, every agent and one unknown", () => {
  const keys = ["claude:0", "codex:1", "opencode:2", "hermes:3", "grok:4", "wren:5", "claude:6", "codex:7"];
  const sessions = keys.map((key, i) => session(key, {
    activity: ["command", { online: "search" }, "thinking", "waiting", "files", { online: "page" }][i % 6],
    helpers: i < 6 ? [{ id: "h" + i, kind: ["general", "plan", "explore", "other"][i % 4], activity: "command", since_ms: 0, steps: [] }] : []
  }));
  const d = throughEveryPiece(shaper().shape(reading({ sessions, usage: sessions.map((s) => ({ owner: { session: s.key }, confidence: "certain", cpu_threads: 0.5, memory_bytes: 1e6, programs: 2 })) })));
  assert.equal(new Set(Object.values(d.colors)).size, 8);
  assert.equal(d.sessions.reduce((n, s) => n + s.helpers.length, 0), 6);
  for (const s of d.sessions) assert.equal(place(s), s.activity.online ? "online" : s.activity);
});

test("a spike does not move the places, and a gone program shows no row", () => {
  const sh = shaper();
  const five = (at_ms, rates) => reading({ at_ms, network: net(rates.map(([n, r]) => prog(n, r))) });
  const steady = [["a", 10], ["b", 20], ["c", 30], ["d", 40]];
  sh.shape(five(0, steady));
  assert.deepEqual(shown(sh.shape(five(1000, [...steady, ["e", 1000]]))), ["a", "b", "c", "d"]);
  assert.deepEqual(shown(sh.shape(five(2000, steady))), ["a", "b", "c", "d"]);
  // d goes away: its place keeps no row until someone clearly takes it.
  const sh2 = shaper();
  sh2.shape(five(0, steady));
  const gone = [["a", 10], ["b", 20], ["c", 30], ["e", 41]];
  sh2.shape(five(1000, gone));
  assert.deepEqual(shown(sh2.shape(five(2000, gone))), ["a", "b", "c", null]);
});


test("a page that stays open for days forgets programs and sessions that are gone", () => {
  const sh = shaper();
  const reading = (n) => {
    const d = snapshot(0, {});
    d.at_ms = n * 1000;
    d.network.programs = [{ owner: { program: "short" + n }, connections: 1, received_per_s: 1000, sent_per_s: 0 }];
    d.sessions = [{ ...d.sessions[0], key: "claude:" + Math.floor(n / 5) }];
    return sh.shape(d);
  };
  let last;
  for (let n = 0; n < 500; n++) last = reading(n);
  assert(sh.remembered() < 40, "it still remembers " + sh.remembered());
  assert.equal(last.sessions[0].n, 1);
});

test("the words say what the robot does, for every activity and step", () => {
  const act = (activity, steps = []) => ({ activity, steps });
  assert.equal(doing(act("command")), "running a command");
  assert.equal(doing(act({ online: "search" })), "searching the web");
  assert.equal(doing(act({ online: "page" })), "reading a page");
  assert.equal(doing(act({ online: "browser" })), "in the browser");
  assert.equal(doing(act({ online: "app" })), "using an app");
  assert.equal(doing(act("thinking")), "thinking");
  assert.equal(doing(act("waiting")), "waiting for you");
  assert.equal(doing(act("rest")), "finished");
  // The newest step speaks for itself when it says which.
  assert.equal(doing(act("files", [{ kind: "read_file" }])), "reading files");
  assert.equal(doing(act("files", [{ kind: "changed_file" }])), "changing files");
  assert.equal(doing(act("files", [{ kind: "searched_files" }])), "searching files");
  assert.equal(doing(act("files", [{ kind: "asked_you" }])), "working with files");
  assert.equal(doing(act("files", [{ kind: "read_file" }, { kind: "searched_files" }])), "searching files");
  assert.equal(doing(act("command", [{ kind: "ran_command" }])), "running a command");
  assert.equal(doing(act("command", [{ kind: "finished" }])), "finished");
});

test("drive sizes use one kind of unit, and card names fit their sign", () => {
  assert.equal(size(905e9), "905 GB");
  assert.equal(size(1967846068224), "2.0 TB");
  assert.equal(size(999.7e9), "1.0 TB");
  assert.equal(shortCard("NVIDIA GeForce RTX 5060 Ti"), "RTX 5060 Ti");
  assert.equal(shortCard("AMD Radeon RX 7800 XT"), "RX 7800 XT");
  assert.equal(shortCard("Intel Arc A770 Graphics"), "Arc A770");
  assert.equal(shortCard("Vela X24"), "Vela X24");
  assert.equal(shortCard("NVIDIA"), "NVIDIA");
});

test("a feed that the browser gave up on is opened again", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const opened = [];
  globalThis.EventSource = class {
    static CLOSED = 2;
    constructor() {
      this.readyState = 1;
      opened.push(this);
    }
  };
  const source = liveSource();
  // The browser tries again by itself.
  opened[0].readyState = 0;
  opened[0].onerror();
  t.mock.timers.tick(10000);
  assert.equal(opened.length, 1);
  // Refused: it does not.
  opened[0].readyState = 2;
  opened[0].onerror();
  t.mock.timers.tick(3000);
  assert.equal(opened.length, 2);
  opened[1].onmessage({ data: JSON.stringify(snapshot(0, {})) });
  assert.equal(source.status(performance.now()), "live");
  delete globalThis.EventSource;
});

// The residents of the room ride in the shaped reading, for the crew, the
// header, the panels and the list view all read the same words.
test("the shaped reading carries the residents of the room", () => {
  const sh = shaper();
  let d = sh.shape(reading({ agents: [{ agent: "claude", is_open: false }], sessions: [session("claude:1")] }));
  assert.deepEqual(d.residents.map((b) => b.key), ["claude"]);
  assert.equal(d.resting, 0);
  // The session ends: the resident stays and rests.
  d = sh.shape(reading({ agents: [{ agent: "claude", is_open: false }] }));
  assert.equal(d.resting, 1);
  assert.equal(d.residents[0].state, "resting");
  // Without the field: only the agents of the sessions are there.
  const sh2 = shaper();
  d = sh2.shape(reading({ sessions: [session("claude:1")] }));
  assert.deepEqual(d.residents.map((b) => b.key), ["claude"]);
  d = sh2.shape(reading({}));
  assert.deepEqual(d.residents, []);
  assert.equal(d.empty, true);
});

test("the header counts sessions, helpers and resting residents", () => {
  const agents = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"].map((agent) => ({ agent, is_open: false }));
  const sh = shaper();
  let d = sh.shape(reading({ agents, sessions: [session("claude:a"), { ...session("codex:b"), helpers: [{ id: "h" }] }] }));
  assert.equal(summaryText(d, "live", "Live"), "Live  ·  2 sessions  ·  1 helper  ·  4 resting");
  const sh2 = shaper();
  d = sh2.shape(reading({ agents }));
  assert.equal(summaryText(d, "live", "Live"), "Live  ·  6 agents resting");
  const sh3 = shaper();
  d = sh3.shape(reading({}));
  assert.equal(summaryText(d, "live", "Live"), "Live  ·  No sessions");
});

import { tagWords } from "./robots/tags.js";

test("the words of the tags say who rests, who is open and who works", () => {
  const working = { key: "codex:1", s: { key: "codex:1", project: "Tidepool", activity: "thinking", steps: [] }, helper: false, state: "working" };
  assert.deepEqual(tagWords(working, false), ["Tidepool", "Codex · thinking"]);
  assert.deepEqual(tagWords(working, true), ["Tidepool", ""]);
  assert.deepEqual(tagWords({ key: "codex", s: null, helper: false, state: "resting" }, false), ["Codex", "resting"]);
  assert.deepEqual(tagWords({ key: "hermes", s: null, helper: false, state: "open" }, false), ["Hermes", "open"]);
  assert.deepEqual(tagWords({ key: "codex:1/h1", s: working.s, helper: true, state: "working" }, false), ["Helper", "Helper"]);
  // A long project name is capped, as on the tag.
  assert.deepEqual(tagWords({ ...working, s: { ...working.s, project: "A very long project name indeed" } }, false)[0],
    "A very long projec…");
});

test("a session that owns load but has no robot is quiet, not finished", () => {
  const d = shaper().shape(reading({}));
  assert.equal(name(d, { session: "claude:xyz" }), "Claude, quiet");
  assert.equal(name(d, { session: "antigravity:xyz" }), "Antigravity, quiet");
  assert.equal(name(d, { program: "Cirrus" }), "Cirrus");
  const sh = shaper();
  const live = sh.shape(reading({ sessions: [session("claude:1", { project: "Tidepool" })] }));
  assert.equal(name(live, { session: "claude:1" }), "Tidepool");
});

test("one local model robot spans cards without inventing a session or taking Hermes work", () => {
  const sh = shaper();
  const user = (program, load = 0) => ({owner: {program}, load, memory_bytes: 123, shared_with: []});
  const show = (...users) => sh.shape(reading({ agents: [{agent:"hermes",is_open:true}],
    gpus: users.map(u => ({name:"Card",users:[u]})) }));
  const local = d => d.residents.filter(r => r.agent === "local");
  const d = show(user("Qwen 4"),user("ollama"));
  assert.equal(local(d).length,1);
  assert.equal(local(d)[0].local.rows.length,2);
  assert.equal(d.sessions.length,0);
  assert.equal(d.gpus[0].users[0].owner.program,"Qwen 4");
  const hermes = {owner:{session:"hermes:abc"},through:"Qwen 4",load:.5};
  assert.equal(local(show(hermes)).length,0);
  assert.equal(local(show({...user("basalt"),shared_with:["hermes:abc"]})).length,0);
  assert.equal(local(show(hermes,user("llama-server",.6)))[0].local.load,.6);
  assert.equal(local(show({...hermes,owner:{session:"codex:z"}})).length,1);
  assert.equal(local(show(user("firefox"))).length,0);
  assert.equal(local(show()).length,0);
});

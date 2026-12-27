// A stand-in for the real server: node dev/live.mjs
// [calm|crowd|desks|arrive|homes|gone|version|drive|ssd|hdd|replay <file>]
// Serves dist/ and /feed on 127.0.0.1:8796, one reading a second, in the exact
// form of the real feed (without the fields that may come later). replay plays
// a recorded set of readings, one a second, in a loop.
import http from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { snapshot } from "./made-up.js";

const script = process.argv[2] || "calm";
const recorded = script === "replay" ? JSON.parse(await readFile(process.argv[3] || "/brief/readings.json", "utf8")) : null;
const root = join(fileURLToPath(new URL(".", import.meta.url)), "..", "dist");
const TYPES = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".glb": "model/gltf-binary", ".txt": "text/plain; charset=utf-8"
};

const AGENTS = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"];
const ACTIVITIES = ["command", { online: "search" }, "thinking", "waiting", "files", { online: "page" }, "command",
  { online: "browser" }, "files", "thinking", { online: "app" }, "waiting"];
const KEYS = Array.from({ length: 8 }, (_, i) => AGENTS[i % 6] + ":crowd-" + i);

// The desks: four sessions, all at the command computers, two of them with
// helpers on the stools of the near row.
function desks(t) {
  const keys = ["claude:a", "codex:b", "opencode:c", "grok:d"];
  return keys.map((key, i) => ({
    key, project: ["Quarry", "Lantern", "Meadow", "Sundial"][i], activity: "command",
    since_ms: 1798300800000 - 40000, seen_ms: 1798300800000 + t * 1000,
    steps: [{ kind: i % 2 ? "searched_files" : "read_file", count: 2, at_ms: 1798300800000 + t * 1000 - 4000 }],
    helpers: i < 2 ? [{ id: "h" + i, kind: ["explore", "plan"][i], activity: "command", since_ms: 1798300800000 - 2000,
      steps: [{ kind: "started_helper", count: 1, at_ms: 1798300800000 + t * 1000 - 2000 }] }] : []
  }));
}

// The crowd: 0 to 8 sessions and back, six helpers above them.
function crowd(t) {
  const n = Math.max(0, Math.min(8, Math.round(4 + 4 * Math.sin(t / 9))));
  const sessions = KEYS.slice(0, n).map((key, i) => ({
    key, project: ["Emberfall", "Tidepool", "Iris Vale", "Sundial", "North Wall", "Quarry", "Lantern", "Meadow"][i],
    activity: ACTIVITIES[(i + Math.floor(t / 7)) % ACTIVITIES.length],
    since_ms: 1798300800000 + (t - i) * 1000, seen_ms: 1798300800000 + t * 1000,
    steps: [{ kind: i % 2 ? "ran_command" : "searched_web", count: 2, at_ms: 1798300800000 + t * 1000 - 4000 }],
    helpers: i < 6 && t % 20 < 14 ? [{ id: "h" + i, kind: ["general", "plan", "explore", "other"][i % 4],
      activity: ACTIVITIES[(i + 1) % ACTIVITIES.length], since_ms: 1798300800000 + t * 1000 - 2000,
      steps: [{ kind: "started_helper", count: 1, at_ms: 1798300800000 + t * 1000 - 2000 }] }] : []
  }));
  return sessions;
}

// One reading in the form of the real feed: no disk, no servers, no slowed, no battery.by.
// The agents of the PC: those with a session are open, the rest rest.
const AGENT_LIST = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"];
const agentsFor = (sessions, extra = [], all = false) => {
  const set = new Set(sessions.map((s) => s.key.split(":")[0]));
  return (all ? AGENT_LIST : AGENT_LIST.filter((a) => set.has(a) || extra.includes(a)))
    .map((agent) => ({ agent, is_open: set.has(agent) }));
};

// Nobody for eight seconds, then one agent, then its session.
function arrive(t) {
  if (t < 14) return [];
  return [{ key: "claude:1", project: "Quarry", activity: "command", since_ms: 1798300800000, seen_ms: 1798300800000 + t * 1000,
  steps: [{ kind: "read_file", count: 1, at_ms: 1798300800000 + t * 1000 - 3000 }], helpers: [] }];
}

// Six residents; sessions start and end, two of the same agent at once, and
// one comes back within ten seconds of leaving. The first seconds of every
// turn belong to the six at rest, so the room can be looked at.
function homes(t) {
  const u = t % 40;
  const at = (key, project, i) => ({ key, project, activity: ["command", "thinking", "files"][i % 3],
  since_ms: 1798300800000, seen_ms: 1798300800000 + t * 1000,
  steps: [{ kind: "ran_command", count: 1, at_ms: 1798300800000 + t * 1000 - 3000 }], helpers: [] });
  const sessions = [];
  if (u >= 14 && u < 30) sessions.push(at("claude:a", "Quarry", 0));
  if (u >= 16 && u < 32) sessions.push(at("codex:b", "Lantern", 1));
  if (u >= 18 && u < 28) sessions.push(at("opencode:d", "Sundial", 2));
  if (u >= 20 && u < 26) sessions.push(at("claude:c", "Meadow", 0));
  if (u >= 34) sessions.push(at("claude:a", "Quarry", 0));
  return sessions;
}

function reading(t) {
  const base = snapshot(t, { scene: script === "crowd" ? "busy" : "normal" });
  const sessions = script === "crowd" ? crowd(t) : script === "desks" ? desks(t)
    : script === "arrive" ? arrive(t) : script === "homes" ? homes(t) : base.sessions;
  const agents = script === "crowd" ? agentsFor(sessions, ["antigravity"])
    : script === "desks" ? agentsFor(sessions, ["hermes"])
    : script === "homes" ? agentsFor(sessions, [], true)
    : script === "arrive" ? (t < 8 ? [] : [{ agent: "claude", is_open: t >= 12 }])
    : base.agents;
  const keys = sessions.flatMap((s) => [s.key, ...s.helpers.map((h) => s.key + "/" + h.id)]);
  const mains = sessions.map((s) => s.key);
  const crowdFeed = script === "crowd";
  let si = 0, pi = 0;
  const programs = base.network.programs.map((p, i) => ({ ...p, owner: crowdFeed
    ? (i % 2 ? { session: mains[si++ % mains.length] } : { program: p.owner.program ?? "App" + (pi++) }) : p.owner }));
  const usage = sessions.map((s, i) => ({ owner: { session: s.key }, confidence: i % 3 ? "certain" : "likely",
    cpu_threads: 0.4 + (i % 4) * 0.3, memory_bytes: (4 + i) * 2 ** 30, programs: 3 + i }));
  for (const [i, p] of programs.entries()) if (p.owner.session) usage.push({ owner: p.owner, confidence: "certain",
    cpu_threads: 0.1, memory_bytes: 2 ** 29, programs: 2 + i % 3 });
  const threads = base.threads.map((th, i) => ({ load: th.load, by: i % 3 ? [[keys[i % keys.length], th.load * 0.6]] : [] }));
  const gpus = base.gpus.map((g) => {
    const { slowed, ...rest } = g;
    return { ...rest, users: crowdFeed ? g.users.map((u, i) => ({ ...u, owner: { session: keys[i % keys.length] } })) : g.users };
  });
  const drives = base.drives.map((v) => ({ ...v }));
  if (script === "drive" && t >= 5) drives.push({ name: "Drive 3", kind: "ssd", used: 2e11, total: 1e12, read_per_s: 1e6, written_per_s: 4e5 });
  // ssd: two solid state drives, one busy and one quiet, for the storage close.
  if (script === "ssd") {
    drives.length = 0;
    drives.push(
      { name: "System", kind: "ssd", used: 6.1e11, total: 1e12, read_per_s: 1.2e6, written_per_s: 3e5 },
      { name: "Data", kind: "ssd", used: 2.2e11, total: 5e11, read_per_s: 2e4, written_per_s: 5e3 });
  }
  // hdd: four drives, one hard disk, one almost full, one quiet.
  if (script === "hdd") {
    drives.length = 0;
    drives.push(
      { name: "System", kind: "ssd", used: 1.9e12, total: 2e12, read_per_s: 2.4e6, written_per_s: 3e5 },
      { name: "Photo", kind: "hdd", used: 3.4e12, total: 4e12, read_per_s: 1.2e7, written_per_s: 4e5 },
      { name: "Home", kind: "ssd", used: 420e9, total: 500e9, read_per_s: 0, written_per_s: 0 },
      { name: "Backup", kind: "ssd", used: 90e9, total: 1e12, read_per_s: 8e5, written_per_s: 2e6 });
  }
  const battery = base.battery ? { level: base.battery.level, state: base.battery.state, watts: base.battery.watts,
    minutes_left: base.battery.minutes_left } : null;
  return {
    version: script === "version" && t >= 3 ? 2 : 1,
    at_ms: 1798300800000 + t * 1000,
    machine: base.machine, memory_used: usage.reduce((n, u) => n + u.memory_bytes, 0), threads, usage, gpus,
    cpu: base.cpu, drives, battery, disk: base.disk, agents,
    network: { received_per_s: programs.reduce((n, p) => n + p.received_per_s, 0),
      sent_per_s: programs.reduce((n, p) => n + p.sent_per_s, 0), programs },
    sessions
  };
}

// One clock for every connection, as the real server has one feed.
const feeds = new Set();
let clock = 0;
const line = () => "data: " + JSON.stringify(recorded ? recorded[clock % recorded.length] : reading(clock)) + "\n\n";
setInterval(() => {
  clock++;
  // gone: the feed stops for 15 seconds and then goes on.
  if (script === "gone" && clock >= 5 && clock < 20) return;
  for (const res of feeds) res.write(line());
}, 1000);

const server = http.createServer(async (req, res) => {
  const path = (req.url || "/").split("?")[0];
  if (path === "/feed") {
    res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store" });
    feeds.add(res);
    res.write(line());
    req.on("close", () => feeds.delete(res));
    return;
  }
  const file = join(root, path === "/" ? "index.html" : path);
  try {
    const body = await readFile(file);
    res.writeHead(200, { "Content-Type": TYPES[extname(file)] || "application/octet-stream" });
    res.end(body);
  } catch {
    res.writeHead(404, { "Content-Type": "text/plain" });
    res.end("Not found.\n");
  }
});
const port = Number(process.env.PORT) || 8796;
server.listen(port, "127.0.0.1", () => console.log("live stand-in at http://127.0.0.1:" + port + " (" + script + ")"));

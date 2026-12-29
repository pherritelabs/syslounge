import { PALETTE, shaper } from "./live.js";
export const palette = PALETTE;
export const pct = (n) => Math.round(n * 100) + "%";
export const gb = (n) => (n / 2 ** 30).toFixed(1).replace(/\.0$/, "") + " GB";
// Drives are sold and shown in decimal units, memory in binary ones.
export const size = (n) => n >= 999.5e9 ? (n / 1e12).toFixed(1) + " TB" : Math.round(n / 1e9) + " GB";
// The sign above a card is small, and the maker says little.
export const shortCard = (name) => name.replace(/^(NVIDIA |AMD |Intel )?(GeForce |Radeon )?/, "").replace(/ Graphics$/, "") || name;
export const rate = (n) => n >= 1e9 ? (n / 1e9).toFixed(1) + " GB/s" : n >= 1000000 ? (n / 1000000).toFixed(1) +
" MB/s" : n >= 1000 ? Math.round(n / 1000) + " KB/s" : Math.round(n) + " B/s";
export const cpu = (d) => d.threads.length ? d.threads.reduce((v, r) => v + r.load, 0) / d.threads.length : 0;
const AGENTS = { local: "Local models", claude: "Claude", codex: "Codex", opencode: "OpenCode", hermes: "Hermes", grok: "Grok",
  antigravity: "Antigravity" };
// An agent without a name of its own is called by the first part of its key.
export const agent = (s) => {
  const part = s.key.split(":")[0];
  return AGENTS[part] || (part[0].toUpperCase() + part.slice(1));
};
// A session that owns load but is gone from the list is quiet, not finished:
// most of them only went quiet.
export const name = (d, o) => o.program || d.sessions.find((s) => s.key === o.session)?.project
  || (o.session ? agent({ key: o.session }) + ", quiet" : "Finished session");
export const tint = (d, id) => d.colors?.[id] ?? palette[d.sessions.findIndex((s) => s.key === id)] ?? "#ecf5ff";
export const place = (s) => s.steps.at(-1)?.kind === "finished" ? "rest" : s.activity.online ? "online" : s.activity;
// The one set of words for what an agent is doing: the tag, the list and the
// panel all speak through it. The newest step speaks first when it says which.
const BY_STEP = {
  read_file: "reading files", changed_file: "changing files", searched_files: "searching files",
  ran_command: "running a command", searched_web: "searching the web", read_page: "reading a page",
  used_browser: "in the browser", used_app: "using an app", finished: "finished"
};
const BY_ONLINE = { search: "searching the web", page: "reading a page", browser: "in the browser", app: "using an app" };
const BY_ACTIVITY = { command: "running a command", files: "working with files", thinking: "thinking",
  waiting: "waiting for you", rest: "finished" };
export const doing = (s) => BY_STEP[s.steps.at(-1)?.kind]
  ?? (s.activity.online ? BY_ONLINE[s.activity.online] : BY_ACTIVITY[s.activity]) ?? "working with files";

// Hiding names is a view over the shaped reading; the numbers stay in the data.
export const hideNames = (d) => ({ ...d, sessions: d.sessions.map((s) => ({ ...s, project: "Project " + s.n })) });

// What the furniture is built from. The page reloads when it changes in place.
export const hardwareKey = (d) => [d.drives.length, d.gpus.length, d.threads.length, d.battery != null, d.hasServers ?? (d.servers != null)].join("/");

const STALE_MS = 8000;
// The states of the live feed, as a pure function of time and events.
export function connection() {
  let base = null, differs = 0, lastAt = null, broken = false, seen = false, wrong = false;
  return {
    reading(d, now) {
      if (d.version !== 1) {
        wrong = true;
        return { kind: "version" };
      }
      wrong = false;
      broken = false;
      seen = true;
      lastAt = now;
      if (base == null) base = hardwareKey(d);
      differs = hardwareKey(d) === base ? 0 : differs + 1;
      return { kind: differs >= 3 ? "reload" : "draw" };
    },
    error() {
      broken = true;
    },
    status(now) {
      if (wrong) return "version";
      if (!seen) return "connecting";
      return broken || now - lastAt > STALE_MS ? "stale" : "live";
    }
  };
}

export function summaryText(d, status, label) {
  if (status === "connecting") return "Connecting…";
  if (status === "version") return "This page and SysLounge have different versions. Reload the page.";
  if (status === "stale") return "Not connected · showing the last reading";
  const n = d ? d.sessions.length : 0;
  const helpers = d ? d.sessions.reduce((n, s) => n + s.helpers.length, 0) : 0;
  // Resting counts both states without a session.
  const resting = d ? d.resting ?? 0 : 0;
  if (!n) return label + "  ·  " + (resting ? resting + (resting === 1 ? " agent" : " agents") + " resting" : "No sessions");
  return label + "  ·  " + n + (n === 1 ? " session" : " sessions") +
    (helpers ? "  ·  " + helpers + " helper" + (helpers > 1 ? "s" : "") : "") +
    (resting ? "  ·  " + resting + " resting" : "");
}

// A source gives boot the newest reading: first(), next(second), label, summary(d, now).
// The live page opens EventSource("feed") and keeps the newest reading.
export function liveSource() {
  const sh = shaper(), c = connection();
  let latest = null, dirty = false;
  const wake = [];
  const first = new Promise((resolve) => wake.push(resolve));
  function open() {
    const es = new EventSource("feed");
    es.onmessage = receive;
    es.onerror = () => {
      c.error();
      // After a refusal, as when the server is full, the browser gives up.
      if (es.readyState === EventSource.CLOSED) setTimeout(open, 3000);
    };
  }
  function receive(e) {
    // A line that is empty or no JSON is ignored.
    const text = e.data.trim();
    if (!text) return;
    let d;
    try {
      d = JSON.parse(text);
    } catch {
      return;
    }
    const action = c.reading(d, performance.now());
    if (action.kind === "reload") return reload();
    if (action.kind !== "draw") return;
    latest = sh.shape(d);
    dirty = true;
    if (wake.length) wake.splice(0).forEach((resolve) => resolve(latest));
  }
  open();
  // The furniture is built once, so a change in it reloads. Never more than once
  // in 30 seconds.
  function reload() {
    const last = Number(sessionStorage.getItem("syslounge-reload")) || 0;
    if (Date.now() - last < 30000) return;
    sessionStorage.setItem("syslounge-reload", String(Date.now()));
    location.reload();
  }
  return {
    label: "Live",
    first: () => first,
    next: () => {
      const was = dirty;
      dirty = false;
      return was ? latest : null;
    },
    status: (now) => c.status(now),
    summary: (d, now) => summaryText(d, c.status(now), "Live")
  };
}

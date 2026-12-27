const GB = 2 ** 30;
const keys = ["claude:17", "codex:62", "opencode:14", "codex:83"];
const AGENT_NAMES = ["claude", "codex", "opencode", "hermes", "grok", "antigravity"];
const cycle = ["command", { online: "search" }, "thinking", "waiting", "files", { online: "page" }, "command", "thinking"];
const steps = ["ran_command", "searched_web", "got_message", "asked_you", "read_file", "read_page", "ran_command", "changed_file"];
const sum = (rows, key) => rows.reduce((n, r) => n + r[key], 0);
// Per-owner disk traffic partitions each scene's drive totals exactly.
const DISK = {
  quiet: [["certain", 0, 3e6, 1e6], ["unknown", 4, 1e6, 0]],
  normal: [["certain", 0, 7e7, 2.5e7], ["certain", 1, 4e7, 1.5e7], ["unknown", 4, 1.2e7, 1e7],
  ["shared", 5, 7e6, 1e7], ["likely", 2, 5e6, 0]],
  busy: [["certain", 0, 9e7, 8e8], ["certain", 1, 1.2e8, 3e8], ["likely", 2, 6e7, 1.5e8], ["unknown", 4, 4e7, 5e7]],
  laptop: [["certain", 0, 1.4e7, 4e6], ["unknown", 4, 6e6, 2e6]]
};
const DRIVES = {
  quiet: [["System", "ssd", 2.4e11, 5e11]],
  normal: [["System", "ssd", 6.1e11, 1e12], ["Drive 2", "hdd", 3.4e12, 4e12]],
  busy: [["System", "ssd", 7.8e11, 1e12], ["Drive 2", "ssd", 4.2e11, 5e11], ["Drive 3","hdd",7.6e11,2e12], ["Drive 4","ssd",4e11,7e11]],
  laptop: [["System", "ssd", 3.1e11, 5e11]]
};
// Drive traffic is the column sum of the per-owner rows, split between drives.
const SPLIT = {
  quiet: [],
  normal: [{ r: 0.85, w: 0.7 }],
  busy: [{r:.48,w:.53},{r:.24,w:.21},{r:.17,w:.16}],
  laptop: []
};
const SERVER_NAMES = [["vite", 5173], ["http", 8080], ["redis", 6379], ["pg", 5432], ["web", 3000], ["docs", 4000],
["api", 8000], ["jupyter", 8888], ["flask", 5000], ["nginx", 80], ["ssb", 1883], ["rpc", 9000]];

export function snapshot(t = 0, { scene = "normal", seed = 1, small = false, pc = "", servers: withServers = false } = {}) {
  const at_ms = 1798300800000 + t * 1000;
  const quiet = scene === "quiet", busy = scene === "busy", laptop = pc === "laptop";
  const n = small ? 8 : laptop ? 12 : 28;
  let state = (+seed || 1) * 317 + t;
  const random = () => (state = Math.imul(1664525, state) + 1013904223 >>> 0) / 2 ** 32;
  // The quiet PC has one session; the rest of its agents only rest.
  const live = quiet ? keys.slice(0, 1) : keys;
  const sessions = live.map((key, i) => {
    const elapsed = t + [0, 2, 4, 1][i], phase = (Math.floor(elapsed / 16) + i) % 8;
    const since_ms = quiet ? at_ms - (i ? 630000 : 40000) - t * 1000 : at_ms - elapsed % 16 * 1000;
    const history = Array.from({ length: 6 }, (_, j) => ({ kind: steps[(phase + j + 3) % 8], at_ms: since_ms - (5 - j) * 16000,
    count: j === 2 ? 3 : 1 }));
    if (quiet) history[5].kind = i ? "finished" : "asked_you";
    const helpers = [];
    if (!quiet && (!i || busy && i === 1) && t % 32 < 13) {
      helpers.push({ id: "h" + Math.floor(t / 32), kind: i ? "other" : "explore", since_ms: at_ms - t % 32 * 1000, activity: i ?
      "command" : "files", steps: [{ kind: "searched_files", count: 2, at_ms: at_ms - t % 32 * 1000 }] });
      history.splice(5, 0, { kind: "started_helper", count: 1, at_ms: at_ms - t % 32 * 1000 });
      history.sort((a, b) => a.at_ms - b.at_ms);
    }
    return { key, project: ["Emberfall", "Tidepool", "Iris Vale", "Sundial"][i], activity: quiet ? "waiting" : cycle[phase], since_ms,
    seen_ms: at_ms, steps: history, helpers };
  });
  // The agents installed on this PC: those with a session are open, and one
  // more. That never changes, or a robot would get up and sit down all the time.
  const agents = AGENT_NAMES.slice(0, quiet ? 5 : busy ? 6 : laptop ? 2 : 5).map((agent) => ({
    agent,
    is_open: live.some((key) => key.split(":")[0] === agent) || (!quiet && agent === "hermes")
  }));
  const usage = [...keys.map((session) => ({ session })), { program: "Cirrus" }, { program: "Loomlet" }].map((owner, i) => ({
    owner,
    confidence: ["certain", "certain", "likely", "certain", "unknown", "shared"][i],
    cpu_threads: 0,
    memory_bytes: Math.round((small || laptop ? 0.25 : 1) * (quiet ? [1, 0, 0, 0, 7, 2] : busy ? [15, 10, 8, 3, 11, 13] : [10, 7, 5, 2,
    9, 10])[i] * GB),
    programs: [7, 4, 3, 2, 9, 1][i]
  }));
  const threads = Array.from({ length: n }, (_, i) => {
    const id = [0, 0, 1, 4, 2, 1, 0, 5, 4, 0, 0, 1, 2, 4][i % 14];
    const load = quiet ? random() * 0.09 : busy ? 0.91 + random() * 0.09 : Math.min(1, 0.53 + 0.29 * Math.sin(i * 11 + t * 0.32) +
    0.19 * random());
    const part = load * (0.76 + 0.22 * random());
    // On the quiet PC the load of the sessions that are gone falls to the app.
    const has = quiet ? id === 0 : id < 4;
    usage[has ? id : 4].cpu_threads += part;
    usage[4].cpu_threads += load - part;
    return { load, by: has && id < 4 ? [[live[id], part]] : [] };
  });
  const cardSpecs = small ? [] : laptop ? [["Vela S8", 8, 0]] : [["Vela X24", 24, 0], ["Vela S16", 16, 1]];
  const gpus = cardSpecs.map(([name, mem, i]) => {
    const load = laptop ? 0.3 : quiet ? 0.015 : busy ? 0.97 : i ? 0.48 + 0.09 * Math.sin(t * 0.5) : 0.81 + 0.06 * Math
      .sin(t * 0.6);
    const memory_total = mem * GB, memory_used = Math.round(memory_total * (quiet ? 0.12 : laptop ? 0.42 : i ? 0.54 :
      0.78));
    const users = [laptop ? 0 : i ? 5 : 1, 4].map((j, k) => ({ owner: usage[j].owner, confidence: usage[j].confidence,
    through: j === 1 ? "Quartz" : null, shared_with: j === 5 ? keys.slice(0, 2) : [], load: k ? 0.01 : load - 0.01,
    memory_bytes: k ? GB : memory_used - GB }));
    const temperature_c = Math.round((laptop ? 40 : quiet ? 33 : busy ? 66 : 44) + load * (laptop ? 20 : quiet ? 8 :
      busy ? 28 : 44) + Math.round(Math.sin(t * 0.11) * 2));
    return { name, load, memory_total, memory_used, temperature_c, slowed: busy && !laptop, watts: 20 + load * 219, users };
  });
  const key = laptop ? "laptop" : quiet ? "quiet" : busy ? "busy" : "normal";
  const disk = DISK[key].map(([confidence, j, read_per_s, written_per_s]) => ({ owner: usage[j].owner, confidence,
  read_per_s, written_per_s }));
  const totalRead = sum(disk, "read_per_s"), totalWritten = sum(disk, "written_per_s");
  const split = SPLIT[key], driveSpecs = DRIVES[key];
  let readSoFar = 0, writtenSoFar = 0;
  const drives = driveSpecs.map(([name, kind, used, total], i) => {
    const last = i === driveSpecs.length - 1, read = last ? totalRead - readSoFar : Math.round(totalRead * split[i].r),
    written = last ? totalWritten - writtenSoFar : Math.round(totalWritten * split[i].w);
    readSoFar += read;
    writtenSoFar += written;
    return { name, kind, used, total, read_per_s: read, written_per_s: written };
  });
  const serverSpecs = quiet ? [[1, 0, true]] : busy ? [[0, 0, false], [1, 1, false], [2, 2, false], [3, 3, false], [
    0, 4, false], [1, 5, false], [0, 6, false], [1, 7, false], [3, 8, true], [0, 9, false]] : laptop ? [[0, 0, false], [1, 1, false]] : [[0, 0, false], [1, 1, false], [3, 2, true]];
  const servers = serverSpecs.map(([j, i, session_over]) => ({ owner: usage[j].owner, confidence: usage[j].confidence,
  name: SERVER_NAMES[i][0], port: SERVER_NAMES[i][1], since_ms: at_ms - (session_over ? 1200000 : 240000) - i * 90000,
  session_over }));
  const cpu = { temperature_c: (laptop ? 58 : quiet ? 42 : busy ? 94 : 71) + Math.round(Math.sin(t * 0.09) * 2),
  slowed: busy && !laptop };
  const battery = laptop ? { level: 0.64, state: "draining", watts: 38, minutes_left: 95, by: [{ owner: usage[0]
    .owner, confidence: "likely", share: 0.4 }, { owner: usage[1].owner, confidence: "likely", share: 0.3 }, { owner:
    usage[4].owner, confidence: "likely", share: 0.2 }] } : null;
  const programs = [0, 1, 4, 5].map((j, i) => {
    const scale = (quiet ? 500 : busy ? 9000000 : 1000000) * (0.7 + random() * 0.6);
    return { owner: usage[j].owner, connections: (quiet ? 1 : busy ? 9 : 4) + i, received_per_s: scale * [0.26, 2.1, 0.68, 0.13][i],
    sent_per_s: scale * [0.15, 0.22, 0.06, 0.03][i] };
  });
  const out = { version: 1, at_ms, machine: { cpu_name: small ? "Pico 8" : laptop ? "Pico 12" : "Atlas 28", fast_threads:
  Array.from({ length: small ? 4 : laptop ? 6 : 16 }, (_, i) => i), memory_total: (small || laptop ? 16 : 64) * GB },
  memory_used: sum(usage, "memory_bytes"), threads, usage, gpus, cpu, drives, disk, battery, agents, network: {
  programs, received_per_s: sum(programs, "received_per_s"), sent_per_s: sum(programs, "sent_per_s") }, sessions };
  if (withServers && withServers !== "0" && withServers !== "false") out.servers = servers;
  return out;
}

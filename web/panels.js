import { localProgram } from "./live.js";
import { readings } from "./readings.js";
import * as T from "three";
import { gb, pct, rate, cpu, agent, name, tint, place, palette, size, doing } from "./feed.js";
import { light } from "./lights.js";
import { createTags } from "./robots/tags.js";
import { createLabels, labelList } from "./labels.js";
const $ = (s) => document.querySelector(s);
const steps = { read_file: "Read a file", changed_file: "Changed a file", searched_files: "Searched files", ran_command: "Ran a command", searched_web: "Searched the web", read_page: "Read a page", used_browser: "Used a browser", used_app: "Used an app", started_helper: "Started a helper", asked_you: "Asked you", got_message: "Received a message", finished: "Finished", other: "Active" };
const helper = (a) => ({ general: "General helper", plan: "Planning helper", explore: "Explore helper" })[a.kind] || "Helper";
const age = (ms) => ms >= 90000 ? Math.round(ms / 60000) + " min" : Math.floor(ms / 1000) + "s";

function element(tag, s, c) {
  const e = document.createElement(tag);
  e.textContent = s;
  if (c) e.style.color = c;
  return e;
}

function owner(d, u) {
  const prefix = { certain: "", unknown: "Unknown · ", likely: "Likely · ", shared: "Shared · " }[u.confidence];
  const s = d.sessions.find((s2) => s2.key === u.owner.session);
  return (s && place(s) === "rest" ? "Left running by " : "") + (prefix || "") + name(d, u.owner);
}

const ownerKey = owner => owner.session ?? "app/" + owner.program;

function details(d, id, b) {
  const panel = $("aside");
  const close = panel.querySelector("button");
  panel.replaceChildren(close);
  const title = (s, c) => panel.append(element("h2", s, c));
  const note = (s) => panel.append(element("p", s));
  const sub = (s) => panel.append(element("h3", s));
  function row(s, v, c) {
    const item = element("div", "");
    item.append(element("span", s, c), element("b", v));
    panel.append(item);
  }
  const traffic = (u) => {
    row("Receiving", rate(u.received_per_s));
    row("Sending", rate(u.sent_per_s));
  };
  if (!b && d.residents?.some(r => r.key === id && !r.s)) {
    title(agent({ key: id }));
    note("Off duty. Returns when a session starts or a seat opens up.");
    return;
  }
  if (b) {
    if (b.local) {
      title("Local models", "#be9cff");
      note(b.local.busy ? "GPU active" : "Loaded in GPU memory");
      for (const r of b.local.rows) {
        sub(r.label);
        row(r.card, pct(r.load) + " · " + gb(r.memory));
      }
      return;
    }
    if (!b.s) {
      // A resident without a session: who it is and what it does now.
      title(agent({ key: b.key }), "#c9ccc8");
      note({ open: "Open, without a session.", leaving: "Its session has ended." }[b.state] ?? "Resting: not open now.");
      return;
    }
    const { a, s } = b, c = tint(d, s.key);
    title(b.helper ? helper(a) : s.project, c);
    note(agent(s) + (b.helper ? " · " + s.project : "") + " · " + (b.type === "report" ? "Reporting back" : doing(a)) + " · " + age(d.at_ms - a.since_ms));
    sub(b.helper ? "Whole session" : "Current usage");
    const usage = d.usage.find((u2) => u2.owner.session === s.key);
    if (usage) {
      row("Processor", pct(usage.cpu_threads / (d.threads.length || 1)));
      row("Memory", gb(usage.memory_bytes));
      row("Programs", usage.programs);
      if (usage.confidence !== "certain") note("Attribution is " + usage.confidence + ".");
    }
    for (const g of d.gpus) for (const u2 of g.users) {
      if (u2.owner.session === s.key) row(g.name, (u2.confidence === "likely" ? "Likely " : "") + pct(u2.load) + " · " + gb(
      u2.memory_bytes));
      if (u2.shared_with.includes(s.key)) row(g.name, "Shared · " + u2.owner.program);
    }
    const u = d.network.programs.find((p) => p.owner.session === s.key);
    if (u) traffic(u);
    const disk = d.disk.find((r) => r.owner.session === s.key);
    if (disk) {
      row("Reading", rate(disk.read_per_s), light(d, disk).color);
      row("Writing", rate(disk.written_per_s), light(d, disk).color);
    }
    const srv = d.servers.filter((q) => q.owner.session === s.key);
    if (srv.length) {
      sub("Servers");
      for (const q of srv) row(q.name + ":" + q.port, q.session_over ? "left running" : "running", tint(d, s.key));
    }
    sub("Recent steps");
    for (const q of a.steps.slice(-6).reverse()) row(steps[q.kind] + (q.count > 1 ? " × " + q.count : ""), age(d.at_ms - q.at_ms) +
    " ago");
  } else if (id.startsWith("app/")) {
    const program = id.slice(4);
    const matches = u => u.owner.program === program;
    const usage = d.usage.find(matches);
    title(program);
    note("App · Processor use is measured across all threads.");
    if (usage) {
      row("Processor", pct(usage.cpu_threads / (d.threads.length || 1)));
      row("Memory", gb(usage.memory_bytes));
    }
    for (const g of d.gpus) for (const u of g.users.filter(matches)) {
      row(g.name, pct(u.load) + " · " + gb(u.memory_bytes));
      if (u.shared_with.length) note("Shared by " + u.shared_with.map(session => name(d, { session })).join(" and ") + ".");
    }
    const network = d.network.programs.find(matches);
    if (network) traffic(network);
  } else if (id === "Processor" || id === "Memory") {
    const mem = id === "Memory", key = mem ? "memory_bytes" : "cpu_threads";
    title(id);
    note(mem ? gb(d.memory_used) + " of " + gb(d.machine.memory_total) : d.machine.cpu_name + " · " + pct(cpu(d)) + " busy");
    for (const u of d.usage.slice().sort((a, b2) => b2[key] - a[key])) row(owner(d, u), mem ? gb(u[key]) : pct(u[key] / (d.threads.length || 1)), light(d, u).color);
  } else if (id.startsWith("cpu")) {
    const i = +id.slice(3), r = d.threads[i];
    if (!r) return;
    title("Thread " + i);
    note((d.machine.fast_threads.includes(i) ? "Fast" : "Efficient") + " core · " + pct(r.load) + " busy");
    for (const [key, v] of r.by) {
      const u = d.usage.find((u2) => u2.owner.session === key);
      if (u) row(owner(d, u), "About " + pct(v), light(d, u).color);
    }
    row("Other load", "About " + pct(Math.max(0, r.load - r.by.reduce((n, p) => n + p[1], 0))));
    sub("Processor total");
    for (const u of d.usage) row(owner(d, u), pct(u.cpu_threads / (d.threads.length || 1)), light(d, u).color);
  } else if (id.startsWith("gpu")) {
    const g = d.gpus[+id.slice(3)];
    if (!g) return;
    title(g.name);
    note([pct(g.load) + " busy", g.temperature_c != null && Math.round(g.temperature_c) + " °C", g.watts != null && Math.round(g.watts) +
    " W"].filter(Boolean).join(" · "));
    row("Card memory", gb(g.memory_used) + " of " + gb(g.memory_total));
    for (const u of g.users) {
      row(localProgram(u) ? "Local · " + u.owner.program : owner(d, u), pct(u.load) + " · " + gb(u.memory_bytes), light(d, u).color);
      if (u.through) note("Through " + u.through);
      if (u.shared_with.length) note("Connected to " + u.shared_with.map((session) => name(d, { session })).join(" and ") + ". Load is unassigned.");
    }
  } else if (id.startsWith("net")) {
    const p = d.network.places[+id.slice(3)];
    if (!p) return;
    title(name(d, p.owner));
    row("Connections", p.connections);
    traffic(p);
  } else if (id.startsWith("drive")) {
    const v = d.drives[+id.slice(5)];
    if (!v) return;
    title(v.name);
    note((v.kind === "ssd" ? "Solid state drive" : "Hard drive") + " · " + size(v.used) + " of " + size(v.total));
    row("Reading", rate(v.read_per_s));
    row("Writing", rate(v.written_per_s));
    sub("Top causes");
    for (const r of [...d.disk].sort((a, b) => (b.read_per_s + b.written_per_s) - (a.read_per_s + a.written_per_s))) row(
    owner(d, r), rate(r.read_per_s + r.written_per_s), light(d, r).color);
  } else if (id === "Servers") {
    title("Servers");
    for (const s of d.servers) row(s.name + ":" + s.port, s.session_over ? "Left running" : "Running");
  } else if (id.startsWith("srv")) {
    const s = d.servers[+id.slice(3)];
    title(s.name + ":" + s.port);
    note(owner(d, s));
    row("Since", age(d.at_ms - s.since_ms) + " ago");
    row("Status", s.session_over ? "Left running" : "Running");
  } else if (id === "Battery") {
    const b = d.battery;
    if (!b) return;
    title("Battery");
    note(b.state + (b.watts != null ? " · " + Math.round(b.watts) + " W" : ""));
    row("Level", pct(b.level));
    row("Time left", b.state === "full" ? "charged" : b.minutes_left != null ? Math.round(b.minutes_left) + " min" : "—");
    sub("Likely users");
    for (const m of [...b.by].sort((a, c) => c.share - a.share)) row(owner(d, m), pct(m.share), light(d, m).color);
  } else if (id === "Storage") {
    const { total, rows } = readings(d, "Storage");
    title("Storage");
    note(d.drives.length + " drive" + (d.drives.length > 1 ? "s" : "") + " · " + total + " together");
    for (const r of rows) row(owner(d, r), r.amount, r.color);
    sub("Drives");
    for (const v of d.drives) row(v.name, size(v.used) + " of " + size(v.total));
  } else {
    title("Internet");
    traffic(d.network);
    for (const p of d.network.programs) row(name(d, p.owner), p.connections + " connections");
    note("One fiber per connection. Blue pulses arrive and pink pulses leave.");
  }
}

export function list(d, select) {
  const section = $("section");
  const title = section.querySelector("h2") || element("h2", "");
  const table = section.querySelector("table") || element("table", "");
  if (!table.parentNode) section.append(title, table);
  title.textContent = "Processor " + pct(cpu(d)) + " · Memory " + gb(d.memory_used) + " of " + gb(d.machine
    .memory_total) + (d.cpu.temperature_c != null ? " · " + Math.round(d.cpu.temperature_c) + " °C" + (d.cpu.slowed ? " · slowed by heat" : "") : "") + (d.battery ? " · Battery " + pct(d.battery.level) + " " + d.battery.state : "");
  // Preserve button identity across snapshots, including helper arrivals.
  const existing = new Map([...table.rows].map(tr => [tr.dataset.key, tr]));
  let index = 0;
  function row(key, clickable, ...cells) {
    const tr = existing.get(key) || table.insertRow();
    tr.dataset.key = key;
    existing.delete(key);
    if (tr !== table.rows[index]) tr.parentNode.insertBefore(tr, table.rows[index]);
    cells.forEach((value, i) => {
      if (!tr.cells[i]) tr.append(element(index ? "td" : "th", ""));
      let target = tr.cells[i];
      if (select && clickable && !i) {
        if (!target.firstElementChild) {
          const button = element("button", "");
          button.dataset.owner = key;
          button.onclick = () => select(key);
          target.append(button);
        }
        target = target.firstElementChild;
      }
      if (target.textContent !== value) target.textContent = value;
    });
    index++;
  }
  const hasServers = d.hasServers ?? (d.servers != null);
  const cols = hasServers
    ? ["Session or program", "Activity", "CPU", "Memory", "Attribution", "Graphics", "Network ↓ / ↑", "Disk R / W", "Servers", "Recent steps"]
    : ["Session or program", "Activity", "CPU", "Memory", "Attribution", "Graphics", "Network ↓ / ↑", "Disk R / W", "Recent steps"];
  row("header", false, ...cols);
  for (const u of d.usage) {
    const s = d.sessions.find((s2) => s2.key === u.owner.session);
    const matches = (v) => u.owner.session ? v.owner.session === u.owner.session : v.owner.program === u.owner.program;
    const p = d.network.programs.find(matches);
    const dk = d.disk.find(matches);
    const srv = (d.servers ?? []).filter(matches).map((q) => q.name + ":" + q.port + (q.session_over ? " left running" : ""));
    const cards = d.gpus.flatMap((g) => g.users.filter(matches).map((v) => g.name + " " + pct(v.load) + " · " + gb(v
      .memory_bytes) + " " + v.confidence + " " + v.shared_with.map((session) => name(d, { session })).join(", ")));
    const cells = [(s ? agent(s) + " · " : "") + name(d, u.owner), s ? doing(s) : "—", pct(u.cpu_threads /
    (d.threads.length || 1)), gb(u.memory_bytes), u.confidence, cards.join(", "), p ? rate(p.received_per_s) + " / " + rate(p
      .sent_per_s) : "—", dk ? rate(dk.read_per_s) + " / " + rate(dk.written_per_s) : "—"];
    if (hasServers) cells.push(srv.join(", ") || "—");
    cells.push(s?.steps.map((q) => steps[q.kind]).join(", ") || "");
    row(ownerKey(u.owner), true, ...cells);
    for (const a of s?.helpers || []) {
      const hCells = [helper(a), doing(a), "Included", "in session", "—", "", "", "—"];
      if (hasServers) hCells.push("");
      hCells.push(a.steps.map((q) => steps[q.kind]).join(", "));
      row(s.key + "/" + a.id, false, ...hCells);
    }
  }
  // The agents at rest are listed after the sessions.
  for (const r of d.residents ?? []) {
    if (r.s || r.guest) continue;
    const rCells = r.local
      ? [r.local.name, r.local.busy ? "GPU active" : "loaded", "—", "—", "Local", r.local.rows.map(v =>
          v.card + " " + pct(v.load) + " · " + gb(v.memory)).join(", "), "—", "—"]
      : [agent({ key: r.key }), r.state === "open" ? "open" : "resting", "—", "—", "—", "—", "—", "—"];
    if (hasServers) rCells.push("—");
    rCells.push("");
    row(r.key, true, ...rCells);
  }
  for (const tr of existing.values()) tr.remove();
}

// The phone lists the same rows. When a row's owner changes it fades out and
// in within 0.4 s: the leaving row stays as a ghost over the new one.
let lastPhone = new Map();
function phoneLine(row) {
  const line = element("p", "");
  const label = (row.likely ? "Likely " : "") + row.label;
  line.append(element("small", row.kind), element("span", label, row.color), element("b", row.amount));
  return line;
}
function appendRows(causes, id, rows) {
  const keys = rows.map((r) => ownerKey(r.owner));
  const prev = lastPhone.get(id);
  rows.forEach((row, i) => {
    const line = phoneLine(row);
    causes.append(line);
    if (prev?.rows[i] && prev.keys[i] !== keys[i]) {
      line.className = "in";
      const ghost = phoneLine(prev.rows[i]);
      ghost.className = "out";
      ghost.style.top = line.offsetTop + "px";
      causes.append(ghost);
      setTimeout(() => ghost.remove(), 450);
    }
  });
  lastPhone.set(id, { keys, rows });
}

function phoneMeters(data) {
  const meters = $("#meters");
  const groups = ["Processor", "Memory", "Internet"].map(id => {
    const {total, rows} = readings(data, id);
    const group = element("article", "");
    const title = element("h2", id === "Internet" ? "Internet ↓" : id);
    title.append(element("strong", total));
    const causes = element("div", "");
    causes.className = "causes";
    appendRows(causes, id, rows);
    if (id === "Processor" && data.cpu.temperature_c != null) {
      const line = element("p", "");
      line.append(element("small", "Heat"), element("span", data.cpu.slowed ? "Slowed by heat" : "Warm", data.cpu
        .slowed ? "#ffb545" : "#9fb3c2"), element("b", Math.round(data.cpu.temperature_c) + " °C"));
      causes.append(line);
    }
    group.append(title, causes);
    return group;
  });
  if (data.disk.length) {
    const {total, rows} = readings(data, "Storage");
    const group = element("article", "");
    const title = element("h2", "Storage");
    title.append(element("strong", total));
    const causes = element("div", "");
    causes.className = "causes";
    appendRows(causes, "Storage", rows);
    group.append(title, causes);
    groups.push(group);
  }
  if (data.battery) {
    const b = data.battery, group = element("article", "");
    const title = element("h2", "Battery");
    title.append(element("strong", pct(b.level)));
    const causes = element("div", "");
    const line = element("p", "");
    line.append(element("small", ""), element("span", b.state, b.state === "charging" ? "#e8a853" : "#9fb3c2"), element(
      "b", b.state === "full" ? "charged" : b.minutes_left != null ? Math.round(b.minutes_left) + " min left" : "—"));
    causes.append(line);
    for (const m of [...b.by].sort((a, c) => c.share - a.share)) {
      const row = element("p", "");
      row.append(element("small", ""), element("span", (m.confidence === "likely" ? "Likely " : "") + name(data, m
        .owner), light(data, m).color), element("b", pct(m.share)));
      causes.append(row);
    }
    group.append(title, causes);
    groups.push(group);
  }
  meters.replaceChildren(...groups);
}

export function panels(k, rig, bots, refresh) {
  addEventListener("resize", () => { if (data && document.body.classList.contains("overview")) phoneMeters(data); });
  const info = $("aside"), section = $("section");
  const x = element("button", "×");
  x.setAttribute("aria-label", "Close");
  info.append(x);
  let id, data, down, followed = null;
  function dismiss() {
    k.selected = null;
    rig.stop();
    info.hidden = true;
    id = null;
    followed = null;
  }
  function close() {
    dismiss();
    rig.reset();
  }
  x.onclick = close;
  rig.dismiss = dismiss;
  function select(value) {
    if (!value) return close();
    k.endTour?.(false);
    k.closeSettings?.(false);
    id = value;
    info.hidden = false;
    const b = bots.find((o) => o.key === id);
    const app = id.startsWith("app/");
    // Following a resting robot dims nothing.
    k.selected = b ? (b.s ? { session: b.s.key } : null) : app ? { program: id.slice(4) } : null;
    followed = b ? b.key : null;
    if (b) rig.track(b);
    else if (app) rig.go("Room");
    else rig.stop();
    details(data, id, b);
  }
  const ray = new T.Raycaster();
  function hit(e) {
    const rect = canvas.getBoundingClientRect();
    ray.setFromCamera({
      x: 2 * (e.clientX - rect.left) / rect.width - 1,
      y: 1 - 2 * (e.clientY - rect.top) / rect.height
    }, rig.camera);
    const pick = ray.intersectObjects(k.picks, false)[0];
    if (!pick) return;
    const {id, ownerAt, pickAt} = pick.object.userData;
    if (pickAt) return pickAt(pick.uv);
    const owner = ownerAt?.(pick.uv);
    return owner ? ownerKey(owner) : id;
  }
  const canvas = $("canvas");
  canvas.onpointerdown = (e) => down = [e.clientX, e.clientY];
  canvas.onpointerup = (e) => {
    if (down && Math.hypot(e.clientX - down[0], e.clientY - down[1]) < 5) {
      const key2 = hit(e);
      if (key2 || id) select(key2);
    }
    down = null;
  };
  canvas.onpointermove = (e) => {
    canvas.style.cursor = hit(e) ? "pointer" : "grab";
    if (!k.tourActive?.()) places.hover(e);
  };
  canvas.addEventListener("pointerleave", () => places.hide());
  addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    // Escape ends the tour first, then many labels, then settings, then details.
    if (k.tourActive?.()) k.endTour(true);
    else if (places.open()) places.toggleAll(false, what);
    else if (!document.querySelector("#preferences")?.hidden) k.closeSettings?.(true);
    else close();
  });
  function selectRow(key) {
    $("#list").click();
    select(key);
  }
  $("#list").onclick = () => {
    section.hidden = !section.hidden;
    $("footer").hidden = !section.hidden;
    $("#list").textContent = section.hidden ? "List view" : "Room view";
    if (!section.hidden) {
      k.endTour?.(false);
      k.closeSettings?.(false);
      dismiss();
      list(data, selectRow);
    } else rig.reset();
  };
  const params = new URL(location.href);
  const label = () => $("#privacy").textContent = params.searchParams.has("private") ? "Show names" : "Hide names";
  label();
  $("#privacy").onclick = () => {
    if (params.searchParams.has("private")) params.searchParams.delete("private");
    else params.searchParams.set("private", "1");
    history.replaceState(null, "", params);
    label();
    refresh();
  };
  for (const [s, value, desc] of [["−", 1.22, "Zoom out"], ["+", 0.82, "Zoom in"], ["↺", 0, "Reset view"]]) {
    const b = element("button", s);
    b.setAttribute("aria-label", desc);
    b.onclick = () => {
      if (!value) return close();
      const { camera, controls } = rig;
      camera.position.sub(controls.target).multiplyScalar(value).add(controls.target);
      controls.update();
    };
    $("#zoom").append(b);
  }
  const key = $("#key");
  for (const [s, c] of [["Session load", "linear-gradient(90deg," + palette.map((c2, i) => c2 + " " + 12.5 * i + "% " + 12.5 * (i +
  1) + "%").join(",") + ")"], ["Likely", "repeating-linear-gradient(-45deg,#a88fff 0 3px,#413556 3px 5px)"], ["Other load", "#f4faff"]]) {
    const dot = element("i", "");
    dot.style.background = c;
    key.append(dot, s);
  }
  // The name tags ride over the room; a click on one is a click on its robot.
  const layer = element("div", "");
  layer.id = "tags";
  document.querySelector("main").append(layer);
  const boards = k.picks.filter((p) => p.userData.ownerAt && ["Processor", "Memory", "Internet", "Storage"].includes(p.userData.id));
  const tags = createTags(layer, bots, select, boards);
  k.frames.push((dt, t, calm, d) => tags.update(rig.camera, d, followed, dt));
  // What a place is for: one label above the place under the pointer, all of
  // them with the round button, or a plain list on a phone.
  const placeLayer = element("div", "");
  placeLayer.id = "place-layer";
  document.querySelector("main").append(placeLayer);
  // Places a click passes over, as now; the others keep their panel.
  const PLACE_ONLY = new Set(["Files", "Computers", "Whiteboard", "Rug", "Sofa", "Door"]);
  const labelled = (id) => PLACE_ONLY.has(id) || ["Processor", "Memory", "Internet", "Battery"].includes(id) ||
    /^(drive|gpu)\d+$/.test(id);
  const getData = () => ({ labels: labelList(data || {}) });
  const places = createLabels({ layer: placeLayer, camera: rig.camera,
    picks: [...k.anchors, ...k.picks.filter((p) => labelled(p.userData.id))],
    onSelect: (id) => { if (!PLACE_ONLY.has(id)) select(id); }, getData,
    phone: matchMedia("(max-aspect-ratio: 4/5)") });
  places.watchCamera(rig.controls);
  const what = $("#what");
  k.frames.push(() => { if (rig.moving()) places.hide(); });
  let keyed = false;
  k.updates.push((d) => {
    data = d;
    if (!keyed) { keyed = true; places.keyboard(getData); }
    if (matchMedia("(max-aspect-ratio: 4/5)").matches) phoneMeters(d);
    if (!section.hidden) list(d, selectRow);
    if (!id) return;
    const b = bots.find((o) => o.key === id);
    if (id === "local" && !b?.local) return close();
    if (!b && !id.startsWith("app/") && id.includes(":")) return select(id.includes("/") ? id.split("/")[0] : null);
    details(d, id, b);
  });
}

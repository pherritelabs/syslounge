// The label that says what a place is for: one above a place while the
// pointer or the keyboard rests on it, or all at once with the "?" button.
// The placing is pure, so node can test it.
import * as T from "three";

export function labelList(d) {
  const gb = d.machine.memory_total / 2 ** 30;
  const unit = Math.max(1, 2 ** Math.ceil(Math.log2(gb / 128)));
  const list = [
    { id: "Files", word: "Files", text: "reading, changing and searching files" },
    { id: "Computers", word: "Computers", text: "running commands" },
    { id: "Internet", word: "Internet", text: "searching and reading the web, apps" },
    { id: "Whiteboard", word: "Whiteboard", text: "thinking" },
    { id: "Rug", word: "Rug", text: "waiting for you" },
    { id: "Sofa", word: "Sofa", text: "finished" },
    { id: "Processor", word: "Processor", text: "one rack per thread" },
    { id: "Memory", word: "Memory", text: "each cell is " + unit + " GB" },
    { id: "Door", word: "Door", text: "agents come and go" }
  ];
  if (d.hasServers ?? (d.servers != null)) list.push({ id: "Servers", word: "Servers", text: "who left it running" });
  // The battery is only there when the PC has one.
  if (d.battery) list.push({ id: "Battery", word: "Battery", text: "the charge it holds" });
  d.drives.forEach((v, i) => list.push({ id: "drive" + i, word: v.name, text: "how full, and what is read and written" }));
  d.gpus.forEach((g, i) => list.push({ id: "gpu" + i, word: g.name, text: "the light is the card's load" }));
  return list;
}

// The lifts of the labels, so that none covers another and none leaves the
// window: each label keeps its place above its anchor when it can, and when
// that place is taken it takes the nearest free one, above or below what it
// would touch. Only the lift moves; the window keeps the rest inside.
export function spreadLabels(items, width, height) {
  const lift = items.map(() => 0);
  const placed = [];
  const box = (top, it) => [it.x - it.w / 2, top, it.x + it.w / 2, top + it.h];
  const free = (top, it) => top >= 4 && top + it.h <= height - 4 &&
    !placed.some((p) => box(top, it)[0] < p[2] && p[0] < box(top, it)[2] && top < p[3] && p[1] < top + it.h);
  items.forEach((it, i) => {
    const want = it.y - 8 - it.h;
    const spots = [want, 4, height - 4 - it.h];
    for (const p of placed) spots.push(p[1] - 4 - it.h, p[3] + 4);
    spots.sort((a, b) => Math.abs(a - want) - Math.abs(b - want));
    const top = spots.find((t) => free(t, it)) ?? Math.min(Math.max(want, 4), height - 4 - it.h);
    lift[i] = it.y - 8 - top;
    placed.push(box(top, it));
  });
  return lift;
}

// The rect of each label above its anchor, pulled inside the window so none
// is left half outside.
export function insideWindow(items, width, height) {
  return items.map(({ x, y, w, h }) => {
    const l = Math.min(Math.max(x - w / 2, 4), width - 4 - w);
    const t = Math.min(Math.max(y - 8 - h, 4), height - 4 - h);
    return [l, t, l + w, t + h];
  });
}

const point = new T.Vector3();

export function createLabels({ layer, camera, picks, onSelect, getData, phone }) {
  const els = new Map();
  let shownId = null, timer = 0, moving = false, all = false, listEl = null;
  const ray = new T.Raycaster();

  function labelFor(item) {
    let e = els.get(item.id);
    if (!e) {
      const el = document.createElement("div");
      el.className = "place-label";
      el.id = "label-" + item.id;
      el.style.display = "none";
      const b = document.createElement("b");
      b.textContent = item.word;
      el.append(b, " · " + item.text);
      layer.append(el);
      e = { el, w: 0, h: 0 };
      els.set(item.id, e);
    }
    return e;
  }

  function anchorOf(pick) {
    point.copy(pick.position).project(camera);
    return point.z > 1 ? null : [(point.x + 1) / 2 * layer.clientWidth, (1 - point.y) / 2 * layer.clientHeight];
  }

  function put(item, at, w, h) {
    const e = labelFor(item);
    if (!e.w) { e.w = e.el.offsetWidth; e.h = e.el.offsetHeight; }
    const lifts = spreadLabels([{ x: at[0], y: at[1], w: e.w, h: e.h }], layer.clientWidth, layer.clientHeight);
    const [r] = insideWindow([{ x: at[0], y: at[1] - lifts[0], w: e.w, h: e.h }], layer.clientWidth, layer.clientHeight);
    e.el.style.display = "";
    e.el.style.transform = `translate(${Math.round(r[0])}px, ${Math.round(r[1])}px)`;
    return e;
  }

  function hide() {
    clearTimeout(timer);
    shownId = null;
    for (const e of els.values()) e.el.style.display = "none";
  }

  // While the camera is being moved no label is there.
  function watchCamera(controls) {
    controls.addEventListener("start", () => { moving = true; hide(); });
    controls.addEventListener("end", () => { moving = false; });
  }

  function hover(e) {
    if (all || moving || phone.matches) return;
    const rect = layer.getBoundingClientRect();
    ray.setFromCamera({ x: 2 * (e.clientX - rect.left) / rect.width - 1, y: 1 - 2 * (e.clientY - rect.top) / rect.height }, camera);
    const hit = ray.intersectObjects(picks, false)[0];
    const item = hit && getData().labels.find((l) => l.id === hit.object.userData.id);
    // Leaving a place takes its label with it.
    if (!item) { hide(); return; }
    if (item.id === shownId) return;
    clearTimeout(timer);
    const pick = hit.object;
    timer = setTimeout(() => {
      const at = anchorOf(pick);
      if (!at) return;
      hide();
      shownId = item.id;
      const el = put(item, at).el;
      // It never covers the pointer.
      const r = el.getBoundingClientRect();
      if (e.clientX >= r.left - 2 && e.clientX <= r.right + 2 && e.clientY >= r.top - 2 && e.clientY <= r.bottom + 2) {
        el.style.transform = el.style.transform.replace(/translate\(([^)]+)px, (\d+)px\)/, (m, x) => `translate(${x}px, ${Math.round(e.clientY + 18)}px)`);
      }
    }, 300);
  }

  function keyLabel(item) {
    const pick = picks.find((p) => p.userData.id === item.id);
    if (!pick) return;
    const at = anchorOf(pick);
    if (!at) return;
    hide();
    shownId = item.id;
    put(item, at);
  }

  // The places can be reached with Tab; Enter does what a click does.
  function keyboard(getData2) {
    for (const item of getData2().labels) {
      labelFor(item);
      const b = document.createElement("button");
      b.className = "place-key";
      b.textContent = item.word + " · " + item.text;
      b.setAttribute("aria-describedby", "label-" + item.id);
      b.onclick = () => onSelect(item.id);
      b.onfocus = () => keyLabel(item);
      b.onblur = hide;
      layer.append(b);
    }
  }

  // The "?" button: all labels at once, or a plain list on a phone.
  function allOn() {
    hide();
    const d = getData();
    if (phone.matches) {
      listEl ??= document.createElement("div");
      listEl.className = "place-list";
      listEl.replaceChildren(...d.labels.map((l) => {
        const p = document.createElement("p");
        const b = document.createElement("b");
        b.textContent = l.word;
        p.append(b, " · " + l.text);
        return p;
      }));
      layer.append(listEl);
      listEl.style.display = "";
      return;
    }
    listEl && (listEl.style.display = "none");
    const items = [];
    // The drives say it themselves, and a label would cover their figures.
    for (const item of d.labels.filter((l) => !l.id.startsWith("drive"))) {
      const pick = picks.find((p) => p.userData.id === item.id);
      const e = labelFor(item);
      if (!e.w) { e.w = e.el.offsetWidth; e.h = e.el.offsetHeight; }
      const at = pick && anchorOf(pick);
      items.push({ item, e, at: at || [layer.clientWidth / 2, layer.clientHeight / 2] });
    }
    const lifts = spreadLabels(items.map(({ at, e }) => ({ x: at[0], y: at[1], w: e.w, h: e.h })), layer.clientWidth, layer.clientHeight);
    const rects = insideWindow(items.map(({ at, e }, i) => ({ x: at[0], y: at[1] - lifts[i], w: e.w, h: e.h })),
      layer.clientWidth, layer.clientHeight);
    items.forEach(({ item, e }, i) => {
      e.el.style.display = "";
      e.el.style.transform = `translate(${Math.round(rects[i][0])}px, ${Math.round(rects[i][1])}px)`;
    });
    shownId = null;
  }

  return { watchCamera, hover, keyboard, allOn, hide, open: () => all,
    toggleAll(on, button) {
      all = on ?? !all;
      button.setAttribute("aria-pressed", all);
      // The robots' own tags would lie under these.
      document.body.classList.toggle("explaining", all);
      if (!all) { hide(); listEl && (listEl.style.display = "none"); }
      else allOn();
    } };
}
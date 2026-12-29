// Name tags above the robots' heads: HTML elements moved with transform, text
// only through textContent. The placing is pure, so node can test it.
import * as T from "three";
import { agent, tint, doing } from "../feed.js";

// The tags never cover each other: in a fixed order, one moves up when it
// would touch an earlier one. The room eases the lifts, so nothing jumps.
export function placeTags(items) {
  const lift = items.map(() => 0);
  const rect = (i) => {
    const bottom = items[i].y - 6 - lift[i];
    return [bottom - items[i].h, bottom];
  };
  for (let i = 1; i < items.length; i++) {
    for (let j = 0; j < i; j++) {
      if (Math.abs(items[i].x - items[j].x) >= (items[i].w + items[j].w) / 2) continue;
      const [top, jBottom] = rect(j);
      const [iTop, iBottom] = rect(i);
      if (iTop < jBottom && top < iBottom) {
        lift[i] = Math.max(lift[i], items[i].y - 6 - (top - 4));
        j = -1; // higher up it may touch one that was clear before
      }
    }
  }
  return lift;
}

// A tag never covers a wall board's text: when it would, it moves down below
// the board, softly, like the lifts.
export function avoidBoards(items, rects) {
  return items.map((it) => {
    let down = 0;
    for (const [x0, y0, x1, y1] of rects) {
      const top = it.y - 6 + down - it.h, bottom = it.y - 6 + down;
      if (it.x - it.w / 2 < x1 && it.x + it.w / 2 > x0 && top < y1 && bottom > y0) {
        down = Math.max(down, y1 + 4 - (it.y - 6 - it.h));
      }
    }
    return Math.max(0, down);
  });
}

// Whether a tag, where it ends up, lies over a wall board. The name of one at
// rest is not worth hiding a number for.
export const covers = (it, shift, rects) => {
  const bottom = it.y - 6 + shift, top = bottom - it.h;
  return rects.some(([x0, y0, x1, y1]) => it.x - it.w / 2 < x1 && it.x + it.w / 2 > x0 && top < y1 && bottom > y0);
};

const cap = (s) => (s.length > 18 ? s.slice(0, 18) + "…" : s);
const point = new T.Vector3();

// The words of a tag: its name, and below it what the robot does. A resident
// without a session says who it is and that it rests or is open; on a phone
// the second line is left out.
export const tagWords = (b, narrow) => {
  if (b.local) return [b.local.name, narrow ? "" : b.local.busy ? "Local · GPU active" : "Local · loaded"];
  const s = b.s;
  if (!s && b.activity && !narrow && b.activity !== "quiet") return [agent({key:b.key}), b.activity === "book" ? "reading" : "coffee break"];
  const resting = !s && !b.helper;
  return [b.helper ? "Helper" : resting ? agent({ key: b.key }) : cap(s.project),
    narrow ? "" : b.helper ? "Helper"
      : resting ? b.state === "working" ? "" : b.state
      : agent(s) + " · " + doing(s)];
};

// One tag per shown robot. Helpers have none, unless they are followed.
export function createTags(layer, bots, onSelect, boards = []) {
  const els = new Map();
  const phone = matchMedia("(max-aspect-ratio: 4/5)");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const corner = new T.Vector3();
  // The screen rectangle of each board, from its own corners.
  function boardRects(camera, width, height) {
    const out = [];
    for (const m of boards) {
      const { width: pw, height: ph } = m.geometry.parameters;
      const rect = [Infinity, Infinity, -Infinity, -Infinity];
      let behind = false;
      for (const [sx, sy] of [[-1, -1], [1, -1], [-1, 1], [1, 1]]) {
        if (behind) break;
        corner.set(sx * pw / 2, sy * ph / 2, 0);
        m.localToWorld(corner).project(camera);
        if (corner.z > 1) behind = true;
        rect[0] = Math.min(rect[0], (corner.x + 1) / 2 * width);
        rect[2] = Math.max(rect[2], (corner.x + 1) / 2 * width);
        rect[1] = Math.min(rect[1], (1 - corner.y) / 2 * height);
        rect[3] = Math.max(rect[3], (1 - corner.y) / 2 * height);
      }
      if (!behind && rect[0] < rect[2]) out.push(rect);
    }
    return out;
  }

  function elFor(b) {
    let e = els.get(b.key);
    if (!e) {
      const el = document.createElement("div");
      el.className = "tag";
      const bar = document.createElement("i");
      const box = document.createElement("div");
      const name = document.createElement("b");
      const who = document.createElement("small");
      box.append(name, who);
      el.append(bar, box);
      el.onclick = () => onSelect(b.key);
      layer.append(el);
      e = { el, bar, name, who, lift: 0, down: 0, w: 0, h: 30, shownWord: null, wordAt: 0, fade: 1, hist: [],
        lastDisplay: "", lastWidth: "", lastOpacity: "", lastWhoOpacity: "", lastTransform: "" };
      els.set(b.key, e);
    }
    return e;
  }

  function update(camera, d, followed, dt) {
    const shown = new Set();
    const items = [], lives = [];
    const height = layer.clientHeight || innerHeight;
    const width = layer.clientWidth || innerWidth;
    const now = performance.now();
    // Those at rest make room for those at work.
    for (const b of [...bots].sort((a, c) => !!c.s - !!a.s)) {
      if (b.vis < 0.5) continue; // in the dark of the door: no tag
      const key = b.helper ? (followed === b.key ? b.key : null) : b.key;
      if (!key) continue;
      shown.add(key);
      const e = elFor(b);
      const s = b.s;
      const resting = !s && !b.helper;
      // The words change with a short fade, at most once a second.
      const [name, word] = tagWords(b, phone.matches);
      if (name !== e.name.textContent) e.name.textContent = name;
      if (word !== e.shownWord && now - e.wordAt >= 1000) {
        e.shownWord = word;
        e.wordAt = now;
        e.fade = 0;
        e.who.textContent = word;
        e.who.hidden = !word;
        e.bar.style.background = resting ? "" : tint(d, s.key);
        e.bar.style.display = resting ? "none" : "";
        e.h = e.el.offsetHeight;
        // The natural width, not the glided one the element wears.
        e.el.style.width = "";
        e.lastWidth = "";
        e.hist.push({ w: e.el.offsetWidth, t: now });
      }
      e.fade = Math.min(1, e.fade + dt * 4);
      const whoOpacity = String(e.fade);
      if (whoOpacity !== e.lastWhoOpacity) {
        e.lastWhoOpacity = whoOpacity;
        e.who.style.opacity = whoOpacity;
      }
      // The width is the widest the tag had in the last ten seconds, gliding.
      e.hist = e.hist.filter((h, i) => i === e.hist.length - 1 || now - e.hist[i + 1].t <= 10000);
      const wide = Math.max(...e.hist.map((h) => h.w));
      e.w += (wide - e.w) * (1 - Math.exp(-dt * (wide > e.w ? 14 : 3)));
      const widthPx = Math.round(e.w) + "px";
      if (widthPx !== e.lastWidth) {
        e.lastWidth = widthPx;
        e.el.style.width = widthPx;
      }
      point.set(b.model.position.x, 2.75 * b.size + Math.min(0, b.model.position.y), b.model.position.z).project(camera);
      if (point.z > 1) {
        if (e.lastDisplay !== "none") { e.lastDisplay = "none"; e.el.style.display = "none"; }
        continue;
      }
      if (e.lastDisplay !== "") { e.lastDisplay = ""; e.el.style.display = ""; }
      items.push({ x: (point.x + 1) / 2 * width, y: (1 - point.y) / 2 * height, w: e.w, h: e.h });
      lives.push({ e, b, key });
    }
    const lifts = placeTags(items);
    const rects = boardRects(camera, width, height), downs = avoidBoards(items, rects);
    for (const [i, { e, b, key }] of lives.entries()) {
      const ease = reduced.matches ? 1 : 1 - Math.exp(-dt * 6);
      e.lift += (lifts[i] - e.lift) * ease;
      e.down += (downs[i] - e.down) * ease;
      // A resting robot's tag is quieter than the others.
      const whole = b.local || b.s || b.helper ? 1 : covers(items[i], e.down - e.lift, rects) ? 0 : 0.78;
      const opacity = String(followed ? (followed === key ? whole : 0.25) : whole);
      if (opacity !== e.lastOpacity) {
        e.lastOpacity = opacity;
        e.el.style.opacity = opacity;
      }
      const tx = Math.round(items[i].x * 2) / 2;
      const ty = Math.round((items[i].y - e.lift + e.down) * 2) / 2;
      const transform = `translate(${tx}px, ${ty}px) translate(-50%, -100%)`;
      if (transform !== e.lastTransform) {
        e.lastTransform = transform;
        e.el.style.transform = transform;
      }
    }
    for (const [key, e] of els) if (!shown.has(key)) {
      e.el.remove();
      els.delete(key);
    }
  }

  return { update };
}

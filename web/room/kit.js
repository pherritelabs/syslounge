import * as T from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { gb, pct, rate } from "../feed.js";
export const ink = "#18232f", steel = "#738694", shell = "#d4d6ce", black = "#08131c", oak = "#a46138", gold = "#e8a853", petrol = "#21666b";

export function canvas(w, h) {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d"), map = new T.CanvasTexture(c);
  map.colorSpace = T.SRGBColorSpace;
  map.anisotropy = 4;
  return { g, map };
}

// A shown number changes only when the value has moved past the rounding
// border by a fifth of the last digit, so no two digits flicker.
function sticky() {
  const held = new Map();
  const hold = (slot, value, step, format) => {
    const h = held.get(slot) ?? { v: NaN, s: "" };
    const rounded = Math.round(value / step) * step;
    if (Number.isNaN(h.v)) { h.v = rounded; h.s = format(rounded); held.set(slot, h); return h.s; }
    if (rounded !== h.v) {
      const border = h.v + Math.sign(rounded - h.v) * step / 2;
      if (Math.abs(value - border) >= step / 5) { h.v = rounded; h.s = format(rounded); }
    }
    return h.s;
  };
  return {
    pct: (slot, n) => hold(slot, n * 100, 1, (v) => Math.round(v) + "%"),
    gb: (slot, n) => hold(slot, n / 2 ** 30, 0.1, (v) => v.toFixed(1).replace(/\.0$/, "") + " GB"),
    rate: (slot, n) => hold(slot, n, n >= 1e9 ? 1e8 : n >= 1e6 ? 1e5 : n >= 1000 ? 1000 : 1, rate),
    deg: (slot, n) => hold(slot, n, 1, (v) => Math.round(v) + " °C"),
    min: (slot, n) => hold(slot, n, 1, (v) => Math.round(v) + " min")
  };
}

// The strings text() drew during the last paint, while a screen is being
// checked; null when screens paint for real.
let capture = null;

export function kit(scene) {
  const piles = new Map(), meterPiles = new Map(), updates = [], frames = [], picks = [], screens = [], anchors = [];
  let metering = false;
  const surface = new T.MeshStandardMaterial({ roughness: 0.44, metalness: 0.16, vertexColors: true });
  function solid(geo, c, x, y, z, rx = 0, ry = 0, rz = 0) {
    const id = geo.type + JSON.stringify(geo.parameters);
    const book = metering ? meterPiles : piles;
    if (!book.has(id)) book.set(id, { geo, items: [] });
    const matrix = new T.Matrix4().makeRotationFromEuler(new T.Euler(rx, ry, rz)).setPosition(x, y, z);
    book.get(id).items.push({ matrix, color: new T.Color(c) });
  }
  function box(c, x, y, z, w, h, d, r = 0, ...rot) {
    solid(r ? new RoundedBoxGeometry(w, h, d, r > 0.1 ? 2 : 1, r) : new T.BoxGeometry(w, h, d), c, x, y, z, ...rot);
  }
  function tube(c, x, y, z, r, h, rx = 0, top = r) {
    solid(new T.CylinderGeometry(top, r, h, 32), c, x, y, z, rx);
  }
  function mesh(geo, mat, x, y, z, rx = 0) {
    const m = new T.Mesh(geo, mat);
    m.position.set(x, y, z);
    m.rotation.x = rx;
    scene.add(m);
    return m;
  }
  // A screen paints itself on the updates of its room, or — unless it is live
  // — at most ten times a second and only when its text differs.
  const meters = [];
  let metersOn = true;
  function screen(x, y, z, w, h, paint, rx = 0, live = false) {
    const { map, g } = canvas(Math.round(w * 128), Math.round(h * 128));
    const m = mesh(new T.PlaneGeometry(w, h), new T.MeshBasicMaterial({ map, toneMapped: false }), x, y, z, rx);
    g.scale(128, 128);
    if (live) {
      const say = sticky();
      updates.push((d) => {
        g.save();
        paint(g, d, w, h, say);
        g.restore();
        map.needsUpdate = true;
      });
    } else {
      screens.push({ g, map, paint, w, h, last: null, say: sticky() });
    }
    return m;
  }
  // A machine reading over the room goes here, so the settings can take the
  // readings off the wall in one move.
  function meterMesh(m) {
    m.visible = metersOn;
    meters.push(m);
    return m;
  }
  function setMeters(on) {
    metersOn = on;
    for (const m of meters) m.visible = on;
  }
  // A painted face the room repaints and diffs like a screen, for the faces
  // that share one canvas and one mesh to keep the draw calls down.
  function painted(g, map, w, h, paint) {
    g.scale(128, 128);
    screens.push({ g, map, paint, w, h, last: null, say: sticky() });
  }
  // The clock lets a row's 0.4 s fade run between readings; the screens are
  // checked against the strings just painted, alpha included, so a fade
  // repaints and a still board does not.
  function paintScreens(d, now = performance.now()) {
    for (const s of screens) {
      const seen = [];
      capture = seen;
      s.g.save();
      s.paint(s.g, d, s.w, s.h, s.say, now);
      s.g.restore();
      capture = null;
      const key = seen.join("\n");
      if (key !== s.last) {
        s.last = key;
        s.map.needsUpdate = true;
      }
    }
  }
  function pick(id, x, y, z, w, h, d) {
    const m = new T.Mesh(new T.BoxGeometry(w, h, d));
    m.position.set(x, y, z);
    m.updateMatrixWorld();
    m.userData.id = id;
    picks.push(m);
    return m;
  }
  // A place the label can point at but a click must pass over: kept out of
  // the picks so the panels stay as they were.
  function anchor(id, x, y, z, w, h, d) {
    const m = new T.Mesh(new T.BoxGeometry(w, h, d));
    m.position.set(x, y, z);
    m.updateMatrixWorld();
    m.userData.id = id;
    anchors.push(m);
    return m;
  }
  // The boards the machine readings hang on are piled apart, so the settings
  // can take the whole panel down with its reading.
  function meter(fn) {
    metering = true;
    fn();
    metering = false;
  }
  function flushPiles(target, pilesMap, meterPilesMap, recordMeters = null) {
    const merged = [];
    for (const { geo, items } of pilesMap.values()) {
      if (items.length >= 12) {
        const m = new T.InstancedMesh(geo, new T.MeshStandardMaterial({ roughness: 0.44, metalness: 0.16 }), items.length);
        items.forEach(({ matrix, color }, i) => {
          m.setMatrixAt(i, matrix);
          m.setColorAt(i, color);
        });
        m.layers.set(1);
        target.add(m);
      } else for (const { matrix, color } of items) {
        const a = geo.index ? geo.toNonIndexed() : geo.clone();
        a.applyMatrix4(matrix);
        const attr = new T.BufferAttribute(new Float32Array(a.attributes.position.count * 3), 3);
        for (let j = 0; j < attr.count; j++) attr.setXYZ(j, color.r, color.g, color.b);
        a.setAttribute("color", attr);
        merged.push(a);
      }
    }
    if (merged.length) {
      const fixed = new T.Mesh(mergeGeometries(merged), surface);
      fixed.layers.set(1);
      target.add(fixed);
    }
    pilesMap.clear();
    // The meter boards always go in as instances, so their panels can be
    // taken off without a rebuild.
    for (const { geo, items } of meterPilesMap.values()) {
      const m = new T.InstancedMesh(geo, new T.MeshStandardMaterial({ roughness: 0.44, metalness: 0.16 }), items.length);
      items.forEach(({ matrix, color }, i) => {
        m.setMatrixAt(i, matrix);
        m.setColorAt(i, color);
      });
      m.layers.set(1);
      m.visible = metersOn;
      meters.push(m);
      if (recordMeters) recordMeters.push(m);
      target.add(m);
    }
    meterPilesMap.clear();
  }
  function removeAll(list, owned) {
    for (const item of owned) {
      const i = list.indexOf(item);
      if (i >= 0) list.splice(i, 1);
    }
    owned.length = 0;
  }
  function disposeMaterial(mat) {
    if (!mat || mat === surface) return;
    if (mat.map) mat.map.dispose();
    mat.dispose();
  }
  // A swappable room slot owns its own group, static piles, callbacks, picks,
  // screens and meters so changing a style disposes and rebuilds only that piece.
  function slot(build) {
    const group = new T.Group();
    scene.add(group);
    const ownedFrames = [], ownedUpdates = [], ownedPicks = [], ownedMeters = [], ownedScreens = [];
    const slotPiles = new Map(), slotMeterPiles = new Map();
    let slotMetering = false;
    const slotScene = {
      add: (...objs) => group.add(...objs),
      remove: (...objs) => group.remove(...objs)
    };
    const slotSolid = (geo, c, x, y, z, rx = 0, ry = 0, rz = 0) => {
      const id = geo.type + JSON.stringify(geo.parameters);
      const book = slotMetering ? slotMeterPiles : slotPiles;
      if (!book.has(id)) book.set(id, { geo, items: [] });
      const matrix = new T.Matrix4().makeRotationFromEuler(new T.Euler(rx, ry, rz)).setPosition(x, y, z);
      book.get(id).items.push({ matrix, color: new T.Color(c) });
    };
    const slotBox = (c, x, y, z, w, h, d, r = 0, ...rot) => {
      slotSolid(r ? new RoundedBoxGeometry(w, h, d, r > 0.1 ? 2 : 1, r) : new T.BoxGeometry(w, h, d), c, x, y, z, ...rot);
    };
    const slotTube = (c, x, y, z, r, h, rx = 0, top = r) => {
      slotSolid(new T.CylinderGeometry(top, r, h, 32), c, x, y, z, rx);
    };
    const slotMesh = (geo, mat, x, y, z, rx = 0) => {
      const m = new T.Mesh(geo, mat);
      m.position.set(x, y, z);
      m.rotation.x = rx;
      group.add(m);
      return m;
    };
    const slotScreen = (x, y, z, w, h, paint, rx = 0, live = false) => {
      const { map, g } = canvas(Math.round(w * 128), Math.round(h * 128));
      const m = slotMesh(new T.PlaneGeometry(w, h), new T.MeshBasicMaterial({ map, toneMapped: false }), x, y, z, rx);
      g.scale(128, 128);
      if (live) {
        const say = sticky();
        const fn = (d) => {
          g.save();
          paint(g, d, w, h, say);
          g.restore();
          map.needsUpdate = true;
        };
        updates.push(fn);
        ownedUpdates.push(fn);
      } else {
        const entry = { g, map, paint, w, h, last: null, say: sticky() };
        screens.push(entry);
        ownedScreens.push(entry);
      }
      return m;
    };
    const slotPick = (id, x, y, z, w, h, d) => {
      const m = new T.Mesh(new T.BoxGeometry(w, h, d));
      m.position.set(x, y, z);
      m.updateMatrixWorld();
      m.userData.id = id;
      picks.push(m);
      ownedPicks.push(m);
      return m;
    };
    const slotMeter = (fn) => {
      slotMetering = true;
      fn();
      slotMetering = false;
    };
    const slotMeterMesh = (m) => {
      m.visible = metersOn;
      meters.push(m);
      ownedMeters.push(m);
      return m;
    };
    const slotFrames = { push: (...fns) => { frames.push(...fns); ownedFrames.push(...fns); } };
    const slotUpdates = { push: (...fns) => { updates.push(...fns); ownedUpdates.push(...fns); } };
    const sk = {
      scene: slotScene, solid: slotSolid, box: slotBox, tube: slotTube, mesh: slotMesh,
      screen: slotScreen, pick: slotPick, anchor, updates: slotUpdates, frames: slotFrames,
      picks: ownedPicks, anchors, meterMesh: slotMeterMesh, meter: slotMeter, setMeters,
      get selected() { return api.selected; }
    };
    function cleanup() {
      removeAll(frames, ownedFrames);
      removeAll(updates, ownedUpdates);
      for (const p of ownedPicks) {
        const i = picks.indexOf(p);
        if (i >= 0) picks.splice(i, 1);
        p.geometry?.dispose();
        disposeMaterial(p.material);
      }
      ownedPicks.length = 0;
      removeAll(meters, ownedMeters);
      removeAll(screens, ownedScreens);
      group.traverse((o) => {
        if (o === group) return;
        o.geometry?.dispose();
        if (Array.isArray(o.material)) o.material.forEach(disposeMaterial);
        else disposeMaterial(o.material);
      });
      group.clear();
      slotPiles.clear();
      slotMeterPiles.clear();
      slotMetering = false;
    }
    return function rebuild(...args) {
      cleanup();
      build(sk, ...args);
      flushPiles(group, slotPiles, slotMeterPiles, ownedMeters);
      group.traverse((o) => {
        if (o.isLight) o.layers.enable(1);
        if (o.material?.isMeshStandardMaterial && !o.material.transparent) {
          o.castShadow = o.receiveShadow = o.layers.isEnabled(1);
        }
      });
    };
  }
  function finish() {
    flushPiles(scene, piles, meterPiles);
  }
  const api = { scene, solid, box, tube, mesh, screen, painted, pick, anchor, updates, frames, picks, anchors, finish, slot, paintScreens, meterMesh, meter, setMeters };
  return api;
}

// Digits in equal cells, so a shown number keeps its digits in place; the
// canvas has no tabular-nums, and Barlow's digits are not equal wide.
export function digits(g, s, x, y, size, c = "#f4f7ff", width = 10, align = "left") {
  if (capture) capture.push(s);
  g.save();
  g.scale(1 / 128, 1 / 128);
  g.textBaseline = "middle";
  g.font = "600 " + size * 128 + "px Barlow";
  g.fillStyle = c;
  const cell = g.measureText("0").width;
  const chars = [...s];
  const adv = chars.map((ch) => (ch >= "0" && ch <= "9" ? cell : g.measureText(ch).width));
  const total = adv.reduce((n, v) => n + v, 0);
  // Narrower letters where it would run into what is beside it.
  const fit = Math.min(1, width * 128 / total);
  g.translate(x * 128, 0);
  g.scale(fit, 1);
  let cx = align === "right" ? -total : 0;
  chars.forEach((ch, i) => {
    g.fillText(ch, ch >= "0" && ch <= "9" ? cx + (cell - g.measureText(ch).width) / 2 : cx, y * 128);
    cx += adv[i];
  });
  g.restore();
}

export function text(g, s, x, y, size, c = "#f4f7ff", width = 10, align = "left") {
  // A row mid-fade changes its alpha every paint; the key must notice that,
  // or the fade would never be seen.
  if (capture) capture.push(g.globalAlpha === 1 ? s : s + "@" + Math.round(g.globalAlpha * 40));
  g.save();
  g.scale(1 / 128, 1 / 128);
  g.textAlign = align;
  g.textBaseline = "middle";
  g.font = "600 " + size * 128 + "px Barlow";
  g.fillStyle = c;
  g.fillText(s, x * 128, y * 128, width * 128);
  g.restore();
}

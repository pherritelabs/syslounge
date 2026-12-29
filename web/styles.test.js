import { test } from "node:test";
import assert from "node:assert/strict";
import * as T from "three";
import { STYLES, DEFAULTS, THEMES, resolvePreferences, applyTheme, matchingTheme } from "./room/styles.js";
import { kit } from "./room/kit.js";
import { hardware } from "./room/hardware.js";
import { workshop } from "./room/workshop.js";
import { network } from "./room/network.js";
import { graphics } from "./room/graphics.js";
import { battery } from "./room/battery.js";
import { storage } from "./room/storage.js";
import { door } from "./room/door.js";
import { fadedAlphaAt } from "./room/studio.js";
import { layout } from "./layout.js";
import { snapshot } from "./dev/made-up.js";
import { shaper } from "./live.js";

const VISUAL_KEYS = ["mood", "floor", "lounge", "rug", "shelf", "board", "desk", "cpu", "ram", "net", "gpu", "battery"];

test("resolvePreferences fills defaults for null, empty, partial, and invalid values", () => {
  assert.deepEqual(resolvePreferences(null), DEFAULTS);
  assert.deepEqual(resolvePreferences(undefined), DEFAULTS);
  assert.deepEqual(resolvePreferences({}), DEFAULTS);
  assert.deepEqual(resolvePreferences("corrupt"), DEFAULTS);

  const partial = resolvePreferences({ mood: "night", floor: "walnut", stage: "faded", lounge: "daybed", rug: "kilim", board: "chalk", ram: "dimm", battery: "bench", meters: false });
  assert.equal(partial.mood, "night");
  assert.equal(partial.floor, "walnut");
  assert.equal(partial.stage, "faded");
  assert.equal(partial.lounge, "daybed");
  assert.equal(partial.rug, "kilim");
  assert.equal(partial.board, "chalk");
  assert.equal(partial.ram, "dimm");
  assert.equal(partial.battery, "bench");
  assert.equal(partial.meters, false);
  assert.equal(partial.extras, true);
  assert.equal(partial.desk, DEFAULTS.desk);
  assert.equal(partial.gpu, DEFAULTS.gpu);

  // Migrate Wave 1/2 saved settings without explicit `rug`.
  assert.equal(resolvePreferences({ lounge: "sage" }).rug, "oatmeal");
  assert.equal(resolvePreferences({ lounge: "cognac" }).rug, "oatmeal");
  assert.equal(resolvePreferences({ lounge: "midnight" }).rug, "midnight");
  assert.equal(resolvePreferences({ lounge: "petrol" }).rug, "terracotta");

  const invalid = resolvePreferences({
    mood: "sunset",
    floor: "marble",
    stage: "floating",
    lounge: 42,
    rug: "shag",
    shelf: null,
    board: "easel",
    desk: "invalid",
    cpu: "quantum",
    ram: "ddr9",
    net: "modem",
    gpu: "voodoo",
    battery: "aa",
    motion: "fast",
    pastime: "sleep",
    extras: "no",
    meters: 0
  });
  assert.deepEqual(invalid, DEFAULTS);
});

test("every theme uses only valid STYLES values", () => {
  for (const [id, theme] of Object.entries(THEMES)) {
    assert(typeof theme.label === "string" && theme.label.length > 0, id + " missing label");
    for (const key of VISUAL_KEYS) {
      assert(STYLES[key].includes(theme[key]), `${id}.${key}=${theme[key]} is not valid`);
    }
  }
});

test("applyTheme updates all visual fields and preserves behavior fields", () => {
  const start = {
    ...DEFAULTS,
    extras: false,
    meters: false,
    motion: "calm",
    pastime: "bare",
    stage: "faded"
  };
  for (const [id, theme] of Object.entries(THEMES)) {
    const next = applyTheme(start, id);
    assert.equal(next.extras, false);
    assert.equal(next.meters, false);
    assert.equal(next.motion, "calm");
    assert.equal(next.pastime, "bare");
    assert.equal(next.stage, "faded");
    for (const key of VISUAL_KEYS) {
      assert.equal(next[key], theme[key]);
    }
  }
  assert.equal(applyTheme(start, "nonexistent"), start);
});

test("matchingTheme detects exact matches and clears on any single change", () => {
  for (const id of Object.keys(THEMES)) {
    const prefs = applyTheme(DEFAULTS, id);
    assert.equal(matchingTheme(prefs), id);
  }
  const retro = applyTheme(DEFAULTS, "retro");
  assert.equal(matchingTheme({ ...retro, cpu: "glass" }), null);
  assert.equal(matchingTheme({ ...retro, mood: "day" }), null);
  assert.equal(matchingTheme({ ...retro, ram: "grid" }), null);
  assert.equal(matchingTheme({ ...retro, net: "glass" }), null);
  assert.equal(matchingTheme({ ...retro, gpu: "liquid" }), null);
  assert.equal(matchingTheme({ ...retro, battery: "wall" }), null);
  assert.equal(matchingTheme({ ...retro, rug: "checkered" }), null);
  assert.equal(matchingTheme({ ...retro, board: "chalk" }), null);
  assert.equal(matchingTheme({ ...retro, extras: false, pastime: "bare", stage: "faded" }), "retro");
});

test("every style of every room station builds without throwing", () => {
  const hadDoc = Object.hasOwn(globalThis, "document");
  const prevDoc = globalThis.document;
  const hadMM = Object.hasOwn(globalThis, "matchMedia");
  const prevMM = globalThis.matchMedia;
  const noop = () => {};
  const ctx = new Proxy({}, {
    get: (_, prop) => prop === "createLinearGradient" || prop === "createRadialGradient"
      ? () => ({ addColorStop: noop })
      : prop === "measureText"
        ? () => ({ width: 10 })
        : noop
  });
  globalThis.document = { createElement: () => ({ width: 0, height: 0, getContext: () => ctx }) };
  globalThis.matchMedia = () => ({ matches: false });
  try {
    const dLaptop = shaper().shape(snapshot(0, { pc: "laptop" }));
    const dGpu = shaper().shape(snapshot(0, {}));
    const planLaptop = layout(dLaptop);
    const planGpu = layout(dGpu);
    const k = kit(new T.Scene());
    const hw = hardware(k, dLaptop);
    const ws = workshop(k, planLaptop);
    const net = network(k, dLaptop);
    const gpu = graphics(k, dGpu);
    const bat = battery(k, dLaptop, planLaptop);
    const d = door(k);
    void planGpu;

    for (const s of STYLES.cpu) hw.setCpu(s);
    for (const s of STYLES.ram) hw.setRam(s);
    for (const s of STYLES.lounge) ws.setLounge(s);
    for (const s of STYLES.rug) {
      ws.setRug(s, false);
      ws.setRug(s, true);
    }
    for (const s of STYLES.shelf) {
      ws.setShelf(s, false);
      ws.setShelf(s, true);
    }
    for (const s of STYLES.board) {
      ws.setBoard(s, false);
      ws.setBoard(s, true);
    }
    for (const s of STYLES.desk) ws.setDesk(s);
    ws.setDecor(false);
    ws.setDecor(true);
    for (const s of STYLES.net) net.setNet(s);
    for (const s of STYLES.gpu) gpu.setGpu(s);
    for (const s of STYLES.battery) bat.setBattery(s);
    for (const s of STYLES.stage) d.setStage(s);
  } finally {
    if (hadDoc) globalThis.document = prevDoc;
    else delete globalThis.document;
    if (hadMM) globalThis.matchMedia = prevMM;
    else delete globalThis.matchMedia;
  }
});

test("fadedAlphaAt covers room furniture, vanishes at outer edges, and feathers smoothly", () => {
  const opaquePoints = [
    [-12.15, 1.65],  // floor lamp
    [-12.5, 4.8],    // sofa
    [-12.6, -5.8],   // CPU rack
    [0, 9.5],        // front storage
    [14.49, -1.04],  // door arch
    [15.4, 0.25]     // door rug
  ];
  for (const [x, z] of opaquePoints) {
    assert.equal(fadedAlphaAt(x, z), 1, `expected opaque at (${x}, ${z})`);
  }

  for (const z of [-12.05, -5, 0, 5, 15.25]) {
    assert.equal(fadedAlphaAt(-18.5, z), 0, `expected 0 at left edge (-18.5, ${z})`);
    assert.equal(fadedAlphaAt(20.5, z), 0, `expected 0 at right edge (20.5, ${z})`);
  }
  for (const x of [-18.5, -8, 0, 10, 20.5]) {
    assert.equal(fadedAlphaAt(x, -12.05), 0, `expected 0 at back edge (${x}, -12.05)`);
    assert.equal(fadedAlphaAt(x, 15.25), 0, `expected 0 at front edge (${x}, 15.25)`);
  }

  const featherPoints = [
    [-15.0, 2.0],
    [18.0, 0.2],
    [0, -9.5],
    [0, 12.8]
  ];
  for (const [x, z] of featherPoints) {
    const a = fadedAlphaAt(x, z);
    assert(a > 0 && a < 1, `expected feathered alpha at (${x}, ${z}), got ${a}`);
  }

  // Monotonic drop outward across the left feather band.
  let prev = fadedAlphaAt(-12.9, 2.0);
  for (const x of [-13.5, -14.5, -15.5, -16.5, -17.5]) {
    const cur = fadedAlphaAt(x, 2.0);
    assert(cur <= prev, `expected monotonic falloff at x=${x}: ${cur} <= ${prev}`);
    prev = cur;
  }
});

test("network fiber pulses survive style swaps and storage beads do not overflow", () => {
  const hadDoc = Object.hasOwn(globalThis, "document");
  const prevDoc = globalThis.document;
  const hadMM = Object.hasOwn(globalThis, "matchMedia");
  const prevMM = globalThis.matchMedia;
  const noop = () => {};
  const ctx = new Proxy({}, {
    get: (_, prop) => prop === "createLinearGradient" || prop === "createRadialGradient"
      ? () => ({ addColorStop: noop })
      : prop === "measureText"
        ? () => ({ width: 10 })
        : noop
  });
  globalThis.document = { createElement: () => ({ width: 0, height: 0, getContext: () => ctx }) };
  globalThis.matchMedia = () => ({ matches: false });
  try {
    const d = shaper().shape(snapshot(0, {}));
    const plan = layout(d);
    const scene = new T.Scene();
    const k = kit(scene);
    const net = network(k, d);
    storage(k, d, plan);
    net.setNet("patchbay");
    net.setNet("glass");

    k.updates.forEach((fn) => fn(d));
    for (let f = 0; f < 40; f++) {
      k.frames.forEach((fn) => fn(1 / 60, f / 60, false, d));
    }

    const beadMeshes = [];
    scene.traverse((o) => {
      if (o.isInstancedMesh && o.geometry?.type === "IcosahedronGeometry") beadMeshes.push(o);
    });
    assert.equal(beadMeshes.length, 2, "expected separate live bead meshes for network and storage");

    const storageBeads = beadMeshes.find((m) => m.parent === scene);
    const netBeads = beadMeshes.find((m) => m.parent !== scene);
    assert(storageBeads, "expected storage bead mesh attached directly to scene");
    assert(netBeads, "expected network bead mesh attached inside slot group");

    const hasScaledBead = (m) => {
      const mat = new T.Matrix4();
      for (let i = 0; i < m.count; i++) {
        m.getMatrixAt(i, mat);
        const e = mat.elements;
        if (Math.hypot(e[0], e[1], e[2]) > 0.05) return true;
      }
      return false;
    };

    assert.equal(netBeads.count, 96);
    assert(hasScaledBead(netBeads), "expected at least one visible network fiber pulse bead");
    assert.equal(storageBeads.count, d.drives.length * 8);
    assert(hasScaledBead(storageBeads), "expected at least one visible storage drive bead");

    k.setMeters(false);
    assert.equal(storageBeads.visible, false);
    assert.equal(netBeads.visible, true);
  } finally {
    if (hadDoc) globalThis.document = prevDoc;
    else delete globalThis.document;
    if (hadMM) globalThis.matchMedia = prevMM;
    else delete globalThis.matchMedia;
  }
});

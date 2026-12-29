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
import { layout } from "./layout.js";
import { snapshot } from "./dev/made-up.js";
import { shaper } from "./live.js";

const VISUAL_KEYS = ["mood", "floor", "lounge", "rug", "shelf", "board", "desk", "cpu", "ram", "net", "gpu", "battery"];

test("resolvePreferences fills defaults for null, empty, partial, and invalid values", () => {
  assert.deepEqual(resolvePreferences(null), DEFAULTS);
  assert.deepEqual(resolvePreferences(undefined), DEFAULTS);
  assert.deepEqual(resolvePreferences({}), DEFAULTS);
  assert.deepEqual(resolvePreferences("corrupt"), DEFAULTS);

  const partial = resolvePreferences({ mood: "night", floor: "walnut", lounge: "daybed", rug: "kilim", board: "chalk", ram: "dimm", battery: "bench", meters: false });
  assert.equal(partial.mood, "night");
  assert.equal(partial.floor, "walnut");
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
    pastime: "bare"
  };
  for (const [id, theme] of Object.entries(THEMES)) {
    const next = applyTheme(start, id);
    assert.equal(next.extras, false);
    assert.equal(next.meters, false);
    assert.equal(next.motion, "calm");
    assert.equal(next.pastime, "bare");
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
  assert.equal(matchingTheme({ ...retro, extras: false, pastime: "bare" }), "retro");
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
  } finally {
    if (hadDoc) globalThis.document = prevDoc;
    else delete globalThis.document;
    if (hadMM) globalThis.matchMedia = prevMM;
    else delete globalThis.matchMedia;
  }
});

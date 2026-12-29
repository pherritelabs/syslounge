import { test } from "node:test";
import assert from "node:assert/strict";
import { STYLES, DEFAULTS, THEMES, resolvePreferences, applyTheme, matchingTheme } from "./room/styles.js";

const VISUAL_KEYS = ["mood", "floor", "lounge", "shelf", "desk", "cpu", "ram", "net", "gpu", "battery"];

test("resolvePreferences fills defaults for null, empty, partial, and invalid values", () => {
  assert.deepEqual(resolvePreferences(null), DEFAULTS);
  assert.deepEqual(resolvePreferences(undefined), DEFAULTS);
  assert.deepEqual(resolvePreferences({}), DEFAULTS);
  assert.deepEqual(resolvePreferences("corrupt"), DEFAULTS);

  const partial = resolvePreferences({ mood: "night", floor: "walnut", ram: "dimm", battery: "bench", meters: false });
  assert.equal(partial.mood, "night");
  assert.equal(partial.floor, "walnut");
  assert.equal(partial.ram, "dimm");
  assert.equal(partial.battery, "bench");
  assert.equal(partial.meters, false);
  assert.equal(partial.extras, true);
  assert.equal(partial.desk, DEFAULTS.desk);
  assert.equal(partial.gpu, DEFAULTS.gpu);

  const invalid = resolvePreferences({
    mood: "sunset",
    floor: "marble",
    lounge: 42,
    shelf: null,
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
  assert.equal(matchingTheme({ ...retro, extras: false, pastime: "bare" }), "retro");
});

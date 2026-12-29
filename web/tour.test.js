import { test } from "node:test";
import assert from "node:assert/strict";
import { tourSteps, pickTourRobot, robotBadge, shouldAutoStartTour, TOUR_STORE_KEY } from "./tour.js";
import { layout } from "./layout.js";
import { snapshot } from "./dev/made-up.js";
import { shaper } from "./live.js";

test("tourSteps adapts to installed hardware and uses real memory figures", () => {
  const desktop = shaper().shape(snapshot(0, {}));
  const desktopSteps = tourSteps(desktop, layout(desktop));
  const desktopIds = desktopSteps.map((s) => s.id);
  assert.deepEqual(desktopIds, [
    "welcome",
    "agents",
    "workshop",
    "processor",
    "memory",
    "graphics",
    "internet",
    "storage"
  ]);
  assert.equal(desktopSteps.find((s) => s.id === "agents").trackRobot, true);
  assert.equal(desktopSteps.find((s) => s.id === "welcome").overview, true);

  const memGb = Math.round(desktop.machine.memory_total / 2 ** 30);
  const unit = Math.max(1, 2 ** Math.ceil(Math.log2(memGb / 128)));
  const memBody = desktopSteps.find((s) => s.id === "memory").body;
  assert(memBody.includes(`${unit} GB`), `expected unit ${unit} GB in "${memBody}"`);
  assert(memBody.includes(`${memGb} GB total`), `expected total ${memGb} GB in "${memBody}"`);

  const laptop = shaper().shape(snapshot(0, { pc: "laptop" }));
  const laptopPlan = layout(laptop);
  const laptopSteps = tourSteps(laptop, laptopPlan);
  const batStep = laptopSteps.find((s) => s.id === "battery");
  assert(batStep, "laptop should include battery step");
  assert(laptopSteps.find((s) => s.id === "graphics"), "laptop should include graphics step");
  assert.equal(batStep.spot[0], laptopPlan.front.battery.x);

  const small = shaper().shape(snapshot(0, { small: true }));
  const smallIds = tourSteps(small, layout(small)).map((s) => s.id);
  assert(!smallIds.includes("graphics"), "small PC without GPU should omit graphics step");
  assert(!smallIds.includes("battery"), "small PC without battery should omit battery step");

  for (const steps of [desktopSteps, laptopSteps, tourSteps(small, layout(small))]) {
    for (const s of steps) {
      assert(typeof s.id === "string" && s.id.length > 0);
      assert(typeof s.title === "string" && s.title.length > 0);
      assert(typeof s.body === "string" && s.body.length > 0);
      assert(Array.isArray(s.spot) && s.spot.length === 6 && s.spot.every(Number.isFinite));
    }
  }
});

test("pickTourRobot prefers visible active non-helper sessions", () => {
  assert.equal(pickTourRobot([]), null);
  assert.equal(pickTourRobot(null), null);

  const localBot = { key: "local", vis: 1, local: { busy: true } };
  const helperBot = { key: "claude:1/h1", vis: 1, s: { key: "claude:1" }, helper: true };
  const residentBot = { key: "codex", vis: 1, state: "resting" };
  const activeBot = { key: "claude:1", vis: 1, s: { key: "claude:1", activity: "files", steps: [] } };
  const hiddenActive = { key: "grok:2", vis: 0.1, s: { key: "grok:2", activity: "command", steps: [] } };

  assert.equal(pickTourRobot([hiddenActive, localBot, helperBot, residentBot, activeBot]), activeBot);
  assert.equal(pickTourRobot([localBot, helperBot, residentBot]), helperBot);
  assert.equal(pickTourRobot([localBot, residentBot]), residentBot);
  assert.equal(pickTourRobot([localBot]), localBot);
  assert.equal(pickTourRobot([hiddenActive]), hiddenActive);
});

test("robotBadge formats live status for sessions, residents, and local models", () => {
  assert.equal(robotBadge(null), "");
  assert.equal(robotBadge({ key: "local", local: { busy: true } }), "Local models · GPU active");
  assert.equal(robotBadge({ key: "local", local: { busy: false } }), "Local models · loaded");
  assert.equal(robotBadge({ key: "codex", state: "open" }), "Codex · open");
  assert.equal(robotBadge({ key: "claude", state: "resting" }), "Claude · resting");
  assert.equal(
    robotBadge({ key: "claude:1", s: { key: "claude:1", activity: "command", steps: [] }, a: { activity: "command", steps: [] } }),
    "Claude · running a command"
  );
});

test("shouldAutoStartTour checks storage safely", () => {
  const store = new Map();
  const mock = { getItem: (k) => store.get(k) ?? null };
  assert.equal(shouldAutoStartTour(mock), true);
  store.set(TOUR_STORE_KEY, "1");
  assert.equal(shouldAutoStartTour(mock), false);
  assert.equal(shouldAutoStartTour(null), false);
  assert.equal(shouldAutoStartTour({ getItem() { throw new Error("blocked"); } }), false);
});

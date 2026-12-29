import * as T from "three";
import { panels, list } from "./panels.js";
import { hideNames } from "./feed.js";
import { steady } from "./steady.js";
import { frameClock, isLively, resolution } from "./pace.js";
import { layout } from "./layout.js";
import { kit } from "./room/kit.js";
import { exhibit } from "./room/cache.js";
import { studio, shadows } from "./room/studio.js";
import { hardware } from "./room/hardware.js";
import { network, sockets } from "./room/network.js";
import { graphics } from "./room/graphics.js";
import { storage } from "./room/storage.js";
import { servers } from "./room/servers.js";
import { battery } from "./room/battery.js";
import { workshop } from "./room/workshop.js";
import { door } from "./room/door.js";
import { crew } from "./robots/crew.js";
import { cameraRig } from "./camera.js";
import { resolvePreferences, applyTheme, matchingTheme } from "./room/styles.js";
import { createTour, shouldAutoStartTour } from "./tour.js";

const $ = (s) => document.querySelector(s);
const priv = () => new URL(location.href).searchParams.has("private");
// The walk in happens once per visit: after a reload within ten minutes, or
// with reduced motion, everybody is at their place at once.
export const walkedRecently = (now, walkedAt, reduced) => reduced || now - walkedAt < 600000;

// One feed source (live or demo) builds the room once the first reading is there.
export async function boot(feed) {
  let base = null;
  const paint = () => {
    $("#summary").textContent = feed.summary(base, performance.now());
  };
  paint();
  const watch = setInterval(() => {
    if (!base) paint();
  }, 250);
  const canvas = document.createElement("canvas");
  const context = canvas.getContext("webgl2", { antialias: false, alpha: true });
  if (!context) {
    clearInterval(watch);
    return fallback(feed);
  }
  try {
    base = await feed.first();
    clearInterval(watch);
    await startRoom(canvas, context, feed, base);
  } catch (error) {
    clearInterval(watch);
    $("#summary").textContent = error.message;
    console.error(error);
  }
}

async function startRoom(canvas, context, feed, first) {
  await document.fonts.load("600 32px Barlow");
  const renderer = new T.WebGLRenderer({ canvas, context, antialias: false, alpha: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio, 1.5));
  document.querySelector("main").append(canvas);
  const scene = new T.Scene(), k = kit(scene);
  k.rest = false;
  const prefsPanel = $("#preferences"), settings = $("#settings"), closeSettingsBtn = $("#close-settings");
  const extras = $("#extras"), pastime = $("#pastime"), mood = $("#mood");
  const floor = $("#floor"), stage = $("#stage"), lounge = $("#lounge"), rug = $("#rug"), shelf = $("#shelf"), board = $("#board"), desk = $("#desk"), cpu = $("#cpu");
  const ram = $("#ram"), net = $("#net"), gpu = $("#gpu"), bat = $("#battery");
  const gpuField = $("#gpu-field"), batteryField = $("#battery-field");
  const over = $("#over"), motion = $("#motion");
  const themeButtons = [...prefsPanel.querySelectorAll("[data-theme]")];
  const metersPanel = $("#meters");
  const storeKey = "syslounge.room";
  const unavailable = () => { $("#saved").textContent = "For this visit only"; };
  let saved = null;
  try {
    saved = JSON.parse(localStorage.getItem(storeKey));
  } catch { unavailable(); }
  const writeControls = (p) => {
    extras.checked = p.extras;
    over.checked = p.meters;
    mood.value = p.mood;
    motion.value = p.motion;
    pastime.value = p.pastime;
    floor.value = p.floor;
    stage.value = p.stage;
    lounge.value = p.lounge;
    rug.value = p.rug;
    shelf.value = p.shelf;
    board.value = p.board;
    desk.value = p.desk;
    cpu.value = p.cpu;
    ram.value = p.ram;
    net.value = p.net;
    gpu.value = p.gpu;
    bat.value = p.battery;
    const active = matchingTheme(p);
    for (const btn of themeButtons) btn.setAttribute("aria-pressed", String(btn.dataset.theme === active));
  };
  const readControls = () => resolvePreferences({
    extras: extras.checked,
    meters: over.checked,
    mood: mood.value,
    motion: motion.value,
    pastime: pastime.value,
    floor: floor.value,
    stage: stage.value,
    lounge: lounge.value,
    rug: rug.value,
    shelf: shelf.value,
    board: board.value,
    desk: desk.value,
    cpu: cpu.value,
    ram: ram.value,
    net: net.value,
    gpu: gpu.value,
    battery: bat.value
  });
  k.preferences = resolvePreferences(saved);
  writeControls(k.preferences);
  metersPanel.hidden = !k.preferences.meters;
  const paintMood = () => {
    document.body.classList.toggle("mood-day", k.preferences.mood === "day");
    document.body.classList.toggle("mood-night", k.preferences.mood === "night");
  };
  paintMood();
  const d = first, plan = layout(d), rig = cameraRig(renderer, d.gpus.length, plan.front.storageX);
  gpuField.hidden = !d.gpus.length;
  batteryField.hidden = !d.battery;
  const roomStudio = studio(k, renderer, plan, { floor: k.preferences.floor, bare: k.preferences.pastime === "bare", stage: k.preferences.stage });
  const roomHardware = hardware(k, d, k.preferences);
  const roomWorkshop = workshop(k, plan, k.preferences);
  const roomNetwork = network(k, d, k.preferences);
  const roomGraphics = graphics(k, d, k.preferences);
  storage(k, d, plan);
  servers(k, d, plan);
  const roomBattery = battery(k, d, plan, k.preferences);
  const setDoorBots = door(k, { stage: k.preferences.stage });
  k.finish();
  k.retune = shadows(scene, renderer);
  k.retune(k.preferences);
  k.setMeters(k.preferences.meters);
  const walked = Number(sessionStorage.getItem("syslounge-arrived")) || 0;
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const instant = walkedRecently(Date.now(), walked, reduced.matches);
  if (!instant) sessionStorage.setItem("syslounge-arrived", String(Date.now()));
  const bots = await crew(k, d, plan, { instant });
  plan.bots = bots;
  sockets(k, bots, plan.slots);
  setDoorBots(bots);
  const draw = exhibit(renderer, scene, rig.camera);
  const st = steady();
  st.aim(first);
  const start = performance.now();
  let prev = 0, second = -1, shown = null, painted = -1e9;
  const table = $("section");
  const refresh = () => k.updates.forEach((fn) => fn(current));
  let current = null, base = first;
  const repaint = () => {
    current = priv() ? hideNames(st.view()) : st.view();
    refresh();
  };
  repaint();
  const closeSettings = (resetCamera = true) => {
    if (prefsPanel.hidden) return;
    prefsPanel.hidden = true;
    settings.setAttribute("aria-pressed", "false");
    if (resetCamera) rig.reset();
  };
  k.closeSettings = closeSettings;
  settings.hidden = false;
  settings.onclick = () => {
    if (!prefsPanel.hidden) return closeSettings(true);
    k.endTour?.(false);
    rig.dismiss?.();
    prefsPanel.hidden = false;
    settings.setAttribute("aria-pressed", "true");
    rig.reset();
  };
  closeSettingsBtn.onclick = () => closeSettings(true);
  const applyPreferences = (next) => {
    const prev = k.preferences;
    const prevBare = prev.pastime === "bare";
    const nextBare = next.pastime === "bare";
    k.preferences = next;
    writeControls(next);
    try { localStorage.setItem(storeKey, JSON.stringify(next)); } catch { unavailable(); }
    if (prev.floor !== next.floor || prevBare !== nextBare || prev.stage !== next.stage) roomStudio.setFloor(next.floor, nextBare, next.stage);
    if (prev.stage !== next.stage) setDoorBots.setStage(next.stage);
    if (prev.lounge !== next.lounge) roomWorkshop.setLounge(next.lounge);
    if (prev.rug !== next.rug || prevBare !== nextBare) roomWorkshop.setRug(next.rug, nextBare);
    if (prev.shelf !== next.shelf || prevBare !== nextBare) roomWorkshop.setShelf(next.shelf, nextBare);
    if (prev.board !== next.board || prevBare !== nextBare) roomWorkshop.setBoard(next.board, nextBare);
    if (prev.desk !== next.desk) roomWorkshop.setDesk(next.desk);
    if (prevBare !== nextBare) roomWorkshop.setDecor(nextBare);
    if (prev.cpu !== next.cpu) roomHardware.setCpu(next.cpu);
    if (prev.ram !== next.ram) roomHardware.setRam(next.ram);
    if (prev.net !== next.net) roomNetwork.setNet(next.net);
    if (prev.gpu !== next.gpu && d.gpus.length) roomGraphics.setGpu(next.gpu);
    if (prev.battery !== next.battery && d.battery) roomBattery.setBattery(next.battery);
    k.retune?.(next);
    k.setMeters?.(next.meters);
    renderer.shadowMap.needsUpdate = true;
    draw.invalidate();
    flash();
    metersPanel.hidden = !next.meters;
    paintMood();
    refresh();
  };
  prefsPanel.onchange = () => applyPreferences(readControls());
  prefsPanel.querySelector("form").onsubmit = (e) => { e.preventDefault(); closeSettings(true); };
  for (const btn of themeButtons) {
    btn.onclick = () => applyPreferences(applyTheme(k.preferences, btn.dataset.theme));
  }
  prefsPanel.onkeydown = (e) => { if (e.key !== "Escape") e.stopPropagation(); };
  // A card in the middle of the room while no agent is found yet.
  const card = document.createElement("div");
  card.id = "no-agents";
  card.hidden = true;
  card.textContent = "No agents found yet. Start Claude Code, Codex, OpenCode or Hermes in a terminal, and it will walk in.";
  document.querySelector("main").append(card);
  k.frames.push(() => { card.hidden = !(current?.empty && !k.rest); });
  panels(k, rig, bots, repaint);
  const due = frameClock(), ratio = resolution(renderer.getPixelRatio());
  let lastActive = performance.now(), immediate = true;
  const touch = () => { lastActive = performance.now(); };
  const flash = () => { immediate = true; lastActive = performance.now(); };
  for (const ev of ["pointermove", "wheel", "touchstart", "touchmove"]) {
    addEventListener(ev, touch, { passive: true });
  }
  for (const ev of ["pointerdown", "pointerup", "click"]) {
    addEventListener(ev, flash, { passive: true });
  }
  addEventListener("resize", flash);
  rig.controls.addEventListener("change", touch);
  const tour = createTour({
    rig,
    bots,
    getData: () => current || first,
    plan,
    onStart: () => {
      closeSettings(false);
      rig.dismiss?.();
      if (!table.hidden) {
        table.hidden = true;
        $("footer").hidden = false;
        $("#list").textContent = "List view";
      }
      flash();
    },
    onEnd: () => { flash(); }
  });
  k.startTour = (i = 0) => tour.start(i);
  k.endTour = (restore = true) => tour.end(restore);
  k.toggleTour = () => tour.toggle();
  k.tourActive = () => tour.active();
  rig.onNav = () => tour.end(false);
  $("#what").onclick = () => tour.toggle();
  $("#replay-tour").onclick = () => {
    closeSettings(false);
    tour.start(0);
  };
  try {
    if (shouldAutoStartTour(localStorage)) {
      setTimeout(() => {
        if (!prefsPanel.hidden || !table.hidden || !$("aside").hidden || k.selected || tour.active()) return;
        tour.start(0);
      }, 900);
    }
  } catch {}
  function frame(ms) {
    const t = Math.max(0, (ms - start) / 1000);
    if (Math.floor(t) !== second) {
      second = Math.floor(t);
      const d = feed.next(second);
      if (d) {
        base = d;
        st.aim(d);
        repaint();
        $("#summary").textContent = feed.summary(base, performance.now());
        immediate = true;
      }
    }
    const active = rig.moving() || bots.lively();
    if (active) lastActive = ms;
    const lively = isLively(active, ms, lastActive);
    if (!due(ms, lively, immediate)) return;
    immediate = false;
    const dt = Math.max(1e-4, Math.min(0.15, t - prev));
    // Nothing pretends to move while the feed is silent.
    const status = feed.status(performance.now());
    k.rest = status === "stale";
    if (status !== shown) {
      shown = status;
      $("#summary").textContent = feed.summary(base, performance.now());
    }
    const calm = (k.preferences.motion === "calm" ? true
      : k.preferences.motion === "auto" && reduced.matches) || k.rest;
    if (table.hidden) {
      const scale = ratio(ms, lively);
      if (scale !== renderer.getPixelRatio()) renderer.setPixelRatio(scale);
      const view = st.at(dt);
      const room = priv() ? hideNames(view) : view;
      // Text on screens is painted at most ten times a second.
      if (ms - painted >= 100) { painted = ms; k.paintScreens(room, ms); }
      k.frames.forEach((fn) => fn(dt, t, calm, room));
      rig.update(dt);
      // The room drifts by itself after a while, unless the motion stands still.
      rig.drift?.(dt, (calm && !k.rest) || tour.active() ? 0 : active ? 0 : ms - lastActive);
      draw(ms);
    } else if (Math.floor(t) !== Math.floor(prev)) {
      // Reconcile helpers even when the table covers WebGL.
      const view = st.view();
      k.frames.forEach((fn) => fn(1, t, true, priv() ? hideNames(view) : view));
    }
    prev = t;
  }
  function wake() {
    renderer.setAnimationLoop(document.hidden ? null : frame);
  }
  document.addEventListener("visibilitychange", wake);
  wake();
  window.room = { renderer, rig, bots, picks: k.picks, anchors: k.anchors, scene };
}

function fallback(feed) {
  const start = performance.now();
  $("section").hidden = false;
  $("footer").hidden = $("#list").hidden = true;
  $("#summary").textContent = feed.label + "  ·  WebGL unavailable";
  const st = steady();
  let base = null;
  const view = (d) => (d && priv() ? hideNames(d) : d);
  const refresh = () => {
    if (base) list(view(st.view()));
  };
  $("#privacy").onclick = (e) => {
    const url = new URL(location.href);
    if (url.searchParams.has("private")) url.searchParams.delete("private");
    else url.searchParams.set("private", "1");
    history.replaceState(null, "", url);
    e.target.textContent = url.searchParams.has("private") ? "Show names" : "Hide names";
    refresh();
  };
  feed.first().then((d) => {
    base = d;
    st.aim(d);
    refresh();
  });
  setInterval(() => {
    if (document.hidden) return;
    const d = feed.next(Math.floor((performance.now() - start) / 1000));
    if (d) {
      base = d;
      st.aim(d);
      refresh();
    }
  }, 1000);
}

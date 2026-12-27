import * as T from "three";
import { panels, list } from "./panels.js";
import { hideNames } from "./feed.js";
import { steady } from "./steady.js";
import { pace, tooSoon } from "./pace.js";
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
  const context = canvas.getContext("webgl2", { antialias: true, alpha: true });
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
  const renderer = new T.WebGLRenderer({ canvas, context, antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
  document.querySelector("main").append(canvas);
  const scene = new T.Scene(), k = kit(scene);
  k.rest = false;
  const d = first, plan = layout(d), rig = cameraRig(renderer, d.gpus.length, plan.front.storageX);
  studio(k, renderer, plan);
  hardware(k, d);
  workshop(k, plan);
  network(k, d);
  graphics(k, d);
  storage(k, d, plan);
  servers(k, d, plan);
  battery(k, d, plan);
  const setDoorBots = door(k);
  k.finish();
  shadows(scene, renderer);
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
  // A card in the middle of the room while no agent is found yet.
  const card = document.createElement("div");
  card.id = "no-agents";
  card.hidden = true;
  card.textContent = "No agents found yet. Start Claude Code, Codex, OpenCode or Hermes in a terminal, and it will walk in.";
  document.querySelector("main").append(card);
  k.frames.push(() => { card.hidden = !(current?.empty && !k.rest); });
  panels(k, rig, bots, repaint);
  // The last times between two refreshes of the screen, to tell how fast it is.
  const gaps = [];
  let refreshed = 0, skipped = 0, drawn = -1e9, lastActive = performance.now(), immediate = true;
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
  function frame(ms) {
    if (refreshed > 0) {
      gaps.push(ms - refreshed);
      if (gaps.length > 31) gaps.shift();
    }
    refreshed = ms;
    const usual = gaps.length ? [...gaps].sort((a, b) => a - b)[gaps.length >> 1] : 16.67;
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
    const stride = pace({ gapMs: usual, active, now: ms, lastActive, immediate });
    if (!immediate && ++skipped < stride) return;
    if (tooSoon({ active, now: ms, lastActive, drawn, immediate })) return;
    skipped = 0;
    drawn = ms;
    immediate = false;
    const dt = Math.max(1e-4, Math.min(0.15, t - prev));
    // Nothing pretends to move while the feed is silent.
    const status = feed.status(performance.now());
    k.rest = status === "stale";
    if (status !== shown) {
      shown = status;
      $("#summary").textContent = feed.summary(base, performance.now());
    }
    const calm = reduced.matches || k.rest;
    if (table.hidden) {
      const view = st.at(dt);
      const room = priv() ? hideNames(view) : view;
      // Text on screens is painted at most ten times a second.
      if (ms - painted >= 100) { painted = ms; k.paintScreens(room, ms); }
      k.frames.forEach((fn) => fn(dt, t, calm, room));
      rig.update(dt);
      draw();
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

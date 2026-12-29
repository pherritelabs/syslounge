import * as T from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";

export function cameraRig(renderer, hasGraphics, storageX = -5.2) {
  const camera = new T.PerspectiveCamera(30, 1, 0.15, 160);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.maxPolarAngle = 1.41;
  controls.minDistance = 4;
  controls.maxDistance = 150;
  const views = { Room: [0, 1, 1.5, 3.5, 26, 31], Processor: [-8, 1.95, -3.5, 2, 9, 12], Memory: [-0.52, 2.35, -4.4, 1.2, 8.4, 10.8], Graphics: [
  8.4, 1, 4, 2, 6, 10], Internet: [7, 1.85, -2.65, 2, 10, 16.8], Storage: [storageX, .96, 8.85, 1.35, 11.3, 15.4] };
  if (!hasGraphics) delete views.Graphics;
  // The view the page was last left in returns at the next opening.
  const storeKey = "syslounge.view";
  let view = (() => {
    try {
      const v = localStorage.getItem(storeKey);
      if (v && views[v]) return v;
    } catch {}
    return "Room";
  })(), follow, tourBot, transition;
  const small = () => camera.aspect < 0.8;
  function move(target, off, instant, speed = 1.35) {
    transition = { target, off, from: controls.target.clone(), start: camera.position.clone(), elapsed: 0, speed };
    if (instant || matchMedia("(prefers-reduced-motion: reduce)").matches) update(1, true);
  }
  function viewport(overview) {
    const portrait = overview && matchMedia("(max-aspect-ratio: 4/5)").matches;
    document.body.classList.toggle("overview", portrait);
    const height = portrait ? Math.max(182, Math.min(innerHeight * 0.37, innerWidth * 0.85)) : innerHeight;
    document.body.style.setProperty("--meter-top", (86 + height) + "px");
    camera.aspect = innerWidth / height;
    camera.updateProjectionMatrix();
    renderer.setSize(innerWidth, height);
    return portrait;
  }
  function go(v, instant = false) {
    view = v;
    try { localStorage.setItem(storeKey, v); } catch {}
    follow = null;
    tourBot = null;
    controls.enablePan = true;
    const [x, y, z, ...off] = views[v];
    const portrait = viewport(v === "Room");
    const dir = new T.Vector3(...off);
    const panelOpen = !document.querySelector("aside").hidden || !document.querySelector("#preferences")?.hidden;
    const app = v === "Room" && panelOpen && innerWidth > 800;
    const inset = app ? Math.min(.44, (338 + innerWidth * .02) / innerWidth) : 0;
    // Fit both the near left corner and the landing on narrow screens.
    const fit = v === "Room" ? 1.59 : 1.47;
    dir.multiplyScalar(Math.max(1, fit / (camera.aspect * (1 - inset))));
    const shift = inset * dir.length() * camera.aspect * Math.tan(Math.PI / 12);
    // Keep the front corner above the zoom controls on narrow desktops.
    const lift = v === "Room" && !portrait
      ? 1.25 * (1 - T.MathUtils.smoothstep(camera.aspect, 1.47, 1.65)) : 0;
    move(new T.Vector3(x + shift, y, z + lift), dir, instant);
    document.querySelectorAll("nav button").forEach((b) => b.setAttribute("aria-pressed", v === b.textContent));
  }
  function track(b, instant = false) {
    viewport(false);
    follow = b;
    tourBot = null;
    controls.enablePan = false;
    // Include the hardware behind the workstations and reserve the panel edge.
    const off = small() ? new T.Vector3(1, 9, 11) : new T.Vector3(1.6, 19, 21);
    move(focus(b), off, instant);
  }
  function focus(b) {
    const {x,z} = b.model.position;
    if (small()) return new T.Vector3(x, -0.1, z + 1.1);
    const panelSpace = Math.min(3.8, 205 * 14.45 / innerHeight);
    return new T.Vector3(x * .79 + panelSpace, 2.35, .08 * z - .75);
  }
  function tourFocus(b) {
    return new T.Vector3(b.model.position.x, 1.05, b.model.position.z);
  }
  function tourTo(spot, bot = null, { overview = false, instant = false } = {}) {
    follow = null;
    tourBot = bot || null;
    controls.enablePan = !bot;
    const portrait = viewport(overview);
    if (bot) {
      const off = small() ? new T.Vector3(1.2, 6.8, 9.2) : new T.Vector3(1.6, 7.2, 10.2);
      move(tourFocus(bot), off, instant, 1.05);
      return;
    }
    const [x, y, z, ox, oy, oz] = spot;
    const dir = new T.Vector3(ox, oy, oz);
    const fit = overview ? 1.59 : 1.35;
    dir.multiplyScalar(Math.max(1, fit / camera.aspect));
    const lift = overview && !portrait
      ? 1.25 * (1 - T.MathUtils.smoothstep(camera.aspect, 1.47, 1.65)) : 0;
    move(new T.Vector3(x, y, z + lift), dir, instant, 1.05);
  }
  function update(dt, force = false) {
    if (transition) {
      const m = transition;
      m.elapsed = Math.min(1, m.elapsed + dt * (m.speed || 1.35));
      const a = m.elapsed ** 2 * (3 - 2 * m.elapsed);
      if (follow) m.target = focus(follow);
      else if (tourBot) m.target = tourFocus(tourBot);
      controls.target.lerpVectors(m.from, m.target, a);
      camera.position.lerpVectors(m.start, m.off.clone().add(m.target), a);
      if (force || m.elapsed === 1) transition = null;
    } else if (follow || tourBot) {
      if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      const targetPos = follow ? focus(follow) : tourFocus(tourBot);
      const delta = targetPos.sub(controls.target).multiplyScalar(1 - Math.exp(-dt * 7));
      if (delta.lengthSq() < 1e-9) return;
      controls.target.add(delta);
      camera.position.add(delta);
    } else return;
    controls.update();
  }
  // After a while without a touch, the camera drifts slowly round the room,
  // and stops the moment it is spoken to.
  let drifting = false;
  function drift(dt, idle) {
    const on = idle >= 45_000 && !follow && !tourBot && !transition;
    if (on !== drifting) {
      drifting = on;
      controls.autoRotate = on;
      controls.autoRotateSpeed = .4;
    }
    if (on && !transition) controls.update(dt);
  }
  controls.addEventListener("start", () => transition = null);
  for (const v in views) {
    const b = document.createElement("button");
    b.textContent = v;
    b.onclick = () => {
      rig.onNav?.();
      rig.dismiss?.();
      go(v);
    };
    document.querySelector("nav").append(b);
  }
  function resize() {
    if (follow) track(follow, true);
    else if (tourBot) tourTo(null, tourBot, { instant: true });
    else go(view, true);
  }
  const rig = { camera, controls, go, update, track, tourTo, drift, moving: () => !!transition, stop: () => {
    follow = null;
    tourBot = null;
    controls.enablePan = true;
  }, reset: () => go(view) };
  addEventListener("resize", resize);
  resize();
  return rig;
}

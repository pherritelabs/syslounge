import * as T from "three";
import { ink, black, shell, steel, gold, text } from "./kit.js";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { intensity } from "../lights.js";
import { name } from "../feed.js";
import { ownerKey } from "../live.js";
import { beadMesh, bead } from "./beads.js";

// Four stable places; every place is built with all twelve cables once and
// shows as many as its program has now.
export const PLACES = 4;
const CABLES = 12;
const TUBES = 16;

// Which place a tube belongs to, as a vertex attribute, so the four places of
// fibers stay one draw call and the shader can dim what the follow does not
// light; the tubes a place has not earned are kept out of the draw range.
const mark = (geo, place) => {
  const n = geo.attributes.position.count;
  geo.setAttribute("aPlace", new T.BufferAttribute(new Float32Array(n).fill(place), 1));
  return geo;
};

export function network(k, d, prefs = {}) {
  // Keep picks outside the swappable slot so label overlays keep valid refs.
  const hits = Array.from({ length: PLACES }, (_, i) => k.pick("net" + i, 3.42 + i * 2.51, 1.2, -5.24, 2.44, 2.3, 2));
  k.pick("Internet", 6.9, 0.5, -1.85, 6.58, 1.25, 1.34);

  const setNet = k.slot((sk, style = "switches") => {
    const { box, solid, mesh, screen, tube } = sk;
    const isPatch = style === "patchbay";
    const isGlass = style === "glass";
    const isDishes = style === "dishes";

    const cabColor = isPatch ? "#8b5632" : isDishes ? "#232c35" : "#536774";
    const bezelColor = isPatch ? "#2c241d" : isGlass ? "#364654" : isDishes ? "#171e25" : ink;
    const fiberColor = isPatch ? "#c97a49" : isGlass ? "#b8c7d4" : isDishes ? "#4e5d6b" : gold;
    const consoleBase = isPatch ? "#2c241d" : isGlass ? "#364654" : isDishes ? "#1e2730" : ink;
    const consoleTop = isPatch ? "#8b5632" : isGlass ? "#cfd8df" : isDishes ? "#455360" : shell;
    const railColor = isPatch ? gold : isGlass ? "#9aa8b4" : steel;

    const smokedGlassMat = isGlass
      ? new T.MeshStandardMaterial({ color: "#283948", transparent: true, opacity: 0.42, roughness: 0.14, depthWrite: false })
      : null;

    const pulses = [], panels = [], allGeos = [];
    const beads = beadMesh(sk, 256);
    box(consoleBase, 7.19, 0.085, -3.73, 10.48, 0.17, 4.7, 0.08);
    for (let i = 0; i < PLACES; i++) {
      const paths = [];
      const x = 3.42 + i * 2.51;
      if (isGlass) {
        // Brushed silver skeleton frame with smoked translucent enclosure.
        for (const sx of [-1.14, 1.14]) for (const sz of [-0.94, 0.94]) {
          box(railColor, x + sx, 1.19, -5.24 + sz, 0.09, 2.18, 0.09, 0.02);
        }
        box(railColor, x, 2.26, -5.24, 2.38, 0.08, 1.98, 0.02);
        box(railColor, x, 0.14, -5.24, 2.38, 0.1, 1.98, 0.02);
        mesh(new T.BoxGeometry(2.22, 2.06, 1.82), smokedGlassMat, x, 1.19, -5.24);
      } else {
        box(cabColor, x, 1.19, -5.24, 2.38, 2.18, 1.98, 0.16);
      }
      box(bezelColor, x, 1.19, -4.28, 2.21, 2, 0.22, 0.1);
      if (isPatch) {
        // Warm brass switchboard frame rails.
        for (const sx of [-1.11, 1.11]) box(gold, x + sx, 1.19, -4.2, 0.06, 2.08, 0.08, 0.015);
        for (const sy of [0.3, 1.56, 2.22]) box(gold, x, sy, -4.2, 2.28, 0.055, 0.08, 0.015);
      }
      if (isDishes) {
        // Angled mini parabolic dish and vertical whip antenna on each cabinet.
        const dx = x - 0.34, dz = -5.22;
        tube("#34404d", dx, 2.4, dz, 0.07, 0.28);
        solid(new T.CylinderGeometry(0.42, 0.18, 0.16, 24), "#cfd8df", dx, 2.58, dz + 0.06, 0.95);
        solid(new T.TorusGeometry(0.42, 0.03, 6, 24), "#8c99a6", dx, 2.6, dz + 0.08, 0.95 + Math.PI / 2);
        tube(ink, dx, 2.67, dz + 0.24, 0.025, 0.22, 0.95);
        tube("#5c6b78", x + 0.68, 2.52, -5.4, 0.02, 0.56);
        box("#ff9f43", x + 0.68, 2.82, -5.4, 0.06, 0.06, 0.06, 0.015);
      }

      const paintSign = (g, d2, w, h, alpha) => {
        const p2 = d2.network.places[i];
        g.fillStyle = "#0c1823";
        g.fillRect(0, 0, w, h);
        if (!p2) return;
        g.globalAlpha = alpha;
        text(g, name(d2, p2.owner), 0.075, 0.21, 0.31, "#eef5ff", 1.45);
        text(g, p2.connections, w - 0.08, 0.21, 0.29, "#abc1ce", 0.4, "right");
        g.globalAlpha = 1;
      };
      const face = sk.meterMesh(screen(x, 1.87, -4.15, 2.04, 0.46, (g, d2, w, h) => paintSign(g, d2, w, h, panels[i].fade)));
      sk.meter(() => {
        for (let j = 0; j < 7; j++) box(ink, x, 2.28, -5.9 + j * 0.2, 1.78, 0.025, 0.081, 0.012);
        box(black, x, 0.167, -2.77, 1.72, 0.065, 2.84, 0.02);
      });
      for (let j = 0; j < CABLES; j++) {
        const px = x + (j % 6 - 2.5) * 0.31, py = 1.31 - Math.floor(j / 6) * 0.62;
        box(black, px, py, -4.14, 0.24, 0.28, 0.12, 0.04);
        const lane = px + (j < 6 ? -0.074 : 0.074);
        const path = new T.CurvePath();
        const a = new T.Vector3(px, py, -4.13), b = new T.Vector3(lane, py - 0.2, -3.86 + j % 2 * 0.04);
        const c = new T.Vector3(lane, 0.43, b.z), e = new T.Vector3(x + (j % 6 - 2.5) * 0.26 + (j < 6 ? -0.061 : 0.061), 0.22, -3.49);
        path.add(new T.QuadraticBezierCurve3(a, new T.Vector3(lane, py, b.z), b));
        path.add(new T.LineCurve3(b, c));
        path.add(new T.QuadraticBezierCurve3(c, new T.Vector3(lane, 0.22, b.z), e));
        path.add(new T.LineCurve3(e, new T.Vector3(e.x, 0.22, -1.42)));
        paths.push(mark(new T.TubeGeometry(path, TUBES, 0.04, 6), i));
        for (const direction of [1, -1]) pulses.push({ path, i, j, direction, v: 0, ease: 1 + j % 5, off: j * 0.618 + i * 0.38 });
      }
      allGeos.push(...paths);
      const place = d.network.places[i];
      panels.push({
        hit: hits[i], g: face.material.map.image.getContext("2d"), map: face.material.map, paintSign,
        shown: Math.min(place ? place.connections : 0, CABLES), target: Math.min(place ? place.connections : 0, CABLES),
        fade: 1, owner: place ? ownerKey(place.owner) : null, strength: 1
      });
      box(bezelColor, x, 0.235, -1.43, 1.8, 0.16, 0.175, 0.038);
      for (const z of [-3.31, -2.68, -1.49]) box(railColor, x, 0.275, z, 1.77, 0.05, 0.095, 0.02);
    }

    const strengthU = { value: new T.Vector4(1, 1, 1, 1) };
    const fiberMat = new T.MeshStandardMaterial({ color: fiberColor, roughness: .44, metalness: .16 });
    fiberMat.onBeforeCompile = (s) => {
      s.uniforms.strengthV = strengthU;
      s.vertexShader = "attribute float aPlace; varying float vPlace;\n" +
        s.vertexShader.replace("#include <begin_vertex>", "#include <begin_vertex>\n vPlace = aPlace;");
      s.fragmentShader = "uniform vec4 strengthV; varying float vPlace;\n" +
        s.fragmentShader.replace("#include <opaque_fragment>", "outgoingLight *= strengthV[int(vPlace)];\n#include <opaque_fragment>");
    };
    const fibers = sk.mesh(mergeGeometries(allGeos), fiberMat, 0, 0, 0);
    const order = fibers.geometry.index;
    const baseIdx = order.array.slice();
    const perTube = baseIdx.length / (PLACES * CABLES);
    let wanted = -1;
    const reveal = () => {
      let w = 0;
      for (let i = 0; i < PLACES; i++) for (let j = 0; j < CABLES; j++) {
        if (j >= Math.round(panels[i].shown)) continue;
        const t = (i * CABLES + j) * perTube;
        for (let q = 0; q < perTube; q++) order.array[w + q] = baseIdx[t + q];
        w += perTube;
      }
      order.needsUpdate = true;
      fibers.geometry.setDrawRange(0, w);
    };
    sk.updates.push((d2) => {
      panels.forEach((panel, i) => {
        const place = d2.network.places[i];
        const key = place ? ownerKey(place.owner) : null;
        if (key !== panel.owner) {
          panel.owner = key;
          panel.fade = 0;
        }
        panel.target = place ? Math.min(place.connections, CABLES) : 0;
        panel.hit.userData.id = place ? "net" + i : null;
      });
    });
    const color = new T.Color();
    sk.frames.push((dt, t, calm, d) => {
      panels.forEach((panel, i) => {
        const place = d.network.places[i];
        const target = intensity(sk.selected, place?.owner);
        panel.strength += (target - panel.strength) * (1 - Math.exp(-dt * (calm ? 1 : 3.8 + i * .35)));
        panel.shown += (panel.target - panel.shown) * (1 - Math.exp(-dt * (calm ? 1 : 3)));
        if (panel.fade < 1) {
          panel.fade = Math.min(1, panel.fade + dt * (calm ? 1 : 2.5));
          panel.paintSign(panel.g, d, 2.04, 0.46, panel.fade);
          panel.map.needsUpdate = true;
        }
      });
      strengthU.value.set(...panels.map((p) => p.strength));
      if (panels.reduce((n, p) => n + Math.round(p.shown), 0) !== wanted) {
        wanted = panels.reduce((n, p) => n + Math.round(p.shown), 0);
        reveal();
      }
      let count = 0;
      for (const p of pulses) {
        const { path, i, j, direction } = p, panel = panels[i];
        const place = d.network.places[i];
        const u = place && j < Math.round(panel.shown) ? place : null;
        const rate = u ? (direction === 1 ? u.received_per_s : u.sent_per_s) : 0;
        const strength = k.rest ? 0 : Math.max(0, Math.min(1, Math.log10(1 + rate) / 5 - j * 7 % 12 / 15));
        count = bead(beads, p, count, dt, t, calm, strength, direction,
          color.set(direction === 1 ? "#7acbff" : "#ff84b9").multiplyScalar(panel.strength), 0.58);
      }
      beads.count = count;
      beads.instanceMatrix.needsUpdate = true;
      if (count) beads.instanceColor.needsUpdate = true;
    });

    // Operator console aligned with slots.online (x = 4.8, 6.9, 9).
    box(consoleBase, 6.9, 0.52, -1.85, 6.39, 0.99, 1.15, 0.12);
    box(consoleTop, 6.9, 1.02, -1.85, 6.58, 0.25, 1.34, 0.105);
    for (const x of [4.8, 6.9, 9]) {
      box(bezelColor, x, 1.15, -1.85, 1.98, 0.09, 1.13, 0.04);
      for (let j = 0; j < 18; j++) box(j % 7 ? railColor : gold, x - 0.78 + j % 6 * 0.173, 1.213, -1.65 + Math.floor(j / 6) * 0.126,
        0.136, 0.056, 0.091, 0.014);
      tube(railColor, x + 0.58, 1.207, -1.57, 0.197, 0.07);
      tube(black, x + 0.58, 1.25, -1.57, 0.13, 0.025);
      for (let j = 0; j < 4; j++) {
        box(black, x + 0.27 + j * 0.18, 1.206, -2.047, 0.057, 0.027, 0.44);
        box(consoleTop, x + 0.27 + j * 0.18, 1.241, -2.12 + j % 3 * 0.09, 0.133, 0.06, 0.115, 0.02);
      }
      box(black, x - 0.355, 1.206, -2.047, 1.05, 0.034, 0.46);
      for (let j = 0; j < 14; j++) box(isPatch ? "#e0a95b" : "#36a4af", x - 0.795 + j * 0.066, 1.226, -2.047, 0.039, 0.01, 0.12 + Math.sin(j * 4) * 0.085);
    }
  });

  setNet(prefs.net || "switches");
  return { setNet };
}

// A short, captive lead on the console. Nothing crosses an aisle.
export function sockets(k, bots, slots) {
  for (const [x, z] of slots.online) {
    const a = new T.Vector3(x + 0.58, 1.26, -1.57);
    const path = new T.CubicBezierCurve3(a, new T.Vector3(x + 0.58, 1.7, -1.57), new T.Vector3(x + 0.06, 1.04, z - 1.01), new T.Vector3(x, 1.19, z - 0.78));
    const cable = k.mesh(new T.TubeGeometry(path, 20, 0.04, 6), new T.MeshStandardMaterial({ color: ink }), 0, 0, 0);
    const led = k.mesh(new T.TorusGeometry(0.15, 0.032, 8, 20), new T.MeshBasicMaterial({ color: ink }), a.x, a.y, a.z, Math.PI / 2);
    let level = 0, strength = 1;
    k.frames.push((dt, t, calm) => {
      const b = bots.find((o) => o.type === "online" && Math.abs(o.pos[0] - x) < 0.02 && Math.abs(o.pos[1] - z) < 0.02);
      level += ((b ? 1 : 0) - level) * (1 - Math.exp(-dt * (calm ? 2 : 10)));
      cable.geometry.setDrawRange(0, Math.floor(level * 20 + 0.5) * 36);
      if (b) {
        strength += (intensity(k.selected, { session: b.s.key }) - strength) * (1 - Math.exp(-dt * (calm ? 1 : 5)));
        cable.material.color.copy(b.materials.get("paint").m.color).multiplyScalar(strength);
      }
      led.material.color.set(ink).lerp(cable.material.color, level);
    });
  }
}

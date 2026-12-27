import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { ink, black, steel, text } from "./kit.js";
import { name, shortCard } from "../feed.js";
import { ownerKey } from "../live.js";
import { topKey } from "../readings.js";
import { light, meter, intensity, attributable } from "../lights.js";
import { heatGlow, haze } from "./heat.js";

function impeller() {
  const vane = new T.Shape();
  vane.moveTo(-0.12, 0.11);
  vane.quadraticCurveTo(-0.21, 0.4, 0.06, 0.72);
  vane.quadraticCurveTo(0.22, 0.72, 0.4, 0.56);
  vane.quadraticCurveTo(0.08, 0.5, 0.08, 0.12);
  const blade = new T.ExtrudeGeometry(vane, { depth: 0.018, bevelSegments: 1, bevelSize: 0.012, bevelThickness: 0.012, curveSegments: 5 });
  return mergeGeometries(Array.from({ length: 9 }, (_, i) => blade.clone().rotateY(0.33).rotateZ(i * Math.PI * 2 / 9)));
}

export function graphics(k, d) {

  const off = new T.Color("#354450");
  const edges = [], hazeAreas = [];
  const fan = impeller(), satin = new T.MeshStandardMaterial({ color: "#566f83", roughness: 0.39, metalness: 0.52 });
  d.gpus.forEach((card, i) => {
    const z = 3.1 + i * 2.96, x = 7.91, angle = -0.81;
    // Lift the complete rear assembly on a matching plinth.
    const rise = i === 0 && d.gpus.length > 1 ? 0.83 : 0;
    if (rise) k.box(ink, 8.6, rise / 2, z, 7.94, rise, 2.2, 0.14);
    const raised = fn => (color, x, y, ...rest) => fn(color, x, y + rise, ...rest);
    const box = raised(k.box), tube = raised(k.tube);
    const mesh = (geo, mat, x, y, ...rest) => k.mesh(geo, mat, x, y + rise, ...rest);
    const solid = (geo, mat, x, y, ...rest) => k.solid(geo, mat, x, y + rise, ...rest);
    k.pick("gpu" + i, 8.6, 1.15 + rise / 2, z, 7.98, 2.3 + rise, 2.38);
    box(ink, x, 0.28, z, 6.35, 0.54, 2.21, 0.14);
    box("#afbbb9", x, 0.91, z, 6.38, 2.2, 0.66, 0.19, angle);
    box(ink, x, 1.11, z + 0.2, 6.27, 2.04, 0.24, 0.13, angle);
    for (let n = 0; n < 3; n++) {
      const fx = x + (n - 1) * 1.98;
      tube(black, fx, 1.19, z + 0.29, 0.915, 0.11, Math.PI / 2 + angle);
      solid(new T.TorusGeometry(0.87, 0.043, 8, 64), steel, fx, 1.24, z + 0.34, angle);
      const lens = new T.TorusGeometry(0.86, 0.036, 8, 64);
      const colors = new T.BufferAttribute(new Float32Array(lens.attributes.position.count * 3), 3);
      lens.setAttribute("color", colors);
      mesh(lens, new T.MeshBasicMaterial({ vertexColors: true }), fx, 1.27, z + 0.37, angle);
      const rotor = mesh(fan, satin, fx, 1.245, z + 0.345, angle);
      tube(ink, fx, 1.3, z + 0.4, 0.27, 0.19, Math.PI / 2 + angle);
      tube(steel, fx, 1.376, z + 0.476, 0.177, 0.028, Math.PI / 2 + angle);
      let speed = 0, goal = 0;
      const target = Array.from({ length: 64 }, () => ({ owner: null, color: new T.Color(), level: 0, value: new T.Color() }));
      const fanColor = new T.Color();
      // The fans read the steady reading on every frame; their easing stays.
      k.frames.push((dt, t, calm, d) => {
        const gpu = d.gpus[i];
        if (!gpu) return;
        goal = gpu.load;
        const bands = meter(d, 64, 1, gpu.users.map((u) => [u, u.load / (goal || 1)]));
        bands.forEach(({ color, stripe, owner }, j) => {
          const band = target[j];
          band.owner = owner;
          band.color.set(color);
          band.level = Math.min(1, goal * 1.6) * (stripe && j % 2 ? 0.14 : 1);
        });
        const a = 1 - Math.exp(-dt * (calm ? 0.9 : 3 + n));
        speed += (goal - speed) * a;
        // The vanes are swept and pitched to turn anticlockwise, pushing air into
        // the card. A turn of half a gap in one frame would look reversed.
        if (!calm) rotor.rotation.z += Math.min(0.34, dt * (0.2 + speed * 8));
        for (const band of target) {
          band.value.copy(off).lerp(band.color, band.level * intensity(k.selected, band.owner));
        }
        for (let j = 0; j < colors.count; j++) {
          fanColor.fromBufferAttribute(colors, j).lerp(target[j % 65 % 64].value, a);
          colors.setXYZ(j, fanColor.r, fanColor.g, fanColor.b);
        }
        colors.needsUpdate = true;
      });
    }
    box(black, x, 2.055, z - 0.46, 5.98, 0.53, 0.17, 0.08, -0.6);
    k.screen(x, rise + 2.118, z - 0.361, 5.72, 0.42, (g, d2, w, h, say) => {
      const gpu = d2.gpus[i];
      if (!gpu) return;
      // The name on the sign keeps its place until another user is clearly
      // larger, as on the wall boards.
      const key = topKey(gpu.users, "card" + i, d2.at_ms);
      const u = gpu.users.find((u2) => ownerKey(u2.owner) === key)
        ?? gpu.users.slice().sort((a, b) => b.load - a.load)[0];
      g.fillStyle = "#09141d";
      g.fillRect(0, 0, w, h);
      text(g, shortCard(gpu.name), 0.05, 0.21, 0.34, "white", 1.55);
      if (gpu.temperature_c != null) text(g, say.deg("temp", gpu.temperature_c), w - 1.28, 0.21, 0.26, "#9fb3c2", 0.85, "right");
      text(g, gpu.slowed ? "Slowed by heat" : u ? (u.confidence === "certain" ? "" : u.confidence + " ") + name(d2, u
        .owner) : "Idle", 2.6, 0.21, gpu.slowed ? 0.24 : 0.31, gpu.slowed ? "#ffb545" : light(d2, u).color, 1.7,
      "center");
      text(g, say.pct("load", gpu.load), w - 0.05, 0.21, 0.36, "white", 1.0, "right");
    }, -0.6);
    edges.push({ x, y: 0.45 + rise, z: z + 0.9, w: 6.2, h: 0.1, rx: -0.81, temp: d2 => d2.gpus[i].temperature_c });
    hazeAreas.push({ x, z, y: 2.35 + rise, h: 1.2, w: 5, slowed: d2 => d2.gpus[i].slowed });
    const tx = 11.9;
    for (const y of [0.24, 1.82]) {
      tube(steel, tx, y, z, 0.627, 0.38);
      tube(ink, tx, y + 0.06, z, 0.66, 0.23);
      box(steel, 11.24, y, z - 0.17, 0.64, 0.14, 0.2, 0.04);
    }
    tube(black, tx, 2.018, z, 0.446, 0.025);
    mesh(new T.CylinderGeometry(0.575, 0.575, 1.42, 40), new T.MeshStandardMaterial({ color: "#96c5de", transparent: true, opacity: 0.26,
    roughness: 0.12, depthWrite: false }), tx, 1.03, z);
    const fluid = mesh(new T.CylinderGeometry(0.53, 0.53, 1, 40), new T.MeshStandardMaterial({ color: "#cadbea", emissive: "#496177", roughness: 0.23 }), tx, 0.45, z);
    for (let j = 0; j < 9; j++) box(ink, tx, 0.44 + j * 0.145, z + 0.583, j % 4 ? 0.13 : 0.28, 0.03, 0.02);
    const liquid = fluid.material.color.clone(), emission = fluid.material.emissive.clone();
    let brightness = 1;
    // The fluid reads the steady reading on every frame; its easing stays.
    k.frames.push((dt, t, calm, d) => {
      const gpu = d.gpus[i];
      const active = !gpu || !k.selected || gpu.users.some((u) => u.memory_bytes > 0 && intensity(k.selected, attributable(u)) === 1);
      const level = gpu ? gpu.memory_used / gpu.memory_total * 1.32 : 0;
      brightness += ((active ? 1 : 0.065) - brightness) * (1 - Math.exp(-dt * (calm ? 1 : 4)));
      fluid.material.color.copy(liquid).multiplyScalar(brightness);
      fluid.material.emissive.copy(emission).multiplyScalar(brightness);
      fluid.scale.y += (level - fluid.scale.y) * (1 - Math.exp(-dt * (calm ? 1 : 4)));
      fluid.position.y = rise + 0.38 + fluid.scale.y / 2;
    });
  });
  heatGlow(k, d, edges);
  haze(k, d, hazeAreas);
}

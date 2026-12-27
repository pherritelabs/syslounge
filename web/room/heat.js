import * as T from "three";
import { canvas } from "./kit.js";

// Pure figures: temperature becomes a level and a colour, never a light of a
// session. Deep red at 60 °C, full amber at 90 °C.
export const heatLevel = c => c == null ? 0 : Math.min(1, Math.max(0, (c - 60) / 30));
const cool = new T.Color("#5e1206"), hot = new T.Color("#ffb545");
export const heatColor = level => "#" + cool.clone().lerp(hot, level).getHexString();

function radial(vent = false) {
  const { map, g } = canvas(64, 64);
  const fade = g.createRadialGradient(32, 32, 1, 32, 32, 32);
  fade.addColorStop(0, "white");
  if (vent) fade.addColorStop(.48, "#ffffffc0");
  fade.addColorStop(1, "#ffffff00");
  g.fillStyle = fade;
  g.fillRect(0, 0, 64, 64);
  if (vent) {
    // Five distinct slots, with unlit slats between them.
    for (let i=0;i<4;i++) g.clearRect(0,7.75+i*13.84,64,7);
  }
  return map;
}

// Spots: {x,y,z,w,h,rx,temp} planes that glow inside vents or along edges.
// Each spot reads its own temperature from the data every second.
export function heatGlow(k, d, spots) {
  if (!spots.length) return null;
  const mesh = new T.InstancedMesh(new T.PlaneGeometry(1, 1), new T.MeshBasicMaterial({ map: radial(spots[0].vent), blending: T
    .AdditiveBlending, transparent: true, depthWrite: false, opacity: spots[0].vent ? .87 : .5 }), spots.length);
  spots.forEach((s, i) => {
    const m = new T.Matrix4().makeRotationX(s.rx);
    m.scale(new T.Vector3(s.w, s.h, 1));
    mesh.setMatrixAt(i, m.setPosition(s.x, s.y, s.z));
    mesh.setColorAt(i, new T.Color(0));
  });
  k.scene.add(mesh);
  const cur = spots.map(() => new T.Color(0)), c = new T.Color();
  // Each spot reads its own temperature from the steady reading every frame.
  k.frames.push((dt, t, calm, d) => {
    const a = 1 - Math.exp(-dt * (calm ? .8 : 1.8));
    spots.forEach((s, i) => {
      const level = heatLevel(s.temp(d));
      c.copy(cool).lerp(hot, level);
      cur[i].lerp(level ? c : c.set(0), a);
    });
    cur.forEach((color, i) => mesh.setColorAt(i, color));
    mesh.instanceColor.needsUpdate = true;
  });
  return mesh;
}

// Gentle haze rises above anything slowed; it stands still in calm motion.
export function haze(k, d, areas) {
  if (!areas.length) return;
  const wisps = areas.flatMap(a => [0, 1, 2].map(j => ({ a, j })));
  const mesh = new T.InstancedMesh(new T.PlaneGeometry(1, 1), new T.MeshBasicMaterial({ map: radial(), blending: T
    .AdditiveBlending, transparent: true, depthWrite: false, opacity: 0.24 }), wisps.length);
  mesh.frustumCulled = false;
  k.scene.add(mesh);
  const m = new T.Matrix4(), c = new T.Color("#7a4a22");
  k.frames.push((dt, t, calm, d) => {
    wisps.forEach(({ a, j }, i) => {
      const rise = calm ? 0.5 : ((t * 0.14 + j / 3 + a.x * 0.11) % 1);
      const y = a.y + rise * a.h;
      m.makeScale(a.w * (0.7 + rise * 0.8), a.h * 0.45, 1).setPosition(a.x + Math.sin(j * 2.1 + t * 0.2) * a.w * 0.18,
        y, a.z);
      mesh.setMatrixAt(i, m);
      mesh.setColorAt(i, c.clone().multiplyScalar(a.slowed(d) ? (1 - rise) * (0.5 + 0.5 * Math.sin(j * 2.4)) : 0));
    });
    mesh.instanceColor.needsUpdate = true;
  });
}
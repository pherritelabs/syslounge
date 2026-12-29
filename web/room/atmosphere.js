// Atmosphere pass — an experimental look layer: filmic tone mapping, a warm
// lounge / cool machine zoning, glow at the two lamps and the door, warm
// light pools on the floor and slow dust motes in the air.
//
// Reversible: delete this file and the two lines marked "atmosphere" in
// studio.js. Nothing else changes.
import * as T from "three";

function radial(size, stops) {
  const c = document.createElement("canvas");
  c.width = c.height = size;
  const g = c.getContext("2d");
  const grad = g.createRadialGradient(size / 2, size / 2, 0, size / 2, size / 2, size / 2);
  for (const [at, color] of stops) grad.addColorStop(at, color);
  g.fillStyle = grad;
  g.fillRect(0, 0, size, size);
  const map = new T.CanvasTexture(c);
  map.colorSpace = T.SRGBColorSpace;
  return map;
}

export function atmosphere(scene, renderer) {
  renderer.toneMapping = T.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.2;
  scene.fog = new T.FogExp2(0x121b26, 0.0068);

  // Zone lights: warmth over the lounge, a cool wash over the machines.
  const warm = new T.PointLight(0xffc08a, 15, 16, 1.8);
  warm.position.set(-8.5, 5.2, 4.2);
  const cool = new T.PointLight(0x9fc0e0, 12, 18, 1.8);
  cool.position.set(7.8, 6.6, 2);
  for (const l of [warm, cool]) l.layers.enable(1), scene.add(l);

  // Glow sprites: the floor lamp, the door's lit room beyond, drawn on the
  // moving layer so they sit in front of their fixtures.
  const glowMap = radial(128, [[0, "#ffffffff"], [0.3, "#ffffffb0"], [1, "#ffffff00"]]);
  const glow = (color, x, y, z, size, opacity) => {
    const s = new T.Sprite(new T.SpriteMaterial({
      map: glowMap, color, transparent: true, opacity, fog: false,
      blending: T.AdditiveBlending, depthWrite: false, toneMapped: false
    }));
    s.position.set(x, y, z);
    s.scale.setScalar(size);
    scene.add(s);
    return s;
  };
  const lampGlow = glow(0xffd9a0, -11.9, 2.72, 1.95, 2.3, 0.5);   // floor lamp shade
  const doorGlow = glow(0xff9a4d, 14.2, 1.25, -0.55, 3.1, 0.32);  // door, a lit room below

  // Warm pools where light lands: baked into the cached exhibit, layer 1.
  const pool = (map, x, z, size, opacity) => {
    const m = new T.Mesh(new T.PlaneGeometry(size, size), new T.MeshBasicMaterial({
      map, transparent: true, opacity, blending: T.AdditiveBlending,
      depthWrite: false, toneMapped: false, fog: false
    }));
    m.rotation.x = -Math.PI / 2;
    m.position.set(x, 0.02, z);
    m.layers.set(1);
    scene.add(m);
    return m;
  };
  const warmPoolMap = radial(256, [[0, "#ffbe8290"], [0.5, "#ff9e5840"], [1, "#ff9e5800"]]);
  const doorPoolMap = radial(256, [[0, "#ff9a4d80"], [0.5, "#e0703040"], [1, "#e0703000"]]);
  const warmPool = pool(warmPoolMap, -11.4, 2.5, 5.6, 0.9);
  const doorPool = pool(doorPoolMap, 12.9, -0.6, 4.4, 0.95);

  // Dust motes in the air, drifting so slowly you only feel them.
  const motes = radial(64, [[0, "#ffffff"], [0.4, "#ffffff88"], [1, "#ffffff00"]]);
  const n = 80, pos = new Float32Array(n * 3);
  let seed = 7;
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  for (let i = 0; i < n; i++) {
    pos[i * 3] = -12 + random() * 25;
    pos[i * 3 + 1] = 0.4 + random() * 3.2;
    pos[i * 3 + 2] = -6 + random() * 15.5;
  }
  const geo = new T.BufferGeometry();
  geo.setAttribute("position", new T.BufferAttribute(pos, 3));
  const dust = new T.Points(geo, new T.PointsMaterial({
    map: motes, color: 0xffe2b8, size: 0.08, transparent: true, opacity: 0.55,
    blending: T.AdditiveBlending, depthWrite: false, sizeAttenuation: true,
    toneMapped: false, fog: false
  }));
  dust.onBeforeRender = () => { dust.rotation.y = performance.now() * 2e-5; };
  scene.add(dust);

  // Moods retune what this pass owns. Between two settings, the room stays
  // itself apart from these numbers; the colours never change.
  const MOODS = {
    evening: { exposure: 1.2, fog: 0x121b26, density: 0.0068, warm: 15, cool: 12, glow: 1, dust: 0.55 },
    day: { exposure: 1.06, fog: 0x33465c, density: 0.0032, warm: 11, cool: 17, glow: .55, dust: 0.16 },
    night: { exposure: .92, fog: 0x0a1018, density: 0.0088, warm: 10, cool: 7, glow: .78, dust: 0.35 }
  };
  return function retune(prefs = {}) {
    const mood = MOODS[prefs.mood] || MOODS.evening;
    renderer.toneMappingExposure = mood.exposure;
    scene.fog.color.set(mood.fog);
    scene.fog.density = mood.density;
    warm.intensity = mood.warm;
    cool.intensity = mood.cool;
    lampGlow.material.opacity = .5 * mood.glow;
    doorGlow.material.opacity = .32 * mood.glow;
    dust.material.opacity = mood.dust;
  };
}
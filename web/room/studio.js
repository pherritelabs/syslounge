import * as T from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { canvas, ink, steel } from "./kit.js";
import { atmosphere } from "./atmosphere.js"; // atmosphere pass (reversible)

const FLOORS = {
  oak: {
    roughness: 0.62,
    tile: "#4e606e", line: "#3a4955",
    planks: ["#ad754f", "#b37c52", "#b87e52", "#ab724c", "#bf8659"],
    seam: "#815131",
    grainA: "#49200013", grainB: "#ffddb411"
  },
  walnut: {
    roughness: 0.56,
    tile: "#2c353f", line: "#202730",
    planks: ["#5b3a28", "#623f2c", "#543524", "#684430", "#583826"],
    seam: "#3a2317",
    grainA: "#1b0d061f", grainB: "#d7a47c14"
  },
  birch: {
    roughness: 0.66,
    tile: "#9aa4ae", line: "#85909b",
    planks: ["#d3bc9a", "#d9c3a2", "#cdb592", "#dec9aa", "#d1b996"],
    seam: "#b19877",
    grainA: "#6e4e2a10", grainB: "#ffffff18"
  },
  herringbone: {
    roughness: 0.58,
    tile: "#38434e", line: "#2b343d",
    planks: ["#b37a4e", "#a66d43", "#be8557", "#9c653d", "#b87f52"],
    seam: "#704528",
    grainA: "#401c0015", grainB: "#ffddb412"
  },
  concrete: {
    roughness: 0.78,
    tile: "#636d76", line: "#505962",
    planks: null
  }
};

function sdRoundRect(x, z, x0, x1, z0, z1, r) {
  const cx = (x0 + x1) * 0.5, cz = (z0 + z1) * 0.5;
  const hx = (x1 - x0) * 0.5 - r, hz = (z1 - z0) * 0.5 - r;
  const dx = Math.abs(x - cx) - hx, dz = Math.abs(z - cz) - hz;
  return Math.hypot(Math.max(dx, 0), Math.max(dz, 0)) + Math.min(Math.max(dx, dz), 0) - r;
}

function smin(a, b, k = 1.5) {
  const h = Math.max(k - Math.abs(a - b), 0) / k;
  return Math.min(a, b) - h * h * k * 0.25;
}

export function fadedAlphaAt(x, z) {
  const dMain = sdRoundRect(x, z, -12.9, 12.9, -7.2, 10.6, 1.4);
  const dDoor = sdRoundRect(x, z, 12.2, 16.0, -1.65, 1.95, 0.9);
  const dist = smin(dMain, dDoor, 1.5);
  if (dist <= 0) return 1;
  if (dist >= 4.2) return 0;
  const t = dist / 4.2;
  return Math.pow(1 - t * t * (3 - 2 * t), 1.4);
}

let fadedAlphaMap = null;
function getFadedAlphaMap() {
  if (fadedAlphaMap) return fadedAlphaMap;
  const w = 390, h = 273;
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d");
  const img = g.createImageData(w, h);
  const data = img.data;
  for (let py = 0; py < h; py++) {
    const wz = -12.05 + ((py + 0.5) / h) * 27.3;
    for (let px = 0; px < w; px++) {
      const wx = -18.5 + ((px + 0.5) / w) * 39;
      const v = Math.round(fadedAlphaAt(wx, wz) * 255);
      const i = (py * w + px) * 4;
      data[i] = data[i + 1] = data[i + 2] = v;
      data[i + 3] = 255;
    }
  }
  g.putImageData(img, 0, 0);
  fadedAlphaMap = new T.CanvasTexture(c);
  return fadedAlphaMap;
}

export function studio({ scene, mesh, meterMesh, slot }, renderer, plan, { floor = "oak", bare = false, stage = "plinth" } = {}) {
  const { blocks, contacts, wood: edge } = plan;
  const pm = new T.PMREMGenerator(renderer);
  scene.environment = pm.fromScene(new RoomEnvironment(), 0.04).texture;
  pm.dispose();
  scene.environmentIntensity = 0.29;
  const key = new T.DirectionalLight(16768959, 1.86), rim = new T.DirectionalLight(12178943, 1.67);
  key.position.set(-7, 12, 7);
  rim.position.set(4, 5, -9);
  scene.add(key, rim);
  const setPlinth = slot((sk, mode) => {
    if (mode === "faded") return;
    sk.box(ink, 0, -0.56, 1.6, 26.9, 0.94, 19.1, 0.37);
    sk.box(steel, 0, -0.23, 1.6, 26.68, 0.14, 18.88, 0.065);
    sk.box("#293848", 0, -0.125, 1.6, 26.58, 0.22, 18.78, 0.1);
    const shadow = canvas(1024, 720);
    shadow.g.filter = "blur(39px)";
    shadow.g.fillRect(116, 129, 790, 460);
    sk.mesh(new T.PlaneGeometry(35, 25), new T.MeshBasicMaterial({ map: shadow.map, transparent: true, opacity: 0.9, depthWrite: false }),
      0.45, -1.13, 0.4, -Math.PI / 2).layers.set(1);
  });
  const plinthGeo = new T.PlaneGeometry(26, 18.2);
  const fadedGeo = new T.PlaneGeometry(39, 27.3);
  const { g, map } = canvas(3120, 2184);
  const floorMat = new T.MeshStandardMaterial({ map, roughness: 0.62 });
  const floorMesh = mesh(plinthGeo, floorMat, 0, 0, 1.6, -Math.PI / 2);
  floorMesh.layers.set(1);
  floorMesh.receiveShadow = true;

  let currentStage = null;
  function applyStage(mode) {
    currentStage = mode;
    const isFaded = mode === "faded";
    setPlinth(mode);
    floorMesh.geometry = isFaded ? fadedGeo : plinthGeo;
    floorMesh.position.set(isFaded ? 1 : 0, 0, 1.6);
    floorMesh.castShadow = !isFaded;
    floorMesh.receiveShadow = true;
    floorMat.transparent = isFaded;
    floorMat.alphaMap = isFaded ? getFadedAlphaMap() : null;
    floorMat.depthWrite = true;
    floorMat.needsUpdate = true;
  }

  function paintFloor(style = "oak", isBare = false, mode = currentStage) {
    const resolvedStage = mode === "faded" ? "faded" : "plinth";
    if (resolvedStage !== currentStage) applyStage(resolvedStage);
    const isFaded = resolvedStage === "faded";
    const scale = isFaded ? 80 : 120;
    const xMin = isFaded ? -18.5 : -13, xMax = isFaded ? 20.5 : 13;
    const zMin = isFaded ? -12.05 : -7.5, zMax = isFaded ? 15.25 : 10.7;
    const w = xMax - xMin, d = zMax - zMin;
    const f = FLOORS[style] || FLOORS.oak;
    floorMat.roughness = f.roughness;
    g.save();
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.filter = "none";
    g.scale(scale, scale);
    g.translate(-xMin, -zMin);
    g.fillStyle = f.tile;
    g.fillRect(xMin, zMin, w, d);
    if (style === "concrete") {
      // Continuous studio concrete with wide expansion joints and fine terrazzo flecks.
      g.strokeStyle = f.line;
      g.lineWidth = 0.018;
      const gx0 = Math.floor(xMin / 2.6) * 2.6, gz0 = Math.floor(zMin / 2.6) * 2.6;
      for (let i = gx0; i < xMax; i += 2.6) for (let j = gz0; j < zMax; j += 2.6) g.strokeRect(i, j, 2.6, 2.6);
      let s = 919;
      const rnd = () => (s = s * 16807 % 2147483647) / 2147483647;
      const flecks = isFaded ? 39000 : 26000;
      for (let j = 0; j < flecks; j++) {
        g.fillStyle = j % 3 === 0 ? "#ffffff12" : j % 3 === 1 ? "#1b232c16" : "#c6bca911";
        const r = 0.012 + rnd() * 0.03;
        g.fillRect(xMin + rnd() * w, zMin + rnd() * d, r, r);
      }
    } else {
      const tx0 = -13 - Math.ceil((-13 - xMin) / 1.3) * 1.3;
      const tz0 = -7.5 - Math.ceil((-7.5 - zMin) / 1.25) * 1.25;
      for (let i = tx0; i < xMax; i += 1.3) for (let j = tz0; j < zMax; j += 1.25) {
        g.strokeStyle = f.line;
        g.lineWidth = 0.012;
        g.strokeRect(i, j, 1.3, 1.25);
      }
      g.save();
      const woodRight = isFaded && edge >= 13 ? xMax : edge;
      g.beginPath();
      g.rect(xMin, 1.96, woodRight - xMin, zMax - 1.96);
      g.clip();
      if (style === "herringbone") {
        const bw = 1.05, bh = 0.35, stepX = (bw + bh) * 0.5;
        const dxMin = xMin + 13, dxMax = woodRight + 13, dzMax = zMax - 1.96;
        const rxMin = (dxMin - dzMax) / Math.SQRT2, rxMax = dxMax / Math.SQRT2;
        const ryMin = dxMin / Math.SQRT2, ryMax = (dxMax + dzMax) / Math.SQRT2;
        const r0 = Math.floor(ryMin / bh) - 2, r1 = Math.ceil(ryMax / bh) + 2;
        const c0 = Math.floor(rxMin / stepX) - 2, c1 = Math.ceil(rxMax / stepX) + 2;
        g.translate(-13, 1.96);
        g.rotate(-Math.PI / 4);
        let idx = 0;
        for (let row = r0; row < r1; row++) {
          for (let col = c0; col < c1; col++) {
            const x = col * stepX + (row & 1 ? bw * 0.5 : 0);
            const y = row * bh;
            g.fillStyle = f.planks[(Math.abs(row * 5 + col * 3 + idx) % f.planks.length)];
            g.fillRect(x, y, bw, bh);
            g.strokeStyle = f.seam;
            g.lineWidth = 0.012;
            g.strokeRect(x, y, bw, bh);
            idx++;
          }
        }
      } else {
        const iMax = isFaded ? 29 : 20, jMin = isFaded ? -3 : -1, jMax = isFaded ? 9 : 7;
        g.lineWidth = 0.012;
        for (let i = 0; i < iMax; i++) for (let j = jMin; j < jMax; j++) {
          const x = -13 + j * 4.6 + i % 3 * 1.53, y = 1.96 + i * 0.47;
          const pIdx = ((i * 7 + j + 5) % f.planks.length + f.planks.length) % f.planks.length;
          g.fillStyle = f.planks[pIdx];
          g.fillRect(x, y, 4.6, 0.47);
          g.strokeStyle = f.seam;
          g.strokeRect(x, y, 4.6, 0.47);
        }
      }
      g.setTransform(scale, 0, 0, scale, -xMin * scale, -zMin * scale);
      let seed = 510;
      const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
      const strokes = isFaded ? 60000 : 42000;
      const gw = isFaded ? woodRight - xMin : 26;
      const gd = isFaded ? zMax - 1.96 : 8.75;
      for (let j = 0; j < strokes; j++) {
        g.fillStyle = j % 2 ? f.grainA : f.grainB;
        g.fillRect(xMin + random() * gw, 1.96 + random() * gd, 0.015 + random() * 0.23, 0.012);
      }
      g.restore();
    }
    g.save();
    // Skip the archive shelf footprint shadow (blocks[1]) when the room is bare.
    const blurScale = scale / 120;
    for (const [l, r, b, f2] of blocks.slice(isBare ? 2 : 1, 4)
      .concat([[-12.6, -3.6, -6, -1.5], [-3.2, 1.6, -6, -1.5]])) {
      for (const blur of [22, 84]) {
        const sb = blur * blurScale;
        g.shadowBlur = sb;
        g.shadowOffsetX = sb * 0.36;
        g.shadowOffsetY = -sb * 0.2;
        g.shadowColor = "#060911ed";
        g.fillStyle = "#25303a";
        g.fillRect(l + 0.1, b + 0.1, r - l - 0.2, f2 - b - 0.2);
      }
    }
    // Blur the contact itself. A canvas drop shadow also paints the source
    // rectangle, which would leave a hard edge around open shelves.
    g.restore();
    for (const [x,z,w2,d2] of contacts.filter(([, z]) => z !== 9.42)) {
      for (const [blur,alpha] of [[.11,.54],[.28,.32]]) {
        g.filter = "blur(" + Math.min(blur,d2 / 4) * scale + "px)";
        g.fillStyle = "rgba(5,10,16," + alpha + ")";
        g.fillRect(x - w2 * .47, z - d2 * .47, w2 * .94, d2 * .94);
      }
    }
    g.filter = "none";
    g.restore();
    map.needsUpdate = true;
  }

  applyStage(stage === "faded" ? "faded" : "plinth");
  paintFloor(floor, bare, stage);
  // Front meter-board and drive contact shadows hide together with the meters.
  const meterContacts = contacts.filter(([, z]) => z === 9.42);
  if (meterContacts.length) {
    const mc = canvas(1560, 180);
    mc.g.scale(60, 60);
    mc.g.translate(13, -7.7);
    for (const [x,z,w,d] of meterContacts) {
      for (const [blur,alpha] of [[.11,.54],[.28,.32]]) {
        mc.g.filter = "blur(" + Math.min(blur,d / 4) * 60 + "px)";
        mc.g.fillStyle = "rgba(5,10,16," + alpha + ")";
        mc.g.fillRect(x - w * .47, z - d * .47, w * .94, d * .94);
      }
    }
    const overlay = meterMesh(mesh(new T.PlaneGeometry(26, 3.0),
      new T.MeshBasicMaterial({ map: mc.map, transparent: true, depthWrite: false }), 0, 0.008, 9.2, -Math.PI / 2));
    overlay.layers.set(1);
  }
  return { setFloor: paintFloor };
}

export function shadows(scene, renderer) {
  const key = scene.children.find((o) => o.isDirectionalLight);
  key.position.multiplyScalar(2);
  Object.assign(key.shadow.camera, { left: -16, right: 16, top: 13, bottom: -13, near: 5, far: 54 });
  key.shadow.camera.updateProjectionMatrix();
  key.castShadow = true;
  key.shadow.mapSize.set(2048, 2048);
  key.shadow.normalBias = 0.026;
  key.shadow.bias = -18e-5;
  key.shadow.radius = 4;
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.autoUpdate = false;
  renderer.shadowMap.needsUpdate = true;
  scene.traverse((o) => {
    if (o.isLight) o.layers.enable(1);
    if (o.material?.isMeshStandardMaterial && !o.material.transparent) {
      o.castShadow = o.receiveShadow = o.layers.isEnabled(1);
    }
  });
  return atmosphere(scene, renderer); // atmosphere pass (reversible)
}

export function contact(k) {
  const { g, map } = canvas(128, 128);
  const grad = g.createRadialGradient(64, 64, 0, 64, 64, 63);
  grad.addColorStop(0, "#060810ef");
  grad.addColorStop(0.4, "#05070db0");
  grad.addColorStop(1, "#05070d00");
  g.fillStyle = grad;
  g.fillRect(0, 0, 128, 128);
  return k.mesh(new T.PlaneGeometry(1.95, 1.57), new T.MeshBasicMaterial({ map, depthWrite: false, transparent: true, opacity: 0.58 }),
  0, 0.035, 0, -Math.PI / 2);
}

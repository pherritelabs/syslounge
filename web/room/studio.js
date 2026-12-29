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

export function studio({ scene, mesh, box, meterMesh }, renderer, plan, { floor = "oak", bare = false } = {}) {
  const { blocks, contacts, wood: edge } = plan;
  const pm = new T.PMREMGenerator(renderer);
  scene.environment = pm.fromScene(new RoomEnvironment(), 0.04).texture;
  pm.dispose();
  scene.environmentIntensity = 0.29;
  const key = new T.DirectionalLight(16768959, 1.86), rim = new T.DirectionalLight(12178943, 1.67);
  key.position.set(-7, 12, 7);
  rim.position.set(4, 5, -9);
  scene.add(key, rim);
  box(ink, 0, -0.56, 1.6, 26.9, 0.94, 19.1, 0.37);
  box(steel, 0, -0.23, 1.6, 26.68, 0.14, 18.88, 0.065);
  box("#293848", 0, -0.125, 1.6, 26.58, 0.22, 18.78, 0.1);
  const { g, map } = canvas(3120, 2184);
  const floorMat = new T.MeshStandardMaterial({ map, roughness: 0.62 });
  mesh(new T.PlaneGeometry(26, 18.2), floorMat, 0, 0, 1.6, -Math.PI / 2).layers.set(1);

  function paintFloor(style = "oak", isBare = false) {
    const f = FLOORS[style] || FLOORS.oak;
    floorMat.roughness = f.roughness;
    g.save();
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.filter = "none";
    g.scale(120, 120);
    g.translate(13, 7.5);
    g.fillStyle = f.tile;
    g.fillRect(-13, -7.5, 26, 18.2);
    if (style === "concrete") {
      // Continuous studio concrete with wide expansion joints and fine terrazzo flecks.
      g.strokeStyle = f.line;
      g.lineWidth = 0.018;
      for (let i = -13; i < 13; i += 2.6) for (let j = -7.5; j < 10.7; j += 2.6) g.strokeRect(i, j, 2.6, 2.6);
      let s = 919;
      const rnd = () => (s = s * 16807 % 2147483647) / 2147483647;
      for (let j = 0; j < 26000; j++) {
        g.fillStyle = j % 3 === 0 ? "#ffffff12" : j % 3 === 1 ? "#1b232c16" : "#c6bca911";
        const r = 0.012 + rnd() * 0.03;
        g.fillRect(rnd() * 26 - 13, rnd() * 18.2 - 7.5, r, r);
      }
    } else {
      for (let i = -13; i < 13; i += 1.3) for (let j = -7.5; j < 10.7; j += 1.25) {
        g.strokeStyle = f.line;
        g.lineWidth = 0.012;
        g.strokeRect(i, j, 1.3, 1.25);
      }
      g.save();
      g.beginPath();
      g.rect(-13, 1.96, 13 + edge, 8.74);
      g.clip();
      if (style === "herringbone") {
        const bw = 1.05, bh = 0.35;
        g.translate(-13, 1.96);
        g.rotate(-Math.PI / 4);
        let idx = 0;
        for (let row = -28; row < 28; row++) {
          for (let col = -18; col < 38; col++) {
            const x = col * (bw + bh) * 0.5 + (row & 1 ? bw * 0.5 : 0);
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
        for (let i = 0; i < 20; i++) for (let j = -1; j < 7; j++) {
          const x = -13 + j * 4.6 + i % 3 * 1.53, y = 1.96 + i * 0.47;
          g.fillStyle = f.planks[(i * 7 + j + 5) % f.planks.length];
          g.fillRect(x, y, 4.6, 0.47);
          g.strokeStyle = f.seam;
          g.strokeRect(x, y, 4.6, 0.47);
        }
      }
      g.setTransform(120, 0, 0, 120, 13 * 120, 7.5 * 120);
      let seed = 510;
      const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
      for (let j = 0; j < 42000; j++) {
        g.fillStyle = j % 2 ? f.grainA : f.grainB;
        g.fillRect(random() * 26 - 13, 1.96 + random() * 8.75, 0.015 + random() * 0.23, 0.012);
      }
      g.restore();
    }
    g.save();
    // Skip the archive shelf footprint shadow (blocks[1]) when the room is bare.
    for (const [l, r, b, f2] of blocks.slice(isBare ? 2 : 1, 4)
      .concat([[-12.6, -3.6, -6, -1.5], [-3.2, 1.6, -6, -1.5]])) {
      for (const blur of [22, 84]) {
        g.shadowBlur = blur;
        g.shadowOffsetX = blur * 0.36;
        g.shadowOffsetY = -blur * 0.2;
        g.shadowColor = "#060911ed";
        g.fillStyle = "#25303a";
        g.fillRect(l + 0.1, b + 0.1, r - l - 0.2, f2 - b - 0.2);
      }
    }
    // Blur the contact itself. A canvas drop shadow also paints the source
    // rectangle, which would leave a hard edge around open shelves.
    g.restore();
    for (const [x,z,w,d] of contacts.filter(([, z]) => z !== 9.42)) {
      for (const [blur,alpha] of [[.11,.54],[.28,.32]]) {
        g.filter = "blur(" + Math.min(blur,d / 4) * 120 + "px)";
        g.fillStyle = "rgba(5,10,16," + alpha + ")";
        g.fillRect(x - w * .47, z - d * .47, w * .94, d * .94);
      }
    }
    g.filter = "none";
    g.restore();
    map.needsUpdate = true;
  }

  paintFloor(floor, bare);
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
  const shadow = canvas(1024, 720);
  shadow.g.filter = "blur(39px)";
  shadow.g.fillRect(116, 129, 790, 460);
  mesh(new T.PlaneGeometry(35, 25), new T.MeshBasicMaterial({ map: shadow.map, transparent: true, opacity: 0.9, depthWrite: false }),
  0.45, -1.13, 0.4, -Math.PI / 2).layers.set(1);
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

import * as T from "three";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { canvas, ink, steel } from "./kit.js";
import { atmosphere } from "./atmosphere.js"; // atmosphere pass (reversible)

export function studio({ scene, mesh, box, meterMesh }, renderer, plan) {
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
  g.scale(120, 120);
  g.translate(13, 7.5);
  g.fillStyle = "#4e606e";
  g.fillRect(-13, -7.5, 26, 18.2);
  for (let i = -13; i < 13; i += 1.3) for (let j = -7.5; j < 10.7; j += 1.25) {
    g.strokeStyle = "#3a4955";
    g.lineWidth = 0.012;
    g.strokeRect(i, j, 1.3, 1.25);
  }
  g.save();
  g.beginPath();
  g.rect(-13, 1.96, 13 + edge, 8.74);
  g.clip();
  for (let i = 0; i < 20; i++) for (let j = -1; j < 7; j++) {
    const x = -13 + j * 4.6 + i % 3 * 1.53, y = 1.96 + i * 0.47;
    g.fillStyle = ["#ad754f", "#b37c52", "#b87e52", "#ab724c", "#bf8659"][(i * 7 + j + 5) % 5];
    g.fillRect(x, y, 4.6, 0.47);
    g.strokeStyle = "#815131";
    g.strokeRect(x, y, 4.6, 0.47);
  }
  let seed = 510;
  const random = () => (seed = seed * 16807 % 2147483647) / 2147483647;
  for (let j = 0; j < 42000; j++) {
    g.fillStyle = j % 2 ? "#49200013" : "#ffddb411";
    g.fillRect(random() * 26 - 13, 1.96 + random() * 8.75, 0.015 + random() * 0.23, 0.012);
  }
  g.restore();
  g.save();
  for (const [l, r, b, f] of blocks.slice(1, 4)
    .concat([[-12.6, -3.6, -6, -1.5], [-3.2, 1.6, -6, -1.5]])) {
    for (const blur of [22, 84]) {
      g.shadowBlur = blur;
      g.shadowOffsetX = blur * 0.36;
      g.shadowOffsetY = -blur * 0.2;
      g.shadowColor = "#060911ed";
      g.fillStyle = "#25303a";
      g.fillRect(l + 0.1, b + 0.1, r - l - 0.2, f - b - 0.2);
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
  mesh(new T.PlaneGeometry(26, 18.2), new T.MeshStandardMaterial({ map, roughness: 0.62 }), 0, 0, 1.6, -Math.PI / 2).layers
  .set(1);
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

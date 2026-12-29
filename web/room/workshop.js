import * as T from "three";
import { canvas, ink, steel, black, oak, gold, shell, petrol } from "./kit.js";

function plant({ box, tube, solid }, x, y, z, r) {
  tube("#e0c7a5", x, y + 0.2 * r, z, 0.26 * r, 0.4 * r, 0, 0.34 * r);
  tube("#352a25", x, y + 0.41 * r, z, 0.294 * r, 0.034 * r);
  for (let j = 0; j < 13; j++) {
    const b = j * 2.4, l = 0.13 + j % 3 * 0.056;
    const geo = new T.SphereGeometry(1, 9, 6).scale(0.105 * r, (0.29 + j % 4 * 0.055) * r, 0.065 * r);
    geo.type = "leaf" + r + j;
    solid(geo, ["#608353", "#347156", "#79a05f"][j % 3], x + r * Math.sin(b) * l, y + r * (0.61 + j % 3 * 0.064), z + r * Math.cos(b) * l, 0.42 + j % 4 * 0.21, b, 0);
  }
}

export function workshop(k, plan, bare = false) {
  const { slots } = plan;
  const { box, tube, screen, solid, mesh, scene } = k;
  // Keep the café tables against the front cabinetry, away from the rug.
  if (!bare) for (const x of plan.tables) {
    tube(ink, x, .075, 7.43, .39, .15);
    tube(steel, x, .51, 7.43, .08, .9);
    tube(oak, x, .97, 7.43, .57, .12);
    tube(gold, x, 1.04, 7.43, .16, .035);
    plant(k, x, 1.06, 7.43, .34);
  }
  // The archive shelf keeps the front row of processor lights in view; a bare
  // room leaves the open floor.
  if (!bare) {
    const shelf = 0.35;
    box("#734026", -9.78, 0.55, shelf - 0.38, 4.26, 1, 0.36, 0.09);
    for (const y of [0.115, 1.01]) box(oak, -9.78, y, shelf, 4.28, 0.14, 1.19, 0.046);
    for (const dx of [-2.04, 0, 2.04]) box(oak, -9.78 + dx, 0.55, shelf, 0.134, 0.83, 1.11, 0.044);
    for (let i = 0; i < 16; i++) {
      const h = 0.56 + i * 5 % 4 * 0.046, x = -11.61 + i * 0.231 + Math.floor(i / 8) * 0.195;
      box([petrol, shell, gold, "#ae472e", "#4a5960", shell][i % 6], x, 0.19 + h / 2, shelf + 0.16, 0.216, h, 0.69, 0.024);
      box(i % 2 ? oak : shell, x, 0.33, shelf + 0.508, 0.158, 0.046, 0.009);
    }
    plant(k, -11.42, 1.08, shelf + 0.03, 0.72);
    for (let j = 0; j < 3; j++) box([petrol, gold, shell][j], -8.57, 1.14 + j * 0.123, shelf + 0.02, 0.97, 0.119, 0.62, 0.022, 0, j * 0.11);
  }
  if (!bare) {
    tube("#ae442a", -8.11, 0, 4.8, 1.99, 0.045);
    for (const radius of [1.7, 1.78]) solid(new T.TorusGeometry(radius, 0.017, 6, 96), gold, -8.11, 0.025, 4.8, Math.PI / 2);
  }
  box("#174249", -11.57, 0.32, 4.85, 1.96, 0.54, 4.9, 0.2);
  box(petrol, -12.25, 0.88, 4.85, 0.58, 1.45, 4.78, 0.22);
  for (const z of [2.58, 7.1]) box(petrol, -11.52, 0.69, z, 2, 1.12, 0.44, 0.18);
  for (const z of [3.48, 4.85, 6.22]) {
    box("#33787b", -11.28, 0.69, z, 1.51, 0.37, 1.36, 0.176);
    box("#307275", -11.94, 1.16, z, 0.46, 1.01, 1.36, 0.21, 0, 0, 0.16);
  }
  const lx = -12.15, lz = 1.65;
  tube(ink, lx, 0.05, lz, 0.38, 0.1);
  tube(gold, lx, 1.34, lz, 0.046, 2.58);
  mesh(new T.CylinderGeometry(0.34, 0.54, 0.65, 40), new T.MeshBasicMaterial({ color: "#ffdfa1" }), lx, 2.73, lz);
  const lamp = new T.PointLight(16756827, 10, 5);
  lamp.position.set(lx, 2.36, lz);
  scene.add(lamp);
  // The command desks. The far row stands behind its desks at z 3.5 (+0.45 on
  // the left, the island); the near row is back to back behind it, its users
  // facing the camera. Every screen is one instanced mesh: the paint is the
  // same on each, and the near row sees the back of its monitor.
  const screens = [];
  const commandPaint = (g, d, w, h) => {
    g.fillStyle = "#0a1924";
    g.fillRect(0, 0, w, h);
    for (let j = 0; j < 8; j++) {
      g.fillStyle = ["#6adacc", "#a1c3d4", "#f6b062"][j % 3];
      g.fillRect(0.1 + j % 3 * 0.09, 0.1 + j * 0.114, 0.28 + (j * 7 + (matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : Math.floor(d.at_ms / 1000))) % 13 * 0.09, 0.045);
    }
  };
  for (const [x, z] of slots.command) {
    if (z < 3) continue;
    box(oak, x, 1, 3.5, 2.64, 0.2, 1.29, 0.085);
    for (const dx of [-1, 1]) box(ink, x + dx, 0.5, 3.5, 0.16, 1, 0.97, 0.055);
    box(steel, x, 1.36, 3.17, 0.18, 0.6, 0.16);
    box(steel, x, 1.13, 3.2, 0.76, 0.06, 0.43, 0.028);
    box(ink, x, 1.89, 3.2, 2.12, 1.23, 0.18, 0.085);
    screens.push([x, 3.3, 0]);
    box(ink, x, 1.15, 3.98, 1.25, 0.08, 0.42, 0.036);
    for (let j = 0; j < 30; j++) box(shell, x - 0.547 + j % 10 * 0.121, 1.2, 3.86 + Math.floor(j / 10) * 0.117, 0.1, 0.035, 0.094,
    0.011);
    tube(petrol, x + 0.96, 1.26, 3.81, 0.143, 0.31);
    tube(black, x + 0.96, 1.415, 3.81, 0.117, 0.01);
    solid(new T.TorusGeometry(0.087, 0.027, 6, 16), petrol, x + 1.114, 1.27, 3.81);
  }
  let near = 0;
  for (const [x, z] of slots.command) {
    if (z >= 3) continue;
    box(oak, x, 1, 2.17, 2.64, 0.2, 1.15, 0.085);
    for (const dx of [-1, 1]) box(ink, x + dx, 0.5, 2.17, 0.16, 1, 0.97, 0.055);
    box(steel, x, 1.36, 2.5, 0.18, 0.6, 0.16);
    box(steel, x, 1.13, 2.47, 0.76, 0.06, 0.43, 0.028);
    box(ink, x, 1.89, 2.47, 2.12, 1.23, 0.18, 0.085);
    screens.push([x, 2.37, Math.PI]);
    box(ink, x, 1.15, 1.69, 1.25, 0.08, 0.42, 0.036);
    for (let j = 0; j < 30; j++) box(shell, x - 0.547 + j % 10 * 0.121, 1.2, 1.81 - Math.floor(j / 10) * 0.117, 0.1, 0.035, 0.094,
    0.011);
    // Small differences on the near desks: a plant, then a notebook and a mug.
    if (near === 0) plant(k, x + 0.96, 1.1, 1.86, 0.55);
    else {
      box(shell, x - 0.9, 1.12, 1.86, 0.5, 0.05, 0.36, 0.02, 0, 0.2);
      tube("#ae472e", x + 0.96, 1.26, 1.86, 0.143, 0.31);
      tube(black, x + 0.96, 1.415, 1.86, 0.117, 0.01);
    }
    near++;
  }
  const { map: screenMap, g: screenG } = canvas(Math.round(1.96 * 128), Math.round(1.07 * 128));
  screenG.scale(128, 128);
  const screenMat = new T.MeshBasicMaterial({ map: screenMap, toneMapped: false });
  const screenMesh = new T.InstancedMesh(new T.PlaneGeometry(1.96, 1.07), screenMat, screens.length);
  const screenMatrix = new T.Matrix4();
  screens.forEach(([x, z, flip], i) => {
    screenMesh.setMatrixAt(i, screenMatrix.makeRotationY(flip).setPosition(x, 1.89, z));
  });
  k.scene.add(screenMesh);
  k.updates.push((d) => {
    screenG.save();
    commandPaint(screenG, d, 1.96, 1.07);
    screenG.restore();
    screenMap.needsUpdate = true;
  });
  // A small light on the back of each near monitor, on while somebody works.
  const nearSlots = slots.command.filter(([, z]) => z < 3);
  const lampMesh = new T.InstancedMesh(new T.BoxGeometry(0.2, 0.06, 0.02),
    new T.MeshBasicMaterial({ toneMapped: false }), nearSlots.length);
  nearSlots.forEach(([x], i) => lampMesh.setMatrixAt(i, new T.Matrix4().setPosition(x, 2.3, 2.57)));
  k.scene.add(lampMesh);
  const lampOn = new T.Color("#ffd9a0"), lampOff = new T.Color("#253443"), lampColor = new T.Color();
  nearSlots.forEach((_, i) => lampMesh.setColorAt(i, lampOff));
  k.frames.push((dt, t, calm) => {
    nearSlots.forEach(([x], i) => {
      const busy = (plan.bots || []).some((b) => b.type === "command" && b.goal[1] < 3 && Math.abs(b.goal[0] - x) < 0.6);
      lampMesh.getColorAt(i, lampColor);
      lampMesh.setColorAt(i, lampColor.lerp(busy ? lampOn : lampOff, 1 - Math.exp(-dt * (calm ? 2 : 5))));
    });
    lampMesh.instanceColor.needsUpdate = true;
  });
  if (!bare) {
    box(oak, 1.32, 1.81, 3.39, 3.1, 2.04, 0.21, 0.095);
    screen(1.32, 1.81, 3.505, 2.93, 1.86, (g, d, w, h) => {
    g.fillStyle = "#f0e7d2";
    g.fillRect(0, 0, w, h);
    g.scale(0.873, 1);
    for (const y of [0.48, 1.36]) {
      g.strokeStyle = "#687680";
      g.lineWidth = 0.033;
      g.beginPath();
      g.moveTo(0.58, 0.91);
      g.bezierCurveTo(1, 0.91, 0.95, y, 1.52, y);
      g.bezierCurveTo(2.6, y, 2.13, 0.91, 2.83, 0.91);
      g.stroke();
    }
    for (const [x, y, c] of [[0.52, 0.91, gold], [1.61, 0.48, "#65b4ac"], [1.61, 1.36, "#65b4ac"], [2.8, 0.91, "#ed8159"]]) {
      g.fillStyle = c;
      g.fillRect(x - 0.34, y - 0.225, 0.68, 0.45);
      g.fillStyle = "#49504c";
      g.fillRect(x - 0.24, y - 0.086, 0.42, 0.039);
      g.fillRect(x - 0.24, y + 0.018, 0.28, 0.039);
    }
  });
    for (const dx of [-1.22, 1.22]) {
      box(ink, 1.32 + dx, 0.53, 3.39, 0.11, 1.06, 0.16);
      box(steel, 1.32 + dx, 0.07, 3.39, 0.18, 0.14, 0.88, 0.053);
    }
  }
  // The places a label can point at; a click over them stays as it was.
  const { anchor } = k;
  anchor("Files", -9.78, 0.9, 0.35, 4.4, 1.7, 1.4);
  anchor("Computers", -3.08, 1.3, 2.83, 5.4, 2.6, 2.7);
  anchor("Whiteboard", 1.32, 1.5, 3.4, 3.3, 2.4, 0.8);
  anchor("Rug", -8.11, 0.25, 4.8, 3.8, 0.5, 3.8);
  anchor("Sofa", -11.57, 0.7, 4.85, 2.2, 1.5, 5.0);
}

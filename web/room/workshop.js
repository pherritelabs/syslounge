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

const LOUNGE_PALETTES = {
  petrol: { base: "#174249", frame: petrol, seat: "#33787b", back: "#307275", rug: "#ae442a", ring: gold },
  cognac: { base: "#4a2818", frame: "#8b4f2b", seat: "#a8643a", back: "#985832", rug: "#d8ccb8", ring: "#8b6f4e" },
  midnight: { base: "#121b2c", frame: "#1f2f4c", seat: "#2c4268", back: "#263a5c", rug: "#1e2d45", ring: "#e0b05c" },
  sage: { base: "#2f4038", frame: "#4c6658", seat: "#638070", back: "#597565", rug: "#cbc4b2", ring: "#5e7566" }
};

function buildDecor(sk, plan, bare) {
  if (bare) return;
  const { box, tube, screen } = sk;
  // Keep the café tables against the front cabinetry, away from the rug.
  for (const x of plan.tables) {
    tube(ink, x, .075, 7.43, .39, .15);
    tube(steel, x, .51, 7.43, .08, .9);
    tube(oak, x, .97, 7.43, .57, .12);
    tube(gold, x, 1.04, 7.43, .16, .035);
    plant(sk, x, 1.06, 7.43, .34);
  }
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

function buildLounge(sk, style, bare) {
  const { box, tube, solid } = sk;
  const p = LOUNGE_PALETTES[style] || LOUNGE_PALETTES.petrol;
  if (!bare) {
    tube(p.rug, -8.11, 0, 4.8, 1.99, 0.045);
    for (const radius of [1.7, 1.78]) solid(new T.TorusGeometry(radius, 0.017, 6, 96), p.ring, -8.11, 0.025, 4.8, Math.PI / 2);
  }
  box(p.base, -11.57, 0.32, 4.85, 1.96, 0.54, 4.9, 0.2);
  box(p.frame, -12.25, 0.88, 4.85, 0.58, 1.45, 4.78, 0.22);
  for (const z of [2.58, 7.1]) box(p.frame, -11.52, 0.69, z, 2, 1.12, 0.44, 0.18);
  for (const z of [3.48, 4.85, 6.22]) {
    box(p.seat, -11.28, 0.69, z, 1.51, 0.37, 1.36, 0.176);
    box(p.back, -11.94, 1.16, z, 0.46, 1.01, 1.36, 0.21, 0, 0, 0.16);
  }
}

function buildShelf(sk, style, bare) {
  if (bare) return;
  const { box, tube, solid } = sk;
  const shelf = 0.35;
  if (style === "library") {
    const walnut = "#5b3822", iron = "#1c232b";
    box(iron, -9.78, 0.98, shelf - 0.44, 4.24, 1.92, 0.1, 0.02);
    for (const dx of [-2.06, 0, 2.06]) box(iron, -9.78 + dx, 0.98, shelf, 0.11, 1.94, 1.08, 0.025);
    for (const y of [0.1, 0.72, 1.34, 1.94]) box(walnut, -9.78, y, shelf, 4.26, 0.1, 1.12, 0.03);
    const palette = ["#9b3e2a", petrol, "#d6b062", "#475961", shell, "#6e4b3a"];
    for (const tier of [0.15, 0.77, 1.39]) {
      const offset = tier > 1 ? 1 : tier > 0.5 ? 2 : 0;
      for (let i = 0; i < 14; i++) {
        if ((i + offset) % 7 === 3) continue;
        const h = 0.39 + (i * 3 + offset) % 4 * 0.04;
        const x = -11.55 + i * 0.258 + (i >= 7 ? 0.16 : 0);
        box(palette[(i + offset) % palette.length], x, tier + h / 2, shelf + 0.1, 0.2, h, 0.62, 0.02);
      }
      box(gold, -10.52, tier + 0.12, shelf + 0.12, 0.05, 0.24, 0.56, 0.01);
      box(gold, -8.98, tier + 0.12, shelf + 0.12, 0.05, 0.24, 0.56, 0.01);
    }
    plant(sk, -11.32, 1.99, shelf + 0.02, 0.62);
    for (let j = 0; j < 3; j++) box([shell, "#9b3e2a", gold][j], -8.62, 2.04 + j * 0.095, shelf + 0.02, 0.88, 0.09, 0.56, 0.02, 0, j * 0.08);
    return;
  }
  if (style === "vinyl") {
    const steelFrame = "#1e2730";
    for (const dx of [-2.02, 0, 2.02]) for (const dz of [-0.42, 0.42]) {
      tube(dx === 0 ? steelFrame : gold, -9.78 + dx, 0.66, shelf + dz, 0.042, 1.32);
    }
    for (const y of [0.16, 0.72, 1.32]) box(oak, -9.78, y, shelf, 4.24, 0.09, 1.04, 0.025);
    // Vertical LP sleeves across the middle shelf.
    const covers = ["#d95f43", "#2b8a88", "#e5be5e", "#4b5f7a", "#e4ded1", "#8d4d6d", "#3d464f", "#c97942"];
    for (let i = 0; i < 18; i++) {
      const x = -11.55 + i * 0.195 + (i >= 9 ? 0.18 : 0);
      box(covers[i % covers.length], x, 0.77 + 0.26, shelf + 0.04, 0.055, 0.52, 0.68, 0.008, 0, 0, i % 9 === 8 ? -0.14 : 0);
    }
    // Two wooden record crates below.
    for (const cx of [-10.78, -8.78]) {
      box("#6e4326", cx, 0.41, shelf + 0.02, 1.36, 0.42, 0.78, 0.03);
      for (let i = 0; i < 5; i++) box(covers[(i + (cx > -9 ? 3 : 0)) % covers.length], cx - 0.42 + i * 0.2, 0.58, shelf + 0.02, 0.05, 0.34, 0.62, 0.008);
    }
    plant(sk, -11.35, 1.36, shelf + 0.02, 0.58);
    // Compact turntable silhouette on the right half.
    box(ink, -8.75, 1.44, shelf + 0.04, 1.18, 0.15, 0.78, 0.03);
    tube("#92a1ac", -8.92, 1.54, shelf + 0.04, 0.3, 0.045);
    tube(ink, -8.92, 1.57, shelf + 0.04, 0.045, 0.03);
    return;
  }
  if (style === "filing") {
    const olive = "#475856", oliveDark = "#384745";
    box(oliveDark, -9.78, 0.62, shelf, 4.18, 1.24, 1.06, 0.04);
    for (let col = 0; col < 3; col++) {
      const cx = -11.12 + col * 1.34;
      for (let row = 0; row < 3; row++) {
        const cy = 0.27 + row * 0.35;
        box(olive, cx, cy, shelf + 0.54, 1.18, 0.3, 0.06, 0.015);
        box(gold, cx, cy + 0.04, shelf + 0.58, 0.28, 0.09, 0.02, 0.008);
        box(ink, cx, cy - 0.06, shelf + 0.58, 0.34, 0.045, 0.035, 0.01);
      }
    }
    box(oak, -9.78, 1.27, shelf, 4.24, 0.06, 1.1, 0.02);
    // Stacked archive binders and a green-shaded banker's lamp.
    for (let i = 0; i < 4; i++) box(["#8b4632", "#475961", "#d4d6ce", gold][i], -10.85 + i * 0.22, 1.55, shelf + 0.04, 0.19, 0.5, 0.6, 0.02);
    tube(gold, -8.62, 1.34, shelf + 0.04, 0.2, 0.08);
    tube(gold, -8.62, 1.58, shelf + 0.04, 0.032, 0.42);
    box("#2d7b54", -8.62, 1.8, shelf + 0.1, 0.52, 0.18, 0.26, 0.06, 0.2);
    return;
  }
  if (style === "gallery") {
    const stone = "#d4ccc0";
    box(ink, -9.78, 0.13, shelf, 4.08, 0.26, 0.94, 0.04);
    box(stone, -9.78, 0.5, shelf, 4.28, 0.48, 1.06, 0.06);
    for (const dx of [-1.2, 1.2]) box("#beb6a9", -9.78 + dx, 0.5, shelf + 0.53, 0.02, 0.42, 0.02);
    // Minimal art folios.
    for (let j = 0; j < 2; j++) box(j ? "#2f3d48" : "#eae3d8", -10.75, 0.8 + j * 0.08, shelf + 0.02, 1.02, 0.075, 0.7, 0.015, 0, j * 0.06);
    // Sculptural ceramic vessel & sphere.
    tube("#8e6e58", -9.35, 1.06, shelf + 0.04, 0.22, 0.64, 0, 0.12);
    solid(new T.SphereGeometry(0.18, 18, 14), "#d8b48c", -8.92, 0.92, shelf + 0.16);
    plant(sk, -8.22, 0.74, shelf + 0.04, 0.64);
    return;
  }
  // Default: low oak credenza.
  box("#734026", -9.78, 0.55, shelf - 0.38, 4.26, 1, 0.36, 0.09);
  for (const y of [0.115, 1.01]) box(oak, -9.78, y, shelf, 4.28, 0.14, 1.19, 0.046);
  for (const dx of [-2.04, 0, 2.04]) box(oak, -9.78 + dx, 0.55, shelf, 0.134, 0.83, 1.11, 0.044);
  for (let i = 0; i < 16; i++) {
    const h = 0.56 + i * 5 % 4 * 0.046, x = -11.61 + i * 0.231 + Math.floor(i / 8) * 0.195;
    box([petrol, shell, gold, "#ae472e", "#4a5960", shell][i % 6], x, 0.19 + h / 2, shelf + 0.16, 0.216, h, 0.69, 0.024);
    box(i % 2 ? oak : shell, x, 0.33, shelf + 0.508, 0.158, 0.046, 0.009);
  }
  plant(sk, -11.42, 1.08, shelf + 0.03, 0.72);
  for (let j = 0; j < 3; j++) box([petrol, gold, shell][j], -8.57, 1.14 + j * 0.123, shelf + 0.02, 0.97, 0.119, 0.62, 0.022, 0, j * 0.11);
}

function makeCodePaint(bg, colors) {
  return (g, d, w, h) => {
    g.fillStyle = bg;
    g.fillRect(0, 0, w, h);
    const tick = matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : Math.floor(d.at_ms / 1000);
    for (let j = 0; j < 8; j++) {
      g.fillStyle = colors[j % colors.length];
      g.fillRect(0.1 + j % 3 * 0.09, 0.1 + j * 0.114, Math.min(w - 0.2, 0.28 + (j * 7 + tick) % 13 * 0.09), 0.045);
    }
  };
}

function buildDesks(sk, plan, style) {
  const { slots } = plan;
  const { box, tube, solid } = sk;
  const screens = [];
  const nearSlots = slots.command.filter(([, z]) => z < 3);

  const isCrt = style === "crt";
  const isDual = style === "dual";
  const isUltra = style === "ultrawide";
  const isMain = style === "mainframe";

  const topColor = isDual ? "#5e3d28" : isUltra ? "#d8d2c6" : isMain ? "#34424e" : isCrt ? "#c9b79c" : oak;
  const legColor = isUltra ? steel : isCrt ? "#6d685e" : ink;
  const sw = isUltra ? 2.48 : isDual ? 1.18 : isCrt ? 1.38 : isMain ? 1.44 : 1.96;
  const sh = isUltra ? 1.0 : isDual ? 0.78 : isCrt ? 0.92 : isMain ? 0.8 : 1.07;

  const paintSpec = isCrt
    ? { bg: "#0a150e", colors: ["#52e58b", "#9ef5be", "#f7c259"] }
    : isMain
      ? { bg: "#071820", colors: ["#5eead4", "#99f6e4", "#fcd34d"] }
      : { bg: "#0a1924", colors: ["#6adacc", "#a1c3d4", "#f6b062"] };
  const commandPaint = makeCodePaint(paintSpec.bg, paintSpec.colors);

  let near = 0;
  for (const [x, z] of slots.command) {
    const far = z >= 3;
    const dir = far ? 1 : -1;
    const deskZ = far ? 3.5 : 2.17;
    const deskD = far ? 1.29 : 1.15;
    box(topColor, x, 1, deskZ, 2.64, 0.2, deskD, 0.085);
    if (isUltra) {
      for (const dx of [-1.05, 1.05]) {
        box(legColor, x + dx, 0.5, deskZ - 0.24, 0.09, 1.02, 0.09, 0.02, 0.22);
        box(legColor, x + dx, 0.5, deskZ + 0.24, 0.09, 1.02, 0.09, 0.02, -0.22);
      }
    } else {
      for (const dx of [-1, 1]) box(legColor, x + dx, 0.5, deskZ, 0.16, 1, 0.97, 0.055);
    }

    const monZ = deskZ - dir * 0.3;
    const keyZ = deskZ + dir * 0.48;

    if (isCrt) {
      const putty = "#c9c2b2";
      // Chunky CRT housing and bezel.
      box(putty, x - 0.22, 1.16, monZ, 1.48, 0.12, 0.88, 0.03);
      box(putty, x - 0.22, 1.72, monZ - dir * 0.2, 1.46, 1.06, 0.72, 0.08);
      box("#9e988a", x - 0.22, 1.74, monZ + dir * 0.16, 1.56, 1.12, 0.18, 0.06);
      screens.push([x - 0.22, 1.74, monZ + dir * 0.255, far ? 0 : Math.PI]);
      // Side desktop PC tower with floppy slot.
      box(putty, x + 0.9, 1.45, monZ, 0.5, 0.7, 0.76, 0.04);
      box("#4b4a46", x + 0.9, 1.62, monZ + dir * 0.39, 0.32, 0.04, 0.02);
      // Thick mechanical keyboard.
      box(putty, x - 0.15, 1.15, keyZ, 1.32, 0.1, 0.44, 0.03);
      for (let j = 0; j < 24; j++) box("#dfd9cb", x - 0.64 + j % 8 * 0.14, 1.21, keyZ - dir * (0.1 - Math.floor(j / 8) * 0.11), 0.11, 0.038, 0.09, 0.01);
    } else if (isDual) {
      box(steel, x, 1.36, monZ - dir * 0.04, 0.16, 0.62, 0.14);
      box(steel, x, 1.13, monZ, 0.9, 0.055, 0.36, 0.025);
      for (const side of [-1, 1]) {
        const yaw = (far ? 0 : Math.PI) - side * 0.18 * dir;
        const mx = x + side * 0.62;
        box(ink, mx, 1.78, monZ + dir * 0.08, 1.26, 0.9, 0.12, 0.05, 0, yaw);
        screens.push([mx - Math.sin(yaw) * -0.07, 1.78, monZ + dir * 0.08 + Math.cos(yaw) * 0.07, yaw]);
      }
      box("#161d24", x, 1.11, keyZ, 1.88, 0.018, 0.56, 0.01);
      box(ink, x, 1.14, keyZ, 1.22, 0.06, 0.36, 0.025);
      for (let j = 0; j < 30; j++) box("#3f4c59", x - 0.53 + j % 10 * 0.118, 1.18, keyZ - dir * (0.11 - Math.floor(j / 10) * 0.105), 0.098, 0.03, 0.086, 0.01);
      // Matte-black mini tower under the desk.
      box(ink, x + 0.72, 0.42, deskZ - dir * 0.1, 0.38, 0.8, 0.68, 0.04);
    } else if (isUltra) {
      box(steel, x, 1.35, monZ - dir * 0.02, 0.18, 0.6, 0.12);
      box(steel, x, 1.13, monZ, 0.86, 0.05, 0.34, 0.025);
      box("#c8ced3", x, 1.86, monZ, 2.56, 1.1, 0.1, 0.045);
      screens.push([x, 1.86, monZ + dir * 0.058, far ? 0 : Math.PI]);
      box("#c8ced3", x, 1.13, keyZ, 1.24, 0.04, 0.38, 0.018);
      for (let j = 0; j < 30; j++) box("#f0f1ee", x - 0.54 + j % 10 * 0.12, 1.158, keyZ - dir * (0.11 - Math.floor(j / 10) * 0.105), 0.098, 0.02, 0.086, 0.008);
      if (far) {
        tube("#ede8df", x + 0.96, 1.24, keyZ - 0.16, 0.125, 0.28);
      } else if (near === 0) plant(sk, x + 0.96, 1.1, keyZ + 0.16, 0.48);
    } else if (isMain) {
      // Sloped retro-futuristic console hood with recessed teal CRT and status lamps.
      box(ink, x, 1.62, monZ - dir * 0.08, 2.08, 1.08, 0.72, 0.07);
      box("#465564", x, 1.68, monZ + dir * 0.22, 1.94, 0.98, 0.24, 0.05);
      screens.push([x, 1.66, monZ + dir * 0.348, far ? 0 : Math.PI]);
      // Row of tiny status indicator dots along the console brow.
      const dots = ["#5eead4", "#fcd34d", "#5eead4", "#f87171", "#5eead4", "#94a3b8"];
      for (let j = 0; j < dots.length; j++) box(dots[j], x - 0.5 + j * 0.2, 2.09, monZ + dir * 0.348, 0.06, 0.04, 0.02);
      // Integrated sloped key deck.
      box("#263340", x, 1.16, keyZ, 1.68, 0.12, 0.5, 0.035, dir * 0.12);
      for (let j = 0; j < 24; j++) box(shell, x - 0.64 + j % 8 * 0.18, 1.23, keyZ - dir * (0.12 - Math.floor(j / 8) * 0.12), 0.11, 0.032, 0.085, 0.01);
    } else {
      // Default: modern oak desk.
      box(steel, x, 1.36, monZ - dir * 0.03, 0.18, 0.6, 0.16);
      box(steel, x, 1.13, monZ, 0.76, 0.06, 0.43, 0.028);
      box(ink, x, 1.89, monZ, 2.12, 1.23, 0.18, 0.085);
      screens.push([x, 1.89, monZ + dir * 0.1, far ? 0 : Math.PI]);
      box(ink, x, 1.15, keyZ, 1.25, 0.08, 0.42, 0.036);
      for (let j = 0; j < 30; j++) box(shell, x - 0.547 + j % 10 * 0.121, 1.2, keyZ - dir * (0.12 - Math.floor(j / 10) * 0.117), 0.1, 0.035, 0.094, 0.011);
      if (far) {
        tube(petrol, x + 0.96, 1.26, 3.81, 0.143, 0.31);
        tube(black, x + 0.96, 1.415, 3.81, 0.117, 0.01);
        solid(new T.TorusGeometry(0.087, 0.027, 6, 16), petrol, x + 1.114, 1.27, 3.81);
      } else if (near === 0) plant(sk, x + 0.96, 1.1, 1.86, 0.55);
      else {
        box(shell, x - 0.9, 1.12, 1.86, 0.5, 0.05, 0.36, 0.02, 0, 0.2);
        tube("#ae472e", x + 0.96, 1.26, 1.86, 0.143, 0.31);
        tube(black, x + 0.96, 1.415, 1.86, 0.117, 0.01);
      }
    }
    if (!far) near++;
  }

  const { map: screenMap, g: screenG } = canvas(Math.round(sw * 128), Math.round(sh * 128));
  screenG.scale(128, 128);
  const screenMat = new T.MeshBasicMaterial({ map: screenMap, toneMapped: false });
  const screenMesh = new T.InstancedMesh(new T.PlaneGeometry(sw, sh), screenMat, screens.length);
  const screenMatrix = new T.Matrix4();
  screens.forEach(([x, y, z, flip], i) => {
    screenMesh.setMatrixAt(i, screenMatrix.makeRotationY(flip).setPosition(x, y, z));
  });
  sk.scene.add(screenMesh);
  sk.updates.push((d) => {
    screenG.save();
    commandPaint(screenG, d, sw, sh);
    screenG.restore();
    screenMap.needsUpdate = true;
  });

  // A small light on the back of each near monitor, on while somebody works.
  const lampMesh = new T.InstancedMesh(new T.BoxGeometry(0.2, 0.06, 0.02),
    new T.MeshBasicMaterial({ toneMapped: false }), nearSlots.length);
  const lampZ = isCrt ? 3.04 : isMain ? 2.92 : 2.57;
  nearSlots.forEach(([x], i) => lampMesh.setMatrixAt(i, new T.Matrix4().setPosition(x, 2.18, lampZ)));
  sk.scene.add(lampMesh);
  const lampOn = new T.Color("#ffd9a0"), lampOff = new T.Color("#253443"), lampColor = new T.Color();
  nearSlots.forEach((_, i) => lampMesh.setColorAt(i, lampOff));
  sk.frames.push((dt, t, calm) => {
    nearSlots.forEach(([x], i) => {
      const busy = (plan.bots || []).some((b) => b.type === "command" && b.goal[1] < 3 && Math.abs(b.goal[0] - x) < 0.6);
      lampMesh.getColorAt(i, lampColor);
      lampMesh.setColorAt(i, lampColor.lerp(busy ? lampOn : lampOff, 1 - Math.exp(-dt * (calm ? 2 : 5))));
    });
    lampMesh.instanceColor.needsUpdate = true;
  });
}

export function workshop(k, plan, prefs = {}) {
  const normalized = typeof prefs === "boolean"
    ? { pastime: prefs ? "bare" : "mix", lounge: "petrol", shelf: "credenza", desk: "modern" }
    : prefs;
  const bare = normalized.pastime === "bare";

  const { tube, mesh, scene, anchor } = k;
  const lx = -12.15, lz = 1.65;
  tube(ink, lx, 0.05, lz, 0.38, 0.1);
  tube(gold, lx, 1.34, lz, 0.046, 2.58);
  mesh(new T.CylinderGeometry(0.34, 0.54, 0.65, 40), new T.MeshBasicMaterial({ color: "#ffdfa1" }), lx, 2.73, lz);
  const lamp = new T.PointLight(16756827, 10, 5);
  lamp.position.set(lx, 2.36, lz);
  scene.add(lamp);

  const setDecor = k.slot((sk, isBare) => buildDecor(sk, plan, isBare));
  const setLounge = k.slot((sk, style, isBare) => buildLounge(sk, style, isBare));
  const setShelf = k.slot((sk, style, isBare) => buildShelf(sk, style, isBare));
  const setDesk = k.slot((sk, style) => buildDesks(sk, plan, style));

  setDecor(bare);
  setLounge(normalized.lounge || "petrol", bare);
  setShelf(normalized.shelf || "credenza", bare);
  setDesk(normalized.desk || "modern");

  // The places a label can point at; a click over them stays as it was.
  anchor("Files", -9.78, 0.9, 0.35, 4.4, 1.7, 1.4);
  anchor("Computers", -3.08, 1.3, 2.83, 5.4, 2.6, 2.7);
  anchor("Whiteboard", 1.32, 1.5, 3.4, 3.3, 2.4, 0.8);
  anchor("Rug", -8.11, 0.25, 4.8, 3.8, 0.5, 3.8);
  anchor("Sofa", -11.57, 0.7, 4.85, 2.2, 1.5, 5.0);

  return { setDecor, setLounge, setShelf, setDesk };
}

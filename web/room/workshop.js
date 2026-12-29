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

function buildDecor(sk, plan, bare) {
  if (bare) return;
  const { box, tube } = sk;
  // Keep the café tables against the front cabinetry, away from the rug.
  for (const x of plan.tables) {
    tube(ink, x, .075, 7.43, .39, .15);
    tube(steel, x, .51, 7.43, .08, .9);
    tube(oak, x, .97, 7.43, .57, .12);
    tube(gold, x, 1.04, 7.43, .16, .035);
    plant(sk, x, 1.06, 7.43, .34);
  }
}

function buildBoard(sk, style, bare) {
  if (bare) return;
  const { box, tube, mesh, screen, solid } = sk;
  const bx = 1.32, by = 1.81, bz = 3.39, bw = 2.93, bh = 1.86;

  if (style === "chalk") {
    box("#6d4327", bx, by, bz, 3.12, 2.06, 0.21, 0.07);
    // Chalk tray ledge + tiny chalk sticks.
    box("#57351e", bx, 0.84, bz + 0.19, 2.86, 0.09, 0.24, 0.02);
    box("#eef2f0", bx - 0.55, 0.9, bz + 0.22, 0.26, 0.04, 0.04, 0.01);
    box("#f5dc78", bx + 0.3, 0.9, bz + 0.22, 0.2, 0.04, 0.04, 0.01);
    screen(bx, by, bz + 0.115, bw, bh, (g, d, w, h) => {
      g.fillStyle = "#1d332a";
      g.fillRect(0, 0, w, h);
      g.strokeStyle = "#ffffff18";
      g.lineWidth = 0.02;
      for (let i = 0; i < 6; i++) {
        g.beginPath();
        g.moveTo(0.2 + i * 0.42, 0.12);
        g.lineTo(0.45 + i * 0.42, h - 0.12);
        g.stroke();
      }
      // Chalk boxes, dashed flow arrows, and equation bars.
      g.strokeStyle = "#ebf3ee";
      g.lineWidth = 0.03;
      g.strokeRect(0.22, 0.26, 0.72, 0.48);
      g.strokeRect(1.22, 0.26, 0.78, 0.48);
      g.strokeStyle = "#f4dc7a";
      g.strokeRect(2.24, 0.52, 0.5, 0.68);
      g.beginPath();
      g.moveTo(0.94, 0.5);
      g.lineTo(1.22, 0.5);
      g.moveTo(2.0, 0.5);
      g.lineTo(2.24, 0.72);
      g.stroke();
      g.strokeStyle = "#b5e0cd";
      g.setLineDash([0.08, 0.06]);
      g.beginPath();
      g.moveTo(0.24, 1.08);
      g.lineTo(1.9, 1.08);
      g.moveTo(0.24, 1.4);
      g.lineTo(1.55, 1.4);
      g.stroke();
      g.setLineDash([]);
      g.fillStyle = "#dce9e2";
      g.fillRect(0.32, 0.42, 0.46, 0.05);
      g.fillRect(0.32, 0.54, 0.32, 0.045);
      g.fillRect(1.32, 0.42, 0.52, 0.05);
      g.fillRect(1.32, 0.54, 0.38, 0.045);
      g.fillStyle = "#f4dc7a";
      g.fillRect(2.34, 0.72, 0.28, 0.05);
      g.fillRect(2.34, 0.86, 0.22, 0.05);
    });
    for (const dx of [-1.22, 1.22]) {
      box(ink, bx + dx, 0.53, bz, 0.11, 1.06, 0.16);
      box(steel, bx + dx, 0.07, bz, 0.18, 0.14, 0.88, 0.053);
    }
    return;
  }

  if (style === "cork") {
    box(oak, bx, by, bz, 3.12, 2.06, 0.21, 0.08);
    screen(bx, by, bz + 0.115, bw, bh, (g, d, w, h) => {
      g.fillStyle = "#b98a5b";
      g.fillRect(0, 0, w, h);
      let s = 313;
      const rnd = () => (s = s * 16807 % 2147483647) / 2147483647;
      for (let i = 0; i < 650; i++) {
        g.fillStyle = i % 2 ? "#7a533024" : "#e3c09424";
        g.fillRect(rnd() * w, rnd() * h, 0.03 + rnd() * 0.05, 0.025 + rnd() * 0.04);
      }
      // Red yarn connections.
      g.strokeStyle = "#b8352a";
      g.lineWidth = 0.024;
      g.beginPath();
      g.moveTo(0.62, 0.55);
      g.lineTo(1.48, 0.48);
      g.lineTo(2.34, 0.72);
      g.moveTo(0.62, 0.55);
      g.lineTo(0.96, 1.32);
      g.lineTo(2.04, 1.36);
      g.lineTo(2.34, 0.72);
      g.stroke();
      // Pinned index cards.
      const cards = [
        [0.24, 0.24, 0.76, 0.56, "#f7f1de", "#c73c32"],
        [1.14, 0.2, 0.7, 0.52, "#fce694", "#2c6f9b"],
        [1.98, 0.38, 0.74, 0.58, "#dceee7", "#c73c32"],
        [0.56, 1.04, 0.78, 0.52, "#f8e2d8", "#2d7b54"],
        [1.64, 1.06, 0.78, 0.52, "#f7f1de", "#c73c32"]
      ];
      for (const [cx, cy, cw, ch, bg, pin] of cards) {
        g.fillStyle = bg;
        g.fillRect(cx, cy, cw, ch);
        g.fillStyle = "#5a534c";
        g.fillRect(cx + 0.1, cy + 0.18, cw - 0.22, 0.042);
        g.fillRect(cx + 0.1, cy + 0.3, cw - 0.32, 0.036);
        g.fillStyle = pin;
        g.beginPath();
        g.arc(cx + cw / 2, cy + 0.08, 0.045, 0, Math.PI * 2);
        g.fill();
      }
    });
    for (const dx of [-1.22, 1.22]) {
      box(ink, bx + dx, 0.53, bz, 0.11, 1.06, 0.16);
      box(steel, bx + dx, 0.07, bz, 0.18, 0.14, 0.88, 0.053);
    }
    return;
  }

  if (style === "glass") {
    // Frameless translucent frosted glass on brushed aluminum standoffs.
    const alu = "#b8c5cf";
    for (const dx of [-1.22, 1.22]) {
      box(alu, bx + dx, 0.56, bz - 0.06, 0.09, 1.12, 0.1, 0.02);
      box(alu, bx + dx, 0.07, bz, 0.18, 0.14, 0.86, 0.05);
      for (const dy of [1.1, 2.52]) tube(alu, bx + dx, dy, bz + 0.06, 0.065, 0.12, Math.PI / 2);
    }
    mesh(new T.BoxGeometry(3.04, 1.96, 0.07),
      new T.MeshStandardMaterial({ color: "#d6eaf5", transparent: true, opacity: 0.34, roughness: 0.14, depthWrite: false }),
      bx, by, bz + 0.04);
    const { map, g } = canvas(Math.round(bw * 128), Math.round(bh * 128));
    g.scale(128, 128);
    g.strokeStyle = "#1c3448";
    g.lineWidth = 0.04;
    g.strokeRect(0.26, 0.42, 0.68, 0.48);
    g.strokeStyle = "#1d7a73";
    g.strokeRect(1.16, 0.24, 0.72, 0.44);
    g.strokeRect(1.16, 1.02, 0.72, 0.44);
    g.strokeStyle = "#c85b3a";
    g.strokeRect(2.12, 0.6, 0.58, 0.52);
    g.strokeStyle = "#263f54";
    g.lineWidth = 0.03;
    g.beginPath();
    g.moveTo(0.94, 0.66);
    g.lineTo(1.16, 0.46);
    g.moveTo(0.94, 0.66);
    g.lineTo(1.16, 1.24);
    g.moveTo(1.88, 0.46);
    g.lineTo(2.12, 0.86);
    g.moveTo(1.88, 1.24);
    g.lineTo(2.12, 0.86);
    g.stroke();
    map.needsUpdate = true;
    mesh(new T.PlaneGeometry(bw, bh),
      new T.MeshBasicMaterial({ map, transparent: true, toneMapped: false, depthWrite: false }),
      bx, by, bz + 0.082);
    return;
  }

  if (style === "kanban") {
    box(ink, bx, by, bz, 3.12, 2.06, 0.21, 0.08);
    screen(bx, by, bz + 0.115, bw, bh, (g, d, w, h) => {
      g.fillStyle = "#16222e";
      g.fillRect(0, 0, w, h);
      const cols = [
        [0.14, "TO DO", "#64748b", ["#f6c453", "#f6c453", "#7ec8e3"]],
        [1.06, "DOING", "#38bdf8", ["#46dcbd", "#ff8c5a"]],
        [1.98, "DONE", "#4ade80", ["#86efac", "#86efac", "#86efac"]]
      ];
      for (const [cx, label, bar, cards] of cols) {
        g.fillStyle = "#1e2e3d";
        g.fillRect(cx, 0.14, 0.82, h - 0.28);
        g.fillStyle = bar;
        g.fillRect(cx + 0.08, 0.22, 0.66, 0.08);
        g.fillStyle = "#cbd5e1";
        g.fillRect(cx + 0.08, 0.36, 0.42, 0.04);
        void label;
        cards.forEach((c, i) => {
          g.fillStyle = c;
          g.fillRect(cx + 0.08, 0.5 + i * 0.4, 0.66, 0.31);
          g.fillStyle = "#18232f";
          g.fillRect(cx + 0.14, 0.59 + i * 0.4, 0.44, 0.04);
          g.fillRect(cx + 0.14, 0.68 + i * 0.4, 0.3, 0.035);
        });
      }
    });
    for (const dx of [-1.22, 1.22]) {
      box(ink, bx + dx, 0.53, bz, 0.11, 1.06, 0.16);
      box(steel, bx + dx, 0.07, bz, 0.18, 0.14, 0.88, 0.053);
    }
    return;
  }

  if (style === "pegboard") {
    box(ink, bx, by, bz, 3.12, 2.06, 0.21, 0.07);
    screen(bx, by, bz + 0.115, bw, bh, (g, d, w, h) => {
      g.fillStyle = "#28333d";
      g.fillRect(0, 0, w, h);
      g.fillStyle = "#121a21";
      for (let gx = 0.16; gx < w - 0.08; gx += 0.16) {
        for (let gy = 0.16; gy < h - 0.08; gy += 0.16) {
          g.fillRect(gx - 0.018, gy - 0.018, 0.036, 0.036);
        }
      }
    });
    // 3D hanging workshop tools & parts tray.
    box(steel, bx - 0.92, by + 0.25, bz + 0.16, 0.12, 0.82, 0.05, 0.02);
    box(steel, bx - 0.92, by + 0.66, bz + 0.16, 0.28, 0.14, 0.05, 0.02);
    box("#c85b3a", bx - 0.45, by + 0.34, bz + 0.16, 0.1, 0.52, 0.06, 0.02);
    box(steel, bx - 0.45, by - 0.04, bz + 0.16, 0.04, 0.36, 0.04, 0.01);
    // Right-angle square.
    box(gold, bx + 0.12, by + 0.32, bz + 0.16, 0.56, 0.08, 0.04, 0.01);
    box(gold, bx - 0.12, by + 0.06, bz + 0.16, 0.08, 0.58, 0.04, 0.01);
    // Hanging copper wire coil.
    solid(new T.TorusGeometry(0.24, 0.045, 8, 24), "#c97a49", bx + 0.88, by + 0.26, bz + 0.17);
    // Small bottom parts tray.
    box(ink, bx, 0.92, bz + 0.22, 2.7, 0.18, 0.26, 0.03);
    for (const tx of [-0.8, 0, 0.8]) box(gold, bx + tx, 0.95, bz + 0.26, 0.56, 0.12, 0.18, 0.02);
    for (const dx of [-1.22, 1.22]) {
      box(ink, bx + dx, 0.53, bz, 0.11, 1.06, 0.16);
      box(steel, bx + dx, 0.07, bz, 0.18, 0.14, 0.88, 0.053);
    }
    return;
  }

  // Default: oak flowchart whiteboard.
  box(oak, bx, by, bz, 3.1, 2.04, 0.21, 0.095);
  screen(bx, by, bz + 0.115, bw, bh, (g, d, w, h) => {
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
    box(ink, bx + dx, 0.53, bz, 0.11, 1.06, 0.16);
    box(steel, bx + dx, 0.07, bz, 0.18, 0.14, 0.88, 0.053);
  }
}

function buildLounge(sk, style) {
  const { box, tube } = sk;
  const seats = [3.48, 4.85, 6.22];

  if (style === "cognac") {
    // Saddle-leather Chesterfield sofa with walnut plinth, brass feet, and tufted cushions.
    box("#432516", -11.57, 0.24, 4.85, 1.94, 0.26, 4.88, 0.06);
    for (const sx of [-12.35, -10.8]) for (const sz of [2.62, 7.08]) tube(gold, sx, 0.06, sz, 0.08, 0.12);
    box("#7d4322", -12.22, 0.88, 4.85, 0.62, 1.32, 4.82, 0.22);
    for (const z of [2.56, 7.12]) {
      box("#7d4322", -11.52, 0.72, z, 2.02, 1.04, 0.48, 0.22);
      // Brass nailhead strip along the front arm edge.
      for (let i = 0; i < 4; i++) tube(gold, -10.52, 0.48 + i * 0.18, z, 0.035, 0.04, Math.PI / 2);
    }
    for (const z of seats) {
      box("#9f5a32", -11.28, 0.67, z, 1.5, 0.36, 1.34, 0.16);
      box("#91502b", -11.9, 1.12, z, 0.48, 0.94, 1.34, 0.18, 0, 0, 0.14);
      // Recessed button dimples on backrest.
      for (const dz of [-0.32, 0.32]) for (const dy of [0.96, 1.24]) {
        tube("#4e2812", -11.66, dy, z + dz, 0.045, 0.04, 0, 0.045);
      }
    }
    return;
  }

  if (style === "midnight") {
    // Deep navy velvet channel-tufted sofa on 4 slim brass legs.
    for (const sx of [-12.3, -10.85]) for (const sz of [2.72, 6.98]) tube(gold, sx, 0.16, sz, 0.06, 0.32);
    box("#16233a", -11.57, 0.42, 4.85, 1.94, 0.28, 4.82, 0.12);
    box("#203252", -12.24, 0.92, 4.85, 0.56, 1.28, 4.76, 0.2);
    for (const z of [2.58, 7.1]) box("#203252", -11.52, 0.78, z, 1.98, 0.96, 0.44, 0.22);
    for (const z of seats) {
      box("#283f66", -11.28, 0.7, z, 1.5, 0.34, 1.34, 0.16);
      // Vertical velvet channels on backrest.
      for (let ch = -1; ch <= 1; ch++) {
        box("#2b446e", -11.92, 1.16, z + ch * 0.44, 0.44, 0.98, 0.42, 0.16, 0, 0, 0.15);
      }
    }
    return;
  }

  if (style === "sage") {
    // Scandinavian exposed pale-birch frame with tapered legs and sage linen cushions.
    const birch = "#d6c09e";
    for (const sx of [-12.32, -10.82]) for (const sz of [2.7, 7.0]) tube(birch, sx, 0.16, sz, 0.065, 0.32, 0, 0.045);
    box(birch, -11.57, 0.38, 4.85, 1.96, 0.16, 4.86, 0.04);
    box(birch, -12.26, 0.9, 4.85, 0.16, 1.06, 4.86, 0.04);
    for (const z of [2.5, 7.2]) {
      box(birch, -11.57, 0.84, z, 1.96, 0.14, 0.2, 0.04);
      box(birch, -10.66, 0.62, z, 0.14, 0.46, 0.18, 0.03);
    }
    for (const z of seats) {
      box("#638070", -11.28, 0.68, z, 1.48, 0.38, 1.36, 0.14);
      box("#587364", -11.94, 1.15, z, 0.42, 0.96, 1.34, 0.16, 0, 0, 0.16);
    }
    return;
  }

  if (style === "daybed") {
    // Low architectural walnut-slat daybed with tailored charcoal cushions and bolsters.
    const walnut = "#5b3a25";
    for (const sx of [-12.34, -10.8]) for (const sz of [2.66, 7.04]) box(ink, sx, 0.18, sz, 0.12, 0.36, 0.12, 0.02);
    box(walnut, -11.57, 0.4, 4.85, 1.98, 0.16, 4.92, 0.03);
    // Slatted back rail.
    box(walnut, -12.38, 1.24, 4.85, 0.14, 0.14, 4.92, 0.03);
    for (let i = 0; i < 11; i++) {
      box(walnut, -12.38, 0.82, 2.55 + i * 0.46, 0.09, 0.78, 0.12, 0.02);
    }
    for (const z of seats) {
      box("#2f3942", -11.28, 0.67, z, 1.54, 0.36, 1.36, 0.08);
      box("#394550", -11.98, 1.06, z, 0.38, 0.76, 1.32, 0.1, 0, 0, 0.14);
    }
    // End cylindrical bolster pillows lying flat along the seat depth.
    for (const z of [2.66, 7.04]) {
      sk.solid(new T.CylinderGeometry(0.18, 0.18, 1.38, 20), "#424f5b", -11.28, 1.0, z, 0, 0, Math.PI / 2);
    }
    return;
  }

  // Default: petrol mid-century sofa.
  box("#174249", -11.57, 0.32, 4.85, 1.96, 0.54, 4.9, 0.2);
  box(petrol, -12.25, 0.88, 4.85, 0.58, 1.45, 4.78, 0.22);
  for (const z of [2.58, 7.1]) box(petrol, -11.52, 0.69, z, 2, 1.12, 0.44, 0.18);
  for (const z of seats) {
    box("#33787b", -11.28, 0.69, z, 1.51, 0.37, 1.36, 0.176);
    box("#307275", -11.94, 1.16, z, 0.46, 1.01, 1.36, 0.21, 0, 0, 0.16);
  }
}

function buildRug(sk, style, bare) {
  if (bare) return;
  const { tube, solid, mesh } = sk;
  const rx = -8.11, rz = 4.8;

  if (style === "kilim") {
    const { map, g } = canvas(512, 600);
    g.fillStyle = "#9e432d";
    g.fillRect(0, 0, 512, 600);
    // Subtle cream fringe bands along top and bottom ends.
    g.fillStyle = "#e0d4bf";
    for (let x = 8; x < 504; x += 14) {
      g.fillRect(x, 0, 6, 22);
      g.fillRect(x, 578, 6, 22);
    }
    // Geometric border.
    g.strokeStyle = "#e2b25c";
    g.lineWidth = 14;
    g.strokeRect(28, 40, 456, 520);
    g.strokeStyle = "#26646b";
    g.lineWidth = 8;
    g.strokeRect(52, 64, 408, 472);
    // Stacked diamond medallions.
    for (const cy of [170, 300, 430]) {
      g.fillStyle = "#26646b";
      g.beginPath();
      g.moveTo(256, cy - 66);
      g.lineTo(366, cy);
      g.lineTo(256, cy + 66);
      g.lineTo(146, cy);
      g.closePath();
      g.fill();
      g.fillStyle = "#e2b25c";
      g.beginPath();
      g.moveTo(256, cy - 38);
      g.lineTo(318, cy);
      g.lineTo(256, cy + 38);
      g.lineTo(194, cy);
      g.closePath();
      g.fill();
      g.fillStyle = "#e8dfd0";
      g.beginPath();
      g.moveTo(256, cy - 16);
      g.lineTo(282, cy);
      g.lineTo(256, cy + 16);
      g.lineTo(230, cy);
      g.closePath();
      g.fill();
    }
    map.needsUpdate = true;
    const rugMesh = mesh(new T.PlaneGeometry(3.4, 4.0),
      new T.MeshStandardMaterial({ map, roughness: 0.85 }), rx, 0.025, rz, -Math.PI / 2);
    rugMesh.layers.set(1);
    return;
  }

  if (style === "checkered") {
    const { map, g } = canvas(512, 512);
    const n = 6, cell = 512 / n;
    for (let r = 0; r < n; r++) for (let c = 0; c < n; c++) {
      g.fillStyle = (r + c) % 2 ? "#2c3640" : "#e2d9c8";
      g.fillRect(c * cell, r * cell, cell, cell);
    }
    g.strokeStyle = "#5a636c";
    g.lineWidth = 10;
    g.strokeRect(5, 5, 502, 502);
    map.needsUpdate = true;
    const rugMesh = mesh(new T.PlaneGeometry(3.5, 3.5),
      new T.MeshStandardMaterial({ map, roughness: 0.85 }), rx, 0.025, rz, -Math.PI / 2);
    rugMesh.layers.set(1);
    return;
  }

  if (style === "oatmeal") {
    tube("#dcd2c0", rx, 0, rz, 1.99, 0.045);
    for (const radius of [1.7, 1.78]) solid(new T.TorusGeometry(radius, 0.017, 6, 96), "#9d8c76", rx, 0.025, rz, Math.PI / 2);
    return;
  }

  if (style === "midnight") {
    tube("#1c2b42", rx, 0, rz, 1.99, 0.045);
    for (const radius of [1.22, 1.54, 1.8]) solid(new T.TorusGeometry(radius, 0.016, 6, 96), "#e0b05c", rx, 0.025, rz, Math.PI / 2);
    return;
  }

  // Default: terracotta round rug with double gold rings.
  tube("#ae442a", rx, 0, rz, 1.99, 0.045);
  for (const radius of [1.7, 1.78]) solid(new T.TorusGeometry(radius, 0.017, 6, 96), gold, rx, 0.025, rz, Math.PI / 2);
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
    const covers = ["#d95f43", "#2b8a88", "#e5be5e", "#4b5f7a", "#e4ded1", "#8d4d6d", "#3d464f", "#c97942"];
    for (let i = 0; i < 18; i++) {
      const x = -11.55 + i * 0.195 + (i >= 9 ? 0.18 : 0);
      box(covers[i % covers.length], x, 0.77 + 0.26, shelf + 0.04, 0.055, 0.52, 0.68, 0.008, 0, 0, i % 9 === 8 ? -0.14 : 0);
    }
    for (const cx of [-10.78, -8.78]) {
      box("#6e4326", cx, 0.41, shelf + 0.02, 1.36, 0.42, 0.78, 0.03);
      for (let i = 0; i < 5; i++) box(covers[(i + (cx > -9 ? 3 : 0)) % covers.length], cx - 0.42 + i * 0.2, 0.58, shelf + 0.02, 0.05, 0.34, 0.62, 0.008);
    }
    plant(sk, -11.35, 1.36, shelf + 0.02, 0.58);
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
    for (let j = 0; j < 2; j++) box(j ? "#2f3d48" : "#eae3d8", -10.75, 0.8 + j * 0.08, shelf + 0.02, 1.02, 0.075, 0.7, 0.015, 0, j * 0.06);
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
      box(putty, x - 0.22, 1.16, monZ, 1.48, 0.12, 0.88, 0.03);
      box(putty, x - 0.22, 1.72, monZ - dir * 0.2, 1.46, 1.06, 0.72, 0.08);
      box("#9e988a", x - 0.22, 1.74, monZ + dir * 0.16, 1.56, 1.12, 0.18, 0.06);
      screens.push([x - 0.22, 1.74, monZ + dir * 0.255, far ? 0 : Math.PI]);
      box(putty, x + 0.9, 1.45, monZ, 0.5, 0.7, 0.76, 0.04);
      box("#4b4a46", x + 0.9, 1.62, monZ + dir * 0.39, 0.32, 0.04, 0.02);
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
      box(ink, x + 0.72, 0.42, deskZ - dir * 0.1, 0.38, 0.8, 0.68, 0.04);
    } else if (isUltra) {
      box(steel, x, 1.35, monZ - dir * 0.02, 0.18, 0.6, 0.12);
      box(steel, x, 1.13, monZ, 0.86, 0.05, 0.34, 0.025);
      box("#c8ced3", x, 1.86, monZ, 2.56, 1.1, 0.1, 0.045);
      screens.push([x, 1.86, monZ + dir * 0.058, far ? 0 : Math.PI]);
      box("#c8ced3", x, 1.13, keyZ, 1.24, 0.04, 0.38, 0.018);
      for (let j = 0; j < 30; j++) box("#f0f1ee", x - 0.54 + j % 10 * 0.12, 1.158, keyZ - dir * (0.11 - Math.floor(j / 10) * 0.105), 0.098, 0.02, 0.086, 0.008);
      if (far) tube("#ede8df", x + 0.96, 1.24, keyZ - 0.16, 0.125, 0.28);
      else if (near === 0) plant(sk, x + 0.96, 1.1, keyZ + 0.16, 0.48);
    } else if (isMain) {
      box(ink, x, 1.62, monZ - dir * 0.08, 2.08, 1.08, 0.72, 0.07);
      box("#465564", x, 1.68, monZ + dir * 0.22, 1.94, 0.98, 0.24, 0.05);
      screens.push([x, 1.66, monZ + dir * 0.348, far ? 0 : Math.PI]);
      const dots = ["#5eead4", "#fcd34d", "#5eead4", "#f87171", "#5eead4", "#94a3b8"];
      for (let j = 0; j < dots.length; j++) box(dots[j], x - 0.5 + j * 0.2, 2.09, monZ + dir * 0.348, 0.06, 0.04, 0.02);
      box("#263340", x, 1.16, keyZ, 1.68, 0.12, 0.5, 0.035, dir * 0.12);
      for (let j = 0; j < 24; j++) box(shell, x - 0.64 + j % 8 * 0.18, 1.23, keyZ - dir * (0.12 - Math.floor(j / 8) * 0.12), 0.11, 0.032, 0.085, 0.01);
    } else {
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
    ? { pastime: prefs ? "bare" : "mix", lounge: "petrol", rug: "terracotta", shelf: "credenza", board: "flowchart", desk: "modern" }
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
  const setBoard = k.slot((sk, style, isBare) => buildBoard(sk, style, isBare));
  const setLounge = k.slot((sk, style) => buildLounge(sk, style));
  const setRug = k.slot((sk, style, isBare) => buildRug(sk, style, isBare));
  const setShelf = k.slot((sk, style, isBare) => buildShelf(sk, style, isBare));
  const setDesk = k.slot((sk, style) => buildDesks(sk, plan, style));

  setDecor(bare);
  setBoard(normalized.board || "flowchart", bare);
  setLounge(normalized.lounge || "petrol");
  setRug(normalized.rug || "terracotta", bare);
  setShelf(normalized.shelf || "credenza", bare);
  setDesk(normalized.desk || "modern");

  // The places a label can point at; a click over them stays as it was.
  anchor("Files", -9.78, 0.9, 0.35, 4.4, 1.7, 1.4);
  anchor("Computers", -3.08, 1.3, 2.83, 5.4, 2.6, 2.7);
  anchor("Whiteboard", 1.32, 1.5, 3.4, 3.3, 2.4, 0.8);
  anchor("Rug", -8.11, 0.25, 4.8, 3.8, 0.5, 3.8);
  anchor("Sofa", -11.57, 0.7, 4.85, 2.2, 1.5, 5.0);

  return { setDecor, setBoard, setLounge, setRug, setShelf, setDesk };
}

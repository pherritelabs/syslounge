import * as T from "three";
import { ink, steel, gold, text, digits } from "./kit.js";
import { light, intensity } from "../lights.js";
import { consoleFace } from "./console.js";
import { readings } from "../readings.js";
import { size, rate } from "../feed.js";
import { beadMesh, bead, beadRate, beadCount, beadSpeed } from "./beads.js";

export { beadRate, beadCount, beadSpeed };

// Pure figures: how full a drive is, when it counts as almost full, who
// causes its traffic, the way each of its lines runs.
export const fillOf = (used, total) => (total > 0 ? Math.min(1, Math.max(0, used / total)) : 0);
export const almost = (fill) => fill >= 0.9;
export function cause(d, key) {
  const rows = [...d.disk].sort((a, b) => b[key] - a[key]);
  return rows[0] && rows[0][key] > 0 ? rows[0] : null;
}
// Reading leaves the drive and writing enters it: opposite ways.
export const WAY = { read: 1, write: -1 };

// The board's rows; with no cause under it, the whole PC's read and write.
export function storageLines(d, say) {
  const { rows } = readings(d, "Storage", say);
  if (rows.length) return rows;
  const tell = say ?? { rate: (slot, v) => rate(v) };
  return [
    { word: "Read", amount: tell.rate("pcRead", d.drives.reduce((n, v) => n + v.read_per_s, 0)) },
    { word: "Write", amount: tell.rate("pcWrite", d.drives.reduce((n, v) => n + v.written_per_s, 0)) }
  ];
}

// A drive's face is as large and as tilted as the board beside it. A point on
// it, from its middle: to the right, up, and off the surface.
const TILT = -0.85, Y = 1.059, Z = 9.534, H = 1.98;
export const onFace = (x, u, v, off = 0) => [x + u, Y + v * Math.cos(TILT) - off * Math.sin(TILT), Z + v * Math.sin(TILT) + off * Math.cos(TILT)];

// Where the light runs on a face of this width: between the word and the speed,
// or below them where that is too narrow. `text` and `lane` are heights.
export const channel = (w) => w >= 2.8
  ? { from: 0.86, to: w - 1.5, rows: { read_per_s: { text: 1.16, lane: 1.16 }, written_per_s: { text: 1.6, lane: 1.6 } } }
  : { from: 0.14, to: w - 0.14, narrow: true, rows: { read_per_s: { text: 1.11, lane: 1.3 }, written_per_s: { text: 1.56, lane: 1.75 } } };

export function storage(k, d, plan) {
  const { box, pick } = k;
  const { meter, drives } = plan.front;
  let shown = [];
  const facePaint = consoleFace(k, meter, (g, data, w, h, say, now) => {
    const rows = storageLines(data, say);
    shown = rows;
    g.fillStyle = "#0e1924";
    g.fillRect(0, 0, w, h);
    text(g, "Storage", .14, .3, .34, "#bbcddd");
    digits(g, readings(data, "Storage", say).total, w - .16, .3, .38, "white", w * .55, "right");
    g.fillStyle = "#354656";
    g.fillRect(.14, .57, w - .28, .022);
    // When the owner changes the row fades out and in within 0.4 s.
    const line = (r, i, alpha) => {
      if (alpha <= 0) return;
      g.globalAlpha = alpha;
      const y = .84 + i * .425;
      if (r.word) {
        text(g, r.word, .2, y, .3, "#b4c3cf", 1);
        text(g, String(r.amount), 1.22, y, .297, "white", w - 1.4);
        g.globalAlpha = 1;
        return;
      }
      g.fillStyle = r.color;
      if (r.kind === "Agent") g.fillRect(.2, y - .12, .08, .24);
      else {
        g.strokeStyle = r.color;
        g.lineWidth = .026;
        g.strokeRect(.14, y - .08, .19, .16);
        g.fillRect(.14, y - .05, .19, .024);
      }
      text(g, r.kind, .42, y, .25, "#b4c3cf", .69);
      text(g, (r.likely ? "Likely " : "") + r.label, 1.22, y, .297, r.color, w - 2.99);
      text(g, r.amount, w - .16, y, .285, "white", 1.49, "right");
      g.globalAlpha = 1;
    };
    rows.forEach((r, i) => {
      if (r.left) line(r.left, i, 1 - r.a);
      line(r, i, r.a);
    });
  });
  facePaint.userData.id = "Storage";
  facePaint.userData.ownerAt = uv => shown.find((_, i) => Math.abs((1 - uv.y) * 1.98 - .84 - i * .425) < .2125)?.owner;
  k.picks.push(facePaint);

  const lanes = [];
  d.drives.forEach((v, i) => {
    const { x: cx, w: uw } = drives[i], w = uw - .22;
    // A metal drive leaning on two feet, with its connector at the front edge.
    k.meter(() => {
      for (const side of [-1, 1]) box(ink, cx + side * (uw / 2 - .42), .56, 8.85, .3, 1, .45, .09);
      box(v.kind === "ssd" ? "#9fb0bc" : "#6d7f8e", cx, .93, 9.42, uw, 2.22, v.kind === "ssd" ? .2 : .34, .13, TILT);
      box(gold, ...onFace(cx, 0, -1.09, -.1), Math.min(1.5, uw * .4), .07, .1, .02, TILT);
      for (const u of [-1, 1]) for (const up of [-1, 1]) box(steel, ...onFace(cx, u * (uw / 2 - .07), up * 1.03, .02), .07, .07, .03, .02, TILT);
    });
    const face = k.meterMesh(k.screen(...onFace(cx, 0, 0, .02), w, H, (g, data, width, h, say) => paintDrive(g, data.drives[i], width, h, say, i), TILT));
    face.userData.id = "drive" + i;
    pick("drive" + i, cx, 1, 9.3, uw, 1.7, 1.9);
    const run = channel(w);
    for (const [key, { lane: down }] of Object.entries(run.rows)) {
      const at = (u) => new T.Vector3(...onFace(cx, u - w / 2, H / 2 - down, .05));
      const path = new T.LineCurve3(at(run.from + .08), at(run.to - .08));
      const way = key === "read_per_s" ? WAY.read : WAY.write;
      for (let j = 0; j < 4; j++) lanes.push({ path, i, key, way, s: j, off: j / 4, ease: 2 + j, v: 0 });
    }
  });

  const beads = k.meterMesh(beadMesh(k, 256));
  const stripe = new T.InstancedBufferAttribute(new Float32Array(beads.instanceMatrix.count), 1);
  beads.geometry.setAttribute("stripe", stripe);
  beads.material.onBeforeCompile = s => {
    s.vertexShader = "attribute float stripe; varying float band;\n" + s.vertexShader.replace("#include <begin_vertex>",
      "#include <begin_vertex>\n band=stripe;");
    s.fragmentShader = "varying float band;\n" + s.fragmentShader.replace("#include <opaque_fragment>",
      "outgoingLight *= 1. - .84 * band * smoothstep(.4,.55,fract((gl_FragCoord.x + gl_FragCoord.y)/7.));\n#include <opaque_fragment>");
  };
  const color = new T.Color();
  // The beads read the steady reading on every frame; their easing stays.
  k.frames.push((dt, t, calm, d) => {
    let n = beads.count;
    for (const lane of lanes) {
      const drive = d.drives[lane.i];
      const rate = drive ? drive[lane.key] : 0;
      const top = cause(d, lane.key);
      const lit = light(d, top);
      color.set(lit.color).multiplyScalar(intensity(k.selected, top?.owner));
      n = bead(beads, lane, n, dt, t, calm, lane.s < beadCount(rate) ? 1 : 0, lane.way, color, beadSpeed(rate));
      stripe.array[n - 1] = lit.stripe ? 1 : 0;
    }
    beads.count = n;
    beads.instanceMatrix.needsUpdate = true;
    if (n) beads.instanceColor.needsUpdate = stripe.needsUpdate = true;
  });
}

function paintDrive(g, drive, w, h, say, i) {
  g.fillStyle = "#0e1924";
  g.fillRect(0, 0, w, h);
  if (!drive) return;
  const fill = fillOf(drive.used, drive.total), hot = almost(fill);
  const { from, to, narrow, rows } = channel(w);
  const room = hot ? "Almost full" : size(drive.used) + " of " + size(drive.total), tone = hot ? "#ffb545" : "#c6dcea";
  text(g, drive.name, .14, .29, narrow ? .32 : .34, "white", narrow ? w - .28 : w * .36);
  if (narrow) text(g, room, .14, .78, .22, tone, w - .28);
  else text(g, room, w - .14, .31, .25, tone, w * .48, "right");
  // How full it is: white light in a dark groove, with a mark at each quarter.
  const top = narrow ? .5 : .57, thick = narrow ? .15 : .24;
  g.fillStyle = "#2a3a48";
  g.fillRect(.14, top, w - .28, thick);
  g.fillStyle = hot ? "#ffb545" : "#f4f7ff";
  g.fillRect(.14, top, (w - .28) * fill, thick);
  g.fillStyle = "#0e1924";
  for (const q of [.25, .5, .75]) g.fillRect(.14 + (w - .28) * q - .012, top, .024, thick);
  for (const [key, word] of [["read_per_s", "Read"], ["written_per_s", "Write"]]) {
    const at = rows[key], y = at.lane, still = drive[key] < 1, way = key === "read_per_s" ? 1 : -1;
    text(g, word, .14, at.text, narrow ? .24 : .28, "#b4c3cf", .66);
    text(g, say.rate("d" + i + word, drive[key]), w - .14, at.text, narrow ? .25 : .3, still ? "#7d8f9d" : "white", narrow ? w - .95 : 1.3, "right");
    g.fillStyle = "#1d2b38";
    g.fillRect(from, y - (narrow ? .06 : .1), to - from, narrow ? .12 : .2);
    // Arrow heads, so that the way can be seen while nothing moves.
    g.strokeStyle = "#4c6172";
    g.lineWidth = .026;
    for (let x = from + .2; x < to - .1; x += .32) {
      g.beginPath();
      g.moveTo(x - .035 * way, y - .055);
      g.lineTo(x + .035 * way, y);
      g.lineTo(x - .035 * way, y + .055);
      g.stroke();
    }
  }
}

import * as T from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { ink, black, steel, text, digits, canvas } from "./kit.js";
import { readings, screenOwner, dividerAt, rowY } from "../readings.js";
import { thread, memory, intensity } from "../lights.js";
import { heatGlow, haze } from "./heat.js";

function lights(k, geo, points, read) {
  const m = new T.InstancedMesh(geo, new T.MeshBasicMaterial({ toneMapped: false }), points.length);
  const stripe = new T.InstancedBufferAttribute(new Float32Array(points.length), 1);
  geo.setAttribute("stripe", stripe);
  m.material.onBeforeCompile = (s) => {
    s.vertexShader = "attribute float stripe; varying float band;\n" + s.vertexShader.replace("#include <begin_vertex>", "#include <begin_vertex>\n band=stripe;");
    s.fragmentShader = "varying float band;\n" + s.fragmentShader.replace("#include <opaque_fragment>", "outgoingLight *= 1. - .84 * band * smoothstep(.4,.55,fract((gl_FragCoord.x + gl_FragCoord.y)/7.));\n#include <opaque_fragment>");
  };
  // The light diffused by each lens follows the same interpolated colour.
  const { map, g } = canvas(64, 64);
  const fade = g.createRadialGradient(32, 32, 1, 32, 32, 32);
  fade.addColorStop(0, "white");
  fade.addColorStop(1, "#ffffff00");
  g.fillStyle = fade;
  g.fillRect(0, 0, 64, 64);
  const glow = new T.InstancedMesh(new T.PlaneGeometry(), new T.MeshBasicMaterial({ map, blending: T.AdditiveBlending, transparent: true,
  depthWrite: false, opacity: 0.23 }), points.length);
  points.forEach(([x, y, z, w, h, d], i) => {
    const top = d > h;
    const matrix = new T.Matrix4().makeRotationX(top ? -Math.PI / 2 : 0);
    matrix.scale(new T.Vector3(w * 1.95, top ? d * 2.3 : h * 3.1, 1));
    glow.setMatrixAt(i, matrix.setPosition(x, y + (top ? h * 0.6 : 0), z + (top ? 0 : d * 0.66)));
  });
  k.scene.add(glow);
  const off = new T.Color("#253443");
  points.forEach(([x, y, z, w, h, d], i) => {
    m.setMatrixAt(i, new T.Matrix4().makeScale(w, h, d).setPosition(x, y, z));
    m.setColorAt(i, off);
  });
  k.scene.add(m);
  const c = new T.Color(), goal = new T.Color(), tinted = new T.Color();
  // Recompute ownership bands at 15 Hz. The LEDs still ease every frame.
  let bands, sampled = -Infinity;
  const rates = points.map((_, i) => 3 + i * 1.71 % 4);
  k.frames.push((dt, t, calm, d) => {
    if (t - sampled >= 1 / 15) {
      bands = read(d);
      sampled = t;
    }
    bands.forEach(({ color, level, owner, stripe: s }, i) => {
      goal.copy(off).lerp(tinted.set(color), level * intensity(k.selected, owner));
      const a = 1 - Math.exp(-dt * (calm ? 1 : rates[i]));
      m.getColorAt(i, c);
      m.setColorAt(i, c.lerp(goal, a));
      glow.setColorAt(i, c.sub(off));
      stripe.array[i] += ((s ? 1 : 0) - stripe.array[i]) * a;
    });
    glow.instanceColor.needsUpdate = m.instanceColor.needsUpdate = stripe.needsUpdate = true;
  });
}

// One of the three wall instruments; its paint joins the atlas its siblings
// make, and a thin plane keeps its picks and owner clicks as they were.
function instrument(k, id, x, w, title, faces) {
  const y = 3.48, z = -6.92;
  k.meter(() => {
    k.box(steel, x, y, z, w, 2.26, 0.32, 0.14, -0.31);
    k.box(black, x, y + 0.04, z + 0.12, w - 0.06, 2.18, 0.22, 0.1, -0.31);
    for (const dx of [-1, 1]) k.box(ink, x + w * 0.36 * dx, 1.3, z, 0.25, 2.6, 0.35, 0.07);
  });
  let shown = [];
  const paint = (g, d, width, h, say, now) => {
    const {total, rows} = readings(d, id, say, now);
    shown = rows;
    const divider = width * dividerAt(id);
    g.fillStyle = "#0e1924";
    g.fillRect(0, 0, width, h);
    text(g, title, 0.21, 0.48, 0.41, "#bbcddd", divider - 0.39);
    digits(g, total, 0.19, 1.25, 0.74, "white", divider - 0.43);
    g.fillStyle = "#354656";
    g.fillRect(divider, 0.25, 0.022, 1.48);
    // When the owner changes the row fades out and in within 0.4 s.
    const line = (r, i, alpha) => {
      if (alpha <= 0) return;
      g.globalAlpha = alpha;
      const y = rowY(i), left = divider + 0.21;
      g.fillStyle = r.color;
      if (r.kind === "App") {
        g.strokeStyle = r.color;
        g.lineWidth = 0.034;
        g.strokeRect(left, y - 0.1, 0.23, 0.2);
        g.fillRect(left, y - 0.048, 0.23, 0.027);
      } else {
        g.fillRect(left + 0.065, y - 0.14, 0.1, 0.28);
      }
      text(g, r.kind, left + 0.34, y, 0.31, "#b4c3cf");
      const valueWidth = id === "Internet" ? 1.58 : 1.1;
      text(g, (r.likely ? "Likely " : "") + r.label, left + 1.29, y, 0.355, r.color, width - left - valueWidth - 1.61);
      text(g, r.amount, width - 0.18, y, 0.34, "white", valueWidth, "right");
      g.globalAlpha = 1;
    };
    rows.forEach((r, i) => {
      if (r.left) line(r.left, i, 1 - r.a);
      line(r, i, r.a);
    });
    if (id === "Processor" && d.cpu.temperature_c != null) {
      text(g, say.deg("temp", d.cpu.temperature_c) + (d.cpu.slowed ? " · Slowed by heat" : ""), 0.19, 1.8, 0.26, d.cpu.slowed ?
      "#ffb545" : "#8fa5b5", divider - 0.43);
    }
  };
  faces.push({ id, x, w, paint, ownerAt: uv => screenOwner(id, shown, uv) });
}

export function hardware(k, d) {
  const { box, pick } = k;
  const faces = [];
  instrument(k, "Processor", -8.38, 8.68, "Processor", faces);
  instrument(k, "Memory", 0, 7.76, "Memory", faces);
  instrument(k, "Internet", 8.38, 8.68, "Internet ↓", faces);
  // One canvas and one mesh for the three faces, so the wall stays one draw
  // call; thin planes keep the picks and the owner clicks as they were.
  const bw = faces.reduce((n, f) => n + f.w - 0.26, 0);
  let x0 = 0;
  const geos = faces.map((f) => {
    const geo = new T.PlaneGeometry(f.w - 0.26, 1.98);
    const uv = geo.attributes.uv;
    for (let q = 0; q < uv.count; q++) uv.setXY(q, (x0 + uv.getX(q) * (f.w - 0.26)) / bw, uv.getY(q));
    x0 += f.w - 0.26;
    geo.rotateX(-0.31);
    geo.translate(f.x, 3.56, -6.68);
    return geo;
  });
  const atlas = canvas(Math.round(bw * 128), Math.round(1.98 * 128));
  k.meterMesh(k.mesh(mergeGeometries(geos), new T.MeshBasicMaterial({ map: atlas.map, toneMapped: false }), 0, 0, 0));
  k.painted(atlas.g, atlas.map, bw, 1.98, (g, d, width, h, say, now) => {
    let x = 0;
    for (const f of faces) {
      g.save();
      g.translate(x, 0);
      f.paint(g, d, f.w - 0.26, h, say, now);
      g.restore();
      x += f.w - 0.26;
    }
  });
  for (const f of faces) {
    const m = new T.Mesh(new T.PlaneGeometry(f.w - 0.26, 1.98), new T.MeshBasicMaterial());
    m.position.set(f.x, 3.56, -6.68);
    m.rotation.x = -0.31;
    m.updateMatrixWorld();
    m.userData.id = f.id;
    m.userData.ownerAt = f.ownerAt;
    k.picks.push(m);
  }
  const fast = d.machine.fast_threads, other = d.threads.map((_, i) => i).filter((i) => !fast.includes(i));
  const half = Math.ceil(fast.length / 2);
  const rows = [fast.slice(0, half), fast.slice(half), other].filter((r) => r.length);
  const indicators = [], points = [], order = [], vents = [];
  const n = 8;
  box(ink, -8.08, 0.105, -3.8, 9.25, 0.21, 4.87, 0.1);
  rows.forEach((ids, j) => {
    const pitch = 9 / ids.length, z = -6.15 + (j + 0.5) * 4.7 / rows.length, w = pitch * 0.935, h = 2.39 - j * 0.61;
    ids.forEach((i, a) => {
      const x = -8.08 + (a - (ids.length - 1) / 2) * pitch;
      box("#455462", x, h / 2 + 0.2, z, w, h, 1.24, 0.095);
      box(black, x, h / 2 + 0.2, z + 0.59, w * 0.9, h - 0.09, 0.13, 0.055);
      for (let b = 0; b < 5; b++) box(ink, x, h + 0.21, z - 0.39 + b * 0.16, w * 0.64, 0.024, 0.084);
      for (let b = 0; b < n; b++) points.push([x, 0.31 + (h - 0.22) * (b + 0.5) / n, z + 0.664, w * 0.73, (h - 0.22) / n * 0.69,
      0.037]);
      indicators.push([x, h + 0.216, z + 0.426, w * 0.72, 0.035, 0.104]);
      vents.push({ x, y: h + 0.224, z: z - 0.07, w: w * 0.6, h: 0.74, vent: true, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
      order.push(i);
      pick("cpu" + i, x, h / 2 + 0.2, z, w, h, 1.3);
    });
  });
  lights(k, new T.BoxGeometry(), indicators, (d2) => order.map((i) => thread(d2, i, 1)[0]));
  lights(k, new T.BoxGeometry(), points, (d2) => order.flatMap((i) => thread(d2, i, n)));
  heatGlow(k, d, vents);
  haze(k, d, [{ x: -8.08, z: -3.8, y: 2.45, h: 1.8, w: 6.5, slowed: d2 => d2.cpu.slowed }]);
  const gigabytes = d.machine.memory_total / 2 ** 30;
  const unit = Math.max(1, 2 ** Math.ceil(Math.log2(gigabytes / 128)));
  const count = Math.ceil(gigabytes / unit);
  const cols = Math.ceil(Math.sqrt(count)), depth = Math.ceil(count / cols);
  box(ink, -0.92, 0.33, -3.8, 4.72, 0.66, 4.87, 0.15);
  pick("Memory", -0.92, 0.55, -3.8, 4.72, 1.1, 4.87);
  lights(k, new RoundedBoxGeometry(1, 1, 1, 1, 0.14), Array.from({ length: count }, (_, i) => [-0.92 + ((i % cols + 0.5) / cols -
  0.5) * 4.36, 0.701, -3.8 + ((Math.floor(i / cols) + 0.5) / depth - 0.5) * 4.42, 3.52 / cols, 0.135, 3.33 / depth]), (d2) => memory(
  d2, count));
  k.anchor("Processor", -8.08, 1.2, -3.8, 9.3, 2.6, 4.9);
}

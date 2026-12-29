import * as T from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { ink, black, steel, gold, text, digits, canvas } from "./kit.js";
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

export function hardware(k, d, prefs = {}) {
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
  const n = 8;

  const setCpu = k.slot((sk, style = "blades") => {
    const indicators = [], points = [], order = [], vents = [];
    sk.box(ink, -8.08, 0.105, -3.8, 9.25, 0.21, 4.87, 0.1);
    const pointGeo = style === "glass"
      ? new T.CylinderGeometry(0.5, 0.5, 1, 20)
      : style === "deck"
        ? new RoundedBoxGeometry(1, 1, 1, 1, 0.16)
        : new T.BoxGeometry();
    const indGeo = style === "glass" ? new T.CylinderGeometry(0.5, 0.5, 1, 20) : new T.BoxGeometry();

    rows.forEach((ids, j) => {
      const pitch = 9 / ids.length, z = -6.15 + (j + 0.5) * 4.7 / rows.length, w = pitch * 0.935;
      const h = style === "deck" ? 1.05 - j * 0.18 : 2.39 - j * 0.61;
      ids.forEach((i, a) => {
        const x = -8.08 + (a - (ids.length - 1) / 2) * pitch;
        if (style === "glass") {
          const r = Math.min(w * 0.44, 0.52);
          sk.tube("#1d2732", x, 0.29, z, r * 1.06, 0.18);
          sk.mesh(new T.CylinderGeometry(r, r, h - 0.16, 20),
            new T.MeshStandardMaterial({ color: "#b8daee", transparent: true, opacity: 0.24, roughness: 0.12, depthWrite: false }),
            x, 0.3 + (h - 0.16) / 2, z);
          sk.tube("#2b3946", x, 0.22 + h, z, r * 1.04, 0.12);
          for (let b = 0; b < n; b++) {
            points.push([x, 0.42 + (h - 0.34) * (b + 0.5) / n, z, r * 1.48, (h - 0.34) / n * 0.62, r * 1.48]);
          }
          indicators.push([x, 0.29 + h, z, r * 1.28, 0.04, r * 1.28]);
          vents.push({ x, y: 0.31 + h, z, w: r * 1.4, h: r * 1.4, vent: false, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
        } else if (style === "copper") {
          sk.box("#222b33", x, h / 2 + 0.2, z, w * 0.78, h, 1.04, 0.06);
          const fins = 6;
          for (let f = 0; f < fins; f++) {
            sk.box(f % 2 ? "#d59a6c" : "#b97349", x, 0.36 + (h - 0.24) * f / (fins - 1), z - 0.02, w * 0.96, 0.065, 1.22, 0.02);
          }
          sk.box(black, x, h / 2 + 0.2, z + 0.56, w * 0.58, h - 0.12, 0.12, 0.04);
          for (let b = 0; b < n; b++) points.push([x, 0.32 + (h - 0.24) * (b + 0.5) / n, z + 0.632, w * 0.44, (h - 0.24) / n * 0.64, 0.036]);
          indicators.push([x, h + 0.22, z + 0.42, w * 0.7, 0.038, 0.1]);
          vents.push({ x, y: h + 0.23, z: z - 0.05, w: w * 0.68, h: 0.8, vent: true, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
        } else if (style === "deck") {
          sk.box("#293440", x, h / 2 + 0.2, z, w, h, 1.26, 0.09);
          sk.box(black, x, h + 0.21, z, w * 0.88, 0.05, 1.06, 0.025);
          for (let b = 0; b < n; b++) {
            const col = b % 2, row = Math.floor(b / 2);
            const tx = x + (col - 0.5) * w * 0.36;
            const tz = z + (row / 3 - 0.5) * 0.72;
            points.push([tx, h + 0.255, tz, w * 0.3, 0.05, 0.18]);
          }
          indicators.push([x, h + 0.18, z + 0.625, w * 0.74, 0.055, 0.035]);
          vents.push({ x, y: h + 0.26, z, w: w * 0.7, h: 0.8, vent: false, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
        } else if (style === "obsidian") {
          sk.box("#101720", x, h / 2 + 0.2, z, w * 0.94, h, 1.18, 0.05);
          sk.box("#2d3d4d", x, h + 0.21, z, w * 0.94, 0.045, 1.18, 0.02);
          sk.box(black, x, h / 2 + 0.2, z + 0.58, w * 0.24, h - 0.16, 0.06, 0.015);
          for (let b = 0; b < n; b++) points.push([x, 0.34 + (h - 0.26) * (b + 0.5) / n, z + 0.62, w * 0.13, (h - 0.26) / n * 0.74, 0.035]);
          indicators.push([x, h + 0.236, z + 0.52, w * 0.8, 0.028, 0.04]);
          vents.push({ x, y: h + 0.24, z: z - 0.06, w: w * 0.6, h: 0.7, vent: false, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
        } else {
          // Default: stepped server blades.
          sk.box("#455462", x, h / 2 + 0.2, z, w, h, 1.24, 0.095);
          sk.box(black, x, h / 2 + 0.2, z + 0.59, w * 0.9, h - 0.09, 0.13, 0.055);
          for (let b = 0; b < 5; b++) sk.box(ink, x, h + 0.21, z - 0.39 + b * 0.16, w * 0.64, 0.024, 0.084);
          for (let b = 0; b < n; b++) points.push([x, 0.31 + (h - 0.22) * (b + 0.5) / n, z + 0.664, w * 0.73, (h - 0.22) / n * 0.69, 0.037]);
          indicators.push([x, h + 0.216, z + 0.426, w * 0.72, 0.035, 0.104]);
          vents.push({ x, y: h + 0.224, z: z - 0.07, w: w * 0.6, h: 0.74, vent: true, rx: -Math.PI / 2, temp: d2 => d2.cpu.temperature_c });
        }
        order.push(i);
        sk.pick("cpu" + i, x, h / 2 + 0.2, z, w, h, 1.3);
      });
    });
    lights(sk, indGeo, indicators, (d2) => order.map((i) => thread(d2, i, 1)[0]));
    lights(sk, pointGeo, points, (d2) => order.flatMap((i) => thread(d2, i, n)));
    heatGlow(sk, d, vents);
    haze(sk, d, [{ x: -8.08, z: -3.8, y: 2.45, h: 1.8, w: 6.5, slowed: d2 => d2.cpu.slowed }]);
  });

  setCpu(prefs.cpu || "blades");

  const gigabytes = d.machine.memory_total / 2 ** 30;
  const unit = Math.max(1, 2 ** Math.ceil(Math.log2(gigabytes / 128)));
  const count = Math.ceil(gigabytes / unit);
  const cols = Math.ceil(Math.sqrt(count)), depth = Math.ceil(count / cols);
  pick("Memory", -0.92, 0.55, -3.8, 4.72, 1.1, 4.87);

  const setRam = k.slot((sk, style = "grid") => {
    const cellX = (i) => -0.92 + ((i % cols + 0.5) / cols - 0.5) * 4.36;
    const cellZ = (i) => -3.8 + ((Math.floor(i / cols) + 0.5) / depth - 0.5) * 4.42;
    const cw = 3.52 / cols, cd = 3.33 / depth;

    if (style === "dimm") {
      // Standing vertical DIMM modules in slotted sockets with glowing top light bars.
      sk.box("#16202a", -0.92, 0.19, -3.8, 4.72, 0.38, 4.87, 0.1);
      for (let r = 0; r < depth; r++) {
        const rz = -3.8 + ((r + 0.5) / depth - 0.5) * 4.42;
        sk.box("#273544", -0.92, 0.42, rz, 4.48, 0.1, cd * 0.62, 0.02);
      }
      const bars = Array.from({ length: count }, (_, i) => {
        const x = cellX(i), z = cellZ(i);
        const w = cw * 0.84, d2 = Math.min(cd * 0.46, 0.24);
        sk.box("#243240", x, 0.86, z, w, 0.84, d2, 0.025);
        sk.box("#3a4c5e", x, 0.86, z + d2 * 0.52, w * 0.9, 0.72, 0.02, 0.008);
        return [x, 1.32, z, w * 0.92, 0.09, d2 * 0.85];
      });
      lights(sk, new T.BoxGeometry(), bars, (d2) => memory(d2, count));
    } else if (style === "core") {
      // Dark core-memory deck framed by brass rails dividing recessed glowing cells.
      sk.box("#1c2329", -0.92, 0.33, -3.8, 4.72, 0.66, 4.87, 0.1);
      for (const sx of [-1, 1]) sk.box(gold, -0.92 + sx * 2.34, 0.68, -3.8, 0.08, 0.06, 4.84, 0.02);
      for (const sz of [-1, 1]) sk.box(gold, -0.92, 0.68, -3.8 + sz * 2.41, 4.74, 0.06, 0.08, 0.02);
      for (let c = 1; c < cols; c++) {
        const x = -0.92 + (c / cols - 0.5) * 4.36;
        sk.box(gold, x, 0.685, -3.8, 0.045, 0.04, 4.5, 0.01);
      }
      for (let r = 1; r < depth; r++) {
        const z = -3.8 + (r / depth - 0.5) * 4.42;
        sk.box(steel, -0.92, 0.685, z, 4.46, 0.04, 0.045, 0.01);
      }
      const cells = Array.from({ length: count }, (_, i) => [cellX(i), 0.695, cellZ(i), cw * 0.78, 0.09, cd * 0.78]);
      lights(sk, new T.BoxGeometry(), cells, (d2) => memory(d2, count));
    } else if (style === "blocks") {
      // Frosted translucent acrylic blocks lit from beneath.
      sk.box("#293440", -0.92, 0.25, -3.8, 4.72, 0.5, 4.87, 0.12);
      const glassMat = new T.MeshStandardMaterial({ color: "#cfe3f2", transparent: true, opacity: 0.28, roughness: 0.16, depthWrite: false });
      const pads = Array.from({ length: count }, (_, i) => {
        const x = cellX(i), z = cellZ(i);
        sk.mesh(new RoundedBoxGeometry(cw * 0.96, 0.42, cd * 0.96, 1, 0.06), glassMat, x, 0.74, z);
        return [x, 0.56, z, cw * 0.84, 0.11, cd * 0.84];
      });
      lights(sk, new RoundedBoxGeometry(1, 1, 1, 1, 0.14), pads, (d2) => memory(d2, count));
    } else {
      // Default: flat light grid on dark plinth.
      sk.box(ink, -0.92, 0.33, -3.8, 4.72, 0.66, 4.87, 0.15);
      lights(sk, new RoundedBoxGeometry(1, 1, 1, 1, 0.14), Array.from({ length: count }, (_, i) => [cellX(i), 0.701, cellZ(i), cw, 0.135, cd]), (d2) => memory(d2, count));
    }
  });

  setRam(prefs.ram || "grid");
  k.anchor("Processor", -8.08, 1.2, -3.8, 9.3, 2.6, 4.9);
  return { setCpu, setRam };
}

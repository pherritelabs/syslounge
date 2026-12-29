import * as T from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { ink, black, steel, shell, gold, text } from "./kit.js";
import { light, intensity } from "../lights.js";

// Pure figures: how many cells light, the sign words and the top users.
export const CELLS = 9;
export const cellsLit = (level, n = CELLS) => Math.min(n, Math.ceil(level * n));
export const marks = (b) => b ? [...b.by].sort((a, c) => c.share - a.share).slice(0, 3) : [];
export function stateInfo(b) {
  const sub = b.state === "full" ? "charged" : b.minutes_left != null ? Math.round(b.minutes_left) + " min left" : "—";
  return { word: b.state, color: b.state === "charging" ? gold : b.state === "full" ? "#33787b" : "#9fb3c2", sub };
}

export function battery(k, d, plan) {
  if (!d.battery) return;
  const cx = plan?.front?.battery?.x ?? -.5, z = 9.1;
  const { box, mesh, screen, pick } = k;
  box(ink, cx, 0.06, z, 1.75, 0.12, 1.15, 0.04);
  box(shell, cx, 0.97, z, 1.5, 1.7, 0.85, 0.16);
  box(black, cx, 0.95, z + 0.4, 1.28, 1.42, 0.12, 0.05);
  for (const dx of [-1, 1]) box(steel, cx + dx * 0.62, 0.97, z + 0.44, 0.1, 1.5, 0.06, 0.02);
  // The cells light from the bottom up; the rest stay dark inside the recess.
  const cells = new T.InstancedMesh(new RoundedBoxGeometry(0.95, 0.1, 0.06, 1, 0.02), new T.MeshBasicMaterial({
  toneMapped: false }), CELLS);
  for (let j = 0; j < CELLS; j++) cells.setMatrixAt(j, new T.Matrix4().setPosition(cx, 0.42 + j * 0.14, z + 0.46));
  const lit = new T.Color("#d7e8f2"), off = new T.Color("#253443"), c = new T.Color(), goalColor = new T.Color();
  for (let j = 0; j < CELLS; j++) cells.setColorAt(j, off);
  k.scene.add(cells);
  // A tilted sign: percent, state and time left.
  k.meter(() => box(ink, cx, 1.95, z + 0.25, 1.5, 0.5, 0.07, 0.03, -0.5));
  k.meterMesh(screen(cx, 1.974, z + 0.289, 1.4, 0.44, (g, d2, w, h, say) => {
    const b2 = d2.battery;
    if (!b2) return;
    const info = stateInfo(b2);
    g.fillStyle = "#0c1823";
    g.fillRect(0, 0, w, h);
    text(g, say.pct("level", b2.level), 0.07, 0.13, 0.26, "white", 0.7);
    text(g, info.word, w - 0.06, 0.13, 0.15, info.color, 0.6, "right");
    const sub = b2.state === "full" ? "charged" : b2.minutes_left != null ? say.min("mins", b2.minutes_left) + " left" : "—";
    text(g, sub, 0.07, 0.34, 0.14, "#9fb3c2", w - 0.9);
  }, -0.5));
  // Up to three small striped marks: who probably uses the most.
  // Session power is always an estimate. Apply the pattern to every chip,
  // including neutral marks, independently of the owner's CPU confidence.
  const chips = new T.InstancedMesh(new T.PlaneGeometry(.158, .114),
    new T.MeshBasicMaterial({ toneMapped: false }), 3);
  for (let i = 0; i < 3; i++) {
    const matrix = new T.Matrix4().makeRotationX(-.5);
    matrix.setPosition(cx + .21 + i * .18, 1.87, z + .351);
    chips.setMatrixAt(i, matrix);
    chips.setColorAt(i, off);
  }
  k.scene.add(chips);
  k.meterMesh(chips);
  chips.material.onBeforeCompile = shader => {
    shader.fragmentShader = shader.fragmentShader.replace("#include <opaque_fragment>", `
      outgoingLight *= 1. - .96 * smoothstep(.46,.54,fract((gl_FragCoord.x + gl_FragCoord.y)/4.5));
      #include <opaque_fragment>
    `);
  };
  // A plug and cable: plugged in and gold while charging, parked beside the
  // body otherwise.
  const outlet = new T.Vector3(cx + 1.15, 0.16, 10.3);
  box(ink, outlet.x, 0.14, outlet.z, 0.42, 0.28, 0.3, 0.04);
  box(steel, outlet.x, 0.2, outlet.z + 0.14, 0.3, 0.14, 0.03, 0.01);
  if (d.battery.state === "charging") {
    const path = new T.CubicBezierCurve3(new T.Vector3(outlet.x, 0.24, outlet.z - 0.1), new T.Vector3(outlet.x - 0.4,
      0.9, outlet.z - 0.5), new T.Vector3(cx + 0.5, 0.7, z + 0.7), new T.Vector3(cx + 0.42, 0.55, z + 0.44));
    mesh(new T.TubeGeometry(path, 24, 0.035, 6), new T.MeshStandardMaterial({ color: ink }), 0, 0, 0);
    box(steel, cx + 0.42, 0.55, z + 0.46, 0.16, 0.12, 0.1, 0.03);
    mesh(new T.PlaneGeometry(0.3, 0.3), new T.MeshBasicMaterial({ color: gold, transparent: true, opacity: 0.5,
    blending: T.AdditiveBlending, depthWrite: false }), cx + 0.42, 0.55, z + 0.52);
  } else {
    const path = new T.CubicBezierCurve3(new T.Vector3(cx + 0.8, 0.1, z + 0.3), new T.Vector3(cx + 1.1, 0.12, z + 0.6),
      new T.Vector3(cx + 0.9, 0.12, z + 0.9), new T.Vector3(cx + 1.15, 0.12, z + 0.75));
    mesh(new T.TubeGeometry(path, 20, 0.035, 6), new T.MeshStandardMaterial({ color: ink }), 0, 0, 0);
    box(steel, cx + 1.15, 0.14, z + 0.72, 0.14, 0.1, 0.16, 0.03);
    box(ink, cx + 0.8, 0.3, z + 0.28, 0.12, 0.4, 0.12, 0.03);
  }
  pick("Battery", cx, 1.1, z, 1.8, 2.2, 1.4);
  // The cells and chips read the steady reading on every frame; the easing stays.
  k.frames.push((dt, t, calm, d) => {
    const a = 1 - Math.exp(-dt * (calm ? 1 : 4));
    const b2 = d.battery;
    const level = b2 ? b2.level : 0;
    const chipTint = marks(b2).map(({owner}) => ({
      owner, color: new T.Color(light(d, { owner, confidence: "likely" }).color)
    }));
    chips.count = chipTint.length;
    const goal = intensity(k.selected, chipTint[0]?.owner);
    const litCount = cellsLit(level);
    for (let j = 0; j < CELLS; j++) {
      cells.getColorAt(j, c);
      cells.setColorAt(j, c.lerp(goalColor.copy(off).lerp(lit, j < litCount ? goal : 0), a));
    }
    cells.instanceColor.needsUpdate = true;
    chipTint.forEach(({ owner, color }, i) => {
      chips.getColorAt(i, c);
      chips.setColorAt(i, c.lerp(goalColor.copy(color).multiplyScalar(intensity(k.selected, owner)), a));
    });
    if (chipTint.length) chips.instanceColor.needsUpdate = true;
  });
}
import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
import { canvas, ink, steel, gold } from "./kit.js";

// A landing on the right edge, level with the aisle. The jambs guide the
// turn onto the mat. DOOR is just inside the dark, facing forward (+z).
export const DOOR = [14.49, -0.55];
const [cx, entry] = DOOR;
const cz = entry - 0.49, HALF = 0.99, POST = 2.08;
export const landing = [
  [13, 16, -2, -1.35], [13, 16, 2.02, 3],
  [cx - HALF - 0.32, cx - HALF, cz - 0.28, cz + 0.34],
  [cx + HALF, cx + HALF + 0.32, cz - 0.28, cz + 0.34]
];

export function door(k, { stage = "plinth" } = {}) {
  const { solid, mesh, scene, anchor, box, slot } = k;
  // Carry the case's three layers around the landing; hidden when the stage fades out.
  const setStage = slot((sk, mode) => {
    if (mode === "faded") return;
    sk.box(ink, cx, -0.56, 0.1, 3.47, 0.94, 3.88, 0.33);
    sk.box(steel, cx, -0.23, 0.1, 3.28, 0.14, 3.67, 0.065);
    sk.box("#374959", cx, -0.115, 0.1, 3.18, 0.22, 3.56, 0.09);
  });
  setStage(stage);
  box(ink, cx, 0.014, cz + 0.08, 1.98, 0.038, 0.66, 0.015);
  box(steel, cx, 0.038, cz + 0.33, 1.87, 0.025, 0.12);
  const lights = [];
  for (const side of [-1, 1]) {
    const x = cx + side * (HALF + 0.15);
    box(ink, x, POST / 2, cz, 0.31, POST, 0.59, 0.045);
    box(steel, x, 0.14, cz, 0.41, 0.28, 0.78, 0.06);
    box(steel, x, POST / 2, cz + 0.29, 0.13, POST, 0.045, 0.02);
    for (let i = 0; i < 3; i++) box(ink, x, 0.45 + i * 0.1, cz + 0.32, 0.15, 0.045, 0.02);
    lights.push(new T.BoxGeometry(0.045, POST, 0.03).translate(side * HALF, POST / 2, 0.295));
  }
  for (const z of [-0.14, 0, 0.14])
    solid(new T.TorusGeometry(HALF + 0.15, 0.16, 12, 40, Math.PI), ink, cx, POST, cz + z);
  solid(new T.TorusGeometry(HALF + 0.15, 0.065, 8, 40, Math.PI), steel, cx, POST, cz + 0.26);
  lights.push(new T.TorusGeometry(HALF, 0.023, 6, 40, Math.PI).translate(0, POST, 0.295));
  const trim = new T.MeshBasicMaterial({ color: gold, toneMapped: false });
  mesh(mergeGeometries(lights), trim, cx, 0, cz);
  // Ribbed runner with a double woven border to match the lounge rug.
  box("#63291f", cx, 0.013, 0.25, 2.08, 0.032, 1.94, 0.02);
  box("#90341e", cx, 0.03, 0.25, 1.97, 0.025, 1.84);
  for (const z of [-0.52, -0.43, 0.93, 1.02]) box(gold, cx, 0.044, z, 1.97, 0.012, 0.038);
  for (let i = 0; i < 10; i++) box("#79291b", cx, 0.044, -0.31 + i * 0.125, 1.95, 0.012, 0.022);
  // Inside it is dark above and warm at the floor, as if a lit room lay below.
  const { map, g } = canvas(64, 128);
  const fill = g.createLinearGradient(0, 0, 0, 128);
  for (const [at, color] of [[0, "#0b0e13"], [0.45, "#1d1512"], [0.8, "#6b371b"], [1, "#d98a45"]]) fill.addColorStop(at, color);
  g.fillStyle = fill;
  g.fillRect(0, 0, 64, 128);
  const shape = new T.Shape().moveTo(-HALF, 0).lineTo(HALF, 0).lineTo(HALF, POST)
    .absarc(0, POST, HALF, 0, Math.PI).lineTo(-HALF, 0);
  const inside = new T.ShapeGeometry(shape, 24);
  const at = inside.attributes.position, uv = inside.attributes.uv;
  for (let i = 0; i < at.count; i++) uv.setXY(i, at.getX(i) / (2 * HALF) + 0.5, at.getY(i) / (POST + HALF));
  const glow = new T.MeshBasicMaterial({ map, toneMapped: false, side: T.DoubleSide });
  mesh(inside, glow, cx, 0, cz - 0.24);
  const lamp = new T.PointLight(0xffb46b, 2, 5);
  lamp.position.set(cx, 1.1, cz + 0.6);
  scene.add(lamp);
  anchor("Door", cx, 1.55, cz, 2.6, 3.1, 0.6);
  // The robots arrive after the arch is built, so the caller hands them over.
  let bots = [], lit = 0;
  k.frames.push((dt, t, calm) => {
    const near = bots.some((b) => b.vis > 0.05 && Math.hypot(b.pos[0] - DOOR[0], b.pos[1] - DOOR[1]) < 2.2);
    lit += ((near ? 1 : 0) - lit) * (1 - Math.exp(-dt * (calm ? 2 : 4)));
    trim.color.set(gold).multiplyScalar(0.86 + lit * 1.4);
    lamp.intensity = 2 + lit * 5;
    glow.color.setScalar(0.75 + lit * 0.5);
  });
  return Object.assign((list) => { bots = list; }, { setStage });
}

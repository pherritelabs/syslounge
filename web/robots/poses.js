import { pastime, showProps } from "./breaks.js";
import { workingPose } from "./stations.js";
import { distance } from "./paths.js";

const TAU = 6.283185307179586;
// A stable 0..1 from a seed and an index, so every robot wanders its own way.
const rand = (seed, k) => {
  let x = (Math.imul(seed ^ (k + 1), 2654435761) ^ 0x9e3779b9) >>> 0;
  x = Math.imul(x ^ (x >>> 16), 2246822519) >>> 0;
  return ((x ^ (x >>> 13)) >>> 0) / 2 ** 32;
};
export const seedOf = (key) => {
  let h = 2166136261;
  for (let i = 0; i < key.length; i++) h = Math.imul(h ^ key.charCodeAt(i), 16777619);
  return h >>> 0;
};
// A stable 0..1 from a seed and an index, exported for the small life.
export const noise = rand;
// A session's load: its threads and its share of the cards, under a root, so
// that 0.05 threads give 0.1, one thread 0.45 and five threads 1.
export const sessionLoad = (threads, cards) => Math.sqrt(Math.min(1, threads / 5 + cards));

// The lightning: eight strengths from load, time and a seed. Pure, so node
// can test it: never all dark, the sum rises with load, and no bolt jumps
// over 0.25 from one frame at 60 a second to the next. The flicker never
// runs over 2.4 times a second, for photosensitivity.
// How far a bolt reaches, 1 being the glass. A faint one is thin, but it is an
// arc to the glass all the same; short ones look like a spark at the core.
export const arc = (s) => {
  const x = Math.min(1, Math.max(0, s) / 0.42);
  return x * x * (3 - 2 * x) * (0.92 + 0.06 * Math.min(1, s));
};
export function bolts(load, t, seed) {
  // The wander: steps of 0.6 to 1.4 seconds on one of the eight bolts, the
  // pattern repeating every eight steps so the search stays bounded. One
  // fades while the next appears; now and then a second joins it.
  const step = [];
  let period = 0;
  for (let k = 0; k < 8; k++) { step[k] = 0.6 + 0.8 * rand(seed, k); period += step[k]; }
  let x = t % period;
  if (x < 0) x += period;
  let k = 0;
  while (k < 7 && x >= step[k]) { x -= step[k]; k++; }
  const on = [Math.floor(rand(seed, 50) * 8)];
  for (let j = 1; j < 8; j++) on[j] = (on[j - 1] + 1 + Math.floor(rand(seed, j + 100) * 7)) % 8;
  const second = (j) => (rand(seed, j + 200) < 0.28 ? (on[j] + 1 + Math.floor(rand(seed, j + 300) * 6)) % 8 : -1);
  const fade = 0.25;
  const wIn = x < fade ? x / fade : 1, wOut = x < fade ? 1 - x / fade : 0;
  const out = [];
  for (let j = 0; j < 8; j++) {
    // The faint idle bolt: 45 to 65 % of its size.
    let idle = 0;
    if (j === on[k]) idle += wIn;
    if (j === on[(k + 7) % 8]) idle += wOut;
    if (j === second(k)) idle += wIn * 0.5;
    if (j === second((k + 7) % 8)) idle += wOut * 0.5;
    idle *= 0.55 + 0.1 * Math.sin(TAU * 0.6 * t + rand(seed, j + 400) * TAU);
    // More load: more bolts at the same time, larger and crackling.
    const env = Math.min(1, Math.max(0, (load - (0.04 + 0.58 * j / 7)) / 0.38));
    const crackle = 1 - (0.08 + 0.12 * load) *
      (0.5 + 0.5 * Math.sin(TAU * (1.3 + 1.1 * rand(seed, j + 500)) * t + rand(seed, j + 600) * TAU));
    out[j] = Math.max(idle, env * crackle);
  }
  return out;
}


// The eight strengths as shown: none at all for one at rest, and in between
// while it takes a session or lets go of it.
export const boltStrengths = (mix, load, t, seed) => bolts(load, t, seed).map((v) => v * mix);

export function pose(b, dt, t, calm, mode = "mix") {
  const { model, part: p, type, speed, pos, goal, materials } = b;
  const walking = distance(pos, goal) > 1e-3;
  // Idle robots sit on the sofa or explore the shelf.
  const posture = type === "rest" ? "sofa" : type === "lounge" ? goal[3] || "stand" : null;
  const station = b.overflow || workingPose(type, goal, b.size, b.angle);
  const face = walking ? b.angle : station.yaw;
  const ease = calm || !b.posed ? 1 : 1 - Math.exp(-dt * 10);
  b.posed = true;
  const diff = face - model.rotation.y;
  model.rotation.y += ease * Math.atan2(Math.sin(diff), Math.cos(diff));
  b.stride += dt * speed * 3.16;
  const reaching = !walking && Math.cos(diff) > 0.9;
  const offset = reaching || ease === 1 && !walking ? station.z - pos[1] : 0;
  b.reach = walking ? 0 : (b.reach || 0) + (offset - (b.reach || 0)) * ease;
  const step = walking ? Math.sin(b.stride) * 0.78 : Math.sin(Math.PI * (b.reach / (offset || 1))) * 0.32;
  const kind = b.overflow && type !== "lounge" ? "thinking" : posture || type;
  let [l, r, leg, nod, out] = walking ? [-step, step, step, 0.05, 0] : {
    command: [-1.37 + 0.064 * Math.sin(t * 15), -1.37 + 0.055 * Math.sin(t * 12), 0, 0.13, -0.29],
    online: [-1.39, -1.4 + 0.062 * Math.sin(t * 6), 0, 0.22, -0.08],
    files: [-0.96 + 0.15 * Math.sin(t * 2), -0.92 + 0.19 * Math.cos(t * 2), 0, 0.32, 0.1],
    waiting: [0, -2.85, 0, -0.1, 0.28 + 0.13 * Math.sin(t * 3)],
    sofa: [-0.48, -0.48, -1.48, 0.34, 0],
    report: [-1.15, -1.15, 0, -0.1, 0.18],
    thinking: [-0.55, -0.1, 0, -0.17 + 0.09 * Math.cos(t * 2), 0.08],
    cafe: [-.45, -.45, -1.46, .17, 0],
    gpu: [-1.29, -1.32, 0, .18, -.18],
    stand: [-0.1, -0.1, 0, 0.03, 0.04]
  }[kind] ?? [0, 0, 0, 0, 0.04];
  // The small life: a stretch, a wave or a book over the still pose.
  if (b.life && t < b.life.until && !walking) {
    if (b.life.kind === "stretch") { l = -2.45 + 0.08 * Math.sin(t * 2); r = -2.45 - 0.08 * Math.sin(t * 2); }
    if (b.life.kind === "wave") { r = -2.25; out = 0.5 + 0.3 * Math.sin(t * 6); }
    if (b.life.kind === "book") { l = r = -1.05; nod = 0.5; }
  }
  // Small, independent movements: follow a neighbour, swing a foot, or
  // lean forward to examine a book. Keep the still pose for reduced motion.
  const phase = t + rand(b.seed, 731) * 17;
  if (kind === "sofa" && !calm && !b.life) {
    const lean = Math.max(0, Math.sin(phase * .72)) ** 4;
    l -= .21 * lean;
    r += .17 * Math.cos(phase * .85);
    nod = .15 + .18 * lean;
    leg += .15 * Math.sin(phase * 1.8);
  }
  const sitting = !walking && (kind === "sofa" || kind === "cafe");
  const activity = sitting && !b.life && b.vis > .95 ? pastime(mode, b.seed, t) : null;
  const sip = calm ? 0 : Math.max(0, Math.cos(phase * .9)) ** 4;
  if (activity === "coffee") {
    r = -1.22 - sip * 1.05;
    nod = .15 - .32 * sip;
    out = -.16;
  } else if (activity === "book") {
    l = r = -1.26;
    nod = .42 + (calm ? 0 : .06 * Math.sin(phase * 1.5));
    out = -.12;
  } else if (kind === "gpu" && !calm) {
    // Alternate hands on the side controls, then glance up at the card.
    const beat = phase * (4 + 4 * b.load);
    l += .33 * Math.sin(beat);
    r += .29 * Math.sin(beat + 2.5);
    nod = .17 + .22 * Math.sin(phase * 2);
  }
  b.activity = activity;
  function turn(o, v, axis = "x") {
    o.rotation[axis] += (v - o.rotation[axis]) * ease;
  }
  turn(p.arm_l, l);
  turn(p.arm_r, r);
  turn(p.arm_l, out, "z");
  turn(p.arm_r, -out, "z");
  turn(p.leg_l, leg);
  turn(p.leg_r, sitting ? leg : -leg);
  // A resting robot that is open looks around; the others nod a little.
  const look = b.life?.kind === "head" ? 0.5 * Math.sin(t * 1.1)
    : !walking && kind === "stand" ? 0.55 * Math.sin(t * 0.45)
    : activity === "book" ? (calm ? 0 : .15 * Math.sin(phase * 2))
    : kind === "sofa" && !calm ? .52 * Math.sin(phase * .61)
    : 0.18 * Math.sin(t * 1.6);
  turn(p.head, nod);
  turn(p.head, walking ? 0 : look, "y");
  const seated = sitting && kind === "sofa";
  const lift = walking ? 0 : station.lift;
  if (b.stool) {
    // On the sofa it sits without one.
    b.stool.visible = lift > 0.1 && !seated;
    b.stool.position.set(pos[0], lift / 2, pos[1] + b.reach);
    b.stool.scale.y = lift;
  }
  // Keep the deeper packs clear of the sofa cushion.
  const seatX = ["hermes", "antigravity", "grok"].includes(b.agent) ? -10.94 : -11.13;
  model.position.set(seated ? seatX : pos[0], lift + 0.046 * Math.abs(step), pos[1] + b.reach);
  showProps(b, sitting, activity, sip, calm ? 0 : phase);
  b.shadow.position.set(pos[0], 0.036, model.position.z);
  b.shadow.visible = !seated;
  if (!calm) b.phase = (b.phase + dt * (4 + 22 * b.load)) % (2 * Math.PI);
  // The lightning: with reduced motion or no connection the bolts stand
  // still and stay visible. A sleeping robot has its one bolt at half.
  const tt = calm ? 0 : t;
  const mix = b.mix ?? 1;
  const strengths = boltStrengths(mix, b.load, tt, b.seed);
  if (type === "rest") for (let j = 0; j < 8; j++) strengths[j] *= 0.5;
  // Keep arcs between the electrodes of cylindrical packs.
  const fixed = ["codex", "hermes", "grok"].includes(b.agent);
  for (let j = 1; j <= 8; j++) {
    const bolt = p["bolt_" + j], s = strengths[j - 1];
    bolt.scale.setScalar(1e-4 + arc(s));
    if (!fixed) bolt.rotation.z = 0.26 * Math.sin(b.phase + j * 7);
  }
  // The paint, the eyes and the chest follow the mix: plain and dim at rest,
  // the session's colour and lit at work, over 0.8 s each way.
  materials.get("bolt").m.emissiveIntensity = mix * (2.4 + b.load * (2.2 + 0.32 * Math.sin(tt * 15)));
  const core = materials.get("core");
  if (core) core.m.emissiveIntensity = (1 - mix) * 0.1 + mix * (0.65 + b.load * (2.6 + 0.32 * Math.sin(tt * 15)));
  materials.get("spark").m.emissiveIntensity = (1 - mix) * 0.12 + mix * (0.8 + 0.72 * b.load);
  const glow = materials.get("glow");
  if (glow) glow.m.emissiveIntensity = (1 - mix) * 0.1 + mix;
  model.updateMatrixWorld();
}

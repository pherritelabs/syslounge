import { MeshStandardMaterial, Color } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { assign } from "./stations.js";
import { household } from "./household.js";
import { place, tint } from "../feed.js";
import { breakProps } from "./breaks.js";
import { batch } from "./batch.js";
import { contact } from "../room/studio.js";
import { distance, grow } from "./paths.js";
import { pose, sessionLoad, seedOf } from "./poses.js";

// The robots in the room: residents and guests, who come and go through the
// door (household.js), and the helpers, who stay with their session and report
// back. Here they get their bodies, their paint and their light.
const REST = new Color("#c9ccc8");
const mixed = new Color();
export const activeHelper = (a) => place(a) !== "rest";

export async function crew(k, d, plan, { instant = false } = {}) {
  const models = {}, bots = [], blocks = plan.blocks.map((r) => grow(r, 0.74));
  await Promise.all(["claude", "codex", "opencode", "hermes", "antigravity", "grok"].map(async (key) => models[key] = (await new GLTFLoader().loadAsync("assets/robot-" + key + ".glb")).scene));
  const house = household({ bots, plan, walls: blocks, instant,
    create: (r, s) => shell(r.key, r.agent, r.local ? "#ae79ff" : s && tint(newest, s.key)) });
  let newest = d;

  function shell(key, agent, hue, size = 1) {
    // An agent without a model of its own uses the one of OpenCode.
    const model = (models[agent] || models.opencode).clone(), part = {};
    model.traverse((o) => {
      part[o.name] = o;
      if (!o.isMesh) return;
      const m = o.material = o.material.clone();
      if (m.name === "paint") m.color.set(hue ?? REST);
      if (m.name === "glass") m.depthWrite = false;
      if (["bolt", "spark", "glow"].includes(m.name)) {
        m.color.set(0);
        m.emissive.set(m.name === "glow" ? "#ffedce" : hue ?? REST);
        m.emissiveIntensity = 1;
      }
      // The chest core keeps the old light of its own; the bolts in the globe
      // may burn brighter at idle, and must not drag the core with them.
      if (o.name === "core_mesh") m.name = "core";
    });
    const shadow = contact(k);
    const group = batch(model);
    k.scene.add(group.skin);
    const hit = k.pick(key, 0, 0, 0, 1.4 * size, 2.55 * size, 1.4 * size);
    const b = { ...group, model, shadow, part, s: null, key, agent, helper: false, hit, size,
      radius: 0.742 * size, phase: 0, stride: 0, speed: 0, angle: 0, load: 0, seed: seedOf(key),
      state: "working", hue: new Color(hue ?? REST), mix: hue ? 1 : 0, vis: 1, type: null, pos: null, goal: null };
    if (size === 1) b.props = breakProps(k.scene);
    bots.push(b);
    return b;
  }

  function helper(data, s, a) {
    const b = shell(s.key + "/" + a.id, s.key.split(":")[0], tint(data, s.key), 0.64);
    b.helper = true;
    b.radius = 0.475;
    b.stool = k.mesh(new RoundedBoxGeometry(0.82, 1, 0.64, 1, 0.07),
      new MeshStandardMaterial({ color: "#445564" }), 0, 0, 0);
    return b;
  }

  k.updates.push((data) => {
    newest = data;
    house.update(data, k.preferences.extras, k.preferences.pastime);
    // Helpers stay as they were: they belong to a session and report back.
    const helperKeys = new Set();
    for (const s of data.sessions) for (const a of s.helpers) {
      if (!activeHelper(a)) continue;
      const key = s.key + "/" + a.id;
      helperKeys.add(key);
      let b = bots.find((o) => o.key === key);
      if (!b) b = helper(data, s, a);
      b.a = a;
      b.s = s;
      if (b.type !== place(a)) assign(b, place(a), bots, plan, blocks);
    }
    for (const b of bots) {
      if (b.s) b.hue.set(tint(data, b.s.key));
      if (!b.helper) { b.a = b.s; continue; }
      if (helperKeys.has(b.key) || b.type === "report") continue;
      const parent = bots.find((o) => o.s?.key === b.s.key && !o.helper);
      if (parent) assign(b, "report", bots, plan, blocks, parent.goal);
      else b.done = true;
    }
  });

  k.frames.push((dt, t, calm, d) => {
    house.step(dt, t, { calm, quiet: k.rest });
    for (const b of [...bots]) {
      if (b.helper && b.type === "report" && distance(b.goal, b.pos) < 1e-3) {
        const parent = bots.find((o) => o.s?.key === b.s.key && !o.helper);
        if (parent && distance(parent.pos, b.pos) > 2.4) assign(b, "report", bots, plan, blocks, parent.goal);
        else {
          b.exit = (b.exit || 0) + dt;
          if (b.exit > 1.3) b.done = true;
          b.vis = Math.min(1, Math.max(0, (1.3 - b.exit) * 3));
        }
      }
      if (b.done) {
        b.props?.remove();
        k.scene.remove(b.skin, b.shadow);
        k.picks.splice(k.picks.indexOf(b.hit), 1);
        bots.splice(bots.indexOf(b), 1);
        b.skin.children.forEach((m) => {
          m.geometry.dispose();
          m.material.dispose();
        });
        b.shadow.geometry.dispose();
        b.shadow.material.map.dispose();
        b.shadow.material.dispose();
        if (b.stool) {
          k.scene.remove(b.stool);
          b.stool.geometry.dispose();
          b.stool.material.dispose();
        }
        b.skeleton.dispose();
        continue;
      }
      // The paint, the lightning and the chest over 0.8 s, each way.
      const way = ((b.s || b.local) && b.type !== "door" ? 1 : 0) - b.mix;
      b.mix += Math.sign(way) * Math.min(Math.abs(way), dt / 0.8);
      mixed.copy(REST).lerp(b.hue, b.mix);
      b.materials.get("paint").m.color.copy(mixed);
      for (const part of ["bolt", "spark", "core"]) b.materials.get(part)?.m.emissive.copy(mixed);
      b.model.scale.setScalar(Math.max(1e-3, b.size * b.vis));
      b.shadow.scale.setScalar(Math.max(1e-3, b.size * b.vis));
      // The bolts read the steady reading on every frame.
      const u = b.s ? d.usage.find((u2) => u2.owner.session === b.s.key) : null;
      b.target = b.local ? sessionLoad(0, b.local.load) : b.s ? sessionLoad(u?.cpu_threads || 0, d.gpus.flatMap((g) => g.users).reduce((v, u2) => v + (u2.owner.session ===
      b.s.key ? u2.load : 0), 0)) : 0;
      b.load += ((k.rest ? 0 : b.target) - b.load) * (1 - Math.exp(-dt * (calm ? 1 : 4)));
      pose(b, dt, calm ? 0 : t, calm, k.preferences.pastime);
      b.hit.position.copy(b.model.position);
      b.hit.position.y += 1.24 * b.size;
      b.hit.updateMatrixWorld();
    }
  });
  // Small life is left out: it is slow, it goes on most of the time that nothing
  // else does, and it would keep the whole room at the full frame rate.
  bots.lively = () => house.waiting() > 0 || bots.some((b) =>
    distance(b.pos, b.goal) > 1e-3 ||
    b.vis < 1 - 1e-3 ||
    b.type === "door" ||
    (b.exit || 0) > 0 ||
    Math.abs(((b.s || b.local) && b.type !== "door" ? 1 : 0) - b.mix) > 1e-3
  );
  return bots;
}

import { inside, distance, crosses, shortest } from "./paths.js";

// One at rest takes the sofa first, one whose agent is open stands on the
// floor. A session that has finished comes first on the sofa: if no seat is
// free, a resident gets up for it.
export function assign(bot, type, bots, plan, walls, pivot) {
  const guest = (o) => type === "rest" && o.type === "lounge";
  const free = (p, yields) => inside(p) && !walls.some((w) => crosses(p, p, w)) && bots.every((o) => o === bot ||
    yields && guest(o) || distance(p, o.goal) >= bot.radius + o.radius &&
    (bot.pos || distance(p, o.pos) >= bot.radius + o.radius));
  const open = (p) => free(p, false);
  const built = type !== "lounge" ? plan.slots[type] || [] : bot.state === "open" ? plan.slots.lounge
    : [...plan.slots.rest, ...plan.slots.lounge];
  const choices = built.concat(plan.stands?.[type] || []);
  const near = pivot || choices[0];
  const seat = type === "rest" && !built.some(open) && built.find((p) => free(p, true));
  let goal = seat || choices.find(open);
  for (let i = 0; !goal && i < 200; i++) {
    const a = (pivot ? Math.atan2(bot.pos[1] - pivot[1], bot.pos[0] - pivot[0]) : 0) + i * 2.4, r = 1.35 + Math.floor(i / 12) *
    0.5;
    const p = [near[0] + r * Math.cos(a), near[1] + r * Math.sin(a)];
    if (open(p) && (!bot.pos || shortest(bot.pos, p, walls))) goal = p;
  }
  bot.overflow = goal && !built.includes(goal) && !pivot
    ? { yaw: Math.atan2(near[0] - goal[0], near[1] - goal[1]), z: goal[1], lift: 0 }
    : null;
  bot.type = type;
  bot.path = null;
  bot.goal = goal || bot.pos || near;
  bot.pos ??= bot.goal;
  if (seat) for (const o of bots) if (guest(o) && distance(o.goal, seat) < bot.radius + o.radius) {
    assign(o, "lounge", bots, plan, walls);
  }
}

// Route to a turning point with full backpack clearance. Once facing the
// work, step the last few centimetres up to the keys or shelf.
export function workingPose(type, slot, size, heading) {
  const [x, z] = slot;
  const helper = size < 1;
  switch (type) {
    // Each command desk has its own way and working point: the far row
    // faces away from the camera, the near row faces it.
    case "command": return z > 3
      ? {yaw: Math.PI, z: helper ? 4.51 : 4.73, lift: helper ? 0.44 : 0}
      : {yaw: 0, z: helper ? 1.255 : 1.035, lift: helper ? 0.44 : 0};
    case "online": return {yaw: Math.PI, z: helper ? -0.96 : -0.74, lift: helper ? 0.46 : 0};
    case "files": return {yaw: Math.PI, z: helper ? 1.34 : 1.56, lift: 0};
    case "thinking":
      return {yaw: Math.atan2(Math.min(0.48, Math.max(-0.48, 1.32 - x)), 3.5 - z), z, lift: 0};
    case "waiting": return {yaw: 0.2, z, lift: 0.024};
    case "rest": return {yaw: Math.PI / 2, z, lift: 0.38};
    // Where one at rest looks, and whether it sits, come from its place.
    case "lounge": return {yaw: slot[2] ?? heading, z, lift: slot[3] === "sofa" ? 0.38 : 0};
    default: return {yaw: heading, z, lift: 0};
  }
}

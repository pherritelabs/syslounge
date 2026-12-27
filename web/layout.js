import { landing } from "./room/door.js";

export function layout(d) {
  const cards = d.gpus.length;
  const slots = {
    // The island: two desks with their users' backs to the camera, two back
    // to back behind them whose users stand at z 0.8 facing the camera.
    command: [[-4.4, 4.97], [-1.75, 4.97], [-4.4, 0.8], [-1.75, 0.8]],
    files: [[-9.61, 1.82], [-8.08, 1.82]],
    online: [[4.8, -0.32], [6.9, -0.32], [9, -0.32]],
    thinking: [[1.32, 4.7], [-0.25, 4.98], [2.89, 4.7]],
    waiting: [[-8.11, 4.76], [-8.4, 6.37], [-8.4, 3.15]],
    // The sofa: sessions that have finished, and residents while it is free.
    // Each place to rest is [x, z, yaw, posture].
    rest: [4.87, 3.38, 6.36].map((z) => [-9.62, z, Math.PI / 2, "sofa"]),
    // On the floor in front, facing the viewer: no way runs through here.
    lounge: [[-6.4, 6.25, 0.1, "floor"], [-4.85, 6.42, -0.2, "floor"], [-3.3, 6.42, -0.35, "floor"],
      [0.75, 6.3, -0.2, "floor"], [2.3, 6.25, -0.45, "floor"], [-1.75, 6.46, -0.1, "floor"]]
  };
  if (!cards) slots.command.push([6.45, 4.97], [9.1, 4.97]);
  // Floor rectangles are [left,right,back,front].
  const blocks = [
    [-13, 13, -7.5, -1.35],
    [-11.95, -7.6, -0.27, 0.99],
    [-12.62, -11.7, 1.19, 2.22],
    [-12.85, -10.4, 2.3, 7.27],
    [-5.74, -0.42, 2.85, 4.15],
    [-5.74, -0.42, 1.62, 2.72],
    [-0.24, 2.89, 3, 3.85],
    [3.6, 10.2, -2.55, -1.15],
    cards ? [4.64, 12.72, 2.02, 7.14] : [5.06, 10.49, 2.85, 4.15]
  ];
  const front = frontLayout(d);
  const contacts = [...front.contacts];
  for (let i = 0; i < cards; i++) {
    const z = 3.1 + i * 2.96;
    contacts.push([7.91, z, 6.35, 2.21], [11.9, z, 1.15, 1.15]);
  }
  // Standing room for the crowd: open floor where no furniture is built.
  const stands = {
    command: [[-7.7, 5.7], [-0.6, 5.6], [2.2, 5.6]],
    files: [[-9.2, 2.4], [-7.6, 2.4], [-9.2, 4.0], [-7.6, 4.0], [-9.2, 5.6], [-7.6, 5.6]],
    // Not in the aisle: that is the way from the door.
    online: [[3, -0.35], [1.4, -0.35], [0.9, 1.3], [2.4, 1.35]],
    thinking: [],
    waiting: [[-7.7, 5.6], [-7.7, 4.0]],
    rest: [[-8.2, 2.6], [-8.2, 4.2]]
  };
  return { slots, stands, blocks: [...blocks, ...landing, [-12.8,12.8,8,10.6]], front, contacts, wood: cards ? 4.3 : 13 };
}

// Contact prints are [centre x, centre z, width, depth], independent of route obstacles.
export function frontLayout(d) {
  const n = d.drives.length;
  const hasServers = d.hasServers ?? (d.servers != null);
  const start = -12.55, end = 12.55;
  const right = d.battery ? -2.2 : n === 1 ? .15 : n === 2 ? 1.65 : 2.95;
  const width = n > 2 ? 4.62 : d.battery ? 5.45 : n === 1 ? 6.9 : 5.52;
  if (hasServers) {
    const left = d.battery ? 1.8 : right + .6;
    const board = { x: (left + end) / 2, w: end - left };
    const meter = { x: start + width / 2, w: width };
    const pitch = (right - start - width) / n;
    const drives = d.drives.map((_, i) => ({
      x: start + width + pitch * (i + .5) + .17, w: pitch - .42
    }));
    const battery = d.battery ? { x: -.5 } : null;
    const contacts = [meter, board].map(({ x, w }) => [x, 9.42, w - .24, 1.56]);
    for (const { x, w } of drives) contacts.push([x, 9.42, w - .24, 1.56]);
    if (battery) contacts.push([battery.x, 9.1, 1.75, 1.15], [battery.x + 1.15, 10.3, .42, .3]);
    return { board, meter, drives, battery, contacts, storageX: -5.2 };
  }
  // Without a Servers board, grow the storage group (up to 1.35x) and centre it.
  const gap = .42;
  const scale = Math.min(1.35, 21.5 / (right - start));
  const meterW = Math.min(width * 1.25, 7.6);
  const batGap = .85, batSpan = 2.235;
  const driveW = n > 0
    ? Math.min(Math.max(2.3, ((right - start - width) / n - gap) * scale), (23.2 - meterW - (d.battery ? batGap + batSpan : 0)) / n - gap)
    : 0;
  const storageW = meterW + n * (gap + driveW);
  const totalW = storageW + (d.battery ? batGap + batSpan : 0);
  const origin = -totalW / 2;
  const meter = { x: origin + meterW / 2, w: meterW };
  const drives = d.drives.map((_, i) => ({
    x: origin + meterW + gap + driveW / 2 + i * (driveW + gap), w: driveW
  }));
  const battery = d.battery ? { x: origin + storageW + batGap + .875 } : null;
  const contacts = [[meter.x, 9.42, meter.w - .24, 1.56]];
  for (const { x, w } of drives) contacts.push([x, 9.42, w - .24, 1.56]);
  if (battery) contacts.push([battery.x, 9.1, 1.75, 1.15], [battery.x + 1.15, 10.3, .42, .3]);
  return { board: null, meter, drives, battery, contacts, storageX: 0 };
}

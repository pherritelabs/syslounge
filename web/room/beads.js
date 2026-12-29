import * as T from "three";

// Instanced meshes of light beads for cables in the room, and the one curve
// from a rate to how busy a cable is: the internet side and the storage side
// share the helper while keeping independent meshes so style swaps and meter
// visibility toggles stay isolated.
export const beadRate = (rate) => {
  const r = Number.isFinite(rate) ? Math.max(0, rate) : 0;
  return Math.log10(1 + r) / 5;
};
export const beadCount = (rate) => Math.min(4, Math.round(beadRate(rate) * 4));
export const beadSpeed = (rate) => 0.05 + beadRate(rate) ** 3 * 0.5;

// Each caller gets its own instanced mesh so swappable slots dispose only
// their own beads and meter visibility hides storage beads independently.
export function beadMesh(k, capacity) {
  const mesh = new T.InstancedMesh(new T.IcosahedronGeometry(0.065, 0), new T.MeshBasicMaterial(), capacity);
  mesh.count = 0;
  mesh.frustumCulled = false;
  k.scene.add(mesh);
  return mesh;
}

// One bead of one lane: its size glides to the strength of the traffic and its
// place walks the path at the speed the lane runs, from the start for reading
// and from the end for writing, so the way is read from the motion and the
// arrow head.
const matrix = new T.Matrix4();
export function bead(mesh, lane, n, dt, t, calm, strength, dir, color, speed) {
  lane.v += (strength - lane.v) * (1 - Math.exp(-dt * (calm ? 0.7 : lane.ease)));
  // Added up, not time times speed: that would jump at every change of speed.
  if (!calm) lane.run = ((lane.run ?? 0) + dt * speed) % 1;
  const q = ((lane.run ?? 0) + lane.off) % 1;
  matrix.makeScale(lane.v, lane.v, lane.v).setPosition(lane.path.getPoint(dir === 1 ? q : 1 - q));
  mesh.setMatrixAt(n, matrix);
  mesh.setColorAt(n, color);
  return n + 1;
}
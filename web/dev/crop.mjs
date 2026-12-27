// Crops a tight picture around the first robot's globe, at whatever camera is.
export default async (page) => {
  const [x, y] = await page.evaluate(() => {
    const b = room.bots[0];
    const p = b.model.localToWorld(new (Object.getPrototypeOf(room.rig.camera.position).constructor)(0, 1.18, -0.55)).project(room.rig.camera);
    return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
  });
  const w = 120, h = 110;
  await page.screenshot({ path: process.env.CROP || "shots/crop.png",
    clip: { x: Math.max(0, x - w / 2), y: Math.max(0, y - h / 2), width: w, height: h } });
};

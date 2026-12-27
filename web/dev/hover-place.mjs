// Rests the pointer on a place (HOVER, by id) until its label is there.
export default async (page) => {
  const [x, y] = await page.evaluate((id) => {
    const m = room.picks.find((p) => p.userData.id === id) || room.anchors.find((p) => p.userData.id === id);
    const p = m.position.clone().project(room.rig.camera);
    return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
  }, process.env.HOVER || "Files");
  await page.mouse.move(x, y);
  await new Promise((r) => setTimeout(r, 900));
};

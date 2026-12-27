// Brings the camera close to the first robot's globe, for smooth-robot.png.
export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = room.rig;
    room.rig.stop();
    const b = room.bots[0];
    const g = b.part.core_mesh.getWorldPosition(b.model.position.clone());
    controls.target.copy(g);
    camera.position.set(g.x + 1.15, g.y + 0.55, g.z + 2.1);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 900));
};
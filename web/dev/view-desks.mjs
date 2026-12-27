// Close on the island, where the four computers are.
export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = room.rig;
    room.rig.stop();
    camera.position.set(-3.1, 9.2, 10.6);
    controls.target.set(-3.1, 0.7, 2.6);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};

// Looks down on the island, to judge the aisle behind it.
export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = room.rig;
    room.rig.stop();
    camera.position.set(-3.1, 15.5, 5.6);
    controls.target.set(-3.1, 0, 2.4);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};

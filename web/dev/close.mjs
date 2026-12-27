export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = room.rig;
    camera.position.set(-1.2, 5.4, 4.8);
    controls.target.set(5.12, 1.31, -1.1);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1000));
};

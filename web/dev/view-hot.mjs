export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = window.room.rig;
    camera.position.set(-6.8, 12.65, 8.9);
    controls.target.set(-8.1, 2.12, -3.9);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};
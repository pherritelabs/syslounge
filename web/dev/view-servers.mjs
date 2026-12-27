export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = window.room.rig;
    camera.position.set(8.6, 8.8, 20.6);
    controls.target.set(7.45, 1, 9.4);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};
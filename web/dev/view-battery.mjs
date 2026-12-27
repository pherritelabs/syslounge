export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = window.room.rig;
    camera.position.set(1.5, 4.2, 16.5);
    controls.target.set(-0.5, 1.0, 9.4);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};
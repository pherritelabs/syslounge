// Close on the sofa and rug, where robots rest.
export default async (page) => {
  await page.evaluate(() => {
    const { camera, controls } = room.rig;
    room.rig.stop();
    camera.position.set(-4.5, 7.5, 12.5);
    controls.target.set(-9.5, 0.6, 4.4);
    controls.update();
  });
  await new Promise((r) => setTimeout(r, 1200));
};

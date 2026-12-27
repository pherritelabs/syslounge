export default async (page) => {
  await page.evaluate(() => window.room.rig.go("Internet"));
  await new Promise((r) => setTimeout(r, 1300));
  console.log(await page.evaluate(() => JSON.stringify(room.renderer.info.render)));
};

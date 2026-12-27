export default async (page) => {
  await page.evaluate(() => window.room.rig.go("Storage"));
  await new Promise((r) => setTimeout(r, 1500));
};
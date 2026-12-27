export default async (page) => {
  const [x, y] = await page.evaluate(() => {
    const { rig, bots } = room, p = bots.find(b => b.s.project === "Tidepool" && !b.helper).hit.position.clone().project(rig.camera);
    return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
  });
  await page.mouse.click(x, y);
  await page.waitForSelector("aside:not([hidden])");
  await new Promise((r) => setTimeout(r, 1800));
  console.log(await page.evaluate(() => document.querySelector("aside").innerText));
};

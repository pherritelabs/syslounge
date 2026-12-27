import assert from "node:assert/strict";
export default async (page) => {
  const text = (selector) => page.$eval(selector, (e) => e.innerText);
  await page.click("#list");
  assert.match(await text("section"), /Emberfall/);
  await page.click("#privacy");
  assert.doesNotMatch(await text("section"), /Emberfall/);
  await page.click("#list");
  await new Promise((r) => setTimeout(r, 1300));
  async function select(robot) {
    const [x, y] = await page.evaluate((robot2) => {
      const p = robot2 ? room.bots[0].hit.position.clone() : room.rig.camera.position.clone().set(-1, 0.76, -3.8);
      p.project(room.rig.camera);
      return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
    }, robot);
    await page.mouse.click(x, y);
    return text("aside");
  }
  assert.match(await select(false), /of 64 GB/);
  await page.click("aside button");
  assert.match(await select(true), /Project 1/);
  await page.click("#privacy");
  assert.match(await text("aside"), /Emberfall/);
  assert.match(await text("aside"), /Recent steps/);
  await page.click("aside button");
  await page.evaluate(() => room.rig.go("Room", true));
  const point = await page.evaluate(() => {
    // Third Memory cause, on the tilted screen.
    const p = room.rig.camera.position.clone().set(1, 3.03, -6.51).project(room.rig.camera);
    return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
  });
  await page.mouse.click(...point);
  assert.match(await text("aside"), /Cirrus/);
  await page.click("#list");
  await page.click('button[data-owner="app/Loomlet"]');
  assert.match(await text("aside"), /Shared by/);
  async function inspect(position, expected) {
    await page.click("aside button");
    const point = await page.evaluate(coords => {
      room.rig.go("Room", true);
      const p = room.rig.camera.position.clone().set(...coords).project(room.rig.camera);
      return [(1 + p.x) * innerWidth / 2, (1 - p.y) * innerHeight / 2];
    }, position);
    await page.mouse.click(...point);
    assert.match(await text("aside"), expected);
  }
  await inspect([10.7, .92, 9.7], /redis:6379[\s\S]*Left running/);
  await inspect([-.35, .74, 9.6], /Drive 2/);
  await inspect([-10, 1.5, 9.04], /2 drives/);
  console.log("List, privacy, memory, follow, wall, app, server, drive and storage clicks passed");
};

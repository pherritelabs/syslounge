// Turns the round "?" button on, so every label is there at once.
export default async (page) => {
  await page.click("#what");
  await new Promise((r) => setTimeout(r, 900));
};

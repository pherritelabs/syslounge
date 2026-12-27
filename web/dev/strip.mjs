// Takes six numbered pictures 0.2 s apart, to show values and crates gliding.
export default async (page) => {
  for (let i = 0; i < 6; i++) {
    if (i) await new Promise((r) => setTimeout(r, 200));
    await page.screenshot({ path: "shots/smooth-strip-" + (i + 1) + ".png" });
  }
};

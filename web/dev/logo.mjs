// Run as the steps module of shot.mjs at 1160 × 680.
export default async page => {
  await page.waitForFunction(() => !!window.room);
  await page.evaluate(async () => {
    window.room?.renderer.setAnimationLoop(null);
    document.body.replaceChildren();
    document.body.style.display = "flex";
    for (const background of ["#141e29", "#f6f6f3"]) {
      const half = document.createElement("div");
      half.style.cssText = "width:50%;background:"+background+";color:"+(background==="#141e29"?"white":"#17212b");
      for (const file of ["logo", "icon"]) {
        const line = document.createElement("div");
        line.style.cssText="height:340px;display:flex;align-items:center;justify-content:space-evenly";
        for (const size of [256,64,32,16]) {
          const item=document.createElement("div");
          item.style.cssText="display:grid;justify-items:center;gap:12px;font-size:14px";
          const image=new Image(size,size);
          image.src="assets/"+file+".svg";
          item.append(image, size+" px");
          line.append(item);
        }
        half.append(line);
      }
      document.body.append(half);
    }
    await Promise.all([...document.images].map(img=>img.decode()));
  });
};

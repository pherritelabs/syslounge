export default async (page) => {
  console.log(await page.evaluate(async () => {
    const { renderer: r, rig } = window.room, gl = r.getContext(), ext = gl.getExtension("WEBGL_debug_renderer_info");
    const times = [], calls = [], triangles = [];
    for (let i = 0; i <= 60; i++) {
      times.push(await new Promise(requestAnimationFrame));
      calls.push(r.info.render.calls);
      triangles.push(r.info.render.triangles);
    }
    const delta = times.slice(1).map((n, i) => n - times[i]).sort((a, b) => a - b);
    rig.camera.position.x += 0.01;
    rig.controls.update();
    await new Promise(requestAnimationFrame);
    return JSON.stringify({
      gpu: ext && gl.getParameter(ext.UNMASKED_RENDERER_WEBGL),
      canvas: [gl.drawingBufferWidth, gl.drawingBufferHeight],
      calls: Math.max(...calls),
      triangles: Math.max(...triangles),
      mean: (times.at(-1) - times[0]) / 60,
      median: delta[29],
      p95: delta[56],
      moved: { ...r.info.render }
    });
  }));
};

// What the crowd spends its calls and triangles on.
export default async (page) => {
  console.log(await page.evaluate(() => {
    const rows = [];
    window.room.scene.traverse((o) => {
      if (!o.isMesh || !o.visible) return;
      const g = o.geometry;
      const tri = (g.index ? g.index.count : g.attributes.position.count) / 3 * (o.count || 1);
      const name = o.material?.name || o.name || o.type;
      rows.push([name, o.isInstancedMesh ? "instanced" : o.isSkinnedMesh ? "skinned" : "plain", o.count || 1, tri]);
    });
    const by = new Map();
    for (const [name, kind, count, tri] of rows) {
      const key = name + " " + kind;
      const row = by.get(key) || { n: 0, count: 0, tri: 0 };
      row.n++; row.count += count; row.tri += tri;
      by.set(key, row);
    }
    return JSON.stringify([...by].map(([k, v]) => k + ": meshes " + v.n + ", instances " + v.count + ", tris " + Math.round(v.tri)).sort((a, b) => (b.match(/tris (\d+)/)[1] - a.match(/tris (\d+)/)[1])));
  }));
};

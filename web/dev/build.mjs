import * as esbuild from "esbuild";
import { cpSync, watch } from "node:fs";
const copy = (dir) => {
  for (const f of ["index.html", "assets", "style.css"]) cpSync(f, dir + "/" + f, { recursive: true });
};
const build = (entry, dir) => esbuild.build({ entryPoints: entry, bundle: true, format: "esm", outdir: dir, minify: true });
// dist is the live page, dist-demo the demo with all its options.
await build(["main.js"], "dist");
copy("dist");
await build({ main: "demo-entry.js" }, "dist-demo");
copy("dist-demo");
if (process.argv.includes("--serve")) {
  const ctx = await esbuild.context({ entryPoints: { main: "demo-entry.js" }, bundle: true, format: "esm", outdir: "dist-demo", minify: true });
  await ctx.watch();
  for (const f of ["index.html", "assets", "style.css"]) watch(f, () => copy("dist-demo"));
  console.log(await ctx.serve({ host: "127.0.0.1", port: 8793, servedir: "dist-demo" }));
}

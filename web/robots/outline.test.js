import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";

for (const agent of ["hermes", "antigravity", "grok"]) {
  test(agent + " helmet and plasma pack fit the walking radius", async () => {
    const file = await readFile(new URL("../assets/robot-" + agent + ".glb", import.meta.url));
    const { scene } = await new GLTFLoader().parseAsync(Uint8Array.from(file).buffer, "");
    const head = scene.getObjectByName("head");
    head.rotation.x = 0.05; // mid-stride nod in poses.js
    scene.updateMatrixWorld();
    const v = new Vector3();
    for (const part of [head, scene.getObjectByName("backpack")]) {
      let radius = 0;
      part.traverse((o) => {
        if (!o.isMesh) return;
        const points = o.geometry.attributes.position;
        for (let i = 0; i < points.count; i++) {
          v.fromBufferAttribute(points, i).applyMatrix4(o.matrixWorld);
          radius = Math.max(radius, Math.hypot(v.x, v.z));
        }
      });
      assert(radius > 0 && radius <= 0.74, part.name + " radius " + radius);
    }
  });
}

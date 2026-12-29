import * as T from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";
// Each original rigid part gets one joint. Keep its local geometry and use
// the GLB transform directly as the joint matrix, with identity bind poses.
export function batch(model) {
  const skin = new T.Group(), materials = new Map(), joints = [];
  model.traverse((o) => {
    if (!o.isMesh) return;
    const m = o.material, g = o.geometry.clone();
    if (!materials.has(m.name)) materials.set(m.name, { m, parts: [] });
    const n = g.attributes.position.count;
    const weights = new T.BufferAttribute(new Float32Array(n * 4), 4);
    const indices = new T.BufferAttribute(new Uint16Array(n * 4), 4);
    for (let i = 0; i < n; i++) {
      weights.setX(i, 1);
      indices.setX(i, joints.length);
    }
    g.setAttribute("skinIndex", indices);
    g.setAttribute("skinWeight", weights);
    materials.get(m.name).parts.push(g);
    joints.push(o);
  });
  const skeleton = new T.Skeleton(joints, joints.map(() => new T.Matrix4()));
  for (const { m, parts } of materials.values()) {
    // The weights above are always (1,0,0,0). Fetch just the rigid joint
    // instead of sampling three unused matrices from the bone texture.
    m.onBeforeCompile = (shader) => {
      shader.vertexShader = shader.vertexShader
        .replace("#include <skinbase_vertex>", "mat4 joint = bindMatrixInverse * getBoneMatrix(skinIndex.x) * bindMatrix;")
        .replace("#include <skinnormal_vertex>", `
          objectNormal = mat3(joint) * objectNormal;
          #ifdef USE_TANGENT
            objectTangent = mat3(joint) * objectTangent;
          #endif`)
        .replace("#include <skinning_vertex>", "transformed = (joint * vec4(transformed, 1.)).xyz;");
    };
    const obj = new T.SkinnedMesh(mergeGeometries(parts), m);
    obj.bind(skeleton, new T.Matrix4());
    obj.frustumCulled = false;
    skin.add(obj);
  }
  return { skin, materials, skeleton };
}

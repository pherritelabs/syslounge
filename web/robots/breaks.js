import { BoxGeometry, Color, CylinderGeometry, Float32BufferAttribute, Mesh, MeshStandardMaterial, TorusGeometry } from "three";
import { mergeGeometries } from "three/addons/utils/BufferGeometryUtils.js";

// Each prop is one draw call. All robots share the meshes' geometry and material.
function part(shape, tint, x = 0, y = 0, z = 0) {
  const g = shape.index ? shape.toNonIndexed() : shape;
  g.deleteAttribute("uv");
  const color = new Color(tint);
  const rgb = new Float32Array(g.attributes.position.count * 3);
  for (let i = 0; i < rgb.length; i += 3) color.toArray(rgb, i);
  g.setAttribute("color", new Float32BufferAttribute(rgb, 3));
  return g.translate(x, y, z);
}
const mug = mergeGeometries([
  part(new CylinderGeometry(.18,.15,.35,20), "#e69249"),
  part(new CylinderGeometry(.16,.16,.008,20), "#481f15",0,.178),
  part(new TorusGeometry(.174,.016,6,20).rotateX(Math.PI/2), "#fff2d3",0,.18),
  part(new TorusGeometry(.106,.033,6,16), "#e69249",-.205,.015)
]);
const book = mergeGeometries([-1,1].flatMap(side => {
  const leaf = (w,h,d,c,y,z) => part(new BoxGeometry(w,h,d),c,side*.253,y,z).rotateY(side*.42);
  return [
    leaf(.52,.66,.045,"#b44732",0,0),
    leaf(.49,.61,.085,"#fff2cb",0,-.065),
    ...Array.from({length:5},(_,i)=>leaf(.34,.012,.005,"#946f53",.18-i*.075,-.11)),
    leaf(.34,.022,.005,"#ffcd76",.205,.024)
  ];
}));
const cushion = mergeGeometries([
  part(new CylinderGeometry(.54,.49,.71,20), "#21505a",0,.36),
  part(new CylinderGeometry(.56,.55,.15,20), "#4ca49a",0,.77)
]);
const material = new MeshStandardMaterial({vertexColors:true,roughness:.68});
export function breakProps(scene) {
  const meshes = [mug,book,cushion].map(g => new Mesh(g,material));
  for (const m of meshes) m.visible = false;
  scene.add(...meshes);
  return { mug:meshes[0], book:meshes[1], cushion:meshes[2], remove:()=>scene.remove(...meshes) };
}

export function pastime(mode, seed, t) {
  // A bare room keeps the seats free too: no books, no mugs.
  if (mode === "bare") return "quiet";
  if (mode !== "mix") return mode;
  return (Math.floor((t + seed % 17) / 24) + seed) % 2 ? "coffee" : "book";
}

export function showProps(b, seated, activity, sip, phase) {
  if (!b.props) return;
  const {mug,book,cushion} = b.props;
  const {model} = b;
  cushion.visible = seated && b.type === "cafe";
  if (cushion.visible) cushion.position.set(model.position.x,0,model.position.z);
  book.visible = activity === "book";
  mug.visible = activity === "coffee";
  if (book.visible) {
    book.rotation.set(1.06+.04*Math.sin(phase),model.rotation.y,0,"YXZ");
    book.position.set(0,1.27,.74).applyQuaternion(model.quaternion).add(model.position);
  }
  if (mug.visible) {
    mug.rotation.set(-.52*sip,model.rotation.y,0,"YXZ");
    mug.position.set(-.35+.14*sip,1.25+.68*sip,.68-.09*sip).applyQuaternion(model.quaternion).add(model.position);
  }
}

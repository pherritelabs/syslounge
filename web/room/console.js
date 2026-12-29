import { ink, steel, black } from "./kit.js";

// A shallow instrument angled towards the aisle, mounted on two end cheeks.
// It is one of the machine readings, so its back comes off with its face.
export function consoleFace(k, {x,w}, paint) {
  const tilt = -.85, z = 9.42, y = .93;
  k.meter(() => {
    k.box(ink,x,.115,9.42,w-.2,.23,1.58,.09);
    for (const side of [-1,1]) k.box(ink,x+side*(w/2-.42),.56,8.85,.38,1.0,.45,.09);
    k.box(steel,x,y,z,w,2.22,.26,.095,tilt);
    k.box(black,x,y+.075,z+.066,w-.075,2.15,.13,.06,tilt);
  });
  return k.meterMesh(k.screen(x,y+.129,z+.114,w-.22,1.98,paint,tilt));
}

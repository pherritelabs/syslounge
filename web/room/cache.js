import * as T from "three";
import { FullScreenQuad } from "three/addons/postprocessing/Pass.js";
// Cache the fixed exhibit, including its depth, until the camera changes.
// Lights, characters and instruments still depth-test against the exhibit.
export function exhibit(renderer, scene, camera) {
  const base = new T.WebGLRenderTarget(1, 1, { samples: 4, depthTexture: new T.DepthTexture(1, 1), colorSpace: T.SRGBColorSpace });
  const shaded = new T.WebGLRenderTarget(1, 1, { depthBuffer: false });
  const vertexShader = "varying vec2 v; void main(){v=uv; gl_Position=vec4(position.xy,0.,1.);}";
  const uniforms = { depthMap: { value: base.depthTexture }, picture: { value: base.texture }, pixel: { value: new T.Vector2() },
  projection: { value: camera.projectionMatrix } };
  const shade = new FullScreenQuad(new T.ShaderMaterial({
    uniforms,
    vertexShader,
    depthTest: false,
    fragmentShader: `
 varying vec2 v;
 uniform sampler2D depthMap,picture;
 uniform vec2 pixel;
 uniform mat4 projection;
 float eye(vec2 uv){
   return projection[3][2]/(texture2D(depthMap,uv).x*2.-1.+projection[2][2]);
 }
 // Opposed taps cancel the slope of a flat surface. Reject depth jumps
 // outside the model-space radius to keep silhouettes clean.
float tap(vec2 uv,float z,float r){
   float dz=z-eye(uv);
   return dz*inversesqrt(dz*dz+r*r)*(1.-smoothstep(.12,.84,abs(dz)));
 }
 void main(){
   vec4 color=texture2D(picture,v);
   float z=eye(v);
   float ao=0.;
   if(z<120.){
    float a=fract(dot(gl_FragCoord.xy,vec2(.754877,.56984)))*3.14159;
    for(int i=0;i<12;i++){
     float r=.026+.034*float(i);
     vec2 stepUV=r*.5*projection[1][1]*vec2(cos(a),sin(a))*pixel/(pixel.y*z);
     ao+=max(0.,tap(v+stepUV,z,r)+tap(v-stepUV,z,r)-.052);
     a+=1.94161;
    }
   }
   gl_FragColor=vec4(color.rgb*(1.-min(.74,ao*.086)),color.a);
   #include <colorspace_fragment>
 }`
  }));
  const copy = new FullScreenQuad(new T.ShaderMaterial({
    uniforms: { depthMap: uniforms.depthMap, picture: { value: shaded.texture } },
    vertexShader,
    fragmentShader: `varying vec2 v; uniform sampler2D depthMap,picture;
 void main(){
  gl_FragDepth=texture2D(depthMap,v).x;
  gl_FragColor=texture2D(picture,v);
  #include <colorspace_fragment>
 }`
  }));
  renderer.autoClear = false;
  renderer.info.autoReset = false;
  const last = new T.Matrix4(), size = new T.Vector2();
  return () => {
    renderer.info.reset();
    camera.updateMatrixWorld();
    renderer.getDrawingBufferSize(size);
    if (!last.equals(camera.matrixWorld) || base.width !== size.x || base.height !== size.y) {
      base.setSize(size.x, size.y);
      shaded.setSize(size.x, size.y);
      uniforms.pixel.value.set(1 / size.x, 1 / size.y);
      last.copy(camera.matrixWorld);
      camera.layers.set(1);
      renderer.setRenderTarget(base);
      renderer.clear();
      renderer.render(scene, camera);
      renderer.setRenderTarget(shaded);
      shade.render(renderer);
      renderer.setRenderTarget(null);
      camera.layers.set(0);
    }
    renderer.clear();
    copy.render(renderer);
    renderer.render(scene, camera);
  };
}

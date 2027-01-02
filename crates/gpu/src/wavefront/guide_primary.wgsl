// Experimental pinhole geometry capture. Appended only to the guide test
// program, not the normal Wavefront pipelines. Match camera-relative space.
// Raw color bit words are used, not a hash that could collide across faces.
struct GuidePixel {
    normal_depth: vec4<f32>,
    identity: vec4<u32>,
};
@group(0) @binding(8) var<storage, read_write> guide_pixels: array<GuidePixel>;
@compute @workgroup_size(64)
fn guide_primary(@builtin(global_invocation_id) id: vec3<u32>) {
    let i=id.x;
    if i>=camera.dims.x*camera.dims.y {return;}
    let empty=GuidePixel(vec4(0.0),vec4(0u));
    guide_pixels[i]=empty;
    if camera.sun_rgb.w>0.0 {return;} // unsupported multi-ray depth-of-field guidance
    let xy=vec2(i%camera.dims.x,i/camera.dims.x)+camera.film_window.zw;
    let x=f32(xy.x)+0.5;
    let y=f32(xy.y)+0.5;
    let uv=vec2(2.0*x/f32(camera.film_window.x)-1.0,1.0-2.0*y/f32(camera.film_window.y));
    let offset=camera.right.xyz*uv.x+camera.up.xyz*uv.y;
    var o=camera.eye.xyz+offset;
    var d=-camera.back.xyz;
    if camera.eye.w>0.0 {
        o=camera.eye.xyz;
        d=normalize(offset-camera.back.xyz);
    }
    let h=trace(o,d,FAR,false,0.0,MISS,vec3(0.0));
    if h.error!=0u { guide_pixels[i]=GuidePixel(vec4(-1.0),vec4(0u)); return; }
    // This bounded guide does not represent refracted surface endpoints.
    if h.index==MISS || h.index>=GLASS_SIDE_BASE {return;}
    let t=triangles[h.index];
    let g=normalize(cross(t.b.xyz-t.a.xyz,t.c.xyz-t.a.xyz));
    // The back vector leans with a picture shift (eye.w 2); the line of sight does not.
    let back=select(camera.back.xyz,cross(normalize(camera.right.xyz),normalize(camera.up.xyz)),camera.eye.w>1.5);
    let depth=dot(o+d*h.distance-camera.eye.xyz,-back);
    if depth<=0.0 {return;}
    guide_pixels[i]=GuidePixel(vec4(g,depth),vec4(u32(t.a.w),bitcast<vec3<u32>>(t.color.xyz)));
}

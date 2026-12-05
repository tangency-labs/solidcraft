struct Case { a:vec4<f32>, b:vec4<f32>, c:vec4<f32>, d:vec4<f32> };
@group(0) @binding(0) var<storage, read> inputs:array<Case>;
@group(0) @binding(1) var<storage, read_write> output:array<vec4<u32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
 if id.x>=arrayLength(&inputs){return;}
 let q=inputs[id.x];
 output[id.x]=vec4(u32(certified_closed_carrier_front(q.a.xyz,q.b.xyz,q.c.xyz,q.d.xyz)),0u,0u,0u);
}

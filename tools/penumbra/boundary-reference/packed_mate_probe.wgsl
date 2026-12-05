// Qualification of the real nine-vec4 storage ABI. This proves reciprocal
// identity, not ordering or scattering. A traversal witness is still needed.
struct Triangle {
    a:vec4<f32>, b:vec4<f32>, c:vec4<f32>,
    color:vec4<f32>, brush:vec4<f32>,
    na:vec4<f32>, nb:vec4<f32>, nc:vec4<f32>,
    optics:vec4<f32>,
};
@group(0) @binding(0) var<storage, read> triangles:array<Triangle>;
@group(0) @binding(1) var<storage, read> queries:array<vec4<u32>>;
@group(0) @binding(2) var<storage, read_write> receipts:array<vec4<u32>>;
fn bits(a:vec3<f32>)->vec3<u32>{
    let w=bitcast<vec3<u32>>(a);
    return select(w,vec3(0u),(w&vec3(0x7fffffffu))==vec3(0u));
}
fn same(a:vec3<f32>,b:vec3<f32>)->bool{return all(bits(a)==bits(b));}
fn opposite(g:Triangle,m:Triangle)->bool{
    return (same(g.a.xyz,m.a.xyz)&&same(g.b.xyz,m.c.xyz)&&same(g.c.xyz,m.b.xyz)) ||
           (same(g.a.xyz,m.b.xyz)&&same(g.b.xyz,m.a.xyz)&&same(g.c.xyz,m.c.xyz)) ||
           (same(g.a.xyz,m.c.xyz)&&same(g.b.xyz,m.b.xyz)&&same(g.c.xyz,m.a.xyz));
}
fn named_mate(slot:u32,t:Triangle,n:u32)->bool{
    let code=t.nc.w;
    return code>=1.0 && code<=f32(n) && code==f32(slot+1u);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    if id.x>=arrayLength(&queries) || id.x>=arrayLength(&receipts){return;}
    let q=queries[id.x];
    let n=arrayLength(&triangles);
    receipts[id.x]=vec4(0u);
    if q.x>=n || q.y>=n || q.x==q.y || q.z==0u || q.w!=3u || n>16777216u {return;}
    let g=triangles[q.x]; let m=triangles[q.y];
    if !named_mate(q.y,g,n) || !named_mate(q.x,m,n) ||
       !(g.optics.w>=1.0 && g.optics.w<=4.0) || m.optics.w!=0.0 ||
       g.a.w!=f32(q.z) || g.a.w==m.a.w || !(m.a.w>0.0) || !opposite(g,m) {return;}
    receipts[id.x]=vec4(1u,q.x,q.y,q.z);
}

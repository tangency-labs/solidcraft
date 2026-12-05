// Qualification predicate only. This does not decide hit order or shade.
@group(0) @binding(0) var<storage, read> input_records:array<vec4<u32>>;
@group(0) @binding(1) var<storage, read_write> output_records:array<vec4<u32>>;

fn find_slot(slot:u32,n:u32)->vec4<u32>{
    var lo=0u;
    var hi=n;
    // At most 8,192 entries. The host checks strict slot ordering.
    for(var step=0u;step<14u && lo<hi;step++){
        let m=(lo+hi)/2u;
        let s=input_records[1u+m].x;
        if s<slot {lo=m+1u;} else {hi=m;}
    }
    if lo==n {return vec4(0u);}
    let record=input_records[1u+lo];
    if record.x!=slot {return vec4(0u);}
    return record;
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id:vec3<u32>){
    let n=input_records[0u].x;
    let q=input_records[0u].y;
    if n==0u || n>8192u || q>arrayLength(&output_records) ||
       1u+n>arrayLength(&input_records) || q>arrayLength(&input_records)-(1u+n) || id.x>=q {return;}
    let query=input_records[1u+n+id.x];
    // w=3 is an independently supplied witness: exact coincident contact
    // and correct opposing facing. Never infer it from close floats here.
    if query.x==query.y || query.z==0u || query.w!=3u {
        output_records[id.x]=vec4(0u);return;
    }
    let a=find_slot(query.x,n);
    let b=find_slot(query.y,n);
    if a.z==0u || b.z!=a.z || a.y!=query.y || b.y!=query.x ||
       a.w!=query.z || b.w!=query.z {output_records[id.x]=vec4(0u);return;}
    output_records[id.x]=vec4(1u,a.z,query.z,0u);
}

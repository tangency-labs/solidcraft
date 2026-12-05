"""Instrument a private plain native-shader source copy; no write to renderer.

Guards enumerated edges, including the 16-entry finite studio light table.
GGX/texture/aging LUTs, host indirect and auxiliary
lanes, optional guide/probe shaders and shader variants outside the
assembled source remain unqualified. Never emits a global zero receipt.
"""
import argparse
from collections import Counter
from pathlib import Path
import re


def instrument(source, lane):
    # The scoped proof relies on exactly these evaluated source families.
    # A new raw address in one of them must be reviewed, not silently left
    # outside the instrumentation. Other buffer families remain unqualified.
    for family,count in [(r"incoming\.ids",5),(r"outgoing\.ids",5),(r"nodes",2),
                         (r"studio\.lights",6),(r"proxy",3),(r"triangles",14)]:
        if len(re.findall(r"\b"+family+r"\s*\[",source))!=count:
            raise ValueError("unrecognized native bounds index family")
    # The rough conductor helper adds one fixed index-zero load. Treat
    # literal slot zero separately from all data-dependent indices; a new
    # dynamic read must never be accepted by increasing an aggregate count.
    optical = re.findall(r"\bcamera\.optical\s*\[([^\]]+)\]", source)
    expected_optical = {"0":19,"slot":35,"k":3,"curved_slot":2,
                        "contact_slot":1,"exterior_contact":1,"contact":1}
    if (Counter(optical) != expected_optical or
            source.count("let material=camera.optical[0].planes[2];") != 1):
        raise ValueError("unrecognized native bounds optical index family")
    scout_pending = "if ray.shadow.w==0.0 {atomicStore(&outgoing.size,1u);}"
    if len(re.findall(r"\boutgoing\.size\b", source)) != 6 or source.count(scout_pending) != 1:
        raise ValueError("unrecognized outgoing queue counter use")
    for shape in (r"\boptical\s*:\s*array<OpticalVolume,\s*50>",
                  r"\bplanes\s*:\s*array<vec4<f32>,\s*5>"):
        if not re.search(shape,source):
            raise ValueError("optical uniform capacity changed")
    if not re.search(r"\blights\s*:\s*array<Light,\s*16>", source) or not re.search(
        r"\bproxy\s*:\s*array<f32,\s*16>", source
    ):
        raise ValueError("finite studio light table capacity changed")
    if re.search(r"@binding\s*\(\s*12\s*\)",source):
        raise ValueError("private native bounds binding occupied")
    substitutions = (
        ('// PENUMBRA_TEXTURE_BINDING',
         '// PENUMBRA_TEXTURE_BINDING\n'+lane, 1),
        ('    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}\n    let xy=',
         '''    let i=id.x;
    if !native_bounds_check(NATIVE_BOUNDS_PRIMARY, native_bounds_pixels(camera.dims.x,camera.dims.y,min(arrayLength(&rays),arrayLength(&incoming.ids)))) {return;}
    if i>=camera.dims.x*camera.dims.y{return;}
    let xy=''', 1),
        ('    if id.x>=atomicLoad(&incoming.size){return;}',
         '''    let native_incoming_count=atomicLoad(&incoming.size);
    if !native_bounds_check(NATIVE_BOUNDS_INCOMING, native_incoming_count<=arrayLength(&incoming.ids)) {return;}
    if id.x>=native_incoming_count {return;}''', 3),
        ('    let uniform=LightChoice(',
         '''    if !native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT, n>0u && n<=16u) {return LightChoice(16u,0.0);}
    let uniform=LightChoice(''', 1),
        ('    if ray.d.w>0.0 && ray.medium.w==0.0 {\n        for (var k=0u;k<u32(camera.back.w);k++) {',
         '''    if ray.d.w>0.0 && ray.medium.w==0.0 {
        if !native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT, native_bounds_studio_count(camera.back.w)) {rays[i]=ray;return;}
        for (var k=0u;k<u32(camera.back.w);k++) {''', 1),
        ('    let n=u32(camera.back.w);',
         '''    if !native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT, native_bounds_studio_count(camera.back.w) && camera.back.w>=1.0) {return vec3(0.0);}
    let n=u32(camera.back.w);''', 1),
        ('    let count=u32(camera.back.w);',
         '''    if !native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT, native_bounds_studio_count(camera.back.w)) {rays[i]=ray;return;}
    let count=u32(camera.back.w);''', 1),
        ('        let light=studio.lights[pick.index];',
         '''        if !native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX, pick.index<count) {rays[i]=ray;return;}
        let light=studio.lights[pick.index];''', 1),
        ('    let light=studio.lights[index];',
         '''    if !native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX, index<n) {return vec3(0.0);}
    let light=studio.lights[index];''', 1),
        ('            let light=studio.lights[k];',
         '''            if !native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX, k<16u) {rays[i]=ray;return;}
            let light=studio.lights[k];''', 1),
        ('''    if !DELTA_MESH_WITNESS || id.x>=atomicLoad(&incoming.size){return;}
    let i=incoming.ids[id.x];''',
         '''    if !DELTA_MESH_WITNESS {return;}
    let native_incoming_count=atomicLoad(&incoming.size);
    if !native_bounds_check(NATIVE_BOUNDS_INCOMING, native_incoming_count<=arrayLength(&incoming.ids)) {return;}
    if id.x>=native_incoming_count {return;}
    let i=incoming.ids[id.x];''', 1),
        ('''    if ray.shadow.w==1.0 || ray.medium.w!=0.0 || ray.state.w!=0u
        || receiver>=arrayLength(&triangles) || triangles[receiver].a.w!=f32(camera.optical_upper.w) {return;}''',
         '''    if ray.shadow.w==1.0 || ray.medium.w!=0.0 || ray.state.w!=0u || receiver>=GLASS_SIDE_BASE {return;}
    if !native_bounds_check(NATIVE_BOUNDS_SHADE_TRI, receiver<arrayLength(&triangles)) {return;}
    if triangles[receiver].a.w!=f32(camera.optical_upper.w) {return;}''', 1),
        ('    let lamp=studio.lights[0]; // the staged host admits exactly one punctual light',
         '''    if !native_bounds_check(NATIVE_BOUNDS_LIGHT_COUNT, camera.back.w==1.0) {return;}
    let lamp=studio.lights[0]; // the staged host admits exactly one punctual light''', 1),
        ('let i=incoming.ids[id.x];',
         '''let i=incoming.ids[id.x];
    if !native_bounds_check(NATIVE_BOUNDS_RAY, native_bounds_pixels(camera.dims.x,camera.dims.y,arrayLength(&rays))) {return;}
    if !native_bounds_check(NATIVE_BOUNDS_RAY, i<camera.dims.x*camera.dims.y) {return;}''', 4),
        ('    return triangles[index];',
         '''    if !native_bounds_check(NATIVE_BOUNDS_BVH_LEAF,index<arrayLength(&triangles)) {let z=vec4(0.0);return Triangle(z,z,z,z,z,z,z,z,z);}
    return triangles[index];''',1),
        ('        let e=studio.lights[i];',
         '''        if !native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX, i<n) {return LightChoice(16u,0.0);}
        let e=studio.lights[i];''', 1),
        ('        let p=studio.lights[dominant];',
         '''        if !native_bounds_check(NATIVE_BOUNDS_LIGHT_INDEX, dominant<n) {return LightChoice(16u,0.0);}
        let p=studio.lights[dominant];''', 1),
        ('        let t=triangles[ray.state.y];',
         '''        if !native_bounds_check(NATIVE_BOUNDS_SHADE_TRI, native_bounds_mesh_id(ray.state.y,arrayLength(&triangles),GLASS_SIDE_BASE)) {rays[i]=ray;return;}
        let t=triangles[ray.state.y];''', 1),
        ('            let p0=triangles[ray.state.y].a.xyz;',
         '''            if !native_bounds_check(NATIVE_BOUNDS_SHADE_TRI, native_bounds_mesh_id(ray.state.y,arrayLength(&triangles),GLASS_SIDE_BASE)) {rays[i]=ray;return;}
            let p0=triangles[ray.state.y].a.xyz;''', 1),
        ('    // PENUMBRA_DEFERRED_OPAQUE\n    let t=triangles[ray.state.y];',
         '''    // PENUMBRA_DEFERRED_OPAQUE
    if !native_bounds_check(NATIVE_BOUNDS_SHADE_TRI, native_bounds_mesh_id(ray.state.y,arrayLength(&triangles),GLASS_SIDE_BASE)) {rays[i]=ray;return;}
    let t=triangles[ray.state.y];''', 1),
        ('                    let best=precise_curved_parameter(triangles[result.index],',
         '''                    if !native_bounds_check(NATIVE_BOUNDS_BVH_LEAF,result.index<arrayLength(&triangles)) {return Hit(FAR,MISS,1u);}
                    let best=precise_curved_parameter(triangles[result.index],''', 1),
        ('    let slot = encoded - 1u;',
         '''    let slot = encoded - 1u;
    if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,native_bounds_optical_slot(slot,camera.optical_meta.x)) {return 50u;}''', 1),
        ('        if cross_index==100u || h.index>=arrayLength(&triangles) {return blocked;}',
         '''        // Tagged analytic hits are unsupported by straight mesh visibility.
        // They are not attempted triangle addresses and are not an OOB fault.
        if cross_index==100u || h.index>=GLASS_SIDE_BASE {return blocked;}
        if !native_bounds_check(NATIVE_BOUNDS_SHADOW_TRI, native_bounds_mesh_id(h.index,arrayLength(&triangles),GLASS_SIDE_BASE)) {return blocked;}''', 1),
        ('    if ray.state.z==0u {return;}\n    // Only opaque shade schedules a shadow ray.',
         '''    if ray.state.z==0u {return;}
    if !native_bounds_check(NATIVE_BOUNDS_SHADOW_TRI, native_bounds_mesh_id(ray.state.y,arrayLength(&triangles),GLASS_SIDE_BASE)) {return;}
    // Only opaque shade schedules a shadow ray.''', 1),
        ('let q=atomicAdd(&outgoing.size,1u);',
         'let q=native_bounds_reserve_outgoing();', 5),
        ('if q<arrayLength(&outgoing.ids){outgoing.ids[q]=i;} else {ray.state.w|=2u;}',
         'if q!=NATIVE_BOUNDS_QUEUE_REFUSED {outgoing.ids[q]=i;} else {ray.state.w|=2u;}', 5),
        ('    for (var slot=0u; slot<camera.optical_meta.x; slot++) {',
         '''    if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,camera.optical_meta.x<=50u) {return Hit(end,MISS,1u);}
    for (var slot=0u; slot<camera.optical_meta.x; slot++) {''', 1),
        ('    let exit=stop.distance;',
         '''    if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,native_bounds_optical_slot(slot,camera.optical_meta.x)) {return Hit(stop.distance,MISS,1u);}
    let exit=stop.distance;''', 1),
        ('    let miss=Hit(end,MISS,0u);',
         '''    if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,native_bounds_optical_slot(slot,camera.optical_meta.x)) {return Hit(end,MISS,1u);}
    let miss=Hit(end,MISS,0u);''', 1),
        ('        let p=camera.optical[slot].planes[far_side];',
         '''        if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_FACE,native_bounds_optical_face(far_side,true)) {return Hit(end,MISS,1u);}
        let p=camera.optical[slot].planes[far_side];''', 1),
        ('    if camera.optical[slot].hi.w>0.0 {return prism_boundary',
         '''    if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,native_bounds_optical_slot(slot,camera.optical_meta.x)) {return Hit(end,MISS,1u);}
    if camera.optical[slot].hi.w>0.0 {return prism_boundary''', 1),
        ('        optics=camera.optical[slot].optics;',
         '''        if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,native_bounds_optical_slot(slot,camera.optical_meta.x)) {rays[i]=ray;return;}
        if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_FACE,native_bounds_optical_face(glass_face,camera.optical[slot].hi.w>0.0)) {rays[i]=ray;return;}
        optics=camera.optical[slot].optics;''', 1),
        ('                for (var k=0u;k<camera.optical_meta.x;k++) {',
         '''                if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,camera.optical_meta.x<=50u) {rays[i]=ray;return;}
                for (var k=0u;k<camera.optical_meta.x;k++) {''', 1),
        ('        for(var slot=0u;slot<camera.optical_meta.x;slot++) {',
         '''        if !native_bounds_check(NATIVE_BOUNDS_OPTICAL_SLOT,camera.optical_meta.x<=50u) {return blocked;}
        for(var slot=0u;slot<camera.optical_meta.x;slot++) {''', 1),
        ('        count--; let node=nodes[stack[count]];',
         '''        count--;
        let node_slot=stack[count];
        if !native_bounds_check(NATIVE_BOUNDS_BVH_NODE, node_slot<arrayLength(&nodes)) {return Hit(FAR,MISS,1u);}
        let node=nodes[node_slot];''', 1),
        ('        if node.count>0u {',
         '''        if node.count>0u {
            if !native_bounds_check(NATIVE_BOUNDS_BVH_LEAF, native_bounds_span(node.start,node.count,arrayLength(&triangles))) {return Hit(FAR,MISS,1u);}''', 1),
        ('            stack[count]=node.start;stack[count+1u]=node.start+1u;count+=2u;',
         '''            if !native_bounds_check(NATIVE_BOUNDS_BVH_CHILD, native_bounds_span(node.start,2u,arrayLength(&nodes))) {return Hit(FAR,MISS,1u);}
            stack[count]=node.start;stack[count+1u]=node.start+1u;count+=2u;''', 1),
        ('    let i=id.x;if i>=camera.dims.x*camera.dims.y{return;}\n    let ray=rays[i];',
         '''    let i=id.x;
    let cap=min(arrayLength(&film),arrayLength(&rays));
    if !native_bounds_check(NATIVE_BOUNDS_ACCUMULATE, native_bounds_pixels(camera.dims.x,camera.dims.y,cap)) {return;}
    if i>=camera.dims.x*camera.dims.y{return;}
    let ray=rays[i];''', 1),
        ('        film[camera.dims.x*camera.dims.y+i]+=vec4<f32>(1.0,0.0,0.0,0.0);',
         '''        let pixel_count=camera.dims.x*camera.dims.y;
        if !native_bounds_check(NATIVE_BOUNDS_FILM_GUIDE, native_bounds_span(pixel_count,i+1u,arrayLength(&film))) {return;}
        film[pixel_count+i]+=vec4<f32>(1.0,0.0,0.0,0.0);''', 1),
    )
    for before, after, count in substitutions:
        if source.count(before)!=count:
            raise ValueError(f"native shader revision differs from audited source edge: {before!r}")
        source=source.replace(before,after)
    return source


def instrument_hdr(source):
    if len(re.findall(r"\bhdr_map\.entries\s*\[", source)) != 3:
        raise ValueError("unrecognized HDR table access")
    check = """    if !native_bounds_check(NATIVE_BOUNDS_HDR_GRID,native_bounds_hdr_grid(dims.x,dims.y,hdr_map.header.z,arrayLength(&hdr_map.entries))) {return REJECT;}"""
    edges = (
        ('    let x=min(u32(phi',
         check.replace("REJECT","vec3<f32>(0.0)") + "\n    let x=min(u32(phi"),
        ('    return hdr_map.entries[y*dims.x+x]',
         """    let index=y*dims.x+x;
    if !native_bounds_check(NATIVE_BOUNDS_HDR_ENTRY,index<hdr_map.header.z) {return vec3<f32>(0.0);}
    return hdr_map.entries[index]"""),
        ('    let count=hdr_map.header.z;',
         check.replace("REJECT","HdrDraw(vec3<f32>(0.0),vec3<f32>(0.0),0.0)") + "\n    let count=hdr_map.header.z;"),
        ('    let proposal=hdr_map.entries[first];',
         """    if !native_bounds_check(NATIVE_BOUNDS_HDR_ENTRY,first<count) {return HdrDraw(vec3<f32>(0.0),vec3<f32>(0.0),0.0);}
    let proposal=hdr_map.entries[first];
    if !native_bounds_check(NATIVE_BOUNDS_HDR_ENTRY,native_bounds_hdr_pair(first,proposal.alternate,count)) {
        return HdrDraw(vec3<f32>(0.0),vec3<f32>(0.0),0.0);
    }"""),
    )
    for before, after in edges:
        if source.count(before)!=1:
            raise ValueError("HDR source revision differs from audited edge")
        source=source.replace(before,after)
    if source.count("HDR_BINDING")!=1:
        raise ValueError("HDR binding marker drift")
    return source.replace("HDR_BINDING","8")


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shader_root",type=Path)
    parser.add_argument("output",type=Path)
    parser.add_argument("--hdr",action="store_true",help="instrument real HDR-only shader at binding 8")
    a=parser.parse_args()
    lane=Path(__file__).with_name("qualify_native_bounds.wgsl").read_text()
    source=instrument((a.shader_root/"wavefront.wgsl").read_text(),lane)
    includes=("closed_carrier_forward.wgsl","smooth_interface.wgsl",
              "rough_interface.wgsl")
    hdr=(a.shader_root/"hdr_stub.wgsl").read_text()
    if a.hdr:
        marker="const HDR_ENABLED: bool = false;"
        if source.count(marker)!=1:
            raise ValueError("HDR feature marker drift")
        source=source.replace(marker,"const HDR_ENABLED: bool = true;")
        hdr=instrument_hdr((a.shader_root/"hdr_environment.wgsl").read_text())
    legacy=(a.shader_root.parent/"path"/"aging.wgsl").read_text()
    shared, marker, _ = legacy.partition("fn aged_surface(")
    if not marker:
        raise ValueError("unavailable native shared aging declarations")
    with a.output.open("x") as out:
        out.write(source+"\n"+"\n".join((a.shader_root/k).read_text() for k in includes)+"\n"+hdr)
        out.write("\n"+shared+"\n"+(a.shader_root/"aging_wavefront.wgsl").read_text())


if __name__=="__main__":
    main()

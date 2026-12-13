const PBOUND:u32=0x48000000u;
const PREPLAY:u32=4u;
fn ppeak(t:XTri)->vec3<u32> {
    return max(max(t.a & vec3<u32>(0x7fffffffu),t.b & vec3<u32>(0x7fffffffu)),t.c & vec3<u32>(0x7fffffffu));
}
fn pmax3(v:vec3<u32>)->u32 {return max(v.x,max(v.y,v.z));}
fn pspace_peak(q:XQuery)->u32 {
    return pmax3(max(max(ppeak(q.first),ppeak(q.second)),q.hi & vec3<u32>(0x7fffffffu)));
}
fn pxyz_peak(q:XQuery)->u32 {return max(pspace_peak(q),pmax3(q.lo & vec3<u32>(0x7fffffffu)));}
fn pd_peak(q:XQuery)->u32 {return pmax3(q.direction & vec3<u32>(0x7fffffffu));}
fn bounded_order(q:XQuery)->u32 {
    if max(pxyz_peak(q),pd_peak(q))>PBOUND {return PREPLAY;}
    return interval_event_order(q);
}

// Diagnostic authority check only. The caller must already have proved the
// global first event and its side independently. Matching these fields alone
// cannot mint a valid token from a reported native hit.
struct TransportSourceWitness {
    geometry_epoch:u32,
    primitive:u32,
    owner:u32,
    medium_after:u32,
    // +1 points out of the source face; -1 points in. Zero is indeterminate.
    outgoing_side:i32,
}

fn transport_probe_owns_source(w:TransportSourceWitness, epoch:u32,
                               previous:u32, owner:u32, medium:u32, side:i32)->bool {
    return epoch!=0u && w.geometry_epoch==epoch &&
        previous!=0xffffffffu && w.primitive==previous &&
        owner!=0u && w.owner==owner && w.medium_after==medium &&
        (side==1 || side==-1) && w.outgoing_side==side;
}

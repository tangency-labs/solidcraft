//! A fillet or chamfer whose saved names are the arcs an older build kept a round edge in finds
//! the whole edge again when the arcs are all of it, however many there were. With an arc
//! missing it still asks for its edge again. No stored fields change. The last release warns
//! about the newer format, opens what it can read and preserves the rest when saving.

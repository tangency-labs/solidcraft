//! A sketch offset of a chain (`offsets` in a sketch) can list more `outputs` than `sources`
//! (#8107). The first outputs are the copies of the sources, in their order, as before; each one
//! after them is a round: an arc of the offset distance about the point where two sources touch,
//! joining their copies where they move apart and no longer meet (the ends of a dog bone offset
//! inside it). A design without rounds saves one output per source, as before, so no step is
//! needed. The last release warns about the newer format number and refuses to rebuild such an
//! offset ("damaged offset chain").

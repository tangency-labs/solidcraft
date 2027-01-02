//! A saved cable route can carry several wires and a covering (#42348), each omitted when it has
//! none: `wires: [{id, gauge, insulation, color, od_mm, shielded}]`, `lay: {kind, pitch_mm}` for
//! how they run (`parallel`, `twisted` or `braided`; omitted: parallel) and `sheath: {kind,
//! wall_mm, color, bare_ends_mm, windows_mm, cuff_mm}` for what covers them, or the one cable of
//! `od` where there are no wires. With `wires`, the route's `od` is kept but not read: the wires
//! say how thick it is. A Cable feature along such a route makes a body for each wire, sleeve and
//! cuff. Older designs have none of these and behave as before; nothing is rewritten. The last
//! release warns about the newer format number, opens what it can read and keeps what it cannot
//! read (`crates/doc/src/newer_file.rs`).

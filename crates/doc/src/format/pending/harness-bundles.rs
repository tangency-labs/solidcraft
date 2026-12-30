//! A design can save a wire-harness netlist and multi-conductor bundle attributes on its saved
//! cable routes (#32652): `route_netlist` on `Document` (connectors, cables, pin-to-pin
//! connections, direct mates and metadata, omitted while empty), and optional `wires`, `lay`,
//! `sheath`, `is_dynamic`, `min_bend_factor` and `curve` fields on each `CableRoute` (all omitted
//! when empty/default so single-tube and ribbon routes save as before). Older designs have none
//! of these and behave as before; nothing is rewritten. The last release warns about the newer
//! format number, opens what it can read and keeps what it cannot read (`crates/doc/src/newer_file.rs`).

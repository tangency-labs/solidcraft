//! A V bit saves its included angle and tip diameter, and a manufacture setup may hold a v-carve
//! operation (`type: "v_carve"` with `depth_limit` and the optional `step`, plus the phase 2-3
//! `clearance_*`, `inlay` and `gap` fields stored at their defaults). An older design has neither
//! and needs no transformation: its tools stay non-V and its setups have no v-carve operation. The
//! last release warns about the newer format number, opens what it can read and keeps the rest.

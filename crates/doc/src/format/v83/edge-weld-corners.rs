//! Save whether an edge weld's cap wraps round its path's corners: `wrap_corners` in the weld's
//! settings (T344). Without it (and in older designs) the cap follows the material, coming to a
//! mitre at a square corner so the plates' corner is covered; older designs' tab slot caps showed
//! their corners wrapped round. The last release refuses a weld with `wrap_corners` as an unknown
//! setting; it warns about the newer format and keeps the weld data it cannot read when saving.

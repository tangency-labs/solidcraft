//! Joint Plate (#21885): saves a joint plate's sharp-corner cut-back (`sharp_corner_angle`, the
//! angle under which a corner is cut back, and `sharp_corner_cutback`, how far; left out at `0 deg`
//! and `0 mm`, none) and the member holes' own diameter (`member_hole_diameter`, left out when it
//! matches the plate's `hole_diameter`). The lengths and the angle are expressions, as the plate's
//! other sizes are. Older plates have neither: no corner is cut back and the member holes match
//! the plate's; no step.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.

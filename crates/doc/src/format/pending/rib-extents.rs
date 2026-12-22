//! A Rib or Web can save an optional `extent` with a growth offset, a target plane or
//! attached planar face, clearance and an independent second depth or target (#36667).
//! Without it, earlier walls still start at the sketch and use their original depth or next
//! face and symmetry. The last release warns about the newer format number and opens what
//! it can read, keeping the rest. It builds these walls without the new extent settings.

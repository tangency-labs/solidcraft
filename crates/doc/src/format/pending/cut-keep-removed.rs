//! Save a cut's choice to keep the material it removes: `keep_removed: true` on an Extrude,
//! Revolve, Sweep or Loft that cuts, which then also makes a new body of the material it takes
//! from each body (#29393). It is saved only when set, so older designs, which never have it,
//! cut as before. The last release warns about the newer format number, opens the design with the
//! cut alone, without the kept bodies, and keeps the field it cannot read.

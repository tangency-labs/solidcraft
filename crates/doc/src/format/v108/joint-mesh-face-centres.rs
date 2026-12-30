//! A joint origin at a flat face's centre may save `mesh_centre: true`: where the face has a curved
//! edge its centre is read from the face's mesh, as 0.69.0 and older read it, and not from the exact
//! face, as 0.70.0 and later do (#39653). A design from before 0.70.0 gets it on every such origin of
//! its joints, named origins, cams and motion traces as it is read (`keep_mesh_centres` in
//! `format.rs`; no step is needed), so no joined part moves. An origin picked anew has no mark and the
//! exact centre; one copied from an origin with the mark, or given by its name, keeps the mark and
//! stands where that one does. The references of an Align or a Combine feature get none: they have
//! been exact since #34711, which rebuilds the saved ones. Designs 0.70.0 and later saved have the
//! exact centres already and get no mark. The last release opens a design with a mark with a warning
//! about the newer format, puts the origin at the exact centre, as it does in every older design, and
//! keeps the mark.

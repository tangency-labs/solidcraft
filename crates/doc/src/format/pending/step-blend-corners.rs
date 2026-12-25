//! Fillet and Chamfer save whether a sharp edge on an imported STEP face was convex
//! when picked. If its direction changes in the STEP file they also keep its original
//! direction for a warning. Older designs keep their blends on open and learn the turn
//! from the old body on Update Links. The last release warns about the newer format,
//! opens what it can read and keeps the rest.

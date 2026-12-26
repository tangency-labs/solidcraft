//! 3D sketch curves and points (`Wire`) add `construction` (#32690): reference geometry that
//! constraints use, and that features gathering a sketch's 3D curves by themselves leave out. It
//! is saved only when set; in an older design every 3D curve is a normal one, as before, so there
//! is no migration step.
//!
//! The last release opens a design that has it with the newer-file warning (`newer_file`), and
//! takes such curves as normal ones.

//! A `SurfaceMatch` (Match Surface) can save a `curve` in place of `target` and `edges`: a
//! `sketch` and its `curves`, planar or 3D, that the rebuilt boundary runs along, optionally with
//! a `direction` or a `surface` (a body's name, and `surface_face`, a point on one of its faces,
//! where one was picked) the face leaves them tangent to (#34058). Its
//! `order` is then `g0`, or `g1` with one of the two. `target` and `edges` are saved only for a
//! match to a body's edges, as before.
//!
//! An older design is not rewritten: its matches have a `target` and no `curve`. The last release
//! opens a design with a match to a curve with a warning about the newer format, and keeps the
//! feature it cannot read.

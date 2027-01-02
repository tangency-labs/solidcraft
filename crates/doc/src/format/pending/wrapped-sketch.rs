//! A sketch can hold a `wrapped_on_face` link (`LinkSource::WrappedOnFace`, made by
//! `sketch.wrap_to_face`): the flat curves of `sketch` (`curves`, or all when it lists none)
//! wrapped at their true size round the face of `body` (a cylinder, a cone, or a spline that unrolls) that the link's
//! `face_name` names (`at`: where it was picked), laid as `place` says (`anchor`, a vertex, an edge or a
//! sketch point, found by the link's `vertex_name` or `edge_name`; `from`; `angle` in degrees; `flip`;
//! and `sense`, the way `up`, the `side` and whether the face looks `inward`, chosen once), and which curves each 3D curve came from
//! (`made`) and which way it runs along them (`runs`). Older designs have no such link, so nothing in them is rewritten. The last release
//! opens a design that has one with a warning about the newer format, but does not read the sketch that
//! holds the link: that whole sketch is left out, features built on it fail there, and saving gives it back
//! unchanged (`crates/doc/src/newer_file.rs`).

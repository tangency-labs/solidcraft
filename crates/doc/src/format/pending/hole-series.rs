//! A design can hold a `hole_series` feature (#23888): the same axes drilled once into each of
//! several bodies, as the `source` (`sketch_points`: the points of a sketch, as a hole at sketch
//! points keeps them; or `cylinder_faces`: the round holes picked, each a point on its wall with
//! the body it lies on, and `flip`) and the `stages`, in drilling order, each the body it drills
//! and the options of a hole (`diameter`, `depth`, `hole`, `thread`, `auto_thread_diameter`,
//! `thread_depth`, `hand`, `thread_class`, `modeled`, `ease_out`). A stage measures its depths
//! from where an axis enters its own body, and cuts that body alone. Older designs have no such
//! feature, so nothing in them is rewritten. The last release opens a design that has one with a
//! warning about the newer format, keeps the feature as raw data it cannot read, and saves it
//! back as it was (`crates/doc/src/newer_file.rs`).

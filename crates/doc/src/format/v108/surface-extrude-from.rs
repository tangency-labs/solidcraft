//! A surface extrude (`SurfaceExtrude`) builds From Object: `extent.from` (and `from_ref` for a
//! plane or construction point), saved as a solid extrude's are, starts its walls there instead
//! of on the sketch plane. Older designs have neither and read unchanged. The last release opens
//! a design that has one with a warning about the newer format, reports the surface extrude from
//! an object as not supported yet, and keeps the fields, writing them back when the design is
//! saved. No rewrite step.

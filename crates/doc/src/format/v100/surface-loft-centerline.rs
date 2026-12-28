//! A surface loft (`SurfaceLoft`) takes a `centerline` (#7754): one `{sketch, curves}` chain of
//! lines, arcs and splines, as a solid loft's `centerline` is saved. Its walls follow it between the
//! sections, as the solid loft along it without its two ends. It defaults to none and is left
//! out then, so older designs read unchanged. The last release opens a design that has one with
//! a warning about the newer format, lofts straight from section to section, and keeps the field
//! it cannot read, writing it back when the design is saved. No rewrite step.

//! A `parting_draft` feature (#12626) drafts every wall of a body away from a parting plane, on
//! both sides. It saves `plane` (a plane reference), `angle` (an angle expression) and `normal`
//! (the plane's normal when it was made, which names the two sides), and, each absent when it
//! has its default, `method` (`enlarge`, the default, or `shrink`), `split` (false: the sides are
//! joined; with it, the feature's `body_names` name the two sides' bodies), `body` and `exclude`
//! (face picks the draft leaves exactly as drawn: Keep undrafted; none by default). Older designs have
//! no such feature, so nothing in them is rewritten. The last release does not know the feature:
//! it opens a design that has it with a warning about the newer format, keeps the feature's place
//! on the timeline with an error saying a newer SolidCraft is needed to build it, builds the rest
//! and keeps the feature as it came when saving.

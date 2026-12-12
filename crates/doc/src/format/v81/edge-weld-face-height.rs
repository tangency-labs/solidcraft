//! Save an edge weld's face size: `h` in the weld's sizes, the convex cap's height or the concave
//! face's depth (T344). Older designs have none: a convex cap opens at a quarter of the stack's
//! width, as before, and a concave face dips 1 mm. The last release refuses an edge weld with `h`
//! as an unknown size key; it warns about the newer format and keeps the weld data it cannot read
//! when saving.

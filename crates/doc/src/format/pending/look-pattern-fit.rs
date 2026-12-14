//! A look's `pattern` saves `fit` when it is laid on each body by the body's box (`"longest"`:
//! along the box's longest side, about its middle) and `origin_mm` when its origin is shifted
//! along its own axes. Older designs omit both and keep their patterns in each body's own
//! frame, as they were drawn. The last release opens a design that has them with a warning and
//! keeps the fields it cannot read.

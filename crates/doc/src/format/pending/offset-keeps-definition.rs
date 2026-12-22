//! A Surface Offset can keep each spline face's offset as its definition (`keeps_definition:
//! true`, #32919): the face it came from, the distance and the bound of the net that stands for
//! it. New offsets save it. Older designs need no rewrite: an offset without the field builds the
//! net fitted to the offset that it always built, since an Edit Face or a Rebuild Surface saved
//! after it counts on that net's points; redefining the offset keeps it so. The last release warns
//! about the newer format number and builds the fitted net for such an offset too; it doesn't know
//! the field, so it keeps it as data it doesn't know and puts it back on save.

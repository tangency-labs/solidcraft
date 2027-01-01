//! A kept measurement can be the area where a plane cuts a body (`"value": "cut_area"`, #45318). It
//! saves the plane beside its items, in `cut`: the `plane` in the coordinates of the component of
//! the body, or of what it follows (`support`, saved as a section's), and the `offset` it is moved
//! by, a length or an expression. The area is never saved. Older designs have none and are written
//! as before. The last release opens a design with one with a newer-format warning and keeps the
//! measurement when saving, but doesn't measure it: a feature that uses it fails there with
//! "unknown parameter", and the body stays as saved.

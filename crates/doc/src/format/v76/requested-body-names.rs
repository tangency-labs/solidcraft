//! Features may save optional `requested_body_names`, indexed like `body_names`: a nonempty
//! slot records an explicit user body-name request at creation, redefine, edit or rename.
//! Pins never write requests. Proven configuration alternatives can restore a request
//! when its built name differs; restoring it retains the request. Clearing a name clears it.
//! Older designs default to an empty list, so no prior name is inferred from spelling.
//! Older readers ignore the optional field. The last release warns about the newer format,
//! opens what it understands and preserves the unread field when saving.

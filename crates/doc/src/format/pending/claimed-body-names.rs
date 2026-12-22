//! A step that asks for a body name a pattern's copy held, while a count or a skip had left that
//! copy out, records a claim in `claimed_body_names` (indexed like `body_names`). Where the copy
//! is back, the step keeps the name and the copy is numbered. A design without the field has no
//! claims: the first body to hold a name keeps it, as before. The last release warns about the
//! newer format number, opens what it understands and keeps the field it did not read when the
//! design is saved.

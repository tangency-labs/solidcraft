//! A drawing saves its whole drafting profile, not a library id (W09h, #4896). An older drawing
//! without `profile` gets the frozen iso_decimal_point v1 metadata; existing rendering is unchanged.
//! Loading never upgrades a saved copy from the library. The last release warns about the newer
//! drawing format and keeps the unread field when saving. An unread future profile is kept opaque;
//! its read/set access is refused instead of discarding fields or reporting a placeholder as saved.

//! A butt weld's groove may be saved as `uu` (double-U) or `jj` (double-J): plates prepared from
//! both faces (ISO 9692-1:2004 Table 2 refs. 2.7 and 2.11), as `x` and `k` are for double-V and
//! double-bevel. Older designs never have them: a double-U or double-J joint was saved as `x` or
//! `k`, and opens as it did. The last release does not know the two values: it warns about the
//! newer format and preserves the weld data it cannot read when saving.

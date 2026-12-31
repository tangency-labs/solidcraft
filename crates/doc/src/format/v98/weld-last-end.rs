//! Save a weld's last end shape when it differs from its start's: `last_end` (square, tapered
//! or rounded); `ends` keeps the start's. A weld with the same shape at both ends saves no
//! `last_end`, and older designs have none: both ends take `ends`, as before. The last release
//! warns about the newer format and preserves the weld data it cannot read when saving.

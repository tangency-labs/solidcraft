//! A pipe saves its `section` when it is a square or a triangle; `diameter` is then the length of its
//! sides, and its walls are named `side:1`, `side:2`… A round pipe saves what it always did, and
//! older designs, which have no section, stay round.
//! The last release warns and keeps the field on save, but builds a round pipe.

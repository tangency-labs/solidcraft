//! A `move` feature can carry `between`: the two points a Point to Point move was picked on, `from`
//! and `to`, each saved as a construction's reference is. The move finds them again on each rebuild
//! and goes from one to the other, so a copy put end to end with a part stays there when the part
//! gets longer or shorter (#45135). `translate` is still saved, and is used when a point can no
//! longer be found. Older designs have no `between`, so nothing in them is rewritten and their
//! moves keep their distance. The last release opens a design that has the field with a warning
//! about the newer format, goes by `translate`, and keeps the field it cannot read when the design
//! is saved.

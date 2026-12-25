//! A Cable feature (`cable_body`) may save a `corner_radius`: the bend radius at which its body
//! rounds the corners its route, a route without lengths, turns at and does not round itself.
//! Older designs have no such field, and their Cable features refuse a sharp corner as before.
//! Older releases warn about this newer format and preserve unknown data when saving.

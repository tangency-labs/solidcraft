//! A Transform Face feature can carry `additional_faces`: the picks of further faces of its body that
//! move with `face` as one piece (#29371). Older designs have no such key and move the one face as before.
//! The last release opens a design that has it with a warning about the newer format and moves `face`
//! alone; it keeps the key, which it doesn't read, when it saves.

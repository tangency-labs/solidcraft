//! A Rib or Web can carry `growth`, a unitless vector or the reference to a line or axis
//! that the wall follows (#36670). In plane and Normal omit it and keep their original
//! behaviour. Older releases warn about the newer format and preserve the unknown field
//! on save, but cannot rebuild an inclined wall along that direction.

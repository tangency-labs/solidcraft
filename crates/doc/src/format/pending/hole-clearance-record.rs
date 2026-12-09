//! A Hole made as a clearance hole for a bolt saves what it was sized from (#17948): `clearance`,
//! an object with the bolt `size` (`M4`), the ISO 273 `fit` (`close`, `normal` or `loose`) and,
//! when its counterbore or countersink was sized to a screw head, that `head` (`ISO 4762`). It is
//! a record only: the hole is drilled from its `diameter` and `hole` as before, and a rebuild never
//! changes them from it. Edit Hole reads it to reopen the hole as a clearance hole with its head,
//! so a new bolt size sizes the hole and its recess again. An older design has none, and its
//! holes open and rebuild exactly as before. The last release warns about the newer format, opens
//! the design and drills its holes as saved; it does not know the field.

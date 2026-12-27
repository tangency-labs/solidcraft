//! A Loft or Surface Loft may close back onto its first section (#34056): `closed: true` on the
//! feature, saved only when set. The loft is then periodic across its sections, smooth through
//! every one and the first again, with no ends (a solid loft through closed sections is a ring).
//! Where its walls would run through each other it is smooth to the tangent only, with a warning.
//! Designs saved before it have no `closed` and stay open, as they were built. The last release
//! opens a design with a closed loft with a warning about the newer format, keeps the field it
//! cannot read, and builds that loft open.

//! Save the colour of a weld's beads (W68): `bead_colour` on a weld's settings, three sRGB bytes.
//! A weld in the usual colour saves none, and older designs have none: their beads keep it. The
//! last release warns about the newer format number, opens what it can read and keeps the rest.

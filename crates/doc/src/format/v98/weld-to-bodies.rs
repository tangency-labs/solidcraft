//! Save which base features hold the beads of a weld converted to bodies: `weld_bodies` on the
//! design, each entry a weld's id (`weld`) and the feature's (`feature`). It is left out when empty,
//! and older designs have none: every weld draws its own beads, as before. The bodies themselves are
//! ordinary Import features. The last release warns about the newer format, opens those bodies and
//! draws the welds' beads over them; it keeps the entries it cannot read when saving.

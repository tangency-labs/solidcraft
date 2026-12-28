//! Save the parts a converted weld's beads touched (#24180, W78): `touched` on each entry of
//! `weld_bodies`, a list of body names, left out when empty. Older designs have none: such a weld
//! ties the parts its picks name and its bodies. The last release warns about the newer format; it
//! keeps the entries it cannot read when saving.

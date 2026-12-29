//! A Thicken saves `closed_outside`: a positive thickness on a closed sheet that tells its inside from its
//! outside grows outward, whichever way the sheet's faces look (scx PF11450, behaviour decision 249). Every
//! Thicken made now has it. An older design has none, and its steps keep the side they had: the way the
//! faces look, which is inward after Reverse Normal on the whole sheet. An edit keeps the rule the step
//! has. On an open sheet the two are the same. The last release warns about the newer format number, opens
//! what it can read and keeps the rest: it ignores `closed_outside` and grows the way the faces look.

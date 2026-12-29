//! A Thicken saves `closed_outside`: a positive thickness on a closed sheet that tells its inside from its
//! outside grows outward, whichever way the sheet's faces look (scx PF11450, behaviour decision 249). A
//! Thicken made now has it where every closed sheet it thickens tells them apart. One without it keeps the
//! side it has: the way the faces look, which on such a sheet is inward after Reverse Normal on all of it. An
//! edit keeps the rule the step has. The last release warns about the newer format number, opens what it can
//! read and keeps the rest: it ignores `closed_outside` and grows the way the faces look.

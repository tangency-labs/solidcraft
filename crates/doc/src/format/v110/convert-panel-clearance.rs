//! A Convert to Sheet Metal feature (`SheetConvert`, `SheetSurfaceConvert`) saves
//! `panel_clearance` when a bend beside a rip that runs away from it ends as near the corner as
//! keeps the rule's gap off the panels past the rip, instead of clear of the rip's whole plane,
//! and its sheet keeps the same. Every new conversion saves it; an edit of an older one keeps it
//! off. Absent, bends end as designs before this change were built, so an older design has no key
//! and needs no rewrite. The last release warns about the newer format number, opens what it can
//! read and keeps the rest: it ignores the key and ends such a bend clear of the rip's plane.

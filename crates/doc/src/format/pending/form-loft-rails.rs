//! The `loft` generator of a Form's `pipe` record can save `rails` beside its `sections` (Form
//! Loft rails): up to 8 open runs of curves that touch every section and that the cage follows
//! between the sections, each saved as a section is (`kind`: `sketch` with its curves or `edges`
//! with the named edges of a body). The rails are references like the sections: they are
//! tracked, followed and renamed on paste the same way. A loft without rails saves no `rails`,
//! so a design without them is written as before and needs no step. A release whose loft does
//! not know rails opens a design that has them with a warning that a newer SolidCraft saved it:
//! its pipe reader refuses the unknown `rails`, so that Form feature keeps its place on the
//! timeline as a placeholder that reports an error when evaluated, and saving writes it back
//! unchanged.

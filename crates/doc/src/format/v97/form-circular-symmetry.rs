//! A Form's symmetry can carry `circular`: `point`, `direction` and `sectors` of a circular
//! symmetry that Make Circular sets up, in place of a mirror. The Form repeats `sectors` times
//! about the axis through `point` along the unit `direction` (both in the Form's local frame,
//! `point` the axis point nearest the local origin); each control's partner is then the control
//! one sector further around, and a control on the axis is its own partner. `axis` names the
//! direction's largest component and `origin` is zero. It is saved only for circular symmetry;
//! a mirror is saved as before, and an older design has none. The last release opens a
//! design with circular symmetry with a warning that a newer SolidCraft saved it: its symmetry
//! reader refuses the unknown key, so that Form feature keeps its place on the timeline as a
//! placeholder that reports an error when evaluated, and saving writes it back unchanged.

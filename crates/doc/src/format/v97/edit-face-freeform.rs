//! `FeatureKind::EditFace` saves `"freeform": true` when Convert to freeform was picked: the face,
//! an analytic one (plane, cylinder, cone, sphere, torus), is edited on its exact NURBS form,
//! which the edited face keeps. Without it (an Edit Face of a spline face, and every Edit Face
//! saved before) a face that is analytic when the design is evaluated is refused, never converted.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.

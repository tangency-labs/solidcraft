//! A stock face's surface (a plane, a cylinder, or a ball's, a cone's or a ring's, with the side its
//! material is on) and the
//! curve a section plane cuts on it: a straight line, or on a cylinder a piece of an ellipse
//! read by its angle about the axis. No kernel call is made here. The bead's face on a ball, a cone or a
//! ring is not the surface itself (the sewing takes no ball or ring) but rows ruled between curves on it,
//! none deeper under it than [`crate::slack`].

pub(crate) use cad_geom::stock_surf::{Cut, Surf};

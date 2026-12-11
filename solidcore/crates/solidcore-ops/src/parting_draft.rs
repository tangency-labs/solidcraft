//! How a draft away from a parting plane treats each face of a body, one side at a time
//! (SolidCraft's Parting Draft): the kernel's [`solidcore::query::parting_draft`], with the
//! body's faces numbered as its record numbers them and points and directions given as arrays.
//! Nothing is measured here: the values are handed to the kernel and its answer handed back.

use std::collections::BTreeSet;

use solidcore::query::parting_draft::{self as pd, done_on_side, refused_on_side, Face};
pub use solidcore::query::parting_draft::{Done, Pull, Role, Why};
use solidcore::Vec3;

use crate::body::Body;
use crate::order::{self, Order};
use crate::session::with_body;
use crate::Result;

/// A face's surface as the record holds it: points, and unit directions, as `[x, y, z]`. A
/// plane's normal is the face's outward one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    /// A plane through `point` with outward unit normal `normal`.
    Plane {
        /// Its outward unit normal.
        normal: [f64; 3],
        /// A point on it.
        point: [f64; 3],
    },
    /// A cylinder of radius `radius` round the axis through `origin` along the unit `axis`.
    Cylinder {
        /// A point on its axis.
        origin: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// Its radius.
        radius: f64,
    },
    /// A cone with its apex at `apex`, round the unit `axis`.
    Cone {
        /// Its apex.
        apex: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
    },
    /// A sphere round `center`.
    Sphere {
        /// Its centre.
        center: [f64; 3],
    },
    /// A torus round the axis through `center` along the unit `axis`.
    Torus {
        /// Its centre.
        center: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// The radius of its centre circle.
        major: f64,
        /// The radius of its tube.
        minor: f64,
    },
    /// Any other surface (a B-spline, a blend).
    Other,
}

/// The parting plane: through `origin`, square to the unit `normal`; a round's axis within
/// `on_plane` (mm) of it lies in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parting {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// Its unit normal.
    pub normal: [f64; 3],
    /// How close (mm) a round's axis must come to the plane to have natural draft.
    pub on_plane: f64,
}

fn kernel_surface(s: &Surface) -> pd::Surface {
    let v = Vec3::from_array;
    match *s {
        Surface::Plane { normal, point } => pd::Surface::Plane {
            normal: v(normal),
            point: v(point),
        },
        Surface::Cylinder {
            origin,
            axis,
            radius,
        } => pd::Surface::Cylinder {
            origin: v(origin),
            axis: v(axis),
            radius,
        },
        Surface::Cone { apex, axis } => pd::Surface::Cone {
            apex: v(apex),
            axis: v(axis),
        },
        Surface::Sphere { center } => pd::Surface::Sphere { center: v(center) },
        Surface::Torus {
            center,
            axis,
            major,
            minor,
        } => pd::Surface::Torus {
            center: v(center),
            axis: v(axis),
            major,
            minor,
        },
        Surface::Other => pd::Surface::Other,
    }
}

fn kernel_parting(p: &Parting) -> pd::Parting {
    pd::Parting {
        origin: Vec3::from_array(p.origin),
        normal: Vec3::from_array(p.normal),
        on_plane: p.on_plane,
    }
}

/// What a draft away from `parting` does with a face of surface `surface`, from the surface
/// alone (the kernel's [`pd::role`]).
#[must_use]
pub fn role(surface: &Surface, parting: &Parting) -> Role {
    pd::role(&kernel_surface(surface), &kernel_parting(parting))
}

/// How many of `surfaces` are planes lying in `parting` (the kernel's [`pd::faces_in`]).
#[must_use]
pub fn faces_in(surfaces: &[Surface], parting: &Parting) -> usize {
    let s: Vec<pd::Surface> = surfaces.iter().map(kernel_surface).collect();
    pd::faces_in(&s, &kernel_parting(parting))
}

/// Whether `surfaces[k]` is shaped as a full-round end (the kernel's
/// [`pd::full_round_shape`]).
#[must_use]
pub fn full_round_shape(surfaces: &[Surface], k: usize) -> bool {
    let s: Vec<pd::Surface> = surfaces.iter().map(kernel_surface).collect();
    pd::full_round_shape(&s, k)
}

/// Whether directions `a` and `b` point to the same side (the kernel's [`pd::same_side`]).
#[must_use]
pub fn same_side(a: [f64; 3], b: [f64; 3]) -> bool {
    pd::same_side(Vec3::from_array(a), Vec3::from_array(b))
}

/// What a draft away from the parting plane does with each face of one side of a body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartingSide {
    /// The faces that can't be drafted, by record index, with why; empty when every face can.
    pub refused: Vec<(usize, Why)>,
    /// What is done with each face, in record order; empty when a face is refused.
    pub done: Vec<Done>,
}

impl crate::session::Answer for PartingSide {}

impl Body {
    /// How a draft away from the parting plane `parting` treats each face of this body, one
    /// side of the plane (`pull`): the faces that can't be drafted, with why, and when there are
    /// none, what is done with each (the kernel's
    /// [`refused_on_side`](solidcore::query::parting_draft::refused_on_side) and
    /// [`done_on_side`](solidcore::query::parting_draft::done_on_side)). `surfaces` gives each
    /// record face's surface, in record order; `kept` the record faces kept exactly as drawn.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for more surfaces than the body has faces, an angle or size
    /// that is not finite, or a side other than +1 or −1; those of the kernel's proved
    /// normal-angle interval and the session.
    pub fn parting_draft_side(
        &self,
        order: &Order,
        surfaces: &[Surface],
        parting: &Parting,
        pull: &Pull,
        kept: &[usize],
    ) -> Result<PartingSide> {
        if !(pull.angle.is_finite()
            && pull.size.is_finite()
            && (pull.side == 1.0 || pull.side == -1.0))
        {
            return Err(crate::Error::Argument);
        }
        let faces = surfaces
            .iter()
            .enumerate()
            .map(|(i, surface)| {
                order::face(order, i).map(|face| Face {
                    face,
                    surface: kernel_surface(surface),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let parting = kernel_parting(parting);
        let kept: BTreeSet<usize> = kept.iter().copied().collect();
        with_body("parting_draft_side", self, |k, b| {
            let refused = refused_on_side(k, b, &faces, &parting, pull, &kept)?;
            let done = if refused.is_empty() {
                done_on_side(k, b, &faces, &parting, pull, &kept)?
            } else {
                Vec::new()
            };
            Ok(PartingSide { refused, done })
        })
    }
}

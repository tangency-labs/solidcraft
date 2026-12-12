//! Facts about each face of a body against a pull direction and the plane square to it that
//! the pull starts from (a parting plane): the kernel's [`solidcore::query::pull_side`], with the
//! body's faces numbered as its record numbers them, surfaces as [`Analytic`] and points and
//! directions as arrays. Nothing is measured here: the values are handed to the kernel and its
//! answer handed back.

use solidcore::query::pull_side::{self as ps, Face};
pub use solidcore::query::pull_side::{Catch, FaceFacts, Lie, Shape, Tangent};
use solidcore::Vec3;

use crate::body::Body;
use crate::face_surface::Analytic;
use crate::order::{self, Order};
use crate::session::{with_body, Answer};
use crate::Result;

/// The pull and the plane it starts from: along `direction`, from the plane through `origin`
/// square to it. A round's axis within `on_plane` (mm) of the plane lies in it; `size` is the
/// body's size (its box's diagonal), for distances just under a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// The pull's direction, the plane's normal; it need not be unit.
    pub direction: [f64; 3],
    /// How close (mm) a round's axis must come to the plane to lie in it.
    pub on_plane: f64,
    /// The body's size: its box's diagonal.
    pub size: f64,
}

impl Pull {
    fn kernel(&self) -> ps::Pull {
        ps::Pull {
            origin: Vec3::from_array(self.origin),
            direction: Vec3::from_array(self.direction),
            on_plane: self.on_plane,
            size: self.size,
        }
    }
}

fn kernel_surfaces(
    surfaces: &[Option<Analytic>],
) -> Vec<Option<solidcore::query::same_surface::Analytic>> {
    surfaces.iter().map(|s| s.map(Analytic::kernel)).collect()
}

/// How `surface` lies against `pull`, from the surface alone (the kernel's [`ps::lie`]).
#[must_use]
pub fn lie(surface: Option<Analytic>, pull: &Pull) -> Lie {
    ps::lie(surface.map(Analytic::kernel).as_ref(), &pull.kernel())
}

/// How many of `surfaces` are planes lying in the plane `pull` starts from (the kernel's
/// [`ps::faces_on_plane`]); `None` for a pull with no direction.
#[must_use]
pub fn faces_on_plane(surfaces: &[Option<Analytic>], pull: &Pull) -> Option<usize> {
    ps::faces_on_plane(&kernel_surfaces(surfaces), &pull.kernel())
}

/// Whether `surfaces[k]` is a full-round end (the kernel's [`ps::full_round`]).
#[must_use]
pub fn full_round(surfaces: &[Option<Analytic>], k: usize) -> bool {
    ps::full_round(&kernel_surfaces(surfaces), k)
}

/// The facts about each face of a body, in record order ([`FaceFacts`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PullSide {
    /// Each face's facts, in record order.
    pub faces: Vec<FaceFacts>,
}

impl Answer for PullSide {}

impl Body {
    /// The facts about each face of this body against `pull` (the kernel's
    /// [`faces_on_side`](solidcore::query::pull_side::faces_on_side)). `surfaces` gives each
    /// record face's analytic surface, in record order, `None` for any other.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for more surfaces than the body has faces; the kernel's
    /// refusal of a pull with no direction or a number that is not finite; those of the
    /// kernel's proved normal-angle interval and the session.
    pub fn pull_side(
        &self,
        order: &Order,
        surfaces: &[Option<Analytic>],
        pull: &Pull,
    ) -> Result<PullSide> {
        let faces = surfaces
            .iter()
            .enumerate()
            .map(|(i, surface)| {
                order::face(order, i).map(|face| Face {
                    face,
                    surface: surface.map(Analytic::kernel),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let pull = pull.kernel();
        with_body("pull_side", self, |k, b| {
            Ok(PullSide {
                faces: ps::faces_on_side(k, b, &faces, &pull)?,
            })
        })
    }
}

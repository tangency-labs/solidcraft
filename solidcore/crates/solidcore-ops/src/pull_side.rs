//! Facts about each face of a body against a pull direction and the plane square to it that
//! the pull starts from (a parting plane): the kernel's [`solidcore::query::pull_side`], with the
//! body's faces numbered as its record numbers them, surfaces as [`Analytic`] and points and
//! directions as arrays. Nothing is measured here: the values are handed to the kernel and its
//! answer handed back.

use solidcore::query::face_normal_angle::NormalPast as KernelPast;
use solidcore::query::pull_side::{self as ps, Face};
pub use solidcore::query::pull_side::{Catch, FaceFacts, InPlane, Lie, Shape, Tangent};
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

/// The faces of a body in the plane a pull starts from ([`Body::faces_on_plane`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnPlane {
    /// The faces, by the way each faces; `None` for a pull with no direction or a number that is
    /// not finite.
    pub faces: Option<InPlane>,
}

impl Answer for OnPlane {}

/// Whether a face's outward normal turns more than an angle from a direction anywhere on it
/// ([`Body::normals_past`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalPast {
    /// It does at `point`, a point of the face, and on a piece of the face about it.
    Somewhere {
        /// The point.
        point: [f64; 3],
    },
    /// Nowhere on the face.
    Nowhere,
}

/// What [`Body::normals_past`] finds, one entry per face asked, in order: `None` where
/// neither is proved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NormalsPast {
    /// Each face's answer.
    pub faces: Vec<Option<NormalPast>>,
}

impl Answer for NormalsPast {}

impl Body {
    /// The facts about each face of this body against `pull` (the kernel's
    /// [`faces_on_side`](solidcore::query::pull_side::faces_on_side)). `surfaces` gives each
    /// record face's analytic surface, in record order, `None` for any other.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for a count of surfaces that is not the body's face count; the kernel's
    /// refusal of a pull with no direction or a number that is not finite; those of the
    /// kernel's proved normal-angle interval and the session.
    pub fn pull_side(
        &self,
        order: &Order,
        surfaces: &[Option<Analytic>],
        pull: &Pull,
    ) -> Result<PullSide> {
        if surfaces.len() != order.faces.len() {
            return Err(crate::Error::Argument);
        }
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

    /// This body's faces in the plane `pull` starts from, over the body's box, by the way each
    /// faces (the kernel's [`ps::faces_in_plane`]). `surfaces` as for [`Body::pull_side`].
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for a count of surfaces that is not the body's face count;
    /// those of the kernel's box of the body and the session.
    pub fn faces_on_plane(
        &self,
        order: &Order,
        surfaces: &[Option<Analytic>],
        pull: &Pull,
    ) -> Result<OnPlane> {
        if surfaces.len() != order.faces.len() {
            return Err(crate::Error::Argument);
        }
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
        with_body("faces_on_plane", self, |k, b| {
            Ok(OnPlane {
                faces: ps::faces_in_plane(k, b, &faces, &pull)?,
            })
        })
    }

    /// Whether each of this body's faces `faces` (record numbers) has an outward normal that
    /// turns more than `angle` (radians) from `direction` anywhere on it (the kernel's
    /// [`ps::normals_past`]), in order.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for a face number the body doesn't have; the kernel's refusal
    /// of a direction with no length, an angle outside a half turn or a number that is not
    /// finite; those of the kernel's query and the session.
    pub fn normals_past(
        &self,
        order: &Order,
        faces: &[usize],
        direction: [f64; 3],
        angle: f64,
    ) -> Result<NormalsPast> {
        let ids = faces
            .iter()
            .map(|&i| order::face(order, i))
            .collect::<Result<Vec<_>>>()?;
        let direction = Vec3::from_array(direction);
        with_body("normals_past", self, |k, b| {
            let found = ps::normals_past(k, b, &ids, direction, angle)?;
            Ok(NormalsPast {
                faces: found
                    .into_iter()
                    .map(|p| {
                        p.map(|p| match p {
                            KernelPast::Somewhere { point, .. } => NormalPast::Somewhere {
                                point: [point.x, point.y, point.z],
                            },
                            KernelPast::Nowhere => NormalPast::Nowhere,
                        })
                    })
                    .collect(),
            })
        })
    }

    /// Whether this body's face `face` (a record number, its surface `surface`) leans back
    /// against a move along `direction` by more than `slack` (radians past square) anywhere on it
    /// (the kernel's [`ps::leans_back`]); `None` where neither is proved.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for a face number the body doesn't have; the kernel's refusal
    /// of a direction with no length or not finite and a slack outside a quarter turn; those of
    /// the kernel's query and the session.
    pub fn face_leans_back(
        &self,
        order: &Order,
        face: usize,
        surface: Option<Analytic>,
        direction: [f64; 3],
        slack: f64,
    ) -> Result<Option<bool>> {
        let face = Face {
            face: order::face(order, face)?,
            surface: surface.map(Analytic::kernel),
        };
        let direction = Vec3::from_array(direction);
        with_body("face_leans_back", self, |k, b| {
            ps::leans_back(k, b, &face, direction, slack)
        })
    }
}

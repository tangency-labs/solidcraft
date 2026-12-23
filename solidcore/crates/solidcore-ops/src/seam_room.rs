//! Whether a blend of one size has room along the seams of a sewn surface, and which of the
//! points picked on it the blend would cover, asked before it is made (the kernel's
//! [`solidcore::blend::contact_room`]).

use cad_geom::plane_geom::PlaneGeom;
use solidcore::blend::contact_room::{
    edges_have_room, ends_have_room, first_covered, BlendSize, BlendedEdge, GoesOn, Picked,
};
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::topology::BrepId;
use solidcore::Vec3;

use crate::order::{self, Order};
use crate::seam_ends::RunsOn;
use crate::session::with_body;
use crate::{chamfer_first_faces_ordered, Body, ChamferSecond, Error, Result};

/// The size of the blend asked of every seam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeamBlend {
    /// A round of this radius.
    Round(f64),
    /// A chamfer the same distance back along both faces.
    Chamfer(f64),
    /// A chamfer as [`crate::chamfer_sides_facing`] reads it: `distance` back along each edge's
    /// first face, the one facing along `facing` the most, and `second` for the other.
    ChamferSides {
        /// The distance back along the first face.
        distance: f64,
        /// The second size.
        second: ChamferSecond,
        /// The direction the first face faces.
        facing: [f64; 3],
    },
}

/// The seams of a sewn surface and the blend they are to take.
#[derive(Clone, Copy, Debug)]
pub struct SeamsToBlend<'a> {
    /// Each seam's edges, by index in the body's order.
    pub seams: &'a [Vec<usize>],
    /// The blend's size.
    pub size: SeamBlend,
    /// The distance within which two things touch.
    pub touch: f64,
}

impl SeamsToBlend<'_> {
    /// Each seam's edges with their sizes, as the kernel takes them on a copy of `body` whose
    /// order is `copy`. A chamfer's first face is
    /// told for all the edges together, as the chamfer tells it; where the faces face alike,
    /// either may be the first.
    fn chains(&self, body: &Body, order: &Order, copy: &Order) -> Result<Vec<Vec<BlendedEdge>>> {
        let all: Vec<usize> = self.seams.iter().flatten().copied().collect();
        let sizes: Vec<BlendSize> = match self.size {
            SeamBlend::Round(radius) => vec![BlendSize::Round(radius); all.len()],
            SeamBlend::Chamfer(d) => {
                let size = ChamferSize::Distances([d, d]);
                vec![BlendSize::Chamfer { size, first: None }; all.len()]
            }
            SeamBlend::ChamferSides {
                distance,
                second,
                facing,
            } => {
                let size = match second {
                    ChamferSecond::Distance(d) => ChamferSize::Distances([distance, d]),
                    ChamferSecond::Angle(angle) => ChamferSize::DistanceAngle { distance, angle },
                };
                chamfer_first_faces_ordered(body, order, &all, facing)?
                    .into_iter()
                    .map(|(face, tied)| {
                        let first = if tied {
                            None
                        } else {
                            Some(order::face(copy, face)?)
                        };
                        Ok(BlendSize::Chamfer { size, first })
                    })
                    .collect::<Result<_>>()?
            }
        };
        let mut sizes = sizes.into_iter();
        self.seams
            .iter()
            .map(|seam| {
                seam.iter()
                    .zip(sizes.by_ref())
                    .map(|(&e, size)| {
                        let edge = order::edge(copy, e)?;
                        Ok(BlendedEdge { edge, size })
                    })
                    .collect()
            })
            .collect()
    }
}

/// Whether the blend asked lies on the faces beside every seam of `body`, clear of their other
/// edges and of the other seams' strips
/// ([`solidcore::blend::contact_room::edges_have_room`]).
///
/// # Errors
/// [`Error::Argument`] for an index past the edges or an edge named twice; the kernel's.
pub fn seams_have_room(body: &Body, order: &Order, blend: &SeamsToBlend<'_>) -> Result<bool> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let chains = blend.chains(body, order, &mapped)?;
    with_body("seams_have_room", &copy, |k, b| {
        let fits = edges_have_room(k, b, BrepId::from_index(0), &chains, blend.touch)?;
        Ok(Ok::<bool, Error>(fits))
    })?
}

/// The first of `picks`, each a point and the face of `body` it is on, that the blend asked
/// would cover ([`solidcore::blend::contact_room::first_covered`]). `runs_on` is where the faces
/// run on past the seams' ends ([`crate::seam_ends::faces_running_on`]).
///
/// # Errors
/// [`Error::Argument`] for an index past the faces or edges, or a coordinate that is not finite;
/// the kernel's.
pub fn first_pick_covered(
    body: &Body,
    order: &Order,
    blend: &SeamsToBlend<'_>,
    runs_on: &[RunsOn],
    picks: &[(usize, [f64; 3])],
) -> Result<Option<usize>> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let chains = blend.chains(body, order, &mapped)?;
    let picked = picks
        .iter()
        .map(|&(face, p)| {
            if !p.iter().all(|x| x.is_finite()) {
                return Err(Error::Argument);
            }
            Ok(Picked {
                face: order::face(&mapped, face)?,
                point: Vec3::from(p),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let goes_on = going_on(&mapped, runs_on)?;
    with_body("first_pick_covered", &copy, |k, b| {
        let id = BrepId::from_index(0);
        let covered = first_covered(k, b, id, &chains, &goes_on, &picked, blend.touch)?;
        Ok(Ok::<Option<usize>, Error>(covered))
    })?
}

/// Whether the blend asked can end at every seam's end past which both faces beside it run on,
/// as `runs_on` tells ([`crate::seam_ends::faces_running_on`],
/// [`solidcore::blend::contact_room::ends_have_room`]).
///
/// # Errors
/// As [`first_pick_covered`].
pub fn seams_can_end(
    body: &Body,
    order: &Order,
    blend: &SeamsToBlend<'_>,
    runs_on: &[RunsOn],
) -> Result<bool> {
    let (copy, mapped) = body.copy_with_order(order)?;
    let chains = blend.chains(body, order, &mapped)?;
    let goes_on = going_on(&mapped, runs_on)?;
    with_body("seams_can_end", &copy, |k, b| {
        let fits = ends_have_room(k, b, &chains, &goes_on, blend.touch)?;
        Ok(Ok::<bool, Error>(fits))
    })?
}

/// `runs_on` as the kernel takes it, on the body of `order`.
fn going_on(order: &Order, runs_on: &[RunsOn]) -> Result<Vec<GoesOn>> {
    runs_on
        .iter()
        .map(|x| {
            Ok(GoesOn {
                face: order::face(order, x.face)?,
                edge: order::edge(order, x.edge)?,
                end: Vec3::from(x.square.origin),
                leaving: Vec3::from(x.square.normal()),
                straight: x.straight,
            })
        })
        .collect()
}

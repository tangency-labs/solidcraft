//! The hollows of a body and the widest way out of each: how large a ball can be that gets from the
//! hollow to the outside, and where on that way the room is least. Asked for by a check of printed
//! parts, whose powder has to come out.
//!
//! Not upstream. The **room** at a point off the material is its distance from the body, measured to
//! the trimmed faces ([`NearFaces`]), never to a mesh. A
//! ball of radius `r` can go along a way whose room is nowhere less than `r`. The widest way
//! out of a hollow is the one whose least room is greatest, and twice that is its **opening**.
//!
//! - **What is a hollow.** Room for a ball larger than its way out: by a [`WIDER`]th at least, or so
//!   that a ball as wide as was asked for is in it and can't leave. A plain hole or a slot, as wide
//!   at its mouth as inside, is none. A region of empty space the body closes all round is one, and
//!   **sealed**: read from the topology, whatever its size.
//! - **Two hollows in a row** are both listed, each with the least room on its whole way out.
//! - **Proof.** The room changes by no more than the distance gone, so a point's room bounds the room
//!   round it. [`Opening::at_least`] is proved along the way found, between its points too.
//!   [`Opening::at_most`] is proved over all ways: over cubes that cover the whole box
//!   ([`tree`]). Where the two leave open whether the asked width is met, or the work ended before,
//!   the verdict is [`Verdict::Unknown`]. "Proved" is for distances the kernel's closest-point
//!   solve gives right.
//! - **Not listed:** a hollow in which no ball of [`Cavities::smallest`] has room.
//!   Nor one that is a hollow only because a ball as wide as asked is held in it, by a place less than
//!   about 2 % narrower than the largest ball there: the cubes of the search do not tell it from an
//!   even passage.
//! - **Nothing passed over in silence:** where the kernel does not tell on which side of the body a
//!   place lies, and the places beside it do not either, the search is not [`Cavities::complete`].
//!
//! Outside the body's box a ball moves straight away and the room only grows: a way ends on the box.

mod search;
mod tree;

#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use crate::error::query::QueryFailure;
use crate::error::EntityRef;
use crate::geom::tol::brep_zone_tol_3d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::NearFaces;
use crate::query::brep::{BoundingBoxOptions, BrepClassifier};
use crate::topology::{Brep, BrepId, FaceId, RegionId};
use crate::{Result, SolidError};

const OP: &str = "query::way_out";

/// A hollow is wider than its way out by this at least, times the way out.
pub const WIDER: f64 = 1.25;
/// The share of the asked width that a narrower opening may lack and still count as that wide.
pub const SHORT: f64 = 1e-3;
/// The most points one search measures.
const MOST_POINTS: usize = 3_000_000;

/// Where the way out of a hollow has the least room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    /// The middle of the largest ball that passes there.
    pub at: Point3,
    /// The way there, unit length, towards the outside.
    pub along: Vec3,
    /// The ball's diameter: the clear width of the opening.
    pub width: f64,
    /// A ball this wide gets out: proved.
    pub at_least: f64,
}

/// What a hollow's way out is against the width asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The body closes the hollow all round.
    Sealed,
    /// It opens, but no way out is as wide as asked.
    TooNarrow,
    /// A ball as wide as asked gets out.
    WideEnough,
    /// The search could not tell.
    Unknown,
}

/// A hollow of the body.
#[derive(Clone, Debug, PartialEq)]
pub struct Cavity {
    /// Its way out against the width asked for.
    pub verdict: Verdict,
    /// The middle and the diameter of the largest ball found with room in it.
    pub ball: Option<(Point3, f64)>,
    /// The least room on its widest way out; `None` for a sealed one, and where no way was found.
    pub opening: Option<Opening>,
    /// No ball wider than this gets out: proved. `None` where that is not known.
    pub at_most: Option<f64>,
    /// The faces round a sealed one.
    pub faces: Vec<FaceId>,
}

/// The hollows of a body ([`cavities`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Cavities {
    /// The sealed ones first, then the open ones from the largest ball down.
    pub list: Vec<Cavity>,
    /// Hollows without room for a ball of this diameter are not looked for, sealed ones aside.
    pub smallest: f64,
    /// Whether the search came to its end: else a hollow may be missing.
    pub complete: bool,
}

/// The room at points.
trait Room {
    /// What is known of the room at each of `points`.
    fn at(&mut self, points: &[Point3]) -> Result<Vec<tree::Known>>;

    /// Which empty region that the body closes all round holds `p`, if one does.
    fn closed_round(&mut self, p: Point3) -> Result<Option<usize>>;
}

/// The room round a body.
struct BodyRoom<'a> {
    k: &'a mut Kernel,
    b: &'a mut Brep,
    near: NearFaces,
    /// The empty regions the body closes all round, and the faces round each.
    closed: Vec<(RegionId, Vec<FaceId>)>,
    tolerance: f64,
    told: VecDeque<Told>,
}

/// A point, how far it is from the body, and whether it lies in the material.
type Told = (Point3, f64, bool);

impl Room for BodyRoom<'_> {
    fn at(&mut self, points: &[Point3]) -> Result<Vec<tree::Known>> {
        /// Under what an opening is measured to, and past the tolerance of the faces: a point on
        /// the axis of a hole is then as far from all of it at once.
        const SLACK: f64 = 2.0 * crate::geom::tol::ZONE_TOL_3D;
        /// For a point the first answer leaves on no side: found on an edge a little further off
        /// than the nearest point, which an edge does not tell the side of.
        const CLOSE: f64 = 1e-7;
        /// How many of the last calls' widest points are kept.
        const KEPT: usize = 32;
        let mut near = self.near.distances(self.k, self.b, points, SLACK)?;
        // No face passes through the ball about a point as far as its nearest one: all of it lies on
        // one side.
        let mut told: Vec<Told> = self.told.iter().copied().collect();
        told.extend(near.iter().zip(points).filter_map(|(n, p)| {
            let n = n.as_ref()?;
            Some((*p, n.distance, n.material?))
        }));
        let mut again: Vec<(usize, Point3)> = Vec::new();
        for (i, (n, p)) in near.iter_mut().zip(points).enumerate() {
            let own = match n {
                Some(n) if n.material.is_some() || n.distance <= SLACK => continue,
                Some(n) => n.distance,
                None => 0.0,
            };
            let beside = |(q, far, _): &&Told| q.distance(*p) < own.max(*far) - SLACK;
            match (n, told.iter().find(beside)) {
                (Some(n), Some((_, _, side))) => n.material = Some(*side),
                _ => again.push((i, *p)),
            }
        }
        let widest = told.iter().skip(self.told.len());
        if let Some(widest) = widest.max_by(|a, b| a.1.total_cmp(&b.1)).copied() {
            if self.told.len() >= KEPT {
                self.told.pop_front();
            }
            self.told.push_back(widest);
        }
        if !again.is_empty() {
            let points: Vec<Point3> = again.iter().map(|(_, p)| *p).collect();
            let closer = self.near.distances(self.k, self.b, &points, CLOSE)?;
            for ((i, _), n) in again.into_iter().zip(closer) {
                if let (Some(place), Some(n)) = (near.get_mut(i), n) {
                    *place = Some(n);
                }
            }
        }
        Ok(near
            .into_iter()
            .map(|n| match n {
                Some(n) => match n.material {
                    Some(true) => tree::Known::Room(-n.distance),
                    Some(false) => tree::Known::Room(n.distance),
                    None => tree::Known::Apart(n.distance),
                },
                None => tree::Known::Nothing,
            })
            .collect())
    }

    fn closed_round(&mut self, p: Point3) -> Result<Option<usize>> {
        self.k.check_cancelled(OP)?;
        if self.closed.is_empty() {
            return Ok(None);
        }
        let mut classifier = BrepClassifier::of_brep(self.b);
        let class = classifier.point_3d_classify(self.k, p, self.tolerance, true)?;
        let Some(EntityRef::Region(region)) = class.object() else {
            return Ok(None);
        };
        Ok(self.closed.iter().position(|(r, _)| *r == region))
    }
}

/// A circle of `width` round `at` in the plane across unit `along`, as points for drawing: the first
/// one again at the end. Empty for an `along` without a length.
#[must_use]
pub fn ring(at: Point3, along: Vec3, width: f64) -> Vec<Point3> {
    const PIECES: u32 = 64;
    let Ok([_, u, v]) = cad_geom::vector::unit_ortho_vectors(along.to_array(), None) else {
        return Vec::new();
    };
    let (u, v) = (Vec3::from_array(u), Vec3::from_array(v));
    let turn = std::f64::consts::TAU / f64::from(PIECES);
    let on = |i: u32| {
        let (sin, cos) = cad_geom::det::sin_cos(f64::from(i % PIECES) * turn);
        at + (u * cos + v * sin) * (width / 2.0)
    };
    (0..=PIECES).map(on).collect()
}

/// The hollows of solid `b` and whether a ball of diameter `width` gets out of each.
///
/// # Errors
///
/// [`QueryFailure::InvalidReach`] for a `width` that is not finite and above 0;
/// [`SolidError::InvalidInput`] for a body without faces or without material; those of the
/// kernel's queries; a cancellation.
pub fn cavities(k: &mut Kernel, b: &mut Brep, width: f64) -> Result<Cavities> {
    if !(width.is_finite() && width > 0.0) {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let faces = crate::query::api_queries::get_faces(b)?;
    let regions = crate::topology::brep::p1::regions(b, None)?;
    crate::mass::integrator::properties::no_unsure_region(b)?;
    let mut material = false;
    let mut sealed: Vec<(RegionId, Vec<FaceId>)> = Vec::new();
    for &r in &regions {
        if crate::mass::integrator::properties::region_material(b, r)? {
            material = true;
        } else if b.infinite_region() != Some(r) {
            sealed.push((r, Vec::new()));
        }
    }
    if faces.is_empty() || !material {
        return Err(SolidError::invalid_input(OP, "a body without material"));
    }
    for &f in &faces {
        for side in crate::topology::face::p2::face_side_regions(b, f)?
            .into_iter()
            .flatten()
        {
            if let Some((_, round)) = sealed.iter_mut().find(|(r, _)| *r == side) {
                round.push(f);
            }
        }
    }
    let bounds = crate::query::brep::calculate_bounding_box(k, &*b, BoundingBoxOptions::default())?;
    let tolerance = brep_zone_tol_3d(k, b, crate::geom::tol::SmallTopoType::NormalSize);
    let near = NearFaces::new(k, b, BrepId::from_index(0), &faces)?;
    let mut room = BodyRoom {
        k,
        b,
        near,
        closed: sealed,
        tolerance,
        told: VecDeque::new(),
    };
    let mut found = search::search(
        &mut room,
        bounds.min(),
        bounds.max(),
        width / 2.0,
        MOST_POINTS,
    )?;
    // Each region the body closes is listed once, with the largest ball found in it.
    let mut list: Vec<Cavity> = Vec::new();
    for (i, (_, round)) in room.closed.into_iter().enumerate() {
        let ball = found
            .sealed
            .iter()
            .filter(|(r, _)| *r == i)
            .map(|(_, b)| *b)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        list.push(Cavity {
            verdict: Verdict::Sealed,
            ball,
            opening: None,
            at_most: None,
            faces: round,
        });
    }
    list.append(&mut found.list);
    Ok(Cavities {
        list,
        smallest: found.smallest,
        complete: found.complete,
    })
}

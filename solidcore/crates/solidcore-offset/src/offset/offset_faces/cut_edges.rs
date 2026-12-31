//! (not in the fork) A moved plane's edge that a hole or a boss cuts in two, and the corners there.
//!
//! The plane meets the face beside it in one line, and the wall of a hole or a boss stands across
//! that line. Moved until the line has passed the whole wall, the plane and the face beside it meet
//! in front of it or behind it, and the two pieces of the edge are one again. The local operation
//! keeps every edge, so it cannot join them. It is refused there, or it leaves each corner where it
//! was: between the old corners a fin of the face beside the plane stays up, on two walls that were
//! no faces of the body (tangency-labs/solidcraft#43401).
//!
//! Each such corner is on three faces, and none of them meets the plane smoothly. The two that stay
//! meet it in its new place somewhere else. In a right result a vertex can still be where the corner
//! was, but only one that the move has brought there: two treads that both go up by the height of
//! their step, or the floor of a notch that comes up level with the old top. One of its faces has
//! moved then. At a corner left behind there is a new wall, or nothing but the two faces that stay
//! ([`CutCorners::one_left`]). The move is then made with the hole filled or the boss taken off,
//! which goes back after it (`through_holes`).

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use super::{edge, face_across, face_edges, on_target, outward_normal, vertex, TANGENCY_TOL_DEG};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::offset_executive::consumed;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::Surface;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};

/// How far from square to the moved plane a new wall at a corner left behind may lean, as the cosine
/// of the angle between their normals. It is square to it for an upright hole, and leans with a
/// slanted one. A chamfer that follows a moved face, which can end where a corner was, leans more.
const UPRIGHT: f64 = 0.5;

/// A corner at the end of a piece of a cut edge.
pub(super) struct CutCorner {
    at: Point3,
    /// The outward normal of the moved plane it is on.
    normal: Vec3,
    /// The two faces there that stay.
    beside: [FaceId; 2],
}

/// The corners of the cut edges of the moved planes, with what tells one that was left.
pub(super) struct CutCorners {
    corners: Vec<CutCorner>,
    /// The faces that end the pieces of the cut edges there.
    pub(super) walls: Vec<FaceId>,
    /// The surfaces of the faces that stay at them.
    staying: BTreeMap<FaceId, Surface>,
    /// The moved planes as they were: a point and the outward normal of each.
    planes: Vec<[Vec3; 2]>,
}

/// The corners of the flat faces among `moved` at the ends of the edges they have with a face that
/// they meet in more than one piece. Only corners of three faces, neither of the other two moved or
/// smooth with the plane. None, after one look at each edge of the moved planes, where nothing cuts
/// one.
///
/// # Errors
///
/// Those of the topology queries.
pub(super) fn cut_corners(k: &Kernel, b: &mut Brep, moved: &[FaceId]) -> Result<CutCorners> {
    let mut found = CutCorners {
        corners: Vec::new(),
        walls: Vec::new(),
        staying: BTreeMap::new(),
        planes: Vec::new(),
    };
    for &f in moved {
        let Some(plane) = consumed::plane(b, f)? else {
            continue;
        };
        found.planes.push([plane.origin, plane.normal]);
        let mut pieces: BTreeMap<FaceId, usize> = BTreeMap::new();
        let mut beside: Vec<(EdgeId, FaceId)> = Vec::new();
        for e in face_edges(b, f)? {
            if let Some(g) = face_across(b, e, f)? {
                *pieces.entry(g).or_default() += 1;
                beside.push((e, g));
            }
        }
        if pieces.values().all(|&n| n < 2) {
            continue;
        }
        let mut at: BTreeMap<VertexId, Vec<(EdgeId, FaceId)>> = BTreeMap::new();
        for &(e, g) in &beside {
            if let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? {
                at.entry(s).or_default().push((e, g));
                at.entry(t).or_default().push((e, g));
            }
        }
        for (v, edges) in at {
            let [one, other] = edges.as_slice() else {
                continue;
            };
            let ((_, g), (_, w)) = (*one, *other);
            let cut = |g: FaceId| pieces.get(&g).is_some_and(|&n| n > 1);
            if g == w || moved.contains(&g) || moved.contains(&w) || !(cut(g) || cut(w)) {
                continue;
            }
            if vertex::faces(b, v)?.len() != 3 {
                continue;
            }
            let mut smooth = false;
            for (e, _) in [*one, *other] {
                smooth |= edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?;
            }
            if smooth {
                continue;
            }
            for face in [g, w] {
                if let Entry::Vacant(new) = found.staying.entry(face) {
                    if let Some(own) = crate::topology::face::p2::surface(b, face)? {
                        new.insert(own.clone_for_evaluation()?);
                    }
                }
            }
            // (either of the two can be the one that is cut)
            for (piece, by) in [(g, w), (w, g)] {
                if cut(piece) {
                    found.walls.push(by);
                }
            }
            found.corners.push(CutCorner {
                at: vertex::point(b, v)?,
                normal: plane.normal,
                beside: [g, w],
            });
        }
    }
    Ok(found)
}

impl CutCorners {
    /// Whether nothing cuts an edge of the moved planes.
    pub(super) fn is_empty(&self) -> bool {
        self.corners.is_empty()
    }

    /// Whether the move by `distance` has left one of the corners where it was in `b`. `following`:
    /// rounds or chamfers went along with the moved faces.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the evaluation.
    pub(super) fn one_left(
        &self,
        k: &Kernel,
        b: &Brep,
        distance: f64,
        following: bool,
    ) -> Result<bool> {
        if self.is_empty() {
            return Ok(false);
        }
        // (a corner that moved is at least the move away)
        let tol: f64 = b.tolerance();
        let near = tol.min(0.5 * distance.abs());
        for &v in b.vertex_list() {
            let at = vertex::point(b, v)?;
            for corner in &self.corners {
                if corner.at.distance(at) <= near
                    && self.is_left(k, b, v, corner, distance, following)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether the vertex `v` of `b` is `corner` left where it was, not one the move brought there.
    fn is_left(
        &self,
        k: &Kernel,
        b: &Brep,
        v: VertexId,
        corner: &CutCorner,
        distance: f64,
        following: bool,
    ) -> Result<bool> {
        let tol: f64 = b.tolerance();
        let mut brought = false;
        for f in vertex::faces(b, v)? {
            let mut stays = false;
            for own in corner.beside.iter().filter_map(|g| self.staying.get(g)) {
                stays |= on_target(k, b, f, std::slice::from_ref(own), tol)?;
            }
            if stays {
                continue;
            }
            let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
                continue;
            };
            let flat = match analytic_of(k, surface, tol)?.map(|found| found.implicit) {
                Some(Implicit::Plane { normal, .. }) => Some(normal),
                _ => None,
            };
            let mut moved = false;
            let mut upright = false;
            if let (Some(normal), Some((on, _))) = (flat, outward_normal(k, b, f)?) {
                moved = self.planes.iter().any(|&[from, out]| {
                    out.cross(normal).length() <= 1.0e-9
                        && (out.dot(on - from) - distance).abs() <= tol
                });
                upright = corner.normal.dot(normal).abs() < UPRIGHT;
            }
            if !moved && (upright || !following) {
                return Ok(true);
            }
            // (a moved face, or a round or a chamfer that went along)
            brought = true;
        }
        Ok(!brought)
    }
}

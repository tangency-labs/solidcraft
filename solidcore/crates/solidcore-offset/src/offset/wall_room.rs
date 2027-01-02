//! Not upstream (SolidCraft's `leaves_cavity`, from the fork's `capi/src/smlib_ops.cpp`): the
//! room test before an inward shell or a face offset inward.
//!
//! | Rust | SolidCraft |
//! |------|-----------|
//! | [`shell_wall_room`] | `leaves_cavity` |
//! | [`WallRoom`] | `leaves_cavity`'s `bool`, as a certified witness or none |
//! | `FaceSet` (private) | `FaceSet` (`add`, `nearest`) |
//!
//! An inward offset of `wall` from the faces of a solid leaves a cavity when some point inside
//! the solid lies farther than `wall` (and a margin) from every offset face. A point counts
//! only as the centre of a ball inside the solid, so that it is reached through material: the
//! balls start at face samples and step inward along the normal, then climb from ball to ball
//! to gain depth. For a single planar offset the climb can steer around a nearby boundary.
//! A step of `h` from a sample ends at a ball's centre when
//! no face is nearer to it than `h`. The test is a witness search on the closest-point
//! solves, then the witness certified on lower bounds of its distances
//! ([`face_distance_lower_bound`]): [`WallRoom::Room`] names a point that is there,
//! [`WallRoom::NotShown`] claims nothing (the capi refuses the shell then; C++ SMLib corrupts
//! memory on a wall with no room, solidcore#380).

use crate::error::native_failure;
use crate::geom::certified::above;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::Shape;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::offset::offset_executive::narrow_ledge::narrow_ledge_sides;
use crate::offset::offset_executive::reach::smooth_openings;
use crate::query::api_queries::{face_bounding_box, face_classify_uv, face_closest_point_in_shape};
use crate::query::brep::{BrepQuery, LiveBrepObjects};
use crate::query::distance_bound::{
    face_distance_lower_bound, measurable, plane_distance_lower_bound,
    plane_side_distance_lower_bound, sphere_distance_lower_bound,
    trimmed_planar_face_distance_lower_bound, BezierPatches,
};
use crate::query::edge::closest_point;
use crate::query::face::p1::linear_face_surface_box;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::is_outward_solid;
use crate::topology::brep::p1 as brep_p1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::{
    p1::certified_uv_trim_domain,
    p2::{calculate_an_internal_point, interior_line_samples, outer_faceuse},
};
use crate::topology::topology_traverser::face_edges;
use crate::topology::trimming_tools::create_uv_trim_curves;
use crate::topology::{edge, loopuse, vertex, Brep, BrepId, EdgeId, EdgeuseId, FaceId};
use crate::{Result, SolidError};
use solidcore_kernel::{count_apart, Beside};
use std::collections::{BTreeMap, BTreeSet};

const OP: &str = "offset::wall_room::shell_wall_room";

/// The B-rep id every shape and face key here names the one body by.
const ONE: BrepId = BrepId::from_index(0);

/// Face samples per side of a face's domain.
const GRID: usize = 5;

/// The finest grid a face with no sample inside its trims is sampled on (sides double from
/// [`GRID`]).
const FINEST: usize = 40;

/// The most face samples taken.
const MAX_SAMPLES: usize = 2048;

/// The most climbing steps from one sample that take the point deeper.
const STEPS: usize = 48;

/// The most times one climb halves its stride (a step that would not take the point deeper);
/// a climb also ends once its stride is under a tenth of the tolerance.
const HALVINGS: usize = 64;

/// The room test's wider clearance for open shells, face offsets and internal offset checks,
/// in multiples of the body's tolerance. A shell with no open faces can certify room at one
/// zone tolerance across. Feature removal also uses this multiple as its absolute floor.
const RESOLUTION: f64 = 10.0;

/// What the search asks of a witness beyond the wall.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Margin {
    /// The direct step's length inward from a sample.
    step: f64,
    /// How far from the offset faces a point the search reaches must be for it to be
    /// certified; the bound is asked to reach it.
    found: f64,
    /// What the certificate claims: a clearance above this.
    claim: f64,
}

impl Margin {
    /// Ask for a cavity [`RESOLUTION`] tolerances across.
    fn resolution(wall: f64, tol: f64) -> Self {
        Self::cavity_width(wall, RESOLUTION * tol)
    }

    /// A witness past half the minimum width leaves room for a ball of that width. The direct
    /// step goes the full width past the wall so it can clear the claim despite rounding.
    fn cavity_width(wall: f64, width: f64) -> Self {
        let half = 0.5 * width;
        Self {
            step: wall + width,
            found: wall + half,
            claim: wall + half,
        }
    }

    /// Whether a feature is one the wall fills ([`feature_wall_room`]): the margin the room
    /// test had before solidcraft#27213, the larger of [`RESOLUTION`] tolerances and a
    /// thousandth of the wall, searched for in full, the claim the wall's alone. A pad a few
    /// micrometres wider than two walls stays one the wall fills, as it was.
    fn wall_fraction(wall: f64, tol: f64) -> Self {
        let step = wall + (RESOLUTION * tol).max(1e-3 * wall);
        Self {
            step,
            found: step,
            claim: wall,
        }
    }
}

/// The box of face `f`'s surface where its edges need not hold it: a face linear in one direction
/// can bulge between its edges at a knot inside that direction ([`linear_face_surface_box`]; its
/// loose box takes that in too since #40382). `None` where the loose box holds the face: one linear in neither
/// direction, whose loose box is its surface's, and a plane, a cone or cylinder and an extruded
/// surface, each straight from edge to edge.
///
/// # Errors
///
/// Those of the topology queries and of the surface's box.
fn bulge_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Extent3d>> {
    match b.face(f)?.surface.as_ref().map(Surface::kind) {
        None
        | Some(SurfaceKind::Plane(_) | SurfaceKind::Cone(_) | SurfaceKind::SurfOfExtrusion(_)) => {
            Ok(None)
        }
        Some(_) => linear_face_surface_box(k, b, f),
    }
}

/// Faces with boxes that hold them, for nearest-face queries.
struct FaceSet {
    faces: Vec<FaceId>,
    boxes: Vec<(Point3, Point3)>,
    /// Each face's shape (`SmApiFaceClosestPoint` makes one per query; it depends only on
    /// the face, so it is made once).
    shapes: Vec<Shape>,
}

impl FaceSet {
    const fn new() -> Self {
        Self {
            faces: Vec::new(),
            boxes: Vec::new(),
            shapes: Vec::new(),
        }
    }

    /// `add`: `false` when the face's box or shape cannot be made (an operation failure,
    /// `SolidError::is_operation_failure`); any other error is passed on.
    fn add(&mut self, k: &mut Kernel, b: &Brep, f: FaceId) -> Result<bool> {
        let bx = match face_bounding_box(k, b, f, false) {
            Ok(bx) => bx,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        let shape = match Shape::new(k, &(ONE, b), &[], &[(ONE, f)], &[], &[]) {
            Ok(s) => s,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        self.faces.push(f);
        self.boxes.push(match bulge_box(k, b, f) {
            Ok(None) => (bx.min(), bx.max()),
            Ok(Some(bulge)) => {
                let bx = bx.union(&bulge);
                (bx.min(), bx.max())
            }
            // (no box known to hold the face: it is solved for every point)
            Err(e) if e.is_operation_failure() => {
                let far = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
                (-far, far)
            }
            Err(e) => return Err(e),
        });
        self.shapes.push(shape);
        Ok(true)
    }

    /// `nearest`: the distance from `p` to the nearest face, with the nearest point; infinite
    /// when none answers (a face whose solve ends in an operation failure is skipped). The
    /// faces are solved nearest box first, so that a near face is found early, up to the first
    /// whose box is farther than the nearest face so far: no face past it can be nearer. Of
    /// faces as near as each other the first in the set answers, whatever the order solved.
    fn nearest(
        &self,
        k: &Kernel,
        live: &LiveBrepObjects<'_, '_>,
        p: Point3,
    ) -> Result<(f64, Option<Point3>)> {
        let mut order: Vec<(f64, usize)> = self
            .boxes
            .iter()
            .enumerate()
            .map(|(i, bx)| (box_distance(bx, p), i))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (mut best, mut first, mut at) = (f64::INFINITY, usize::MAX, None);
        for (d, i) in order {
            if d > best {
                break;
            }
            let (Some(&f), Some(shape)) = (self.faces.get(i), self.shapes.get(i)) else {
                continue;
            };
            let c = match face_closest_point_in_shape(k, shape, live, (ONE, f), p) {
                Ok(c) => c,
                Err(e) if e.is_operation_failure() => continue,
                Err(e) => return Err(e),
            };
            if c.distance.is_finite() && (c.distance < best || (c.distance == best && i < first)) {
                best = c.distance;
                first = i;
                at = Some(c.point);
            }
        }
        Ok((best, at))
    }

    /// The ball a step of `h` inward from the sample `s` ends at the centre of, when no face is
    /// nearer to it than `h` (the step crossed none, and the ball touches only the sample's
    /// face): its centre, radius and nearest boundary point.
    fn ball(
        &self,
        k: &Kernel,
        live: &LiveBrepObjects<'_, '_>,
        s: Point3,
        n: Vec3,
        h: f64,
    ) -> Result<Option<(Point3, f64, Point3)>> {
        let c = s + n * h;
        let (r, nearest) = self.nearest(k, live, c)?;
        Ok(nearest
            .filter(|_| r.is_finite() && r >= h * (1.0 - 1e-9))
            .map(|at| (c, r, at)))
    }

    /// Asks each face once for its closest point to its box's middle: what a face's first solve
    /// makes on the body (its trim) is then there for every later one. Only a stop is passed up
    /// (cancelled, or out of fuel): a face that fails here may be one no search needs, and a
    /// search that does need it meets the error itself.
    fn ask_each(&self, k: &Kernel, live: &LiveBrepObjects<'_, '_>) -> Result<()> {
        for ((&f, shape), &(lo, hi)) in self.faces.iter().zip(&self.shapes).zip(&self.boxes) {
            k.check_cancelled(OP)?;
            let middle = lo + (hi - lo) * 0.5;
            match face_closest_point_in_shape(k, shape, live, (ONE, f), middle) {
                Err(e) if e.is_cancelled() => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether `nearest(p)` is finite and at least `h`, without solving for a face whose box
    /// is `h` or farther from `p` (its distance is at least its box's, so it cannot be under
    /// `h`): the faces whose boxes are nearer are solved, the face at index `first` (the one
    /// the ball was stepped in from, where a face curving tighter than `h` comes back under
    /// it) before the rest, then nearest box first, and the first one found under `h` ends it.
    /// Where none of them answers, `nearest` is asked in full (a far face's answer decides
    /// whether any face answers). The same verdict as `nearest`'s, whatever the order.
    fn clear_of(
        &self,
        k: &Kernel,
        live: &LiveBrepObjects<'_, '_>,
        p: Point3,
        h: f64,
        first: usize,
    ) -> Result<bool> {
        let mut near: Vec<(f64, usize)> = self
            .boxes
            .iter()
            .enumerate()
            .map(|(i, bx)| (box_distance(bx, p), i))
            .filter(|&(d, _)| d < h)
            .collect();
        // (many boxes can hold `p`, all at box distance 0: the face the step left from is the
        // likeliest under `h`, and nearest-box order could solve every other one first)
        near.sort_by(|a, b| {
            (a.1 != first)
                .cmp(&(b.1 != first))
                .then(a.0.total_cmp(&b.0))
                .then(a.1.cmp(&b.1))
        });
        let mut answered = false;
        for (_, i) in near {
            let (Some(&f), Some(shape)) = (self.faces.get(i), self.shapes.get(i)) else {
                continue;
            };
            let c = match face_closest_point_in_shape(k, shape, live, (ONE, f), p) {
                Ok(c) => c,
                Err(e) if e.is_operation_failure() => continue,
                Err(e) => return Err(e),
            };
            if c.distance.is_finite() {
                if c.distance < h {
                    return Ok(false);
                }
                answered = true;
            }
        }
        if answered {
            return Ok(true);
        }
        let (r, _) = self.nearest(k, live, p)?;
        Ok(r.is_finite() && r >= h)
    }

    /// The faces nearer to `p` than `h`, each with its nearest point. A face whose solve ends in
    /// an operation failure is skipped, as in `nearest`.
    fn nearer_than(
        &self,
        k: &Kernel,
        live: &LiveBrepObjects<'_, '_>,
        p: Point3,
        h: f64,
    ) -> Result<Vec<(FaceId, Point3)>> {
        let mut found = Vec::new();
        for ((&f, shape), bx) in self.faces.iter().zip(&self.shapes).zip(&self.boxes) {
            if box_distance(bx, p) >= h {
                continue;
            }
            match face_closest_point_in_shape(k, shape, live, (ONE, f), p) {
                Ok(c) if c.distance < h => found.push((f, c.point)),
                Err(e) if !e.is_operation_failure() => return Err(e),
                _ => {}
            }
        }
        Ok(found)
    }

    /// Whether faces of this set, walls of `b`, are nearer to `p` than `h`, and every one of them
    /// only at an edge past which the hollow opens square, one of `rims` ([`square_rims`]).
    #[allow(clippy::too_many_arguments)]
    fn thin_out(
        &self,
        k: &Kernel,
        b: &Brep,
        live: &LiveBrepObjects<'_, '_>,
        p: Point3,
        h: f64,
        rims: &[(FaceId, EdgeId)],
        within: f64,
    ) -> Result<bool> {
        let near = self.nearer_than(k, live, p, h)?;
        for &(f, foot) in &near {
            let mut on_rim = false;
            for &(_, e) in rims.iter().filter(|rim| rim.0 == f) {
                on_rim |= closest_point(k, b, e, foot)?.is_some_and(|c| c.distance <= within);
            }
            if !on_rim {
                return Ok(false);
            }
        }
        Ok(!near.is_empty())
    }
}

/// The distance from `p` to the box `(lo, hi)`: 0 inside it.
fn box_distance((lo, hi): &(Point3, Point3), p: Point3) -> f64 {
    let mut bx = 0.0;
    for (l, (h, x)) in [lo.x, lo.y, lo.z]
        .into_iter()
        .zip([hi.x, hi.y, hi.z].into_iter().zip([p.x, p.y, p.z]))
    {
        let out = (l - x).max((x - h).max(0.0));
        bx += out * out;
    }
    f64::sqrt(bx)
}

/// What [`shell_wall_room`] shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WallRoom {
    /// Room, with its witness: `centre` is at least `clearance` (a certified lower bound,
    /// above the wall and half the requested cavity width) from every offset face.
    /// It is reached from a face sample, a step along
    /// the inward normal of the face's outer faceuse (so into the closed solid's material)
    /// and then balls proved free of the boundary: the whole path is proved free of the
    /// boundary but its first `gap` (rounded up) at the sample, where the first ball touches
    /// the sample's face. So `centre` is inside the solid unless the boundary comes back
    /// within `gap` of the sample along its normal.
    Room {
        /// The witness.
        centre: Point3,
        /// Its certified distance from the offset faces.
        clearance: f64,
        /// The length of its path from the sample not proved free of the boundary.
        gap: f64,
    },
    /// No witness was found or proved: no claim either way. What the search asked for and what
    /// it reached, for the refusal's words: neither is a proof.
    NotShown {
        /// How far in from every offset face a witness had to be shown to be (more than this):
        /// the wall plus half the requested cavity width.
        needs: f64,
        /// The greatest depth reached in the search, from the offset faces or the single
        /// offset plane. `None` where the search did not reach a point.
        deepest: Option<f64>,
        /// The search reached a point at least `needs` in, but its certificate fell short
        /// (a bound that does not close in on a curved face, or a path not proved free of the
        /// boundary): not a body shown too thin.
        unproved: bool,
    },
    /// Every face is open: nothing is offset, so no point is near an offset face.
    NoWalls,
    /// The kernel cannot bound the distance to `face` (a surface kind without a NURBS form:
    /// an offset, STEP, curve-bounded or in-volume surface): no search, as any face may be
    /// the nearest to a witness, so the call refuses as a whole.
    Unmeasurable {
        /// The first such face, in the body's face order.
        face: FaceId,
    },
}

/// Whether an inward offset of `wall` (> 0) from every face of the solid `b` but `open`
/// leaves a cavity at least the kernel's resolution across: a point inside `b` farther than
/// `wall` and `5 tol` (`tol` the body's; half of [`RESOLUTION`] tolerances) from every face
/// that is offset, whatever the part's size or the wall. Samples: a 5 × 5 grid over each
/// offset face's domain, the points inside its trims, each with the inward unit normal there
/// (a face with none: the same on 10 × 10, then 20 × 20, then 40 × 40 grids until one lands;
/// at most 2048 in all); first the direct step of `wall + 10 tol` inward from each, then
/// climbing from a small ball at each: up to 48 steps that take the point deeper, a step that
/// would not being tried again at half its length (up to 64 times, and not below a tenth of
/// the tolerance), so a climb that overshoots the middle of a slab or a ball closes in on it.
/// A point the search reaches is certified once it is farther than `wall + 5 tol` from the
/// offset faces (the direct step lands `10 tol` past the wall, so a ball's rounding does not
/// decide it). Every face open is [`WallRoom::NoWalls`]; a face of a kind the bound cannot
/// measure is [`WallRoom::Unmeasurable`], before any search; a face whose box or shape cannot
/// be made is [`WallRoom::NotShown`], as is a search that finds no witness, with the depth it
/// asked for, the deepest it reached, and whether a point that deep was found but not proved.
/// The search runs on the closest-point solves; a witness it finds is then certified
/// ([`face_distance_lower_bound`], and for a face on a plane or a sphere its exact distance
/// from the whole plane or sphere, [`plane_distance_lower_bound`],
/// [`sphere_distance_lower_bound`]): its clearance from the offset faces above
/// `wall + 5 tol`, each ball of its path proved free of the boundary farther than the step to
/// the next, and the first ball's gap at its sample. A witness that does not certify is passed
/// over; a climb that passed one goes on, and the deepest point it ends on is certified once
/// more. The search is not a proof that there is no room: the deepest point it reports can be
/// short of the body's (a climb stalls on a ridge between two faces, where a sample's normal
/// does not lead to the deepest region).
/// Samples and faces whose evaluations or solves end in an operation failure
/// (`SolidError::is_operation_failure`) are skipped; the face classifications may make UV
/// trims on `b`.
///
/// # Errors
///
/// `InvalidInput` for a wall not finite and positive, a body that is not a closed manifold
/// solid, or one that is not a valid solid facing out ([`is_outward_solid`]: a body with every
/// face flipped is refused by the validity check's pointer check); the other errors of the
/// face boxes, shapes, classifications, evaluations, closest-point solves and distance bounds.
pub fn shell_wall_room(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<WallRoom> {
    wall_room(k, b, open, wall, false, None, Margin::resolution)
}

/// [`shell_wall_room`] asking whether a feature is one the wall fills (taken off a shell
/// solid, `thin_features`): a witness has to be farther than the wall and the larger of
/// [`RESOLUTION`] tolerances and a thousandth of the wall (the room test's margin before
/// solidcraft#27213), and its certificate claims only the wall. So the features taken off are
/// those they were: a pad a few micrometres wider than two walls is filled, not kept with a
/// slit of a cavity inside it.
///
/// # Errors
/// As [`shell_wall_room`].
pub(crate) fn feature_wall_room(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<WallRoom> {
    wall_room(k, b, open, wall, false, None, Margin::wall_fraction)
}

/// How far, in walls, a point of an open face has to be from every offset face to be sure to lie
/// over the hollow ([`opening_lost`]). The wall is one wall thick beside a face. Outside a corner
/// between two or three square faces its sharp corner reaches 1.42 or 1.74 walls.
const CLEAR_OF_WALLS: f64 = 2.0;

/// At how many points of an open face's edge the wall beside it is measured ([`rims`]).
const RIM_STATIONS: u32 = 17;

/// [`CLEAR_OF_WALLS`] of a point of a plane with only planes near it ([`opening_partly_lost`]).
/// There the wall reaches past its thickness only in the corners [`sharp_corners`] works out,
/// each of which is asked on its own.
const CLEAR_OF_PLANES: f64 = 1.05;

/// Where in each stretch of a line across an open face [`opening_partly_lost`] looks. A stretch
/// can cross more than one piece of the hollow, and its middle can lie between two.
const LINE_PARTS: [f64; 4] = [0.125, 0.375, 0.625, 0.875];

/// How much farther than worked out a wall's sharp corner is taken to reach ([`SharpCorner`]).
const CORNER_MARGIN: f64 = 1.05;

/// The angle in degrees up to which a wall runs on over an open face for longer than
/// [`CLEAR_OF_WALLS`]: at the angle `a` its inner side meets the face `1 / sin a` walls in.
const SHALLOW: f64 = 30.0;

/// The faces of `open` on which a wall can keep a rim wider than [`CLEAR_OF_WALLS`]: those a wall
/// meets within [`SHALLOW`] degrees of straight on, and every open face joined to one by edges.
/// A dome split near the height its side's inner wall comes out at keeps one part whole.
///
/// # Errors
/// Those of the tangency test and of listing the edges.
fn under_a_wide_rim(k: &mut Kernel, b: &mut Brep, open: &[FaceId]) -> Result<BTreeSet<FaceId>> {
    let mut found: BTreeSet<FaceId> = smooth_openings(k, b, open, SHALLOW)?
        .into_iter()
        .map(|at| at.open)
        .collect();
    if found.is_empty() {
        return Ok(found);
    }
    let mut joined = Vec::new();
    for e in brep_p1::edges(b, None)? {
        let mut faces = edge::faces(b, e, None)?;
        faces.retain(|f| open.contains(f));
        if faces.len() > 1 {
            joined.push(faces);
        }
    }
    loop {
        let before = found.len();
        for faces in &joined {
            if faces.iter().any(|f| found.contains(f)) {
                found.extend(faces);
            }
        }
        if found.len() == before {
            return Ok(found);
        }
    }
}

/// The corner the wall keeps behind an inside edge of the body, such as a notch's, where the
/// insets of the two faces meet sharply: at the angle `a` between the faces it reaches
/// `1 / sin(a / 2)` walls from the edge, and farther where the edge ends on a leaning face. It
/// ends a wall past a face that closes the notch off inside the body.
///
/// Also the part of an open face a leaning wall covers: at the angle `a` between the two it
/// reaches `1 / sin a` walls from their edge ([`rims`], and for a plane that leans away under a
/// flat open face [`sharp_corners`] itself, with the corner where a third face joins, which lies
/// in the angle between the two planes or behind both).
struct SharpCorner {
    /// The edge, for a corner all along it; else the corner is about `at`.
    edge: Option<EdgeId>,
    /// A point of the edge.
    at: Point3,
    /// How far it reaches, [`CORNER_MARGIN`] included.
    reach: f64,
    /// The two faces, where both are planes, and the planes closing the notch off, or the one
    /// face beside an open one: a point on each and the direction into the body square to it.
    planes: Vec<(Point3, Vec3)>,
}

impl SharpCorner {
    /// Whether `p` can lie in the corner, whose wall is `wall` thick: near enough, and less
    /// than a wall behind each of the planes.
    fn may_hold(&self, k: &Kernel, b: &Brep, p: Point3, wall: f64) -> Result<bool> {
        let behind = |&(on, n): &(Point3, Vec3)| n.dot(p - on) < CORNER_MARGIN * wall;
        if !self.planes.iter().all(behind) {
            return Ok(false);
        }
        if (p - self.at).length() <= self.reach {
            return Ok(true);
        }
        let Some(e) = self.edge else {
            return Ok(false);
        };
        Ok(closest_point(k, b, e, p)?.is_none_or(|c| c.distance <= self.reach))
    }
}

/// How far, in walls, the insets of two faces and of a third one reach from the point the three
/// meet at: the faces' directions into the body `m`, the third left where it is if it is `open`.
/// `None` where the third gives the corner no end of its own.
fn corner_reach(m: [Vec3; 3], open: bool) -> Option<f64> {
    let [a, b, c] = m;
    let along = a.cross(b);
    let det = along.dot(c);
    if det.abs() < 1e-6 {
        return None;
    }
    let third = if open { 0.0 } else { 1.0 };
    Some((b.cross(c) + c.cross(a) + along * third).length() / det.abs())
}

/// Where a wall that leans over an open face, or away under it, covers more of it than
/// [`CLEAR_OF_WALLS`] ([`SharpCorner`]): meeting the face at the angle `a`, its inner side comes
/// out `1 / sin a` walls in. A loft to a circle moved sideways leans on one side only, so each
/// point of the edge `e` is told by itself: `wall_use` and `open_use` are its uses by the two
/// faces, and `wall` is how thick the wall is.
///
/// # Errors
/// Those of evaluating the faces at the edge.
fn rims(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    [wall_use, open_use]: [EdgeuseId; 2],
    wall: f64,
) -> Result<Vec<SharpCorner>> {
    let ivl = b.edge(e)?.interval;
    let mut found = Vec::new();
    for i in 0..RIM_STATIONS {
        let t = ivl.evaluate(f64::from(i) / f64::from(RIM_STATIONS - 1));
        let (Some((at, inward, _)), Some((_, _, into))) =
            (side_at(k, b, wall_use, t)?, side_at(k, b, open_use, t)?)
        else {
            continue;
        };
        let lean = inward.dot(into);
        if lean > EFF_ZERO_SQRT && CORNER_MARGIN >= CLEAR_OF_WALLS * lean {
            found.push(SharpCorner {
                edge: Some(e),
                at,
                reach: CORNER_MARGIN * wall / lean,
                planes: vec![(at, inward)],
            });
        }
    }
    Ok(found)
}

/// A face at a point of one of its edges: the point, the direction into the body square to the
/// face, and the one into the face square to the edge.
type SideAt = (Point3, Vec3, Vec3);

/// The face of the edge use `eu` at `t` of its edge ([`SideAt`]).
fn side_at(k: &Kernel, b: &mut Brep, eu: EdgeuseId, t: f64) -> Result<Option<SideAt>> {
    let r = evaluate_binormal(k, b, eu, t, false, &BinormalOptions::default())?;
    let unit = |v: Vec3| v.length_and_unit().map(|(_, u)| u);
    Ok(unit(r.face_normal)
        .zip(unit(r.binormal))
        .map(|(n, into)| (r.point, -n, into)))
}

/// The corners of the solid `b`, shelled `wall` with the faces `open` left out, that reach
/// `least` walls or farther ([`SharpCorner`]), and the [`rims`] of any wall that reach
/// [`CLEAR_OF_WALLS`].
///
/// # Errors
/// Those of the topology and of evaluating the faces at their edges.
fn sharp_corners(
    k: &Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
    least: f64,
) -> Result<Vec<SharpCorner>> {
    /// An inside edge, whether both its faces are planes, and the two at points along it.
    type Inside = (EdgeId, bool, Vec<(SideAt, SideAt)>);
    /// The edge of a plane that leans away under an open one, and the two at points along it.
    type Leaning = (EdgeId, Vec<(SideAt, SideAt)>);
    // every face at the ends of its edges, whether it is open and whether it is a plane
    let mut ends: Vec<(Point3, Vec3, bool, bool)> = Vec::new();
    let mut inside: Vec<Inside> = Vec::new();
    let mut leaning: Vec<Leaning> = Vec::new();
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    for f in brep_p1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let (is_open, is_plane) = (open.contains(&f), is_on_a_plane(b, f)?);
        let Some(fu) = outer_faceuse(b, f)? else {
            continue;
        };
        for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
            for eu in loopuse::edgeuses(b, lu, None, None)? {
                let Some(e) = eu1::edge(b, eu)? else {
                    continue;
                };
                let ivl = b.edge(e)?.interval;
                let stations = [0.0, 0.5, 1.0].map(|s| ivl.evaluate(s));
                for t in [stations[0], stations[2]] {
                    if let Some((p, m, _)) = side_at(k, b, eu, t)? {
                        ends.push((p, m, is_open, is_plane));
                    }
                }
                let Some(other) = eu1::radial(b, eu)? else {
                    continue;
                };
                let Some(g) = eu1::face(b, other)? else {
                    continue;
                };
                if is_open || g == f {
                    continue;
                }
                if open.contains(&g) {
                    found.extend(rims(k, b, e, [eu, other], wall)?);
                    if is_plane && is_on_a_plane(b, g)? {
                        let mut pairs = Vec::new();
                        for t in stations {
                            let (one, two) = (side_at(k, b, eu, t)?, side_at(k, b, other, t)?);
                            // the open face runs on over material the plane leans away under
                            pairs.extend(one.zip(two).filter(|(one, two)| {
                                one.1.dot(two.2) > EFF_ZERO_SQRT
                                    && two.1.dot(one.2) > EFF_ZERO_SQRT
                                    && one.2.dot(two.2) < -EFF_ZERO_SQRT
                            }));
                        }
                        leaning.push((e, pairs));
                    }
                    continue;
                }
                if !seen.insert(e) {
                    continue;
                }
                let mut pairs = Vec::new();
                for t in stations {
                    let (one, two) = (side_at(k, b, eu, t)?, side_at(k, b, other, t)?);
                    pairs.extend(one.zip(two).filter(|(one, two)| {
                        // each face runs on outside the other: an inside edge
                        one.1.dot(two.2) < -EFF_ZERO_SQRT && two.1.dot(one.2) < -EFF_ZERO_SQRT
                    }));
                }
                if !pairs.is_empty() {
                    inside.push((e, is_plane && is_on_a_plane(b, g)?, pairs));
                }
            }
        }
    }
    let near = 10.0 * b.tolerance();
    let mut keep = |edge, at: Point3, reach: f64, planes: &[(Point3, Vec3)]| {
        let reach = CORNER_MARGIN * reach;
        if reach >= least {
            found.push(SharpCorner {
                edge,
                at,
                reach: reach * wall,
                planes: planes.to_vec(),
            });
        }
    };
    for (e, flat, pairs) in &inside {
        k.check_cancelled(OP)?;
        let mut planes = Vec::new();
        for (one, two) in pairs.iter().filter(|_| *flat).take(1) {
            planes.extend([(one.0, one.1), (two.0, two.1)]);
        }
        // a plane at an end of the edge that the edge runs away from on the outside of the body
        for (one, _) in pairs {
            for &(at, m, _, _) in ends.iter().filter(|end| !end.2 && end.3) {
                let before = |(other, _): &(SideAt, SideAt)| m.dot(other.0 - at) < -near;
                if (at - one.0).length() <= near && pairs.iter().any(before) {
                    planes.push((at, m));
                }
            }
        }
        for (one, two) in pairs {
            // the directions into the faces, at the angle `a`, end `2 sin(a / 2)` apart
            keep(Some(*e), one.0, 2.0 / (one.2 - two.2).length(), &planes);
            for &(at, m, open, _) in &ends {
                if (at - one.0).length() <= near {
                    if let Some(reach) = corner_reach([one.1, two.1, m], open) {
                        keep(None, one.0, reach, &planes);
                    }
                }
            }
        }
    }
    for (e, pairs) in &leaning {
        k.check_cancelled(OP)?;
        for (one, two) in pairs {
            let plane = [(one.0, one.1)];
            keep(Some(*e), one.0, 1.0 / one.1.dot(two.2), &plane);
            // where it meets the inset of a third face, on the open one
            for &(at, m, is_open, flat) in &ends {
                if is_open || (at - one.0).length() > near {
                    continue;
                }
                let Some(reach) = corner_reach([one.1, m, two.1], true) else {
                    continue;
                };
                // The corner can reach far where the two run nearly along each other, and is
                // narrow then. Where the edge runs on outside the third plane, it is the part
                // less than a wall behind both; else it lies in the angle between the two.
                let mut planes = plane.to_vec();
                if flat && pairs.iter().any(|(other, _)| m.dot(other.0 - at) < -near) {
                    planes.push((at, m));
                } else if flat {
                    let not_outside = |n: Vec3| (at + n * (CORNER_MARGIN * wall - near), -n);
                    planes.extend([not_outside(one.1), not_outside(m)]);
                }
                keep(None, one.0, reach, &planes);
            }
        }
    }
    Ok(found)
}

/// (not upstream, solidcraft#37404) Whether the inward shell `made` of the solid `b` left one of
/// the faces `open` closed where the wall leaves room for an opening: the face has points
/// [`CLEAR_OF_WALLS`] walls or more from every offset face, and each of them sampled still lies on
/// `made`. The hollow behind that face was lost on the way, though what is left is a sound solid.
/// Faces [`under_a_wide_rim`] are not judged, and points in a [`SharpCorner`] of the wall, or
/// under the rim of one that leans ([`rims`]), show nothing. Nor are those of `staying`, which the
/// hollow is proved not to reach (`closed_short`).
///
/// One sample off `made` is enough to count a face as opened, so a hollow only partly lost
/// behind it is not seen ([`opening_partly_lost`]).
///
/// Samples as [`shell_wall_room`]'s, over the face's parameter domain. The domain can be far
/// wider than the outline of a face on a plane: where none of them is clear of the walls, lines
/// across the outline are asked. `false` is no claim that the hollow is whole.
///
/// # Errors
/// Those of the classifications, evaluations and closest-point solves but operation failures,
/// whose samples and faces are skipped.
pub(crate) fn opening_lost(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    staying: &[FaceId],
    wall: f64,
) -> Result<bool> {
    closed_over(k, b, made, [open, staying], wall, false)
}

/// (not upstream, solidcraft#38534) [`opening_lost`], of any part of an open face: whether one of
/// the samples that lies over the hollow is still on `made`. It sees one piece of a hollow lost
/// where another piece opens the same face.
///
/// Every line across the outline of a face on a plane is asked too, in more than one place
/// ([`LINE_PARTS`]), and [`CLEAR_OF_PLANES`] walls are enough where no curved face is near. A
/// piece the wall leaves no such point over, or that lies between the lines, is not seen.
///
/// # Errors
/// Those of [`opening_lost`].
pub(crate) fn opening_partly_lost(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    staying: &[FaceId],
    wall: f64,
) -> Result<bool> {
    closed_over(k, b, made, [open, staying], wall, true)
}

/// Whether face `f` lies on a plane.
fn is_on_a_plane(b: &Brep, f: FaceId) -> Result<bool> {
    let surface = b.face(f)?.surface.as_ref();
    Ok(surface.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))))
}

/// Points of the open face `f`, on a plane, inside its trims: at `parts` of every stretch of
/// lines across its outline's box. None where the lines cannot be classified.
fn across_its_outline(k: &Kernel, b: &Brep, f: FaceId, parts: &[f64]) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    let domain = b.face(f)?.uv_domain;
    if !narrow_to_outline(k, &mut probe, f, domain)? {
        return Ok(points);
    }
    for &part in parts {
        k.check_cancelled(OP)?;
        points.extend(
            native_failure(interior_line_samples(k, &mut probe, f, part))?
                .into_iter()
                .flatten(),
        );
    }
    points.truncate(MAX_SAMPLES);
    Ok(points)
}

/// [`opening_lost`], or with `partly` [`opening_partly_lost`].
fn closed_over(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    [open, staying]: [&[FaceId]; 2],
    wall: f64,
    partly: bool,
) -> Result<bool> {
    if open.is_empty() || !is_manifold_solid(b)? {
        return Ok(false);
    }
    let (mut walls, mut curved) = (FaceSet::new(), FaceSet::new());
    for f in brep_p1::faces(b, None)? {
        if open.contains(&f) {
            continue;
        }
        if !walls.add(k, b, f)? || partly && !is_on_a_plane(b, f)? && !curved.add(k, b, f)? {
            return Ok(false);
        }
    }
    if walls.faces.is_empty() {
        return Ok(false);
    }
    let mut samples: Vec<(Point3, Vec3, usize)> = Vec::new();
    // the classifications may make UV trims on the body they read
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    for (i, &f) in open.iter().enumerate() {
        let domain = probe.face(f)?.uv_domain;
        sample_wall(k, &mut probe, f, domain, 1.0, i, &mut samples)?;
    }
    let wide = match under_a_wide_rim(k, &mut probe, open) {
        Ok(wide) => wide,
        Err(e) if e.is_operation_failure() => return Ok(false),
        Err(e) => return Err(e),
    };
    let query = BrepQuery::of_brep(&probe);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut probe, &identity, None)?;
    let mut result = made.clone_standing_for_self_keeping_definitions()?;
    let result_query = BrepQuery::of_brep(&result);
    let result_identity = result_query.effective_identity();
    let on = 10.0 * made.tolerance().max(b.tolerance());
    let clear = CLEAR_OF_WALLS * wall;
    // (off the walls' insets by more than a point on `made` can be off it)
    let clear_of_planes = (CLEAR_OF_PLANES * wall).max(wall + 2.0 * on);
    let mut near = Vec::new();
    for f in brep_p1::faces(made, None)? {
        let bx = match face_bounding_box(k, made, f, false) {
            Ok(bx) => bx,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        near.push((f, (bx.min(), bx.max()), None::<Shape>));
    }
    let result_objects = LiveBrepObjects::new(&mut result, &result_identity, None)?;
    let mut corners: Option<Vec<SharpCorner>> = None;
    for (i, &face) in open.iter().enumerate() {
        if wide.contains(&face) || staying.contains(&face) {
            continue;
        }
        let flat = is_on_a_plane(b, face)?;
        let mut closed = Vec::new();
        let mut opened = false;
        let mut points: Vec<Point3> = samples.iter().filter(|s| s.2 == i).map(|s| s.0).collect();
        if flat && partly {
            points.extend(across_its_outline(k, b, face, &LINE_PARTS)?);
        } else if flat {
            let mut any = false;
            for &p in &points {
                any = any || walls.clear_of(k, &objects, p, clear, usize::MAX)?;
            }
            if !any {
                points = across_its_outline(k, b, face, &[0.5])?;
            }
        }
        for p in points {
            k.check_cancelled(OP)?;
            let mut judged = walls.clear_of(k, &objects, p, clear, usize::MAX)?;
            if !judged && partly && flat {
                // (an empty set answers no point as clear)
                judged = walls.clear_of(k, &objects, p, clear_of_planes, usize::MAX)?
                    && (curved.faces.is_empty()
                        || curved.clear_of(k, &objects, p, clear, usize::MAX)?);
            }
            if !judged {
                continue;
            }
            let mut touches = false;
            for (f, bx, shape) in &mut near {
                if touches || box_distance(bx, p) > on {
                    continue;
                }
                if shape.is_none() {
                    *shape = match Shape::new(k, &(ONE, made), &[], &[(ONE, *f)], &[], &[]) {
                        Ok(s) => Some(s),
                        Err(e) if e.is_operation_failure() => return Ok(false),
                        Err(e) => return Err(e),
                    };
                }
                let Some(shape) = shape.as_ref() else {
                    continue;
                };
                match face_closest_point_in_shape(k, shape, &result_objects, (ONE, *f), p) {
                    Ok(c) => touches = c.distance <= on,
                    Err(e) if e.is_operation_failure() => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
            if touches {
                closed.push(p);
                continue;
            }
            opened = true;
            if !partly {
                break;
            }
        }
        if closed.is_empty() || opened && !partly {
            continue;
        }
        if corners.is_none() {
            let mut read = b.clone_standing_for_self_keeping_definitions()?;
            let least = if partly {
                CLEAR_OF_PLANES
            } else {
                CLEAR_OF_WALLS
            };
            corners = match sharp_corners(k, &mut read, open, wall, least) {
                Ok(found) => Some(found),
                Err(e) if e.is_operation_failure() => return Ok(false),
                Err(e) => return Err(e),
            };
        }
        for p in closed {
            let mut held = false;
            for corner in corners.iter().flatten() {
                held = match corner.may_hold(k, b, p, wall) {
                    Ok(held) => held,
                    Err(e) if e.is_operation_failure() => true,
                    Err(e) => return Err(e),
                };
                if held {
                    break;
                }
            }
            if !held {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#13704) Whether the hollow `cavity` of the inset by `wall` of `b` has
/// the point `end` on its boundary, where the inset of the faces `round` ends; or whether another
/// face of `b` that is not in `open` is as near to that point as the wall, and may end the hollow
/// before it. `false` where the faces cannot be measured.
///
/// # Errors
/// Those of the closest-point solves but operation failures.
pub(super) fn hollow_ends_at(
    k: &mut Kernel,
    b: &Brep,
    cavity: &Brep,
    [open, round]: [&[FaceId]; 2],
    end: Point3,
    wall: f64,
) -> Result<bool> {
    let on = RESOLUTION * cavity.tolerance().max(b.tolerance());
    let mut clear = |b: &Brep, leave: [&[FaceId]; 2], h: f64| -> Result<Option<bool>> {
        let mut set = FaceSet::new();
        for f in brep_p1::faces(b, None)? {
            k.check_cancelled(OP)?;
            if !leave.iter().any(|l| l.contains(&f)) && !set.add(k, b, f)? {
                return Ok(None);
            }
        }
        if set.faces.is_empty() {
            return Ok(Some(true));
        }
        let mut read = b.clone_standing_for_self_keeping_definitions()?;
        let query = BrepQuery::of_brep(&read);
        let identity = query.effective_identity();
        let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
        set.clear_of(k, &objects, end, h, usize::MAX).map(Some)
    };
    Ok(match clear(b, [open, round], wall + on)? {
        None => false,
        Some(false) => true,
        Some(true) => clear(cavity, [&[], &[]], on)? == Some(false),
    })
}

/// (not upstream, solidcraft#37233) Whether the inward shell `made` of the solid `b`, the faces
/// `open` open, has a hollow, and one that nowhere comes nearer than `wall` to a face of `b` that
/// is not open. A hollow has sharp corners, so each of its points is the wall or more from all
/// of them. Where a wall of it is cut in the wrong place, the piece too many ends nearer.
///
/// Where a wall runs smoothly into an open face, as a round into an open side, or turns outward
/// from it, as the floor of a slot whose end is open, the hollow ends square to the open face along
/// their common edge ([`square_rims`]). So a point of the hollow whose nearest point on a wall is
/// on such an edge may be nearer.
///
/// Tested from both sides at the ends, the middle and the quarters of the edges: of every face
/// of `made` that is not on `b` (and at a point inside it) to the faces of `b`, and of those to
/// the hollow's. The point inside a face on a plane is looked for over its outline's box: a
/// sliver of a wide parameter domain lies between the lines across the domain. `false` where one
/// of them cannot be measured.
///
/// # Errors
/// Those of the evaluations and closest-point solves but operation failures.
pub(crate) fn wall_kept(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    wall_kept_at(k, b, made, open, wall, None)
}

/// (not upstream, solidcraft#46038) [`wall_kept`], with the edges of the hollow tested at places
/// about [`CLOSE`] of the wall apart, up to [`MOST_PARTS`] parts an edge. A hole's wall grows
/// in the inset, and the piece of a hollow that runs on into it can lie between two quarters of an
/// edge. Such a piece bounded by a round of radius `r + wall` and no wider than `h` is at most
/// `h² / (8 (r + wall))` deep, so what places that close miss is less than a 2000th of the wall.
///
/// # Errors
/// Those of [`wall_kept`].
pub(crate) fn wall_kept_closely(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    wall_kept_at(k, b, made, open, wall, Some(CLOSE * wall))
}

/// How far apart, in walls, [`wall_kept_closely`] tests the edges of a hollow.
const CLOSE: f64 = 0.0625;

/// The most parts of an edge that [`wall_kept_closely`] tests.
const MOST_PARTS: u32 = 256;

/// [`wall_kept`], with the edges of the hollow tested at places about `apart` from each other too, where
/// it is given.
fn wall_kept_at(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
    apart: Option<f64>,
) -> Result<bool> {
    let (mut all, mut walls) = (FaceSet::new(), FaceSet::new());
    for f in brep_p1::faces(b, None)? {
        if !all.add(k, b, f)? || !open.contains(&f) && !walls.add(k, b, f)? {
            return Ok(false);
        }
    }
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let mut rims = match square_rims(k, &mut read, open) {
        Ok(found) => found,
        Err(e) if e.is_operation_failure() => return Ok(false),
        Err(e) => return Err(e),
    };
    // (solidcraft#41714) Past a ledge narrower than the wall the hollow opens over the ledge's
    // whole width, so it is as near as that to the side that turns down there, at its edge
    for ledge in rims.iter().map(|rim| rim.0).collect::<BTreeSet<_>>() {
        let sides = match narrow_ledge_sides(k, &mut read, ledge, open, wall) {
            Ok(sides) => sides,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        for (side, e) in sides {
            rims.push((side, e));
            // a wall that meets that edge at an end of it is as near there as the side is
            let ends = [edge::start_vertex(&read, e)?, edge::end_vertex(&read, e)?];
            for v in ends.into_iter().flatten() {
                rims.extend(vertex::faces(&read, v)?.into_iter().map(|f| (f, e)));
            }
        }
    }
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    let mut result = made.clone_standing_for_self_keeping_definitions()?;
    // (a copy of its own: the closest points below are solved on the whole domains)
    let mut narrowed = made.clone_standing_for_self_keeping_definitions()?;
    let on = RESOLUTION * made.tolerance().max(b.tolerance());
    let mut hollow = FaceSet::new();
    for f in brep_p1::faces(made, None)? {
        k.check_cancelled(OP)?;
        if is_on_a_plane(made, f)? {
            let domain = made.face(f)?.uv_domain;
            narrow_to_outline(k, &mut narrowed, f, domain)?;
        }
        let inside = match calculate_an_internal_point(k, &mut narrowed, f) {
            Ok(p) => p,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        if !all.clear_of(k, &objects, inside, on, usize::MAX)? {
            continue;
        }
        let mut points = edge_points(k, made, f)?;
        if let Some(apart) = apart {
            points.extend(close_points(k, made, f, apart)?);
        }
        points.push(inside);
        for p in points {
            k.check_cancelled(OP)?;
            if walls.clear_of(k, &objects, p, wall - on, usize::MAX)? {
                continue;
            }
            if !walls.thin_out(k, b, &objects, p, wall - on, &rims, on)? {
                return Ok(false);
            }
        }
        if !hollow.add(k, made, f)? {
            return Ok(false);
        }
    }
    if hollow.faces.is_empty() {
        return Ok(false);
    }
    let result_query = BrepQuery::of_brep(&result);
    let result_identity = result_query.effective_identity();
    let result_objects = LiveBrepObjects::new(&mut result, &result_identity, None)?;
    for &f in &walls.faces {
        for p in edge_points(k, b, f)? {
            k.check_cancelled(OP)?;
            // (a point of an edge the opening shares is a point of the wall like any other)
            if hollow.clear_of(k, &result_objects, p, wall - on, usize::MAX)? {
                continue;
            }
            let near = hollow.nearer_than(k, &result_objects, p, wall - on)?;
            if near.is_empty() {
                return Ok(false);
            }
            for (_, q) in near {
                if !walls.thin_out(k, b, &objects, q, wall - on, &rims, on)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// (not upstream, solidcraft#43318) Whether the hollow of the inward shell `made` of the solid `b`
/// comes nowhere nearer than `wall` to the face `post` on `post`'s own side of `openings`, the
/// planes (a point and the normal, either way) of the open faces it stands on.
///
/// A hollow opens over the whole of an open face, so under a post that stands on one it ends at
/// the post's foot, where [`wall_kept`] finds no wall at all. On the post's side of that plane
/// only the post itself has a hollow, and there its wall is as thick as any other. Tested at the
/// points [`wall_kept`] tests from the hollow's side. `false` where they cannot be measured.
///
/// # Errors
/// Those of the evaluations and closest-point solves but operation failures.
pub(crate) fn post_wall_kept(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    post: FaceId,
    openings: &[(Point3, Vec3)],
    wall: f64,
) -> Result<bool> {
    let (mut all, mut walls) = (FaceSet::new(), FaceSet::new());
    for f in brep_p1::faces(b, None)? {
        if !all.add(k, b, f)? {
            return Ok(false);
        }
    }
    if !walls.add(k, b, post)? {
        return Ok(false);
    }
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let stands = match calculate_an_internal_point(k, &mut read, post) {
        Ok(p) => p,
        Err(e) if e.is_operation_failure() => return Ok(false),
        Err(e) => return Err(e),
    };
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    let mut result = made.clone_standing_for_self_keeping_definitions()?;
    let on = RESOLUTION * made.tolerance().max(b.tolerance());
    for f in brep_p1::faces(made, None)? {
        k.check_cancelled(OP)?;
        let inside = match calculate_an_internal_point(k, &mut result, f) {
            Ok(p) => p,
            Err(e) if e.is_operation_failure() => return Ok(false),
            Err(e) => return Err(e),
        };
        if !all.clear_of(k, &objects, inside, on, usize::MAX)? {
            continue;
        }
        let mut points = edge_points(k, made, f)?;
        points.push(inside);
        for p in points {
            let beside = openings.iter().all(|&(at, n)| {
                let side = (stands - at).dot(n);
                (p - at).dot(n) * side.signum() > on
            });
            if beside && !walls.clear_of(k, &objects, p, wall - on, usize::MAX)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The sine of the turn up to which [`square_rims`] takes a wall as running smoothly into an open
/// face, 0.1 degrees.
const SMOOTH_RIM: f64 = 1.745e-3;

/// The edges a wall of the solid `b` shares with one of the faces `open` without running to the
/// inner side of it: past them the inset of the wall has nothing to meet, and the hollow opens
/// square to the open face. Each edge with its wall.
///
/// # Errors
/// Those of the topology and of evaluating the faces at their edges.
fn square_rims(k: &Kernel, b: &mut Brep, open: &[FaceId]) -> Result<Vec<(FaceId, EdgeId)>> {
    let mut found = Vec::new();
    for e in brep_p1::edges(b, None)? {
        k.check_cancelled(OP)?;
        // the uses of the edge on the outer sides of its faces
        let (mut of_walls, mut of_open) = (Vec::new(), Vec::new());
        for u in edge::edgeuses(b, e, None, None)? {
            let (Some(f), on) = (eu1::face(b, u)?, eu1::faceuse(b, u)?) else {
                continue;
            };
            if on.is_some() && on == outer_faceuse(b, f)? {
                if open.contains(&f) {
                    of_open.push(u);
                } else {
                    of_walls.push((f, u));
                }
            }
        }
        let ivl = b.edge(e)?.interval;
        for &(f, wall_use) in &of_walls {
            for &open_use in &of_open {
                let mut square = true;
                for part in [0.05, 0.5, 0.95] {
                    let t = ivl.evaluate(part);
                    square &= match (side_at(k, b, wall_use, t)?, side_at(k, b, open_use, t)?) {
                        (Some((_, _, along_wall)), Some((_, inward, _))) => {
                            along_wall.dot(inward) <= SMOOTH_RIM
                        }
                        _ => false,
                    };
                }
                if square {
                    found.push((f, e));
                }
            }
        }
    }
    Ok(found)
}

/// The ends, the middle and the quarters of every edge of face `f` that has a curve.
fn edge_points(k: &Kernel, b: &Brep, f: FaceId) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for e in face_edges(b, f)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let span = edge::interval(b, e)?;
        for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
            points.push(curve.evaluate_point(k, span.evaluate(part))?);
        }
    }
    Ok(points)
}

/// Places along every edge of face `f` that has a curve, about `apart` from each other by the edge's
/// length as its quarters' chords give it, in [`MOST_PARTS`] parts at most.
fn close_points(k: &Kernel, b: &Brep, f: FaceId, apart: f64) -> Result<Vec<Point3>> {
    /// A half circle is less than 1.03 times as long as the chords of its quarters.
    const LONGER: f64 = 1.1;
    let mut points = Vec::new();
    for e in face_edges(b, f)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let span = edge::interval(b, e)?;
        let (mut length, mut before) = (0.0, None::<Point3>);
        for part in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let at = curve.evaluate_point(k, span.evaluate(part))?;
            length += before.map_or(0.0, |p| p.distance(at));
            before = Some(at);
        }
        let wanted = LONGER * length / apart;
        let parts = (1..MOST_PARTS)
            .find(|&n| f64::from(n) >= wanted)
            .unwrap_or(MOST_PARTS);
        for i in 1..parts {
            let part = f64::from(i) / f64::from(parts);
            points.push(curve.evaluate_point(k, span.evaluate(part))?);
        }
    }
    Ok(points)
}

/// How far, in walls, [`behind_dropped_pieces`] steps off a dropped piece into the hollow it bounded.
const INTO_THE_HOLLOW: f64 = 0.01;

/// Points of face `f` of a merged inset, for [`behind_dropped_pieces`]: one inside it, and those
/// halfway from it to the middles of its edges. On a plane these lie on the face's plane, though
/// not always in the face. Empty where the face gives none.
///
/// # Errors
/// Those of the evaluations but operation failures.
pub(crate) fn piece_points(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<Point3>> {
    let inside = match calculate_an_internal_point(k, b, f) {
        Ok(p) => p,
        Err(e) if e.is_operation_failure() => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut points = vec![inside];
    for e in face_edges(b, f)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
        points.push(inside + (middle - inside) * 0.5);
    }
    Ok(points)
}

/// (not upstream, solidcraft#32440) Points of the solid `b` just behind the `dropped` ones, the
/// points of faces a merged inset by `wall` made and did not keep: of those that lie the wall from
/// the nearest face but the `open` ones, with room for the hollow behind them. Such a piece can
/// have bounded a pocket of the hollow that did not close and was left solid. The caller proves
/// it (`cavity::solid_where_hollow`): these are only the places to
/// look at.
///
/// # Errors
/// Those of the closest-point solves and the cancel token.
pub(crate) fn behind_dropped_pieces(
    k: &mut Kernel,
    b: &Brep,
    dropped: &[Point3],
    open: &[FaceId],
    wall: f64,
) -> Result<Vec<Point3>> {
    let mut found = Vec::new();
    let mut walls = FaceSet::new();
    for f in brep_p1::faces(b, None)? {
        if dropped.is_empty() || !open.contains(&f) && !walls.add(k, b, f)? {
            return Ok(found);
        }
    }
    let on = RESOLUTION * b.tolerance();
    let into = INTO_THE_HOLLOW * wall;
    if walls.faces.is_empty() || into <= 2.0 * on {
        return Ok(found);
    }
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    for &p in dropped {
        k.check_cancelled(OP)?;
        if !walls.clear_of(k, &objects, p, wall - on, usize::MAX)? {
            continue;
        }
        let (away, Some(foot)) = walls.nearest(k, &objects, p)? else {
            continue;
        };
        if away > wall + on {
            continue;
        }
        let behind = p + (p - foot) * (into / away);
        if walls.clear_of(k, &objects, behind, wall + into - on, usize::MAX)? {
            found.push(behind);
        }
    }
    Ok(found)
}

/// A wall a shell left thicker than asked, under a feature it kept solid
/// ([`thicker_under_a_cap`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThickWall {
    /// The point of the hollow's wall where the wall was measured.
    pub at: Point3,
    /// The point of the feature nearest to it.
    pub outside: Point3,
    /// How far apart the hollow and the outside of the body are there.
    pub thickness: f64,
}

/// Where taking the feature `feature` off `b` leaves the wall under it thickest, when that is
/// thicker than asked, `None` when no such place is found (solidcraft#36479): `base` is `b`
/// without the feature, closed by the faces `caps` over its footprint. The hollow of `base` ends `wall` under a cap, as if the outside were there. That
/// is the hollow of `b` only under a footprint no wider than two walls, where the walls of the
/// feature's own sides meet. Under a wider one the hollow rises into the feature.
///
/// Shown by a point of a cap farther than the wall from every face of `b` but the feature's
/// (the footprint's rim, where the face the feature stands on ends), with the point `wall`
/// under it farther than the wall from every face of `b`: the hollow of `b` reaches past the
/// hollow of `base` there. "Farther" is by the larger of [`RESOLUTION`] tolerances and a
/// thousandth of the wall, as in [`feature_wall_room`]. The points are samples of the caps,
/// each moved along its cap away from the nearest of those faces, and the thickest place met
/// is the one given.
///
/// The faces `open` of a shell are no outside of its walls: the hollow goes on through them, so
/// neither distance is measured to one (solidcraft#43217: a tank's floor was left as high above its
/// straight side as the wall is thick, with no message, where the opening was near). Where one is
/// nearer to the cap than the wall, the point under the cap can lie past it, outside the body. The
/// opening's nearest point is asked instead: `base` leaves it solid, as it is nearer to the cap than
/// the wall.
///
/// A second point is asked on the way there: the first one past the wall from the feature's own
/// faces. `base` leaves it solid too, and a round's rim can be near the point `wall` under the cap
/// but not near this one.
///
/// A search, not a proof: `None` is no claim, and the wall can be thicker
/// still elsewhere.
///
/// # Errors
/// Those of the classifications, evaluations and closest-point solves but operation failures,
/// whose samples and faces are skipped.
pub(crate) fn thicker_under_a_cap(
    k: &mut Kernel,
    b: &Brep,
    feature: &[FaceId],
    base: &Brep,
    caps: &[FaceId],
    open: &[FaceId],
    wall: f64,
) -> Result<Option<ThickWall>> {
    let tol = b.tolerance();
    let past = Margin::wall_fraction(wall, tol).found;
    let (mut own, mut rest, mut openings) = (FaceSet::new(), FaceSet::new(), FaceSet::new());
    for f in brep_p1::faces(b, None)? {
        let set = if feature.contains(&f) {
            &mut own
        } else if open.contains(&f) {
            &mut openings
        } else {
            &mut rest
        };
        if !set.add(k, b, f)? {
            return Ok(None);
        }
    }
    let mut samples: Vec<(Point3, Vec3, usize)> = Vec::new();
    // the classifications may make UV trims on the body they read
    let mut probe = base.clone_standing_for_self_keeping_definitions()?;
    for &f in caps {
        let Some(fu) = outer_faceuse(&probe, f)? else {
            continue;
        };
        let inward = if probe.faceuse(fu)?.orientation == OrientType::Same {
            -1.0
        } else {
            1.0
        };
        let domain = probe.face(f)?.uv_domain;
        let first = samples.len();
        sample_wall(k, &mut probe, f, domain, inward, 0, &mut samples)?;
        if samples.len() == first {
            sample_planar_trim(k, &probe, f, domain, inward, 0, &mut samples)?;
        }
    }
    // the closest-point solves read the body through a mutable view; its ids are `b`'s
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    let k: &Kernel = k;
    let mut found: Option<ThickWall> = None;
    for (mut at, inward, _) in samples {
        k.check_cancelled(OP)?;
        let (mut d, mut rim) = rest.nearest(k, &objects, at)?;
        let mut stride = 0.9;
        for _ in 0..STEPS {
            if d >= past {
                let opening = openings.nearest(k, &objects, at)?;
                let under = match opening {
                    (away, Some(on_opening)) if away < wall => on_opening,
                    _ => at + inward * wall,
                };
                // (and the first place past the wall, by its margin again)
                let first = 2.0 * past - wall - own.nearest(k, &objects, at)?.0;
                let near =
                    (first > 0.0 && first < wall.min(opening.0)).then(|| at + inward * first);
                for place in [Some(under), near].into_iter().flatten() {
                    let (up, outside) = own.nearest(k, &objects, place)?;
                    let thickness = up.min(rest.nearest(k, &objects, place)?.0);
                    let thickest = found.map_or(past, |w| w.thickness);
                    if let Some(outside) = outside.filter(|_| thickness >= thickest) {
                        found = Some(ThickWall {
                            at: place,
                            outside,
                            thickness,
                        });
                    }
                }
            }
            let Some(from) = rim.filter(|_| d.is_finite()) else {
                break;
            };
            let away = at - from;
            let Some((_, along)) = (away - inward * inward.dot(away)).length_and_unit() else {
                break;
            };
            // shorter than the distance to the rim, so the point stays over the cap
            let next = at + along * (stride * d);
            let (dn, rn) = rest.nearest(k, &objects, next)?;
            if above(dn, d + 1e-9 * d) {
                (at, d, rim) = (next, dn, rn);
            } else {
                stride *= 0.5;
                if stride * d < 0.1 * tol {
                    break;
                }
            }
        }
    }
    Ok(found)
}

/// [`shell_wall_room`] for a body its caller has proved a valid solid facing out
/// ([`is_outward_solid`] answered true, or a proof that stands in for it) and not changed
/// since, so it does not prove the orientation again. With no open faces, the minimum witness
/// ball diameter is the body's zone tolerance, the resolution at which the kernel separates
/// vertices. The constructed shell still has to pass the result checks.
///
/// # Errors
/// As [`shell_wall_room`], but for the solid test's.
pub fn shell_wall_room_of_proved(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<WallRoom> {
    let margin = if open.is_empty() {
        Margin::cavity_width
    } else {
        Margin::resolution
    };
    wall_room(k, b, open, wall, true, None, margin)
}

/// Room behind the selected faces of a face offset on a solid whose orientation the caller
/// takes as given. A planar face can move inward along a thin wall even when the wall is too
/// narrow for the usual first ball of the climb. Its trim can also be small compared to the
/// UV domain of the plane it lies on. The search can steer around a nearby boundary and
/// must certify inward depth from the plane.
///
/// # Errors
/// As [`shell_wall_room_of_proved`].
pub fn face_offset_room_of_proved(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    wall: f64,
) -> Result<WallRoom> {
    let open: Vec<_> = b
        .face_list()
        .iter()
        .copied()
        .filter(|f| !picked.contains(f))
        .collect();
    let planar_face_offset = match picked {
        [face] => b
            .face(*face)?
            .surface
            .as_ref()
            .is_some_and(|surface| matches!(surface.kind(), SurfaceKind::Plane(_)))
            .then_some(*face),
        _ => None,
    };
    wall_room(
        k,
        b,
        &open,
        wall,
        true,
        planar_face_offset,
        Margin::resolution,
    )
}

/// [`shell_wall_room`]; `proved`: the caller has proved `b` a valid solid facing out;
/// `planar_face_offset`: the selected wall of a single inward planar face offset;
/// `margin`: what a witness must show beyond the wall, from the wall and the body's tolerance.
///
/// The search starts from a grid of points on the walls. For a planar face offset that shows no
/// room it starts again from the middles of the trim's own intervals: of a face that covers
/// little of its chart the grid finds no point, or one beside an edge from which no climb gets
/// away (tangency-labs/solidcraft#39955). Not where the body ends before the wall does
/// ([`reaches_past`]): most moves refused are of that kind, and no point shows room there.
/// Where neither search shows room, the answer says what the two reached together
/// ([`not_shown_by_either`]).
fn wall_room(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
    proved: bool,
    planar_face_offset: Option<FaceId>,
    margin: fn(f64, f64) -> Margin,
) -> Result<WallRoom> {
    let found = wall_room_from(k, b, open, wall, proved, planar_face_offset, false, margin)?;
    match (planar_face_offset, &found) {
        (Some(face), WallRoom::NotShown { needs, .. }) if reaches_past(k, b, face, *needs)? => {
            let again = wall_room_from(k, b, open, wall, true, planar_face_offset, true, margin)?;
            Ok(not_shown_by_either(found, again))
        }
        _ => Ok(found),
    }
}

/// `second`, the answer of a second search from other points, with what `first` had reached when
/// neither shows room: the greater depth, and unproved when either search was.
fn not_shown_by_either(first: WallRoom, second: WallRoom) -> WallRoom {
    match (first, second) {
        (
            WallRoom::NotShown {
                deepest: before,
                unproved: unproved_before,
                ..
            },
            WallRoom::NotShown {
                needs,
                deepest,
                unproved,
            },
        ) => WallRoom::NotShown {
            needs,
            deepest: before.into_iter().chain(deepest).reduce(f64::max),
            unproved: unproved_before || unproved,
        },
        (_, second) => second,
    }
}

/// Whether an edge of the body has a point more than `depth` behind the plane of `face`, on
/// the material's side, of those [`edge_points`] takes: a cheap sign of what the search can
/// reach, read from no face, so a dome that alone goes deeper is not seen.
///
/// # Errors
/// Those of the topology queries and the evaluations.
fn reaches_past(k: &Kernel, b: &Brep, face: FaceId, depth: f64) -> Result<bool> {
    let Some(SurfaceKind::Plane(plane)) = b.face(face)?.surface.as_ref().map(Surface::kind) else {
        return Ok(false);
    };
    let Some(fu) = outer_faceuse(b, face)? else {
        return Ok(false);
    };
    let out = plane.position().z_axis();
    let inward = if b.faceuse(fu)?.orientation == OrientType::Same {
        -out
    } else {
        out
    };
    let origin = plane.position().origin();
    for f in brep_p1::faces(b, None)? {
        let points = edge_points(k, b, f)?;
        if points
            .iter()
            .any(|p| above(p.distance_along(origin, inward), depth))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`wall_room`]'s search from one set of points on the walls: the grid's, or `from_trim` the
/// middles of the trim's intervals.
#[allow(clippy::too_many_arguments)] // the room search's own
fn wall_room_from(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    wall: f64,
    proved: bool,
    planar_face_offset: Option<FaceId>,
    from_trim: bool,
    margin: fn(f64, f64) -> Margin,
) -> Result<WallRoom> {
    if !(wall.is_finite() && wall > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a wall is finite and positive",
        ));
    }
    if !is_manifold_solid(b)? {
        return Err(SolidError::invalid_input(
            OP,
            "a wall is offset inside a closed solid",
        ));
    }
    let list = brep_p1::faces(b, None)?;
    for &f in &list {
        let measurable = match b.face(f)?.surface.as_ref() {
            Some(s) => measurable(k, s)?,
            None => false,
        };
        if !measurable {
            return Ok(WallRoom::Unmeasurable { face: f });
        }
    }
    // the inward direction is read off the outer faceuses: they must face out of the
    // material, which manifold topology alone does not say (a body with every face flipped
    // is still manifold, and its volume still positive: the validity check's pointer check
    // is what refuses it)
    if !proved && !is_outward_solid(k, b)? {
        return Err(SolidError::invalid_input(
            OP,
            "a valid closed solid facing out",
        ));
    }
    let tol = b.tolerance();
    let m = margin(wall, tol);
    let min_seed = m.step - wall;
    let initial_seed = min_seed.max(1e3 * tol);
    if !m.step.is_finite() || !initial_seed.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "the room search step must be finite",
        ));
    }
    let not_shown = |deepest: Option<f64>, unproved: bool| WallRoom::NotShown {
        needs: m.found,
        deepest,
        unproved,
    };
    let (mut all, mut walls) = (FaceSet::new(), FaceSet::new());
    for &f in &list {
        if !all.add(k, b, f)? {
            return Ok(not_shown(None, false));
        }
        if !open.contains(&f) && !walls.add(k, b, f)? {
            return Ok(not_shown(None, false));
        }
    }
    if walls.faces.is_empty() {
        return Ok(WallRoom::NoWalls);
    }
    // each sample with its face's index in `all`
    let mut samples: Vec<(Point3, Vec3, usize)> = Vec::new();
    for &f in &walls.faces {
        // (every offset face is in `all`: none first otherwise)
        let own = all.faces.iter().position(|&g| g == f).unwrap_or(usize::MAX);
        let Some(fu) = outer_faceuse(b, f)? else {
            continue;
        };
        let inward = if b.faceuse(fu)?.orientation == OrientType::Same {
            -1.0
        } else {
            1.0
        };
        let dom = b.face(f)?.uv_domain;
        if from_trim {
            sample_planar_trim(k, b, f, dom, inward, own, &mut samples)?;
        } else {
            sample_wall(k, b, f, dom, inward, own, &mut samples)?;
        }
    }
    let query = BrepQuery::of_brep(b);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(b, &identity, None)?;
    let k: &Kernel = k;
    // A point certified, or the note that one deep enough was found and not proved.
    let mut unproved = false;
    let mut patches = Patches::default();
    let mut certify = |s: Point3, chain: &[Point3]| -> Result<Option<WallRoom>> {
        let room = objects.with_brep(|b| {
            if let Some(face) = planar_face_offset {
                let Some(SurfaceKind::Plane(plane)) =
                    b.face(face)?.surface.as_ref().map(Surface::kind)
                else {
                    return Ok(None);
                };
                let Some(fu) = outer_faceuse(b, face)? else {
                    return Ok(None);
                };
                let reverse = b.faceuse(fu)?.orientation == OrientType::Same;
                let depth = chain
                    .last()
                    .and_then(|&p| plane_side_distance_lower_bound(plane, p, reverse));
                if depth.is_none_or(|d| d <= m.claim) {
                    return Ok(None);
                }
            }
            certified(k, b, &mut patches, &all.faces, &walls.faces, s, chain, m)
        })?;
        unproved |= room.is_none();
        Ok(room)
    };
    // the farthest from the offset faces a point reached inside the body was, for the refusal
    let mut deepest: Option<f64> = None;
    let mut reached = |d: f64| {
        if d.is_finite() {
            deepest = Some(deepest.map_or(d, |x| x.max(d)));
        }
    };
    // First the direct step from each sample.
    let h = m.step * (1.0 - 1e-9);
    for &(s, n, own) in &samples {
        let c = s + n * m.step;
        // A sample is a point on a face: one nearer than `h` to `c` (its distance computed
        // below `h` by more than its rounding) shows the ball is not clear without a solve,
        // the nearest face being no farther. On T-5017's vase the samples across each flute
        // do, for nearly every sample: a closest-point solve per sample otherwise.
        let under = |q: &(Point3, Vec3, usize)| (q.0 - c).length() < h * (1.0 - 1e-12);
        if samples.iter().filter(|q| q.2 == own).any(under) || samples.iter().any(under) {
            continue;
        }
        // (the ball's verdict alone: `clear_of` solves only the faces whose boxes are nearer
        // than the step and stops at the first one under it, where most samples of a fluted
        // or ribbed face end, T-5017's vase: 3.5 s of nearest-face solves)
        if !all.clear_of(k, &objects, c, h, own)? {
            continue;
        }
        let d = walls.nearest(k, &objects, c)?.0;
        reached(d);
        if d >= m.found {
            if let Some(room) = certify(s, &[c])? {
                return Ok(room);
            }
        }
    }
    // Then climb from a small ball at each sample ([`Climbs`]). A sample's climb is its own, so
    // the climbs are worked out side by side, a round at a time, each up to the first point deep
    // enough; the points are proved here, sample by sample, as if climbed one after another.
    let climbs = Climbs {
        all: &all,
        walls: &walls,
        // with no face open the offset faces are all the faces, in the same order: the depth
        // is the ball's own radius, not asked for a second time
        all_offset: walls.faces == all.faces,
        planar: planar_face_offset.is_some(),
        initial_seed,
        min_seed,
        found: m.found,
        tol,
    };
    let alone = solidcore_kernel::works_alone(k);
    // A face's first solve makes its trim where it has none: each face asked once, so that a
    // climb meets the same body whichever climbs came before it, here or on a copy.
    all.ask_each(k, &objects)?;
    let mut rest = samples.as_slice();
    // (the first climb by itself: where one finds room at once, no other is worked out)
    let mut round = 1;
    while !rest.is_empty() {
        k.check_cancelled(OP)?;
        let (now, later) = rest.split_at_checked(round).unwrap_or((rest, &[]));
        rest = later;
        let made = if alone || now.len() < 2 {
            None
        } else {
            objects.with_brep(|b| Ok(climbs.beside(k, b, now)))?
        };
        round = if round == 1 { SHARES } else { 2 * round };
        let mut made = made.map(Vec::into_iter);
        for &(s, n, _) in now {
            let climbed = match made.as_mut().and_then(Iterator::next) {
                Some(climbed) => climbed.take(k),
                None => climbs.first(k, &objects, s, n),
            };
            let Some(mut climb) = climbed? else {
                continue;
            };
            // proved once at the first point past the wall, and once more at the deepest point
            // the climb ends on, where a curved face's bound, which closes in on its surface
            // only so far, has the most room to prove it
            let tried = climb.chain.len();
            let first = climb.d >= m.found;
            if first {
                if let Some(room) = certify(s, &climb.chain)? {
                    return Ok(room);
                }
                climbs.on(k, &objects, &mut climb, false)?;
            }
            reached(climb.d);
            if climb.d >= m.found && !(first && tried == climb.chain.len()) {
                if let Some(room) = certify(s, &climb.chain)? {
                    return Ok(room);
                }
            }
        }
    }
    Ok(not_shown(deepest, unproved))
}

/// The shares a round of climbs is split into, each worked out on a copy of the body: the same
/// whatever the threads.
const SHARES: usize = 32;

/// Climbs from samples on the walls to points deeper inside the body, by most of the inscribed
/// ball's radius at a time while the depth grows. A planar offset can gain depth while going
/// around a boundary. A step that fails to gain depth is tried again at half the length.
struct Climbs<'a> {
    all: &'a FaceSet,
    walls: &'a FaceSet,
    /// Whether every face is offset, in the order of `all`.
    all_offset: bool,
    /// Whether one planar face is moved: the depth is measured from its plane.
    planar: bool,
    initial_seed: f64,
    min_seed: f64,
    /// The depth searched for.
    found: f64,
    tol: f64,
}

/// One sample's climb so far: its balls' centres, and the last one's radius, nearest boundary
/// point, depth and nearest offset point.
#[derive(Debug)]
struct Climb {
    s: Point3,
    n: Vec3,
    chain: Vec<Point3>,
    c: Point3,
    r: f64,
    boundary: Point3,
    d: f64,
    q: Option<Point3>,
    stride: f64,
    steps: usize,
    halvings: usize,
}

impl Climbs<'_> {
    /// The depth of `p`, whose nearest face of all is `r` away at `boundary`, for the sample
    /// `s` with the inward normal `n`, and the nearest offset point.
    fn depth(
        &self,
        k: &Kernel,
        objects: &LiveBrepObjects<'_, '_>,
        (s, n): (Point3, Vec3),
        p: Point3,
        (r, boundary): (f64, Point3),
    ) -> Result<(f64, Option<Point3>)> {
        if self.planar {
            Ok(((p - s).dot(n), None))
        } else if self.all_offset {
            Ok((r, Some(boundary)))
        } else {
            self.walls.nearest(k, objects, p)
        }
    }

    /// The climb from the sample `s` up to its first point at least `found` deep, or to its
    /// end; `None` where no ball fits at the sample.
    fn first(
        &self,
        k: &Kernel,
        objects: &LiveBrepObjects<'_, '_>,
        s: Point3,
        n: Vec3,
    ) -> Result<Option<Climb>> {
        let mut seed = self.initial_seed;
        let mut start = self.all.ball(k, objects, s, n, seed)?;
        // The size of an inscribed ball across the part does not bound how far it extends
        // along the move. Find a starting ball that fits before climbing along the part.
        while self.planar && start.is_none() && seed > self.min_seed && self.min_seed > 0.0 {
            k.check_cancelled(OP)?;
            seed = (0.5 * seed).max(self.min_seed);
            start = self.all.ball(k, objects, s, n, seed)?;
        }
        let Some((c, r, boundary)) = start else {
            return Ok(None);
        };
        let (d, q) = self.depth(k, objects, (s, n), c, (r, boundary))?;
        let mut climb = Climb {
            s,
            n,
            chain: vec![c],
            c,
            r,
            boundary,
            d,
            q,
            stride: 0.9,
            steps: 0,
            halvings: 0,
        };
        self.on(k, objects, &mut climb, true)?;
        Ok(Some(climb))
    }

    /// `climb` taken on to its end, or, where `until_found`, to its first point at least
    /// `found` deep.
    fn on(
        &self,
        k: &Kernel,
        objects: &LiveBrepObjects<'_, '_>,
        climb: &mut Climb,
        until_found: bool,
    ) -> Result<()> {
        // A step counts as deeper when it gains more than rounding: a billionth of the depth,
        // but never more than a hundredth of the tolerance, so a large part still closes in on
        // its middle to well within the tolerance.
        let creep = |d: f64| (1e-9 * d).min(0.01 * self.tol);
        while climb.steps < STEPS {
            let (c, r, d) = (climb.c, climb.r, climb.d);
            if until_found && d >= self.found {
                break;
            }
            // a step this short moves the point by less than the claim can tell
            if climb.stride * r < 0.1 * self.tol {
                break;
            }
            let next = if self.planar {
                let direction =
                    planar_climb_direction(climb.n, c - climb.boundary, (self.found - d).max(0.0));
                c + direction * (climb.stride * r)
            } else {
                let Some(at) = climb.q.filter(|_| d > 0.0 && d.is_finite()) else {
                    break;
                };
                c + (c - at) * (climb.stride * r / d)
            };
            let (rn, nearest) = self.all.nearest(k, objects, next)?;
            let Some(nearest) = nearest.filter(|_| above(rn, 0.0) && rn.is_finite()) else {
                break;
            };
            let (dn, qn) = self.depth(k, objects, (climb.s, climb.n), next, (rn, nearest))?;
            if dn <= d + creep(d) {
                climb.halvings += 1;
                if climb.halvings > HALVINGS {
                    break;
                }
                climb.stride *= 0.5;
                continue;
            }
            climb.steps += 1;
            (climb.c, climb.r, climb.boundary) = (next, rn, nearest);
            (climb.d, climb.q) = (dn, qn);
            climb.chain.push(next);
        }
        Ok(())
    }

    /// [`Self::first`] for each of `samples`, in their order, worked out side by side on copies
    /// of `b`; `None` where the caller works them out itself.
    fn beside(
        &self,
        k: &Kernel,
        b: &Brep,
        samples: &[(Point3, Vec3, usize)],
    ) -> Option<Vec<Beside<Result<Option<Climb>>>>> {
        let shares = samples.len().min(SHARES);
        let made = solidcore_kernel::work_out_beside(k, shares, |k, share| {
            let mut copy = b.clone_standing_for_self_keeping_definitions()?;
            let query = BrepQuery::of_brep(&copy);
            let identity = query.effective_identity();
            let objects = LiveBrepObjects::new(&mut copy, &identity, None)?;
            let climbs = samples
                .iter()
                .enumerate()
                .filter(|(i, _)| i.checked_rem(shares) == Some(share));
            Ok(climbs
                .map(|(_, &(s, n, _))| count_apart(k, |k| self.first(k, &objects, s, n)))
                .collect::<Vec<_>>())
        })?;
        // (a copy that cannot be made leaves the round to the caller; what a share counts
        // outside its climbs is the copy's own)
        let mut made = made
            .into_iter()
            .map(|share: Beside<Result<Vec<_>>>| share.uncounted().map(Vec::into_iter))
            .collect::<Result<Vec<_>>>()
            .ok()?;
        (0..samples.len())
            .map(|i| made.get_mut(i.checked_rem(shares)?)?.next())
            .collect()
    }
}

/// A straight step to the target is preferred when the plane through the nearest boundary
/// point perpendicular to `away` leaves room for it. Otherwise take the bisector of the
/// depth and clearance gradients when both can grow. This chooses a direction for the
/// search. The actual step and witness are checked against the exact faces.
fn planar_climb_direction(inward: Vec3, away: Vec3, remaining: f64) -> Vec3 {
    let Some((clearance, gradient)) = away.length_and_unit() else {
        return inward;
    };
    if -inward.dot(gradient) * remaining <= clearance {
        return inward;
    }
    (inward + gradient)
        .length_and_unit()
        .map_or(inward, |(_, dir)| dir)
}

/// A point inside the trim of face `f` of `b`, the middle one of [`sample_wall`]'s; `None` where
/// its finest grid has none.
///
/// # Errors
/// Those of the classifications and evaluations but operation failures, whose samples are
/// skipped.
pub(super) fn point_inside(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Point3>> {
    let domain = b.face(f)?.uv_domain;
    let mut samples = Vec::new();
    sample_wall(k, b, f, domain, 1.0, 0, &mut samples)?;
    Ok(samples.get(samples.len() / 2).map(|&(at, ..)| at))
}

/// Sample the grid on one wall, refining it when no point lands inside the trim.
fn sample_wall(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    domain: Extent2d,
    inward: f64,
    own: usize,
    samples: &mut Vec<(Point3, Vec3, usize)>,
) -> Result<()> {
    let first = samples.len();
    let mut side = GRID;
    while samples.len() == first && side <= FINEST {
        k.check_cancelled(OP)?;
        for i in 0..side {
            for j in 0..side {
                if samples.len() >= MAX_SAMPLES {
                    return Ok(());
                }
                let uv = domain.evaluate(
                    (i as f64 + 0.5) / side as f64,
                    (j as f64 + 0.5) / side as f64,
                );
                match face_classify_uv(k, b, f, uv) {
                    Ok(PointClassType::Face) => {}
                    Ok(_) => continue,
                    Err(e) if e.is_operation_failure() => continue,
                    Err(e) => return Err(e),
                }
                let Some(surf) = b.face(f)?.surface.as_ref() else {
                    return Ok(());
                };
                let at = surf.evaluate_point(k, uv);
                let n = surf.evaluate_normal(k, uv, Side::Left, Side::Left);
                let (at, n) = match (at, n) {
                    (Ok(at), Ok(n)) => (at, n),
                    (Err(e), _) | (_, Err(e)) if !e.is_operation_failure() => return Err(e),
                    _ => continue,
                };
                let len = n.length();
                if !above(len, 0.0) || !len.is_finite() {
                    continue;
                }
                samples.push((at, n * (inward / len), own));
            }
        }
        side *= 2;
    }
    Ok(())
}

/// Set the parameter domain of face `f` of the scratch copy `probe` to the part of `dom` its
/// outline takes up. `false`, the domain left as it is, where the outline's box is not known.
/// The UV trims this makes can adjust the tolerances of the copy's edges.
fn narrow_to_outline(k: &Kernel, probe: &mut Brep, f: FaceId, dom: Extent2d) -> Result<bool> {
    if native_failure(create_uv_trim_curves(k, probe, f))?.is_none() {
        return Ok(false);
    }
    let domain = native_failure(certified_uv_trim_domain(k, probe, f))?
        .flatten()
        .and_then(|trim| dom.intersect(&trim).ok());
    let Some(domain) = domain else {
        return Ok(false);
    };
    probe.face_mut(f)?.uv_domain = domain;
    Ok(true)
}

/// A cap can occupy a small portion of its plane's chart or have arms shorter across than
/// the grid spacing even in its trim box. Classify whole isoparameter lines across the box
/// and choose the midpoints of their interior intervals. Only candidate points leave the
/// copy: the trim queries can adjust edge tolerances, and certification uses the input body.
fn sample_planar_trim(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    dom: Extent2d,
    inward: f64,
    own: usize,
    samples: &mut Vec<(Point3, Vec3, usize)>,
) -> Result<()> {
    k.check_cancelled(OP)?;
    let mut probe = b.clone_standing_for_self_keeping_definitions()?;
    if !narrow_to_outline(k, &mut probe, f, dom)? {
        return Ok(());
    }
    let face = probe.face(f)?;
    let domain = face.uv_domain;
    let Some(surf) = face.surface.as_ref() else {
        return Ok(());
    };
    // The normal of a plane is constant over its chart.
    let Some(normal) =
        native_failure(surf.evaluate_normal(k, domain.evaluate(0.5, 0.5), Side::Left, Side::Left))?
    else {
        return Ok(());
    };
    let len = normal.length();
    if !above(len, 0.0) || !len.is_finite() {
        return Ok(());
    }
    if let Some(points) = native_failure(interior_line_samples(k, &mut probe, f, 0.5))? {
        let direction = normal * (inward / len);
        let available = MAX_SAMPLES.saturating_sub(samples.len());
        samples.extend(
            points
                .into_iter()
                .take(available)
                .map(|p| (p, direction, own)),
        );
    }
    Ok(())
}

/// The part of a step of computed length `step` from the sample not proved free of the
/// boundary, the step's end proved `lower` from every face: the step's length rounded up
/// (within `gamma_4` of exact), less `lower`, the difference rounded up; never below 0. A
/// step whose computed length equals `lower` still has a positive gap.
fn gap_of(step: f64, lower: f64) -> f64 {
    ((step * (1.0 + gamma(4)) - lower) * (1.0 + gamma(1))).max(0.0)
}

/// The certified lower bound of the distance from `p` to the nearest of `faces`, asked to
/// reach `want`.
fn least(
    k: &Kernel,
    b: &Brep,
    patches: &mut Patches,
    faces: &[FaceId],
    p: Point3,
    want: f64,
) -> Result<f64> {
    let mut best = f64::INFINITY;
    for &f in faces {
        best = best.min(face_least(k, b, patches, f, p, want)?);
    }
    Ok(best)
}

/// Each face's Bézier patches ([`BezierPatches`]), made the first time a bound on the face is
/// asked: the body does not change while its room is searched, and the certificate bounds
/// the same faces from every point of every chain (making them was a third of its time on
/// T-5017's vase). The bound from them is [`face_distance_lower_bound`]'s.
#[derive(Default)]
struct Patches(BTreeMap<FaceId, BezierPatches>);

impl Patches {
    /// [`face_distance_lower_bound`] of face `f` of `b` from `p`, asked to reach `want`, on the
    /// face's patches made once.
    fn bound(&mut self, k: &Kernel, b: &Brep, f: FaceId, p: Point3, want: f64) -> Result<f64> {
        let face = b.face(f)?;
        let Some(surf) = face.surface.as_ref() else {
            // (its refusal, by name)
            return face_distance_lower_bound(k, b, f, p, want);
        };
        let patches = match self.0.entry(f) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => e.insert(BezierPatches::of(k, surf)?),
        };
        patches.distance_lower_bound(Some(&face.uv_domain), p, want)
    }
}

/// The certified lower bound of the distance from `p` to face `f`, asked to reach `want`: a
/// face on a plane or a sphere is bounded by its distance from the whole plane or sphere
/// ([`plane_distance_lower_bound`], [`sphere_distance_lower_bound`], exact to their rounding)
/// where that reaches `want`, else by the larger of that and its NURBS form's bound
/// ([`face_distance_lower_bound`], which from a ball's centre closes in only to about a
/// thousandth of its radius, and on a plane only to about a billionth of the part's size, so
/// short of the tolerance on a part 25 m across, solidcraft#27213).
fn face_least(
    k: &Kernel,
    b: &Brep,
    patches: &mut Patches,
    f: FaceId,
    p: Point3,
    want: f64,
) -> Result<f64> {
    let is_plane = matches!(
        b.face(f)?.surface.as_ref().map(Surface::kind),
        Some(SurfaceKind::Plane(_))
    );
    let exact = match b.face(f)?.surface.as_ref() {
        Some(s) => match (s.kind(), AnalyticSupport::of(s)) {
            (SurfaceKind::Plane(plane), _) => plane_distance_lower_bound(plane, p),
            (_, Some(AnalyticSupport::Sphere { placement, radius })) => {
                sphere_distance_lower_bound(placement.origin(), radius, p)
            }
            _ => None,
        },
        None => None,
    };
    let mut lo = match exact {
        Some(lo) if lo >= want => return Ok(lo),
        lo => patches.bound(k, b, f, p, want)?.max(lo.unwrap_or(0.0)),
    };
    if is_plane && lo < want {
        if let Some(trimmed) = trimmed_planar_face_distance_lower_bound(k, b, f, p, want)? {
            lo = lo.max(trimmed);
        }
    }
    Ok(lo)
}

/// The witness at the end of `chain`, reached from the sample `s`, certified: each ball's
/// centre farther from every face than the step to the next (the step stays in a ball free
/// of the boundary), the last one farther than `m.claim` from the offset faces (the bound
/// asked to reach `m.found`, the depth the search found it at); `None` where a bound falls
/// short.
#[allow(clippy::too_many_arguments)]
fn certified(
    k: &Kernel,
    b: &Brep,
    patches: &mut Patches,
    all: &[FaceId],
    walls: &[FaceId],
    s: Point3,
    chain: &[Point3],
    m: Margin,
) -> Result<Option<WallRoom>> {
    let (Some(&first), Some(&last)) = (chain.first(), chain.last()) else {
        return Ok(None);
    };
    let step = (first - s).length();
    let gap = gap_of(
        step,
        least(k, b, patches, all, first, step * (1.0 + gamma(4)))?,
    );
    for (a, z) in chain.iter().zip(chain.iter().skip(1)) {
        // the step's length within gamma_4 of exact: rounded up, as the first one
        let step = (*z - *a).length() * (1.0 + gamma(4));
        if !above(least(k, b, patches, all, *a, step * (1.0 + 1e-6))?, step) {
            return Ok(None);
        }
    }
    let clearance = least(k, b, patches, walls, last, m.found)?;
    Ok((clearance > m.claim).then_some(WallRoom::Room {
        centre: last,
        clearance,
        gap,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_sphere};
    use crate::query::api_queries::face_bounding_box;
    use crate::query::exact::{distance2, le, Exact, Samples};

    /// When `lower` equals the computed length, or is adjacent to its inflated value,
    /// `gap + lower >= |z-a|` exactly, including positive gaps lost by cancellation.
    #[test]
    fn the_gap_covers_the_exact_step_at_float_neighbours() {
        for (a, z) in Samples::steps() {
            let step = (z - a).length();
            let inflated = step * (1.0 + gamma(4));
            // Both sides of the critical product, plus the equal-length case and
            // the clamp-to-zero case: four lower bounds for each of 4096 steps.
            for lower in [step, inflated.next_down(), inflated, inflated.next_up()] {
                let gap = gap_of(step, lower);
                assert!(gap >= 0.0);
                le(
                    &distance2(a, z),
                    &Exact::of(gap).add(&Exact::of(lower)).square(),
                );
            }
        }
    }

    /// After the length product has rounded, the final charge must cover the exact
    /// subtraction `inflated - lower`; non-nearby operands exercise inexact subtraction.
    #[test]
    fn the_final_gap_subtraction_is_rounded_up_exactly() {
        let mut rng = Samples::new();
        // 4096 independent mantissas; 1/8 keeps subtraction away from Sterbenz's
        // exact-subtraction interval, unlike the near-equal lower bounds above.
        for _ in 0..4096 {
            let step = rng.mantissa();
            let lower = rng.mantissa() * 0.125;
            let inflated = step * (1.0 + gamma(4));
            le(
                &Exact::of(inflated).sub(&Exact::of(lower)),
                &Exact::of(gap_of(step, lower)),
            );
        }
    }

    /// Climbs worked out side by side on copies of the body are the climbs made one after
    /// another on the body itself, bit for bit, and in the samples' order.
    #[test]
    fn climbs_side_by_side_are_the_climbs_one_after_another() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::ZERO, 20.0, 16.0, 12.0).unwrap();
        let pin = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(5.0, 5.0, -5.0),
            2.0,
            30.0,
        )
        .unwrap();
        let mut b = crate::boolean::api_brep::boolean_difference(&mut k, block, pin).unwrap();
        let mut all = FaceSet::new();
        for f in brep_p1::faces(&b, None).unwrap() {
            assert!(all.add(&mut k, &b, f).unwrap());
        }
        let samples: Vec<_> = (0..50)
            .map(|i| {
                let t = f64::from(i);
                (
                    Point3::new(1.0 + 0.37 * t, 15.0 - 0.21 * t, 0.0),
                    Vec3::Z,
                    0,
                )
            })
            .collect();
        let query = BrepQuery::of_brep(&b);
        let identity = query.effective_identity();
        let live = LiveBrepObjects::new(&mut b, &identity, None).unwrap();
        all.ask_each(&k, &live).unwrap();
        let climbs = Climbs {
            all: &all,
            walls: &all,
            all_offset: true,
            planar: false,
            initial_seed: 1e-3,
            min_seed: 1e-3,
            found: 5.5,
            tol: 1e-6,
        };
        let one: Vec<_> = samples
            .iter()
            .map(|&(s, n, _)| format!("{:?}", climbs.first(&k, &live, s, n).unwrap()))
            .collect();
        assert!(one.iter().any(|c| c != "None"));
        let beside = live
            .with_brep(|b| Ok(climbs.beside(&k, b, &samples)))
            .unwrap();
        // (another test's call may hold the workers: then there is nothing to compare)
        if let Some(beside) = beside {
            let beside: Vec<_> = beside
                .into_iter()
                .map(|c| format!("{:?}", c.take(&k).unwrap()))
                .collect();
            assert_eq!(beside, one);
        }
    }

    /// The nearest face solved nearest box first is the one a solve of every face in the set's
    /// order gives, bit for bit, inside and outside a block with a hole, at its centre too,
    /// where several faces are as near as each other.
    #[test]
    fn the_nearest_face_is_the_one_every_face_solved_in_order_gives() {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let pin = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(5.0, 5.0, -5.0),
            2.0,
            30.0,
        )
        .unwrap();
        let mut b = crate::boolean::api_brep::boolean_difference(&mut k, block, pin).unwrap();
        let mut set = FaceSet::new();
        for f in brep_p1::faces(&b, None).unwrap() {
            assert!(set.add(&mut k, &b, f).unwrap());
        }
        assert!(set.faces.len() >= 7);
        let query = BrepQuery::of_brep(&b);
        let identity = query.effective_identity();
        let live = LiveBrepObjects::new(&mut b, &identity, None).unwrap();
        let grid = [-3.0, 1.0, 5.0, 10.0, 14.5, 20.0, 26.0];
        for x in grid {
            for y in grid {
                for z in [2.0, 10.0, 19.0, 23.0] {
                    let p = Point3::new(x, y, z);
                    let (mut best, mut at) = (f64::INFINITY, None);
                    for (&f, shape) in set.faces.iter().zip(&set.shapes) {
                        let c = face_closest_point_in_shape(&k, shape, &live, (ONE, f), p).unwrap();
                        if c.distance < best {
                            (best, at) = (c.distance, Some(c.point));
                        }
                    }
                    assert_eq!(set.nearest(&k, &live, p).unwrap(), (best, at), "{p:?}");
                }
            }
        }
    }

    /// A face quadratic in U and linear in V with a knot at 0.5 there, its 3 x 3 net flat at
    /// `z = 0` but for the middle point at `z = 2`, reaches `z = 1` at (0.5, 0.5) (the quadratic
    /// weights 1/4, 1/2, 1/4 of 0, 2, 0) while its edges stay at `z = 0`. Beside a flat face at
    /// `z = 1.25` it is the nearest to a point 0.05 above that top: its edges' box is 1 away and
    /// the flat face 0.2, so a search stopped by that box took the flat face.
    #[test]
    fn a_face_that_bulges_between_its_edges_is_still_the_nearest() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        use crate::topology::topology_traverser::Marks;

        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut set = FaceSet::new();
        for (height, middle) in [(1.25, 1.25), (0.0, 2.0)] {
            let rows: Vec<Vec<CPoint>> = (0..3u32)
                .map(|i| {
                    (0..3u32)
                        .map(|j| {
                            let z = if i == 1 && j == 1 { middle } else { height };
                            CPoint::new(f64::from(i) / 2.0, f64::from(j) / 2.0, z, 1.0)
                        })
                        .collect()
                })
                .collect();
            let net = NlSurface::new(
                rows,
                2,
                1,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(net, false));
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let keys = |f| arena_identity(CacheObject::Face(f));
            let mut face_env = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &keys,
            };
            let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            let f = create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut face_env)
                .unwrap();
            assert!(set.add(&mut k, &b, f).unwrap());
        }
        let loose = face_bounding_box(&k, &b, set.faces[1], false).unwrap();
        assert!(
            loose.max().z >= 1.0,
            "it holds the bulge (#40382): {loose:?}"
        );
        let query = BrepQuery::of_brep(&b);
        let identity = query.effective_identity();
        let live = LiveBrepObjects::new(&mut b, &identity, None).unwrap();
        let above = Point3::new(0.5, 0.5, 1.05);
        let (distance, _) = set.nearest(&k, &live, above).unwrap();
        // (0.05 straight down; the crease of the top slopes, so the nearest point can be nearer)
        assert!(distance <= 0.05 + 1e-9, "{distance}");
        assert!(!set.clear_of(&k, &live, above, 0.1, 0).unwrap());
    }

    /// The 20 mm block's top face (`z = 20`).
    fn top(k: &Kernel, b: &Brep) -> FaceId {
        brep_p1::faces(b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(k, b, f, true).unwrap();
                (bx.min().z - 20.0).abs() < 1e-9 && (bx.max().z - 20.0).abs() < 1e-9
            })
            .unwrap()
    }

    /// A 44.3 x 5.9 x 20 block with a slot across it (20.6 <= x <= 23.4, up to y = 4.7) shelled
    /// 2.1 with the top open. The hollow is two pits from z = 2.1 up, 2.1 <= x <= 18.5 and
    /// 25.5 <= x <= 42.2, both 2.1 <= y <= 3.8. The middle of the top lies 2.95, or 1.41 walls, from
    /// the long sides, so no point of it is two walls clear. With both pits cut nothing is lost, and with one of them
    /// left solid a part of the opening is, though the other pit opens the same face.
    #[test]
    fn a_low_pit_left_solid_beside_an_open_one_is_a_partly_lost_opening() {
        use crate::boolean::api_brep::boolean_difference;
        let mut k = Kernel::default();
        let block = |k: &mut Kernel, at: [f64; 3], size: [f64; 3]| {
            create_box(
                k,
                Point3::new(at[0], at[1], at[2]),
                size[0],
                size[1],
                size[2],
            )
            .unwrap()
        };
        let whole = block(&mut k, [0.0; 3], [44.3, 5.9, 20.0]);
        let slot = block(&mut k, [20.6, -1.0, -1.0], [2.8, 5.7, 21.7]);
        let part = boolean_difference(&mut k, whole, slot).unwrap();
        let open = [top(&k, &part)];
        let copy = |b: &Brep| b.clone_standing_for_self_keeping_definitions().unwrap();
        let one = block(&mut k, [2.1, 2.1, 2.1], [16.4, 1.7, 18.6]);
        let one = boolean_difference(&mut k, copy(&part), one).unwrap();
        let other = block(&mut k, [25.5, 2.1, 2.1], [16.7, 1.7, 18.6]);
        let both = boolean_difference(&mut k, copy(&one), other).unwrap();
        assert!(!opening_partly_lost(&mut k, &part, &both, &open, &[], 2.1).unwrap());
        assert!(opening_partly_lost(&mut k, &part, &one, &open, &[], 2.1).unwrap());
        assert!(wall_kept(&mut k, &part, &both, &open, 2.1).unwrap());
    }

    #[test]
    fn a_tolerance_that_overflows_the_first_climbing_step_is_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let picked = top(&k, &b);
        b.set_tolerance(1e306);
        assert!(matches!(
            face_offset_room_of_proved(&mut k, &mut b, &[picked], 0.02),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    fn room(r: WallRoom) -> (Point3, f64) {
        match r {
            WallRoom::Room {
                centre,
                clearance,
                gap,
            } => {
                // the path's unproved part is the first ball's rounding at its sample
                assert!((0.0..=1e-9).contains(&gap), "{gap}");
                (centre, clearance)
            }
            other => panic!("no room shown: {other:?}"),
        }
    }

    /// A 20 mm block open at the top: a wall leaves room while it and its margin are within
    /// the half width, 10; the witness is proved that far from the four sides and the bottom.
    #[test]
    fn an_open_block_has_room_up_to_its_half_width() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let open = [top(&k, &b)];
        let wall = 9.9;
        let (c, clearance) = room(shell_wall_room(&mut k, &mut b, &open, wall).unwrap());
        assert!(clearance > wall, "{clearance}");
        // the clearance is a lower bound of the closed form: the nearest of the five walls
        let exact = [c.x, 20.0 - c.x, c.y, 20.0 - c.y, c.z]
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        assert!(clearance <= exact + 1e-12, "{clearance} {exact}");
        let r = shell_wall_room(&mut k, &mut b, &open, 10.5).unwrap();
        assert!(matches!(r, WallRoom::NotShown { .. }), "{r:?}");
    }

    /// Two searches that show no room answer with the greater depth of the two, in either order,
    /// and as unproved when one of them was. Room the second one shows stands as it is.
    #[test]
    fn two_searches_without_room_keep_what_either_reached() {
        let short_of = |deepest, unproved| WallRoom::NotShown {
            needs: 3.0,
            deepest,
            unproved,
        };
        for (first, second, both) in [
            ((Some(2.0), false), (Some(1.0), false), (Some(2.0), false)),
            ((Some(1.0), false), (Some(2.0), false), (Some(2.0), false)),
            ((Some(3.5), true), (Some(1.0), false), (Some(3.5), true)),
            ((Some(1.0), false), (Some(3.5), true), (Some(3.5), true)),
            ((Some(2.0), false), (None, false), (Some(2.0), false)),
            ((None, true), (None, false), (None, true)),
        ] {
            let of = |(deepest, unproved)| short_of(deepest, unproved);
            assert_eq!(not_shown_by_either(of(first), of(second)), of(both));
        }
        let shown = WallRoom::Room {
            centre: Point3::ZERO,
            clearance: 4.0,
            gap: 0.0,
        };
        assert_eq!(not_shown_by_either(short_of(Some(5.0), true), shown), shown);
    }

    /// The deepest point of a body that has no room for the wall: `needs` is the wall and five
    /// times the tolerance, `deepest` the most the search reached, at most the closed form's;
    /// nothing deep enough was found and left unproved.
    fn short(r: WallRoom) -> (f64, f64) {
        match r {
            WallRoom::NotShown {
                needs,
                deepest: Some(deepest),
                unproved: false,
            } => (needs, deepest),
            other => panic!("room, no search or unproved: {other:?}"),
        }
    }

    /// The witness and its clearance, with its gap under a millionth of the wall (the bound's
    /// rounding at the sample, which grows with the part).
    fn room_of(r: WallRoom, wall: f64) -> (Point3, f64) {
        match r {
            WallRoom::Room {
                centre,
                clearance,
                gap,
            } => {
                assert!((0.0..1e-6 * wall).contains(&gap), "{wall}: {gap}");
                (centre, clearance)
            }
            other => panic!("{wall}: no room shown: {other:?}"),
        }
    }

    /// The limit itself, on a 60 x 40 x 25 block and the same block 1000 times larger: a wall
    /// 6 tolerances short of half the height, 12.5, leaves a cavity 12 tolerances thick and has
    /// room (a witness certified more than 5 tolerances beyond the wall, so within a tolerance
    /// of the middle); 4 short leaves 8 and is refused, `needs` the wall and 5 tolerances. On
    /// the large block the climb closes in on a middle 12500 in to within a tolerance (its
    /// stride is not used up by the halvings, and a step gains depth by a hundredth of the
    /// tolerance, not a billionth of 12500).
    #[test]
    fn a_cavity_is_kept_from_the_resolution_on() {
        let mut k = Kernel::default();
        for scale in [1.0, 1000.0] {
            let (a, b, c) = (60.0 * scale, 40.0 * scale, 25.0 * scale);
            let mut body = create_box(&mut k, Point3::ZERO, a, b, c).unwrap();
            let tol = body.tolerance();
            let half = 0.5 * c;
            let wall = half - 6.0 * tol;
            let (centre, clearance) =
                room_of(shell_wall_room(&mut k, &mut body, &[], wall).unwrap(), wall);
            assert!(clearance > wall + 5.0 * tol, "{scale}: {clearance}");
            let exact = [centre.z, c - centre.z]
                .into_iter()
                .fold(f64::INFINITY, f64::min);
            assert!(
                clearance <= exact + 1e-12 * c,
                "{scale}: {clearance} {exact}"
            );
            let wall = half - 4.0 * tol;
            let (needs, deepest) = short(shell_wall_room(&mut k, &mut body, &[], wall).unwrap());
            assert_eq!(needs, wall + 5.0 * tol, "{scale}");
            assert!(
                deepest <= half * (1.0 + 1e-15) && deepest > half - tol,
                "{scale}: {deepest}"
            );
        }
    }

    /// A slab 5.004 wide, 20 x 20 (a pad of a plate): with a wall of 2.5 it leaves a cavity
    /// 0.004 thick, which a shell keeps (`shell_wall_room`: 2.502 is past 2.5 and 5 tolerances).
    /// As a feature the wall fills (`feature_wall_room`) it has none: that test asks for a
    /// thousandth of the wall beyond it, 2.5025, as the room test did before solidcraft#27213,
    /// so a shell taking thin features off takes it off as it did. At 5.006 wide (2.503) the
    /// feature has room too.
    #[test]
    fn a_feature_the_wall_fills_keeps_its_margin_of_a_thousandth_of_the_wall() {
        let mut k = Kernel::default();
        let mut pad = create_box(&mut k, Point3::ZERO, 5.004, 20.0, 20.0).unwrap();
        let (_, clearance) = room_of(shell_wall_room(&mut k, &mut pad, &[], 2.5).unwrap(), 2.5);
        assert!(clearance > 2.5 + 5.0 * pad.tolerance() && clearance <= 2.502 + 1e-12);
        match feature_wall_room(&mut k, &mut pad, &[], 2.5).unwrap() {
            WallRoom::NotShown { needs, .. } => assert_eq!(needs, 2.5 + 2.5e-3),
            other => panic!("{other:?}"),
        }
        let mut wider = create_box(&mut k, Point3::ZERO, 5.006, 20.0, 20.0).unwrap();
        let (_, clearance) = room_of(
            feature_wall_room(&mut k, &mut wider, &[], 2.5).unwrap(),
            2.5,
        );
        assert!(clearance > 2.5 && clearance <= 2.503 + 1e-12, "{clearance}");
    }

    /// solidcraft#27213: a 60 x 40 x 25 block closed, its walls 0.01 short of half its height,
    /// 12.5, has room: a cavity 0.02 thick (the margin was a thousandth of the wall, 0.0125,
    /// and refused it). The block 100 times larger has room for a wall 1 short of 1250, and
    /// one 1000 times smaller for a wall 0.001 short of 0.125. The wall of half the height
    /// closes the cavity: refused, naming the wall and the margin it needs and a deepest point
    /// within a micrometre of the middle, never past it.
    #[test]
    fn a_block_has_room_down_to_its_tolerance_whatever_its_size() {
        let mut k = Kernel::default();
        for (scale, wall) in [(1.0, 12.49), (100.0, 1249.0), (0.01, 0.124)] {
            let mut b = create_box(
                &mut k,
                Point3::ZERO,
                60.0 * scale,
                40.0 * scale,
                25.0 * scale,
            )
            .unwrap();
            let WallRoom::Room {
                centre: c,
                clearance,
                gap,
            } = shell_wall_room(&mut k, &mut b, &[], wall).unwrap()
            else {
                panic!("{scale}: no room shown");
            };
            // the unproved part of the path is the bound's rounding at the sample, which grows
            // with the part
            assert!((0.0..1e-6 * wall).contains(&gap), "{scale}: {gap}");
            assert!(clearance > wall, "{scale}: {clearance}");
            let exact = [c.z, 25.0 * scale - c.z]
                .into_iter()
                .fold(f64::INFINITY, f64::min);
            assert!(clearance <= exact + 1e-12, "{scale}: {clearance} {exact}");
        }
        let mut b = create_box(&mut k, Point3::ZERO, 60.0, 40.0, 25.0).unwrap();
        let tol = b.tolerance();
        // the wall that closes the cavity, and one that leaves a cavity under the margin
        for wall in [12.5, 12.5 - 4.0 * tol] {
            let (needs, deepest) = short(shell_wall_room(&mut k, &mut b, &[], wall).unwrap());
            assert_eq!(needs, wall + 5.0 * tol, "{wall}");
            assert!(
                deepest <= 12.5 + 1e-12 && deepest > 12.5 - 1e-3,
                "{wall}: {deepest}"
            );
        }
    }

    #[test]
    fn a_ball_has_room_inside_its_radius() {
        let mut k = Kernel::default();
        let mut b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let (c, clearance) = room(shell_wall_room(&mut k, &mut b, &[], 9.0).unwrap());
        assert!(
            clearance > 9.0 && clearance <= 10.0 - c.length() + 1e-12,
            "{clearance}"
        );
        let r = shell_wall_room(&mut k, &mut b, &[], 10.5).unwrap();
        assert!(matches!(r, WallRoom::NotShown { .. }), "{r:?}");
    }

    /// solidcraft#27213: balls of radius 10, 1000 and 0.1 have room for walls that leave a
    /// ball of 0.03, 1 and 0.001 inside (refused at 0.03 and 1 before: a step of the wall and
    /// its margin from the face reaches the centre's distance only within rounding), and the
    /// ball of 10 for walls that leave one of radius 2e-4 and 6e-5 (12 tolerances across); a
    /// wall leaving one of 4e-5 (8 across, under the resolution) is refused.
    #[test]
    fn a_ball_has_room_down_to_its_tolerance_whatever_its_size() {
        let mut k = Kernel::default();
        let mut b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let (needs, deepest) = short(shell_wall_room(&mut k, &mut b, &[], 10.0 - 4e-5).unwrap());
        assert_eq!(needs, 10.0 - 4e-5 + 5.0 * b.tolerance());
        assert!(
            deepest <= 10.0 + 1e-12 && deepest > 10.0 - 1e-5,
            "{deepest}"
        );
        for (radius, wall) in [
            (10.0, 9.97),
            (1000.0, 999.0),
            (0.1, 0.099),
            (10.0, 10.0 - 2e-4),
            (10.0, 10.0 - 6e-5),
        ] {
            let mut b = create_sphere(&mut k, Point3::ZERO, radius).unwrap();
            let r = shell_wall_room(&mut k, &mut b, &[], wall).unwrap();
            let WallRoom::Room {
                centre: c,
                clearance,
                gap,
            } = r
            else {
                panic!("{radius}: no room shown: {r:?}");
            };
            assert!((0.0..1e-6 * wall).contains(&gap), "{radius}: {gap}");
            assert!(
                clearance > wall && clearance <= radius - c.length() + 1e-9 * radius,
                "{radius}: {clearance}"
            );
        }
    }

    #[test]
    fn every_face_open_has_no_walls() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let all = brep_p1::faces(&b, None).unwrap();
        assert_eq!(
            shell_wall_room(&mut k, &mut b, &all, 50.0).unwrap(),
            WallRoom::NoWalls
        );
    }

    /// A wall that is not finite and positive, and a body that is no closed solid, are refused
    /// before any search: a wall of -1 in the 20 mm block found a "room" outside it before.
    #[test]
    fn a_wall_or_body_out_of_its_domain_is_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let open = [top(&k, &b)];
        for wall in [-1.0, 0.0, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(
                    shell_wall_room(&mut k, &mut b, &open, wall),
                    Err(SolidError::InvalidInput { .. })
                ),
                "{wall}"
            );
        }
        let mut sheet =
            crate::primitive::api_primitives::create_plane(&mut k, Point3::ZERO, 10.0, 10.0)
                .unwrap();
        assert!(matches!(
            shell_wall_room(&mut k, &mut sheet, &[], 1.0),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// A face on an offset surface (no NURBS form to bound): refused naming it, before the
    /// search.
    #[test]
    fn a_face_the_bound_cannot_measure_is_named() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let f = top(&k, &b);
        let base = b.face(f).unwrap().surface.clone().unwrap();
        let off =
            crate::surface::offset_surface::OffsetSurface::new(&k, 0.0, base, true, 0).unwrap();
        b.face_mut(f).unwrap().surface = Some(Surface::from(off));
        assert_eq!(
            shell_wall_room(&mut k, &mut b, &[], 5.0).unwrap(),
            WallRoom::Unmeasurable { face: f }
        );
    }

    /// A margin claiming `wall`, searched for at `need`.
    fn asked(wall: f64, need: f64) -> Margin {
        Margin {
            step: need,
            found: need,
            claim: wall,
        }
    }

    /// A witness whose path leaves a ball (its step longer than the ball is proved free) does
    /// not certify; nor one whose last centre is within the wall. A shell's certificate claims
    /// the wall and 5 tolerances: the middle, 10 in, is no witness for a wall half a tolerance
    /// short of it, and is one for a wall 6 short.
    #[test]
    fn a_witness_that_does_not_certify_is_passed_over() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let all = brep_p1::faces(&b, None).unwrap();
        let s = Point3::new(10.0, 10.0, 0.0);
        let c0 = Point3::new(10.0, 10.0, 1.0);
        // a step of 15 from a ball 1 from the bottom
        let far = Point3::new(10.0, 10.0, 16.0);
        assert_eq!(
            certified(
                &k,
                &b,
                &mut Patches::default(),
                &all,
                &all,
                s,
                &[c0, far],
                asked(2.0, 2.1)
            )
            .unwrap(),
            None
        );
        // in the middle, 10 from every face, but asked for a wall of 10
        let mid = Point3::new(10.0, 10.0, 10.0);
        // a ball 7 from the bottom, the step of 3 to the middle inside it
        let up = Point3::new(10.0, 10.0, 7.0);
        assert_eq!(
            certified(
                &k,
                &b,
                &mut Patches::default(),
                &all,
                &all,
                s,
                &[up, mid],
                asked(10.0, 10.01)
            )
            .unwrap(),
            None
        );
        // and a good one
        assert!(certified(
            &k,
            &b,
            &mut Patches::default(),
            &all,
            &all,
            s,
            &[up, mid],
            asked(9.0, 9.01)
        )
        .unwrap()
        .is_some());
        let tol = b.tolerance();
        let shell = |wall| {
            certified(
                &k,
                &b,
                &mut Patches::default(),
                &all,
                &all,
                s,
                &[up, mid],
                Margin::resolution(wall, tol),
            )
        };
        assert_eq!(shell(10.0 - 0.5 * tol).unwrap(), None);
        let Some(WallRoom::Room { clearance, .. }) = shell(10.0 - 6.0 * tol).unwrap() else {
            panic!("the middle certifies for a wall 6 tolerances short of it");
        };
        assert!(clearance > 10.0 - tol && clearance <= 10.0, "{clearance}");
    }

    /// A face on a sphere of radius 10, from a point 5 off its centre (5 from it): asked for
    /// 4, the sphere's own distance answers, within rounding of 5; asked for 6, which no
    /// bound can reach, the larger of that and the NURBS patches' bound, still at most 5.
    #[test]
    fn a_sphere_face_is_bounded_by_its_sphere_or_its_patches() {
        let mut k = Kernel::default();
        let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let f = brep_p1::faces(&b, None).unwrap()[0];
        let p = Point3::new(0.0, 0.0, 5.0);
        let exact = face_least(&k, &b, &mut Patches::default(), f, p, 4.0).unwrap();
        assert!(exact <= 5.0 && exact > 5.0 - 1e-13, "{exact}");
        let short = face_least(&k, &b, &mut Patches::default(), f, p, 6.0).unwrap();
        assert!(short >= exact && short <= 5.0, "{short} {exact}");
    }

    /// A 20 mm block with every face flipped is still manifold, but faces inward: refused (a
    /// wall of 15 found a "room" outside it before).
    #[test]
    fn an_inside_out_body_is_refused() {
        use crate::topology::face::p1::flip_face_orientation;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        for f in brep_p1::faces(&b, None).unwrap() {
            flip_face_orientation(&mut b, f).unwrap();
        }
        let vol = crate::mass::integrator::properties::brep_volume_default(&k, &mut b, 1e-3);
        let r = shell_wall_room(&mut k, &mut b, &[], 15.0);
        assert!(
            matches!(r, Err(SolidError::InvalidInput { .. })),
            "{r:?} {vol:?}"
        );
    }

    /// A first ball exactly as far from the sample's face as its step: the computed gap is
    /// rounded up, never 0 though the bound meets the step (the step's own rounding).
    #[test]
    fn the_gap_is_rounded_up() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 20.0).unwrap();
        let all = brep_p1::faces(&b, None).unwrap();
        let s = Point3::new(10.0, 10.0, 0.0);
        let c0 = Point3::new(10.0, 10.0, 8.0);
        let Some(WallRoom::Room { gap, .. }) = certified(
            &k,
            &b,
            &mut Patches::default(),
            &all,
            &all,
            s,
            &[c0],
            asked(7.0, 7.5),
        )
        .unwrap() else {
            panic!("the witness certifies");
        };
        // (above 0 though the plane is exact: the bound carries its form's rounding)
        assert!(gap > 0.0 && gap < 1e-9, "{gap}");
    }

    /// The gap's rounding up: a step whose computed length equals the bound at its end (the
    /// unrounded difference 0) leaves a positive gap, at least the step's own rounding.
    #[test]
    fn a_step_as_long_as_its_bound_has_a_gap() {
        let g = gap_of(1.0, 1.0);
        assert!(g > 0.0, "{g}");
        assert_eq!(gap_of(1.0, 2.0), 0.0);
    }

    /// solidcraft#43318: a post of radius 8 through the top of a block, z = 20, up to z = 50. The top
    /// is open, and half of the block under the post is hollow up to it, with a wall of 2. The
    /// post's own hollow of radius 6 leaves 8 - 6 = 2 all round; moved 1 aside it leaves 8 - 7 = 1 on
    /// that side. Under the post the hollow ends at its foot in both, which is no thin wall. Which
    /// way the plane's normal points makes no difference.
    #[test]
    fn a_posts_wall_is_measured_on_its_own_side_of_the_opening() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let part = |k: &mut Kernel| {
            let block = create_box(k, Point3::ZERO, 40.0, 40.0, 20.0).unwrap();
            let post = create_cylinder(k, Point3::new(20.0, 20.0, 10.0), 8.0, 40.0).unwrap();
            boolean_union(k, block, post).unwrap()
        };
        let b = part(&mut k);
        let post = brep_p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(&k, &b, f, true).unwrap();
                (bx.min().z - 20.0).abs() < 1e-6 && (bx.max().z - 50.0).abs() < 1e-6
            })
            .unwrap();
        for (aside, kept) in [(0.0, true), (1.0, false)] {
            let source = part(&mut k);
            let under = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 18.0, 36.0, 18.0).unwrap();
            let bore =
                create_cylinder(&mut k, Point3::new(20.0 + aside, 20.0, 10.0), 6.0, 38.0).unwrap();
            let hollow = boolean_union(&mut k, under, bore).unwrap();
            let made = boolean_difference(&mut k, source, hollow).unwrap();
            for n in [Vec3::Z, -Vec3::Z] {
                let top = [(Point3::new(0.0, 0.0, 20.0), n)];
                let found = post_wall_kept(&mut k, &b, &made, post, &top, 2.0).unwrap();
                assert_eq!(found, kept, "{aside} aside, {n:?}");
            }
        }
    }

    /// #41650: a raised pad on a plate moved down level with the plate when a hole goes through
    /// the pad or the pad runs along the plate's edge.
    #[test]
    fn a_pad_moved_flush_with_the_plate_has_room_through_the_plate() {
        use crate::boolean::api_brep::{boolean_difference, boolean_union};
        use crate::offset::offset_faces::OffsetFacesExecutive;
        use crate::primitive::api_primitives::create_cylinder;

        let top_at = |k: &Kernel, b: &Brep, z: f64| -> FaceId {
            brep_p1::faces(b, None)
                .unwrap()
                .into_iter()
                .find(|&f| {
                    let bx = face_bounding_box(k, b, f, true).unwrap();
                    (bx.min().z - z).abs() < 1e-6 && (bx.max().z - z).abs() < 1e-6
                })
                .unwrap()
        };

        // Case 1: 30x40x5 plate + 8x10x3 pad at [10..18]x[15..25] + r=1.5 hole at (14, 20).
        let mut k = Kernel::default();
        let plate = create_box(&mut k, Point3::ZERO, 30.0, 40.0, 5.0).unwrap();
        let pad = create_box(&mut k, Point3::new(10.0, 15.0, 5.0), 8.0, 10.0, 3.0).unwrap();
        let joined = boolean_union(&mut k, plate, pad).unwrap();
        let hole = create_cylinder(&mut k, Point3::new(14.0, 20.0, -1.0), 1.5, 10.0).unwrap();
        let mut b1 = boolean_difference(&mut k, joined, hole).unwrap();
        let f1 = top_at(&k, &b1, 8.0);
        let r1 = face_offset_room_of_proved(&mut k, &mut b1, &[f1], 3.0).unwrap();
        assert!(matches!(r1, WallRoom::Room { .. }), "case 1: {r1:?}");
        OffsetFacesExecutive::new()
            .offset_faces(&mut k, &mut b1, &[f1], -3.0)
            .unwrap();
        assert_eq!(brep_p1::faces(&b1, None).unwrap().len(), 7);
        let vol1 =
            crate::mass::integrator::properties::brep_volume_default(&k, &mut b1, 1e-4).unwrap();
        let want1 = 30.0 * 40.0 * 5.0 - std::f64::consts::PI * 1.5 * 1.5 * 5.0;
        assert!((vol1 - want1).abs() < 1e-2, "case 1 vol {vol1} vs {want1}");

        // Case 2: 30x40x5 plate + 30x6x3 pad along [0..30]x[0..6], with plate top's uv_domain
        // spanning the full untrimmed plate (matching an extruded plate top).
        let plate2 = create_box(&mut k, Point3::ZERO, 30.0, 40.0, 5.0).unwrap();
        let pad2 = create_box(&mut k, Point3::new(0.0, 0.0, 5.0), 30.0, 6.0, 3.0).unwrap();
        let mut b2 = boolean_union(&mut k, plate2, pad2).unwrap();
        let plate2_top = top_at(&k, &b2, 5.0);
        let full2 = b2
            .face(plate2_top)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        b2.face_mut(plate2_top).unwrap().uv_domain = full2;
        let f2 = top_at(&k, &b2, 8.0);
        let r2 = face_offset_room_of_proved(&mut k, &mut b2, &[f2], 3.0).unwrap();
        assert!(matches!(r2, WallRoom::Room { .. }), "case 2: {r2:?}");
        OffsetFacesExecutive::new()
            .offset_faces(&mut k, &mut b2, &[f2], -3.0)
            .unwrap();
        assert_eq!(brep_p1::faces(&b2, None).unwrap().len(), 6);
        let vol2 =
            crate::mass::integrator::properties::brep_volume_default(&k, &mut b2, 1e-4).unwrap();
        assert!((vol2 - 6000.0).abs() < 1e-2, "case 2 vol {vol2} vs 6000.0");
    }
}

//! Walls between two faces of a body, read on the body: which faces may face each other across
//! material ([`wall_candidates`]), the evidence that two of them bound one wall and how thick it is
//! ([`read_wall`]), and whether points lie in such a wall ([`wall_holds`]). The geometry is
//! [`crate::surface::offset_wall`]'s (the ball that touches both faces, and whether one face is
//! the other's offset); this reads it at points of the faces and on the body's trims.
//!
//! **The reading.** Each face is read at the centres of a grid of [`GRID`] × [`GRID`] cells over
//! its parameter box, the points that lie on the face itself (inside its trims), and at points
//! along its edges ([`face_edge_points`]). From each point the ball that touches it and the other face's
//! surface is found ([`medial_ball`]), the search on the other face starting from the last square
//! contact; a ball that does not touch square is searched again from the middle of the other
//! face's box and from the global nearest point of its surface (a local search held on a side of
//! the box, where the two faces' parameters run differently). A point inside the face *meets* the
//! other face when the ball touches that face square at a point of the face itself, or of its
//! surface within one wall's thickness past its edge, the two outward normals lean apart by no
//! more than the largest draft, and the wall there is within the thickness limits. A point of an
//! edge meets it when its ball touches the other face, or its surface within one wall's thickness
//! past its edge. That allowance is a wall's rim crossed at a slant, where the two faces' edges do
//! not lie square across from each other (a cone's end, a drafted rim): the ball from a point
//! near one face's edge touches the other's surface just past its edge. Where that lies past the end of
//! the other face's parameter box, the search holds the ball at the box's side (not square): a
//! point within one wall of its own face's edge whose ball is held at the other face's edge meets
//! too, and gives no thickness. A point of an edge must
//! also lie across from the other face's boundary: its contact within one wall's thickness of an
//! edge of the other face ([`boundary_edges`]), so an opening in one face meets an opening in the
//! other, not the other face's material. Seams are not edges of a wall and are not read. Both
//! faces are read, each against the other. A pair is first read on a coarse grid ([`COARSE`]) of each face, and one
//! that meets nowhere there is not read further. The grid is evidence of what the faces share and of
//! how the thickness runs, not a bound: what the wall's thickness is proved to be is
//! [`offset_relation`]'s, made only for a pair whose every point met.
//!
//! **Blocked.** Faces of a body meet only along edges, so a face that shares no edge with either
//! face of the wall lies either wholly inside the wall or wholly outside it. Each such face whose
//! box comes near the wall's is tested at one of its points: inside the wall, its distances to the
//! two faces' surfaces add up to the wall's thickness at most, and its feet lie on the faces (within
//! one thickness of their trims). One that is inside (a void, a pocket's floor) is something
//! between the two faces: the pair is reported blocked. Every face is tested, not a sample of
//! rays. At most [`CLEAR_BALLS`] balls a pair, spread over the points that met, are also proved
//! clear of the other face's surface within the wall's tolerance ([`ball_clear_of`]: the local
//! search's contact is the nearest point), and a ball that is not is counted.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use std::collections::BTreeMap;

use crate::error::{Result, SolidError};
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::query::api_queries::{
    edge_closest_point, face_bounding_box, face_normal_at_uv, face_parameters_at_point,
    surface_closest_point,
};
use crate::query::distance_bound::surface_distance_lower_bound;
use crate::query::face::p1::point_on_face;
use crate::query::face_surface_feet;
use crate::surface::face_evaluation as fe;
use crate::surface::face_surface::FaceSurface;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::offset_wall::{
    medial_ball, mid_revolution, offset_bound, offset_relation, prove_kept_bound, Ball, Relation,
    Revolution, Side,
};
use crate::topology::brep::p1 as bp1;
use crate::topology::face::p2::{loops, outer_faceuse};
use crate::topology::loopuse::loop_edges;
use crate::topology::{edge, face};
use crate::{Brep, EdgeId, FaceId};

const OP: &str = "query::offset_wall::read_wall";

/// Cells along each side of a face's parameter box that [`read_wall`] reads it at.
pub const GRID: usize = 17;

/// Cells along each side of a face's parameter box that [`read_wall`] first reads it at: a pair
/// that meets nowhere on this grid of either face is no wall.
pub const COARSE: usize = 3;

/// The most balls of a pair [`read_wall`] proves clear of the face across ([`ball_clear_of`]).
pub const CLEAR_BALLS: usize = 25;

/// The most points of a face's edges [`read_wall`] takes.
pub const MAX_EDGE_POINTS: usize = 4096;

/// The points [`face_edge_points`] reads inside each edge.
pub const EDGE_POINTS: u32 = 8;

/// The most samples of a wall's thickness [`WallReading::field`] keeps.
pub const MAX_FIELD: usize = 256;

/// What a wall may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallLimits {
    /// The thinnest wall (mm).
    pub min_thickness: f64,
    /// The thickest wall (mm). Balls are sought up to this radius, so a wall up to twice as thick
    /// is still seen (and reported past the limit).
    pub max_thickness: f64,
    /// The largest angle between the two faces' normals, from straight apart (degrees).
    pub max_draft_degrees: f64,
    /// How far apart two points may be and be one (mm).
    pub slack: f64,
    /// How far the mid-surface may lie from the true one (mm), or with `tolerance_share`, the most
    /// it may: an offset wall is proved within twice a wall's tolerance ([`offset_relation`]'s
    /// budget), so its halfway offset is within it.
    pub tolerance: f64,
    /// A wall's tolerance as a share of its thickness, at most `tolerance`; 0 for `tolerance`
    /// itself whatever the thickness ([`WallLimits::tolerance_of`]).
    pub tolerance_share: f64,
}

impl WallLimits {
    /// Refuses limits that are not finite or in range ([`read_wall`]'s first step).
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for such limits.
    pub fn check(&self) -> Result<()> {
        let ok = self.min_thickness.is_finite()
            && self.min_thickness >= 0.0
            && self.max_thickness.is_finite()
            && self.max_thickness > 0.0
            && self.min_thickness <= self.max_thickness
            && self.max_draft_degrees.is_finite()
            && (0.0..90.0).contains(&self.max_draft_degrees)
            && self.slack.is_finite()
            && self.slack > 0.0
            && self.tolerance.is_finite()
            && self.tolerance > 0.0
            && self.tolerance_share.is_finite()
            && self.tolerance_share >= 0.0;
        if ok {
            Ok(())
        } else {
            Err(SolidError::invalid_input(
                OP,
                "wall limits must be finite: thicknesses 0 <= min <= max with max > 0, a draft \
                 from 0 to under 90 degrees, a positive slack and tolerance, a share not negative",
            ))
        }
    }

    /// The tolerance of a wall `thickness` thick: `tolerance`, or `tolerance_share` of the
    /// thickness when that is less (and the share is not 0).
    #[must_use]
    pub fn tolerance_of(&self, thickness: f64) -> f64 {
        if self.tolerance_share > 0.0 {
            (self.tolerance_share * thickness).min(self.tolerance)
        } else {
            self.tolerance
        }
    }
}

/// How one face of a pair read against the other ([`read_wall`]).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SideReading {
    /// Grid points inside the face.
    pub interior: usize,
    /// Of them, those that met the other face.
    pub met: usize,
    /// Of them, those whose ball found no face across within reach.
    pub missed: usize,
    /// Of them, those whose ball touched the other face's surface more than one wall's thickness
    /// past its edge, or not square (past its end), or where the two outward normals lie a right
    /// angle or more from straight apart (the other face faces the same way): the two faces do not
    /// cover the same part of the wall there.
    pub off: usize,
    /// Of them, those whose two normals lean further apart than the largest draft.
    pub steep: usize,
    /// Of them, those where the wall is thinner than the least thickness.
    pub too_thin: usize,
    /// Of them, those where the wall is thicker than the largest thickness.
    pub too_thick: usize,
    /// Edge points read.
    pub edges: usize,
    /// Of them, those that met the other face (or its surface within one wall past its edge).
    pub edges_met: usize,
    /// The largest angle between the two normals over the points that met or were steep, from
    /// straight apart (degrees).
    pub draft_degrees: f64,
}

impl SideReading {
    /// Whether every point read met the other face.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.interior > 0 && self.met == self.interior && self.edges_met == self.edges
    }
}

/// What [`read_wall`] found between two faces.
#[derive(Debug, Clone, PartialEq)]
pub struct WallReading {
    /// The first face read against the second, and the second against the first.
    pub sides: [SideReading; 2],
    /// The wall's thickness at points that met, from both faces: the ball's centre (a point of the
    /// mid-surface) and the diameter. At most [`MAX_FIELD`], spread over the points.
    pub field: Vec<(Point3, f64)>,
    /// The mean, least and greatest diameter of the balls at points that met; `None` with none.
    pub thickness: Option<[f64; 3]>,
    /// The first ball from inside the first face (the second's, when the first has none) that
    /// touched the other face square, met or not (too steep, too thin or too thick): how far a
    /// face across is, for a pair that is not a wall. `None` where every ball missed the other
    /// face or touched it off its end.
    pub first: Option<Ball>,
    /// A face crossing a ball of the wall, and where: something between the two faces.
    pub blocked: Option<(FaceId, Point3)>,
    /// Of the balls checked for a blockage (at most [`CLEAR_BALLS`]), those not proved clear of the
    /// other face's surface ([`ball_clear_of`], within the wall's tolerance): its contact may not
    /// be the nearest point, and the wall not as thick as read there.
    pub unproved_balls: usize,
    /// A point inside each face that met the other.
    pub inside: [Option<Point3>; 2],
    /// The holes (inner loops) of each face.
    pub holes: [usize; 2],
    /// The wall's tolerance ([`WallLimits::tolerance_of`] its mean thickness; the limits' own
    /// with no point met).
    pub tolerance: f64,
    /// Whether the wall is an offset wall ([`offset_relation`], within twice `tolerance`); asked
    /// only when both faces met everywhere they were read, their holes match and nothing lay
    /// between them, else [`Relation::Unproved`].
    pub relation: Relation,
}

impl WallReading {
    /// How far the first face across was, from the first face: the diameter of the first ball
    /// found ([`WallReading::first`]).
    #[must_use]
    pub fn nearest(&self) -> Option<f64> {
        self.first.map(|b| 2.0 * b.radius)
    }

    /// Whether the two faces met everywhere they were read, have as many holes, and nothing lies
    /// between them: the evidence that they bound one wall whole.
    #[must_use]
    pub fn whole(&self) -> bool {
        let [a, b] = &self.sides;
        let [ha, hb] = self.holes;
        a.whole() && b.whole() && ha == hb && self.blocked.is_none()
    }
}

/// Whether no point of `b`'s surface over its parameter box comes nearer `ball`'s centre than its
/// radius less `margin`: a certified lower bound of the distance ([`surface_distance_lower_bound`],
/// Bézier pieces subdivided until the bound reaches that or its budget runs out). The ball's
/// contact is the nearest point a local search found; this proves no other part of the surface
/// lies inside the ball by more than `margin`. `false` where the bound falls short or is refused.
///
/// # Errors
/// The kernel's cancellation.
pub fn ball_clear_of(k: &Kernel, ball: &Ball, b: &Side<'_>, margin: f64) -> Result<bool> {
    let want = (ball.radius - margin).max(0.0);
    match surface_distance_lower_bound(
        k,
        &b.face.surface,
        Some(&b.face.uv_domain),
        ball.centre,
        want,
    ) {
        Ok(lower) => Ok(lower >= want),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// At most `most` of `items`, spread evenly over them in order (all of them when there are no
/// more): a running count, no division.
fn spread<T>(items: &[T], most: usize) -> impl Iterator<Item = &T> {
    let len = items.len();
    let mut acc = len;
    items.iter().filter(move |_| {
        acc += most;
        if acc > len {
            acc -= len;
            true
        } else {
            false
        }
    })
}

/// How far face `fs` of `sheet`, a sheet made as face `f` of `b` offset by `depth` into its
/// material, lies from that exact offset, proved within `budget` ([`offset_bound`], each face's
/// kept bound proved first on the reader's own copy, [`prove_kept_bound`]): what a sheet built
/// halfway through a wall adds to its distance from the wall's true mid-surface. `None` where it
/// is not proved within `budget`, or either face has no surface to read.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `depth` or `budget` that is not finite and positive; the
/// kernel's cancellation, and its refusal of the faces.
pub fn sheet_offset_bound(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    sheet: &Brep,
    fs: FaceId,
    depth: f64,
    budget: f64,
) -> Result<Option<f64>> {
    let (Some((mut face, outward)), Some((mut made, _))) =
        (wall_face(k, b, f)?, wall_face(k, sheet, fs)?)
    else {
        return Ok(None);
    };
    if !(prove_kept_bound(k, &mut face.surface)? && prove_kept_bound(k, &mut made.surface)?) {
        return Ok(None);
    }
    offset_bound(
        k,
        &Side {
            face: &face,
            outward,
        },
        &made,
        depth,
        budget,
    )
}

/// The whole surface halfway through the analytic wall `thickness` thick whose face `f` holds
/// (near) `inside`, as the profile to turn about its axis ([`mid_revolution`]), and the point
/// halfway across from `inside`: `inside`'s foot on the face's surface taken `thickness / 2` into
/// the material along the outward normal there. A cone's generator spans the boxes of `f` and of
/// the faces `span` (its rims), and one thickness past them each way, so that every rim crosses
/// it. `None` for a face that is not a sphere, cone or torus, or a surface or normal that cannot
/// be read there.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `thickness` that is not finite and positive or an `inside`
/// that is not finite; the kernel's cancellation, and its refusal of the faces.
pub fn wall_mid_revolution(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    span: &[FaceId],
    inside: Point3,
    thickness: f64,
) -> Result<Option<(Revolution, Point3)>> {
    if !(thickness.is_finite()
        && thickness > 0.0
        && inside.to_array().iter().all(|x| x.is_finite()))
    {
        return Err(SolidError::invalid_input(
            OP,
            "a thickness or point that is not finite",
        ));
    }
    let Some((face, outward)) = wall_face(k, b, f)? else {
        return Ok(None);
    };
    let Some(implicit) = AnalyticSupport::of(&face.surface).map(|s| s.implicit()) else {
        return Ok(None);
    };
    let foot = match surface_closest_point(k, &face.surface, inside) {
        Ok(found) => found.uvs.first().map(|w| [w.x, w.y]),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(uv) = foot else {
        return Ok(None);
    };
    let (p, n) = match (fe::point(k, &face, uv), fe::normal(k, &face, uv)) {
        (Ok(p), Ok(n)) => (p, n * outward),
        (Err(e), _) | (_, Err(e)) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    let mid = p - n * (0.5 * thickness);
    let along = match implicit {
        Implicit::Cone { origin, axis, .. } => {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for g in std::iter::once(f).chain(span.iter().copied()) {
                let e = face_bounding_box(k, b, g, false)?;
                for x in [e.min.x, e.max.x] {
                    for y in [e.min.y, e.max.y] {
                        for z in [e.min.z, e.max.z] {
                            let at = (Point3::new(x, y, z) - origin).dot(axis);
                            lo = lo.min(at);
                            hi = hi.max(at);
                        }
                    }
                }
            }
            [lo - thickness, hi + thickness]
        }
        _ => [0.0, 0.0],
    };
    Ok(mid_revolution(&implicit, mid, along).map(|r| (r, mid)))
}

/// Face `f`'s surface over its parameter box, and which way its outward normal runs against the
/// surface's normal (read at the middle of the box from the face's outer use). The copy keeps the
/// surface's definition (an offset sheet's `S + d n`), which an evaluation copy drops, so a wall
/// between a sheet and its base is known by definition. `None` for a face
/// without a surface or an outer use, or one whose normal at the middle is degenerate.
///
/// # Errors
/// The kernel's cancellation, and its refusal of the face.
pub fn wall_face(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(FaceSurface, f64)>> {
    let Some(s) = face::surface(b, f)? else {
        return Ok(None);
    };
    let Some(fu) = outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let fs = FaceSurface {
        surface: s.clone_for_evaluation_keeping_definition()?,
        uv_domain: face::uv_domain(b, f)?,
        trims: true,
        scale: [1.0, 1.0],
    };
    let mid = fs.uv_domain.mid();
    let (natural, out) = match (
        fe::normal(k, &fs, [mid.x, mid.y]),
        face_normal_at_uv(k, b, f, mid, fu),
    ) {
        (Ok(n), Ok(o)) => (n, o.value),
        (Err(e), _) | (_, Err(e)) if e.is_cancelled() => return Err(e),
        _ => return Ok(None),
    };
    let sign = if natural.dot(out) >= 0.0 { 1.0 } else { -1.0 };
    Ok(Some((fs, sign)))
}

/// Points along the edges of face `f` ([`EDGE_POINTS`] inside each edge, at even fractions of its
/// parameter interval, never its ends), at most [`MAX_EDGE_POINTS`]; and how many holes the face
/// has (its loops past the first). An edge the face lies on both sides of (a seam) is not read:
/// it is no edge of a wall.
///
/// # Errors
/// The kernel's refusals of the face's topology and of the edges' curves.
pub fn face_edge_points(k: &Kernel, b: &Brep, f: FaceId) -> Result<(Vec<Point3>, usize)> {
    let all = loops(b, f, false, None)?;
    let holes = all.len().saturating_sub(1);
    let mut seen = Vec::new();
    let mut points = Vec::new();
    for l in all {
        for e in loop_edges(b, l)?.into_iter().flatten() {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            if edge::face_on_both_sides(b, e, f)? {
                continue;
            }
            let Some(curve) = edge::curve(b, e)? else {
                continue;
            };
            let interval = edge::interval(b, e)?;
            let (lo, hi) = (interval.min(), interval.max());
            for i in 1..=EDGE_POINTS {
                if points.len() >= MAX_EDGE_POINTS {
                    return Ok((points, holes));
                }
                let t = lo + (hi - lo) * (f64::from(i) / (f64::from(EDGE_POINTS) + 1.0));
                points.push(curve.evaluate_point(k, t)?);
            }
        }
    }
    Ok((points, holes))
}

/// The edges that bound face `f` (its loops' edges with a curve), less its seams: the edges of a
/// wall that face bounds.
///
/// # Errors
/// The kernel's refusals of the face's topology.
pub fn boundary_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    let mut out = Vec::new();
    for l in loops(b, f, false, None)? {
        for e in loop_edges(b, l)?.into_iter().flatten() {
            if out.contains(&e)
                || edge::face_on_both_sides(b, e, f)?
                || edge::curve(b, e)?.is_none()
            {
                continue;
            }
            out.push(e);
        }
    }
    Ok(out)
}

/// Whether `p` lies within `reach` of one of `edges` ([`edge_closest_point`]). An edge whose
/// nearest point is refused is not near.
///
/// # Errors
/// The kernel's cancellation.
fn near_boundary(k: &Kernel, b: &Brep, edges: &[EdgeId], p: Point3, reach: f64) -> Result<bool> {
    for &e in edges {
        match edge_closest_point(k, b, e, p) {
            Ok(c) if c.closest.distance <= reach => return Ok(true),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(false)
}

/// The pairs of `faces` (indices into it, the lower first) whose tight boxes come within `reach`
/// of each other on every axis: the only pairs that can bound a wall up to `reach` thick. A sweep
/// along x over the boxes sorted by their least x, so the work grows with the faces and the pairs
/// found, not with every two faces.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `reach` not finite or negative; those of the boxes.
pub fn wall_candidates(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    reach: f64,
) -> Result<Vec<[usize; 2]>> {
    if !(reach.is_finite() && reach >= 0.0) {
        return Err(SolidError::invalid_input(
            "query::offset_wall::wall_candidates",
            "a reach that is finite and not negative",
        ));
    }
    let mut boxes = Vec::new();
    for (i, &f) in faces.iter().enumerate() {
        k.check_cancelled("query::offset_wall::wall_candidates")?;
        let e = face_bounding_box(k, b, f, true)?;
        boxes.push((i, e));
    }
    boxes.sort_by(|p, q| p.1.min.x.total_cmp(&q.1.min.x));
    let mut out = Vec::new();
    for (n, (i, ei)) in boxes.iter().enumerate() {
        for (j, ej) in boxes.iter().skip(n + 1) {
            if ej.min.x > ei.max.x + reach {
                break;
            }
            let near = ej.min.y <= ei.max.y + reach
                && ei.min.y <= ej.max.y + reach
                && ej.min.z <= ei.max.z + reach
                && ei.min.z <= ej.max.z + reach;
            if near {
                out.push([(*i).min(*j), (*i).max(*j)]);
            }
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// One face's reading against the other ([`read_wall`]), as its points are read.
#[derive(Default)]
struct Read {
    side: SideReading,
    /// (point on the face, ball) at the points that met, interior first.
    met: Vec<(Point3, Ball)>,
    /// The first ball from inside the face that touched the other face square (or its surface
    /// within one wall past its edge): met, too steep, too thin or too thick.
    first: Option<Ball>,
    /// Where the next ball's search on the other face starts: the last square contact.
    guess: Option<[f64; 2]>,
}

/// The two faces of a pair, the first read against the second, and the limits they are read by.
#[derive(Clone, Copy)]
struct Pairing<'r, 's> {
    faces: [FaceId; 2],
    sides: [&'r Side<'s>; 2],
    /// The second face's boundary edges ([`boundary_edges`]).
    across: &'r [EdgeId],
    /// The first face's.
    own: &'r [EdgeId],
    limits: &'r WallLimits,
}

/// The parameters of the centres of a `cells` × `cells` grid over `side`'s parameter box that lie
/// on face `f` itself (inside its trims, within `slack`).
fn grid_uvs(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    side: &Side<'_>,
    cells: usize,
    slack: f64,
) -> Result<Vec<[f64; 2]>> {
    let [[u0, u1], [v0, v1]] = fe::face_domain(side.face);
    #[cfg(test)]
    tests::GRIDS.with(|n| n.set(n.get() + 1));
    let cell = |i: usize| (i as f64 + 0.5) / cells as f64;
    let mut out = Vec::new();
    for i in 0..cells {
        for j in 0..cells {
            k.check_cancelled(OP)?;
            let uv = [u0 + cell(i) * (u1 - u0), v0 + cell(j) * (v1 - v0)];
            let p = fe::point(k, side.face, uv)?;
            if point_on_face(k, b, f, p, slack)?.is_some() {
                out.push(uv);
            }
        }
    }
    Ok(out)
}

/// The parameters on face `f` of the points `edges` of its edges ([`face_edge_points`]), and how
/// many of the points had none (not found on the face's surface): read, and not met.
fn edge_uvs(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    edges: &[Point3],
    slack: f64,
) -> Result<(Vec<[f64; 2]>, usize)> {
    let within = slack.max(face::tolerance(b, f)?);
    let mut out = Vec::new();
    let mut unread = 0;
    for &p in edges.iter().take(MAX_EDGE_POINTS) {
        k.check_cancelled(OP)?;
        match face_parameters_at_point(k, b, f, p, within)? {
            Some(uv) => out.push([uv.x, uv.y]),
            None => unread += 1,
        }
    }
    Ok((out, unread))
}

/// The points of a face's edges as [`read_wall`] reads them ([`edge_uvs`]).
#[derive(Debug, Clone)]
struct EdgeSamples {
    /// Their parameters on the face.
    uvs: Vec<[f64; 2]>,
    /// How many of them had none.
    unread: usize,
    /// The face's holes.
    holes: usize,
}

/// The points of one body's faces that [`read_wall_with`] reads walls at, each face's found once
/// and kept for the other pairs it is in: they are the face's own (its grid, its edges), whatever
/// face it is read against. Only for one body, unchanged between the readings.
#[derive(Debug, Default)]
pub struct FaceSamples {
    /// [`grid_uvs`] of a face, by its cells and the bits of its slack.
    grids: BTreeMap<(FaceId, usize, u64), Vec<[f64; 2]>>,
    /// [`edge_uvs`] of a face, by the bits of its slack.
    edges: BTreeMap<(FaceId, u64), EdgeSamples>,
}

impl FaceSamples {
    /// [`grid_uvs`], found once.
    fn grid(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        side: &Side<'_>,
        cells: usize,
        slack: f64,
    ) -> Result<Vec<[f64; 2]>> {
        let key = (f, cells, slack.to_bits());
        if let Some(uvs) = self.grids.get(&key) {
            return Ok(uvs.clone());
        }
        let uvs = grid_uvs(k, b, f, side, cells, slack)?;
        self.grids.insert(key, uvs.clone());
        Ok(uvs)
    }

    /// The parameters of face `f`'s edge points ([`face_edge_points`], [`edge_uvs`]), found once.
    fn edges(&mut self, k: &Kernel, b: &mut Brep, f: FaceId, slack: f64) -> Result<EdgeSamples> {
        let key = (f, slack.to_bits());
        if let Some(samples) = self.edges.get(&key) {
            return Ok(samples.clone());
        }
        let (points, holes) = face_edge_points(k, b, f)?;
        let (uvs, unread) = edge_uvs(k, b, f, &points, slack)?;
        let samples = EdgeSamples { uvs, unread, holes };
        self.edges.insert(key, samples.clone());
        Ok(samples)
    }
}

/// The ball at `uv` of `a` that touches `other` ([`medial_ball`]), searched from `guess` on
/// `other`. One that does not touch square (its contact held on a side of the parameter box, as a
/// local search can be where the faces' parameters run differently, across a seam) is searched
/// again from the middle of `other`'s box and from the global nearest point of its surface to the
/// point, as is one that found no ball (a seed on a far fold of the other face); the first square
/// ball is taken, else the first found. A refused search is no ball. A search depends on its start
/// alone, so a start already searched from (the middle, while no contact was square yet) is not
/// searched from again, and the global nearest point is found only when the middle gave no square
/// ball.
fn ball_at(
    k: &Kernel,
    a: &Side<'_>,
    uv: [f64; 2],
    other: &Side<'_>,
    guess: [f64; 2],
    limits: &WallLimits,
) -> Result<Option<Ball>> {
    let solve = |seed: [f64; 2]| -> Result<Option<Ball>> {
        #[cfg(test)]
        tests::BALLS.with(|n| n.set(n.get() + 1));
        match medial_ball(k, a, uv, other, seed, limits.max_thickness, limits.slack) {
            Ok(ball) => Ok(ball),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let first = solve(guess)?;
    if first.is_some_and(|ball| ball.square) {
        return Ok(first);
    }
    let same = |x: [f64; 2], y: [f64; 2]| x.map(f64::to_bits) == y.map(f64::to_bits);
    let middle = {
        let m = other.face.uv_domain.mid();
        [m.x, m.y]
    };
    let mut found = first;
    if !same(middle, guess) {
        match solve(middle)? {
            Some(ball) if ball.square => return Ok(Some(ball)),
            ball => found = found.or(ball),
        }
    }
    let global = match fe::point(k, a.face, uv)
        .and_then(|p| surface_closest_point(k, &other.face.surface, p))
    {
        Ok(near) => near.uvs.first().map(|w| [w.x, w.y]),
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => None,
    };
    if let Some(seed) = global.filter(|&seed| !same(seed, guess) && !same(seed, middle)) {
        match solve(seed)? {
            Some(ball) if ball.square => return Ok(Some(ball)),
            ball => found = found.or(ball),
        }
    }
    Ok(found)
}

/// Reads the points `uvs` of the pair's first face against its second, into `read`: points
/// inside the face, or of its edges (`on_edge`), as the module docs say.
fn read_points(
    k: &Kernel,
    b: &mut Brep,
    pairing: Pairing<'_, '_>,
    uvs: &[[f64; 2]],
    on_edge: bool,
    read: &mut Read,
) -> Result<()> {
    let Pairing {
        faces: [_, fb],
        sides: [a, other],
        limits,
        ..
    } = pairing;
    let cos_draft = det::cos(limits.max_draft_degrees * core::f64::consts::PI / 180.0);
    let draft_of =
        |ball: &Ball| det::acos((-ball.opposed).clamp(-1.0, 1.0)) * 180.0 / core::f64::consts::PI;
    let middle = {
        let m = other.face.uv_domain.mid();
        [m.x, m.y]
    };
    for &uv in uvs {
        k.check_cancelled(OP)?;
        let side = &mut read.side;
        if on_edge {
            side.edges += 1;
        } else {
            side.interior += 1;
        }
        let guess = read.guess.unwrap_or(middle);
        let Some(ball) = ball_at(k, a, uv, other, guess, limits)? else {
            if !on_edge {
                side.missed += 1;
            }
            continue;
        };
        // a contact not square is no start for the next search
        if ball.square {
            read.guess = Some(ball.contact_uv);
        }
        let thickness = 2.0 * ball.radius;
        // the other face, or its surface within one wall past its edge: a wall's rim crossed at
        // a slant, where the ball from a point near one face's edge touches past the other's
        let rim = thickness.max(limits.slack);
        if on_edge {
            // across from the other face's boundary, not its material
            if near_boundary(k, b, pairing.across, ball.contact, rim)? {
                side.edges_met += 1;
            }
            continue;
        }
        // normals a right angle or more from straight apart face the same way: the other face is
        // not across the material from this one (a void's face behind it), not a steep wall
        let touches = ball.square
            && ball.opposed < 0.0
            && point_on_face(k, b, fb, ball.contact, rim)?.is_some();
        if !touches {
            // A point within one wall of its own face's edge whose ball is held at the other
            // face's edge: a rim crossed at a slant, where the true ball touches the other
            // surface past the end of its parameter box (a cone's end). It meets, but its
            // ball (held, not square) gives no thickness.
            let at_rim = !ball.square
                && ball.opposed < 0.0
                && near_boundary(k, b, pairing.own, ball.on_first, rim)?
                && near_boundary(k, b, pairing.across, ball.contact, limits.slack.max(1e-5))?;
            if at_rim {
                side.met += 1;
            } else {
                side.off += 1;
            }
            continue;
        }
        if read.first.is_none() {
            read.first = Some(ball);
        }
        if ball.opposed > -cos_draft {
            side.steep += 1;
            side.draft_degrees = side.draft_degrees.max(draft_of(&ball));
        } else if thickness < limits.min_thickness - limits.slack {
            side.too_thin += 1;
        } else if thickness > limits.max_thickness + limits.slack {
            side.too_thick += 1;
        } else {
            side.met += 1;
            side.draft_degrees = side.draft_degrees.max(draft_of(&ball));
            read.met.push((ball.on_first, ball));
        }
    }
    Ok(())
}

/// The insides of the pair's first face, read against the second on a `cells` × `cells` grid.
fn read_inside(
    k: &Kernel,
    b: &mut Brep,
    pairing: Pairing<'_, '_>,
    cells: usize,
    samples: &mut FaceSamples,
) -> Result<Read> {
    let [fa, _] = pairing.faces;
    let uvs = samples.grid(k, b, fa, pairing.sides[0], cells, pairing.limits.slack)?;
    let mut read = Read::default();
    read_points(k, b, pairing, &uvs, false, &mut read)?;
    Ok(read)
}

/// The edges of the pair's first face, read against the second into `read`.
fn read_edges(
    k: &Kernel,
    b: &mut Brep,
    pairing: Pairing<'_, '_>,
    read: &mut Read,
    samples: &mut FaceSamples,
) -> Result<usize> {
    let [fa, _] = pairing.faces;
    let EdgeSamples { uvs, unread, holes } = samples.edges(k, b, fa, pairing.limits.slack)?;
    read.side.edges += unread;
    read_points(k, b, pairing, &uvs, true, read)?;
    Ok(holes)
}

/// Whether the boxes `p` and `q` come within `reach` of each other on every axis.
fn boxes_meet(p: &Extent3d, q: &Extent3d, reach: f64) -> bool {
    p.min.x <= q.max.x + reach
        && q.min.x <= p.max.x + reach
        && p.min.y <= q.max.y + reach
        && q.min.y <= p.max.y + reach
        && p.min.z <= q.max.z + reach
        && q.min.z <= p.max.z + reach
}

/// The reading of a pair that is no wall: nothing met from the coarse or the first reading.
fn no_wall(
    sides: [SideReading; 2],
    first: Option<Ball>,
    holes: [usize; 2],
    limits: &WallLimits,
) -> WallReading {
    WallReading {
        sides,
        field: Vec::new(),
        thickness: None,
        first,
        blocked: None,
        unproved_balls: 0,
        inside: [None, None],
        holes,
        tolerance: limits.tolerance_of(limits.max_thickness),
        relation: Relation::Unproved,
    }
}

/// A face of `b` inside the wall `thickness` thick between faces `fa` and `fb`, and a point of it
/// there (module docs, *Blocked*): of the faces that share no edge with `fa` or `fb` and whose box
/// comes within `thickness` of theirs, the first with a point that lies in the wall over both
/// faces themselves (as [`wall_holds`], its feet on the faces within `slack`). The point is the face's at the middle of its parameter box when that lies on
/// the face, else the first of its edge points ([`face_edge_points`]). `None` when no face is.
///
/// # Errors
/// The kernel's cancellation, and its refusals of the faces.
fn face_inside(
    k: &Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    thickness: f64,
    slack: f64,
) -> Result<Option<(FaceId, Point3)>> {
    let [fa, fb] = faces;
    let mut touching = vec![fa, fb];
    for f in faces {
        for l in loops(b, f, false, None)? {
            for e in loop_edges(b, l)?.into_iter().flatten() {
                for g in edge::faces(b, e, None)? {
                    if !touching.contains(&g) {
                        touching.push(g);
                    }
                }
            }
        }
    }
    let wall = face_bounding_box(k, b, fa, false)?.union(&face_bounding_box(k, b, fb, false)?);
    for g in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if touching.contains(&g)
            || !boxes_meet(&face_bounding_box(k, b, g, false)?, &wall, thickness)
        {
            continue;
        }
        let middle = match wall_face(k, b, g)? {
            Some((s, _)) => {
                let m = s.uv_domain.mid();
                let p = fe::point(k, &s, [m.x, m.y])?;
                point_on_face(k, b, g, p, slack)?.map(|_| p)
            }
            None => None,
        };
        let point = match middle {
            Some(p) => Some(p),
            None => face_edge_points(k, b, g)?.0.first().copied(),
        };
        if let Some(p) = point {
            if holds(k, b, faces, thickness, &[p], slack, slack)? {
                return Ok(Some((g, p)));
            }
        }
    }
    Ok(None)
}

/// The evidence that faces `fa` and `fb` of `b` bound one wall (module docs): each face read
/// against the other at its grid and its edges ([`face_edge_points`]), the thickness the balls
/// give, whether something lies between them, and, for a pair whose every point met, whether the
/// wall is an offset wall within twice `limits.tolerance` ([`offset_relation`]). `Ok(None)` for a
/// face without a surface or an outer use.
///
/// A pair is first read on a [`COARSE`] × [`COARSE`] grid of each face: where points of both lie
/// on their faces and none meets the other, the pair is no wall and is not read further (its
/// sides are that reading's). The first face's edges, and the second face, are read only once a
/// point inside the first met. So a pair that is no wall costs a few balls, whatever its faces.
///
/// # Errors
/// [`SolidError::InvalidInput`] for limits that are not finite or in range, or a face listed
/// twice; the kernel's cancellation, and its refusals of the faces.
pub fn read_wall(
    k: &Kernel,
    b: &mut Brep,
    fa: FaceId,
    fb: FaceId,
    limits: &WallLimits,
) -> Result<Option<WallReading>> {
    read_wall_with(k, b, fa, fb, limits, &mut FaceSamples::default())
}

/// [`read_wall`], the points of the two faces taken from `samples` where another pair of the same
/// body has read them, and kept there: for a caller that reads many pairs of one body.
///
/// # Errors
/// As [`read_wall`].
pub fn read_wall_with(
    k: &Kernel,
    b: &mut Brep,
    fa: FaceId,
    fb: FaceId,
    limits: &WallLimits,
    samples: &mut FaceSamples,
) -> Result<Option<WallReading>> {
    limits.check()?;
    if fa == fb {
        return Err(SolidError::invalid_input(OP, "two faces, not one twice"));
    }
    let (Some((face_a, out_a)), Some((face_b, out_b))) =
        (wall_face(k, b, fa)?, wall_face(k, b, fb)?)
    else {
        return Ok(None);
    };
    let (sa, sb) = (
        Side {
            face: &face_a,
            outward: out_a,
        },
        Side {
            face: &face_b,
            outward: out_b,
        },
    );
    let (edges_a, edges_b) = (boundary_edges(b, fa)?, boundary_edges(b, fb)?);
    let ab = Pairing {
        faces: [fa, fb],
        sides: [&sa, &sb],
        across: &edges_b,
        own: &edges_a,
        limits,
    };
    let ba = Pairing {
        faces: [fb, fa],
        sides: [&sb, &sa],
        across: &edges_a,
        own: &edges_b,
        limits,
    };
    let holes_of = |b: &Brep, f: FaceId| -> Result<usize> {
        Ok(loops(b, f, false, None)?.len().saturating_sub(1))
    };
    // coarse: a pair whose faces both read somewhere and meet nowhere is no wall
    let (ca, cb) = (
        read_inside(k, b, ab, COARSE, samples)?,
        read_inside(k, b, ba, COARSE, samples)?,
    );
    if ca.side.interior > 0 && cb.side.interior > 0 && ca.side.met == 0 && cb.side.met == 0 {
        let holes = [holes_of(b, fa)?, holes_of(b, fb)?];
        return Ok(Some(no_wall(
            [ca.side, cb.side],
            ca.first.or(cb.first),
            holes,
            limits,
        )));
    }
    let mut ra = read_inside(k, b, ab, GRID, samples)?;
    // a pair that meets nowhere from the first face is not a wall: the rest is not read
    if ra.side.met == 0 {
        let holes = [holes_of(b, fa)?, holes_of(b, fb)?];
        return Ok(Some(no_wall(
            [ra.side, SideReading::default()],
            ra.first.or(cb.first),
            holes,
            limits,
        )));
    }
    let holes_a = read_edges(k, b, ab, &mut ra, samples)?;
    let mut rb = read_inside(k, b, ba, GRID, samples)?;
    let holes_b = read_edges(k, b, ba, &mut rb, samples)?;
    let holes = [holes_a, holes_b];
    let balls: Vec<f64> = ra
        .met
        .iter()
        .chain(&rb.met)
        .map(|(_, m)| 2.0 * m.radius)
        .collect();
    let thickness = (!balls.is_empty()).then(|| {
        let mean = balls.iter().sum::<f64>() / balls.len() as f64;
        let least = balls.iter().copied().fold(f64::INFINITY, f64::min);
        let most = balls.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        [mean, least, most]
    });
    let tolerance = thickness.map_or_else(
        || limits.tolerance_of(limits.max_thickness),
        |[mean, ..]| limits.tolerance_of(mean),
    );
    // something between the faces: a face of the body inside the wall; and the balls' contacts
    // proved the nearest points of the other face's surface
    let blocked = match thickness {
        Some([_, _, most]) => face_inside(k, b, [fa, fb], most, limits.slack)?,
        None => None,
    };
    let mut unproved_balls = 0;
    for (_, ball) in spread(&ra.met, CLEAR_BALLS) {
        k.check_cancelled(OP)?;
        if !ball_clear_of(k, ball, &sb, tolerance)? {
            unproved_balls += 1;
        }
    }
    let both: Vec<&(Point3, Ball)> = ra.met.iter().chain(&rb.met).collect();
    let field = spread(&both, MAX_FIELD)
        .map(|(_, m)| (m.centre, 2.0 * m.radius))
        .collect();
    let mut reading = WallReading {
        sides: [ra.side, rb.side],
        field,
        thickness,
        first: ra.first,
        blocked,
        unproved_balls,
        inside: [ra.met.first().map(|m| m.0), rb.met.first().map(|m| m.0)],
        holes,
        tolerance,
        relation: Relation::Unproved,
    };
    if let Some([mean, ..]) = thickness.filter(|_| reading.whole()) {
        // a bound built with "Certify geometry" off is proved first, on the reader's own copies
        let (mut pa, mut pb) = (face_a.clone(), face_b.clone());
        prove_kept_bound(k, &mut pa.surface)?;
        prove_kept_bound(k, &mut pb.surface)?;
        let (sa, sb) = (
            Side {
                face: &pa,
                outward: out_a,
            },
            Side {
                face: &pb,
                outward: out_b,
            },
        );
        reading.relation = offset_relation(k, &sa, &sb, mean, 2.0 * tolerance)?;
    }
    Ok(Some(reading))
}

/// Whether every one of `points` lies in the wall `thickness` thick between faces `fa` and `fb`
/// of `b`, within `slack`: its distances to the two faces' surfaces (their feet,
/// [`face_surface_feet`]) add up to no more than `thickness + slack`, and each foot lies on its face
/// or within one `thickness` past its trims (a wall's rim crossed at a slant). Inside an offset
/// wall the distances add up to its thickness exactly; outside it, to more. A point over an
/// opening of either face wider than the wall, whose foot lies in the opening, is not in the wall.
/// True for no points.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a `thickness` or `slack` not finite and positive; those of the
/// feet and of the faces' trims.
pub fn wall_holds(
    k: &Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    thickness: f64,
    points: &[Point3],
    slack: f64,
) -> Result<bool> {
    if !(thickness.is_finite() && thickness > 0.0 && slack.is_finite() && slack > 0.0) {
        return Err(SolidError::invalid_input(
            "query::offset_wall::wall_holds",
            "a thickness and a slack that are finite and positive",
        ));
    }
    holds(k, b, faces, thickness, points, slack, thickness)
}

/// [`wall_holds`], with each foot on its face within `past` of its trims.
fn holds(
    k: &Kernel,
    b: &mut Brep,
    faces: [FaceId; 2],
    thickness: f64,
    points: &[Point3],
    slack: f64,
    past: f64,
) -> Result<bool> {
    if points.is_empty() {
        return Ok(true);
    }
    let [fa, fb] = faces;
    let (da, db) = (
        face_surface_feet(k, b, fa, points)?,
        face_surface_feet(k, b, fb, points)?,
    );
    let surfaces = [wall_face(k, b, fa)?, wall_face(k, b, fb)?];
    for ((p, x), y) in points.iter().zip(&da).zip(&db) {
        let mut sum = 0.0;
        for ((f, foot), surface) in [(fa, x), (fb, y)].into_iter().zip(&surfaces) {
            // A point square over neither the surface nor its sides (beside a face's edge, where
            // a square rim meets it) is read by the nearest point within the face's box: a point
            // of the surface, so its distance is no less than the true one, and a sum within the
            // thickness still says the point is in the wall.
            let (point, distance) = match (foot, surface) {
                (Some(foot), _) => (foot.point, foot.distance),
                (None, Some((s, _))) => match fe::nearest_from_middle(k, s, *p) {
                    Ok(n) => (n.point, n.distance),
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Ok(false),
                },
                (None, None) => return Ok(false),
            };
            if point_on_face(k, b, f, point, past)?.is_none() {
                return Ok(false);
            }
            sum += distance;
        }
        if sum > thickness + slack {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
#[path = "offset_wall_tests.rs"]
mod tests;

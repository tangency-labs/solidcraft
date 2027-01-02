//! A concave round whose end lies on the wall of an opening cut beside it: the round carried
//! on across the opening, as if the opening were cut after the round (tangency-labs/solidcraft
//! #20515).
//!
//! Not upstream (solidcore's). A concave round (one that adds material) along the edge where
//! two faces meet ends where that edge meets a third face, the end face. Where the end face is
//! the wall of an opening (a pocket or a slot cut down into the part past the edge's end), the
//! round's two faces fall away into the opening there, and the End is refused
//! ([`crate::blend::fillet_executive::NoRoomReason::EndOverflowsSideEdge`]): the round's
//! contact line on one face misses the edge where that face meets the end face. The round the
//! part is drawn for is the one on the part before the opening was cut, the opening then cut
//! through it: the round runs on across the opening and the opening's walls cut it off.
//!
//! [`plan`] decides where that applies and measures it. The application then:
//!
//! 1. builds the opening's column: the floor's outline seen along the walls' direction
//!    ([`PastOpening::profile`], each boundary edge's wall's trace, as
//!    [`crate::blend::fill_past_rim`] reads it) extruded along the direction from the floor
//!    to above the end face ([`PastOpening::levels`], trimmed by [`PastOpening::floor_bound`]
//!    when the floor is a tilted plane or a cone about the direction). Its sides are the opening's walls'
//!    own surfaces, so it lies within the part's own outline wherever the opening's walls do
//!    (an opening that breaks out through the part's outer wall has that wall among its walls,
//!    and the column stops there);
//! 2. fills the column with the material of the round's two faces carried on
//!    ([`PastOpening::supports`]: what lies behind each face's plane, or within or outside its
//!    cylinder or cone, each solid reaching past the column), below the faces the opening's
//!    walls rise to over its floor ([`PastOpening::lids`]: the part's top it was cut down
//!    from), less the part: the two faces run on across the opening and the edge between them
//!    with them, within the part's own outline. The part's curves the fill cuts at the
//!    column's sides are joined again ([`join_run_on`]);
//! 3. rounds the edges on that body (the picked ones and their run-on inside the column);
//! 4. cuts the opening again: the column less the part as it was. What the round adds outside
//!    the column is then the round on the part before the opening, and nothing of the fill is
//!    left.
//!
//! The faces' kinds are read from the surfaces exactly (a plane, cylinder or cone, or a
//! B-spline that is one: of the kind's standard structure, or on it to the rounding of its
//! points; one only within its face's tolerance at sampled points does not decide it); the floor is the face the end face stands on whose
//! boundary faces are all ruled along one direction ([`crate::blend::fill_past_rim::SQUARE`])
//! and whose material faces down that direction, the end lying above it.

use crate::blend::chamfer_side::outward;
use crate::blend::fill_past_rim::{
    exact_implicit_of, exact_ruling, faces_profile, frame_square_to, seen, walls_direction, Piece,
    Ruling,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::math::Vec2;
use crate::prism::profile::{Loop2, Seg2};
use crate::query::api_queries::face_bounding_box;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::implicit::Implicit;
use crate::topology::brep::seam_turn::join_split_ends;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, SolidError, Vec3};

const OP: &str = "blend::past_opening::plan";

/// How far the column reaches past the end face above (and below a floor trimmed by
/// [`PastOpening::floor_bound`]), and the support solids past the column, in radii of the
/// round: room for the round's section about the edge.
const MARGIN: f64 = 4.0;

/// How near the picked edges' middles lie to the filled part's edges that carry them, and the
/// walls' edges to the floor's outline seen along the walls, in sizes of the part
/// ([`PastOpening::tolerance`]): the booleans that build the fill rebuild the faces' trims, and
/// the outline is read from the floor's edges' ends.
const FIND: f64 = 1e-6;

/// The material of one of the round's faces carried on across the opening, as a solid
/// reaching past the column every way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Support {
    /// What lies behind a plane: the prism of the square `outline` in the frame (`origin`,
    /// `x`, `y`, with `x` × `y` the plane's outward normal) from `from` to `to` along that
    /// normal.
    Behind {
        /// A point of the plane, the frame's origin.
        origin: Point3,
        /// The frame's first unit direction, in the plane.
        x: Vec3,
        /// The frame's second unit direction, in the plane.
        y: Vec3,
        /// The square, in (`x`, `y`) from `origin`.
        outline: [[f64; 2]; 4],
        /// Where the prism starts along the outward normal (behind the plane).
        from: f64,
        /// Where it ends: the plane.
        to: f64,
    },
    /// A cylinder or cone about a line: the solid of the profile (`axis_from`, `rim_from`,
    /// `rim_to`, `axis_to`: two points on the axis and the surface's points square to them)
    /// turned once about the axis through `axis_from` along the unit `axis`; the material is
    /// that solid (`inside`) or what lies outside it.
    Turned {
        /// The axis's point at the solid's start.
        axis_from: Point3,
        /// The surface's point square to it (`axis_from` itself at a cone's apex).
        rim_from: Point3,
        /// The surface's point at the solid's end (`axis_to` itself at a cone's apex).
        rim_to: Point3,
        /// The axis's point at the solid's end.
        axis_to: Point3,
        /// The unit axis.
        axis: Vec3,
        /// Whether the material lies within the surface (else outside it).
        inside: bool,
    },
}

/// Where a concave round's end on an opening's wall is carried on across the opening, and the
/// solids that build it (the module's steps).
#[derive(Debug, Clone, PartialEq)]
pub struct PastOpening {
    /// The face the round ends on: a wall of the opening.
    pub wall: FaceId,
    /// The face the opening's walls stand on.
    pub floor: FaceId,
    /// The unit direction the walls are ruled along, up out of the opening.
    pub direction: Vec3,
    /// The profile's frame, square to the direction: its origin and unit `x` and `y`, with
    /// `x` × `y` the direction.
    pub frame: [Vec3; 3],
    /// The floor's outline seen along the direction, in the frame: the outer loop
    /// counter-clockwise first, then the holes clockwise.
    pub profile: Vec<Vec<Piece>>,
    /// The column's extent along the direction from the frame's origin.
    pub levels: [f64; 2],
    /// The void side of the floor, when the floor is a tilted plane or a cone about
    /// [`Self::direction`]: trimming the column to this side keeps it from reaching below the
    /// floor through a thin back wall. `None` when [`Self::levels`]`[0]` already stops at a
    /// perpendicular planar floor, or when the floor has no such bounding surface.
    pub floor_bound: Option<Support>,
    /// The material of the round's two faces at its end, carried on.
    pub supports: [Support; 2],
    /// The material of the faces the opening's walls rise to over the floor (the part's top
    /// where the opening was cut down from it): the fill stays below them, within the part's
    /// own outline.
    pub lids: Vec<Support>,
    /// The point where the round's edge meets the wall.
    pub end: Point3,
    /// A point on the edge's line just past its end, inside the opening: outside the part, in
    /// the column.
    pub beyond: Point3,
    /// The part's tolerance for finding the edges again ([`edges_through`]).
    pub tolerance: f64,
}

/// The edges of `b` through `p`: those `p` lies on, within `tol` of the edge's own trimmed
/// curve and on each of its faces. Lying on both faces is not enough: two spans of one
/// curve between the same two faces (parted by a rib across them) both have `p` on their
/// faces, and only the span holding `p` is the edge meant.
///
/// # Errors
/// The kernel's errors reading the edges, measuring the point from their curves and
/// classifying it on their faces.
pub fn edges_through(k: &Kernel, b: &mut Brep, p: Point3, tol: f64) -> Result<Vec<EdgeId>> {
    let mut out = Vec::new();
    for e in b.edge_list().to_vec() {
        let faces = edge::faces(b, e, None)?;
        if faces.is_empty() {
            continue;
        }
        let mut on = true;
        for f in faces {
            if crate::query::face::p1::point_on_face(k, b, f, p, tol)?.is_none() {
                on = false;
                break;
            }
        }
        if on && crate::query::edge::closest_point(k, b, e, p)?.is_some_and(|c| c.distance <= tol) {
            out.push(e);
        }
    }
    Ok(out)
}

/// The vertices `at` of `b` taken out where the fill split one curve of the part: a vertex
/// joining only two edges between the same two faces, G1 there, the two edges joined into one
/// ([`join_split_ends`], as a seam split's ends are), and the UV trims of the faces around it
/// made again. The part's edges carried on across an opening are each one curve the fill's
/// booleans cut at the opening's walls: the round's end reads its side edges whole. A vertex
/// that joins anything else stays as it is.
///
/// # Errors
/// Those of the joins and of making the trims; the body is then left as the failing step left
/// it: the caller works on a copy.
pub fn join_run_on(k: &mut Kernel, b: &mut Brep, at: &[VertexId]) -> Result<()> {
    for &v in at {
        if !b.vertex_list().contains(&v) {
            continue;
        }
        let faces = vertex::faces(b, v)?;
        let [f, g] = faces.as_slice() else {
            continue;
        };
        let (f, g) = (*f, *g);
        // a join the two curves' kinds refuse leaves the vertex
        let joined = b.with_rollback_untouched(
            |b| {
                join_split_ends(k, b, f, &[v])?;
                if b.face(g).is_ok() {
                    join_split_ends(k, b, g, &[])?;
                }
                Ok(())
            },
            Result::is_ok,
        );
        match joined {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(()) | Err(_) => {}
        }
    }
    Ok(())
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// The material of the face `f` beside the edge use `u` at its parameter `t`, as a solid
/// reaching past the box of corners `corners` (a cone's ending at its apex where the box
/// reaches it); `None` for a face not on a plane, cylinder or cone.
fn support(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    u: crate::topology::EdgeuseId,
    t: f64,
    corners: &[Point3],
    reach: f64,
) -> Result<Option<Support>> {
    let Some(implicit) = exact_implicit_of(k, b, f)? else {
        return Ok(None);
    };
    let (_, n) = outward(k, b, u, t)?;
    let p = evaluate_binormal(k, b, u, t, false, &BinormalOptions::default())?.point;
    Ok(match implicit {
        Implicit::Plane { normal, .. } => {
            let normal = if normal.dot(n) < 0.0 {
                normal * -1.0
            } else {
                normal
            };
            let x = crate::blend::fill_past_rim::any_square_to(normal)?;
            let y = normal.cross(x);
            let mut centre = Vec3::new(0.0, 0.0, 0.0);
            for c in corners {
                centre += *c;
            }
            centre *= 1.0 / (corners.len().max(1) as f64);
            let at = centre - normal * (centre - p).dot(normal);
            let s = reach;
            Some(Support::Behind {
                origin: at,
                x,
                y,
                outline: [[-s, -s], [s, -s], [s, s], [-s, s]],
                from: -2.0 * reach,
                to: 0.0,
            })
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let height = |q: Point3| (q - origin).dot(axis);
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for c in corners {
                lo = lo.min(height(*c));
                hi = hi.max(height(*c));
            }
            if !(lo.is_finite() && hi.is_finite()) {
                return Ok(None);
            }
            // the corners are the column's, its margin past the floor and the end face in them;
            // a cone's apex among them ends the turned profile there: within the cone there is
            // nothing past it, and without it everything is
            if tan_angle != 0.0 {
                let apex = -radius / tan_angle;
                if radius + tan_angle * lo < 0.0 {
                    lo = apex;
                }
                if radius + tan_angle * hi < 0.0 {
                    hi = apex;
                }
            }
            let (r0, r1) = (
                (radius + tan_angle * lo).max(0.0),
                (radius + tan_angle * hi).max(0.0),
            );
            if !(hi > lo && (r0 > 0.0 || r1 > 0.0)) {
                return Ok(None);
            }
            let v = p - origin;
            let radial = v - axis * v.dot(axis);
            let Ok(out) = radial.unitize() else {
                return Ok(None);
            };
            // the material within the surface where the face's outward normal leans away from
            // the axis
            let inside = radial.dot(n) > 0.0;
            let (a0, a1) = (origin + axis * lo, origin + axis * hi);
            // the profile on the far side of the axis from the end: the turned solid's seam
            // stays out of the opening, so its face there is one with the part's
            let back = out * -1.0;
            Some(Support::Turned {
                axis_from: a0,
                // at the apex the rim is the axis's own point
                rim_from: if r0 > 0.0 { a0 + back * r0 } else { a0 },
                rim_to: if r1 > 0.0 { a1 + back * r1 } else { a1 },
                axis_to: a1,
                axis,
                inside,
            })
        }
        _ => None,
    })
}

/// The column's profile box in the frame: each piece's ends, and an arc's whole circle.
fn profile_box(profile: &[Vec<Piece>]) -> Option<[[f64; 2]; 2]> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let mut take = |p: [f64; 2]| {
        for ((l, h), v) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
            *l = l.min(v);
            *h = h.max(v);
        }
    };
    for piece in profile.iter().flatten() {
        match *piece {
            Piece::Line { a, b } => {
                take(a);
                take(b);
            }
            Piece::Arc { center, radius, .. } => {
                take([center[0] - radius, center[1] - radius]);
                take([center[0] + radius, center[1] + radius]);
            }
        }
    }
    (lo.iter().chain(&hi).all(|x| x.is_finite())).then_some([lo, hi])
}

/// The levels of a face's box's corners along `d` from `origin`: least and greatest.
fn face_levels(k: &Kernel, b: &Brep, f: FaceId, origin: Point3, d: Vec3) -> Result<[f64; 2]> {
    let ext = face_bounding_box(k, b, f, true)?;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..8 {
        let c = Point3::new(
            if i & 1 == 0 { ext.min.x } else { ext.max.x },
            if i & 2 == 0 { ext.min.y } else { ext.max.y },
            if i & 4 == 0 { ext.min.z } else { ext.max.z },
        );
        let h = (c - origin).dot(d);
        lo = lo.min(h);
        hi = hi.max(h);
    }
    Ok([lo, hi])
}

/// Whether `q` (in the frame) lies on the profile's boundary, within `tol`.
fn on_profile(profile: &[Vec<Piece>], q: [f64; 2], tol: f64) -> bool {
    profile
        .iter()
        .flatten()
        .any(|piece| on_piece(piece, q, tol))
}

/// Whether `q` lies on the profile's piece `piece`, within `tol`.
fn on_piece(piece: &Piece, q: [f64; 2], tol: f64) -> bool {
    match *piece {
        Piece::Line { a, b } => {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let s = if len2 > 0.0 {
                (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            crate::math::det::hypot(q[0] - a[0] - s * dx, q[1] - a[1] - s * dy) <= tol
        }
        Piece::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let (vx, vy) = (q[0] - center[0], q[1] - center[1]);
            if (crate::math::det::hypot(vx, vy) - radius).abs() > tol {
                return false;
            }
            // the angle from the arc's start, the way it sweeps
            let turn = std::f64::consts::TAU;
            let along = (crate::math::det::atan2(vy, vx) - start) * sweep.signum();
            let along = along.rem_euclid(turn);
            let slack = if radius > 0.0 { tol / radius } else { 0.0 };
            along <= sweep.abs() + slack || along >= turn - slack
        }
    }
}

/// Whether the profile holds `q`, by the even-odd rule over its loops; `None` where that is not
/// decided (`q` on the boundary).
fn in_profile(profile: &[Vec<Piece>], q: [f64; 2]) -> Option<bool> {
    let v = |p: [f64; 2]| Vec2::new(p[0], p[1]);
    let mut held = false;
    for pieces in profile {
        let ring = Loop2 {
            segs: pieces
                .iter()
                .map(|piece| match *piece {
                    Piece::Line { a, b } => Seg2::Line { a: v(a), b: v(b) },
                    Piece::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    } => Seg2::Arc {
                        center: v(center),
                        radius,
                        start,
                        sweep,
                    },
                })
                .collect(),
        };
        held ^= ring.holds(v(q))?;
    }
    Some(held)
}

/// How far the line from the frame's origin along `dir` runs, in lengths of `dir`, before it next
/// meets the profile's boundary, farther than `tol` from the origin; `None` where it does not.
fn next_crossing(profile: &[Vec<Piece>], dir: [f64; 2], tol: f64) -> Option<f64> {
    let len = crate::math::det::hypot(dir[0], dir[1]);
    if !(len.is_finite() && len > 0.0) {
        return None;
    }
    let unit = [dir[0] / len, dir[1] / len];
    let mut first: Option<f64> = None;
    for piece in profile.iter().flatten() {
        let met = match *piece {
            Piece::Line { a, b } => {
                let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                let across = unit[0] * ey - unit[1] * ex;
                let least = crate::blend::fill_past_rim::SQUARE * crate::math::det::hypot(ex, ey);
                // a piece along the line is left at the next piece's end
                [
                    (across.abs() > least).then(|| (a[0] * ey - a[1] * ex) / across),
                    None,
                ]
            }
            Piece::Arc { center, radius, .. } => {
                let middle = center[0] * unit[0] + center[1] * unit[1];
                let off = center[1] * unit[0] - center[0] * unit[1];
                // half the chord the line cuts from the circle, squared
                let half2 = (radius - off) * (radius + off);
                if half2 > 0.0 {
                    let half = half2.sqrt();
                    [Some(middle - half), Some(middle + half)]
                } else {
                    [None, None]
                }
            }
        };
        for t in met.into_iter().flatten() {
            if t > tol
                && first.is_none_or(|f| t < f)
                && on_piece(piece, [unit[0] * t, unit[1] * t], tol)
            {
                first = Some(t);
            }
        }
    }
    first.map(|t| t / len)
}

impl Support {
    /// The other side of the same surface.
    fn turned_over(self) -> Self {
        match self {
            // the frame's directions exchanged: `x` × `y` turns round
            Self::Behind {
                origin,
                x,
                y,
                outline,
                from,
                to,
            } => Self::Behind {
                origin,
                x: y,
                y: x,
                outline,
                from,
                to,
            },
            Self::Turned {
                axis_from,
                rim_from,
                rim_to,
                axis_to,
                axis,
                inside,
            } => Self::Turned {
                axis_from,
                rim_from,
                rim_to,
                axis_to,
                axis,
                inside: !inside,
            },
        }
    }
}

/// The faces across `f`'s boundary edges.
fn neighbours(b: &Brep, f: FaceId) -> Result<Vec<FaceId>> {
    neighbours_of(b, &[f])
}

/// The faces across the boundary edges of the faces `group`, none of them in it.
fn neighbours_of(b: &Brep, group: &[FaceId]) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for &f in group {
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if !group.contains(&g) && !out.contains(&g) {
                    out.push(g);
                }
            }
        }
    }
    Ok(out)
}

/// Whether two implicit surfaces are one: planes with parallel normals through one another's
/// points, cones (cylinders) with one axis line and the same radius along it, within `tol` in
/// length and `tol / size` in angle.
pub fn same_implicit(p: &Implicit, q: &Implicit, tol: f64, size: f64) -> bool {
    let turn = tol / size;
    match (*p, *q) {
        (
            Implicit::Plane { origin, normal },
            Implicit::Plane {
                origin: o2,
                normal: n2,
            },
        ) => normal.cross(n2).length() <= turn && (o2 - origin).dot(normal).abs() <= tol,
        (
            Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            },
            Implicit::Cone {
                origin: o2,
                axis: a2,
                radius: r2,
                tan_angle: t2,
            },
        ) => {
            // the second about the first's axis sense: its slope turns with it
            let flip = if axis.dot(a2) < 0.0 { -1.0 } else { 1.0 };
            let along = (o2 - origin).dot(axis);
            let off = (o2 - origin) - axis * along;
            axis.cross(a2).length() <= turn
                && (tan_angle - flip * t2).abs() <= turn
                && off.length() <= tol
                && (radius + tan_angle * along - r2).abs() <= tol
        }
        _ => false,
    }
}

/// Where the line through `p` along the unit `d` meets the surface, as a distance along `d`
/// from `p`: a plane not parallel to `d`, or a cone (not a cylinder) about a line along `d`
/// (within the angle `turn`); `None` for any other surface, or where the line does not meet it.
fn level_under(surface: &Implicit, p: Point3, d: Vec3, turn: f64) -> Option<f64> {
    let s = match *surface {
        Implicit::Plane { origin, normal } => {
            let across = d.dot(normal);
            if across.abs() <= turn {
                return None;
            }
            (origin - p).dot(normal) / across
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            if axis.cross(d).length() > turn || tan_angle == 0.0 {
                return None;
            }
            let q = p - origin;
            let along = q.dot(axis);
            let from_axis = (q - axis * along).length();
            // the height on the axis where the cone's radius is the line's distance from it
            let at = (from_axis - radius) / tan_angle;
            (at - along) * axis.dot(d).signum()
        }
        _ => return None,
    };
    s.is_finite().then_some(s)
}

/// The floor and the faces of its surface joined to it across edges (a turned surface's
/// seam splits a face of it where the seam crosses it): one floor to the opening.
fn floor_faces(k: &Kernel, b: &Brep, floor: FaceId, tol: f64, size: f64) -> Result<Vec<FaceId>> {
    let mut group = vec![floor];
    let Some(own) = exact_implicit_of(k, b, floor)? else {
        return Ok(group);
    };
    let mut i = 0;
    while let Some(&f) = group.get(i) {
        i += 1;
        for g in neighbours(b, f)? {
            if group.contains(&g) {
                continue;
            }
            if let Some(other) = exact_implicit_of(k, b, g)? {
                if same_implicit(&own, &other, tol, size) {
                    group.push(g);
                }
            }
        }
    }
    Ok(group)
}

/// The plan at the chain's end vertex `v` on its edge `e`; `None` where it does not apply.
#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
fn plan_at(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    radius: f64,
    tol: f64,
    near: f64,
    size: f64,
    runs_on: bool,
) -> Result<Option<PastOpening>> {
    let faces = edge::faces(b, e, None)?;
    let [s0, s1] = faces.as_slice() else {
        return Ok(None);
    };
    let (s0, s1) = (*s0, *s1);
    let others: Vec<FaceId> = vertex::faces(b, v)?
        .into_iter()
        .filter(|f| *f != s0 && *f != s1)
        .collect();
    let [wall] = others.as_slice() else {
        return Ok(None);
    };
    let wall = *wall;
    let Some(wall_ruling) = exact_ruling(k, b, wall)? else {
        return Ok(None);
    };
    let end = vertex::point(b, v)?;
    // the edge's parameter at `v`, and one a little way back along it
    let interval = b.edge(e)?.interval;
    let Some(u) = edge::blend_edgeuse(k, b, e)? else {
        return Ok(None);
    };
    let opts = BinormalOptions::default();
    let at = |k: &Kernel, b: &mut Brep, t: f64| -> Result<Point3> {
        Ok(evaluate_binormal(k, b, u, t, false, &opts)?.point)
    };
    let (t_lo, t_hi) = (interval.evaluate(0.0), interval.evaluate(1.0));
    let (p_lo, p_hi) = (at(k, b, t_lo)?, at(k, b, t_hi)?);
    let (t_end, t_back) = if (p_lo - end).length() <= (p_hi - end).length() {
        (t_lo, interval.evaluate(0.01))
    } else {
        (t_hi, interval.evaluate(0.99))
    };
    let Ok(onward) = (end - at(k, b, t_back)?).unitize() else {
        return Ok(None);
    };
    // the plan found, its floor's faces and walls, and whether a ceiling bounds its fill
    let mut found: Option<(PastOpening, Vec<FaceId>, Vec<FaceId>, bool)> = None;
    // the faces of the floors met so far: a floor split in several faces is one floor
    let mut met: Vec<FaceId> = Vec::new();
    for floor in neighbours(b, wall)? {
        if floor == s0 || floor == s1 || met.contains(&floor) {
            continue;
        }
        let floors = floor_faces(k, b, floor, near, size)?;
        met.extend(floors.iter().copied());
        if floors.contains(&s0) || floors.contains(&s1) {
            continue;
        }
        // the faces beside the floor's boundary, all ruled along one direction with the wall
        let mut rulings: Vec<Ruling> = Vec::new();
        let mut ruled = true;
        for g in neighbours_of(b, &floors)? {
            let Some(r) = exact_ruling(k, b, g)? else {
                ruled = false;
                break;
            };
            rulings.push(r);
        }
        if !ruled {
            continue;
        }
        let Some(mut d) = walls_direction(&rulings, onward) else {
            continue;
        };
        if !wall_ruling.holds(d) {
            continue;
        }
        // up out of the opening: the floor's material faces down the direction
        let Some(fe) = crate::topology::face::p4::edges(b, floor, None, false, None)?
            .into_iter()
            .next()
        else {
            continue;
        };
        let Some(fu) = edge::edgeuse_of_face(b, fe, Some(floor))? else {
            continue;
        };
        let (_, floor_out) = outward(k, b, fu, b.edge(fe)?.interval.evaluate(0.5))?;
        let lean = floor_out.dot(d);
        if lean.abs() <= crate::blend::fill_past_rim::SQUARE {
            continue;
        }
        if lean < 0.0 {
            d *= -1.0;
        }
        let frame = frame_square_to(end, d)?;
        let (mut floor_lo, mut floor_hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &f in &floors {
            let [lo, hi] = face_levels(k, b, f, end, d)?;
            floor_lo = floor_lo.min(lo);
            floor_hi = floor_hi.max(hi);
        }
        let [_, wall_hi] = face_levels(k, b, wall, end, d)?;
        let turn = near / size;
        // the end stands above the floor
        let floor_implicit = exact_implicit_of(k, b, floor)?;
        let under = match floor_implicit {
            Some(i) => level_under(&i, end, d, turn),
            None => None,
        };
        if under.unwrap_or(floor_hi) >= -tol {
            continue;
        }
        let Some(profile) = faces_profile(k, b, &floors, &frame, tol)? else {
            continue;
        };
        let Some([plo, phi]) = profile_box(&profile) else {
            continue;
        };
        let margin = MARGIN * radius;
        let top_level = wall_hi.max(0.0) + margin;
        // Stop the column at the floor so it never reaches through a thin wall or boss behind
        // the opening into space on the far side (#41236): a perpendicular planar floor sets
        // the exact lower level directly (rotation-invariant); a tilted plane or cone about `d`
        // trims the raw column on its void side (`floor_bound`), with a margin below `floor_lo`
        // keeping that cut transverse; any other floor starts at `floor_lo`.
        let (exact_floor, trim_floor) = match floor_implicit {
            Some(Implicit::Plane { normal, .. }) if normal.cross(d).length() <= turn => {
                (under, false)
            }
            Some(Implicit::Plane { .. }) => (None, true),
            Some(Implicit::Cone {
                axis, tan_angle, ..
            }) if axis.cross(d).length() <= turn && tan_angle != 0.0 => (None, true),
            _ => (None, false),
        };
        let levels = if let Some(at) = exact_floor {
            [at, top_level]
        } else if trim_floor {
            [floor_lo - margin, top_level]
        } else {
            [floor_lo, top_level]
        };
        let support_lo = floor_lo.min(levels[0]) - margin;
        let [o, x, y] = frame;
        let corners: Vec<Point3> = (0..8)
            .map(|i| {
                let px = if i & 1 == 0 { plo[0] } else { phi[0] };
                let py = if i & 2 == 0 { plo[1] } else { phi[1] };
                let h = if i & 4 == 0 { support_lo } else { top_level };
                o + x * px + y * py + d * h
            })
            .collect();
        let (Some(&first), Some(&last)) = (corners.first(), corners.last()) else {
            return Ok(None);
        };
        let reach = (last - first).length() + margin;
        let floor_bound = if trim_floor {
            let t_floor = b.edge(fe)?.interval.evaluate(0.5);
            support(k, b, floor, fu, t_floor, &corners, reach)?.map(Support::turned_over)
        } else {
            None
        };
        let levels = if trim_floor && floor_bound.is_none() {
            [floor_lo, top_level]
        } else {
            levels
        };
        let mut supports = Vec::with_capacity(2);
        for s in [s0, s1] {
            let Some(su) = edge::edgeuse_of_face(b, e, Some(s))? else {
                return Ok(None);
            };
            match support(k, b, s, su, t_end, &corners, reach)? {
                Some(sp) => supports.push(sp),
                None => return Ok(None),
            }
        }
        let [a, c] = supports.as_slice() else {
            return Ok(None);
        };
        // the faces the walls rise to over the floor's outline: across a wall's edge whose
        // middle, seen along the direction, lies on the outline, and neither the floor, a
        // wall, nor on the surface of one of the round's two faces (the opening can part
        // one of them in two: the far piece is that face carried on, not a top over it)
        let walls = neighbours_of(b, &floors)?;
        let mut own = Vec::with_capacity(2);
        for f in [s0, s1] {
            if let Some(i) = exact_implicit_of(k, b, f)? {
                own.push(i);
            }
        }
        let mut under_ceiling = false;
        let mut lid_faces: Vec<FaceId> = Vec::new();
        let mut lids = Vec::new();
        for &g in &walls {
            for ge in crate::topology::face::p4::edges(b, g, None, false, None)? {
                for h in edge::faces(b, ge, None)? {
                    if h == g
                        || floors.contains(&h)
                        || h == s0
                        || h == s1
                        || walls.contains(&h)
                        || lid_faces.contains(&h)
                    {
                        continue;
                    }
                    if let Some(i) = exact_implicit_of(k, b, h)? {
                        if own.iter().any(|o| same_implicit(o, &i, near, size)) {
                            continue;
                        }
                    }
                    let Some(hu) = edge::edgeuse_of_face(b, ge, Some(h))? else {
                        return Ok(None);
                    };
                    let t = b.edge(ge)?.interval.evaluate(0.5);
                    let mid = evaluate_binormal(k, b, hu, t, false, &opts)?.point;
                    if !on_profile(&profile, seen(&frame, mid), near) {
                        continue;
                    }
                    // a ceiling (a blind cut's end, where the opening is let into one of the
                    // round's faces) bounds the fill from above: its own material lies over it
                    let (_, out) = outward(k, b, hu, t)?;
                    let ceiling = out.dot(d) < -crate::blend::fill_past_rim::SQUARE;
                    under_ceiling |= ceiling;
                    match support(k, b, h, hu, t, &corners, reach)? {
                        Some(sp) => lids.push(if ceiling { sp.turned_over() } else { sp }),
                        None => return Ok(None),
                    }
                    lid_faces.push(h);
                }
            }
        }
        // a step past the end along the edge, inside the opening; (T-7369) where the chain runs
        // on through the end, the opening's rim only touching it, a step down into the opening
        // over its outline's middle
        let mut step = 0.25 * radius;
        if !runs_on {
            // (#38092) the line of the edge can leave the opening again before that step (a
            // hole that only nicks the edge): half way across it then. A floor the line does
            // not run over at all (the ceiling of a hole let into one of the round's faces, seen
            // from below) is not the opening the round ends in.
            let along = seen(&frame, end + onward);
            let inside = |s: f64| in_profile(&profile, [along[0] * s, along[1] * s]);
            if inside(step) == Some(false) {
                match next_crossing(&profile, along, near) {
                    Some(across) if inside(0.5 * across) == Some(true) => step = 0.5 * across,
                    _ => continue,
                }
            }
        }
        let beyond = if runs_on {
            o + x * (0.5 * (plo[0] + phi[0])) + y * (0.5 * (plo[1] + phi[1])) - d * step
        } else {
            end + onward * step
        };
        let seen_beyond = seen(&frame, beyond);
        if !seen_beyond.iter().all(|q| q.is_finite()) {
            continue;
        }
        let plan = PastOpening {
            wall,
            floor,
            direction: d,
            frame,
            profile,
            levels,
            floor_bound,
            supports: [*a, *c],
            lids,
            end,
            beyond,
            tolerance: near,
        };
        if let Some((_, floors0, walls0, ceiling0)) = &found {
            // two floors, each among the other's walls, are one opening seen along two
            // directions (a window let into a boss's side: its back and its sill): the one its
            // walls run out of freely, not the one with a ceiling over it (#41244)
            let one_opening = floors0.iter().any(|f| walls.contains(f))
                && floors.iter().any(|f| walls0.contains(f));
            if !one_opening || *ceiling0 == under_ceiling {
                // which opening the round runs into is not decided
                return Ok(None);
            }
            if under_ceiling {
                continue;
            }
        }
        found = Some((plan, floors, walls, under_ceiling));
    }
    Ok(found.map(|(plan, ..)| plan))
}

/// Not upstream (T-7369): whether the chain `edges` runs on straight through `v` where an
/// opening's rim touches it: two of its edges meet there, both between the same two faces, and
/// one face more meets `v`, the opening's wall. At a turn of the chain (an L-shaped wall's foot,
/// the floor and two walls at its inner corner) the two edges lie on different walls: no.
///
/// # Errors
/// Those of the topology walks.
pub fn runs_on_through(b: &Brep, v: VertexId, edges: &[EdgeId]) -> Result<bool> {
    let mut at = Vec::new();
    for &e in edges {
        if edge::start_vertex(b, e)? == Some(v) || edge::end_vertex(b, e)? == Some(v) {
            at.push(e);
        }
    }
    let [e0, e1] = at.as_slice() else {
        return Ok(false);
    };
    let faces_of = |e: EdgeId| -> Result<Vec<FaceId>> {
        let mut f = edge::faces(b, e, None)?;
        f.sort_unstable();
        f.dedup();
        Ok(f)
    };
    let (f0, f1) = (faces_of(*e0)?, faces_of(*e1)?);
    Ok(f0.len() == 2 && f0 == f1 && vertex::faces(b, v)?.len() == 3)
}

/// Where a concave round of `radius` along the chain `edges` ends on an opening's wall and is
/// carried on across the opening, one plan per such end; `None` where no end of the chain
/// does, or the chain is not a run of concave edges (the module docs).
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a radius not finite and positive; the
/// kernel's errors reading the faces, edges and surfaces.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radius: f64,
) -> Result<Option<Vec<PastOpening>>> {
    if edges.is_empty() {
        return Err(invalid("there is an edge"));
    }
    if !(radius.is_finite() && radius > 0.0) {
        return Err(invalid("the radius is finite and positive"));
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(None);
    }
    let tol = (size * crate::blend::fill_past_rim::SQUARE).max(1e-9);
    // the chain's end vertices: those one edge of the chain meets
    let mut ends: Vec<(EdgeId, VertexId, bool)> = Vec::new();
    let mut seen_at: Vec<(VertexId, usize)> = Vec::new();
    for &e in edges {
        if !is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        for v in [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
        {
            match seen_at.iter_mut().find(|(w, _)| *w == v) {
                Some((_, n)) => *n += 1,
                None => seen_at.push((v, 1)),
            }
        }
    }
    for &(v, n) in &seen_at {
        // (T-7369) and where the chain runs on through a vertex that an opening's rim touches:
        // a third face there, the opening's wall
        let runs_on = n == 2 && runs_on_through(b, v, edges)?;
        if n != 1 && !runs_on {
            continue;
        }
        for &e in edges {
            if edge::start_vertex(b, e)? == Some(v) || edge::end_vertex(b, e)? == Some(v) {
                ends.push((e, v, runs_on));
                break;
            }
        }
    }
    let mut plans = Vec::new();
    for (e, v, runs_on) in ends {
        if let Some(p) = plan_at(k, b, e, v, radius, tol, size * FIND, size, runs_on)? {
            plans.push(p);
        }
    }
    Ok((!plans.is_empty()).then_some(plans))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The circle of radius 1 whose centre lies 0.998 to the side of the line along x through
    /// the origin, which is where the line enters it: the chord is 2 sqrt(1 - 0.998^2) =
    /// 0.126428 long, and its middle, 0.998 from the centre, is inside.
    #[test]
    fn the_line_of_an_edge_leaves_a_hole_that_only_nicks_it_at_the_chord_s_end() {
        let chord = 2.0 * (1.0_f64 - 0.998 * 0.998).sqrt();
        let hole = [vec![Piece::Arc {
            center: [0.5 * chord, -0.998],
            radius: 1.0,
            start: 0.0,
            sweep: std::f64::consts::TAU,
        }]];
        // the direction's own length is the measure's unit
        for len in [1.0, 0.5] {
            let t = next_crossing(&hole, [len, 0.0], 1e-6).unwrap();
            assert!((t * len - chord).abs() < 1e-12, "{t}");
        }
        assert_eq!(in_profile(&hole, [0.5 * chord, 0.0]), Some(true));
        assert_eq!(in_profile(&hole, [0.75, 0.0]), Some(false));
        // away from the hole the line meets nothing
        assert_eq!(next_crossing(&hole, [-1.0, 0.0], 1e-6), None);
    }

    /// A 2 x 3 rectangle left through its far side, 2 along x, and never along its own side.
    #[test]
    fn a_line_leaves_a_rectangle_through_the_side_it_meets() {
        let corners = [[0.0, -1.0], [2.0, -1.0], [2.0, 2.0], [0.0, 2.0]];
        let sides: Vec<Piece> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&a, &b)| Piece::Line { a, b })
            .collect();
        let t = next_crossing(&[sides], [1.0, 0.0], 1e-6).unwrap();
        assert!((t - 2.0).abs() < 1e-12, "{t}");
    }
}

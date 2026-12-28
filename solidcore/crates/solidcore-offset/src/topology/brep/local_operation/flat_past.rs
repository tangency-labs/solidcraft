//! (#33705) Flat faces moved along their normal past the faces beside them.
//!
//! The general move keeps every face beside a moved one and so stops where one of them ends:
//! a flat along a bolt cannot pass the thinner shaft, though the shaft would simply be round
//! again. Whether a move passes such a place is told by the shape before anything is built
//! ([`event`]); where it does, it is built here, and only here. The layer between the old plane
//! and the new one is cut by the whole surfaces of the faces beside the moved ones (plane,
//! cylinder, sphere), the cells of it that stand on the moved faces are added to the body (a
//! move outward) or taken from it (inward), and the Boolean closes or opens what the move passes. A move inward needs no surface where the body
//! ends at the old plane: what it takes is the body's own part of the layer behind the faces. The
//! result is refused where a face would have to appear that the body never had, or a face that is
//! not beside the moved ones is covered or reached. Its faces and edges carry the attributes of
//! the body's own that they are or stand in for, as the general move's do ([`carry_edges`]).

use super::{move_faces, refuse_unsound, InputStanding};
use crate::blend::fillet_overflow::edge_curve;
use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, AttributeValue, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::api_primitives::{create_box, create_cylinder_on, create_sphere};
use crate::query::api_queries::{
    edge_closest_point, edge_inward, edge_plane_crossings, PlaneCrossing,
};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::point_on_face;
use crate::query::pull_side;
use crate::surface::cylinder_circle::Cylinder;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::sweep::api_brep::create_linear_sweep;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2;
use crate::topology::brep::p5;
use crate::topology::edge;
use crate::topology::face::p2 as face_ops;
use crate::topology::face::p4 as face4;
use crate::topology::vertex;
use crate::topology::{Brep, EdgeId, FaceId, LoopId, RegionId, VertexId};

mod event;
use event::{convex, heights};
pub use event::{flat_event, FlatEvent};

/// What [`offset_flat_past_neighbours`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatPast {
    /// The faces are moved.
    Moved,
    /// Nothing of the moved faces is left at that distance; `largest` is how far they could
    /// move and still be there, where that is known.
    NothingLeft {
        /// The distance at which the last of the faces goes.
        largest: Option<f64>,
    },
    /// The move would need a face the body never had, or cover or reach a face that is not
    /// beside the moved ones.
    RunsOver,
    /// The faces beside the moved ones do not close the layer.
    Open,
}

/// The layer's face on the old plane.
const FOOT: i64 = 0;
/// The layer's face on the new plane: what the moved faces become.
const CAP: i64 = 1;
/// The layer's faces across the move, far outside the body.
const SIDE: i64 = 2;
/// The first of the body's faces, each with its own number from here in the order of
/// [`Moved::faces`].
const BODY: i64 = 3;
/// The most cells of the layer followed at once.
const MAX_CELLS: usize = 512;
/// The most different surfaces beside the moved faces whose cells are followed: those of the walls
/// that [`within_straight_walls`] cuts the layer down to are not among them. Each costs two
/// Booleans with the cell that holds the rest of the layer, which grows with them: a plate with 1,
/// 6, 16 and 24 side holes that break through its top took 0.5, 1.7, 5.8 and 11.4 s in all, and a
/// refusal is asked for at every step of a drag. Past this the move is refused.
const MAX_SURFACES: usize = 128;
/// The stretches an edge of a wall is first told in, where a hole closes over it
/// ([`passes_a_wall`]).
const STRETCHES: u32 = 16;

/// The mark of this move on `e`, if it has one.
fn marked(b: &Brep, e: EntityRef) -> Option<i64> {
    b.entity_attributes(e)
        .into_iter()
        .find_map(|(_, a)| match a.value() {
            AttributeValue::Long(v) if a.attribute_id() == ids::FLAT_PAST => Some(*v),
            _ => None,
        })
}

/// The mark of this move on face `f`, if it has one.
fn mark(b: &Brep, f: FaceId) -> Option<i64> {
    marked(b, EntityRef::Face(f))
}

/// Marks face `f` with `value`.
fn set_mark(b: &mut Brep, f: FaceId, value: i64) -> Result<()> {
    b.add_attribute(
        EntityRef::Face(f),
        Attribute::long(ids::FLAT_PAST, value, Behavior::Copy),
    )?;
    Ok(())
}

/// Takes this move's marks off every face and edge of `b`.
fn clear_marks(b: &mut Brep) -> Result<()> {
    let faces = bp1::faces(b, None)?.into_iter().map(EntityRef::Face);
    let edges = bp1::edges(b, None)?.into_iter().map(EntityRef::Edge);
    for e in faces.chain(edges).collect::<Vec<_>>() {
        let marks: Vec<_> = b
            .entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == ids::FLAT_PAST)
            .map(|(h, _)| h)
            .collect();
        for h in marks {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(())
}

/// A point of face `f` at the middle of its parameters and its outward normal there.
fn outward(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = face_ops::surface(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    Ok(normal_at(k, b, f, uv)?.map(|n| (at, n)))
}

/// The outward normal of the face `f` at `uv`.
fn normal_at(k: &Kernel, b: &Brep, f: FaceId, uv: Point2) -> Result<Option<Vec3>> {
    let (Some(surface), Some(fu)) = (face_ops::surface(b, f)?, face_ops::outer_faceuse(b, f)?)
    else {
        return Ok(None);
    };
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let same = b.faceuse(fu)?.orientation == OrientType::Same;
    Ok(Some(if same { normal } else { normal * -1.0 }))
}

/// The frame at `origin` whose z axis is the unit vector `z`.
fn frame(origin: Point3, z: Vec3) -> Axis2Placement {
    let mut frame = Axis2Placement::from_plane(z, 0.0);
    frame.set_origin(origin);
    frame
}

/// Moves `b` to `placement`.
fn transform(k: &mut Kernel, b: &mut Brep, placement: &Axis2Placement) -> Result<()> {
    p5::transform(k, b, placement, None, false)
}

/// What a tool solid fills, to tell a cell wholly on one side of it without a Boolean.
#[derive(Clone, Copy)]
enum Bound {
    /// The half space behind the plane through `at` square to `z`.
    Behind { at: Point3, z: Vec3 },
    /// The inside of the cylinder of `radius` about the line through `at` along `axis`.
    Round { at: Point3, axis: Vec3, radius: f64 },
    /// The ball of `radius` about `at`.
    Ball { at: Point3, radius: f64 },
}

impl Bound {
    /// How far outside the tool the straight stretch from `a` to `z` comes, at the least and at
    /// the most; negative inside it.
    fn reach_of(&self, a: Point3, z: Point3) -> [f64; 2] {
        // from a centre to the stretch between the ends `u` and `v` as seen from there
        let round = |u: Vec3, v: Vec3, radius: f64| {
            let way = v - u;
            let long = way.dot(way);
            let near = if long > 0.0 {
                u + way * (-u.dot(way) / long).clamp(0.0, 1.0)
            } else {
                u
            };
            [near.length() - radius, u.length().max(v.length()) - radius]
        };
        match *self {
            Self::Behind { at, z: out } => {
                let (from, to) = ((a - at).dot(out), (z - at).dot(out));
                [from.min(to), from.max(to)]
            }
            Self::Round { at, axis, radius } => {
                let square = |p: Point3| (p - at) - axis * (p - at).dot(axis);
                round(square(a), square(z), radius)
            }
            Self::Ball { at, radius } => round(a - at, z - at, radius),
        }
    }

    /// The tool whose surface is `s`; `None` for one that is no plane, cylinder or ball.
    fn of(s: &AnalyticSupport) -> Option<Self> {
        match *s {
            AnalyticSupport::Plane { placement, .. } => Some(Self::Behind {
                at: placement.origin(),
                z: placement.z_axis(),
            }),
            AnalyticSupport::Cylinder { placement, radius } => Some(Self::Round {
                at: placement.origin(),
                axis: placement.z_axis(),
                radius,
            }),
            AnalyticSupport::Sphere { placement, radius } => Some(Self::Ball {
                at: placement.origin(),
                radius,
            }),
            _ => None,
        }
    }

    /// The way out of the tool at the point `p` of its surface, not of unit length.
    fn out_at(&self, p: Point3) -> Vec3 {
        match *self {
            Self::Behind { z, .. } => z,
            Self::Round { at, axis, .. } => (p - at) - axis * (p - at).dot(axis),
            Self::Ball { at, .. } => p - at,
        }
    }

    /// Where the line through `p` along the unit vector `way` meets its surface.
    fn met_by(&self, p: Point3, way: Vec3, tol: f64) -> Vec<Point3> {
        match *self {
            Self::Behind { at, z } => {
                let along = z.dot(way);
                let on = p + way * ((at - p).dot(z) / along);
                if along.abs() > 1e-12 {
                    vec![on]
                } else {
                    Vec::new()
                }
            }
            Self::Round { at, axis, radius } => {
                let round = Cylinder {
                    origin: at,
                    axis,
                    radius,
                };
                round.line_hits(p, way, tol)
            }
            Self::Ball { at, radius } => {
                let middle = p + way * (at - p).dot(way);
                let off = (middle - at).length();
                let half = (radius * radius - off * off).max(0.0).sqrt();
                if off < radius {
                    vec![middle - way * half, middle + way * half]
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// Whether the box `extent` lies wholly inside the tool (`Some(true)`) or wholly outside
    /// it (`Some(false)`), each by more than `tol`; `None` where it may cross its surface.
    fn side_of(&self, extent: &Extent3d, tol: f64) -> Option<bool> {
        let corners = extent.corners();
        let middle = (extent.min() + extent.max()) * 0.5;
        let half = (extent.max() - extent.min()).length() * 0.5;
        // the distance of a point from the tool's centre line or centre
        let off = |p: Point3| match *self {
            Self::Behind { .. } => 0.0,
            Self::Round { at, axis, .. } => {
                let v = p - at;
                (v - axis * v.dot(axis)).length()
            }
            Self::Ball { at, .. } => (p - at).length(),
        };
        match *self {
            Self::Behind { at, z } => {
                if corners.iter().all(|&c| (c - at).dot(z) < -tol) {
                    Some(true)
                } else if corners.iter().all(|&c| (c - at).dot(z) > tol) {
                    Some(false)
                } else {
                    None
                }
            }
            Self::Round { radius, .. } | Self::Ball { radius, .. } => {
                if corners.iter().all(|&c| off(c) < radius - tol) {
                    Some(true)
                } else if off(middle) > radius + half + tol {
                    Some(false)
                } else {
                    None
                }
            }
        }
    }
}

/// The solid on one side of the whole surface `s`, reaching `reach` about `near`, and what it
/// fills: the half space behind a plane, a cylinder's inside along its axis, a ball. `None`
/// for any other surface, and for one that only touches the plane through `near` square to `n`.
fn side_solid(
    k: &mut Kernel,
    s: &AnalyticSupport,
    near: Point3,
    n: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Option<(Brep, Bound)>> {
    match *s {
        AnalyticSupport::Plane { placement, .. } => {
            let m = placement.z_axis();
            if m.dot(n).abs() >= 1.0 - 1e-9 {
                return Ok(None);
            }
            let foot = near - m * (near - placement.origin()).dot(m);
            let at = frame(foot, m);
            let mut tool = create_box(
                k,
                Point3::new(-3.0 * reach, -3.0 * reach, -6.0 * reach),
                6.0 * reach,
                6.0 * reach,
                6.0 * reach,
            )?;
            transform(k, &mut tool, &at)?;
            let z = at.z_axis();
            Ok(Some((tool, Bound::Behind { at: foot, z })))
        }
        AnalyticSupport::Cylinder { placement, radius } => {
            let axis = placement.z_axis();
            let o = placement.origin();
            let off = (o - near).dot(n).abs();
            if axis.dot(n).abs() <= 1e-9 && (off - radius).abs() <= tol {
                return Ok(None);
            }
            let foot = o + axis * (near - o).dot(axis);
            let at = frame(foot - axis * (3.0 * reach), axis);
            let tool = create_cylinder_on(k, &at, radius, 6.0 * reach)?;
            Ok(Some((
                tool,
                Bound::Round {
                    at: foot,
                    axis,
                    radius,
                },
            )))
        }
        AnalyticSupport::Sphere { placement, radius } => {
            let at = placement.origin();
            let off = (at - near).dot(n).abs();
            if (off - radius).abs() <= tol {
                return Ok(None);
            }
            Ok(Some((
                create_sphere(k, at, radius)?,
                Bound::Ball { at, radius },
            )))
        }
        _ => Ok(None),
    }
}

/// The faces of `b` in the pieces they make: each piece the faces of one region of the solid
/// (two that only touch along an edge, a hole's top on the new plane, are two pieces). A face
/// with no solid on either side is a piece of its own.
fn pieces(b: &Brep) -> Result<Vec<Vec<FaceId>>> {
    let mut regions: Vec<Option<RegionId>> = Vec::new();
    let mut out: Vec<Vec<FaceId>> = Vec::new();
    for f in bp1::faces(b, None)? {
        let mut solid = None;
        for r in face_ops::face_side_regions(b, f)?.into_iter().flatten() {
            if b.region(r)?.is_void() == 0 {
                solid = Some(r);
            }
        }
        let known = solid.and_then(|r| regions.iter().position(|&x| x == Some(r)));
        if let Some(piece) = known.and_then(|i| out.get_mut(i)) {
            piece.push(f);
        } else {
            regions.push(solid);
            out.push(vec![f]);
        }
    }
    Ok(out)
}

/// A point inside the face `f`, or `None` where none is found.
fn point_within(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Point3>> {
    match face_ops::calculate_an_internal_point(k, b, f) {
        Ok(p) => Ok(Some(p)),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    }
}

/// The move: its faces, their plane, and what each face of the body is to it.
struct Moved<'a> {
    /// The moved faces.
    picked: &'a [FaceId],
    /// The faces beside them.
    beside: Vec<FaceId>,
    /// The body's faces, in the order of their marks.
    faces: Vec<FaceId>,
    /// The other plane faces that face the way the moved ones do, but for those of a closed
    /// cavity the moved ones are not in ([`outside`]): its floor is no step of the body's outside.
    level: Vec<FaceId>,
    /// A point of the old plane.
    origin: Point3,
    /// The moved faces' outward normal.
    n: Vec3,
    /// The way they move: that normal, or against it.
    way: Vec3,
    /// Whether they move outward.
    adds: bool,
    /// The body's tolerance.
    tol: f64,
    /// How far from that point the move is worked out: farther than the body and the move reach.
    reach: f64,
}

impl Moved<'_> {
    /// The body's face a mark stands for.
    fn face(&self, mark: i64) -> Option<FaceId> {
        usize::try_from(mark - BODY)
            .ok()
            .and_then(|i| self.faces.get(i).copied())
    }

    /// Whether a mark is that of a face that is neither moved nor beside a moved one.
    fn other(&self, mark: i64) -> bool {
        self.face(mark)
            .is_some_and(|f| !self.picked.contains(&f) && !self.beside.contains(&f))
    }

    /// The moved face that `g` of `part` lies on, if it does: a face of the body's own that is
    /// one, or a face on the old plane with a point inside one.
    fn stands_on(&self, k: &Kernel, b: &mut Brep, part: &mut Brep, g: FaceId) -> Result<Stand> {
        match mark(part, g) {
            Some(FOOT) => {
                let p = face_ops::calculate_an_internal_point(k, part, g)?;
                for &f in self.picked {
                    if point_on_face(k, b, f, p, self.tol)?.is_some() {
                        return Ok(Stand::On(f));
                    }
                }
                Ok(Stand::Off)
            }
            Some(v) => Ok(match self.face(v) {
                Some(f) if self.picked.contains(&f) => Stand::On(f),
                _ => Stand::Not,
            }),
            None => Ok(Stand::Not),
        }
    }

    /// The caps `of` a piece of the layer that stands on the `feet`, each after a moved face it
    /// comes from: every foot's is the cap straight behind it (one cap may close two, past a
    /// hole that parted them); a cap behind none comes from the foot it lies before, or from
    /// the first.
    fn capped(
        &self,
        k: &Kernel,
        b: &mut Brep,
        part: &mut Brep,
        of: &[FaceId],
        feet: &[FaceId],
    ) -> Result<Vec<(FaceId, FaceId)>> {
        if let &[foot] = feet {
            return Ok(of.iter().map(|&g| (foot, g)).collect());
        }
        let mut out: Vec<(FaceId, FaceId)> = Vec::new();
        for &g in of {
            let on = point_within(k, part, g)?;
            let plane = outward(k, part, g)?.map(|(at, _)| (at - self.origin).dot(self.n));
            let mut before = None;
            let mut any = false;
            for &f in feet {
                if let (Some(p), Some(height)) = (point_within(k, b, f)?, plane) {
                    let p = p + self.n * (height - (p - self.origin).dot(self.n));
                    if point_on_face(k, part, g, p, self.tol)?.is_some() {
                        out.push((f, g));
                        any = true;
                    }
                }
                if let (None, Some(on)) = (before, on) {
                    let on = on - self.n * (on - self.origin).dot(self.n);
                    if point_on_face(k, b, f, on, self.tol)?.is_some() {
                        before = Some(f);
                    }
                }
            }
            if !any {
                out.extend(before.or_else(|| feet.first().copied()).map(|f| (f, g)));
            }
        }
        Ok(out)
    }

    /// `b` with every face marked as itself, and every edge as one of the body's.
    fn marked(&self, b: &Brep) -> Result<Brep> {
        let mut out = b.clone_standing_for_self()?;
        for (i, &f) in self.faces.iter().enumerate() {
            set_mark(&mut out, f, BODY + i64::try_from(i).unwrap_or(i64::MAX))?;
        }
        for e in bp1::edges(b, None)? {
            out.add_attribute(
                EntityRef::Edge(e),
                Attribute::long(ids::FLAT_PAST, BODY, Behavior::Copy),
            )?;
        }
        Ok(out)
    }
}

/// Whether the surfaces `a` and `b` are one surface: the same plane, cylinder or sphere,
/// whichever way round and wherever its frame's origin lies on it (two heads of one radius on
/// one axis are one cylinder). One tool cuts the layer for both.
fn same_surface(a: &AnalyticSupport, b: &AnalyticSupport, tol: f64) -> bool {
    match (a, b) {
        (
            AnalyticSupport::Plane { placement: p, .. },
            AnalyticSupport::Plane { placement: q, .. },
        ) => {
            p.z_axis().dot(q.z_axis()).abs() >= 1.0 - 1e-12
                && (q.origin() - p.origin()).dot(p.z_axis()).abs() <= tol
        }
        (
            AnalyticSupport::Cylinder {
                placement: p,
                radius: r,
            },
            AnalyticSupport::Cylinder {
                placement: q,
                radius: s,
            },
        ) => {
            let between = q.origin() - p.origin();
            let off = between - p.z_axis() * between.dot(p.z_axis());
            (r - s).abs() <= tol
                && p.z_axis().dot(q.z_axis()).abs() >= 1.0 - 1e-12
                && off.length() <= tol
        }
        (
            AnalyticSupport::Sphere {
                placement: p,
                radius: r,
            },
            AnalyticSupport::Sphere {
                placement: q,
                radius: s,
            },
        ) => (r - s).abs() <= tol && (q.origin() - p.origin()).length() <= tol,
        _ => false,
    }
}

/// How far `tools` reach from the old plane the way the faces move: the farthest of their points
/// that [`farthest_points`] finds, where their tight boxes, along an axis, say that nothing of
/// them reaches past it by more than the body's tolerance. `None` along any other way, also one
/// that leans off an axis by so little that only a long tool shows it, and where the boxes reach
/// farther than those points (a box may be loose where its solve fails). Both tests count the
/// rounding of their own sums, so a size named is one the exact values also give.
fn reach_of(k: &Kernel, m: &Moved<'_>, tools: &mut [Brep]) -> Result<Option<f64>> {
    let w = m.way;
    // The rounding of `(p - origin) . w` for a unit `w`: the difference rounds by one unit in
    // each component, the dot by `gamma_3` of its terms, within `gamma_5` of their size.
    let size_of = |p: Point3| p.x.abs() + p.y.abs() + p.z.abs();
    let along_rounding = |p: Point3| certified::gamma(5) * (size_of(p) + size_of(m.origin));
    let mut far: Option<f64> = None;
    let mut near: Option<f64> = None;
    let mut rounding = 0.0_f64;
    for tool in tools.iter_mut() {
        let options = BoundingBoxOptions {
            tight: true,
            expand_by_zone_tol_3d: false,
            ..BoundingBoxOptions::default()
        };
        let extent = calculate_bounding_box(k, &*tool, options)?;
        // The tool touches its box's side across the main axis of the way, somewhere on it: the
        // box's farthest corner lies past that point by at most its size along the other two.
        let (lo, hi) = (extent.min(), extent.max());
        let size = hi - lo;
        // Each side rounds by one unit of its ends, the sum of two products by `gamma_2` more.
        let span = Vec3::new(
            lo.x.abs() + hi.x.abs(),
            lo.y.abs() + hi.y.abs(),
            lo.z.abs() + hi.z.abs(),
        );
        let (x, y, z) = (w.x.abs(), w.y.abs(), w.z.abs());
        let (past, reach) = if x >= y && x >= z {
            (y * size.y + z * size.z, y * span.y + z * span.z)
        } else if y >= z {
            (x * size.x + z * size.z, x * span.x + z * span.z)
        } else {
            (x * size.x + y * size.y, x * span.x + y * span.y)
        };
        let told = past + certified::gamma(4) * reach <= m.tol;
        if !told {
            return Ok(None);
        }
        for c in extent.corners() {
            let along = (c - m.origin).dot(w);
            rounding = rounding.max(along_rounding(c));
            far = Some(far.map_or(along, |f| f.max(along)));
        }
        for p in farthest_points(k, tool, w, m.tol)? {
            let along = (p - m.origin).dot(w);
            rounding = rounding.max(along_rounding(p));
            near = Some(near.map_or(along, |f| f.max(along)));
        }
    }
    // Both ends may be off by `rounding`, their difference by one unit more.
    let within = |f: f64, n: f64| {
        f - n + 2.0 * rounding + certified::gamma(1) * (f.abs() + n.abs()) <= m.tol
    };
    Ok(near.filter(|&n| far.is_some_and(|f| within(f, n))))
}

/// Points of `b` among which its farthest the way `w` lies wherever it lies on a vertex, on an
/// ellipse's or circle's edge, or on a sphere's face: its vertices, the point of each such edge
/// nearest that curve's farthest, and the pole of each such face where it is on the face.
fn farthest_points(k: &Kernel, b: &mut Brep, w: Vec3, tol: f64) -> Result<Vec<Point3>> {
    let mut points = Vec::new();
    for v in bp1::vertices(b, None)? {
        points.push(b.vertex(v)?.point);
    }
    for e in bp1::edges(b, None)? {
        let Some(CurveKind::Ellipse(ell)) = b.edge(e)?.curve.as_ref().map(Curve::kind) else {
            continue;
        };
        let at = ell.position();
        let (x, y) = (at.x_axis() * ell.radius_x, at.y_axis() * ell.radius_y);
        let (a, c) = (x.dot(w), y.dot(w));
        let size = det::hypot(a, c);
        if size <= 0.0 {
            continue;
        }
        let top = at.origin() + (x * a + y * c) * (1.0 / size);
        match edge_closest_point(k, b, e, top) {
            Ok(found) => points.push(found.closest.point),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Err(_) => {}
        }
    }
    for f in bp1::faces(b, None)? {
        let Some(Some(AnalyticSupport::Sphere { placement, radius })) =
            face_ops::surface(b, f)?.map(AnalyticSupport::of)
        else {
            continue;
        };
        if let Some(p) = point_on_face(k, b, f, placement.origin() + w * radius, tol)? {
            points.push(p);
        }
    }
    Ok(points)
}

/// What a face is to the old plane.
enum Stand {
    /// On the moved face.
    On(FaceId),
    /// On the old plane beside the moved faces.
    Off,
    /// Not on the old plane.
    Not,
}

/// The far faces (caps) among the faces `of` a tool.
fn caps(tool: &Brep, of: &[FaceId]) -> Vec<FaceId> {
    let far = of.iter().copied();
    far.filter(|&g| mark(tool, g) == Some(CAP)).collect()
}

/// Gives the caps of `tool`, all of them in `pairs` after the moved face each comes from, the
/// attributes of those faces, and leaves them marked; whether it has any.
fn cap(k: &mut Kernel, b: &Brep, pairs: &[(FaceId, FaceId)], tool: &mut Brep) -> Result<bool> {
    let copies: Vec<_> = pairs
        .iter()
        .map(|&(from, g)| (EntityRef::Face(from), EntityRef::Face(g)))
        .collect();
    crate::offset::offset_executive::p2::copy_local_sweep_attributes(k, b, &copies, tool)?;
    // (the copy leaves the tool only what it copied: its caps are marked again)
    for &(_, g) in pairs {
        set_mark(tool, g, CAP)?;
    }
    Ok(!pairs.is_empty())
}

/// What a way of finding the tools gives.
enum Found {
    /// The solids to add or take away, their caps carrying the moved faces' attributes.
    Tools(Vec<Brep>),
    /// The move's answer without them.
    Answer(Option<FlatPast>),
    /// This way does not apply: the next one.
    Next,
}

/// A move inward where the body ends at the old plane: the body's own part of the layer
/// behind the moved faces, with no surface extended. [`Found::Next`] where that part goes on
/// through the old plane beside the moved faces (a pocket's floor: the walls bound the move
/// there, not the body). Refused where it holds another plane face that faces the same way (a
/// boss's top pushed below the plate it stands on).
fn own_part(k: &mut Kernel, b: &mut Brep, m: &Moved<'_>, layer: &Brep) -> Result<Found> {
    let mut part = boolean_intersection(k, m.marked(b)?, layer.clone_standing_for_self()?)?;
    let mut drop: Vec<FaceId> = Vec::new();
    let mut stands = false;
    let mut pairs = Vec::new();
    for piece in pieces(&part)? {
        let mut feet = Vec::new();
        let mut beyond = false;
        let mut level = false;
        for &g in &piece {
            match m.stands_on(k, b, &mut part, g)? {
                Stand::On(f) if feet.contains(&f) => {}
                Stand::On(f) => feet.push(f),
                Stand::Off => beyond = true,
                Stand::Not => {
                    level = level
                        || mark(&part, g)
                            .and_then(|v| m.face(v))
                            .is_some_and(|f| m.level.contains(&f));
                }
            }
        }
        if feet.is_empty() {
            drop.extend_from_slice(&piece);
            continue;
        }
        if beyond {
            return Ok(Found::Next);
        }
        if level {
            return Ok(Found::Answer(Some(FlatPast::RunsOver)));
        }
        stands = true;
        let far = caps(&part, &piece);
        pairs.extend(m.capped(k, b, &mut part, &far, &feet)?);
    }
    if !stands {
        return Ok(Found::Next);
    }
    if !drop.is_empty() {
        let editing = part.editing_enabled();
        part.set_editing_enabled(true);
        let removed = p5::remove_faces(k, &mut part, true, &drop);
        part.set_editing_enabled(editing);
        removed?;
        part.refresh_cached_topology();
    }
    if !cap(k, b, &pairs, &mut part)? {
        let largest = reach_of(k, m, std::slice::from_mut(&mut part))?;
        return Ok(Found::Answer(Some(FlatPast::NothingLeft { largest })));
    }
    Ok(Found::Tools(vec![part]))
}

/// Whether the surface `s` runs along `n`: a plane that holds it, or a cylinder about it.
fn runs_along(s: &AnalyticSupport, n: Vec3) -> bool {
    match s {
        AnalyticSupport::Plane { placement, .. } => placement.z_axis().dot(n).abs() <= 1e-12,
        AnalyticSupport::Cylinder { placement, .. } => {
            placement.z_axis().dot(n).abs() >= 1.0 - 1e-12
        }
        _ => false,
    }
}

/// An edge of a moved face, and what is beside it.
#[derive(Clone)]
struct RimEdge {
    curve: Curve,
    ends: [Option<VertexId>; 2],
    /// The faces beside it.
    faces: Vec<FaceId>,
    /// The surface beside it, where it is one face's that is not moved itself.
    on: Option<AnalyticSupport>,
    /// Whether that runs along the way of the move.
    straight: bool,
}

/// The edges of the loop `l` of the moved face `f`, in their order round it.
fn sides_of(k: &Kernel, b: &Brep, m: &Moved<'_>, f: FaceId, l: LoopId) -> Result<Vec<RimEdge>> {
    let mut out = Vec::new();
    for e in face4::edges(b, f, None, true, Some(&[l]))? {
        let mut faces = edge::faces(b, e, None)?;
        faces.retain(|&g| g != f);
        let on = match faces.as_slice() {
            [g] if !m.picked.contains(g) => face_ops::surface(b, *g)?.and_then(AnalyticSupport::of),
            _ => None,
        };
        out.push(RimEdge {
            curve: edge_curve(k, b, e)?,
            ends: edge::start_end_vertices(b, e)?.into(),
            faces,
            straight: on.as_ref().is_some_and(|s| runs_along(s, m.n)),
            on,
        });
    }
    Ok(out)
}

/// Whether the faces beside `chain` meet a wall that runs along the way of the move and that a
/// loop closed over `chain` from the wall `on` one side to the other's would pass by: one that is
/// of the loop `sides`, or that no moved face has an edge on (a hole that has taken all of a
/// short side of the outline). The flat end of a side hole is no such wall.
fn takes_a_wall(
    b: &Brep,
    m: &Moved<'_>,
    on: [&AnalyticSupport; 2],
    chain: &[&RimEdge],
    sides: &[&RimEdge],
) -> Result<bool> {
    let ours = |h: &FaceId| m.picked.contains(h) || chain.iter().any(|s| s.faces.contains(h));
    for side in chain {
        for &g in &side.faces {
            for e in face4::edges(b, g, None, false, None)? {
                for h in edge::faces(b, e, None)?.into_iter().filter(|h| !ours(h)) {
                    let wall = face_ops::surface(b, h)?.and_then(AnalyticSupport::of);
                    let passed = match &wall {
                        _ if side.straight => true,
                        Some(s) if !runs_along(s, m.n) => false,
                        Some(s) if on.iter().any(|t| same_surface(s, t, m.tol)) => false,
                        Some(_) => {
                            !m.beside.contains(&h) || sides.iter().any(|s| s.faces.contains(&h))
                        }
                        None => true,
                    };
                    if passed {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// A straight stretch of a loop, on one wall.
struct Stretch<'a> {
    curve: Curve,
    ends: [Point3; 2],
    on: &'a AnalyticSupport,
    /// Whether it is, all or in part, no edge of the loop but closes it ([`closing`]).
    closes: bool,
}

impl<'a> Stretch<'a> {
    fn line(ends: [Point3; 2], on: &'a AnalyticSupport) -> Result<Self> {
        let [from, to] = ends;
        Ok(Self {
            curve: Curve::from(BSplineCurve::create_line_segment(3, from, to)?),
            ends,
            on,
            closes: true,
        })
    }

    /// This and the `next` stretch as one, where one of them closes the loop along the wall of
    /// the other: a wall is one face of the swept layer, as it is one of the body.
    fn joined(&self, next: &Self, tol: f64) -> Result<Option<Self>> {
        if !(self.closes || next.closes) || !same_surface(self.on, next.on, tol) {
            return Ok(None);
        }
        let mut longest = self.ends;
        for from in self.ends {
            for to in next.ends {
                if (to - from).length() > (longest[1] - longest[0]).length() {
                    longest = [from, to];
                }
            }
        }
        Self::line(longest, self.on).map(Some)
    }
}

/// The stretches that close a loop over its edges `chain`, between the straight walls of `p`
/// before them and `q` after them: along the one plane both lie on (a wall with a side hole that
/// breaks through the moved face), or on to the corner of their two planes. `None` where those
/// walls do not go on over the chain, or may not at every height: another leaning surface than
/// those the walls end at could pass through them.
fn closing<'a>(
    b: &Brep,
    m: &Moved<'_>,
    p: &'a RimEdge,
    chain: &[&RimEdge],
    q: &'a RimEdge,
    sides: &[&RimEdge],
) -> Result<Option<Vec<Stretch<'a>>>> {
    let (Some(head), Some(tail)) = (chain.first(), chain.last()) else {
        return Ok(None);
    };
    let (Some(from), Some(to)) = (&p.on, &q.on) else {
        return Ok(None);
    };
    let planes = [from, to]
        .iter()
        .all(|s| matches!(s, AnalyticSupport::Plane { .. }));
    if !planes || std::ptr::eq(p, q) || takes_a_wall(b, m, [from, to], chain, sides)? {
        return Ok(None);
    }
    // from `p`'s far end to the end it shares with `head`, and from the end `q` shares with
    // `tail` to its far end
    let (Some(([a, before], _)), Some(([z, after], _))) =
        (parted(b, p, head)?, parted(b, q, tail)?)
    else {
        return Ok(None);
    };
    let (Ok(on), Ok(off)) = ((a - before).unitize(), (after - z).unitize()) else {
        return Ok(None);
    };
    let mut leaning: Vec<&AnalyticSupport> = Vec::new();
    for side in chain {
        match &side.on {
            Some(_) if side.straight => {}
            Some(s) if leaning.iter().any(|t| same_surface(s, t, m.tol)) => {}
            Some(s) => leaning.push(s),
            None => return Ok(None),
        }
    }
    let corners = if same_surface(from, to, m.tol) {
        let ends_at = |s: &AnalyticSupport| {
            [head, tail]
                .iter()
                .any(|end| end.on.as_ref().is_some_and(|t| same_surface(s, t, m.tol)))
        };
        if !leaning.iter().all(|s| ends_at(s)) || (z - a).dot(on) <= m.tol {
            return Ok(None);
        }
        vec![(a, z, from)]
    } else {
        let turn = on.cross(off).dot(m.n);
        if leaning.len() > 1 || turn.abs() <= 1e-9 {
            return Ok(None);
        }
        let ahead = (z - a).cross(off).dot(m.n) / turn;
        let corner = a + on * ahead;
        // two sides of a plate that a hole parts from end to end are parallel but for the rounding
        // of these points, and meet nowhere near it
        if ahead < -m.tol || ahead > m.reach || (z - corner).dot(off) < -m.tol {
            return Ok(None);
        }
        vec![(a, corner, from), (corner, z, to)]
    };
    let mut lines = Vec::new();
    for (s, t, on) in corners {
        if (t - s).length() > m.tol {
            lines.push(Stretch::line([s, t], on)?);
        }
    }
    Ok(Some(lines))
}

/// The end that `of` shares with its neighbour `by`, then its other end, and the vertex of that.
/// `None` where they share none, or both.
fn parted(b: &Brep, of: &RimEdge, by: &RimEdge) -> Result<Option<([Point3; 2], VertexId)>> {
    let (shared, rest): (Vec<VertexId>, Vec<VertexId>) = of
        .ends
        .iter()
        .flatten()
        .partition(|v| by.ends.contains(&Some(**v)));
    let ([shared], [rest]) = (shared.as_slice(), rest.as_slice()) else {
        return Ok(None);
    };
    let ends = [vertex::point(b, *shared)?, vertex::point(b, *rest)?];
    Ok(Some((ends, *rest)))
}

/// A loop of a moved face, or the loops of more of them as one ([`across`]).
struct Outline {
    /// The moved faces it is of.
    of: Vec<FaceId>,
    sides: Vec<RimEdge>,
    /// The edges on the holes between those faces.
    over: Vec<RimEdge>,
}

/// The loop `sides` begun anew at each of its chains of edges on walls that lean: the chain, and
/// the others from the wall behind it round to the one before it.
fn chains(sides: &[RimEdge]) -> Vec<(Vec<&RimEdge>, Vec<&RimEdge>)> {
    let mut out = Vec::new();
    let mut before = sides.last();
    for (start, side) in sides.iter().enumerate() {
        if !side.straight && before.is_some_and(|s| s.straight) {
            let round = sides.iter().skip(start).chain(sides.iter().take(start));
            let chain: Vec<&RimEdge> = round.clone().take_while(|s| !s.straight).collect();
            let rest = round.skip(chain.len()).collect();
            out.push((chain, rest));
        }
        before = Some(side);
    }
    out
}

/// The loops `one` and `two` of different moved faces as one, where a hole from wall to wall is
/// all that parts them: each of the two walls is one face on both sides of it, and goes on over
/// the hole. A loop closed by itself there would need the walls to meet ([`closing`]), and two
/// that run side by side do not.
fn across(b: &Brep, m: &Moved<'_>, one: &Outline, two: &Outline) -> Result<Option<Outline>> {
    if one.of.iter().any(|f| two.of.contains(f)) {
        return Ok(None);
    }
    let [ours, theirs]: [Vec<&RimEdge>; 2] = [one, two].map(|o| o.sides.iter().collect());
    let both: Vec<&RimEdge> = ours.iter().chain(&theirs).copied().collect();
    for (chain, rest) in chains(&one.sides) {
        for (beyond, onward) in chains(&two.sides) {
            let ([q, between @ .., p], [next, others @ .., last]) =
                (rest.as_slice(), onward.as_slice())
            else {
                continue;
            };
            let (Some(from), Some(to)) = (&p.on, &q.on) else {
                continue;
            };
            let over: Vec<&RimEdge> = chain.iter().chain(&beyond).copied().collect();
            let hole = over.first().and_then(|s| s.on);
            let one_hole = over
                .iter()
                .all(|s| matches!((&s.on, &hole), (Some(s), Some(t)) if same_surface(s, t, m.tol)));
            let planes = [from, to]
                .iter()
                .all(|s| matches!(s, AnalyticSupport::Plane { .. }));
            if !(one_hole && planes && p.faces == next.faces && q.faces == last.faces)
                || closing(b, m, p, &chain, q, &ours)?.is_some()
                || closing(b, m, last, &beyond, next, &theirs)?.is_some()
                || takes_a_wall(b, m, [from, to], &over, &both)?
            {
                continue;
            }
            let (Some(there), Some(back)) = (
                one_wall(b, [p, next], [&chain, &beyond])?,
                one_wall(b, [last, q], [&beyond, &chain])?,
            ) else {
                continue;
            };
            let kept = |sides: &[&RimEdge]| -> Vec<RimEdge> {
                sides.iter().map(|s| (*s).clone()).collect()
            };
            let mut sides = kept(between);
            sides.push(there);
            sides.extend(kept(others));
            sides.push(back);
            return Ok(Some(Outline {
                of: one.of.iter().chain(&two.of).copied().collect(),
                sides,
                over: one
                    .over
                    .iter()
                    .chain(&two.over)
                    .chain(over)
                    .cloned()
                    .collect(),
            }));
        }
    }
    Ok(None)
}

/// The edges `p` and `q` of one plane wall as one: `p` ends at the first of the chain `over`,
/// and `q` begins at the last of the chain `beyond`. `None` where `q` is not ahead of `p`: then
/// the two faces are on the inside of what the chains are on (the flat of a round bar, parted by
/// a slot), and nothing of it is between them.
fn one_wall(
    b: &Brep,
    [p, q]: [&RimEdge; 2],
    [over, beyond]: [&[&RimEdge]; 2],
) -> Result<Option<RimEdge>> {
    let (Some(head), Some(tail), Some(on)) = (over.first(), beyond.last(), &p.on) else {
        return Ok(None);
    };
    let (Some(([a, start], v)), Some(([z, end], w))) = (parted(b, p, head)?, parted(b, q, tail)?)
    else {
        return Ok(None);
    };
    if (z - a).dot(a - start) <= 0.0 {
        return Ok(None);
    }
    Ok(Some(RimEdge {
        curve: Stretch::line([start, end], on)?.curve,
        ends: [Some(v), Some(w)],
        ..p.clone()
    }))
}

/// A loop of a moved face as its straight walls alone draw it, and the edges it was closed over.
struct Rim<'a> {
    curves: Vec<Curve>,
    over: Vec<&'a RimEdge>,
}

/// The loop `sides` closed over its edges on walls that lean ([`closing`]), each time with as few
/// others as will do (the end of a side hole). `None` where it does not close.
fn straight_rim<'a>(b: &Brep, m: &Moved<'_>, sides: &'a [RimEdge]) -> Result<Option<Rim<'a>>> {
    if sides.iter().all(|s| s.straight) {
        let curves = sides.iter().map(|s| s.curve.clone()).collect();
        let over = Vec::new();
        return Ok((!sides.is_empty()).then_some(Rim { curves, over }));
    }
    let mut before = sides.last();
    for (start, side) in sides.iter().enumerate() {
        if side.straight && before.is_some_and(|s| !s.straight) {
            let round: Vec<&RimEdge> = sides
                .iter()
                .skip(start)
                .chain(sides.iter().take(start))
                .collect();
            if let Some(rim) = closed_from(b, m, &round)? {
                return Ok(Some(rim));
            }
        }
        before = Some(side);
    }
    Ok(None)
}

/// [`straight_rim`] of `sides`, whose first is a straight one that stays.
fn closed_from<'a>(b: &Brep, m: &Moved<'_>, sides: &[&'a RimEdge]) -> Result<Option<Rim<'a>>> {
    let mut round: Vec<Stretch<'a>> = Vec::new();
    let mut over = Vec::new();
    let mut before: Option<&'a RimEdge> = None;
    let mut rest = sides;
    while let Some((side, next)) = rest.split_first() {
        if let (true, Some(on)) = (side.straight, &side.on) {
            let mut ends = [m.origin; 2];
            for (end, v) in ends.iter_mut().zip(side.ends) {
                let Some(v) = v else {
                    return Ok(None);
                };
                *end = vertex::point(b, v)?;
            }
            add(
                &mut round,
                Stretch {
                    curve: side.curve.clone(),
                    ends,
                    on,
                    closes: false,
                },
                m.tol,
            )?;
            before = Some(*side);
            rest = next;
            continue;
        }
        let Some(p) = before else {
            return Ok(None);
        };
        let mut closed = None;
        for len in 1..=rest.len() {
            let Some((chain, onward)) = rest.split_at_checked(len) else {
                break;
            };
            let Some(q) = onward
                .first()
                .or_else(|| sides.first())
                .filter(|q| q.straight)
            else {
                continue;
            };
            if let Some(lines) = closing(b, m, p, chain, q, sides)? {
                closed = Some((lines, chain, onward));
                break;
            }
        }
        let Some((lines, chain, onward)) = closed else {
            return Ok(None);
        };
        for line in lines {
            add(&mut round, line, m.tol)?;
        }
        over.extend(chain);
        rest = onward;
    }
    // the last goes on in the first
    if let [first, .., last] = round.as_mut_slice() {
        if let Some(one) = last.joined(first, m.tol)? {
            *first = one;
            round.pop();
        }
    }
    let curves = round.into_iter().map(|s| s.curve).collect();
    Ok(Some(Rim { curves, over }))
}

/// Adds `next` to the stretches `round` a loop, as one with the last where they are.
fn add<'a>(round: &mut Vec<Stretch<'a>>, next: Stretch<'a>, tol: f64) -> Result<()> {
    if let Some(last) = round.last_mut() {
        if let Some(one) = last.joined(&next, tol)? {
            *last = one;
            return Ok(());
        }
    }
    round.push(next);
    Ok(())
}

/// Cuts the `layer` down to what the straight walls of the moved faces leave of it, and returns
/// it with the faces beside the moved ones that say no more of the move.
///
/// A wall that runs along the way of the move stays where it is at every height. So where a loop
/// of a moved face has nothing else beside it (a drilled hole, a pocket, the foot of a boss, a
/// plate's outline), what is on its other side is no part of the move, whatever the other faces
/// beside the moved ones do. Nor is it where the loop has, in one of its walls, a side hole that
/// breaks through the moved face ([`closing`]), or a hole from wall to wall between two of them
/// ([`across`]). The loop is swept through the layer as one solid: its walls need no whole
/// surfaces across the layer, and a plate may have any number of them.
fn within_straight_walls(
    k: &mut Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    layer: Brep,
    depth: f64,
) -> Result<(Brep, Vec<FaceId>)> {
    let mut layer = layer;
    let mut told: Vec<FaceId> = Vec::new();
    let mut untold: Vec<FaceId> = Vec::new();
    let mut inner = Vec::new();
    let mut outlines: Vec<Outline> = Vec::new();
    for &f in m.picked {
        inner.push((f, face_ops::calculate_an_internal_point(k, b, f)?));
        for l in face_ops::loops(b, f, false, None)? {
            let mut outline = Outline {
                of: vec![f],
                sides: sides_of(k, b, m, f, l)?,
                over: Vec::new(),
            };
            // each time one less, until none of them goes on in another
            let mut apart = Vec::new();
            while let Some(other) = outlines.pop() {
                if let Some(one) = across(b, m, &outline, &other)? {
                    outline = one;
                    outlines.append(&mut apart);
                } else {
                    apart.push(other);
                }
            }
            outlines.extend(apart.into_iter().rev());
            outlines.push(outline);
        }
    }
    for Outline { of, sides, over } in &outlines {
        let beside: Vec<FaceId> = sides
            .iter()
            .chain(over)
            .flat_map(|s| s.faces.clone())
            .collect();
        let Some(rim) = straight_rim(b, m, sides)? else {
            untold.extend(beside);
            continue;
        };
        let over: Vec<&RimEdge> = rim.over.into_iter().chain(over).collect();
        let curves: Vec<Option<&Curve>> = rim.curves.iter().map(Some).collect();
        let mut prism = create_linear_sweep(k, &curves, m.way, 3.0 * depth, true)?;
        // a loop round its faces, or a hole in one: the edges it was closed over are on the
        // faces' side of it, and no other moved face is on the other
        let mut within = Vec::new();
        for (f, p) in &inner {
            within.push((of.contains(f), holds(k, &mut prism, *p, m.tol)?));
        }
        let round = within.contains(&(true, true));
        let mut fits = within.iter().all(|&(ours, inside)| {
            if ours {
                inside == round
            } else {
                !round && !inside
            }
        });
        for side in &over {
            let along = side.curve.natural_interval();
            for s in [0.25, 0.5, 0.75] {
                let p = side.curve.evaluate_point(k, along.evaluate(s))?;
                fits = fits && holds(k, &mut prism, p, m.tol)? == round;
            }
        }
        if !fits {
            untold.extend(beside);
            continue;
        }
        untold.extend(over.iter().flat_map(|s| s.faces.iter().copied()));
        told.extend(beside);
        // from as far before the layer to as far behind it
        let mut back = Axis2Placement::IDENTITY;
        back.set_origin(m.way * -depth);
        transform(k, &mut prism, &back)?;
        layer = if round {
            boolean_intersection(k, layer, prism)?
        } else {
            boolean_difference(k, layer, prism)?
        };
    }
    told.retain(|g| !untold.contains(g));
    Ok((layer, told))
}

/// Whether the point `p` of the plane a prism, or a cell of the layer, starts from or ends at is
/// in it.
fn holds(k: &Kernel, prism: &mut Brep, p: Point3, tol: f64) -> Result<bool> {
    for g in bp1::faces(prism, None)? {
        if point_on_face(k, prism, g, p, tol)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// For each of `supports`, the others that the moved faces' edges on it end at.
fn ends_on(b: &Brep, m: &Moved<'_>, supports: &[AnalyticSupport]) -> Result<Vec<Vec<usize>>> {
    // the edges of the moved faces: the surface beside each, and its ends
    let mut rim = Vec::new();
    for &f in m.picked {
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if m.picked.contains(&g) {
                    continue;
                }
                let on = face_ops::surface(b, g)?
                    .and_then(AnalyticSupport::of)
                    .and_then(|s| supports.iter().position(|t| same_surface(t, &s, m.tol)));
                if let Some(on) = on {
                    rim.push((on, <[_; 2]>::from(edge::start_end_vertices(b, e)?)));
                }
            }
        }
    }
    let mut ends = vec![Vec::new(); supports.len()];
    for (t, corners) in &rim {
        for (other, theirs) in &rim {
            if other != t && corners.iter().flatten().any(|v| theirs.contains(&Some(*v))) {
                if let Some(ends) = ends.get_mut(*t) {
                    ends.push(*other);
                }
            }
        }
    }
    Ok(ends)
}

/// The point `to` over the old plane that a wall on the surface `on` comes to, going on up the
/// steepest way from its point `p`; `None` where it does not come so far (the side of a lying
/// bar, past its top). A wall that is no plane, cylinder or ball is taken to go straight up.
fn up_the_wall(m: &Moved<'_>, on: Option<&AnalyticSupport>, p: Point3, to: f64) -> Option<Point3> {
    let level = |v: Vec3| v - m.n * v.dot(m.n);
    let over = p + m.n * (to - (p - m.origin).dot(m.n));
    let last = |hits: Vec<Point3>, way: Vec3| {
        let far = |p: &Point3| (*p - over).dot(way);
        hits.into_iter().max_by(|a, b| far(a).total_cmp(&far(b)))
    };
    match on.copied() {
        Some(AnalyticSupport::Plane { placement, .. }) => {
            let z = placement.z_axis();
            let across = level(z);
            let steep = across.dot(across);
            (steep > 0.0).then(|| over - across * ((over - p).dot(z) / steep))
        }
        Some(AnalyticSupport::Cylinder { placement, radius }) => {
            let (origin, axis) = (placement.origin(), placement.z_axis());
            let round = Cylinder {
                origin,
                axis,
                radius,
            };
            let way = level(p - round.centre_at(p)).unitize().ok()?;
            last(round.line_hits(over, way, m.tol), way)
        }
        Some(AnalyticSupport::Sphere { placement, radius }) => {
            let to = over - placement.origin();
            let rise = to.dot(m.n);
            let left = radius * radius - rise * rise;
            let way = level(p - placement.origin()).unitize().ok()?;
            (left > 0.0).then(|| over - level(to) + way * left.sqrt())
        }
        _ => Some(over),
    }
}

/// What stands over a wall in the old plane, by its faces: a hole or a pocket, or a post that
/// leans out over the wall.
struct Deck {
    /// Whether it is a post, and not a hole.
    solid: bool,
    faces: Vec<FaceId>,
    /// Their surfaces, each with whether the solid is on its inside.
    bounds: Vec<(Bound, bool)>,
    /// Whether every face of it has one there.
    whole: bool,
    /// The surfaces of those beside the moved faces, of those that are over the old plane as it is,
    /// and of those that lean over a hole ([`hollow`]): there it goes on between these.
    above: Vec<(Bound, bool)>,
    /// The same of a hole's cones and rounds, which have no [`Bound`].
    tapers: Vec<Implicit>,
    /// Whether it is a post that stands out over the old plane.
    high: bool,
    /// The edges of the moved faces, each with whether it is one of the deck's. `None` where that is
    /// not known: the face there is in line with one that a hole ends at, and may be a piece of it.
    rim: Vec<(EdgeId, Option<bool>)>,
}

impl Deck {
    /// The deck of the face `side`: a hole goes on over hollow edges, a post over sharp ones, and
    /// both over smooth ones, but not to a round that bends the other way (between a hole and a
    /// wall it has cut). A hole goes on past a pocket too, to its pieces there ([`one_side`]).
    fn of(k: &Kernel, b: &mut Brep, m: &Moved<'_>, side: FaceId, solid: bool) -> Result<Self> {
        let (mut faces, mut next) = (vec![side], vec![side]);
        let (mut bounds, mut whole, mut above) = (Vec::new(), true, Vec::new());
        let (mut high, mut tapers) = (false, Vec::new());
        let all = if solid {
            Vec::new()
        } else {
            bp1::faces(b, None)?
        };
        while let Some(g) = next.pop() {
            for &h in &all {
                let known = faces.contains(&h) || m.picked.contains(&h);
                if !known && one_side(k, b, m, g, h)? {
                    faces.push(h);
                    next.push(h);
                }
            }
            let out = solid && stands_out(k, b, m, g)?;
            high = high || out;
            if let Some(known) = filled(k, b, g)? {
                bounds.push(known);
                let there = out
                    || m.beside.contains(&g)
                    || !solid && leans_over(&known, false, m.n) && hollow(k, b, m, g)?;
                above.extend(there.then_some(known));
            } else {
                whole = false;
                if !solid && hollow(k, b, m, g)? {
                    tapers.extend(taper(b, g)?);
                }
            }
            for e in face4::edges(b, g, None, false, None)? {
                for h in edge::faces(b, e, None)? {
                    if faces.contains(&h) || m.picked.contains(&h) {
                        continue;
                    }
                    let turn = edge_inward(k, b, e, g)? + edge_inward(k, b, e, h)?;
                    let goes_on = if turn.length() > 1e-9 {
                        convex(k, b, e)? == solid
                    } else {
                        filled(k, b, h)?.is_some_and(|(bound, fills)| {
                            fills == solid || matches!(bound, Bound::Behind { .. })
                        })
                    };
                    if goes_on {
                        faces.push(h);
                        next.push(h);
                    }
                }
            }
        }
        let mut rim = Vec::new();
        for &f in m.picked {
            for e in face4::edges(b, f, None, false, None)? {
                for g in edge::faces(b, e, None)? {
                    if m.picked.contains(&g) {
                        continue;
                    }
                    let mut own = Some(faces.contains(&g));
                    for &h in faces.iter().filter(|_| !solid) {
                        if own == Some(false) && in_line(k, b, m, h, g)? {
                            own = None;
                        }
                    }
                    rim.push((e, own));
                }
            }
        }
        Ok(Self {
            solid,
            faces,
            bounds,
            whole,
            above,
            tapers,
            high,
            rim,
        })
    }

    /// Whether one of its faces that lean over comes up to the old plane ([`comes_up`]).
    fn reaches(&self, k: &Kernel, b: &mut Brep, m: &Moved<'_>) -> Result<bool> {
        for &f in &self.faces {
            if comes_up(k, b, m, f, self.solid)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether it can leave room over a place that it covers: one of its surfaces leans over it.
    fn closes(&self, n: Vec3) -> bool {
        let leans = |known: &(Bound, bool)| leans_over(known, self.solid, n);
        !self.whole || self.bounds.iter().any(leans)
    }

    /// For each of its surfaces that go on over the old plane, whether `p` is inside it.
    fn above(&self, p: Point3, tol: f64) -> Vec<Option<bool>> {
        let at = Extent3d::from_points(p, p);
        let in_taper = |t: &Implicit| {
            let out = t.signed_distance(p);
            (out.abs() > tol).then_some(out < 0.0)
        };
        let bounds = self.above.iter().map(|(b, _)| b.side_of(&at, tol));
        bounds.chain(self.tapers.iter().map(in_taper)).collect()
    }

    /// Whether it can end between `from`, a place that it covers in the old plane, and `to`: at one
    /// of its surfaces that go on over that plane. Not at one that has `from` on its far side
    /// already: that one is somewhere else (a short hole, in line with the place).
    fn may_end(&self, from: Point3, to: Point3, tol: f64) -> bool {
        let [was, is] = [from, to].map(|p| self.above(p, tol));
        let own = |at: usize| self.above.get(at).map(|(_, fills)| *fills == self.solid);
        let mut sides = was.iter().zip(&is).enumerate();
        sides.any(|(at, (was, is))| {
            was != is && (was.is_none() || own(at).is_none_or(|own| *was == Some(own)))
        })
    }

    /// For each of its surfaces, whether `p` is on the side of the solid; `None` on the surface.
    fn sides(&self, p: Point3, tol: f64) -> Vec<Option<bool>> {
        let at = Extent3d::from_points(p, p);
        let side = |(bound, fills): &(Bound, bool)| Some(bound.side_of(&at, tol)? == *fills);
        self.bounds.iter().map(side).collect()
    }

    /// Whether it covers the points `around` and all that is between them: it is inside each of its
    /// surfaces, and they are too.
    fn holds(&self, around: &[Point3], tol: f64) -> bool {
        let held = |&p: &Point3| self.sides(p, tol).iter().all(|&s| s == Some(self.solid));
        self.is_between() && around.iter().all(held)
    }

    /// Whether `p` is under a round of it: there it is, whatever else it has (a slot, or two holes
    /// that meet).
    fn is_round(&self, p: Point3, tol: f64) -> bool {
        let round = |(side, (bound, fills)): (Option<bool>, &(Bound, bool))| {
            side == Some(false) && !fills && !matches!(bound, Bound::Behind { .. })
        };
        !self.solid && self.sides(p, tol).into_iter().zip(&self.bounds).any(round)
    }

    /// Whether it is what is inside all of its surfaces.
    fn is_between(&self) -> bool {
        let inside = |(bound, fills): &(Bound, bool)| {
            *fills == self.solid || matches!(bound, Bound::Behind { .. })
        };
        self.whole && self.bounds.iter().all(inside)
    }

    /// Whether `p` is known to be beside it, and not under it.
    fn is_clear_of(&self, p: Point3, tol: f64) -> bool {
        self.is_between() && self.sides(p, tol).contains(&Some(!self.solid))
    }

    /// Whether it would take `p` too, by all that is known of it. Where `p` is not taken, it has an
    /// end before that, which none of its faces goes on to (a cross hole has taken all of the edge
    /// between the two).
    fn may_go_past(&self, p: Point3, tol: f64) -> bool {
        let within = |&side: &Option<bool>| side == Some(self.solid);
        self.sides(p, tol).iter().all(within)
            && self.tapers.iter().all(|t| t.signed_distance(p) < -tol)
    }

    /// Whether nothing of the `wall`, an upright cone, comes out from under it: a hole still covers
    /// all of it at the new plane, `depth` over the old one, or a post, no higher than the moved
    /// faces, none of it at the old one.
    /// Told by the square about its circle there.
    fn hides(
        &self,
        k: &Kernel,
        b: &mut Brep,
        m: &Moved<'_>,
        wall: &Hidden,
        depth: f64,
    ) -> Result<bool> {
        let (
            Some(AnalyticSupport::Cone {
                placement,
                semi_angle_deg,
                ..
            }),
            Some(&(e, _)),
        ) = (wall.on, wall.ends.first())
        else {
            return Ok(false);
        };
        let axis = placement.z_axis();
        if axis.dot(m.n).abs() < 1.0 - 1e-12 {
            return Ok(false);
        }
        let curve = edge_curve(k, b, e)?;
        let p = curve.evaluate_point(k, curve.natural_interval().evaluate(0.5))?;
        let out = p - placement.origin();
        let out = out - axis * out.dot(axis);
        let up = if self.solid { 0.0 } else { depth } - (p - m.origin).dot(m.n);
        // wide enough whichever way the cone opens
        let radius = out.length() + up.abs() * det::tan(semi_angle_deg.abs().to_radians());
        let middle = p - out + m.n * up;
        let (x, y) = (placement.x_axis() * radius, placement.y_axis() * radius);
        if self.solid {
            return Ok(!self.high && !moved_in(k, b, m, middle, [x, y])?);
        }
        let square = [x + y, x - y, y - x, (x + y) * -1.0].map(|corner| middle + corner);
        Ok(self.holds(&square, m.tol))
    }

    /// Whether the way up from the end `p` of a wall to `q` in the old plane goes in under it.
    fn covers(&self, p: Point3, q: Point3, tol: f64) -> bool {
        let mut ways = self.sides(p, tol).into_iter().zip(self.sides(q, tol));
        !self.whole || ways.any(|(p, q)| q == Some(self.solid) && p != q)
    }

    /// Whether that way goes in under it and comes out just at `q`: a hole through the very edge of
    /// the wall and the old plane.
    fn touches(&self, p: Point3, q: Point3, tol: f64) -> bool {
        let half = self.sides(p + (q - p) * 0.5, tol).into_iter();
        let mut ways = half.zip(self.sides(q, tol));
        ways.any(|(half, q)| q.is_none() && half == Some(self.solid))
    }
}

/// Whether a surface of a post (`solid`) or a hole, with the solid on its inside if `fills`, leans
/// over a place that the post or hole covers.
fn leans_over(&(bound, fills): &(Bound, bool), solid: bool, n: Vec3) -> bool {
    match bound {
        Bound::Behind { z, .. } => z.dot(n) * if fills == solid { 1.0 } else { -1.0 } > 1e-9,
        Bound::Round { axis, .. } => axis.dot(n).abs() < 1.0 - 1e-12,
        Bound::Ball { .. } => true,
    }
}

/// The surface of the face `f` if it is a cone or a torus.
fn taper(b: &Brep, f: FaceId) -> Result<Option<Implicit>> {
    let on = face_ops::surface(b, f)?.and_then(AnalyticSupport::of);
    let tapers = |s: &AnalyticSupport| {
        matches!(
            s,
            AnalyticSupport::Cone { .. } | AnalyticSupport::Torus { .. }
        )
    };
    Ok(on.filter(tapers).map(|s| s.implicit()))
}

/// Whether the face `f` can be a side of a hole that closes higher up: it is a plane that looks
/// down or has the void on its inside, and it does not go over smoothly to an upright face (the
/// bottom of a groove or a pocket: those go on up).
fn hollow(k: &Kernel, b: &mut Brep, m: &Moved<'_>, f: FaceId) -> Result<bool> {
    let leans = match (filled(k, b, f)?, taper(b, f)?) {
        (Some(known), _) => {
            let flat = matches!(known.0, Bound::Behind { .. });
            leans_over(&known, false, m.n) && (flat || !known.1)
        }
        (_, Some(taper)) => outward(k, b, f)?
            .is_some_and(|(at, n)| taper.signed_distance(at + n * (8.0 * m.tol)) < 0.0),
        _ => false,
    };
    if !leans {
        return Ok(false);
    }
    for e in face4::edges(b, f, None, false, None)? {
        for g in edge::faces(b, e, None)? {
            let on = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
            if g != f && on.is_some_and(|s| runs_along(&s, m.n)) {
                let turn = edge_inward(k, b, e, f)? + edge_inward(k, b, e, g)?;
                if turn.length() <= 1e-9 {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The sides of holes that none of the moved faces has an edge on, and that have taken a wall under
/// them at the old plane: what is left of a hole past a pocket, in a rib or a post there, where its
/// radius or its axis is another than in front (or its tip is there).
fn stumps(k: &Kernel, b: &mut Brep, m: &Moved<'_>) -> Result<Vec<FaceId>> {
    let mut found = Vec::new();
    for f in bp1::faces(b, None)? {
        let known = m.picked.contains(&f) || m.beside.contains(&f);
        if !known && hollow(k, b, m, f)? && took(k, b, m, f)? {
            found.push(f);
        }
    }
    Ok(found)
}

/// Whether the face `f` of a hole or a post leans over, and does so at the old plane: a moved face
/// has an edge on it, or it has taken a wall there ([`took`]). The top of a groove in the side of a
/// pocket does not, nor does a cone that stands in the pocket.
fn comes_up(k: &Kernel, b: &mut Brep, m: &Moved<'_>, f: FaceId, solid: bool) -> Result<bool> {
    let leans = match filled(k, b, f)? {
        Some(known) => leans_over(&known, solid, m.n),
        None => solid || taper(b, f)?.is_none() || hollow(k, b, m, f)?,
    };
    let known = solid || m.beside.contains(&f);
    Ok(leans && (known || hollow(k, b, m, f)? && took(k, b, m, f)?))
}

/// Whether the face `f` of a hole has taken a wall under it at the old plane: the wall ends at it,
/// and the way on up from there is in the hole.
fn took(k: &Kernel, b: &mut Brep, m: &Moved<'_>, f: FaceId) -> Result<bool> {
    let (bound, taper) = (filled(k, b, f)?, taper(b, f)?);
    let covers = |q: Point3| {
        let at = Extent3d::from_points(q, q);
        bound.is_some_and(|(bound, fills)| bound.side_of(&at, m.tol) == Some(!fills))
            || taper.is_some_and(|taper| taper.signed_distance(q) < -m.tol)
    };
    for e in face4::edges(b, f, None, false, None)? {
        let curve = edge_curve(k, b, e)?;
        for g in edge::faces(b, e, None)? {
            if g == f {
                continue;
            }
            let on = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
            for i in 0..STRETCHES {
                let s = (f64::from(i) + 0.5) / f64::from(STRETCHES);
                let p = curve.evaluate_point(k, curve.natural_interval().evaluate(s))?;
                if up_the_wall(m, on.as_ref(), p, 0.0).is_some_and(covers) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether the faces `f` and `g` are two pieces of one side of a hole, parted by a pocket: they are
/// [`in_line`]. Upright ones are the end of a hole, parted by the next hole ([`share_a_side`]).
fn one_side(k: &Kernel, b: &Brep, m: &Moved<'_>, f: FaceId, g: FaceId) -> Result<bool> {
    if !in_line(k, b, m, f, g)? {
        return Ok(false);
    }
    let on = face_ops::surface(b, f)?.and_then(AnalyticSupport::of);
    Ok(on.is_some_and(|s| !runs_along(&s, m.n)) || share_a_side(b, m, f, g)?)
}

/// Whether the faces `f` and `g` are on one surface, with the solid on the same side of it.
fn in_line(k: &Kernel, b: &Brep, m: &Moved<'_>, f: FaceId, g: FaceId) -> Result<bool> {
    let on =
        |f: FaceId| -> Result<_> { Ok(face_ops::surface(b, f)?.and_then(AnalyticSupport::of)) };
    let (Some(s), Some(t)) = (on(f)?, on(g)?) else {
        return Ok(false);
    };
    if !same_surface(&s, &t, m.tol) {
        return Ok(false);
    }
    let (Some((bound, fills)), Some((at, n))) = (filled(k, b, f)?, outward(k, b, g)?) else {
        return Ok(false);
    };
    Ok((bound.out_at(at).dot(n) > 0.0) == fills)
}

/// Whether one face that is not upright, the side of a hole, goes on from both `f` and `g`.
fn share_a_side(b: &Brep, m: &Moved<'_>, f: FaceId, g: FaceId) -> Result<bool> {
    let beside = |f: FaceId| -> Result<Vec<FaceId>> {
        let mut all = Vec::new();
        for e in face4::edges(b, f, None, false, None)? {
            all.extend(edge::faces(b, e, None)?);
        }
        Ok(all)
    };
    let others = beside(g)?;
    for h in beside(f)? {
        if others.contains(&h) && !m.picked.contains(&h) {
            let on = face_ops::surface(b, h)?.and_then(AnalyticSupport::of);
            if on.is_some_and(|s| !runs_along(&s, m.n)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether a moved face has a part in the square of the old plane that goes from `middle` as far as
/// each of `ways` and back.
fn moved_in(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    middle: Point3,
    ways: [Vec3; 2],
) -> Result<bool> {
    let within = |p: Point3| {
        let off = |way: &Vec3| (p - middle).dot(*way).abs() / way.length();
        ways.iter().all(|way| off(way) <= way.length() + m.tol)
    };
    let [x, y] = ways;
    for &f in m.picked {
        if point_on_face(k, b, f, middle, m.tol)?.is_some() {
            return Ok(true);
        }
        for e in face4::edges(b, f, None, false, None)? {
            let curve = edge_curve(k, b, e)?;
            if within(curve.evaluate_point(k, curve.natural_interval().evaluate(0.5))?) {
                return Ok(true);
            }
            for way in [x, y, x * -1.0, y * -1.0] {
                for hit in edge_plane_crossings(k, b, e, middle + way, way)? {
                    match hit {
                        PlaneCrossing::Point(q) if !within(q.point) => {}
                        _ => return Ok(true),
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Whether the face `f` has a part over the old plane, or one that may be.
fn stands_out(k: &Kernel, b: &Brep, m: &Moved<'_>, f: FaceId) -> Result<bool> {
    match face_ops::surface(b, f)?.and_then(AnalyticSupport::of) {
        Some(AnalyticSupport::Sphere { placement, radius }) => {
            return Ok((placement.origin() - m.origin).dot(m.n) + radius > m.tol);
        }
        // (farthest at their edges)
        Some(
            AnalyticSupport::Plane { .. }
            | AnalyticSupport::Cylinder { .. }
            | AnalyticSupport::Cone { .. },
        ) => {}
        _ => return Ok(true),
    }
    for e in face4::edges(b, f, None, false, None)? {
        if heights(k, b, e, m.origin, m.n)?.is_none_or(|[_, high, ..]| high > m.tol) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the face beside the moved ones at their edge `e` goes up over the old plane from there;
/// `None` where it runs out level.
fn rises(k: &Kernel, b: &mut Brep, m: &Moved<'_>, e: EdgeId) -> Result<Option<bool>> {
    for g in edge::faces(b, e, None)? {
        if !m.picked.contains(&g) {
            let rise = edge_inward(k, b, e, g)?.dot(m.n);
            return Ok((rise.abs() > 1e-9).then_some(rise > 0.0));
        }
    }
    Ok(None)
}

/// The surface of the face `f`, and whether the solid is on its inside.
fn filled(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Bound, bool)>> {
    let on = face_ops::surface(b, f)?.and_then(AnalyticSupport::of);
    let (Some(bound), Some((at, n))) = (on.as_ref().and_then(Bound::of), outward(k, b, f)?) else {
        return Ok(None);
    };
    Ok(Some((bound, bound.out_at(at).dot(n) > 0.0)))
}

/// A wall that ends on the way up at a deck, or on what is between the two (a chamfer, a ledge).
struct Hidden {
    face: FaceId,
    on: Option<AnalyticSupport>,
    bound: Option<(Bound, bool)>,
    /// Its outward normal at its middle.
    n: Vec3,
    /// Whether a moved face has an edge on it elsewhere: it is known to go up to the old plane.
    beside: bool,
    /// Whether it is a wall of the hole itself, cut short by another: a pocket's, where a hole
    /// along it ends flush with the pocket.
    within: bool,
    /// The edges it ends at, each with whether the face across has the solid over it.
    ends: Vec<(EdgeId, bool)>,
}

impl Hidden {
    /// The way out of it at its point `p`.
    fn outward(&self, p: Point3) -> Vec3 {
        match &self.bound {
            Some((bound, true)) => bound.out_at(p),
            Some((bound, false)) => bound.out_at(p) * -1.0,
            None => self.n,
        }
    }

    /// The straight edges of it that end where it goes in under the `deck`, if it is flat: those
    /// it has with neither the deck nor a moved face.
    fn goes_in(
        &self,
        k: &Kernel,
        b: &mut Brep,
        m: &Moved<'_>,
        deck: &Deck,
    ) -> Result<Vec<WallEnd>> {
        let mut found = Vec::new();
        if !matches!(self.on, Some(AnalyticSupport::Plane { .. })) {
            return Ok(found);
        }
        let (mut corners, mut sides) = (Vec::new(), Vec::new());
        for e in face4::edges(b, self.face, None, false, None)? {
            let across = edge::faces(b, e, None)?;
            let of_deck = |g: &FaceId| *g != self.face && deck.faces.contains(g);
            if across.iter().any(of_deck) {
                corners.extend(<[_; 2]>::from(edge::start_end_vertices(b, e)?));
            } else if !across.iter().any(|g| m.picked.contains(g)) {
                sides.push(e);
            }
        }
        let stops = if sides.is_empty() || corners.is_empty() {
            Vec::new()
        } else {
            surfaces_round(b, m, deck, self.face)?
        };
        for e in sides {
            let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? else {
                continue;
            };
            let line = edge_curve(k, b, e)?.is_line(k, 8, m.tol)?;
            let Ok(way) = (vertex::point(b, w)? - vertex::point(b, v)?).unitize() else {
                continue;
            };
            if line.is_none() {
                continue;
            }
            for (v, way) in [(v, way * -1.0), (w, way)] {
                if corners.contains(&Some(v)) {
                    found.push(WallEnd {
                        end: vertex::point(b, v)?,
                        way,
                        inward: edge_inward(k, b, e, self.face)?,
                        stops: stops.clone(),
                    });
                }
            }
        }
        Ok(found)
    }
}

/// A straight edge of a flat wall that ends where the wall goes in under a deck. Both go on there,
/// so the wall is only on its own side of that line.
struct WallEnd {
    /// Its end at the deck.
    end: Point3,
    /// The way on from there.
    way: Vec3,
    /// The way from it into the wall.
    inward: Vec3,
    /// The surfaces of what else ends at the deck (the end wall of a step): the line goes on no
    /// further than to one of them.
    stops: Vec<Bound>,
}

impl WallEnd {
    /// Whether the way up the wall from its point `from` to `to` passes this line under the `deck`.
    fn parts(&self, from: Point3, to: Point3, deck: &Deck, tol: f64) -> bool {
        let [was, is] = [from, to].map(|p| (p - self.end).dot(self.inward));
        if was <= tol || is >= -tol {
            return false;
        }
        let at = from + (to - from) * (was / (was - is));
        let stopped = |stop: &Bound| {
            let [low, high] = stop.reach_of(self.end, at);
            (low < -tol && high >= -tol) || (low <= tol && high > tol)
        };
        (at - self.end).dot(self.way) >= -tol
            && (deck.may_go_past(at, tol) || deck.is_round(at, tol))
            && !self.stops.iter().any(stopped)
    }
}

/// The surfaces of the faces that end at the `deck`, but for the `wall` and the moved ones.
fn surfaces_round(b: &Brep, m: &Moved<'_>, deck: &Deck, wall: FaceId) -> Result<Vec<Bound>> {
    let mut found = Vec::new();
    for &f in &deck.faces {
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if g != wall && !deck.faces.contains(&g) && !m.picked.contains(&g) {
                    let on = face_ops::surface(b, g)?.and_then(AnalyticSupport::of);
                    found.extend(on.as_ref().and_then(Bound::of));
                }
            }
        }
    }
    Ok(found)
}

/// Whether the edge `e` of the `wall` ends where the wall meets the `deck`.
fn ends_at(b: &Brep, wall: FaceId, e: EdgeId, deck: &Deck) -> Result<bool> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    for other in face4::edges(b, wall, None, false, None)? {
        let across = edge::faces(b, other, None)?;
        if across.iter().any(|g| *g != wall && deck.faces.contains(g)) {
            let (v, w) = edge::start_end_vertices(b, other)?;
            if [v, w]
                .iter()
                .flatten()
                .any(|v| [start, end].contains(&Some(*v)))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A face that looks down and that a deck ends at: the roof of a groove under a hole.
struct Roof {
    /// The middle of the edge between the two.
    at: Point3,
    /// The way from one end of that edge to the other, with no rise, and how far it goes to both
    /// sides of `at`; `None` for an edge that has no such way.
    along: Option<(Vec3, [f64; 2])>,
}

impl Roof {
    /// The roofs that the `deck` ends at. A round hole is none: it comes down to the lowest line of
    /// its cylinder.
    fn of(k: &Kernel, b: &mut Brep, m: &Moved<'_>, deck: &Deck) -> Result<Vec<Self>> {
        let mut roofs = Vec::new();
        for &g in &deck.faces {
            for e in face4::edges(b, g, None, false, None)? {
                let Some(curve) = edge::curve(b, e)? else {
                    continue;
                };
                let on = edge::interval(b, e)?;
                let [at, start, end] = [0.5 * on.min() + 0.5 * on.max(), on.min(), on.max()]
                    .map(|t| curve.evaluate_point(k, t));
                let (at, way) = (at?, end? - start?);
                let mut closes = false;
                for f in edge::faces(b, e, None)? {
                    closes = closes || !deck.faces.contains(&f) && looks_down(k, b, m, at, f)?;
                }
                if !closes {
                    continue;
                }
                let along = match (way - m.n * way.dot(m.n)).unitize() {
                    Ok(along) if way.length() > m.tol => {
                        heights(k, b, e, at, along)?.map(|[from, to, ..]| (along, [from, to]))
                    }
                    _ => None,
                };
                roofs.push(Self { at, along });
            }
        }
        Ok(roofs)
    }

    /// Whether the edge `e`, at which a wall ends on its way up, is lower than this roof and beside
    /// it, or next to it along the hole (the hole has taken all of the roof over `e` itself): there
    /// the wall goes on over the roof. A roof further along the hole says nothing of it.
    fn is_over(&self, k: &Kernel, b: &Brep, m: &Moved<'_>, e: EdgeId) -> Result<bool> {
        if heights(k, b, e, self.at, m.n)?.is_none_or(|[low, ..]| low >= -m.tol) {
            return Ok(false);
        }
        let Some((way, [from, to])) = self.along else {
            return Ok(true);
        };
        Ok(heights(k, b, e, self.at, way)?
            .is_none_or(|[low, high, ..]| high.min(to) - low.max(from) >= -m.tol))
    }
}

/// Whether the face `f` looks down at the point `at` of it, and is no round hole.
fn looks_down(k: &Kernel, b: &mut Brep, m: &Moved<'_>, at: Point3, f: FaceId) -> Result<bool> {
    if pull_side::normal_at(k, b, f, at)?.is_none_or(|normal| normal.dot(m.n) >= -1e-9) {
        return Ok(false);
    }
    if let Some((Bound::Round { at, radius, .. }, false)) = filled(k, b, f)? {
        let lowest = (at - m.origin).dot(m.n) - radius;
        for e in face4::edges(b, f, None, false, None)? {
            if heights(k, b, e, m.origin, m.n)?.is_some_and(|[low, ..]| low <= lowest + m.tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The walls that end at the `deck` on the way up, or at a face that leans over them on the way
/// there. At a floor beside the deck a wall has ended in the open, and so has one round the corner
/// from a side that leans back; but not under a [`Roof`] that the deck ends at. That one tells of
/// the walls below it wherever they end, for the way to them may lead past the moved faces: along a
/// groove that is open above on both sides of a bridge.
fn hidden_by(k: &Kernel, b: &mut Brep, m: &Moved<'_>, deck: &Deck) -> Result<Vec<Hidden>> {
    let mut hidden: Vec<Hidden> = Vec::new();
    let roofs = Roof::of(k, b, m, deck)?;
    let (mut seen, mut next) = (deck.faces.clone(), deck.faces.clone());
    while let Some(g) = next.pop() {
        for e in face4::edges(b, g, None, false, None)? {
            for h in edge::faces(b, e, None)? {
                let other = !seen.contains(&h) && !m.picked.contains(&h) && !m.beside.contains(&h);
                if other && outward(k, b, h)?.is_some() {
                    seen.push(h);
                    next.push(h);
                }
            }
        }
    }
    let near = seen.len();
    if !roofs.is_empty() {
        let all = bp1::faces(b, None)?.into_iter();
        let far: Vec<FaceId> = all
            .filter(|g| !seen.contains(g) && !m.picked.contains(g))
            .collect();
        seen.extend(far);
    }
    for (at, &g) in seen.iter().enumerate() {
        let up = outward(k, b, g)?.map(|(_, n)| n.dot(m.n));
        let between = !deck.faces.contains(&g);
        let roof = between && up.is_some_and(|up| up < -1e-9);
        let floor = between && up.is_some_and(|up| up >= 1.0 - 1e-9);
        let leans_back = between && up.is_some_and(|up| up > 1e-9);
        for e in face4::edges(b, g, None, false, None)? {
            let mut goes_on = false;
            for over in &roofs {
                goes_on = goes_on || leans_back && over.is_over(k, b, m, e)?;
            }
            if at >= near && !goes_on {
                continue;
            }
            for h in edge::faces(b, e, None)? {
                if h == g || m.picked.contains(&h) {
                    continue;
                }
                let Some((_, n)) = outward(k, b, h)? else {
                    continue;
                };
                let beside = m.beside.contains(&h);
                let on = face_ops::surface(b, h)?.and_then(AnalyticSupport::of);
                let flat = matches!(on, Some(AnalyticSupport::Plane { .. }))
                    && n.dot(m.n).abs() >= 1.0 - 1e-9;
                // (the floor of a pocket is no wall that the pocket hides)
                let within = deck.faces.contains(&h) && !deck.solid;
                let own = if within {
                    beside || !convex(k, b, e)?
                } else {
                    // (over a sharp edge a post goes on: the face there is one of its own sides)
                    deck.faces.contains(&h) && (beside || convex(k, b, e)?)
                };
                // (at a side that leans back only a wall round the corner has: a chamfer along the
                // deck is cut off the edge of the wall that goes on behind the deck)
                let ended = !goes_on
                    && (floor || leans_back && convex(k, b, e)? && ends_at(b, h, e, deck)?);
                if flat || own || ended || edge_inward(k, b, e, h)?.dot(m.n) >= -1e-9 {
                    continue;
                }
                match hidden.iter_mut().find(|wall| wall.face == h) {
                    Some(wall) if wall.ends.contains(&(e, roof)) => {}
                    Some(wall) => wall.ends.push((e, roof)),
                    None => hidden.push(Hidden {
                        face: h,
                        on,
                        bound: filled(k, b, h)?,
                        n,
                        beside,
                        within,
                        ends: vec![(e, roof)],
                    }),
                }
            }
        }
    }
    Ok(hidden)
}

/// Whether a floor (of a pocket, or of a step) ends at the `deck`, and what it ended at is gone.
///
/// Such a floor goes on under the deck. The level way on from its edge comes out in the open, or
/// it comes to a face of the deck on the far side. Before that there is a floor at the same height
/// again, or a wall that stands on the floor and goes in under the deck where that edge ends. Where
/// neither is, the deck has taken all of the wall that the floor ended at, and nothing tells where
/// that stood. It makes no difference if the deck still covers the floor's edge at the new plane,
/// `depth` over the old one: what it leaves free is on the far side, behind the wall.
fn loses_a_wall(k: &Kernel, b: &mut Brep, m: &Moved<'_>, deck: &Deck, depth: f64) -> Result<bool> {
    let reaches = deck.reaches(k, b, m)?;
    let mut floors: Vec<(FaceId, EdgeId, FaceId)> = Vec::new();
    for &g in &deck.faces {
        let upright = face_ops::surface(b, g)?
            .and_then(AnalyticSupport::of)
            .is_some_and(|s| runs_along(&s, m.n));
        for e in face4::edges(b, g, None, false, None)? {
            for h in edge::faces(b, e, None)? {
                // (the floor of a pocket that a hole ends in line with is a face of the deck too)
                let own = deck.faces.contains(&h) && (upright || !convex(k, b, e)?);
                // (beside a pocket the old plane tells of the new one, where nothing closes over it)
                let open = upright && !reaches;
                if h == g || own || open || m.picked.contains(&h) {
                    continue;
                }
                let on = face_ops::surface(b, h)?.and_then(AnalyticSupport::of);
                let faces_up = outward(k, b, h)?.is_some_and(|(_, n)| n.dot(m.n) >= 1.0 - 1e-9);
                if faces_up && matches!(on, Some(AnalyticSupport::Plane { .. })) {
                    floors.push((h, e, g));
                }
            }
        }
    }
    if floors.is_empty() {
        return Ok(false);
    }
    let mut sides = Vec::new();
    for &g in &deck.faces {
        let Some((bound, fills)) = filled(k, b, g)? else {
            return Ok(true);
        };
        sides.push((g, bound, if fills == deck.solid { -1.0 } else { 1.0 }));
    }
    for &(h, e, from) in &floors {
        let Some(&(_, side, inward)) = sides.iter().find(|(g, ..)| *g == from) else {
            continue;
        };
        // the walls that stand on the floor where it comes to the deck
        let mut walls = Vec::new();
        let mut corners = Vec::new();
        for &(_, e, _) in floors.iter().filter(|(floor, ..)| *floor == h) {
            corners.extend(<[_; 2]>::from(edge::start_end_vertices(b, e)?));
        }
        for beside in face4::edges(b, h, None, false, None)? {
            let ends = <[_; 2]>::from(edge::start_end_vertices(b, beside)?);
            let here = ends.iter().flatten().any(|v| corners.contains(&Some(*v)));
            if here && !convex(k, b, beside)? {
                for g in edge::faces(b, beside, None)? {
                    if g != h && (deck.faces.contains(&h) || !deck.faces.contains(&g)) {
                        walls.extend(filled(k, b, g)?);
                    }
                }
            }
        }
        let curve = edge_curve(k, b, e)?;
        for i in 0..STRETCHES {
            let s = (f64::from(i) + 0.5) / f64::from(STRETCHES);
            let p = curve.evaluate_point(k, curve.natural_interval().evaluate(s))?;
            let into = side.out_at(p) * inward;
            let Ok(way) = (into - m.n * into.dot(m.n)).unitize() else {
                return Ok(true);
            };
            let mut end = f64::INFINITY;
            for &(g, side, _) in &sides {
                for q in side.met_by(p, way, m.tol) {
                    let t = (q - p).dot(way);
                    if t > m.tol && t < end && point_on_face(k, b, g, q, m.tol)?.is_some() {
                        end = t;
                    }
                }
            }
            if end == f64::INFINITY {
                continue;
            }
            // (what comes free on the far side alone is the wall's other side: there is the solid)
            if deck.holds(&[p + m.n * (depth - (p - m.origin).dot(m.n))], m.tol) {
                continue;
            }
            let mut goes_on = walls.iter().any(|(wall, _)| {
                let [low, high] = wall.reach_of(p, p + way * end);
                low <= m.tol && high >= -m.tol
            });
            for &(_, other, _) in &floors {
                for hit in edge_plane_crossings(k, b, other, p, way.cross(m.n))? {
                    let ends = match hit {
                        PlaneCrossing::Point(q) => [q.point; 2],
                        PlaneCrossing::Along { start, end } => [start.point, end.point],
                    };
                    goes_on = goes_on
                        || ends.iter().any(|&q| {
                            let t = (q - p).dot(way);
                            (q - p).dot(m.n).abs() <= m.tol && t > m.tol && t <= end + m.tol
                        });
                }
            }
            if !goes_on {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// What the cells know of a wall that is on one of their surfaces.
struct Told<'a> {
    /// Which of the surfaces it is.
    own: usize,
    /// The surfaces.
    supports: &'a [AnalyticSupport],
    /// For each of the surfaces, whether it is one of the deck's.
    of_deck: &'a [bool],
    /// For each cell, whether it stands.
    standing: &'a [bool],
}

/// Whether on the side `way` of `from`, a point of the old plane under the `deck`, there can be
/// the void, and whether there can be the solid, were the deck not there.
///
/// At the first edge of the moved faces that way it is as they are just before it (the solid, if one
/// of them is there) if that edge is not one of the deck's. If it is, there is the solid past a hole
/// and past the foot of a post, and the void past the end of a post that goes no higher than the
/// moved faces; it can be either where the post runs out level, where nothing tells whether the
/// edge is one of the deck's, and where a hole would go on past it ([`Deck::may_go_past`]). Where
/// there is no such edge there is the void. From there back, each of the `walls` under the deck has
/// the void before it and the solid behind: for certain one that is beside the moved faces
/// elsewhere and ends no lower than the wall asked about, at `height` over the old plane (one that
/// ends lower may have ended at a step before that wall); any other may, or may have ended under
/// the deck.
fn can_be(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    deck: &Deck,
    walls: &[Hidden],
    (from, way, height): (Point3, Vec3, f64),
) -> Result<[bool; 2]> {
    let line = way.cross(m.n);
    let (mut far, mut first) = (f64::INFINITY, None);
    for &(e, own) in &deck.rim {
        for hit in edge_plane_crossings(k, b, e, from, line)? {
            let ends = match hit {
                PlaneCrossing::Point(p) => [p.point; 2],
                PlaneCrossing::Along { start, end } => [start.point, end.point],
            };
            for t in ends.map(|p| (p - from).dot(way)) {
                if t > m.tol && t < far {
                    (far, first) = (t, Some((e, own)));
                }
            }
        }
    }
    let mut solid = false;
    match first {
        Some((e, Some(true))) if deck.solid => match rises(k, b, m, e)? {
            Some(up) => solid = up,
            None => return Ok([true; 2]),
        },
        Some((_, Some(true))) => solid = true,
        Some((_, None)) => return Ok([true; 2]),
        Some((_, Some(false))) if !deck.solid && deck.may_go_past(from + way * far, m.tol) => {
            return Ok([true; 2]);
        }
        Some((_, Some(false))) if deck.solid => {
            for &f in m.picked {
                solid = solid || point_on_face(k, b, f, from + way * (0.5 * far), m.tol)?.is_some();
            }
        }
        _ => {}
    }
    let mut void = !solid;
    // where the walls under the deck cross that way: how far, whether they face along it, and
    // whether they are there for certain
    let mut turns: Vec<(f64, bool, bool)> = Vec::new();
    for wall in walls {
        for &(e, _) in wall.ends.iter().filter(|(_, roof)| !roof) {
            let curve = edge_curve(k, b, e)?;
            let along = curve.natural_interval();
            let at = |s: f64| -> Result<Option<(Point3, Point3)>> {
                let p = curve.evaluate_point(k, along.evaluate(s))?;
                Ok(up_the_wall(m, wall.on.as_ref(), p, 0.0).map(|q| (p, q)))
            };
            let past = |s: f64| -> Result<Option<bool>> {
                Ok(at(s)?.map(|(_, q)| (q - from).dot(line) > 0.0))
            };
            for i in 0..STRETCHES {
                let mut low = f64::from(i) / f64::from(STRETCHES);
                let mut high = f64::from(i + 1) / f64::from(STRETCHES);
                let (Some(first), Some(last)) = (past(low)?, past(high)?) else {
                    continue;
                };
                if first == last {
                    continue;
                }
                // (to the last bit of a parameter in 0..1)
                for _ in 0..52 {
                    let half = 0.5 * (low + high);
                    if past(half)? == Some(first) {
                        low = half;
                    } else {
                        high = half;
                    }
                }
                if let Some((p, q)) = at(low)? {
                    let t = (q - from).dot(way);
                    if t > m.tol && t < far - m.tol && deck.covers(p, q, m.tol) {
                        let certain = wall.beside && (p - from).dot(m.n) >= height - m.tol;
                        turns.push((t, wall.outward(p).dot(way) > 0.0, certain));
                    }
                }
            }
        }
    }
    turns.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, along, certain) in turns {
        let (before, behind) = if along {
            (&mut void, &mut solid)
        } else {
            (&mut solid, &mut void)
        };
        if *before {
            *behind = true;
            *before = !certain;
        }
    }
    Ok([void, solid])
}

/// Whether, on the way out, a hole beside the moved faces closes over a wall that none of them has
/// an edge on: at the old plane the hole has taken all of that wall (the side of a tooth, drilled
/// into at its corner, or a chamfer narrower than the hole through it). The wall would go on over
/// the closed hole, and the cells, cut by the surfaces beside the moved faces alone, do not know
/// it: the one there stands on both its sides, or on neither. A post that leans over a wall, and
/// leans on until the wall is free of it, does the same. So does a deck that has taken a wall
/// whole, where a floor still tells of it ([`loses_a_wall`]), and one over a wall whose surface is
/// none of those a cell can be told by.
///
/// Where one of the moved faces has an edge on such a wall elsewhere, or on another piece of its
/// surface, the cells do know it, but not that it stands under the hole (the round end of a rib
/// that the hole ends in, and that a slot parts). That is asked once the cells are told, with
/// `stand`: the surfaces of the `tools`, and which cells stand.
///
/// So does a hole that no moved face has an edge on ([`stumps`]).
///
/// Such a hole or post is a [`Deck`]. The faces told of here are those of a deck and those that
/// end under it.
fn passes_a_wall(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    tools: &[(Brep, Bound)],
    cells: &mut [(Brep, Vec<bool>)],
    stand: Option<(&[AnalyticSupport], &[bool])>,
    depth: f64,
) -> Result<bool> {
    let stumps = stumps(k, b, m)?;
    for solid in [false, true] {
        let mut told: Vec<FaceId> = Vec::new();
        let more: &[FaceId] = if solid { &[] } else { &stumps };
        for &side in m.beside.iter().chain(more) {
            if told.contains(&side) {
                continue;
            }
            let deck = Deck::of(k, b, m, side, solid)?;
            told.extend(&deck.faces);
            let walls = hidden_by(k, b, m, &deck)?;
            if let Some((supports, standing)) = stand {
                let mut deck_on = Vec::new();
                for &g in deck.faces.iter().filter(|g| m.beside.contains(g)) {
                    deck_on.extend(face_ops::surface(b, g)?.and_then(AnalyticSupport::of));
                }
                let of_deck = |s| deck_on.iter().any(|on| same_surface(s, on, m.tol));
                let of_deck: Vec<bool> = supports.iter().map(of_deck).collect();
                for wall in &walls {
                    let on = |on: &AnalyticSupport| {
                        supports.iter().position(|s| same_surface(s, on, m.tol))
                    };
                    // (`None` where the layer was cut to it as a whole)
                    let told = wall.on.as_ref().and_then(on).map(|own| Told {
                        own,
                        supports,
                        of_deck: &of_deck,
                        standing,
                    });
                    if told.is_none() && !wall.beside {
                        continue;
                    }
                    let known = told.as_ref();
                    if comes_back(k, b, m, (&deck, &walls), wall, tools, cells, known, depth)? {
                        return Ok(true);
                    }
                }
                continue;
            }
            let closes = deck.closes(m.n);
            if closes && !solid && loses_a_wall(k, b, m, &deck, depth)? {
                return Ok(true);
            }
            for wall in walls.iter().filter(|wall| !wall.beside) {
                if wall.bound.is_none() && deck.reaches(k, b, m)? {
                    if deck.hides(k, b, m, wall, depth)? {
                        continue;
                    }
                    return Ok(true);
                }
                if comes_back(k, b, m, (&deck, &walls), wall, tools, cells, None, depth)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether the way from `start` in the old plane to `over` in the new one goes through the surface
/// `t` where that comes up from an edge of the moved faces: a whole surface goes on where the body
/// has none of it (the slope of a notch beside a wall, over that wall).
fn comes_between(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    deck: &Deck,
    (t, on): (&Bound, &AnalyticSupport),
    [start, over]: [Point3; 2],
) -> Result<bool> {
    let [was, is] = [start, over].map(|p| t.side_of(&Extent3d::from_points(p, p), m.tol));
    let Ok(way) = (over - start).unitize() else {
        return Ok(false);
    };
    if was.is_none() || is.is_none() || was == is {
        return Ok(false);
    }
    for at in t.met_by(start, way, m.tol) {
        let gone = (at - start).dot(way);
        if gone < 0.0 || gone > (over - start).length() {
            continue;
        }
        let Some(foot) = up_the_wall(m, Some(on), at, 0.0) else {
            continue;
        };
        for &(e, _) in &deck.rim {
            let near = edge_closest_point(k, b, e, foot)?.closest.point;
            if (near - foot).length() <= m.tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the `wall` can come out from under the `deck` before the new plane.
///
/// The deck gives a wall free from an end, or between two holes, and by as little as the move
/// goes past that place. So the line it comes to in the new plane is told whole, not at some points
/// of it: in stretches, each halved until it lies to one side of every tool and of every surface of
/// the deck.
///
/// It does not come back where that line lies between the same surfaces of the deck as the place
/// in the old plane that it comes from, or crosses none but such as are not there
/// ([`Deck::may_end`]). Anywhere else it does if the body without the deck has the solid behind the
/// wall and the void before it at the old plane ([`can_be`]): a wall that ends at a flat below that
/// plane (a step, drilled along its corner) has the void on both sides there, and the floor of a
/// leaning pocket the solid. A wall of the deck itself has both, and so has one that comes out just
/// at the old plane.
///
/// Nor does it where it ends under the deck, at an edge that is there to be seen beside it
/// ([`WallEnd`]): at a step's floor, at the wall round the corner, at the top of a groove's flank.
///
/// A wall that the cells know is one of their surfaces: `told` names it, and the cells that stand.
/// There it is asked whether the wall comes back and the cells do not have it: the one behind it
/// stands, and the one before it does not, unless they were told wrong. The old plane tells of the
/// new one only up to the next surface that is not the deck's (past a bolt's head there is the void
/// on both sides of the wall) and that comes up beside the wall ([`comes_between`]).
fn comes_back(
    k: &Kernel,
    b: &mut Brep,
    m: &Moved<'_>,
    (deck, walls): (&Deck, &[Hidden]),
    wall: &Hidden,
    tools: &[(Brep, Bound)],
    cells: &mut [(Brep, Vec<bool>)],
    told: Option<&Told<'_>>,
    depth: f64,
) -> Result<bool> {
    let own = told.map(|told| told.own);
    let sides = wall.goes_in(k, b, m, deck)?;
    for &(e, _) in &wall.ends {
        let curve = edge_curve(k, b, e)?;
        let along = curve.natural_interval();
        let on_edge = |s: f64| curve.evaluate_point(k, along.evaluate(s));
        let at = |s: f64, to: f64| -> Result<Option<Point3>> {
            Ok(up_the_wall(m, wall.on.as_ref(), on_edge(s)?, to))
        };
        let step = 1.0 / f64::from(STRETCHES);
        let mut rest: Vec<[f64; 2]> = (0..STRETCHES)
            .map(|i| [f64::from(i) * step, f64::from(i + 1) * step])
            .collect();
        while let Some([from, to]) = rest.pop() {
            let half = 0.5 * (from + to);
            let (Some(a), Some(over), Some(z)) =
                (at(from, depth)?, at(half, depth)?, at(to, depth)?)
            else {
                // it ends before the new plane, all along or up to a place in between
                if to - from > 1e-3 * step {
                    rest.extend([[from, half], [half, to]]);
                }
                continue;
            };
            let way = z - a;
            let long = way.dot(way);
            let near = if long > 0.0 {
                a + way * ((over - a).dot(way) / long).clamp(0.0, 1.0)
            } else {
                a
            };
            let bow = (over - near).length();
            let spare = m.tol + bow;
            // whether the stretch lies on the surface, and whether it may cross it
            let lies = |[low, high]: [f64; 2]| bow <= m.tol && low >= -m.tol && high <= m.tol;
            let meets = |[low, high]: [f64; 2]| low <= spare && high >= -spare;
            let others = tools.iter().enumerate().filter(|&(t, _)| Some(t) != own);
            let to_tools: Vec<_> = others.map(|(_, (_, t))| t.reach_of(a, z)).collect();
            if to_tools.iter().any(|&reach| lies(reach)) {
                continue;
            }
            let mut to_deck = deck.above.iter().map(|(t, _)| t.reach_of(a, z));
            if to_tools.iter().any(|&reach| meets(reach))
                || to_deck.any(|reach| meets(reach) && !lies(reach))
            {
                // (from the lowest line of a lying hole its wall goes up to both sides, so the
                // stretch over that line stays long however little of the edge is left)
                let left = on_edge(to)? - on_edge(from)?;
                if way.length() + bow > m.tol && left.length() > m.tol {
                    rest.extend([[from, half], [half, to]]);
                }
                continue;
            }
            let far = (over - a).length().max((over - z).length()) + bow;
            let near_taper = |t: &Implicit| t.signed_distance(over).abs() <= far + m.tol;
            if to - from > 1e-3 * step && deck.tapers.iter().any(near_taper) {
                rest.extend([[from, half], [half, to]]);
                continue;
            }
            let new: Vec<bool> = to_tools.iter().map(|[_, high]| *high < 0.0).collect();
            let Some(start) = at(half, 0.0)? else {
                continue;
            };
            // (what a post that stands out has in the old plane is told by its surfaces alone)
            let mut solid = deck.high;
            for &f in m.picked {
                solid = solid || point_on_face(k, b, f, start, m.tol)?.is_some();
            }
            let end = curve.evaluate_point(k, along.evaluate(half))?;
            if sides.iter().any(|side| side.parts(end, over, deck, m.tol)) {
                continue;
            }
            let touches = deck.touches(end, start, m.tol);
            let covered = solid == deck.solid && deck.covers(end, start, m.tol);
            let ends = if covered {
                deck.may_end(start, over, m.tol)
            } else {
                touches && deck.above(over, m.tol) != deck.above(start, m.tol)
            };
            if !ends {
                continue;
            }
            let out = wall.outward(end);
            let Ok(out) = (out - m.n * out.dot(m.n)).unitize() else {
                continue;
            };
            let height = (end - start).dot(m.n);
            // the cells there, each with the side of the wall's own surface that it is on
            let mut here = Vec::new();
            for (at, (cell, sides)) in cells.iter_mut().enumerate() {
                let apart = sides.iter().enumerate().filter(|&(t, _)| Some(t) != own);
                if apart.map(|(_, side)| side).eq(&new) && holds(k, cell, over, m.tol)? {
                    here.push((at, own.and_then(|own| sides.get(own)).copied()));
                }
            }
            // (there may be no layer where a post that stands out leans over, or over the end of a
            // hole that has taken the tip of a wall)
            if here.is_empty() && told.is_none() && !wall.beside && !deck.high {
                continue;
            }
            // (the layer was cut to this wall, and has it there)
            if told.is_none() && wall.beside && !here.is_empty() {
                continue;
            }
            if let Some(told) = told {
                if deck.is_clear_of(start, m.tol) {
                    continue;
                }
                let mut passed = false;
                let others = tools.iter().zip(told.supports).zip(told.of_deck);
                for (((_, t), on), _) in others.filter(|(_, of_deck)| !**of_deck) {
                    passed = passed || comes_between(k, b, m, deck, (t, on), [start, over])?;
                }
                if passed {
                    continue;
                }
                let faces_out = tools
                    .get(told.own)
                    .is_some_and(|(_, t)| t.out_at(over).dot(out) > 0.0);
                let stands = |inside: bool| {
                    here.iter().any(|&(at, side)| {
                        side == Some(inside) && told.standing.get(at) == Some(&true)
                    })
                };
                if stands(faces_out) && !stands(!faces_out) {
                    continue;
                }
            }
            let [_, behind] = can_be(k, b, m, deck, walls, (start, out * -1.0, height))?;
            if touches && deck.solid && !behind {
                continue;
            }
            if touches || wall.within {
                return Ok(true);
            }
            let [before, _] = can_be(k, b, m, deck, walls, (start, out, height))?;
            if behind && before {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The cells of `layer`, cut by the whole surfaces of the faces beside the moved ones, that
/// stand on the moved faces.
#[allow(
    clippy::too_many_lines,
    reason = "one pass, read top to bottom: the tools, the cells, which of them stand, their caps"
)]
fn cells_on(k: &mut Kernel, b: &mut Brep, m: &Moved<'_>, layer: Brep, depth: f64) -> Result<Found> {
    let mut supports: Vec<AnalyticSupport> = Vec::new();
    let (layer, told) = within_straight_walls(k, b, m, layer, depth)?;
    for &g in m.beside.iter().filter(|g| !told.contains(g)) {
        let Some(s) = face_ops::surface(b, g)?.and_then(AnalyticSupport::of) else {
            return Ok(Found::Answer(None));
        };
        if !supports.iter().any(|known| same_surface(known, &s, m.tol)) {
            supports.push(s);
        }
    }
    if supports.len() > MAX_SURFACES {
        return Ok(Found::Answer(None));
    }
    let mut tools = Vec::new();
    for s in &supports {
        let Some(tool) = side_solid(k, s, m.origin, m.n, m.reach, m.tol)? else {
            return Ok(Found::Answer(None));
        };
        tools.push(tool);
    }
    // the cells: each piece on either side of each tool, with the sides it is on
    let mut cells: Vec<(Brep, Vec<bool>)> = vec![(layer, Vec::new())];
    for (tool, bound) in &tools {
        let mut next = Vec::new();
        for (cell, mut sides) in cells {
            let extent = calculate_bounding_box(k, &cell, BoundingBoxOptions::default())?;
            if let Some(inside) = bound.side_of(&extent, m.tol) {
                sides.push(inside);
                next.push((cell, sides));
                continue;
            }
            for inside in [true, false] {
                let (a, t) = (
                    cell.clone_standing_for_self()?,
                    tool.clone_standing_for_self()?,
                );
                let part = if inside {
                    boolean_intersection(k, a, t)?
                } else {
                    boolean_difference(k, a, t)?
                };
                if !bp1::faces(&part, None)?.is_empty() {
                    let mut sides = sides.clone();
                    sides.push(inside);
                    next.push((part, sides));
                }
            }
        }
        if next.len() > MAX_CELLS {
            return Ok(Found::Answer(None));
        }
        cells = next;
    }
    // told by whole cells: the pieces taken out of them below can hold the strip between a hole
    // that closes and a pocket's side that comes back beside it
    if m.adds && passes_a_wall(k, b, m, &tools, &mut cells, None, depth)? {
        return Ok(Found::Answer(None));
    }
    // where each cell stands on the old plane: on a moved face, off them, or not at all
    let mut taken: Vec<Option<Option<FaceId>>> = Vec::new();
    // whether a cell stands beside them and has a piece that does not reach the plane
    let mut mixed: Vec<bool> = Vec::new();
    // whether a cell had pieces of both kinds
    let mut split: Vec<bool> = Vec::new();
    for (cell, _) in &mut cells {
        let mut on: Option<FaceId> = None;
        let mut off = false;
        let mut loose = false;
        let mut away: Vec<FaceId> = Vec::new();
        for piece in pieces(cell)? {
            let (mut here, mut beside, mut foot) = (None, false, false);
            for &g in &piece {
                if mark(cell, g) == Some(FOOT) {
                    foot = true;
                    match m.stands_on(k, b, cell, g)? {
                        Stand::On(f) => here = here.or(Some(f)),
                        Stand::Off | Stand::Not => beside = true,
                    }
                }
            }
            // a piece that stands on them in part only is not one cell of the faces beside them
            if here.is_some() && beside {
                return Ok(Found::Answer(None));
            }
            if beside {
                away.extend_from_slice(&piece);
            }
            on = on.or(here);
            off = off || beside;
            loose = loose || !foot;
        }
        // A piece of a cell that stands beside them, where another stands on them, is another
        // place of the same surfaces (the far side of a ball that a bar on the moved face runs
        // through): it is no part of the move, and is taken out of the cell.
        split.push(on.is_some() && off);
        if on.is_some() && off {
            let editing = cell.editing_enabled();
            cell.set_editing_enabled(true);
            let removed = p5::remove_faces(k, cell, true, &away);
            cell.set_editing_enabled(editing);
            removed?;
            cell.refresh_cached_topology();
            off = false;
        }
        mixed.push(off && loose);
        taken.push((on.is_some() || off).then_some(on));
    }
    // A cell that does not reach the old plane lies past where two of the surfaces cross (a
    // shaft's sides past their corner, inside a wider head). The cells that reach the plane
    // tell how such a cell stands.
    //
    // First, a surface that runs along the way of the move (a pocket's upright side) stays where
    // it is. Along its line in the old plane it changes from a wall to none only where an edge of
    // the moved faces on it ends, and there another surface passes. So between the same sides of
    // the surfaces its edges end at, it is a wall at every height or at none: where the cells that
    // reach the plane stand alike across it, a cell past the plane stands as the one across it
    // does (the room over a side hole that has closed, between the sides of a pocket behind it).
    // This is told before the rest, which goes by the lines of the other surfaces, by three rules:
    //
    // A surface that runs along the way of the move (a step between a shaft and its head)
    // parts the layer into sections for the surfaces whose line in the old plane it cuts (not
    // for those it runs beside: a hole's upright side does not end a slanted side of the bar
    // it is in). In a section a surface is a wall where two cells that reach the plane lie
    // across it alone and stand differently: an edge of the moved faces lies on it there.
    // Where it is no wall in the section, the body knows nothing of it there (a head's
    // cylinder beside the shaft), and the cells across it stand alike. Where its line passes the
    // section by, no two cells lie across it at the plane, or two empty ones do (a hole's wall
    // inside another hole): past it, a cell beside an empty one is taken as empty (a hole's room
    // past a leaning side), but that a cell stands on one side is no sign that one stands on the
    // other (a corner's other wall, past the place where two creases beside it cross; a second
    // hole's room past the top of the first); it only speaks against another rule. Where it is a wall and
    // nothing stands on one side of it at the plane, nothing stands on that side past the
    // plane either: the wall goes on. A surface with no straight line in the old plane (a
    // ball, a cylinder askew) tells nothing. And two surfaces that cross never leave two
    // cells standing corner to corner with nothing beside them, so a cell between two that
    // stand, across from one that does not, stands (a hole's sides past where they meet: the
    // hole has closed).
    //
    // Where two rules tell differently, or a cell is left untold, this is not a move for
    // this way.
    let upright = |s: &AnalyticSupport| runs_along(s, m.n);
    // the way of each surface's line in the old plane, where it has one and is not upright
    let lines: Vec<Option<Vec3>> = supports
        .iter()
        .map(|s| match s {
            _ if upright(s) => None,
            AnalyticSupport::Plane { placement, .. } => Some(m.n.cross(placement.z_axis())),
            AnalyticSupport::Cylinder { placement, .. }
                if placement.z_axis().dot(m.n).abs() <= 1e-12 =>
            {
                Some(placement.z_axis())
            }
            _ => None,
        })
        .collect();
    // whether the surface `x` parts the layer into sections for a surface with the `line`
    let parts = |x: usize, line: Vec3| match supports.get(x) {
        Some(s @ AnalyticSupport::Plane { placement, .. }) => {
            upright(s) && placement.z_axis().dot(line).abs() > 1e-9 * line.length()
        }
        Some(s) => upright(s),
        None => false,
    };
    let signs: Vec<Vec<bool>> = cells.iter().map(|(_, sides)| sides.clone()).collect();
    let reaches: Vec<bool> = taken.iter().map(Option::is_some).collect();
    // the cell across exactly the surfaces `over` from the cell with the sides `of`
    let across = |of: &[bool], over: &[usize]| {
        signs.iter().position(|other| {
            of.iter()
                .zip(other)
                .enumerate()
                .all(|(x, (p, q))| (p != q) == over.contains(&x))
        })
    };
    // the surfaces that the moved faces' edges on each surface end at
    let ends = ends_on(b, m, &supports)?;
    // what the upright surfaces say of the cell `i`, as `tell` does
    let tell_upright = |i: usize, taken: &[Option<Option<FaceId>>]| {
        let known = |j: usize| taken.get(j).copied().flatten();
        let at_plane = |j: usize| known(j).filter(|_| reaches.get(j) == Some(&true));
        let mut says: Vec<Option<FaceId>> = Vec::new();
        let Some(sides) = signs.get(i) else {
            return (says, false);
        };
        for (t, ends) in ends.iter().enumerate() {
            if !supports.get(t).is_some_and(upright) {
                continue;
            }
            let Some(stand) = across(sides, &[t]).and_then(known) else {
                continue;
            };
            let mut met = false;
            let mut wall = false;
            let mut both = false;
            for (j, other) in signs.iter().enumerate() {
                if ends.iter().any(|&x| sides.get(x) != other.get(x)) {
                    continue;
                }
                let Some(x) = across(other, &[t]) else {
                    continue;
                };
                if let (Some(here), Some(there)) = (at_plane(j), at_plane(x)) {
                    met = true;
                    both = both || (here.is_some() && there.is_some());
                    wall = wall
                        || here.is_some() != there.is_some()
                        || [j, x].iter().any(|&c| split.get(c) == Some(&true));
                }
            }
            if !wall && (both || (met && stand.is_none())) {
                says.push(stand);
            }
        }
        let told = !says.is_empty();
        (says, told)
    };
    // what the rules say of the cell `i`, told by the others: `Some` it stands (on which face),
    // `None` not; and whether one of them has a sign for it
    let tell = |i: usize, taken: &[Option<Option<FaceId>>]| {
        let known = |j: usize| (j != i).then(|| taken.get(j).copied().flatten()).flatten();
        let mut says: Vec<Option<FaceId>> = Vec::new();
        let mut told = false;
        let Some(sides) = signs.get(i) else {
            return (says, told);
        };
        for (t, side) in sides.iter().enumerate() {
            let Some(line) = lines.get(t).copied().flatten() else {
                continue;
            };
            let mut both = false;
            let mut wall = false;
            let mut stands_here = false;
            for (j, other) in signs.iter().enumerate() {
                let same_section = sides
                    .iter()
                    .zip(other)
                    .enumerate()
                    .all(|(x, (p, q))| p == q || !parts(x, line));
                let (Some(&true), true, Some(stand)) = (reaches.get(j), same_section, known(j))
                else {
                    continue;
                };
                if stand.is_some() && other.get(t) == Some(side) {
                    stands_here = true;
                }
                let beyond = across(other, &[t]).filter(|&x| reaches.get(x) == Some(&true));
                if let Some(there) = beyond.and_then(known) {
                    both = both || (there.is_some() && stand.is_some());
                    wall = wall || there.is_some() != stand.is_some();
                }
            }
            if !wall {
                if let Some(stand) = across(sides, &[t]).and_then(known) {
                    says.push(stand);
                    told = told || both || stand.is_none();
                }
            } else if !stands_here {
                says.push(None);
                told = true;
            }
        }
        for t in 0..sides.len() {
            for u in 0..t {
                // both stand, and the cell across both does not
                if let (Some(Some(a)), Some(Some(_)), Some(None)) = (
                    across(sides, &[t]).and_then(known),
                    across(sides, &[u]).and_then(known),
                    across(sides, &[t, u]).and_then(known),
                ) {
                    says.push(Some(a));
                    told = true;
                }
            }
        }
        (says, told)
    };
    loop {
        let mut found: Vec<(usize, Option<FaceId>)> = Vec::new();
        for upright_only in [true, false] {
            if !found.is_empty() {
                break;
            }
            for i in 0..signs.len() {
                if taken.get(i).copied().flatten().is_some() {
                    continue;
                }
                let (says, told) = if upright_only {
                    tell_upright(i, &taken)
                } else {
                    tell(i, &taken)
                };
                let on = says.iter().find_map(|stand| *stand);
                match (on, says.iter().any(Option::is_none)) {
                    (Some(_), true) => return Ok(Found::Answer(None)),
                    (stand, _) if told => found.push((i, stand)),
                    _ => {}
                }
            }
        }
        if found.is_empty() {
            break;
        }
        for (i, stand) in found {
            if let Some(slot) = taken.get_mut(i) {
                *slot = Some(stand);
            }
        }
    }
    if taken.iter().any(Option::is_none) {
        return Ok(Found::Answer(None));
    }
    let standing: Vec<bool> = taken.iter().map(|on| on.flatten().is_some()).collect();
    let stand = Some((&supports[..], &standing[..]));
    if m.adds && passes_a_wall(k, b, m, &tools, &mut cells, stand, depth)? {
        return Ok(Found::Answer(None));
    }
    // A cell that stands beside them at the plane with a piece that does not reach it (past
    // where two of the surfaces cross, the other piece far on the other side) is told by that
    // other piece. Where the rules, by the cells but itself, all say it stands, the piece past
    // the crossing is not told by it, and this is not a move for this way.
    for (i, &both) in mixed.iter().enumerate() {
        let says = if both { tell(i, &taken).0 } else { Vec::new() };
        if !says.is_empty() && says.iter().all(Option::is_some) {
            return Ok(Found::Answer(None));
        }
    }
    // Two of the surfaces can cross past the plane at two places, and the body show both of them at
    // one place only (a hole with a ridge, in a block's front, and in a rib behind it one side of the
    // hole). At the other place the rules above know nothing of the second surface. Where they tell a
    // cell past the crossing there to stand as the one across that surface, and the plane shows, where
    // both are walls, that it does not, this is not a move for this way.
    let stands = |j: usize| standing.get(j).copied();
    let at_plane = |j: usize| stands(j).filter(|_| reaches.get(j) == Some(&true));
    // whether the surface `t` is a wall at the plane in the section of a cell with these `sides`
    let is_wall = |sides: &[bool], t: usize| {
        lines.get(t).copied().flatten().is_some_and(|line| {
            signs.iter().enumerate().any(|(j, other)| {
                sides
                    .iter()
                    .zip(other)
                    .enumerate()
                    .all(|(x, (p, q))| p == q || !parts(x, line))
                    && at_plane(j)
                        .is_some_and(|stand| across(other, &[t]).and_then(at_plane) == Some(!stand))
            })
        })
    };
    for (i, sides) in signs.iter().enumerate() {
        let Some(stand) = stands(i).filter(|_| reaches.get(i) == Some(&false)) else {
            continue;
        };
        // the leaning surfaces that are walls here at the plane; upright ones only say where here is
        let here: Vec<usize> = (0..sides.len())
            .filter(|&t| supports.get(t).is_some_and(|s| !upright(s)) && is_wall(sides, t))
            .collect();
        if here.is_empty() {
            continue;
        }
        for (t, support) in supports.iter().enumerate() {
            if upright(support)
                || here.contains(&t)
                || across(sides, &[t]).and_then(stands) != Some(stand)
            {
                continue;
            }
            let shown = signs.iter().enumerate().any(|(j, other)| {
                at_plane(j) == Some(!stand)
                    && across(other, &[t]).and_then(at_plane) == Some(stand)
                    && sides
                        .iter()
                        .zip(other)
                        .zip(&supports)
                        .all(|((p, q), s)| p == q || upright(s))
                    && here.iter().all(|&u| is_wall(other, u))
            });
            if shown {
                return Ok(Found::Answer(None));
            }
        }
    }
    let mut standing: Vec<(Brep, FaceId)> = Vec::new();
    for ((cell, _), from) in cells.into_iter().zip(taken) {
        let Some(from) = from.flatten() else {
            continue;
        };
        if bp1::faces(&cell, None)?
            .iter()
            .any(|&g| mark(&cell, g) == Some(SIDE))
        {
            return Ok(Found::Answer(Some(FlatPast::Open)));
        }
        standing.push((cell, from));
    }
    if standing.is_empty() {
        return Ok(Found::Answer(None));
    }
    // Inward, the cells may reach past the body where the surfaces part, and hold a part of
    // it that hangs beside the moved faces and has nothing to do with them: every piece of the
    // body in the cells must stand on a moved face.
    if !m.adds {
        let mut all: Option<Brep> = None;
        for (cell, _) in &standing {
            let cell = cell.clone_standing_for_self()?;
            all = Some(match all {
                None => cell,
                Some(sum) => boolean_union(k, sum, cell)?,
            });
        }
        if let Some(all) = all {
            let mut held = boolean_intersection(k, m.marked(b)?, all)?;
            for piece in pieces(&held)? {
                let mut on = false;
                for &g in &piece {
                    on = on || matches!(m.stands_on(k, b, &mut held, g)?, Stand::On(_));
                }
                if !on {
                    return Ok(Found::Answer(Some(FlatPast::RunsOver)));
                }
            }
        }
    }
    let mut capped = false;
    let mut out = Vec::new();
    for (mut cell, from) in standing {
        let far = caps(&cell, &bp1::faces(&cell, None)?);
        let pairs: Vec<_> = far.into_iter().map(|g| (from, g)).collect();
        capped = cap(k, b, &pairs, &mut cell)? || capped;
        out.push(cell);
    }
    if !capped {
        let largest = reach_of(k, m, &mut out)?;
        return Ok(Found::Answer(Some(FlatPast::NothingLeft { largest })));
    }
    Ok(Found::Tools(out))
}

/// The pairs of a face beside the moved ones and another face of the body that share an edge
/// in `b`, each by its number among the body's faces; `of` reads a face's number.
fn meetings(
    b: &Brep,
    m: &Moved<'_>,
    of: &dyn Fn(FaceId) -> Option<i64>,
) -> Result<Vec<(i64, i64)>> {
    let mut out = Vec::new();
    for f in bp1::faces(b, None)? {
        let Some(v) = of(f) else {
            continue;
        };
        if !m.face(v).is_some_and(|x| m.beside.contains(&x)) {
            continue;
        }
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if let Some(w) = of(g).filter(|&w| m.other(w)) {
                    if !out.contains(&(v, w)) {
                        out.push((v, w));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// An edge between two faces of the body, each by its mark, all the moved ones by [`CAP`].
struct Meeting {
    edge: EdgeId,
    /// The two faces, the lower mark first.
    pair: [i64; 2],
    /// Its middle.
    at: Point3,
    /// Its ends.
    ends: [Point3; 2],
}

/// The edges of `b` that part two faces `of` numbers.
fn edges_between(k: &Kernel, b: &Brep, of: &dyn Fn(FaceId) -> Option<i64>) -> Result<Vec<Meeting>> {
    let mut out = Vec::new();
    for e in bp1::edges(b, None)? {
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        if let [x, y] = edge::faces(b, e, None)?.as_slice() {
            if let (Some(x), Some(y)) = (of(*x), of(*y)) {
                let interval = edge::interval(b, e)?;
                let at = |s: f64| curve.evaluate_point(k, interval.evaluate(s));
                out.push(Meeting {
                    edge: e,
                    pair: [x.min(y), x.max(y)],
                    at: at(0.5)?,
                    ends: [at(0.0)?, at(1.0)?],
                });
            }
        }
    }
    Ok(out)
}

/// The edge of `among` between the two faces `pair` whose middle is nearest `at` across the move.
fn nearest<'a>(
    m: &Moved<'_>,
    among: &'a [Meeting],
    pair: [i64; 2],
    at: Point3,
) -> Option<&'a Meeting> {
    let off = |o: &Meeting| {
        let v = at - o.at;
        (v - m.n * v.dot(m.n)).length()
    };
    let same = among.iter().filter(|o| o.pair == pair);
    same.min_by(|a, b| off(a).total_cmp(&off(b)))
}

/// Whether the point `p` lies on the line between the two points `ends`, to `tol`, as seen
/// along the unit vector `n`: a line seen end on is its one point.
fn seen_on(n: Vec3, tol: f64, p: Point3, [a, b]: [Point3; 2]) -> bool {
    let flat = |v: Vec3| v - n * v.dot(n);
    let (along, to) = (flat(b - a), flat(p - a));
    let square = along.dot(along);
    let at = if square > 0.0 {
        (to.dot(along) / square).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (to - along * at).length() <= tol
}

/// The edges of the body (`before`) that the edge `new` of the result stands in for: the one
/// between the same two faces, moved; else, where the two did not meet before, the edges it
/// passed on its way from one to the other, over faces that are `gone` (a flat's edge on a bar
/// that has passed the corner of two of its sides is the edge it was on the first one, and that
/// corner's). Of several such edges the nearest across the move; one that does not reach to the
/// edge `new` and is nearer to another `made` between the same two faces is that one's, if this
/// one came another way (a round whose far side the flat reaches first on one side).
fn stood_for(
    m: &Moved<'_>,
    before: &[Meeting],
    gone: &[i64],
    made: &[Meeting],
    new: &Meeting,
) -> Vec<EdgeId> {
    let off = |old: &Meeting| {
        let v = new.at - old.at;
        (v - m.n * v.dot(m.n)).length()
    };
    // whether an old edge and the new one touch, as seen along the move, on the lines between
    // their ends
    let reaches = |old: &Meeting| {
        let on = |p: Point3, ends: [Point3; 2]| seen_on(m.n, m.tol, p, ends);
        old.ends.iter().any(|&p| on(p, new.ends)) || new.ends.iter().any(|&p| on(p, old.ends))
    };
    let between = |x: i64, y: i64| nearest(m, before, [x.min(y), x.max(y)], new.at);
    let [from, to] = new.pair;
    let same = between(from, to);
    if let Some(same) = same {
        let nearer = nearest(m, made, new.pair, same.at).is_some_and(|o| o.edge != new.edge);
        if !nearer || reaches(same) {
            return vec![same.edge];
        }
    }
    let other = |o: &Meeting, x: i64| {
        let [a, b] = o.pair;
        (a == x).then_some(b).or_else(|| (b == x).then_some(a))
    };
    // over a face that stays: an edge of it that reaches to the new one, and its edge with the
    // moved faces
    let by = |x: i64, y: i64| between(x, y).filter(|o| reaches(o));
    let over_one = || {
        let far = if from == CAP {
            Some(to)
        } else {
            (to == CAP).then_some(from)
        }?;
        let mut ways: Vec<_> = before
            .iter()
            .filter(|o| o.pair.contains(&CAP))
            .filter_map(|o| other(o, CAP))
            .filter_map(|f| by(f, far).zip(between(CAP, f)))
            .collect();
        ways.sort_by(|a, b| off(a.0).total_cmp(&off(b.0)));
        ways.first().map(|(a, b)| vec![a.edge, b.edge])
    };
    // each way: the edges so far, the face it has come to
    let mut first: Vec<(&Meeting, i64)> = before
        .iter()
        .filter_map(|o| other(o, from).map(|f| (o, f)))
        .filter(|(_, f)| gone.contains(f))
        .collect();
    first.sort_by(|a, b| off(a.0).total_cmp(&off(b.0)));
    for (start, face) in first {
        let mut ways = vec![(vec![start.edge], face)];
        let mut seen = vec![face];
        let mut next = 0;
        while let Some((way, at)) = ways.get(next).cloned() {
            if let Some(last) = between(at, to) {
                return way.into_iter().chain([last.edge]).collect();
            }
            for &f in gone {
                if !seen.contains(&f) {
                    if let Some(over) = between(at, f) {
                        seen.push(f);
                        ways.push((way.iter().copied().chain([over.edge]).collect(), f));
                    }
                }
            }
            next += 1;
        }
    }
    same.map(|o| vec![o.edge])
        .or_else(over_one)
        .unwrap_or_default()
}

/// Gives each edge of `result` that the Booleans made anew the attributes of the edges of the
/// body it stands in for ([`stood_for`]), as the general move does, which moves the edges it has.
fn carry_edges(k: &mut Kernel, b: &Brep, m: &Moved<'_>, result: &mut Brep) -> Result<()> {
    let number = |f: FaceId| {
        if m.picked.contains(&f) {
            return Some(CAP);
        }
        let i = m.faces.iter().position(|&x| x == f)?;
        i64::try_from(i).ok().map(|i| BODY + i)
    };
    let before = edges_between(k, b, &number)?;
    let left = bp1::faces(result, None)?;
    let left: Vec<i64> = left.into_iter().filter_map(|f| mark(result, f)).collect();
    let mut gone: Vec<i64> = m.faces.iter().filter_map(|&f| number(f)).collect();
    gone.retain(|v| !left.contains(v));
    let made = edges_between(k, result, &|f| mark(result, f))?;
    let mut pairs = Vec::new();
    for new in &made {
        // an edge that is the body's own stands for itself, and where a moved face has come just
        // to it for that face's edge too
        let own = marked(result, EntityRef::Edge(new.edge)).is_some();
        if own && !new.pair.contains(&CAP) {
            continue;
        }
        for old in stood_for(m, &before, &gone, &made, new) {
            pairs.push((old, new.edge));
        }
    }
    // an edge of the moved faces that closed up with another into one is that one too
    for old in before.iter().filter(|o| o.pair.contains(&CAP)) {
        if let Some(new) = nearest(m, &made, old.pair, old.at) {
            if !pairs.contains(&(old.edge, new.edge)) {
                pairs.push((old.edge, new.edge));
            }
        }
    }
    let pairs: Vec<_> = pairs
        .into_iter()
        .map(|(old, new)| (EntityRef::Edge(old), EntityRef::Edge(new)))
        .collect();
    if pairs.is_empty() {
        return Ok(());
    }
    let joined: Vec<_> = made.iter().map(|new| EntityRef::Edge(new.edge)).collect();
    let joined: Vec<_> = joined
        .into_iter()
        .filter(|&e| marked(result, e).is_some())
        .collect();
    crate::offset::offset_executive::p2::carry_attributes(k, b, &pairs, result, Some(&joined))
}

/// (#33705) The coplanar plane faces `picked` of the solid `b` moved `distance` along their
/// outward normal (negative: into the body), past the faces beside them. Inward, where the
/// body ends at the old plane, its own part of the layer between the old plane and the new one
/// behind the moved faces is taken away (`own`; without it the cells alone are tried, for
/// tests of them). Else the cells of that layer, cut by the whole surfaces of the faces beside
/// the moved ones, that stand on the moved faces are added to the body or taken from it.
///
/// `None` where the faces are not such faces, a face beside them is not a plane, a cylinder or
/// a sphere or only touches their plane, or no cell stands on them: no such move is built. The
/// body is as it was unless the answer is [`FlatPast::Moved`].
///
/// # Errors
///
/// Those of the queries, the tools and the Booleans (the body rolled back).
pub fn offset_flat_past_neighbours(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    distance: f64,
    own: bool,
) -> Result<Option<FlatPast>> {
    if !(distance.is_finite() && distance != 0.0) || picked.is_empty() {
        return Ok(None);
    }
    b.with_rollback_untouched(
        |b| moved_past(k, b, picked, distance, own),
        |r| matches!(r, Ok(Some(FlatPast::Moved))),
    )
}

/// The region outside the solid that face `f` bounds: the space round the body, or a closed
/// cavity. `None` for a face with solid on both sides.
fn outside(b: &Brep, f: FaceId) -> Result<Option<RegionId>> {
    for r in face_ops::face_side_regions(b, f)?.into_iter().flatten() {
        if b.region(r)?.is_void() != 0 {
            return Ok(Some(r));
        }
    }
    Ok(None)
}

/// The move of `picked` by `distance`; `None` where they are not faces of one plane facing one
/// way.
fn moved_faces<'a>(
    k: &Kernel,
    b: &Brep,
    picked: &'a [FaceId],
    distance: f64,
) -> Result<Option<Moved<'a>>> {
    let tol = b.tolerance();
    // the one plane of the moved faces and its outward normal
    let mut plane: Option<(Point3, Vec3)> = None;
    for &f in picked {
        let Some(surface) = face_ops::surface(b, f)? else {
            return Ok(None);
        };
        if surface.procedural_definition().is_some()
            || !matches!(
                AnalyticSupport::of(surface),
                Some(AnalyticSupport::Plane { .. })
            )
        {
            return Ok(None);
        }
        let Some((at, n)) = outward(k, b, f)? else {
            return Ok(None);
        };
        match plane {
            None => plane = Some((at, n)),
            Some((o, m)) => {
                if m.dot(n) < 1.0 - 1e-9 || (at - o).dot(m).abs() > tol {
                    return Ok(None);
                }
            }
        }
    }
    let Some((origin, n)) = plane else {
        return Ok(None);
    };
    // the faces beside them, each once
    let faces = bp1::faces(b, None)?;
    let mut beside: Vec<FaceId> = Vec::new();
    for &f in picked {
        for e in face4::edges(b, f, None, false, None)? {
            for g in edge::faces(b, e, None)? {
                if !picked.contains(&g) && !beside.contains(&g) {
                    beside.push(g);
                }
            }
        }
    }
    let adds = distance > 0.0;
    let way = if adds { n } else { n * -1.0 };
    let extent = calculate_bounding_box(k, b, BoundingBoxOptions::default())?;
    let reach = 2.0 * (extent.max() - extent.min()).length() + 2.0 * distance.abs() + 1.0;
    Ok(Some(Moved {
        picked,
        beside,
        faces,
        level: Vec::new(),
        origin,
        n,
        way,
        adds,
        tol,
        reach,
    }))
}

/// [`offset_flat_past_neighbours`] on `b`, which the caller rolls back.
#[allow(
    clippy::too_many_lines,
    reason = "one move, read top to bottom: the plane, the layer, the tools, the Booleans, the checks"
)]
fn moved_past(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[FaceId],
    distance: f64,
    own: bool,
) -> Result<Option<FlatPast>> {
    if !p2::is_manifold_solid(b)? {
        return Ok(None);
    }
    let Some(mut m) = moved_faces(k, b, picked, distance)? else {
        return Ok(None);
    };
    let open = picked
        .iter()
        .map(|&f| outside(b, f))
        .collect::<Result<Vec<_>>>()?;
    for &f in &m.faces {
        let round = outside(b, f)?;
        if picked.contains(&f) || (round.is_some() && !open.contains(&round)) {
            continue;
        }
        let flat = face_ops::surface(b, f)?
            .and_then(AnalyticSupport::of)
            .is_some_and(|s| matches!(s, AnalyticSupport::Plane { .. }));
        if flat && outward(k, b, f)?.is_some_and(|(_, n)| n.dot(m.n) >= 1.0 - 1e-9) {
            m.level.push(f);
        }
    }
    let Moved {
        origin,
        way,
        adds,
        reach,
        ..
    } = m;
    // the layer: from the old plane the way the faces move
    let mut layer = create_box(
        k,
        Point3::new(-reach, -reach, 0.0),
        2.0 * reach,
        2.0 * reach,
        distance.abs(),
    )?;
    transform(k, &mut layer, &frame(origin, way))?;
    for f in bp1::faces(&layer, None)? {
        let Some((_, to)) = outward(k, &layer, f)? else {
            return Ok(None);
        };
        let along = to.dot(way);
        let value = if along < -0.5 {
            FOOT
        } else if along > 0.5 {
            CAP
        } else {
            SIDE
        };
        set_mark(&mut layer, f, value)?;
    }
    let mut found = if adds || !own {
        Found::Next
    } else {
        own_part(k, b, &m, &layer)?
    };
    if matches!(found, Found::Next) {
        found = cells_on(k, b, &m, layer, distance.abs())?;
    }
    let tools = match found {
        Found::Tools(tools) => tools,
        Found::Answer(answer) => return Ok(answer),
        Found::Next => return Ok(None),
    };
    // the body, each face marked as itself, with the tools added or taken away
    let mut input = InputStanding::of(b)?;
    let before = meetings(b, &m, &|f| {
        m.faces
            .iter()
            .position(|&x| x == f)
            .and_then(|i| i64::try_from(i).ok())
            .map(|i| BODY + i)
    })?;
    let mut result = m.marked(b)?;
    for tool in tools {
        result = if adds {
            boolean_union(k, result, tool)?
        } else {
            boolean_difference(k, result, tool)?
        };
    }
    // What the result may not have: a face from no face of the body (a wall that would have
    // to turn round), the moved faces gone; and outward, another face of the body gone, met
    // by a moved face, or met by a face beside them that it did not meet before.
    // A round face beside the moved ones that grows back over its own seam comes out in two
    // faces, the one past the seam with no mark: it is that face, and is marked as it is.
    for f in bp1::faces(&result, None)? {
        if mark(&result, f).is_some() {
            continue;
        }
        let Some(s) = face_ops::surface(&result, f)?.and_then(AnalyticSupport::of) else {
            continue;
        };
        if matches!(s, AnalyticSupport::Plane { .. }) {
            continue;
        }
        let mut same = None;
        for e in face4::edges(&result, f, None, false, None)? {
            for g in edge::faces(&result, e, None)? {
                let beside =
                    mark(&result, g).filter(|&v| m.face(v).is_some_and(|x| m.beside.contains(&x)));
                let on = face_ops::surface(&result, g)?.and_then(AnalyticSupport::of);
                if on.is_some_and(|t| same_surface(&s, &t, m.tol)) {
                    same = same.or(beside);
                }
            }
        }
        if let Some(v) = same {
            set_mark(&mut result, f, v)?;
        }
    }
    let mut left = vec![false; m.faces.len()];
    let mut caps = Vec::new();
    for f in bp1::faces(&result, None)? {
        match mark(&result, f) {
            None | Some(FOOT | SIDE) => return Ok(Some(FlatPast::RunsOver)),
            Some(CAP) => caps.push(f),
            Some(v) => {
                if let Some(seen) = usize::try_from(v - BODY).ok().and_then(|i| left.get_mut(i)) {
                    *seen = true;
                }
            }
        }
    }
    if caps.is_empty() {
        return Ok(Some(FlatPast::NothingLeft { largest: None }));
    }
    if adds {
        let gone = m
            .faces
            .iter()
            .zip(&left)
            .any(|(f, seen)| !seen && !m.picked.contains(f) && !m.beside.contains(f));
        if gone {
            return Ok(Some(FlatPast::RunsOver));
        }
        for &f in &caps {
            for e in face4::edges(&result, f, None, false, None)? {
                for g in edge::faces(&result, e, None)? {
                    if mark(&result, g).is_some_and(|v| m.other(v)) {
                        return Ok(Some(FlatPast::RunsOver));
                    }
                }
            }
        }
        let after = meetings(&result, &m, &|f| mark(&result, f).filter(|&v| v >= BODY))?;
        if after.iter().any(|pair| !before.contains(pair)) {
            return Ok(Some(FlatPast::RunsOver));
        }
    }
    carry_edges(k, b, &m, &mut result)?;
    clear_marks(&mut result)?;
    let editing = b.editing_enabled();
    b.set_editing_enabled(true);
    let moved = move_faces(k, b, &mut result);
    b.set_editing_enabled(editing);
    moved?;
    b.refresh_cached_topology();
    // a closed cavity copied in is a region of its own, made material: its void flag is read
    // from the faces again, as the general move reads it (#18570)
    p5::set_alternating_void_flags(b)?;
    refuse_unsound(k, b, &mut input)?;
    Ok(Some(FlatPast::Moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box far along a cylinder's axis is told by its distance from that axis: the corner
    /// (2, 2) lies 2.83 from it however far up, outside a radius of 1. The difference of the
    /// squares of the distances there is lost to rounding. A box that is no number is not told.
    #[test]
    fn a_box_far_along_an_axis_is_told_by_its_distance_from_it() {
        let round = Bound::Round {
            at: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 1.0,
        };
        for far in [0.0, 1e3, 1e6, 1e9] {
            for (from, to, want) in [(2.0, 2.1, Some(false)), (0.1, 0.2, Some(true))] {
                let extent =
                    Extent3d::from_points(Point3::new(from, from, far), Point3::new(to, to, far));
                assert_eq!(round.side_of(&extent, 1e-6), want, "{from} at {far}");
            }
        }
        let none = Extent3d::from_point(Point3::new(f64::NAN, 0.0, 0.0));
        assert_eq!(round.side_of(&none, 1e-6), None);
    }

    /// (review of #33705) An edge along the move is seen end on, as its one point: a point seen
    /// on it is on it, one beside it is not. An edge across the move is seen as its line.
    #[test]
    fn an_edge_along_the_move_is_seen_as_its_point() {
        let n = Vec3::new(0.0, 0.0, 1.0);
        let up = [Point3::new(1.0, 2.0, 0.0), Point3::new(1.0, 2.0, 5.0)];
        assert!(seen_on(n, 1e-6, Point3::new(1.0, 2.0, 9.0), up));
        assert!(!seen_on(n, 1e-6, Point3::new(1.1, 2.0, 0.0), up));
        let across = [Point3::new(0.0, 0.0, 0.0), Point3::new(4.0, 0.0, 3.0)];
        assert!(seen_on(n, 1e-6, Point3::new(2.0, 0.0, -7.0), across));
        assert!(!seen_on(n, 1e-6, Point3::new(5.0, 0.0, 0.0), across));
    }
}

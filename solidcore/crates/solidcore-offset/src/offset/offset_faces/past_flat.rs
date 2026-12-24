//! (not in the fork, solidcraft#38156) A plane moved past the place where it leaves a flat side.
//!
//! **The event.** A moved plane M, a flat side F that stays, and a cone (or a cylinder) G meet
//! at both ends of the edge between M and F: the top of a cone with a flat down its side. As M
//! moves, that edge is a chord of G on F's plane. Where G narrows, or F leans out, the chord
//! shortens, closes to a point on G and is gone: the new place of M, F and G no longer have a
//! common point. F then ends below M in the tip of its curve on G, and M's outline runs on
//! along G past it. The local operation keeps one edge for each edge of the body, so it finds
//! no end for the three edges at each corner and walls the gap off with flat faces, which are
//! no part of the body.
//!
//! **How it is decided.** From the definitions alone. M moved by `s` meets F's plane in the line
//! `p + s w + x u`; in G's equation this is a quadratic in `x` whose discriminant is a quadratic
//! in `s`, positive at 0 (the edge's two ends). Its first zero in the move's direction is how
//! far M can go and still reach F ([`leaves_at`]). Only a move that carries F on past its edge
//! is taken here (outward beside a convex edge, inward beside a concave one); the other way F
//! is only trimmed, and the local operation does that.
//!
//! **The same at a corner** (solidcraft#38686). Where such an edge ends on another flat side, or on
//! a hole, instead of on G, that corner of M runs along the two sides' common line, or curve, and
//! can leave G before the edge closes: from there G lies between the two sides, on an edge M
//! did not have ([`corner_leaves`]). For two flats the corner's path is straight and G's
//! equation along it a quadratic in `s`; for a flat and a hole it is followed in steps, to where
//! it leaves G or a leaning flat leaves the hole, whichever is first. It
//! counts only for a G that is cut off at its ends, not one that runs smoothly into the flats
//! beside it (a block's rounded corner), which goes no further round. An inward corner, of a notch
//! or a slot, counts the same: from there the notch no longer reaches M.
//!
//! **Where a flat ends between two others.** Both ends of M's edge on a flat are then such corners,
//! on two more flats, and each runs along its own line: where a flat leans out, they can meet
//! before either leaves G ([`edge_closes`]). From there the two other flats meet on M, and the flat
//! between them ends below it in the point the three have in common.
//!
//! **What is built.** The part of space M sweeps: the cone between M's two places, cut by the
//! planes of all M's flat sides (a notch's together, as one block), less the round holes through M
//! and the pins on it that go on past its new place with their wall whole. It closes over a pin all
//! of which ends before that, and any other pin refuses the move ([`Stand`]). It is joined to the
//! body where
//! M moves out and cut from it where M moves in, and the joins it leaves on the sides are taken
//! out. M must be covered by the piece's own end exactly: a piece of either left over means
//! that M is not the plain outline this construction reads, and refuses the move, naming the
//! distance above. So does a plane that leans against the cone's axis, a side on another
//! surface, or a move past the cone's tip.
//!
//! No recursion.

use super::{
    face_across, face_edges, keep, put, FollowedBlendMark, OffsetFacesExecutive,
    OffsetFacesRefusal, MARK_FAR, MARK_NEAR, MARK_PIECE, TANGENCY_TOL_DEG,
};
use crate::blend::feature_executive::remove_patch_rims;
use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use crate::error::{EntityRef, Result};
use crate::geom::attribute::Attribute;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::offset::offset_executive::consumed;
use crate::primitive::api_primitives::{create_box_on, create_cone_on, create_cylinder_on};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::recognise::analytic_of;
use crate::topology::brep::p5::remove_topological_joins_between_curves;
use crate::topology::brep::seam_turn::control_points;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use std::collections::HashSet;

/// Below this, `|u|^2` of a unit direction in a cone's equation counts as zero: the line runs
/// along the cone's side, and does not cross it in a chord.
const ALONG: f64 = 1e-9;

/// A cone, or a cylinder where `tan` is 0: a point of its axis, its unit axis, its radius at
/// that point, how fast the radius grows along the axis, and its seam's direction.
#[derive(Clone, Copy)]
struct Round {
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    tan: f64,
    seam: Vec3,
}

impl Round {
    /// The radius at the height of `x` along the axis; negative past the tip.
    fn radius_at(&self, x: Vec3) -> f64 {
        self.radius + self.tan * (x - self.origin).dot(self.axis)
    }

    /// How far `x` is from the surface.
    fn distance(&self, x: Vec3) -> f64 {
        Implicit::Cone {
            origin: self.origin,
            axis: self.axis,
            radius: self.radius,
            tan_angle: self.tan,
        }
        .distance(x)
    }

    /// The quadratic form of the equation `|X|^2 - (X . a)^2 - (r + t X . a)^2` on two
    /// directions.
    fn form(&self, u: Vec3, v: Vec3) -> f64 {
        u.dot(v) - (1.0 + self.tan * self.tan) * u.dot(self.axis) * v.dot(self.axis)
    }

    /// Half the derivative of that equation at the point `p` along `u`.
    fn slope(&self, p: Vec3, u: Vec3) -> f64 {
        self.form(p - self.origin, u) - self.radius * self.tan * u.dot(self.axis)
    }

    /// The equation's value at the point `p`: negative inside the surface.
    fn value(&self, p: Vec3) -> f64 {
        let x = p - self.origin;
        let r = self.radius_at(p);
        let h = x.dot(self.axis);
        x.dot(x) - h * h - r * r
    }
}

/// The cone or cylinder face `f` lies on exactly, or `None`.
fn round_of(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Round>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let Some(found) = analytic_of(k, surface, tol)? else {
        return Ok(None);
    };
    let Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    } = found.implicit
    else {
        return Ok(None);
    };
    if !found.exact {
        return Ok(None);
    }
    let seam = match found.support {
        Some(
            AnalyticSupport::Cylinder { placement, .. } | AnalyticSupport::Cone { placement, .. },
        ) => placement.x_axis(),
        _ => across(axis),
    };
    Ok(Some(Round {
        origin,
        axis,
        radius,
        tan: tan_angle,
        seam,
    }))
}

/// A unit vector square to the unit vector `z`.
fn across(z: Vec3) -> Vec3 {
    let x = if z.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    (x - z * z.dot(x)).unitize_or_z()
}

/// A right-handed frame at `origin` with its z axis along the unit vector `z` and its x axis
/// along the part of `x` square to it.
fn frame(origin: Vec3, z: Vec3, x: Vec3) -> Result<Axis2Placement> {
    let x = (x - z * z.dot(x)).unitize()?;
    let mut frame = Axis2Placement::default();
    frame.set_canonical(origin, x, z.cross(x))?;
    Ok(frame)
}

/// How far the plane `m`, moved along its normal in the direction of the sign of `distance`,
/// can go before its line on the plane `flat` leaves `round`: the first zero of the line's
/// discriminant in the round's equation. `at` is a point of the line with `m` unmoved, inside
/// the round. `None` where the line stays, or is no chord of the round.
fn leaves_at(
    round: &Round,
    m: consumed::Plane,
    flat: consumed::Plane,
    at: Vec3,
    distance: f64,
) -> Option<f64> {
    let u = m.normal.cross(flat.normal).unitize().ok()?;
    // along the flat, square to the line, one unit of `m`'s own way
    let lean = m.normal.dot(flat.normal);
    let w = (m.normal - flat.normal * lean) * (1.0 / (1.0 - lean * lean));
    let a = round.form(u, u);
    // (the chord's middle inside the round and `a` above 0: the line leaves it both ways)
    let inside = round.value(at) < 0.0;
    if a.is_nan() || a <= ALONG || !inside {
        return None;
    }
    let (b0, b1) = (round.slope(at, u), round.form(u, w));
    // the discriminant g + 2 h s + e s^2
    let g = b0 * b0 - a * round.value(at);
    let h = b0 * b1 - a * round.slope(at, w);
    let e = b1 * b1 - a * round.form(w, w);
    let under = h * h - e * g;
    if under.is_nan() || under < 0.0 {
        return None;
    }
    first_zero(g, h, e, under, distance)
}

/// The zero of `g + 2 h s + e s^2` nearest to 0 with the sign of `distance`, `under` being
/// `h^2 - e g`, not negative.
fn first_zero(g: f64, h: f64, e: f64, under: f64, distance: f64) -> Option<f64> {
    // (the root of larger size first, so neither is lost to cancellation)
    let q = -(h + under.sqrt().copysign(h));
    [g / q, q / e]
        .into_iter()
        .filter(|s| s.is_finite() && s * distance > 0.0)
        .min_by(|x, y| x.abs().total_cmp(&y.abs()))
}

/// The way the corner of the plane `m` between two flat sides goes for each unit `m` moves: along
/// both flats. `None` where their common line runs along `m`.
fn corner_way(m: consumed::Plane, flat: consumed::Plane, second: consumed::Plane) -> Option<Vec3> {
    let line = flat.normal.cross(second.normal);
    let rise = line.dot(m.normal);
    (rise.abs() > ALONG).then(|| line * (1.0 / rise))
}

/// How far the plane `m`, moved as in [`leaves_at`], can go before its edge on the flat side
/// `flat`, from `from` to `to`, closes between the flat sides `before` and `after` across its ends.
/// `None` where it does not.
fn edge_closes(
    m: consumed::Plane,
    flat: consumed::Plane,
    [before, after]: [consumed::Plane; 2],
    [from, to]: [Vec3; 2],
    distance: f64,
) -> Option<f64> {
    let edge = to - from;
    let closing = corner_way(m, flat, before)? - corner_way(m, flat, after)?;
    let after = edge.dot(edge) / closing.dot(edge);
    (after.is_finite() && after * distance > 0.0).then_some(after)
}

/// How many steps the corner between a flat side and a hole is followed in.
const CORNER_STEPS: u32 = 64;

/// How far the plane `m`, moved as in [`leaves_at`], can go before its corner `at` between the
/// flat side `flat` and `other` leaves `round`, which it is inside of, or before `flat` leaves
/// the hole `other` and the corner is gone. `None` where neither happens.
fn corner_leaves(
    round: &Round,
    m: consumed::Plane,
    flat: consumed::Plane,
    other: &Beside,
    at: Vec3,
    distance: f64,
) -> Option<f64> {
    match other {
        Beside::Flat(second) => {
            let way = corner_way(m, flat, *second)?;
            let (g, h, e) = (round.value(at), round.slope(at, way), round.form(way, way));
            let under = h * h - e * g;
            if under.is_nan() || under < 0.0 {
                return None;
            }
            first_zero(g, h, e, under, distance)
        }
        Beside::Round(hole) => {
            let u = m.normal.cross(flat.normal).unitize().ok()?;
            let lean = m.normal.dot(flat.normal);
            let w = (m.normal - flat.normal * lean) * (1.0 / (1.0 - lean * lean));
            let a = hole.form(u, u);
            let start = hole.slope(at, u);
            if a.is_nan() || a <= ALONG || start == 0.0 {
                return None;
            }
            // whether the corner, on the same end of the hole's chord, is still in the round
            // (not a number where the flat has left the hole)
            let inside = |s: f64| {
                let p = at + w * s;
                let b = hole.slope(p, u);
                let under = b * b - a * hole.value(p);
                let x = (under.sqrt().copysign(start) - b) / a;
                round.value(p + u * x) <= 0.0
            };
            let step = distance / f64::from(CORNER_STEPS);
            let first = (1..=CORNER_STEPS)
                .map(|i| step * f64::from(i))
                .find(|&s| !inside(s))?;
            let (mut within, mut past) = (first - step, first);
            for _ in 0..60 {
                let middle = 0.5 * (within + past);
                if inside(middle) {
                    within = middle;
                } else {
                    past = middle;
                }
            }
            Some(past)
        }
        Beside::Other => None,
    }
}

/// The ends and the middle of edge `e`, with how far they may be from the edge's own faces.
fn points(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<([Vec3; 3], f64)>> {
    let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(b, e)? else {
        return Ok(None);
    };
    let middle = curve.evaluate_point(k, edge::interval(b, e)?.evaluate(0.5))?;
    let slack = vertex::tolerance(b, s)?
        .max(vertex::tolerance(b, t)?)
        .max(edge::tolerance(b, e)?);
    Ok(Some((
        [vertex::point(b, s)?, middle, vertex::point(b, t)?],
        slack,
    )))
}

/// The block past the plane `flat` on its side `out`, over all of a piece that lies within `reach`
/// of `middle`; `None` where the plane passes the piece by.
fn block_beyond(
    k: &mut Kernel,
    out: Vec3,
    flat: consumed::Plane,
    middle: Vec3,
    reach: f64,
) -> Result<Option<Brep>> {
    let away = (flat.origin - middle).dot(out);
    if away >= reach {
        return Ok(None);
    }
    let z = frame(middle + out * away, out, across(out))?;
    let corner = z.origin() - (z.x_axis() + z.y_axis()) * (2.0 * reach);
    let z = frame(corner, out, z.x_axis())?;
    create_box_on(k, &z, 4.0 * reach, 4.0 * reach, 4.0 * reach).map(Some)
}

/// The side of the plane `flat` all of `outline` lies on: -1 behind it, 1 in front of it, or
/// `None` where it lies on both sides or on the plane alone.
fn side_of(outline: &[Vec3], flat: consumed::Plane, slack: f64) -> Option<f64> {
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for x in outline {
        let h = (*x - flat.origin).dot(flat.normal);
        low = low.min(h);
        high = high.max(h);
    }
    if low < -slack && high <= slack {
        Some(-1.0)
    } else if high > slack && low >= -slack {
        Some(1.0)
    } else {
        None
    }
}

/// What lies across one edge of the moved plane.
enum Beside {
    Flat(consumed::Plane),
    Round(Round),
    Other,
}

/// One edge of the moved plane: its two vertices, its points, and what lies across it.
struct Rim {
    ends: [Option<VertexId>; 2],
    points: [Vec3; 3],
    beside: Beside,
    /// The face across, and whether it stays.
    across: FaceId,
    stays: bool,
}

/// What a round wall across an edge of the moved plane does on the plane's way outward.
enum Stand {
    /// It has no edge on the way: a hole from the plane inward, or a pin that goes on past the
    /// plane's new place.
    Past,
    /// All that stands on the edge ends before the plane's new place.
    Short,
    /// Anything else: a tube with a cross hole, or a pin with a step or a slot, on the way.
    Cut,
}

/// The heights over `plane` between which edge `e` lies, from its control points (their hull holds
/// the curve); all heights where it has none.
fn edge_heights(k: &Kernel, b: &Brep, e: EdgeId, plane: consumed::Plane) -> Result<[f64; 2]> {
    let over = |x: Vec3| (x - plane.origin).dot(plane.normal);
    let points = if edge::curve(b, e)?.is_some() {
        control_points(k, b, e)?.unwrap_or_default()
    } else {
        // (a pole)
        let (s, t) = edge::start_end_vertices(b, e)?;
        let ends = [s, t].into_iter().flatten();
        ends.map(|v| vertex::point(b, v)).collect::<Result<_>>()?
    };
    if points.is_empty() {
        return Ok([f64::NEG_INFINITY, f64::INFINITY]);
    }
    Ok(points
        .into_iter()
        .map(over)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], h| {
            [low.min(h), high.max(h)]
        }))
}

/// A height over `plane` that face `f` does not pass inside its edges: none (-infinity) for a
/// plane, cylinder or cone, which a line of the surface runs through at every point to the face's
/// edges; the whole surface's for a sphere or torus; infinity for any other surface.
fn bulge(k: &Kernel, b: &Brep, f: FaceId, plane: consumed::Plane, tol: f64) -> Result<f64> {
    if consumed::plane(b, f)?.is_some() || round_of(k, b, f, tol)?.is_some() {
        return Ok(f64::NEG_INFINITY);
    }
    let over = |x: Vec3| (x - plane.origin).dot(plane.normal);
    Ok(
        match b.face(f)?.surface.as_ref().and_then(AnalyticSupport::of) {
            Some(AnalyticSupport::Sphere { placement, radius }) => {
                over(placement.origin()) + radius.abs()
            }
            Some(AnalyticSupport::Torus {
                placement,
                major_radius,
                minor_radius,
            }) => {
                over(placement.origin())
                    + major_radius.abs() * placement.z_axis().cross(plane.normal).length()
                    + minor_radius.abs()
            }
            _ => f64::INFINITY,
        },
    )
}

/// A corner of the moved plane between the flat side `flat` and `other`.
struct Corner<'a> {
    flat: consumed::Plane,
    other: &'a Beside,
    at: Vec3,
    /// The other end of the plane's edge on `flat`, and of the one on `other`.
    far: Vec3,
    next_far: Vec3,
}

impl Corner<'_> {
    /// Whether it is an inward corner of two flat sides, a notch's, that a move in the direction
    /// of the sign of `distance` carries on: each edge runs off on the empty side of the other.
    fn is_notch(&self, distance: f64, slack: f64) -> bool {
        let Beside::Flat(second) = self.other else {
            return false;
        };
        let beyond = |flat: consumed::Plane, x: Vec3| {
            (x - flat.origin).dot(flat.normal) * 1.0_f64.copysign(distance) > slack
        };
        beyond(self.flat, self.next_far) && beyond(*second, self.far)
    }
}

/// Where the moved plane's outline changes on its way ([`Outline::leaves`]).
struct Leaves {
    /// How far the plane can go before that.
    after: f64,
    /// The round beside it that the piece it sweeps is made of.
    round: Round,
    /// Whether it is a corner that leaves it, or a flat side that leaves a hole.
    corner: bool,
}

/// The moved plane's outline, as read from the body.
struct Outline {
    plane: consumed::Plane,
    rims: Vec<Rim>,
    slack: f64,
}

impl Outline {
    /// The outline of the plane face `f`; `None` for a face on another surface, or with an
    /// edge that is not between two faces.
    fn of(k: &Kernel, b: &Brep, f: FaceId, moved: &[FaceId], tol: f64) -> Result<Option<Self>> {
        let Some(plane) = consumed::plane(b, f)? else {
            return Ok(None);
        };
        let mut rims = Vec::new();
        let mut slack = tol;
        for e in face_edges(b, f)? {
            let Some(g) = face_across(b, e, f)? else {
                return Ok(None);
            };
            let Some((at, loose)) = points(k, b, e)? else {
                return Ok(None);
            };
            slack = slack.max(loose);
            let beside = if let Some(flat) = consumed::plane(b, g)? {
                Beside::Flat(flat)
            } else if let Some(round) = round_of(k, b, g, tol)? {
                Beside::Round(round)
            } else {
                Beside::Other
            };
            let (s, t) = edge::start_end_vertices(b, e)?;
            rims.push(Rim {
                ends: [s, t],
                points: at,
                beside,
                across: g,
                stays: !moved.contains(&g),
            });
        }
        Ok(Some(Self { plane, rims, slack }))
    }

    /// What the cylinder `wall` of face `across` does as the plane, face `moved` of `b`, moves out
    /// by `height`.
    fn stand(
        &self,
        k: &Kernel,
        b: &Brep,
        moved: FaceId,
        across: FaceId,
        wall: &Round,
        height: f64,
    ) -> Result<Stand> {
        let same = |r: &Round| {
            let d = r.origin - wall.origin;
            let off = (d - wall.axis * d.dot(wall.axis)).length();
            let lean = r.axis.cross(wall.axis).length() * (d.length() + height);
            r.tan == 0.0 && off.max(lean).max((r.radius - wall.radius).abs()) <= self.slack
        };
        // the wall's own edges, all faces of the cylinder that meet being one wall
        let (mut faces, mut next, mut whole) = (vec![across], 0, true);
        while let Some(&f) = faces.get(next) {
            next += 1;
            for e in face_edges(b, f)? {
                // (`None`: a seam)
                let Some(g) = face_across(b, e, f)? else {
                    continue;
                };
                if faces.contains(&g) {
                    continue;
                }
                if g != moved && round_of(k, b, g, self.slack)?.is_some_and(|r| same(&r)) {
                    faces.push(g);
                    continue;
                }
                let [low, high] = edge_heights(k, b, e, self.plane)?;
                whole = whole && (high <= self.slack || low >= height - self.slack);
            }
        }
        if whole {
            return Ok(Stand::Past);
        }
        // all that is reached from the wall without crossing the moved plane
        let mut seen: HashSet<FaceId> = faces.iter().copied().collect();
        while let Some(f) = faces.pop() {
            if bulge(k, b, f, self.plane, self.slack)? >= height - self.slack {
                return Ok(Stand::Cut);
            }
            for e in face_edges(b, f)? {
                if edge_heights(k, b, e, self.plane)?[1] >= height - self.slack {
                    return Ok(Stand::Cut);
                }
                if let Some(g) = face_across(b, e, f)? {
                    if g != moved && seen.insert(g) {
                        faces.push(g);
                    }
                }
            }
        }
        Ok(Stand::Short)
    }

    fn all_points(&self) -> Vec<Vec3> {
        self.rims.iter().flat_map(|r| r.points).collect()
    }

    /// The side of the plane `flat` all of the outline lies on ([`side_of`]), its arcs by the
    /// points of them farthest to either side: the ends and the middle of a whole circle are two
    /// points across from each other, and a slot's two long sides can pass both by.
    fn side(&self, flat: consumed::Plane) -> Option<f64> {
        let normal = self.plane.normal;
        let mut outline = self.all_points();
        let out = (flat.normal - normal * flat.normal.dot(normal)).unitize_or_z();
        for rim in &self.rims {
            let Beside::Round(round) = rim.beside else {
                continue;
            };
            // (a circle: the round stands square on the plane)
            let slope = round.axis.dot(normal);
            if round.axis.cross(normal).length() > ALONG {
                continue;
            }
            let centre = round.origin
                + round.axis * ((self.plane.origin - round.origin).dot(normal) / slope);
            let [from, middle, _] = rim.points;
            let (start, half) = (from - centre, middle - centre);
            for farthest in [out * start.length(), out * -start.length()] {
                // on the arc: no farther round from its middle than its ends are
                if rim.ends[0] == rim.ends[1] || farthest.dot(half) >= start.dot(half) {
                    outline.push(centre + farthest);
                }
            }
        }
        side_of(&outline, flat, self.slack)
    }

    /// The round across another edge at the vertex `v`, that stays.
    fn round_at(&self, v: Option<VertexId>) -> Option<Round> {
        v?;
        self.rims.iter().find_map(|r| match r.beside {
            Beside::Round(round) if r.stays && r.ends.contains(&v) => Some(round),
            _ => None,
        })
    }

    /// The nearest place short of `distance` where the plane leaves a flat side it carries on,
    /// or a corner of it on such a side leaves the round beside it.
    fn leaves(&self, distance: f64) -> Option<Leaves> {
        let mut first: Option<Leaves> = None;
        let mut nearer = |after: f64, round: Round, corner: bool| {
            if after.abs() < distance.abs()
                && first.as_ref().is_none_or(|x| after.abs() < x.after.abs())
            {
                first = Some(Leaves {
                    after,
                    round,
                    corner,
                });
            }
        };
        // (the flat carried on past the edge, not trimmed)
        let carried =
            |flat: consumed::Plane| self.side(flat).is_some_and(|side| side * distance < 0.0);
        for rim in &self.rims {
            let Beside::Flat(flat) = rim.beside else {
                continue;
            };
            let [s, t] = rim.ends;
            if !rim.stays || s == t {
                continue;
            }
            let (Some(round), Some(_)) = (self.round_at(s), self.round_at(t)) else {
                continue;
            };
            let [from, _, to] = rim.points;
            // (both ends on the one round: a cone in two faces is one cone)
            if round.distance(from).max(round.distance(to)) > self.slack {
                continue;
            }
            if !carried(flat) {
                continue;
            }
            let middle = from + (to - from) * 0.5;
            let Some(s) = leaves_at(&round, self.plane, flat, middle, distance) else {
                continue;
            };
            nearer(s, round, false);
        }
        for round in self.rounds_round_it() {
            for corner in self.corners() {
                let (flat, other, at) = (corner.flat, corner.other, corner.at);
                let both = match other {
                    Beside::Flat(second) => {
                        (carried(flat) && carried(*second)) || corner.is_notch(distance, self.slack)
                    }
                    _ => carried(flat),
                };
                if !both || round.value(at) >= 0.0 || round.distance(at) <= self.slack {
                    continue;
                }
                if let Some(s) = corner_leaves(&round, self.plane, flat, other, at, distance) {
                    nearer(s, round, true);
                }
            }
            for (i, rim) in self.rims.iter().enumerate() {
                let (Beside::Flat(flat), [Some(s), Some(t)]) = (&rim.beside, rim.ends) else {
                    continue;
                };
                let (Some(before), Some(after)) = (self.flat_at(i, s), self.flat_at(i, t)) else {
                    continue;
                };
                if s == t || !rim.stays || ![*flat, before, after].into_iter().all(carried) {
                    continue;
                }
                let [from, _, to] = rim.points;
                let ends = [from, to];
                if let Some(s) = edge_closes(self.plane, *flat, [before, after], ends, distance) {
                    nearer(s, round, true);
                }
            }
        }
        first
    }

    /// The flat side across another edge than the `i`-th at the vertex `v`, that stays.
    fn flat_at(&self, i: usize, v: VertexId) -> Option<consumed::Plane> {
        let mut others = self.rims.iter().enumerate();
        others.find_map(|(j, r)| match r.beside {
            Beside::Flat(flat) if j != i && r.stays && r.ends.contains(&Some(v)) => Some(flat),
            _ => None,
        })
    }

    /// The corners between a flat side and another side, flat or round, that stay.
    fn corners(&self) -> impl Iterator<Item = Corner<'_>> {
        self.rims.iter().enumerate().flat_map(move |(i, rim)| {
            let [from, _, to] = rim.points;
            let ends = [(rim.ends[0], from, to), (rim.ends[1], to, from)];
            ends.into_iter().flat_map(move |(v, at, far)| {
                self.rims.iter().enumerate().filter_map(move |(j, next)| {
                    let Beside::Flat(flat) = rim.beside else {
                        return None;
                    };
                    let meet = i != j && v.is_some() && next.ends.contains(&v);
                    let ([near, _, end], [starts, _]) = (next.points, next.ends);
                    let next_far = if starts == v { end } else { near };
                    (meet && rim.stays && next.stays).then_some(Corner {
                        flat,
                        other: &next.beside,
                        at,
                        far,
                        next_far,
                    })
                })
            })
        })
    }

    /// The rounds beside the plane that stay, hold all of its outline, and meet the flats
    /// beside them at an angle.
    fn rounds_round_it(&self) -> Vec<Round> {
        let outline = self.all_points();
        let normal = self.plane.normal;
        let mut found = Vec::new();
        for rim in &self.rims {
            let Beside::Round(round) = rim.beside else {
                continue;
            };
            let within = |x: &Vec3| round.value(*x) <= 0.0 || round.distance(*x) <= self.slack;
            // whether the flat across a corner runs on from the round's own direction there
            let smooth = |corner: Corner<'_>| {
                let here = matches!(corner.other, Beside::Round(_))
                    && round.distance(corner.at) <= self.slack;
                let out = corner.at - round.origin;
                let out = out - round.axis * out.dot(round.axis);
                let (a, b) = (normal.cross(out), normal.cross(corner.flat.normal));
                let limit = det::sin(TANGENCY_TOL_DEG.to_radians());
                here && a.cross(b).length() <= limit * a.length() * b.length()
            };
            if rim.stays && outline.iter().all(within) && !self.corners().any(smooth) {
                found.push(round);
            }
        }
        found
    }

    /// The flat sides that have the outline on both sides of them, those that run on from one
    /// another together: each a notch, a slot or a hole with flat walls. No two of one lie on one
    /// plane.
    fn notches(&self) -> Vec<Vec<consumed::Plane>> {
        let mut left: Vec<(consumed::Plane, &Rim)> = self
            .rims
            .iter()
            .filter_map(|rim| match rim.beside {
                Beside::Flat(flat) if self.side(flat).is_none() => Some((flat, rim)),
                _ => None,
            })
            .collect();
        let mut found = Vec::new();
        while let Some(first) = left.pop() {
            let mut chain = vec![first];
            let mut at = 0;
            while let Some(&(_, rim)) = chain.get(at) {
                let meets = |other: &Rim| {
                    let mut ends = other.ends.iter().flatten();
                    ends.any(|v| rim.ends.contains(&Some(*v)))
                };
                let (next, rest) = left.into_iter().partition(|(_, other)| meets(other));
                chain.extend::<Vec<_>>(next);
                left = rest;
                at += 1;
            }
            let mut flats: Vec<consumed::Plane> = Vec::new();
            for (flat, rim) in chain {
                let on = |p: &consumed::Plane| {
                    let off = |x: &Vec3| (*x - p.origin).dot(p.normal).abs();
                    rim.points.iter().all(|x| off(x) <= self.slack)
                        && p.normal.cross(flat.normal).length() <= ALONG
                };
                if !flats.iter().any(on) {
                    flats.push(flat);
                }
            }
            found.push(flats);
        }
        found
    }

    /// The piece of space the plane sweeps as it moves by `distance`, inside `round`, its ends
    /// and sides marked; the end at the new place carries `kept` and `codes`, the moved face's
    /// own. `None` for an outline that is more than the round, flat sides and round holes.
    #[allow(clippy::too_many_arguments)]
    fn swept(
        &self,
        k: &mut Kernel,
        b: &Brep,
        moved: FaceId,
        round: &Round,
        distance: f64,
        kept: &[Attribute],
        codes: &[i64],
    ) -> Result<Option<Brep>> {
        let normal = self.plane.normal;
        let height = distance.abs();
        let along = normal * 1.0_f64.copysign(distance);
        let square = |r: &Round, size: f64| r.axis.cross(normal).length() * size <= self.slack;
        // where an axis crosses the plane
        let foot = |r: &Round| {
            r.origin + r.axis * ((self.plane.origin - r.origin).dot(normal) / r.axis.dot(normal))
        };
        let centre = foot(round);
        let (near, far) = (
            round.radius_at(centre),
            round.radius_at(centre + along * height),
        );
        let reach = near.max(far) + height;
        if !square(round, reach) || near.min(far) <= self.slack {
            return Ok(None);
        }
        let base = frame(centre, along, round.seam)?;
        let mut piece = if round.tan == 0.0 {
            create_cylinder_on(k, &base, near, height)?
        } else {
            create_cone_on(k, &base, near, far, height)?
        };
        for f in crate::topology::brep::p1::faces(&piece, None)? {
            let Some(end) = consumed::plane(&piece, f)? else {
                continue;
            };
            let face = Some(EntityRef::Face(f));
            if (end.origin - centre).dot(along) < height * 0.5 {
                FollowedBlendMark::add(&mut piece, face, MARK_NEAR)?;
            } else {
                put(&mut piece, kept, face)?;
                for &code in codes {
                    FollowedBlendMark::add(&mut piece, face, code)?;
                }
                FollowedBlendMark::add(&mut piece, face, MARK_FAR)?;
            }
        }

        let middle = centre + along * (height * 0.5);
        let mut cut: Vec<consumed::Plane> = Vec::new();
        let mut drilled: Vec<Round> = Vec::new();
        for rim in &self.rims {
            let tool = match rim.beside {
                Beside::Other => return Ok(None),
                Beside::Flat(flat) => {
                    let Some(side) = self.side(flat) else {
                        // (a notch's: cut below, with the others of the notch)
                        continue;
                    };
                    let off = |p: &consumed::Plane| {
                        p.normal.cross(flat.normal).length() * reach
                            + (flat.origin - p.origin).dot(p.normal).abs()
                    };
                    if cut.iter().any(|p| off(p) <= self.slack) {
                        continue;
                    }
                    cut.push(flat);
                    let Some(block) = block_beyond(k, flat.normal * -side, flat, middle, reach)?
                    else {
                        continue;
                    };
                    block
                }
                Beside::Round(other) => {
                    if rim.points.iter().all(|&x| round.distance(x) <= self.slack) {
                        continue;
                    }
                    // a round hole through the plane; one that ends within an inward move
                    // would need its floor passed too
                    if distance < 0.0 || other.tan != 0.0 || !square(&other, reach) {
                        return Ok(None);
                    }
                    match self.stand(k, b, moved, rim.across, &other, height)? {
                        Stand::Past => {}
                        // the piece closes over it, where a hole drilled for it would be left
                        // open above it
                        Stand::Short => continue,
                        Stand::Cut => return Ok(None),
                    }
                    let at = foot(&other);
                    let same = |d: &Round| {
                        (foot(d) - at).length().max((d.radius - other.radius).abs()) <= self.slack
                    };
                    if drilled.iter().any(same) {
                        continue;
                    }
                    drilled.push(other);
                    let z = frame(at - along * height, along, other.seam)?;
                    create_cylinder_on(k, &z, other.radius, 3.0 * height)?
                }
            };
            piece = boolean_difference(k, piece, tool)?;
        }
        for notch in self.notches() {
            // what lies past every one of its flats
            let mut tool: Option<Brep> = None;
            let mut empty = false;
            for flat in notch {
                let out = flat.normal * 1.0_f64.copysign(distance);
                let Some(block) = block_beyond(k, out, flat, middle, reach)? else {
                    empty = true;
                    break;
                };
                tool = Some(match tool {
                    Some(tool) => boolean_intersection(k, tool, block)?,
                    None => block,
                });
            }
            if let (Some(tool), false) = (tool, empty) {
                piece = boolean_difference(k, piece, tool)?;
            }
        }
        for f in crate::topology::brep::p1::faces(&piece, None)? {
            let face = Some(EntityRef::Face(f));
            if !FollowedBlendMark::has(&piece, face, MARK_NEAR)
                && !FollowedBlendMark::has(&piece, face, MARK_FAR)
            {
                FollowedBlendMark::add(&mut piece, face, MARK_PIECE)?;
            }
        }
        piece.refresh_cached_topology();
        Ok(Some(piece))
    }
}

impl OffsetFacesExecutive {
    /// (not in the fork, solidcraft#38156) The move by `distance` of the one plane `moved`
    /// past the place where it leaves a flat side, or a corner of it a round one: the piece of
    /// space it sweeps joined to the body, or cut from it. False, and `b` as it was, for a move
    /// that is not one.
    ///
    /// # Errors
    ///
    /// `SM_ERR` with [`OffsetFacesRefusal::Unsupported`], naming how far the face can move,
    /// where there is such a place and the piece cannot be made or does not fit, or
    /// other faces move too; those of the topology queries.
    pub(super) fn move_past_flat(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        moved: &[FaceId],
        distance: f64,
        tol: f64,
    ) -> Result<bool> {
        let mut first: Option<(FaceId, Outline, Leaves)> = None;
        for &f in moved {
            let Some(outline) = Outline::of(k, b, f, moved, tol)? else {
                continue;
            };
            if let Some(found) = outline.leaves(distance) {
                if first
                    .as_ref()
                    .is_none_or(|(.., x)| found.after.abs() < x.after.abs())
                {
                    first = Some((f, outline, found));
                }
            }
        }
        let Some((face, outline, leaves)) = first else {
            return Ok(false);
        };
        if !crate::topology::brep::p2::is_manifold_solid(b)? {
            return Ok(false);
        }
        let cause = if moved.len() == 1 {
            match Self::join_swept(k, b, face, &outline, &leaves.round, distance) {
                Ok(true) => return Ok(true),
                Ok(false) => None,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => Some(e),
            }
        } else {
            None
        };
        // (rounded down, so that the distance named is one the face can move)
        let most = (leaves.after.abs() * 1000.0).floor() / 1000.0;
        let what = if leaves.corner {
            "the outline of the face changes"
        } else {
            "the face stops reaching a flat side"
        };
        Err(self.refuse_after(
            OffsetFacesRefusal::Unsupported,
            &format!(
                "{what} after {most} mm, and the part cannot be built past there; move it by less"
            ),
            None,
            cause,
        ))
    }

    /// The piece `face` sweeps as it moves by `distance` ([`Outline::swept`]), joined to `b` or
    /// cut from it, and its sides run into the body's. False where it is not made or does not
    /// fit; `b` is then unspecified.
    fn join_swept(
        k: &mut Kernel,
        b: &mut Brep,
        face: FaceId,
        outline: &Outline,
        round: &Round,
        distance: f64,
    ) -> Result<bool> {
        let id = EntityRef::Face(face);
        let kept = keep(b, id);
        let codes = FollowedBlendMark::on(b, id)
            .map(|(_, m)| m.codes.clone())
            .unwrap_or_default();
        let Some(piece) = outline.swept(k, b, face, round, distance, &kept, &codes)? else {
            return Ok(false);
        };
        FollowedBlendMark::add(b, Some(id), MARK_NEAR)?;
        let body = std::mem::take(b);
        *b = if distance > 0.0 {
            boolean_union(k, body, piece)?
        } else {
            boolean_difference(k, body, piece)?
        };
        b.refresh_cached_topology();

        // the plane's old place covered whole, on both sides, and its new one there
        let (mut sides, mut rest, mut arrived) = (Vec::new(), Vec::new(), false);
        for f in crate::topology::brep::p1::faces(b, None)? {
            let id = Some(EntityRef::Face(f));
            if FollowedBlendMark::has(b, id, MARK_NEAR) {
                return Ok(false);
            }
            if FollowedBlendMark::has(b, id, MARK_FAR) {
                arrived = true;
            } else if FollowedBlendMark::has(b, id, MARK_PIECE) {
                sides.push(f);
            } else {
                rest.push(f);
            }
        }
        if !arrived {
            return Ok(false);
        }
        let mut ends = Vec::new();
        for &f in &sides {
            for e in face_edges(b, f)? {
                if edge::faces(b, e, None)?.iter().any(|g| rest.contains(g)) {
                    let (s, t) = edge::start_end_vertices(b, e)?;
                    ends.extend([s, t].into_iter().flatten());
                }
            }
        }
        ends.sort_unstable();
        ends.dedup();
        remove_patch_rims(k, b, &rest, &sides)?;
        ends.retain(|&v| b.vertex(v).is_ok());
        remove_topological_joins_between_curves(k, b, &ends)?;
        b.refresh_cached_topology();
        crate::topology::brep::p2::is_manifold_solid(b)
    }
}

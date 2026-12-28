//! Which rims of a turned part are one rim moved along the part's axis (not upstream).
//!
//! A shaft with 250 equal grooves has 500 equal rims. Whether a blend of one of them is refused
//! for the rim itself (its ball does not fit, its rail leaves its face, its section breaks into the
//! next groove) is read from the faces its section can reach, so a rim whose surroundings are those
//! of another, moved along the axis, is refused as that one is. [`few_for_all`] picks the rims to
//! ask: one of each kind of surroundings, with the picked rims beside it.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_executive::session::ball_regular::is_rotationally_invariant;
use crate::curve::curve::CurveKind;
use crate::error::Result;
use crate::intersect::topology_solver::p2::face_box_holds_surface;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, face, shell, vertex, Brep, EdgeId, FaceId};

/// What a blend of a rim is asked by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RimAsk {
    /// A round: its ball's radius.
    Ball(f64),
    /// A chamfer: its setbacks, the first along the face the blend is asked along.
    Setbacks([f64; 2]),
}

impl RimAsk {
    /// How far from the rim the section, its rails and its balls' centres can lie, the faces an
    /// angle of cosine `cos` apart: the centre is where the normals at both rails meet, and a rail
    /// is the foot of the centre on its face, so no farther. `None` for faces near tangent or
    /// folded together, and for no size.
    fn reach(self, cos: f64) -> Option<f64> {
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        if sin.is_nan() || sin <= 1.0e-3 {
            return None;
        }
        let reach = match self {
            Self::Ball(r) => r / (0.5 * (1.0 - cos)).sqrt(),
            Self::Setbacks([a, b]) => (a * a + b * b - 2.0 * a * b * cos).max(0.0).sqrt() / sin,
        };
        (reach.is_finite() && reach > 0.0).then_some(reach)
    }
}

/// The fewest rims a rim asked must stand for, on average, for the few to be asked first: they are
/// asked besides all of them where they are not refused.
const STANDS_FOR: usize = 4;

/// The axis the faces beside `e`, a circle or an arc of one, all turn about into themselves: a
/// point on it and its unit direction. Along `e` they then meet at one angle. `None` for any other
/// edge.
///
/// # Errors
/// Those of the topology lookups.
pub(crate) fn turned_about(b: &Brep, e: EdgeId) -> Result<Option<(Point3, Vec3)>> {
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(None);
    };
    let CurveKind::Ellipse(circle) = curve.kind() else {
        return Ok(None);
    };
    let circle = circle.canonical();
    let (rx, ry) = (circle.radius_x, circle.radius_y);
    let Ok(axis) = circle.position.z_axis().unitize() else {
        return Ok(None);
    };
    let center = circle.position.origin();
    if (rx - ry).abs() > EFF_ZERO * (1.0 + rx) {
        return Ok(None);
    }
    for f in edge::faces(b, e, None)? {
        let turns = face::p2::surface(b, f)?
            .is_some_and(|surface| is_rotationally_invariant(surface, center, axis));
        if !turns {
            return Ok(None);
        }
    }
    Ok(Some((center, axis)))
}

/// A whole circle about the axis that bounds a face.
#[derive(Clone)]
struct Ring {
    edge: EdgeId,
    /// Its one vertex.
    at: Point3,
    tolerance: f64,
    /// Whether the face's use of it that bounds the void runs forwards about the axis: with the
    /// circle and the face beside it, that says on which side of the face the material lies.
    forward: bool,
    /// The blend asked of it, and whether its first setback is along this face.
    asked: Option<RimAsk>,
    first: bool,
}

/// A face of the part along the axis.
struct Band {
    /// Where along the axis it lies.
    span: [f64; 2],
    corners: Vec<Point3>,
    /// The circles that bound it, where it is a plane square to the axis or a cone or cylinder
    /// about it, bounded by whole circles about the axis alone; its corners and these are then all
    /// there is to it. `None` for any other face.
    rings: Option<Vec<Ring>>,
}

/// The part along its axis.
struct Turned {
    center: Point3,
    axis: Vec3,
    /// Two points nearer than this are one: a thousandth of the part's tolerance.
    same: f64,
    bands: Vec<Band>,
}

/// What of a [`Band`] lies within reach of a rim.
struct Part {
    corners: Vec<Point3>,
    rings: Vec<Ring>,
}

/// An asked rim: how far along the axis it lies, and all that lies within reach of it.
struct Rim {
    along: f64,
    at: Point3,
    /// How far down and up the axis what is read of it can lie.
    reach: [f64; 2],
    /// `None` where some of it is no face turned about the axis: the rim is then like no other.
    near: Option<Vec<Part>>,
}

impl Turned {
    fn along(&self, p: Point3) -> f64 {
        (p - self.center).dot(self.axis)
    }

    fn out(&self, p: Point3) -> Vec3 {
        (p - self.center) - self.axis * self.along(p)
    }

    /// The ring `e` is of the face `f`, `None` where it is no whole circle about the axis with the
    /// void on one side of the face.
    fn ring(
        &self,
        k: &Kernel,
        b: &Brep,
        f: FaceId,
        e: EdgeId,
        asked: &BTreeMap<EdgeId, (RimAsk, Option<FaceId>)>,
    ) -> Result<Option<Ring>> {
        if !edge::is_closed(b, e)? {
            return Ok(None);
        }
        let (Some(curve), Some(v)) = (edge::evaluation_curve(b, e)?, edge::start_vertex(b, e)?)
        else {
            return Ok(None);
        };
        let CurveKind::Ellipse(circle) = curve.kind() else {
            return Ok(None);
        };
        let circle = circle.canonical();
        let (rx, ry) = (circle.radius_x, circle.radius_y);
        let off = circle.position.origin() - self.center;
        let about = (rx - ry).abs() <= EFF_ZERO * (1.0 + rx)
            && off.cross(self.axis).length() <= EFF_ZERO * (1.0 + off.length())
            && circle
                .position
                .z_axis()
                .unitize()
                .is_ok_and(|z| z.cross(self.axis).length() <= EFF_ZERO);
        let start = edge::interval(b, e)?.min();
        let at_start = curve.evaluate(k, start, 1, true, false)?;
        let (true, Some(&p), Some(&d)) = (about, at_start.first(), at_start.get(1)) else {
            return Ok(None);
        };
        let turn = d.dot(self.axis.cross(self.out(p)));
        if turn.is_nan() || turn == 0.0 {
            return Ok(None);
        }
        let mut forward = None;
        for u in edge::edgeuses(b, e, None, None)? {
            if !eu::is_loop_edgeuse(b, u)? || eu::face(b, u)? != Some(f) {
                continue;
            }
            let Some(region) = eu::shell(b, u)?
                .map(|s| shell::shell_region(b, s))
                .transpose()?
                .flatten()
            else {
                return Ok(None);
            };
            if b.region(region)?.is_void() == 0 {
                continue;
            }
            let runs = (eu::orientation(b, u)? == OrientType::Same) == (turn > 0.0);
            // (a sheet has the void on both sides)
            if forward.replace(runs).is_some() {
                return Ok(None);
            }
        }
        let Some(forward) = forward else {
            return Ok(None);
        };
        let of = asked.get(&e);
        Ok(Some(Ring {
            edge: e,
            at: vertex::point(b, v)?,
            tolerance: edge::tolerance(b, e)?,
            forward,
            asked: of.map(|&(ask, _)| ask),
            first: of.is_some_and(|&(_, along)| along == Some(f)),
        }))
    }

    /// The face `f` along the axis.
    fn band(
        &self,
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        asked: &BTreeMap<EdgeId, (RimAsk, Option<FaceId>)>,
    ) -> Result<Band> {
        let everywhere = [f64::NEG_INFINITY, f64::INFINITY];
        let Some(surface) = face::p2::surface(b, f)? else {
            return Ok(Band {
                span: everywhere,
                corners: Vec::new(),
                rings: None,
            });
        };
        let boxed = face_box_holds_surface(surface);
        let mut rings = is_rotationally_invariant(surface, self.center, self.axis).then(Vec::new);
        let mut corners = Vec::new();
        for v in face::p4::vertices(b, f, None, false, None)? {
            corners.push(vertex::point(b, v)?);
        }
        for e in face::p4::edges(b, f, None, false, None)? {
            let Some(found) = rings.as_mut() else { break };
            // its own seam bounds nothing
            if edge::faces(b, e, None)?.iter().all(|&g| g == f) {
                continue;
            }
            match self.ring(k, b, f, e, asked)? {
                Some(ring) => found.push(ring),
                None => rings = None,
            }
        }
        if rings.as_ref().is_some_and(Vec::is_empty) {
            rings = None;
        }
        let span = if rings.is_some() {
            corners
                .iter()
                .map(|&p| self.along(p))
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], a| {
                    [lo.min(a), hi.max(a)]
                })
        } else if let (true, Ok(bx)) = (
            boxed,
            crate::query::face::p1::calculate_bounding_box(k, &mut *b, f, false),
        ) {
            let half = (bx.max() - bx.min()) * 0.5;
            let mid = self.along(bx.min() + half);
            let far = half.x.abs() * self.axis.x.abs()
                + half.y.abs() * self.axis.y.abs()
                + half.z.abs() * self.axis.z.abs();
            [mid - far, mid + far]
        } else {
            everywhere
        };
        Ok(Band {
            span,
            corners,
            rings,
        })
    }

    /// The way from `p`, a corner of `band`, along the band's straight section to its other end,
    /// as how far out from the axis and how far along it: to its axis for a disc.
    fn into(&self, band: &Band, p: Point3) -> Option<[f64; 2]> {
        let (r, a) = (self.out(p).length(), self.along(p));
        let far = band
            .corners
            .iter()
            .map(|&q| [self.out(q).length() - r, self.along(q) - a])
            .max_by(|x, y| det::hypot(x[0], x[1]).total_cmp(&det::hypot(y[0], y[1])))?;
        let flat = (band.span[1] - band.span[0]).abs() <= self.same;
        let [x, y] = if band.corners.len() == 1 && flat {
            [-r, 0.0]
        } else {
            far
        };
        let length = det::hypot(x, y);
        (length > self.same).then(|| [x / length, y / length])
    }

    /// The rim at the place `of` of the bands on either side of it, `beside` the bands of each
    /// edge. `None` where its section's reach is not known.
    fn rim(
        &self,
        ring: &Ring,
        of: [usize; 2],
        beside: &BTreeMap<EdgeId, Vec<usize>>,
    ) -> Option<Rim> {
        let (one, other) = (self.bands.get(of[0])?, self.bands.get(of[1])?);
        let ([x0, y0], [x1, y1]) = (self.into(one, ring.at)?, self.into(other, ring.at)?);
        // (a little over, so that no face ends exactly where the reach does)
        let reach = 1.01 * ring.asked?.reach(x0 * x1 + y0 * y1)? + self.same;
        let along = self.along(ring.at);
        let [mut low, mut high] = [along - reach, along + reach];
        // its faces whole, and those that share an edge with them, which cut its rails off
        for band in [one, other] {
            for ring in band.rings.as_ref()? {
                for &i in beside.get(&ring.edge)? {
                    let [lo, hi] = self.bands.get(i)?.span;
                    low = low.min(lo - self.same);
                    high = high.max(hi + self.same);
                }
            }
        }
        if !(low.is_finite() && high.is_finite()) {
            return None;
        }
        let near = self.bands.iter();
        let near = near.filter(|x| x.span[1] >= low && x.span[0] <= high);
        Some(Rim {
            along,
            at: ring.at,
            reach: [low - along, high - along],
            near: near.map(|x| self.part(x, [low, high])).collect(),
        })
    }

    /// What of `band` lies between `low` and `high` along the axis: a long face is cut there,
    /// along its straight seam. `None` for a face not turned about the axis.
    fn part(&self, band: &Band, [low, high]: [f64; 2]) -> Option<Part> {
        let inside = |p: Point3| (low..=high).contains(&self.along(p));
        let rings = band.rings.as_ref()?.iter();
        let rings = rings.filter(|r| inside(r.at)).cloned().collect();
        let corners = if band.corners.iter().all(|&p| inside(p)) {
            band.corners.clone()
        } else {
            let &[p, q] = band.corners.as_slice() else {
                return None;
            };
            let (a, c) = (self.along(p), self.along(q));
            let cut = |from: f64| {
                #[allow(clippy::manual_clamp)] // `f64::clamp` is a tracked panic site
                let to = from.max(low).min(high);
                p + (q - p) * ((to - a) / (c - a))
            };
            vec![cut(a), cut(c)]
        };
        Some(Part { corners, rings })
    }

    /// Whether `x`, moved along the axis by `by`, is `y`: the same corners and circles, the
    /// material on the same side, the same blends asked.
    fn moved(&self, x: &Part, y: &Part, by: f64) -> bool {
        let (rx, ry) = (&x.rings, &y.rings);
        let meets = |p: Point3, q: Point3| (p + self.axis * by).distance(q) <= self.same;
        rx.len() == ry.len()
            && x.corners.len() == y.corners.len()
            && x.corners
                .iter()
                .all(|&p| y.corners.iter().any(|&q| meets(p, q)))
            && rx.iter().all(|p| {
                ry.iter().any(|q| {
                    meets(p.at, q.at)
                        && p.forward == q.forward
                        && p.first == q.first
                        && p.asked == q.asked
                        && (p.tolerance - q.tolerance).abs() <= self.same
                })
            })
    }

    /// Whether everything within reach of `x`, moved along the axis, is what lies within reach of
    /// `y`.
    fn alike(&self, x: &Rim, y: &Rim) -> bool {
        let (Some(near), Some(there)) = (&x.near, &y.near) else {
            return false;
        };
        let by = y.along - x.along;
        let mut reaches = x.reach.iter().zip(&y.reach);
        near.len() == there.len()
            && reaches.all(|(p, q)| (p - q).abs() <= 2.0 * self.same)
            && (x.at + self.axis * by).distance(y.at) <= self.same
            && near
                .iter()
                .all(|p| there.iter().any(|q| self.moved(p, q, by)))
    }
}

/// Of the rims `edges`, blended as `asked` (each its own), the places of the few that stand for
/// all: the first of each kind of surroundings, and with each the picked rims on its two faces, so
/// that it is blended beside the blends it has beside it. `along`: the face each first setback is
/// along, empty where that does not matter. `None` where some edge is no whole circle about the
/// axis of the first between two faces turned about it, its reach is not known, or the few are not
/// few ([`STANDS_FOR`]).
///
/// What a blend's check reads of one rim (its two faces, the faces beside them and those its
/// section, rails and balls can reach) is then the same for every rim of a kind, moved along the
/// axis, up to a thousandth of the part's tolerance. A part's other end, a rim of another size or
/// a face of any other form within that reach makes another kind.
///
/// # Errors
/// Those of the topology lookups and the evaluations.
pub fn few_for_all(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    asked: &[RimAsk],
    along: &[FaceId],
) -> Result<Option<Vec<usize>>> {
    let Some(&first) = edges.first() else {
        return Ok(None);
    };
    if edges.len() < 2 * STANDS_FOR
        || asked.len() != edges.len()
        || !(along.is_empty() || along.len() == edges.len())
    {
        return Ok(None);
    }
    let Some((center, axis)) = turned_about(b, first)? else {
        return Ok(None);
    };
    let mut turned = Turned {
        center,
        axis,
        same: 1.0e-3 * b.tolerance(),
        bands: Vec::new(),
    };
    let asks = asked.iter().enumerate();
    let asks = asks.map(|(i, &ask)| (ask, along.get(i).copied()));
    let asks: BTreeMap<EdgeId, _> = edges.iter().copied().zip(asks).collect();
    for f in b.face_list().to_vec() {
        let band = turned.band(k, b, f, &asks)?;
        turned.bands.push(band);
    }
    // the bands on either side of each circle
    let mut beside: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
    for (i, band) in turned.bands.iter().enumerate() {
        for ring in band.rings.iter().flatten() {
            beside.entry(ring.edge).or_default().push(i);
        }
    }
    let place: BTreeMap<EdgeId, usize> = edges.iter().copied().zip(0..).collect();
    let mut kinds: Vec<Rim> = Vec::new();
    let mut few = BTreeSet::new();
    for (at, e) in edges.iter().enumerate() {
        let Some(&[i, j]) = beside.get(e).map(Vec::as_slice) else {
            return Ok(None);
        };
        let rings = |i: usize| {
            turned
                .bands
                .get(i)
                .into_iter()
                .flat_map(|x| x.rings.iter().flatten())
        };
        let ring = rings(i).find(|r| r.edge == *e);
        let Some(rim) = ring.and_then(|ring| turned.rim(ring, [i, j], &beside)) else {
            return Ok(None);
        };
        if kinds.iter().any(|kind| turned.alike(kind, &rim)) {
            continue;
        }
        kinds.push(rim);
        few.insert(at);
        few.extend(
            [i, j]
                .into_iter()
                .flat_map(rings)
                .filter_map(|r| place.get(&r.edge)),
        );
        if few.len() * STANDS_FOR > edges.len() {
            return Ok(None);
        }
    }
    // (one blend alone is asked other ways than one of several)
    Ok((few.len() > 1).then(|| few.into_iter().collect()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The reach of a section between faces square to each other: the ball's centre is a radius
    /// from both, and a chamfer's two setbacks span the rectangle to its centre.
    #[test]
    fn a_section_reaches_to_its_centre() {
        let near = |ask: RimAsk, to: f64| (ask.reach(0.0).unwrap() - to).abs() < 1.0e-12;
        assert!(near(RimAsk::Ball(2.0), 2.0 * std::f64::consts::SQRT_2));
        assert!(near(RimAsk::Setbacks([3.0, 4.0]), 5.0));
        // a setback d between faces 135 degrees apart: the centre is d / cos(67.5 deg) away
        let cos = -std::f64::consts::FRAC_1_SQRT_2;
        let far = RimAsk::Setbacks([5.0, 5.0]).reach(cos).unwrap();
        assert!((far - 5.0 / det::cos(67.5_f64.to_radians())).abs() < 1.0e-9);
        assert_eq!(RimAsk::Ball(1.0).reach(-1.0), None);
        assert_eq!(RimAsk::Ball(f64::NAN).reach(0.0), None);
    }
}

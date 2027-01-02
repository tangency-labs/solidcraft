//! The plan of a circular rim's chamfer that runs past its flat face over a smooth edge.
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#45171). Between a flat face and a
//! cylinder square to it, a chamfer is the cone through its two feet: `d` along the flat from
//! the rim's circle and `h` down the wall. Where the flat ends in a round nearer than `d`, the
//! cone does not change: it goes on past the flat's edge and ends where it meets the round,
//! as when the hole is chamfered first and the outside rounded after. The blend executives
//! instead roll the chamfer onto the round as they roll a ball: the point one offset inside
//! each support stays that offset from the round, so the chamfer's foot moves down the round
//! and too much is taken off; and where no such point exists they refuse the size.
//!
//! [`plan`] finds the picked rims this happens to and lays out each one's cone, before anything
//! is built and from the exact curves and surfaces: the distance from the rim's axis to every
//! other edge of the flat, and how the face past each edge nearer than the foot leaves the
//! flat. The application turns the section, checks that the material within it is bounded by
//! the cone and the faces in [`PastFlat::bounds`] alone, and cuts it.
//!
//! A rim is planned only where:
//! - it is picked all round, at one pair of sizes, each arc between the flat and a cylinder of
//!   the rim's circle, convex;
//! - an edge of the flat lies nearer than the chamfer's foot, the face past it is smooth there
//!   ([`SMOOTH`], the executives' own tangency) and falls away from the flat;
//! - no face past such an edge rises from the flat (a cove): those stay with the executives.
//!
//! Deviations: none (no upstream counterpart). No recursion: coplanar pieces of the flat are
//! walked with a list.

use super::{arc_of, faces_of, section_with, support_of, Arc, RimCone, Support, MARGIN, SAME_AXIS};
use crate::blend::carried_face::face_normal_at;
use crate::blend::fillet_executive::session::fit_size::circle_of;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// The most the face past an edge of the flat may turn from it there for the edge to be smooth:
/// 10 degrees, the turn the executives roll over as tangent.
const SMOOTH: f64 = std::f64::consts::PI / 18.0;

/// The section's margins in the air, as a share of the chamfer's sizes. Smaller than a threaded
/// rim's ([`MARGIN`]): what stands within them is refused, and here a wall may stand near.
const PAST_MARGIN: f64 = 0.25 * MARGIN;

/// How near the rim's circle another arc of the flat counts as the rim's own in
/// [`may_run_past`], as a share of its radius: rounding alone. An arc of its own just past the
/// rim is left to [`plan`], which knows the body's tolerance.
const OWN_ARC: f64 = 1e-12;

/// A picked edge and its chamfer's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pick {
    /// The edge.
    pub edge: EdgeId,
    /// The face the size's first distance is along; `None` for a size alike on both faces.
    pub first: Option<FaceId>,
    /// The size.
    pub size: ChamferSize,
}

/// A rim's chamfer that runs past its flat.
#[derive(Debug, Clone, PartialEq)]
pub struct PastFlat {
    /// The chamfer's cone.
    pub cone: RimCone,
    /// Where the flat first ends within the chamfer.
    pub at: Point3,
    /// The faces that may bound the material the cone takes off: the rim's wall, the flat and
    /// the faces that fall away from it smoothly.
    pub bounds: Vec<FaceId>,
    /// The rim's picks, by place in the list asked.
    pub picks: Vec<usize>,
}

/// The two setbacks `size` gives where the faces meet square, along the first and the other;
/// `None` where it gives none (an angle of 90 degrees or more), or one not positive.
fn at_right_wedge(size: ChamferSize) -> Option<[f64; 2]> {
    let both = match size {
        ChamferSize::Distances(both) => both,
        ChamferSize::DistanceAngle { distance, angle } => {
            if angle.is_nan() || angle >= std::f64::consts::FRAC_PI_2 {
                return None;
            }
            [distance, distance * det::tan(angle)]
        }
        ChamferSize::Chord(chord) => [chord * std::f64::consts::FRAC_1_SQRT_2; 2],
    };
    both.iter()
        .all(|d| *d > 0.0 && d.is_finite())
        .then_some(both)
}

/// A rim's circle, as the distances to the flat's other edges are read against it.
#[derive(Clone, Copy)]
struct Rim {
    centre: Point3,
    axis: Vec3,
    radius: f64,
    bore: bool,
}

impl Rim {
    /// How far `p` is from the axis.
    fn off_axis(&self, p: Point3) -> f64 {
        let to = p - self.centre;
        (to - self.axis * to.dot(self.axis)).length()
    }

    /// Whether a point `rho` from the axis lies nearer the rim than a foot `reach` from it.
    fn within(&self, rho: f64, reach: f64, zone: f64) -> bool {
        if self.bore {
            rho < self.radius + reach - zone
        } else {
            rho > self.radius - reach + zone
        }
    }

    /// Whether `a` lies nearer the rim than `b`.
    fn nearer(&self, a: f64, b: f64) -> bool {
        if self.bore {
            a < b
        } else {
            a > b
        }
    }
}

/// An edge of a flat face, and its curve.
struct Outline {
    edge: EdgeId,
    curve: Curve,
    interval: Extent1d,
}

impl Outline {
    /// The point of the edge nearest `rim` (its parameter, the point), where it lies nearer than
    /// a foot `reach` from the rim.
    fn reached(
        &self,
        k: &Kernel,
        rim: &Rim,
        reach: f64,
        zone: f64,
    ) -> Result<Option<(f64, Point3)>> {
        // where the closest point to the axis is sought from, `None` where every point is alike
        let mut from = Some(rim.centre);
        let mut operation = if rim.bore {
            SolverOperation::Minimize
        } else {
            SolverOperation::Maximize
        };
        // a whole circle square to the axis clear of the foot: no arc of it is nearer
        if let Some((centre, axis, radius)) = circle_of(&self.curve) {
            if axis.cross(rim.axis).length() <= SAME_AXIS {
                let apart = rim.off_axis(centre);
                if apart <= 1e-9 * radius {
                    from = None;
                } else if !rim.bore {
                    // an arc's farthest point from the axis is its closest to the axis mirrored
                    // through its centre: both distances turn with the angle alone
                    from = Some(centre * 2.0 - rim.centre);
                    operation = SolverOperation::Minimize;
                }
                let nearest = if rim.bore {
                    (apart - radius).abs()
                } else {
                    apart + radius
                };
                if !rim.within(nearest, reach, zone) {
                    return Ok(None);
                }
            }
        }
        let (lo, hi) = (self.interval.min(), self.interval.max());
        let mut at = vec![lo, 0.5 * (lo + hi), hi];
        if matches!(self.curve.kind(), CurveKind::Line(_)) {
            // the foot of the axis on the segment
            let start = self.curve.evaluate_point(k, lo)?;
            let run = self.curve.evaluate_point(k, hi)? - start;
            let long = run.dot(run);
            if long > 0.0 {
                let along = ((rim.centre - start).dot(run) / long).clamp(0.0, 1.0);
                at.push(lo + along * (hi - lo));
            }
        } else if let Some(from) = from {
            let solved = self.curve.global_point_solve(
                k,
                &self.interval,
                operation,
                from,
                zone.max(1e-9 * rim.radius),
                SolutionRequested::Single,
                &GlobalPointSolveOptions::<NoObject>::default(),
            )?;
            if let Some(solution) = solved.as_slice().first() {
                at.push(solution.start.param(0)?);
            }
        }
        let mut best: Option<(f64, f64, Point3)> = None;
        for t in at {
            let p = self.curve.evaluate_point(k, t)?;
            let rho = rim.off_axis(p);
            if rho.is_finite() && best.is_none_or(|(least, ..)| rim.nearer(rho, least)) {
                best = Some((rho, t, p));
            }
        }
        Ok(best
            .filter(|&(rho, ..)| rim.within(rho, reach, zone))
            .map(|(_, t, p)| (t, p)))
    }
}

/// The outlines of the flat faces read so far: a face with many holes is read once for all.
#[derive(Default)]
struct Outlines(Vec<(FaceId, Vec<Outline>)>);

impl Outlines {
    /// The edges of face `f`, each once.
    fn of(&mut self, b: &Brep, f: FaceId) -> Result<&[Outline]> {
        let known = self.0.iter().position(|(g, _)| *g == f);
        let place = if let Some(place) = known {
            place
        } else {
            let mut read: Vec<Outline> = Vec::new();
            for e in face4::edges(b, f, None, false, None)? {
                if read.iter().any(|o| o.edge == e) {
                    continue;
                }
                if let Some(curve) = edge::evaluation_curve(b, e)? {
                    read.push(Outline {
                        edge: e,
                        curve,
                        interval: edge::interval(b, e)?,
                    });
                }
            }
            self.0.push((f, read));
            self.0.len() - 1
        };
        match self.0.get(place) {
            Some((_, read)) => Ok(read),
            None => Ok(&[]),
        }
    }
}

/// Whether one of `edges`, each with how far its chamfer reaches at most, may be a rim whose
/// chamfer runs past its flat: a circle between a plane square to its axis and a cylinder of its
/// radius about it, another edge of the plane's face nearer than that reach. A read alone, so a
/// caller can ask it of every chamfer before it copies a body for [`plan`].
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations.
pub fn may_run_past(k: &Kernel, b: &Brep, edges: &[(EdgeId, f64)]) -> Result<bool> {
    let mut outlines = Outlines::default();
    for &(e, reach) in edges {
        let Some(curve) = edge::evaluation_curve(b, e)? else {
            continue;
        };
        let Some((centre, axis, radius)) = circle_of(&curve) else {
            continue;
        };
        let (mut flat, mut wall) = (None, None);
        for f in faces_of(b, e)? {
            match support_of(b, f)? {
                Some(Support::Plane(_, n)) if n.cross(axis).length() <= SAME_AXIS => {
                    flat = Some(f);
                }
                Some(Support::Cylinder(_, a, _)) if a.cross(axis).length() <= SAME_AXIS => {
                    wall = Some(f);
                }
                _ => {}
            }
        }
        let (Some(flat), Some(wall)) = (flat, wall) else {
            continue;
        };
        let middle = curve.evaluate_point(k, b.edge(e)?.interval.evaluate(0.5))?;
        let Some(out) = face_normal_at(k, b, wall, middle, 1e-3 * radius)? else {
            continue;
        };
        let rim = Rim {
            centre,
            axis,
            radius,
            bore: out.dot(middle - centre) < 0.0,
        };
        for other in outlines.of(b, flat)? {
            // the rim's own arcs are at its radius, not past it
            if other.edge == e || same_circle(&other.curve, &rim, OWN_ARC * radius) {
                continue;
            }
            if other.reached(k, &rim, reach, 0.0)?.is_some() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `curve` is `rim`'s circle, within `tol`.
fn same_circle(curve: &Curve, rim: &Rim, tol: f64) -> bool {
    circle_of(curve).is_some_and(|(centre, axis, radius)| {
        axis.cross(rim.axis).length() <= SAME_AXIS
            && (centre - rim.centre).length() <= tol
            && (radius - rim.radius).abs() <= tol
    })
}

impl RimCone {
    /// Whether face `f` of `b`, the part's material within the section turned about the axis, is
    /// the section's top, over the flat: the part stands higher than the flat there, so a face
    /// within the chamfer's reach rises before it falls away.
    ///
    /// # Errors
    /// The kernel's errors reading the face.
    pub fn is_over_the_flat(&self, b: &Brep, f: FaceId) -> Result<bool> {
        let top = self.centre + self.axis * self.section[1][1];
        Ok(matches!(
            support_of(b, f)?,
            Some(Support::Plane(o, n)) if n.cross(self.axis).length() <= SAME_AXIS
                && (o - top).dot(self.axis).abs() <= self.zone
        ))
    }
}

/// How the face past an edge of the flat leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Past {
    /// At a corner.
    Sharp,
    /// On in the flat's plane.
    Coplanar,
    /// Smoothly, away from the flat's outside: a round.
    Falls,
    /// Smoothly, to the flat's outside: a cove.
    Rises,
    /// Not told.
    Unread,
}

/// The rims of `picks` whose chamfer runs past the flat (module docs), in the picks' order.
/// Empty where there is none.
///
/// # Errors
/// The kernel's errors from the topology walks, the evaluations and the bounding box.
pub fn plan(k: &Kernel, b: &mut Brep, picks: &[Pick]) -> Result<Vec<PastFlat>> {
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(Vec::new());
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let zone = brep_zone_tol_3d(k, b, SmallTopoType::default()).max(tolerance);
    // each pick's arc, and its setbacks along the flat and down the wall
    let mut arcs: Vec<Option<(Arc, [f64; 2])>> = Vec::new();
    for pick in picks {
        arcs.push(sized_arc(k, b, pick, zone)?);
    }
    let mut outlines = Outlines::default();
    let mut planned = Vec::new();
    let mut grouped = vec![false; picks.len()];
    for (first, found) in arcs.iter().enumerate() {
        let Some((arc, sizes)) = found else {
            continue;
        };
        if grouped.get(first) == Some(&true) {
            continue;
        }
        let mut rim = Vec::new();
        let mut one_size = true;
        for (i, other) in arcs.iter().enumerate() {
            let Some((a, s)) = other else {
                continue;
            };
            if a.bore == arc.bore
                && a.up.dot(arc.up) > 0.0
                && a.axis.cross(arc.axis).length() <= SAME_AXIS
                && (a.centre - arc.centre).length() <= zone
                && (a.radius - arc.radius).abs() <= zone
            {
                one_size = one_size && s == sizes;
                rim.push(i);
                if let Some(g) = grouped.get_mut(i) {
                    *g = true;
                }
            }
        }
        if !one_size || !goes_all_round(b, picks, &rim)? {
            continue;
        }
        let flats: Vec<FaceId> = rim
            .iter()
            .filter_map(|&i| arcs.get(i)?.as_ref().map(|(a, _)| a.plane))
            .collect();
        if let Some((cone, at, bounds)) =
            past_flat(k, b, &mut outlines, arc, *sizes, &flats, tolerance, zone)?
        {
            planned.push(PastFlat {
                cone,
                at,
                bounds,
                picks: rim,
            });
        }
    }
    Ok(planned)
}

/// `pick` as an arc of a rim, with its setbacks along the flat and down the wall; `None` where
/// it is none or its size names neither face.
fn sized_arc(k: &Kernel, b: &mut Brep, pick: &Pick, zone: f64) -> Result<Option<(Arc, [f64; 2])>> {
    let Some([one, other]) = at_right_wedge(pick.size) else {
        return Ok(None);
    };
    let Some(arc) = arc_of(k, b, pick.edge, zone)? else {
        return Ok(None);
    };
    let sizes = match pick.first {
        Some(f) if f == arc.plane => [one, other],
        Some(f) if faces_of(b, pick.edge)?.contains(&f) => [other, one],
        None if one == other => [one, other],
        _ => return Ok(None),
    };
    Ok(Some((arc, sizes)))
}

/// Whether the arcs `rim` (places in `picks`) join into a whole circle: every end of one is an
/// end of just one other, or of itself.
fn goes_all_round(b: &Brep, picks: &[Pick], rim: &[usize]) -> Result<bool> {
    let mut ends: Vec<VertexId> = Vec::new();
    for &i in rim {
        let Some(pick) = picks.get(i) else {
            return Ok(false);
        };
        let (Some(start), Some(end)) = (
            edge::start_vertex(b, pick.edge)?,
            edge::end_vertex(b, pick.edge)?,
        ) else {
            return Ok(false);
        };
        ends.extend([start, end]);
    }
    Ok(!ends.is_empty()
        && ends
            .iter()
            .all(|v| ends.iter().filter(|w| *w == v).count() == 2))
}

/// The cone of the rim of `arc`, `sizes` along the flat and down the wall, where it runs past
/// the flat faces `flats` onto a face that falls away smoothly: with where the flat first ends
/// within it, and the faces that may bound it. `None` where it does not.
#[allow(clippy::too_many_arguments)]
fn past_flat(
    k: &Kernel,
    b: &mut Brep,
    outlines: &mut Outlines,
    arc: &Arc,
    [distance, depth]: [f64; 2],
    flats: &[FaceId],
    tolerance: f64,
    zone: f64,
) -> Result<Option<(RimCone, Point3, Vec<FaceId>)>> {
    let rim = Rim {
        centre: arc.centre,
        axis: arc.up,
        radius: arc.radius,
        bore: arc.bore,
    };
    let mut flat: Vec<FaceId> = Vec::new();
    for &f in flats {
        if !flat.contains(&f) {
            flat.push(f);
        }
    }
    let mut falling: Vec<FaceId> = Vec::new();
    let mut corners: Vec<VertexId> = Vec::new();
    let mut nearest: Option<Point3> = None;
    // the flat and the coplanar faces the chamfer reaches from it, each once
    let mut next = 0;
    while let Some(&f) = flat.get(next) {
        next += 1;
        for outline in outlines.of(b, f)? {
            if same_circle(&outline.curve, &rim, zone) {
                continue;
            }
            let Some((t, p)) = outline.reached(k, &rim, distance, zone)? else {
                continue;
            };
            for beyond in faces_of(b, outline.edge)? {
                if flat.contains(&beyond) {
                    continue;
                }
                match past(k, b, outline.edge, t, p, beyond, arc.up, distance, zone)? {
                    Past::Sharp => {}
                    Past::Coplanar => flat.push(beyond),
                    Past::Falls => {
                        if !falling.contains(&beyond) {
                            falling.push(beyond);
                        }
                        corners
                            .extend(edge::vertices(b, outline.edge, None)?.into_iter().flatten());
                        if nearest.is_none_or(|n| rim.nearer(rim.off_axis(p), rim.off_axis(n))) {
                            nearest = Some(p);
                        }
                    }
                    Past::Rises | Past::Unread => return Ok(None),
                }
            }
        }
    }
    let Some(at) = nearest else {
        return Ok(None);
    };
    // the section's margins, short of the axis
    let margin = if rim.bore {
        PAST_MARGIN.min(0.5 * rim.radius / distance)
    } else {
        PAST_MARGIN.min(0.5 * (rim.radius - distance) / distance)
    };
    if !(margin > 0.0 && margin * distance > zone) {
        return Ok(None);
    }
    let section = section_with(rim.radius, distance, depth, rim.bore, margin);
    if section.iter().any(|&[rho, _]| rho <= zone) {
        return Ok(None);
    }
    // the section starts across the axis from where the flat first ends, so the cone's seam
    // lies on the flat's side
    let to = at - rim.centre;
    let radial = (to - rim.axis * to.dot(rim.axis))
        .unitize()
        .map_or(arc.radial, |away| away * -1.0);
    let cone = RimCone {
        centre: rim.centre,
        axis: rim.axis,
        radial,
        radius: rim.radius,
        distance,
        depth,
        bore: rim.bore,
        section,
        tolerance,
        zone,
    };
    let mut bounds = flat;
    bounds.extend(falling);
    // a round's corner patch, which meets the flat in a point alone
    let mut seen: Vec<VertexId> = Vec::new();
    for v in corners {
        if seen.contains(&v) {
            continue;
        }
        seen.push(v);
        let p = vertex::point(b, v)?;
        for f in vertex::faces(b, v)? {
            if !bounds.contains(&f) && smooth_at(k, b, f, p, &rim, distance, zone)? {
                bounds.push(f);
            }
        }
    }
    // the rim's wall, in however many pieces
    for &f in b.face_list() {
        if let Some(Support::Cylinder(o, a, r)) = support_of(b, f)? {
            if (r - rim.radius).abs() <= zone && cone.about_axis(o, a) && !bounds.contains(&f) {
                bounds.push(f);
            }
        }
    }
    Ok(Some((cone, at, bounds)))
}

/// How the face `beyond` leaves the flat (outward normal `up`) past edge `e`, at its parameter
/// `t`, the point `p`: by its normal there and, where that is the flat's within [`SMOOTH`], by
/// the height of its surface `reach` on.
#[allow(clippy::too_many_arguments)]
fn past(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    t: f64,
    p: Point3,
    beyond: FaceId,
    up: Vec3,
    reach: f64,
    zone: f64,
) -> Result<Past> {
    let mut on: Option<EdgeuseId> = None;
    for u in b.edge(e)?.edgeuses.clone() {
        if eu1::face(b, u)? == Some(beyond) {
            on = Some(u);
            break;
        }
    }
    let Some(u) = on else {
        return Ok(Past::Unread);
    };
    let Some(normal) = face_normal_at(k, b, beyond, p, reach)? else {
        return Ok(Past::Unread);
    };
    if normal.dot(up) < det::cos(SMOOTH) {
        return Ok(Past::Sharp);
    }
    if let Some(Support::Plane(o, n)) = support_of(b, beyond)? {
        if n.cross(up).length() <= SAME_AXIS && (o - p).dot(up).abs() <= zone {
            return Ok(Past::Coplanar);
        }
    }
    let across = evaluate_binormal(k, b, u, t, false, &BinormalOptions::default())?.binormal;
    let Some(surface) = b.face(beyond)?.surface.as_ref() else {
        return Ok(Past::Unread);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    // the whole reach on, or less where the surface has no foot there
    for share in [1.0, 0.5, 0.25] {
        let there = p + across * (share * reach);
        let dropped =
            surface.drop_point::<NoObject>(k, there, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            continue;
        }
        let height = (surface.evaluate_point(k, dropped.result_uv)? - p).dot(up);
        return Ok(if height < -zone {
            Past::Falls
        } else if height > zone {
            Past::Rises
        } else {
            Past::Unread
        });
    }
    Ok(Past::Unread)
}

/// Whether face `f` runs on smoothly from the flat at its corner `p`: its normal there is the
/// flat's within [`SMOOTH`], read a hundredth of the reach on where it has none at the corner (a
/// ball's pole).
fn smooth_at(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    rim: &Rim,
    reach: f64,
    zone: f64,
) -> Result<bool> {
    let mut normal = face_normal_at(k, b, f, p, zone)?;
    if normal.is_none() {
        let to = p - rim.centre;
        if let Ok(out) = (to - rim.axis * to.dot(rim.axis)).unitize() {
            let step = 0.01 * reach * if rim.bore { 1.0 } else { -1.0 };
            normal = face_normal_at(k, b, f, p + out * step, 0.01 * reach + zone)?;
        }
    }
    Ok(normal.is_some_and(|n| n.dot(rim.axis) >= det::cos(SMOOTH)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// The setbacks where the faces meet square: two distances as they are, a distance and an
    /// angle `d` and `d tan a` (tan 45 degrees is 1), a chord its length over the root of two,
    /// and none for an angle that never meets the other face or a size not positive.
    #[test]
    fn the_setbacks_at_a_right_wedge() {
        assert_eq!(
            at_right_wedge(ChamferSize::Distances([1.0, 2.5])),
            Some([1.0, 2.5])
        );
        let half = std::f64::consts::FRAC_PI_4;
        let sized =
            |distance, angle| at_right_wedge(ChamferSize::DistanceAngle { distance, angle });
        let [along, down] = sized(2.0, half).unwrap();
        assert!((along - 2.0).abs() < 1e-15 && (down - 2.0).abs() < 1e-12);
        assert_eq!(sized(2.0, 2.0 * half), None);
        assert_eq!(sized(2.0, f64::NAN), None);
        assert_eq!(at_right_wedge(ChamferSize::Distances([1.0, 0.0])), None);
        let [one, other] = at_right_wedge(ChamferSize::Chord(3.0)).unwrap();
        assert!((one - 3.0 / 2.0_f64.sqrt()).abs() < 1e-12 && one == other);
    }

    /// A hole of radius 3 whose axis is 5 from a block's sharp side. A chamfer of 1 stays on the
    /// top and the read says so; one of 3 passes the side's edge, a corner and no smooth edge,
    /// so the read lets it through and there is still no plan.
    #[test]
    fn a_sharp_edge_within_the_chamfer_gets_no_plan() -> Result<()> {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-5.0, -15.0, 0.0), 30.0, 30.0, 10.0)?;
        let drill = create_cylinder(&mut k, Point3::new(0.0, 0.0, -1.0), 3.0, 12.0)?;
        let mut holed = crate::boolean::api_brep::boolean(
            &mut k,
            block,
            drill,
            crate::geom::a_object::BooleanOperation::Difference,
        )?
        .result;
        let mut rims = Vec::new();
        for e in holed.edges().ids().collect::<Vec<_>>() {
            let Some(curve) = edge::evaluation_curve(&holed, e)? else {
                continue;
            };
            if circle_of(&curve).is_some_and(|(c, _, _)| (c.z - 10.0).abs() < 1e-9) {
                rims.push(e);
            }
        }
        assert_eq!(rims.len(), 1, "the top rim");
        for (d, near) in [(1.0, false), (3.0, true)] {
            let asked: Vec<(EdgeId, f64)> = rims.iter().map(|&e| (e, d)).collect();
            assert_eq!(may_run_past(&k, &holed, &asked)?, near, "d = {d}");
            let picks: Vec<Pick> = rims
                .iter()
                .map(|&edge| Pick {
                    edge,
                    first: None,
                    size: ChamferSize::Distances([d, d]),
                })
                .collect();
            assert_eq!(plan(&k, &mut holed, &picks)?, Vec::new(), "d = {d}");
        }
        Ok(())
    }
}

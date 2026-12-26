//! Tangent draft of a convex line-and-arc section. In this frame Y is the pull and
//! y = 0 the limiting plane. The section must be a certified extrusion section or
//! the meridian of a solid of revolution. Each contact sweeps a reflect line.
//!
//! Reference: Elber, Chen and Cohen, Mold Accessibility via Gauss Map Analysis,
//! Fig. 5 (isoclines and ruled extensions). No recursion.

use std::f64::consts::{FRAC_PI_2, TAU};

use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::det;
use crate::prelude::*;

/// Below this, directions are parallel (and an arc's cut is at its end).
const PARALLEL: f64 = 1e-9;
/// Pieces this short (mm) are no pieces.
const EPS: f64 = 1e-9;

/// The length of `seg`, a line or an arc; any other segment is taken as its chord. Like
/// [`Seg2Geom::length`](crate::profile::Seg2Geom::length), but a line's length is the plate
/// code's `sqrt`, not `hypot`.
fn seg_length(seg: &Seg2) -> f64 {
    if let Seg2::Arc { radius, sweep, .. } = *seg { (radius * sweep).abs() } else { seg.start().distance(seg.end()) }
}

/// The part of `seg`, a line or an arc, between its parameters `t0 < t1`. A line's ends are kept
/// exactly where the piece reaches them; any other segment comes back whole.
fn seg_piece(seg: &Seg2, t0: f64, t1: f64) -> Seg2 {
    match *seg {
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep * t0, sweep: sweep * (t1 - t0) },
        Seg2::Line { a, b } => Seg2::Line { a: if t0 > 0.0 { seg.point_at(t0) } else { a }, b: if t1 < 1.0 { seg.point_at(t1) } else { b } },
        other => other,
    }
}

/// The parameters, ascending, where `seg` (a line or an arc) crosses the line through `origin`
/// across `normal` (unit: the side is measured along it as given), more than [`EPS`] along it from
/// both its ends. Any other segment is taken as its chord.
fn line_crossings(seg: &Seg2, origin: Vec2, normal: Vec2) -> Vec<f64> {
    let side = |p: Vec2| (p - origin).dot(normal);
    let mut ts: Vec<f64> = if let Seg2::Arc { center, radius, start, sweep } = *seg {
        // The side of the arc's point at angle a is side(center) + radius cos(a - φ).
        let c = -side(center) / radius;
        let phi = det::atan2(normal.y, normal.x);
        let h = det::acos(c);
        // Written so a NaN finds none.
        if c.abs() < 1.0 {
            [phi - h, phi + h].iter().map(|&a| ((a - start) * sweep.signum()).rem_euclid(TAU) / sweep.abs()).collect()
        } else {
            Vec::new()
        }
    } else {
        let (fa, fb) = (side(seg.start()), side(seg.end()));
        if (fa < -EPS && fb > EPS) || (fa > EPS && fb < -EPS) { vec![fa / (fa - fb)] } else { Vec::new() }
    };
    let len = seg_length(seg);
    ts.retain(|&t| t * len > EPS && (1.0 - t) * len > EPS);
    ts.sort_by(f64::total_cmp);
    ts
}

/// Unit pull, in either sense of the plane normal.
pub fn direction(neutral: &Plane, pull: Vec3, angle: f64) -> Result<Vec3, &'static str> {
    if !(0.0..FRAC_PI_2).contains(&angle) {
        return Err("Tangent draft needs an angle from 0 to less than 90 degrees.");
    }
    let d = pull.normalized().ok_or("Choose a nonzero pull direction.")?;
    let n = neutral.normal();
    if !n.is_finite() || n.cross(d).len() > PARALLEL {
        return Err("Pull perpendicular to the neutral plane for tangent draft.");
    }
    Ok(if n.dot(d) < 0.0 { -n } else { n })
}

/// Section across a cylinder, anchored near the part even for a distant plane origin.
pub fn cross_section(neutral: &Plane, d: Vec3, origin: Vec3, axis: Vec3) -> Option<Plane> {
    if d.dot(axis).abs() > PARALLEL {
        return None;
    }
    Plane::new(origin - d * d.dot(origin - neutral.origin), d.cross(axis), d)
}

/// Contacts of an outward circular arc with n dot pull = sin(angle).
/// Only a point on the *trimmed* arc, strictly above the limit, can start a flank.
#[derive(Clone, Copy, Debug)]
pub struct Contact {
    point: Vec2,
    foot: Vec2,
    right: bool,
}

impl Contact {
    /// A point on the generator, for testing against the picked trimmed face.
    pub fn on_generator(&self, section: &Plane, lo: f64, hi: f64) -> Vec3 {
        section.to_world(self.point) + section.normal() * (0.5 * (lo + hi))
    }
}

/// Find the two possible supporting tangents on the selected circle. Convexity
/// puts every point of the section on the material side of either tangent.
pub fn contacts(outer: &Loop2, center: Vec2, radius: f64, angle: f64, tol: f64) -> Vec<Contact> {
    let (sin, cos) = det::sin_cos(angle);
    [-1.0, 1.0]
        .into_iter()
        .filter_map(|side| {
            let point = center + Vec2::new(side * cos, sin) * radius;
            let foot = Vec2::new(point.x + side * point.y * (sin / cos), 0.0);
            let on_arc = outer.segs.iter().any(|seg| {
                matches!(*seg, Seg2::Arc { center: c, radius: r, sweep, .. }
                if sweep > 0.0 && c.distance(center) <= tol && (r - radius).abs() <= tol)
                    && seg.distance_to(point) <= tol
            });
            (on_arc && point.y > tol && foot.is_finite()).then_some(Contact { point, foot, right: side > 0.0 })
        })
        .collect()
}

/// Walk from a contact towards the plane, replacing just that path. The path
/// below the first crossing stays in the part, including a return ledge at y=0.
fn flank(outer: &Loop2, contact: Contact, tol: f64) -> Option<Loop2> {
    let Contact { point, foot, right } = contact;
    // On the left the walk is counter-clockwise. Reverse the right for the same construction.
    let reversed;
    let path = if right {
        reversed = outer.reversed();
        &reversed
    } else {
        outer
    };
    let (i, arc) = path.segs.iter().enumerate().find(|(_, s)| matches!(s, Seg2::Arc { .. }) && s.distance_to(point) <= tol)?;
    let t = arc.closest_param(point);
    // At a seam one interval is empty. Nearby contacts need the actual parameter,
    // since split_at would move the endpoint away from the tangent wall.
    let run = (t < 1.0)
        .then(|| seg_piece(arc, t, 1.0))
        .into_iter()
        .chain(path.segs.iter().cycle().skip(i + 1).take(path.segs.len() - 1).copied())
        .chain((t > 0.0).then(|| seg_piece(arc, 0.0, t)));
    let mut kept = Vec::new();
    let mut met = false;
    for mut seg in run {
        if !met {
            let hit = if seg.start().y.abs() <= tol {
                Some(0.0)
            } else if let Some(&cut) = line_crossings(&seg, Vec2::ZERO, Vec2::Y).first() {
                Some(cut)
            } else if let Seg2::Arc { center, radius, .. } = seg {
                // A plane just touching the bottom has no transverse crossing.
                let bottom = Vec2::new(center.x, 0.0);
                ((center.y - radius).abs() <= tol && seg.distance_to(bottom) <= tol).then(|| seg.closest_param(bottom))
            } else {
                None
            };
            let Some(cut) = hit else { continue };
            met = true;
            if cut >= 1.0 {
                continue;
            }
            seg = seg_piece(&seg, cut, 1.0);
        }
        // A flat bottom and its extension make a single face.
        if kept.is_empty() && matches!(seg, Seg2::Line { a, b } if a.y.abs() <= tol && b.y.abs() <= tol) {
            continue;
        }
        if seg_length(&seg) > tol {
            kept.push(seg);
        }
    }
    let join = kept.first()?.start();
    if join.y.abs() > tol || join.distance(foot) <= tol {
        return None;
    }
    kept.push(Seg2::Line { a: point, b: foot });
    kept.push(Seg2::Line { a: foot, b: join });
    let result = Loop2 { segs: kept };
    Some(if right { result.reversed() } else { result })
}

/// Fill one or both external flanks. Keep every hole as drawn.
pub fn fill(region: &mut Region2, selected: &[Contact], tol: f64) -> Result<(), &'static str> {
    if selected.is_empty() {
        return Err("No reflect line on the picked round lies above the neutral plane.");
    }
    let mut outer = region.outer.clone();
    for &contact in selected {
        outer = flank(&outer, contact, tol).ok_or("The neutral plane must reach the part below the reflect line and leave room for the fill.")?;
    }
    let area = outer.signed_area();
    if !area.is_finite() || area <= region.outer.signed_area() {
        return Err("The tangent walls would add no material.");
    }
    region.outer = outer;
    Ok(())
}

/// Half a disk for a sphere, a full off-axis disk for a ring torus.
/// The same tangent construction sweeps out cones instead of planes.
pub fn meridian(
    neutral: &Plane,
    d: Vec3,
    center: Vec3,
    ring: Option<(Vec3, f64)>,
    radius: f64,
    angle: f64,
    tol: f64,
) -> Result<(Plane, Region2), &'static str> {
    let height = (center - neutral.origin).dot(d);
    let plane = Plane::new(center - d * height, neutral.x, d).ok_or("Invalid tangent draft plane.")?;
    let c = Vec2::new(ring.map_or(0.0, |(_, r)| r), height);
    let outer = if let Some((axis, major)) = ring {
        if axis.cross(d).len() > PARALLEL || major <= radius {
            return Err("Pull a ring torus along its axis for tangent draft.");
        }
        Loop2::circle(c, radius)
    } else {
        Loop2 {
            segs: vec![
                Seg2::Arc { center: c, radius, start: -FRAC_PI_2, sweep: std::f64::consts::PI },
                Seg2::Line { a: c + Vec2::Y * radius, b: c - Vec2::Y * radius },
            ],
        }
    };
    let selected = contacts(&outer, c, radius, angle, tol);
    if ring.is_some() && selected.iter().any(|p| p.foot.x <= tol) {
        return Err("The tangent draft would close the center of the ring.");
    }
    let mut region = Region2 { outer, holes: Vec::new() };
    fill(&mut region, &selected, tol)?;
    Ok((plane, region))
}

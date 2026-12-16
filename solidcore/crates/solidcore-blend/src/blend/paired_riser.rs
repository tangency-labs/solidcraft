//! Coupled circular rounds when a straight prism's riser disappears.
//!
//! This is a section event, not a retry of independent rounds: their common rail
//! replaces the riser constraint. All topology is made by the existing sweep and
//! face-copy/stitch machinery. Unsupported sections remain with the executive.

use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::eval::Frame;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec2, Vec3};
use crate::prism::profile::{gamma, Seg2};
use crate::prism::{extrude::extrude_region, measure, profile};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::{p1, p2, p3, p5, p7};
use crate::topology::topology_traverser::Marks;
use crate::topology::{edge, Brep, EdgeId, FaceId};

const OP: &str = "blend::paired_riser";

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

fn tangent(s: Seg2, at_end: bool) -> Option<Vec2> {
    let v = match s {
        Seg2::Line { a, b } => b - a,
        Seg2::Arc { start, sweep, .. } => {
            let a = start + if at_end { sweep } else { 0.0 };
            Vec2::new(-det::sin(a), det::cos(a)) * sweep.signum()
        }
        _ => return None,
    };
    let l = v.length();
    (l > 0.0).then(|| v / l)
}

fn angle(v: Vec2) -> f64 {
    det::atan2(v.y, v.x)
}

fn arc(c: Point2, r: f64, a: Point2, b: Point2, ccw: bool) -> Seg2 {
    let start = angle(a - c);
    let mut sweep = angle(b - c) - start;
    if ccw && sweep <= 0.0 {
        sweep += std::f64::consts::TAU;
    }
    if !ccw && sweep >= 0.0 {
        sweep -= std::f64::consts::TAU;
    }
    Seg2::Arc {
        center: c,
        radius: r,
        start,
        sweep,
    }
}

/// Retain a tread's bounded part; endpoints outside its extent are never extrapolated.
fn trimmed(s: Seg2, p: Point2, end: bool, error: f64) -> Option<Seg2> {
    match s {
        Seg2::Line { a, b } => {
            let v = b - a;
            let l = v.length();
            if l <= error {
                return None;
            }
            let t = (p - a).dot(v) / (l * l);
            if t <= error / l || t >= 1.0 - error / l {
                return None;
            }
            Some(if end {
                Seg2::Line { a, b: p }
            } else {
                Seg2::Line { a: p, b }
            })
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let mut d = angle(p - center) - start;
            if sweep > 0.0 {
                d = d.rem_euclid(std::f64::consts::TAU);
            } else {
                d = -(-d).rem_euclid(std::f64::consts::TAU);
            }
            if d / sweep <= 0.0
                || d / sweep >= 1.0
                || d.abs() <= error / radius
                || (sweep - d).abs() <= error / radius
            {
                return None;
            }
            Some(if end {
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: d,
                }
            } else {
                Seg2::Arc {
                    center,
                    radius,
                    start: start + d,
                    sweep: sweep - d,
                }
            })
        }
        _ => None,
    }
}

struct Pair {
    treads: [Seg2; 2],
    rounds: [Seg2; 2],
}

/// Placement policy: keep the concave round tangent to its original tread
/// and riser. Intersect the convex tread's offset with the circle of radius
/// 2r about that fixed centre. The midpoint of the centres is the common rail;
/// it need not lie on the old riser. This alone selects the S family's placement.
fn place_with_fixed_concave_round(
    before: Seg2,
    after: Seg2,
    a: Point2,
    b: Point2,
    r: f64,
    precision: f64,
) -> Option<Pair> {
    let y = b - a;
    let ta = tangent(before, true)?;
    if profile::cross2(ta, y) < 0.0 {
        place_oriented(before, after, a, b, r, precision, 1.0)
    } else {
        // The section frame follows an arbitrary axial edge direction. Reverse
        // the walk to visit the concave corner first; its material is now on
        // the right, so reflect the placement coordinates as well.
        let pair = place_oriented(
            after.reversed(),
            before.reversed(),
            b,
            a,
            r,
            precision,
            -1.0,
        )?;
        Some(Pair {
            treads: [pair.treads[1].reversed(), pair.treads[0].reversed()],
            rounds: [pair.rounds[1].reversed(), pair.rounds[0].reversed()],
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn place_oriented(
    before: Seg2,
    after: Seg2,
    a: Point2,
    b: Point2,
    r: f64,
    precision: f64,
    orientation: f64,
) -> Option<Pair> {
    let h = (b - a).length();
    if h <= precision {
        return None;
    }
    let y = (b - a) / h;
    let x = Vec2::new(y.y, -y.x) * orientation;
    let into = |p: Point2| Vec2::new((p - a).dot(x), (p - a).dot(y));
    let world = |p: Point2| a + x * p.x + y * p.y;
    let ta = tangent(before, true)?;
    let tb = tangent(after, false)?;
    // Opposite concavity, on the original sides of the riser.
    if orientation * profile::cross2(ta, y) >= 0.0 || orientation * profile::cross2(y, tb) <= 0.0 {
        return None;
    }
    let (c1, c2, p1, p2, t) = match (before, after) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => {
            if ta.dot(y).abs() > gamma(16) || tb.dot(y).abs() > gamma(16) {
                return None;
            }
            if h >= 2.0 * r - precision {
                return None;
            } // touch stays on the ordinary path
            let k = r - h / 2.0;
            let w2 = r * r - k * k;
            if w2 <= precision * r {
                return None;
            }
            let w = w2.sqrt();
            // The concave centre remains (r,r); the convex centre lies on
            // y=h-r and |C2-C1|=2r. Its left root stays on the original side.
            if r - 2.0 * w >= -precision {
                return None;
            }
            let c1 = world(Point2::new(r, r));
            let c2 = world(Point2::new(r - 2.0 * w, h - r));
            (
                c1,
                c2,
                c1 - y * r,
                c2 + y * r,
                world(Point2::new(r - w, h / 2.0)),
            )
        }
        (
            Seg2::Arc {
                center: o1,
                radius: ra,
                sweep: sa,
                ..
            },
            Seg2::Arc {
                center: o2,
                radius: rb,
                sweep: sb,
                ..
            },
        ) => {
            if orientation * sa <= 0.0
                || orientation * sb <= 0.0
                || o1.distance(o2) > precision
                || rb <= r
            {
                return None;
            }
            let o = into(o1);
            let ra_off = ra + r;
            let rb_off = rb - r;
            // Original rails on x=+r and x=-r. Only a definite overlap takes
            // this event; exact contact and unresolved rounding keep today's path.
            let q1 = ra_off * ra_off - (r - o.x) * (r - o.x);
            let q2 = rb_off * rb_off - (-r - o.x) * (-r - o.x);
            if q1 <= 0.0 || q2 <= 0.0 {
                return None;
            }
            let u = o.y + q1.sqrt();
            let v = o.y + q2.sqrt();
            // Stay away from a grazing circle/line solve: its square root has an
            // unbounded condition number there. The derivative is <=4 here.
            if q1.sqrt() < ra_off / 2.0 || q2.sqrt() < rb_off / 2.0 || u - v <= precision {
                return None;
            }
            // C1 is its ordinary circle/riser centre (x=r, y=u). For
            // |C2-O|=R2 and |C2-C1|=2r, subtract the squared equations:
            // C2=O+along*e +/- across*perp(e), e=(C1-O)/R1,
            // along=(R1²+R2²-4r²)/(2R1), across²=R2²-along².
            // Factoring the last subtraction avoids squaring a near-equal root.
            let c1_local = Point2::new(r, u);
            let e = (c1_local - o) / ra_off;
            let along = (ra_off * ra_off + rb_off * rb_off - 4.0 * r * r) / (2.0 * ra_off);
            let across2 = (rb_off - along) * (rb_off + along);
            if across2 <= precision * rb_off {
                return None;
            }
            let perp = Vec2::new(-e.y, e.x);
            let c2_local = o + e * along + perp * across2.sqrt();
            if c2_local.x >= -precision {
                return None;
            }
            let midpoint = (c1_local + c2_local) / 2.0;
            if midpoint.y <= precision || midpoint.y >= h - precision {
                return None;
            }
            let c1 = world(c1_local);
            let c2 = world(c2_local);
            let t = world(midpoint);
            let p1 = o1 + (c1 - o1) * (ra / ra_off);
            let p2 = o2 + (c2 - o2) * (rb / rb_off);
            (c1, c2, p1, p2, t)
        }
        _ => return None,
    };
    Some(Pair {
        treads: [
            trimmed(before, p1, true, precision)?,
            trimmed(after, p2, false, precision)?,
        ],
        rounds: [
            arc(c1, r, p1, t, orientation < 0.0),
            arc(c2, r, t, p2, orientation > 0.0),
        ],
    })
}

fn cap_faces(b: &Brep, axis: Vec3, angular_error: f64) -> Result<Vec<FaceId>> {
    let mut faces: Vec<_> = p1::faces(b, None)?
        .into_iter()
        .filter(|&f| {
            b.face(f)
                .ok()
                .and_then(|f| f.surface.as_ref())
                .is_some_and(|s| match s.kind() {
                    SurfaceKind::Plane(p) => {
                        p.evaluate_normal().cross(axis).length() <= angular_error
                    }
                    _ => false,
                })
        })
        .collect();
    let level = |f: &FaceId| -> f64 {
        b.face(*f)
            .ok()
            .and_then(|f| f.surface.as_ref())
            .map_or(0.0, |s| match s.kind() {
                SurfaceKind::Plane(p) => {
                    (p.is_planar().0 - crate::math::Point3::default()).dot(axis)
                }
                _ => 0.0,
            })
    };
    faces.sort_by(|a, b| level(a).total_cmp(&level(b)));
    Ok(faces)
}

fn side_face(
    k: &Kernel,
    b: &mut Brep,
    p: crate::math::Point3,
    tol: f64,
    caps: &[FaceId],
) -> Result<FaceId> {
    let mut found = None;
    for f in p1::faces(b, None)? {
        if caps.contains(&f) {
            continue;
        }
        let mut on = PointClassification::<EntityRef>::new(tol);
        point_3d_classify(
            k,
            b,
            f,
            p,
            tol,
            true,
            &mut on,
            Point3dClassifyOptions::default(),
        )?;
        if on.point_class() != PointClassType::Unknown {
            if found.is_some() {
                return Err(invalid("a section interior belongs to multiple side faces"));
            }
            found = Some(f);
        }
    }
    found.ok_or_else(|| invalid("a section side has no face"))
}

/// Couple two equal circular rounds of a certified uniform prism. `None` leaves
/// the ordinary executive, including every existing typed refusal, untouched.
/// Curved runs, unequal radii, nonconcentric curved treads and non-square planar
/// treads are not this section event.
///
/// # Errors
/// Exact sweep, face-copy, deletion and stitching failures. Installation rolls
/// back as a whole; a partially replaced body is never returned.
pub fn apply(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<Vec<FaceId>>> {
    let ([e1, e2], [r1, r2]) = (edges, radii) else {
        return Ok(None);
    };
    if r1 != r2 || !r1.is_finite() || *r1 <= 0.0 {
        return Ok(None);
    }
    if !crate::blend::fillet_executive::supported::is_radius_supported(*r1, b.tolerance()) {
        return Ok(None);
    }
    k.check_cancelled(OP)?;
    let ends = |e| -> Result<Option<[crate::math::Point3; 2]>> {
        if !matches!(
            b.edge(e)?.curve.as_ref().map(Curve::kind),
            Some(crate::curve::curve::CurveKind::Line(_))
        ) {
            return Ok(None);
        }
        let (Some(a), Some(z)) = edge::start_end_vertices(b, e)? else {
            return Ok(None);
        };
        Ok(Some([b.vertex(a)?.point, b.vertex(z)?.point]))
    };
    let (Some([a, z]), Some([c, w])) = (ends(*e1)?, ends(*e2)?) else {
        return Ok(None);
    };
    let v = z - a;
    let len = v.length();
    if len <= 0.0 {
        return Ok(None);
    }
    let n = v / len;
    let dx = (c - a) - n * (c - a).dot(n);
    if dx.length() <= 0.0 {
        return Ok(None);
    }
    let x = dx / dx.length();
    let y = n.cross(x);
    let frame = Frame {
        origin: [a.x, a.y, a.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
    };
    let Some(mut section) = measure::section(k, b, &frame) else {
        return Ok(None);
    };
    let scale = len
        + dx.length()
        + r1.abs()
        + section
            .region
            .outer
            .segs
            .iter()
            .map(|s| {
                s.start().length()
                    + match s {
                        Seg2::Arc { center, radius, .. } => center.length() + radius.abs(),
                        _ => 0.0,
                    }
            })
            .fold(0.0, f64::max);
    // Input uncertainty is the existing prism certificate, not a new modelling
    // tolerance. In the circle/line roots above, conditioning restricts the
    // derivatives to <=4: one radius error plus two coordinate-difference errors
    // give <=12 input errors, and the ordinate adds two. Two rails give <=28;
    // the two bounded riser ends add four, hence 32 certificate errors. Up to
    // 128 rounded scalar operations, amplified by <=4 in those roots, add
    // 4*gamma(128)*scale. Only an overlap beyond this propagated input bound
    // takes the coupled event; unresolved contact keeps the existing stitch.
    let precision = 32.0 * section.tolerance + 4.0 * gamma(128) * scale;
    // A split axial edge is not permission to round the whole prism.
    let c_level = profile::height(&frame, c);
    let w_level = profile::height(&frame, w);
    if section.lo.abs() > precision
        || (section.hi - len).abs() > precision
        || c_level.min(w_level).abs() > precision
        || (c_level.max(w_level) - len).abs() > precision
    {
        return Ok(None);
    }
    if (w - c).cross(n).length() > precision || ((w - c).length() - len).abs() > precision {
        return Ok(None);
    }
    let pa = profile::to_local(&frame, a);
    let pc = profile::to_local(&frame, c);
    let mut changed = None;
    {
        let lp = &mut section.region.outer;
        let count = lp.segs.len();
        if count < 3 {
            return Ok(None);
        }
        for i in 0..count {
            let Some(Seg2::Line { a, b }) = lp.segs.get(i).copied() else {
                continue;
            };
            if !((a.distance(pa) <= precision && b.distance(pc) <= precision)
                || (a.distance(pc) <= precision && b.distance(pa) <= precision))
            {
                continue;
            }
            // The neighbours around the closed loop.
            let last = count.saturating_sub(1);
            let prev = i.checked_sub(1).unwrap_or(last);
            let next = if i == last { 0 } else { i + 1 };
            let (Some(before), Some(after)) =
                (lp.segs.get(prev).copied(), lp.segs.get(next).copied())
            else {
                continue;
            };
            let Some(pair) = place_with_fixed_concave_round(before, after, a, b, *r1, precision)
            else {
                continue;
            };
            let old = [before, Seg2::Line { a, b }, after];
            let new = [
                pair.treads[0],
                pair.rounds[0],
                pair.rounds[1],
                pair.treads[1],
            ];
            // The new corner, then every other segment in loop order from the one after `next`.
            let mut out = new.to_vec();
            out.extend(
                lp.segs
                    .iter()
                    .cycle()
                    .skip(next + 1)
                    .take(count.saturating_sub(3))
                    .copied(),
            );
            if profile::loop_crosses(&out, &vec![0; out.len()], precision) {
                return Ok(None);
            }
            lp.segs = out;
            changed = Some((old, new));
            break;
        }
    }
    let Some((old, new)) = changed else {
        return Ok(None);
    };
    // Holes are kept in place. A new boundary may neither cross one nor leave
    // it outside: disjoint boundaries and one enclosed point prove containment
    // of each connected hole. Use the existing exact line/arc intersections.
    for hole in &section.region.holes {
        if profile::loops_meet(&section.region.outer.segs, &hole.segs, precision)
            || hole
                .segs
                .first()
                .and_then(|s| section.region.outer.holds(s.start()))
                != Some(true)
        {
            return Ok(None);
        }
    }

    let axis = profile::axes(&frame).3;
    // End-position uncertainty δ over a run L perturbs its unit axis by
    // <=4δ/L; gamma(32) also encloses normalisation and the cross product.
    let angular_error = 4.0 * precision / len + gamma(32);
    if angular_error >= 1.0 {
        return Ok(None);
    }
    let original_caps = cap_faces(b, axis, angular_error)?;
    if original_caps.len() != 2 {
        return Ok(None);
    }
    let level = (section.lo + section.hi) / 2.0;
    let mut removed = original_caps.clone();
    for s in old {
        removed.push(side_face(
            k,
            b,
            profile::to_world(&frame, s.point_at(0.5), level),
            section.tolerance,
            &original_caps,
        )?);
    }
    removed.sort();
    removed.dedup();
    if removed.len() != 5 {
        return Ok(None);
    }
    let mut made = extrude_region(k, &frame, &section.region, section.lo, section.hi)?;
    let new_caps = cap_faces(&made, axis, angular_error)?;
    if new_caps.len() != 2 {
        return Err(invalid("the paired section sweep has no two caps"));
    }
    let mut patch = new_caps.clone();
    for s in new {
        patch.push(side_face(
            k,
            &mut made,
            profile::to_world(&frame, s.point_at(0.5), level),
            section.tolerance,
            &new_caps,
        )?);
    }
    // Retained caps and treads inherit their source attributes. The riser is
    // consumed; blend faces are new. Unaffected faces never leave the body.
    let mut lineage = Vec::new();
    for s in [new[0], new[3]] {
        let point = profile::to_world(&frame, s.point_at(0.5), level);
        lineage.push((
            side_face(k, b, point, section.tolerance, &original_caps)?,
            side_face(k, &mut made, point, section.tolerance, &new_caps)?,
        ));
    }
    for (&old_cap, &new_cap) in original_caps.iter().zip(&new_caps) {
        lineage.push((old_cap, new_cap));
    }
    for (source, dest) in lineage {
        let attrs: Vec<_> = b
            .entity_attributes(EntityRef::Face(source))
            .into_iter()
            .map(|(_, a)| a.clone())
            .collect();
        for attr in attrs {
            made.add_attribute(EntityRef::Face(dest), attr)?;
        }
    }
    b.with_rollback(
        |b| {
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let copies = p7::copy_faces_carrying_checked(k, &mut made, &patch, b, |_, e| e)?;
            let mut state = p2::ArenaNotifyState::new(b);
            state.attributes = b.take_attributes();
            let result: Result<()> = (|| {
                let mut marks = Marks::default();
                for f in &removed {
                    p3::delete_face(
                        k,
                        b,
                        &mut state.env(None),
                        &mut marks,
                        *f,
                        p3::DeleteFaceOptions {
                            delete_edges_vertices: true,
                            ..Default::default()
                        },
                    )?;
                }
                Ok(())
            })();
            state.attributes.retain_rekeyed(&|key| {
                crate::topology::loopuse::entity_of_notify_key(key)
                    .filter(|&e| b.is_live_entity(e))
                    .map(|e| crate::topology::loopuse::notify_ref(e).key)
            })?;
            state.attributes.retain_listed();
            b.set_attributes(state.attributes);
            b.set_editing_enabled(editing);
            result?;
            p5::stitch_and_orient(k, b, &p5::StitchAndOrientOptions::default())?;
            b.refresh_cached_topology();
            if !p2::is_closed_manifold(b)? {
                return Err(invalid(
                    "the paired riser replacement is not a closed manifold",
                ));
            }
            Ok(Some(copies.into_iter().map(|(_, f)| f).collect()))
        },
        Result::is_ok,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumed_riser_placement_is_independent_of_section_walk_direction() {
        let o = Point2::new(0.0, 0.0);
        let cases = [
            (
                Seg2::Line {
                    a: Point2::new(20.0, 3.0),
                    b: Point2::new(12.0, 3.0),
                },
                Seg2::Line {
                    a: Point2::new(12.0, 4.5),
                    b: Point2::new(0.0, 4.5),
                },
            ),
            (
                arc(
                    o,
                    11.0,
                    Point2::new(11.0, 0.0),
                    Point2::new(0.0, 11.0),
                    true,
                ),
                arc(
                    o,
                    12.5,
                    Point2::new(0.0, 12.5),
                    Point2::new(-12.5, 0.0),
                    true,
                ),
            ),
        ];
        let reflect_point = |p: Point2| Point2::new(p.x, -p.y);
        let reflect = |s: Seg2| match s {
            Seg2::Line { a, b } => Seg2::Line {
                a: reflect_point(a),
                b: reflect_point(b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center: reflect_point(center),
                radius,
                start: -start,
                sweep: -sweep,
            },
            _ => unreachable!("line/arc fixtures"),
        };
        for (before, after) in cases {
            let (a, b) = (before.end(), after.start());
            let forward = place_with_fixed_concave_round(before, after, a, b, 1.0, 1e-10).unwrap();
            let backward = place_with_fixed_concave_round(
                reflect(after.reversed()),
                reflect(before.reversed()),
                reflect_point(b),
                reflect_point(a),
                1.0,
                1e-10,
            )
            .unwrap();
            for (left, right) in forward
                .treads
                .iter()
                .zip(backward.treads.iter().rev())
                .chain(forward.rounds.iter().zip(backward.rounds.iter().rev()))
            {
                for u in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    assert!(
                        left.point_at(u)
                            .distance(reflect_point(right.point_at(1.0 - u)))
                            < 1e-12
                    );
                }
            }
        }
    }
}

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

fn construction_failure(why: &'static str) -> SolidError {
    SolidError::blend(OP, crate::error::blend::BlendFailure::Defect { why })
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
) -> Result<Option<FaceId>> {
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
                return Ok(None);
            }
            found = Some(f);
        }
    }
    Ok(found)
}

/// Trace two equal circular rounds of a certified uniform prism. `None` leaves
/// the ordinary executive, including every existing typed refusal, untouched.
/// Curved runs, unequal radii, nonconcentric curved treads and non-square planar
/// treads are not this section event.
///
/// # Errors
/// Cancellation and exhausted fuel propagate; other probe failures mean no match.
pub(crate) fn trace(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<ConsumedRiser>> {
    match trace_candidate(k, b, edges, radii) {
        Err(error) if !error.is_cancelled() => Ok(None),
        result => result,
    }
}

fn trace_candidate(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<ConsumedRiser>> {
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
    let section = measure::section_for_paired_riser(k, b, &frame);
    k.check_cancelled(OP)?;
    let Some(mut section) = section else {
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
        let Some(face) = side_face(
            k,
            b,
            profile::to_world(&frame, s.point_at(0.5), level),
            section.tolerance,
            &original_caps,
        )?
        else {
            return Ok(None);
        };
        removed.push(face);
    }
    let mut sources = Vec::new();
    for s in [new[0], new[3]] {
        let Some(face) = side_face(
            k,
            b,
            profile::to_world(&frame, s.point_at(0.5), level),
            section.tolerance,
            &original_caps,
        )?
        else {
            return Ok(None);
        };
        sources.push(face);
    }
    removed.sort();
    removed.dedup();
    if removed.len() != 5 {
        return Ok(None);
    }
    Ok(Some(ConsumedRiser {
        frame,
        section,
        axis,
        angular_error,
        original_caps,
        removed,
        sources,
        new,
        level,
        radius: *r1,
    }))
}

/// A consumed-face trace event. Tracing does not modify the target; the session
/// installs the event in its ordinary filleting stage.
#[derive(Debug)]
pub(crate) struct ConsumedRiser {
    frame: Frame,
    section: measure::PrismSection,
    axis: Vec3,
    angular_error: f64,
    original_caps: Vec<FaceId>,
    removed: Vec<FaceId>,
    sources: Vec<FaceId>,
    new: [Seg2; 4],
    level: f64,
    radius: f64,
}

impl ConsumedRiser {
    pub(crate) fn install(self, k: &mut Kernel, b: &mut Brep) -> Result<Vec<FaceId>> {
        self.install_constructed(k, b).map_err(|error| {
            if error.is_unported_or_cancelled() {
                error
            } else {
                crate::error::Failure::new(
                    OP,
                    crate::error::blend::BlendFailure::Defect {
                        why: "the consumed-riser construction failed",
                    },
                )
                .caused_by(error)
                .into_error()
            }
        })
    }

    fn install_constructed(self, k: &mut Kernel, b: &mut Brep) -> Result<Vec<FaceId>> {
        let Self {
            frame,
            section,
            axis,
            angular_error,
            original_caps,
            removed,
            sources,
            new,
            level,
            radius,
        } = self;
        let mut made = extrude_region(k, &frame, &section.region, section.lo, section.hi)?;
        let new_caps = cap_faces(&made, axis, angular_error)?;
        if new_caps.len() != 2 {
            return Err(construction_failure(
                "the paired section sweep has no two caps",
            ));
        }
        let mut patch = new_caps.clone();
        for s in new {
            patch.push(
                side_face(
                    k,
                    &mut made,
                    profile::to_world(&frame, s.point_at(0.5), level),
                    section.tolerance,
                    &new_caps,
                )?
                .ok_or_else(|| {
                    construction_failure("a generated section side has no unique face")
                })?,
            );
        }
        // Retained caps and treads inherit their source attributes. The riser is
        // consumed; blend faces are new. Unaffected faces never leave the body.
        let mut lineage = Vec::new();
        for (source, s) in sources.into_iter().zip([new[0], new[3]]) {
            let point = profile::to_world(&frame, s.point_at(0.5), level);
            lineage.push((
                source,
                side_face(k, &mut made, point, section.tolerance, &new_caps)?
                    .ok_or_else(|| construction_failure("a generated tread has no unique face"))?,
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
        // Each surviving round is defined by its tread and the other round. The
        // common rail replaces the consumed riser's constraint: |C1-C2| = 2r.
        // Copy both analytic supports before attaching definitions, avoiding nesting.
        let mut definitions = Vec::new();
        for (round_index, tread_index, other_index, segment, toe) in [
            (3, 2, 4, new[1], new[1].start()),
            (4, 5, 3, new[2], new[2].end()),
        ] {
            let (Some(&round_face), Some(&tread_face), Some(&other_face)) = (
                patch.get(round_index),
                patch.get(tread_index),
                patch.get(other_index),
            ) else {
                return Err(construction_failure(
                    "the paired patch lost a round or support",
                ));
            };
            let Seg2::Arc { center, .. } = segment else {
                return Err(construction_failure("a paired round is not circular"));
            };
            let centre = profile::to_world(&frame, center, level);
            let mut supports = Vec::new();
            let mut uv = [Point2::default(); 2];
            let mut offsets = [0.0; 2];
            for ((face, contact), (uv, offset)) in [(tread_face, toe), (other_face, new[1].end())]
                .into_iter()
                .zip(uv.iter_mut().zip(&mut offsets))
            {
                let face = made.face(face)?;
                let surface = face.surface.as_ref().ok_or_else(|| {
                    construction_failure("a generated round support has no surface")
                })?;
                let point = profile::to_world(&frame, contact, level);
                let dropped = surface.drop_point::<crate::surface::surface::p4::NoObject>(
                    k,
                    point,
                    &face.uv_domain,
                    &crate::surface::surface::p5::DropPointOptions::default(),
                )?;
                if !dropped.success {
                    return Err(construction_failure(
                        "a paired rail cannot be placed on its support",
                    ));
                }
                *uv = dropped.result_uv;
                let normal = surface.evaluate_normal(
                    k,
                    *uv,
                    crate::nurbs::knots::Side::Left,
                    crate::nurbs::knots::Side::Left,
                )?;
                *offset = (centre - point).dot(normal);
                supports.push(surface.copy(k)?);
            }
            let [a, b] = supports.as_slice() else {
                return Err(construction_failure("a paired round lost its supports"));
            };
            let definition = crate::surface::procedural_blend::exact::ExactRound::create(
                k,
                crate::surface::procedural_blend::exact::ExactClass::Line,
                [a, b],
                radius,
                None,
                crate::blend::fillet_exact::ClassInputs {
                    uv,
                    offsets,
                    centre,
                    tol: made.tolerance(),
                    ball_on_collapsed: false,
                    radii_can_change: false,
                },
            )?;
            let surface = made
                .face(round_face)?
                .surface
                .as_ref()
                .ok_or_else(|| construction_failure("a generated round has no surface"))?;
            definition.recertify(k, surface)?;
            definitions.push((round_face, definition));
        }
        for (face, definition) in definitions {
            made.face_mut(face)?
                .surface
                .as_mut()
                .ok_or_else(|| construction_failure("a generated round has no surface"))?
                .set_exact_round(Some(definition));
        }
        b.with_rollback(
            |b| {
                let editing = b.editing_enabled();
                b.set_editing_enabled(true);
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
                // Open the old shell before copying the replacement: its boundary
                // vertices must belong to the infinite region used by the copy.
                let copies = p7::copy_faces_carrying_checked(k, &mut made, &patch, b, |_, e| e)?;
                p5::stitch_and_orient(k, b, &p5::StitchAndOrientOptions::default())?;
                b.refresh_cached_topology();
                if !p2::is_closed_manifold(b)? {
                    return Err(construction_failure(
                        "the paired riser replacement is not a closed manifold",
                    ));
                }
                Ok(copies
                    .into_iter()
                    .filter_map(|(source, face)| {
                        patch
                            .iter()
                            .position(|f| *f == source)
                            .is_some_and(|i| i == 3 || i == 4)
                            .then_some(face)
                    })
                    .collect())
            },
            Result::is_ok,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Kernel, Brep, Vec<EdgeId>) {
        use crate::prism::profile::{Loop2, Region2};
        let mut k = Kernel {
            blend_face_log: Some(crate::blend::definition_check::BlendFaceLog::default()),
            ..Kernel::default()
        };
        let frame = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let points = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 3.0),
            (12.0, 3.0),
            (12.0, 4.5),
            (0.0, 4.5),
        ];
        let vertices: Vec<_> = points.into_iter().map(|(x, y)| Point2::new(x, y)).collect();
        let region = Region2 {
            outer: Loop2 {
                segs: vertices
                    .iter()
                    .zip(vertices.iter().cycle().skip(1))
                    .map(|(&a, &b)| Seg2::Line { a, b })
                    .collect(),
            },
            holes: Vec::new(),
        };
        let body = extrude_region(&mut k, &frame, &region, 0.0, 10.0).unwrap();
        let edges: Vec<_> = p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let (Some(a), Some(z)) = edge::start_end_vertices(&body, e).unwrap() else {
                    return false;
                };
                let a = body.vertex(a).unwrap().point;
                let z = body.vertex(z).unwrap().point;
                (a.x - 12.0).abs() < 1e-10
                    && (a.z - z.z).abs() > 9.0
                    && ((a.y - 3.0).abs() < 1e-10 || (a.y - 4.5).abs() < 1e-10)
            })
            .collect();
        assert_eq!(edges.len(), 2);
        (k, body, edges)
    }

    #[test]
    fn paired_riser_large_non_prism_traces_riser_once() {
        use crate::blend::fillet_executive::session::FilletSession;
        use crate::prism::profile::{Loop2, Region2};
        let mut k = Kernel::default();
        let points: Vec<_> = (0..64)
            .map(|i| {
                let angle = f64::from(i) * std::f64::consts::TAU / 64.0;
                Point2::new(20.0 * det::cos(angle), 20.0 * det::sin(angle))
            })
            .collect();
        let region = Region2 {
            outer: Loop2 {
                segs: points
                    .iter()
                    .zip(points.iter().cycle().skip(1))
                    .map(|(&a, &b)| Seg2::Line { a, b })
                    .collect(),
            },
            holes: Vec::new(),
        };
        let frame = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let prism = extrude_region(&mut k, &frame, &region, 0.0, 10.0).unwrap();
        // A spherical cavity destroys the uniform-prism certificate while leaving
        // all 64 outer straight edges and their planar supports intact.
        let ball = crate::primitive::api_primitives::create_sphere(
            &mut k,
            crate::math::Point3::new(0.0, 0.0, 5.0),
            0.5,
        )
        .unwrap();
        let mut body = crate::boolean::api_brep::boolean_difference(&mut k, prism, ball).unwrap();
        assert!(p1::faces(&body, None).unwrap().len() > 64);
        let edges: Vec<_> = p1::edges(&body, None)
            .unwrap()
            .into_iter()
            .filter(|&e| {
                let (Some(a), Some(b)) = edge::start_end_vertices(&body, e).unwrap() else {
                    return false;
                };
                let a = body.vertex(a).unwrap().point;
                let b = body.vertex(b).unwrap().point;
                (a.z - b.z).abs() > 9.0
            })
            .take(2)
            .collect();
        assert_eq!(edges.len(), 2);
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, 0.1, 1, 1, 0.5)
            .unwrap();
        let start = std::time::Instant::now();
        let result = session.consume_riser(&mut k);
        println!(
            "large non-prism fillet wall time: {:?} ({result:?})",
            start.elapsed()
        );
        println!(
            "large non-prism trace time: {:?}; calls: {}",
            session
                .riser_trace_times
                .iter()
                .sum::<std::time::Duration>(),
            session.riser_trace_times.len()
        );
        assert_eq!(session.riser_trace_times.len(), 1);
    }

    #[test]
    fn paired_riser_probe_errors_leave_the_ordinary_path_available() {
        let (k, mut body, edges) = fixture();
        let stale = edges[0];
        let mut empty = Brep::default();
        assert!(trace(&k, &mut empty, &[stale, stale], &[1.0, 1.0])
            .unwrap()
            .is_none());
        assert!(trace(&k, &mut body, &edges, &[1.0, 1.0]).unwrap().is_some());
    }

    #[test]
    fn paired_riser_failed_install_runs_ordinary_corners() {
        use crate::blend::fillet_executive::session::FilletSession;
        let (mut ordinary_k, mut ordinary_body, ordinary_edges) = fixture();
        let ordinary = {
            let mut session = FilletSession::new(&mut ordinary_k, &mut ordinary_body).unwrap();
            session
                .prepare_constant_radius_edges(&mut ordinary_k, &ordinary_edges, 1.0, 1, 1, 0.5)
                .unwrap();
            session.test_riser_event(None);
            session
                .create_corners(&ordinary_k, None)
                .and_then(|()| session.do_filleting(&mut ordinary_k, None))
        };
        let (mut k, mut body, edges) = fixture();
        let mut broken = trace(&k, &mut body, &edges, &[1.0, 1.0]).unwrap().unwrap();
        broken.section.hi = broken.section.lo;
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, 1.0, 1, 1, 0.5)
            .unwrap();
        session.test_riser_event(Some(broken));
        session.create_corners(&k, None).unwrap();
        let result = session.do_filleting(&mut k, None);
        assert_eq!(result.is_ok(), ordinary.is_ok());
        // The ordinary path must have been entered, even when it too refuses.
        assert!(session.test_ordinary_corners_entered());
        if let Err(error) = result {
            let ordinary_error = ordinary.unwrap_err();
            assert_eq!(error.kind(), ordinary_error.kind());
            assert_eq!(error.blend_failure(), ordinary_error.blend_failure());
        }
    }

    #[test]
    fn paired_riser_failed_install_cannot_report_an_ordinary_success_as_a_pair() {
        use crate::blend::fillet_executive::session::FilletSession;
        let (mut k, mut body, edges) = fixture();
        let mut broken = trace(&k, &mut body, &edges, &[1.0, 1.0]).unwrap().unwrap();
        broken.section.hi = broken.section.lo;
        let mut session = FilletSession::new(&mut k, &mut body).unwrap();
        // These small, disjoint ordinary rounds fit. Their successful fallback
        // must not masquerade as an installed paired-riser construction.
        session
            .prepare_constant_radius_edges(&mut k, &edges, 0.1, 1, 1, 0.5)
            .unwrap();
        session.test_riser_event(Some(broken));
        let error = session.consume_riser(&mut k).unwrap_err();
        assert!(matches!(
            error.blend_failure(),
            Some(crate::error::blend::BlendFailure::Defect { .. })
        ));
        assert!(session.test_ordinary_corners_entered());
    }

    /// The 1.5 mm riser is consumed by two unit rounds (2r > h).
    /// Exactly two definitions and two ledger faces follow from the two arcs,
    /// while the two caps and retained treads are ordinary prism faces.
    #[test]
    fn fillet_session_records_consumed_riser_definitions() {
        use crate::blend::fillet_executive::session::FilletSession;
        let (mut k, mut body, edges) = fixture();
        // Unequal rounds are not this shared-rail event and leave the ordinary
        // executive available; probing applicability must not consume topology.
        let count = p1::faces(&body, None).unwrap().len();
        assert!(trace(&k, &mut body, &edges, &[1.0, 0.5]).unwrap().is_none());
        assert_eq!(p1::faces(&body, None).unwrap().len(), count);
        // Simulate a generated sweep losing its axial interval. This is a
        // construction defect, even though the sweep's argument check is invalid input.
        let mut broken = trace(&k, &mut body, &edges, &[1.0, 1.0]).unwrap().unwrap();
        broken.section.hi = broken.section.lo;
        let failure = broken.install(&mut k, &mut body).unwrap_err();
        assert!(matches!(
            failure.blend_failure(),
            Some(crate::error::blend::BlendFailure::Defect { .. })
        ));
        assert_eq!(p1::faces(&body, None).unwrap().len(), count);
        {
            let mut session = FilletSession::new(&mut k, &mut body).unwrap();
            session
                .prepare_constant_radius_edges(&mut k, &edges, 1.0, 1, 1, 0.5)
                .unwrap();
            assert!(session.consume_riser(&mut k).unwrap());
        }
        assert!(p2::is_closed_manifold(&body).unwrap());
        let log = k.blend_face_log.as_ref().unwrap();
        assert_eq!(log.sessions.len(), 1);
        assert_eq!(log.sessions[0].len(), 2);
        for made in &log.sessions[0] {
            assert_eq!(
                made.kind,
                crate::blend::definition_check::BlendFaceKind::ExactRound
            );
            let surface = body.face(made.face).unwrap().surface.as_ref().unwrap();
            let crate::surface::procedural_blend::BlendRef::Exact {
                round: definition, ..
            } = surface.procedural_blend().unwrap()
            else {
                panic!("a paired round must retain its procedural definition");
            };
            definition.recertify(&k, surface).unwrap();
        }
    }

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

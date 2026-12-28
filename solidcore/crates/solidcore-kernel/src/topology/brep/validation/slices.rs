//! (not upstream) Whether a solid passes through itself where planes cut it.
//!
//! [`super::crossing::first_crossing`] finds an edge that runs through a face. Two walls can also
//! pass through each other with no edge in the other: along a curve that closes inside both, or
//! where they meet in two edges and swap sides between them. A plane across them shows both
//! ([`crosses_between`]): the exact curves in which it cuts the faces
//! ([`create_planar_section_curves`]) either cross, or run the wrong way round, so that a line in
//! the plane does not enter and leave the solid in turn. That is every winding other than 0 and 1.
//!
//! The planes are samples: a crossing that lies wholly between two of them is not found, nor one
//! at under [`super::crossing::MIN_CROSSING_ANGLE_DEG`] that turns nothing round. What is found is a crossing: a
//! line whose count is in doubt (it meets a face along a tangent, passes within the tolerance of an
//! edge, or through two walls within [`LEAST_DEPTH`]) says nothing. No recursion.

use super::crossing::{face_box, min_crossing_sin};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::intersect::api_intersectors::curve_contacts;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::knots::Side;
use crate::prism::measure::outward_is_natural;
use crate::query::api_queries::face_parameters_at_point;
use crate::topology::brep::planar_section::{
    create_planar_section_curves, PlanarSectionOptions, SectionOutputs,
};
use crate::topology::edge;
use crate::topology::face::p2 as fp2;
use crate::topology::{Brep, FaceId};

const OP: &str = "topology::brep::validation::slices";

/// Where along each curve of a cut a line is sent through it, as fractions of its interval.
const LINES: [f64; 3] = [0.5, 0.21, 0.83];

/// The depth, in mm, up to which one wall may lie in another and not count: two walls that meet
/// at a sharp edge can cross again a hair from it, each true to the edge within its tolerance.
const LEAST_DEPTH: f64 = 1e-3;

/// The cosine between a line and a face's normal up to which the line is taken to meet the face
/// along a tangent. A wall that lies nearly in the plane of the cut is told: how far off the line
/// may meet it, the tolerance over this cosine, is reckoned with ([`in_turn`]).
const LEAST_LEAVING: f64 = 1e-3;

/// Into how many pieces a curve is parted to be met with itself.
const PARTS: u32 = 6;

/// Into how many pieces an edge is parted to find where it turns back ([`with_turns`]): one that
/// turns twice in a piece has its farthest turn found.
const TURN_PARTS: u32 = 32;

/// The sine under which two planes' normals are parallel.
const PARALLEL_SIN: f64 = 1e-9;

/// A curve in which a plane cuts a face.
struct Cut {
    face: FaceId,
    curve: Curve,
    interval: Extent1d,
    ends: [Point3; 2],
}

/// Whether the solid `b` passes through itself at one of the planes between each two neighbours
/// of `planes` (each a point and a normal): `count` of them, from the one's place to the other's.
/// Between parallel planes the places where an edge of `b` turns back count as planes too: a wall
/// that turns back lies over itself only between them, which may be a small part of the way, or
/// past the last plane. Nothing is written on `b`: the cuts are made on a copy.
///
/// # Errors
///
/// A cancellation; those of copying the body, of its cuts and of meeting their curves.
pub fn crosses_between(
    k: &Kernel,
    b: &Brep,
    planes: &[(Point3, Vec3)],
    count: u32,
) -> Result<bool> {
    let mut scratch = b.clone_for_trial_keeping_definitions()?;
    let planes = with_turns(k, b, planes)?;
    // Longer than the solid; not told of a face with no box, and then no line is sent.
    let mut bounds = Some(Extent3d::new());
    for &face in b.face_list() {
        let x = face_box(k, b, face)?;
        bounds = bounds.zip(x).map(|(all, x)| all.union(&x));
    }
    let far = bounds.map(|x| (x.max() - x.min()).length() + 1.0);
    for pair in planes.windows(2) {
        let [(p, n), (q, m)] = *pair else { continue };
        for i in 0..count {
            k.check_cancelled(OP)?;
            let f = (f64::from(i) + 0.5) / f64::from(count);
            let normal = (n + (m - n) * f).unitize()?;
            if crosses_in(k, &mut scratch, p + (q - p) * f, normal, far)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `planes` with unit normals on one side; when they are parallel, in order along their normal
/// and with a plane where each edge of `b` turns back along it.
fn with_turns(k: &Kernel, b: &Brep, planes: &[(Point3, Vec3)]) -> Result<Vec<(Point3, Vec3)>> {
    let mut out: Vec<(Point3, Vec3)> = Vec::new();
    for (p, n) in planes {
        let n = n.unitize()?;
        let n = match out.last() {
            Some((_, before)) if before.dot(n) < 0.0 => -n,
            _ => n,
        };
        out.push((*p, n));
    }
    let Some(&(from, n)) = out.first() else {
        return Ok(out);
    };
    if out.iter().any(|(_, m)| n.cross(*m).length() > PARALLEL_SIN) {
        return Ok(out);
    }
    let tol = b.tolerance();
    let height = |p: Point3| (p - from).dot(n);
    for &e in b.edge_list() {
        let Some(c) = edge::curve(b, e)? else {
            continue;
        };
        let over = edge::interval(b, e)?;
        let at = |i: u32| over.min() + over.length() * (f64::from(i) / f64::from(TURN_PARTS));
        for i in 0..TURN_PARTS {
            let part = Extent1d::from_min_max(at(i), at(i + 1));
            let [low, high] = c.directional_ends(k, &part, n)?;
            let ends = [at(i), at(i + 1)].map(|t| c.evaluate_point(k, t).map(height));
            let [x, y] = ends;
            let (x, y) = (x?, y?);
            for h in [height(low), height(high)] {
                if (h - x).abs() > tol && (h - y).abs() > tol {
                    out.push((from + n * h, n));
                }
            }
        }
    }
    out.sort_by(|(p, _), (q, _)| height(*p).total_cmp(&height(*q)));
    out.dedup_by(|(p, _), (q, _)| (height(*p) - height(*q)).abs() <= 2.0 * tol);
    Ok(out)
}

/// [`crosses_between`] at the one plane through `at` with the unit normal `normal`; `far` is
/// a length past the solid's.
fn crosses_in(
    k: &Kernel,
    b: &mut Brep,
    at: Point3,
    normal: Vec3,
    far: Option<f64>,
) -> Result<bool> {
    let opts = PlanarSectionOptions {
        outputs: SectionOutputs {
            curves_3d: true,
            faces: true,
            ..SectionOutputs::default()
        },
        ..PlanarSectionOptions::default()
    };
    let section = create_planar_section_curves(k, b, at, normal, &opts)?;
    let mut cuts = Vec::new();
    let mut tol = b.tolerance();
    let curves = section.curves_3d.unwrap_or_default();
    for (curve, face) in curves.into_iter().zip(section.faces.unwrap_or_default()) {
        let interval = curve.natural_interval();
        let ends = [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ];
        tol = tol.max(fp2::tolerance(b, face)?);
        cuts.push(Cut {
            face,
            curve,
            interval,
            ends,
        });
    }
    let depth = tol.max(LEAST_DEPTH);
    for (i, a) in cuts.iter().enumerate() {
        if meets_itself(k, a, tol, depth)? {
            return Ok(true);
        }
        for c in cuts.iter().skip(i + 1) {
            if crosses(k, (a, &a.interval), (c, &c.interval), None, tol, depth)? {
                return Ok(true);
            }
        }
    }
    let Some(far) = far else {
        return Ok(false);
    };
    for a in &cuts {
        for f in LINES {
            if !in_turn(k, b, &cuts, (a, f), (normal, far), tol, depth)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the curves of `a` and `c`, over the intervals given, cross at more than the least
/// angle told and deeper than `depth`: back from the crossing to `shared`, or an end of either
/// cut, where they may meet, they part by about a quarter of its distance times the sine.
fn crosses(
    k: &Kernel,
    (a, over_a): (&Cut, &Extent1d),
    (c, over_c): (&Cut, &Extent1d),
    shared: Option<Point3>,
    tol: f64,
    depth: f64,
) -> Result<bool> {
    let met = curve_contacts(k, &a.curve, over_a, &c.curve, over_c, tol)?;
    for (s, t) in met.points {
        let (Some(u), Some(v)) = (tangent(k, &a.curve, s)?, tangent(k, &c.curve, t)?) else {
            continue;
        };
        let sin = u.cross(v).length();
        if sin <= min_crossing_sin() {
            continue;
        }
        let p = a.curve.evaluate_point(k, s)?;
        let mut meets = a.ends.iter().chain(&c.ends).chain(&shared);
        if meets.all(|e| e.distance(p) * sin > 4.0 * depth) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the curve of `a` crosses itself: it is parted, and the parts are met with each other.
/// A place two parts share is met at one parameter of the curve, or at the ends of a closed one.
fn meets_itself(k: &Kernel, a: &Cut, tol: f64, depth: f64) -> Result<bool> {
    let (lo, long) = (a.interval.min(), a.interval.length());
    let at = |i: u32| lo + long * (f64::from(i) / f64::from(PARTS));
    let part = |i: u32| Extent1d::from_min_max(at(i), at(i + 1));
    for i in 0..PARTS {
        for j in i + 1..PARTS {
            let shared = if j == i + 1 {
                Some(a.curve.evaluate_point(k, at(j))?)
            } else {
                None
            };
            if crosses(k, (a, &part(i)), (a, &part(j)), shared, tol, depth)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether the line in the plane of `normal`, square to the curve of `a` at the fraction `f` of
/// its interval, enters and leaves the solid in turn; also where that is in doubt (module docs).
fn in_turn(
    k: &Kernel,
    b: &mut Brep,
    cuts: &[Cut],
    (a, f): (&Cut, f64),
    (normal, far): (Vec3, f64),
    tol: f64,
    depth: f64,
) -> Result<bool> {
    // A line this near an end of a curve may be counted for either of the two that meet there.
    let reach = 4.0 * tol / min_crossing_sin();
    let t = a.interval.min() + a.interval.length() * f;
    let p = a.curve.evaluate_point(k, t)?;
    let Some(along) = tangent(k, &a.curve, t)? else {
        return Ok(true);
    };
    let Ok(d) = normal.cross(along).unitize() else {
        return Ok(true);
    };
    let far = d * far;
    let line = Curve::from(Line::from_points(p - far, p + far, 3));
    let over = line.natural_interval();
    // Where the line meets a face, whether it leaves the solid there, and how far off that may be.
    let mut hits: Vec<(f64, bool, f64)> = Vec::new();
    for c in cuts {
        let met = curve_contacts(k, &line, &over, &c.curve, &c.interval, tol)?;
        if !met.stretches.is_empty() {
            return Ok(true);
        }
        for (_, t) in met.points {
            let q = c.curve.evaluate_point(k, t)?;
            if c.ends.iter().any(|e| e.distance(q) <= reach)
                && c.ends[0].distance(c.ends[1]) > reach
            {
                return Ok(true);
            }
            let Some(out) = outward(k, b, c.face, q, tol)? else {
                return Ok(true);
            };
            let leaves = out.dot(d);
            if leaves.abs() <= LEAST_LEAVING {
                return Ok(true);
            }
            hits.push(((q - p).dot(d), leaves > 0.0, tol / leaves.abs()));
        }
    }
    hits.sort_by(|x, y| x.0.total_cmp(&y.0));
    // A closed curve's seam is met at both its ends.
    hits.dedup_by(|x, y| (x.0 - y.0).abs() <= reach && x.1 == y.1);
    if hits.len() % 2 != 0
        || hits
            .windows(2)
            .any(|w| matches!(w, [x, y] if y.0 - x.0 <= depth.max(x.2 + y.2)))
    {
        return Ok(true);
    }
    Ok(hits
        .iter()
        .enumerate()
        .all(|(i, (_, leaves, _))| *leaves == (i % 2 != 0)))
}

/// The unit normal out of the solid of face `f` at `at`; `None` where it is not told.
fn outward(k: &Kernel, b: &mut Brep, f: FaceId, at: Point3, tol: f64) -> Result<Option<Vec3>> {
    let Some(uv) = face_parameters_at_point(k, b, f, at, 4.0 * tol)? else {
        return Ok(None);
    };
    let (Some(natural), Some(surface)) = (outward_is_natural(b, f), fp2::surface(b, f)?) else {
        return Ok(None);
    };
    let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    Ok(n.unitize().ok().map(|n| if natural { n } else { -n }))
}

/// The unit tangent of `c` at `t`; `None` where it has none.
fn tangent(k: &Kernel, c: &Curve, t: f64) -> Result<Option<Vec3>> {
    let d = c.evaluate(k, t, 1, false, true)?;
    Ok(d.get(1).and_then(|d| d.unitize().ok()))
}

#[cfg(test)]
mod tests {
    use super::crosses_between;
    use crate::boolean::apart::finish_side_by_side_tail;
    use crate::boolean::merge::p3::combine_brep;
    use crate::kernel::Kernel;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::create_box;
    use crate::topology::brep::validation::crossing::first_crossing;
    use crate::topology::Brep;

    /// The box of side 10 at the origin and the box of side `side` at `at`, put into one body
    /// side by side with no intersection step.
    fn boxes(k: &mut Kernel, at: f64, side: f64) -> Brep {
        let mut a = create_box(k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let b = create_box(k, Vec3::new(at, at, at), side, side, side).unwrap();
        combine_brep(k, &mut a, &b, None, None, true).unwrap();
        finish_side_by_side_tail(k, &mut a).unwrap();
        a
    }

    /// Cut level, and at a slant: one box, and two apart, are sound; two that overlap cross; and
    /// so do one box inside the other, both with their faces outward, which no edge shows: a line
    /// through them enters twice before it leaves.
    #[test]
    fn solids_through_each_other_are_told_by_their_slices() {
        let mut k = Kernel::default();
        let level = [(Vec3::ZERO, Vec3::Z), (Vec3::new(0.0, 0.0, 10.0), Vec3::Z)];
        let slant = [
            (Vec3::ZERO, Vec3::Z),
            (Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.3, 0.1, -1.0)),
        ];
        let one = create_box(&mut k, Vec3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let apart = boxes(&mut k, 20.0, 10.0);
        let over = boxes(&mut k, 5.0, 10.0);
        let within = boxes(&mut k, 3.0, 4.0);
        assert_eq!(first_crossing(&k, &within).unwrap(), None);
        for planes in [level, slant] {
            assert!(!crosses_between(&k, &one, &planes, 5).unwrap());
            assert!(!crosses_between(&k, &apart, &planes, 5).unwrap());
            assert!(crosses_between(&k, &over, &planes, 5).unwrap());
            assert!(crosses_between(&k, &within, &planes, 5).unwrap());
        }
    }
}

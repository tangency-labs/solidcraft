//! A chamfer's offsets on faces that bend in the section: the offsets `r_1`, `r_2`
//! whose point has its feet at the asked setbacks, each the straight line from the edge to its
//! foot on the face's own curve, in the plane square to the edge.
//!
//! [`ChamferDefinition::offsets`](crate::surface::procedural_blend::chamfer::ChamferDefinition)
//! reads the sizes on two straight sections, so a face that bends in the plane square to the
//! edge (a sphere meeting a cylinder, a cylinder meeting a plane along its axis) puts the
//! feet of those offsets at the wrong distances. Here each support is the circle of its normal
//! curvature at the edge, which is the section itself only where the section is a circle or a
//! line (the caller decides that from the faces' kinds), a setback is the straight distance from
//! the edge to its foot on it (a chord of the circle: the foot is `2 asin(kappa d / 2) / kappa`
//! of arc round from the edge), as a drawing dimensions it, and an angle is the angle between the chamfer's line and the tangent of the face the
//! distance is on at that distance's foot. The feet are `F_i = C_i(d_i)` with the offsets'
//! point `P = F_i + r_i m_i(d_i)`, `m_i` the circle's normal towards its centre; two
//! equations for two offsets, solved exactly.
//!
//! Sizes with no chamfer on that section (an angle's line that misses the other face, distances
//! whose feet leave the wedge, a chord longer than the faces allow, offsets whose setbacks on the
//! straight section fold at the wedge) give [`Section::NoChamfer`]. For a fixed angle the
//! distance that fits is then limited by the same section ([`angle_limit`]).
//!
//! A cone's section square to an edge is no circle, and it changes along the edge as the cone
//! narrows. Beside a flat its two distances are measured on that section itself, at the one
//! station the caller names ([`beside_a_cone`]).
//!
//! Not upstream (solidcore's). Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

const OP: &str = "blend::chamfer_section";

/// A support's curvature in the section below which the face counts as straight there.
pub(crate) const STRAIGHT: f64 = 1e-12;

type V = [f64; 2];

/// Why a setback has no foot: the face's circle is not that far across.
const LONGER_THAN_ACROSS: SectionFailure =
    SectionFailure::MissingFoot("a setback is longer than the face's curve is across");

/// Whether a section lacks a foot or its two feet give no usable offsets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SectionFailure {
    MissingFoot(&'static str),
    Offsets(&'static str),
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// What the exact section gives for a chamfer's sizes ([`offsets`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Section {
    /// The offsets `r_1`, `r_2` of the chamfer, the first along support 1.
    Fits([f64; 2]),
    /// No chamfer of these sizes on the section, and why.
    NoChamfer(SectionFailure),
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: V, b: V) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: V, s: f64) -> V {
    [a[0] * s, a[1] * s]
}

/// One support in the section plane: the edge at the origin, `t` the unit direction into the
/// face, `m` the unit direction towards the other face, `kappa` how far the face bends
/// towards `m` (1/length, negative away from it).
#[derive(Clone, Copy)]
struct Support {
    t: V,
    m: V,
    kappa: f64,
}

/// How far along itself at the edge, and how far towards the other face, a face that bends by
/// `k` towards it has gone at arc length `s` from the edge.
pub(crate) fn point_along(k: f64, s: f64) -> [f64; 2] {
    if k.abs() < STRAIGHT {
        return [s, 0.5 * k * s * s];
    }
    // 1 - cos(ks) as 2 sin^2(ks / 2): no cancellation for a small bend
    let half = det::sin(0.5 * k * s);
    [det::sin(k * s) / k, 2.0 * half * half / k]
}

impl Support {
    /// The point at arc length `s` along the face from the edge.
    fn point(&self, s: f64) -> V {
        let [along, towards] = point_along(self.kappa, s);
        add(scale(self.t, along), scale(self.m, towards))
    }

    /// The face's unit tangent at arc length `s`, pointing away from the edge.
    fn tangent(&self, s: f64) -> V {
        let a = self.kappa * s;
        add(scale(self.t, det::cos(a)), scale(self.m, det::sin(a)))
    }

    /// The face's unit normal towards its centre of curvature (towards `m` for a straight
    /// face) at arc length `s`.
    fn inward(&self, s: f64) -> V {
        let a = self.kappa * s;
        add(scale(self.m, det::cos(a)), scale(self.t, -det::sin(a)))
    }

    /// The arc length along the face to the point the straight distance `d` from the edge (a
    /// chord `d` of its circle), or `None` where the circle is not `d` across (`|kappa| d > 2`).
    fn arc_at(&self, d: f64) -> Option<f64> {
        let k = self.kappa;
        if k.abs() < STRAIGHT {
            return Some(d);
        }
        let half = 0.5 * k * d;
        // at the diameter itself `half` may round a few ulps past 1
        (half.abs() <= 1.0 + 4.0 * f64::EPSILON).then(|| 2.0 * det::asin(half.clamp(-1.0, 1.0)) / k)
    }

    /// The arc length of the point `p` on the face's circle (from the edge), or `None` where
    /// it falls behind the edge.
    fn arc_of(&self, p: V) -> Option<f64> {
        let k = self.kappa;
        let (x, y) = (dot(p, self.t), dot(p, self.m));
        let s = if k.abs() < STRAIGHT {
            x
        } else {
            det::atan2(k * x, 1.0 - k * y) / k
        };
        (s.is_finite() && s > 0.0).then_some(s)
    }

    /// The unit direction of the chamfer's line from the foot at arc length `s`, at `angle`
    /// from the face's tangent back towards the edge.
    fn leaving(&self, s: f64, angle: f64) -> V {
        let toward_edge = scale(self.tangent(s), -det::cos(angle));
        add(toward_edge, scale(self.inward(s), det::sin(angle)))
    }

    /// Whether the line from `p`, on the other face, to the foot the straight distance `d` from
    /// the edge runs through this face, which bends away from that one: the foot lies past the
    /// last point of the face seen from `p`, or the face's circle is not `d` across.
    fn cuts(&self, p: V, d: f64) -> bool {
        self.arc_at(d).is_none_or(|s| {
            let foot = self.point(s);
            // `inward` is towards the other face, out of this one
            dot(sub(p, foot), self.inward(s)) < 0.0
        })
    }
}

/// The two supports of a wedge `wedge` between them, whose faces bend towards the other face by
/// `kappa`.
fn supports(wedge: f64, kappa: [f64; 2]) -> [Support; 2] {
    let (s, c) = det::sin_cos(wedge);
    [
        Support {
            t: [1.0, 0.0],
            m: [0.0, 1.0],
            kappa: kappa[0],
        },
        Support {
            t: [c, s],
            m: [s, -c],
            kappa: kappa[1],
        },
    ]
}

/// The offsets `r_a`, `r_b` of the point that stands off `a` and `b` at the feet `fa`, `fb`
/// (arc lengths): `F_a + r_a m_a = F_b + r_b m_b`, `m` each face's normal at its foot.
fn stand_off(
    a: &Support,
    b: &Support,
    fa: f64,
    fb: f64,
) -> std::result::Result<[f64; 2], SectionFailure> {
    let (ma, mb) = (a.inward(fa), b.inward(fb));
    // r_a m_a - r_b m_b = F_b - F_a
    let rhs = sub(b.point(fb), a.point(fa));
    let det = cross(ma, scale(mb, -1.0));
    if !(det.is_finite() && det.abs() > 1e-12) {
        return Err(SectionFailure::Offsets(
            "the chamfer's normals at its feet are parallel",
        ));
    }
    Ok([cross(rhs, scale(mb, -1.0)) / det, cross(ma, rhs) / det])
}

/// The offsets of the point that stands off `a` and `b` at the feet `fa`, `fb` (arc lengths),
/// at a wedge whose sine and cosine are `sin_cos`.
fn offsets_at(a: &Support, b: &Support, fa: f64, fb: f64, sin_cos: (f64, f64)) -> Section {
    let [ra, rb] = match stand_off(a, b, fa, fb) {
        Ok(r) => r,
        Err(why) => return Section::NoChamfer(why),
    };
    // An offset may be negative: the point stands off that face on its far side (a bored
    // ball's rim chamfered 1 on the ball and 2 down the bore puts it inside the bore), and its
    // foot there is still the nearest point of the face's circle while the point has not passed
    // that circle's centre, `1 - kappa r > 0` (always on a straight face, and on one that bends
    // towards the other face). A positive offset is taken as before.
    let stands_off = |f: &Support, r: f64| r > 0.0 || (r < 0.0 && 1.0 - f.kappa * r > 0.0);
    if !(ra.is_finite() && rb.is_finite() && stands_off(a, ra) && stands_off(b, rb)) {
        return Section::NoChamfer(SectionFailure::Offsets(
            "the chamfer's distances fold on the faces' curves: its feet leave the wedge",
        ));
    }
    // The offsets are held as the setbacks on the straight section that give them
    // (`ChamferDefinition::of_offsets`): `(r_b + r_a cos w) / sin w` and `(r_a + r_b cos w) /
    // sin w`. Past a right angle one of them can fall to 0 or below, and no chamfer of the
    // edge's kind holds those offsets.
    let (s, c) = sin_cos;
    let held = [(rb + ra * c) / s, (ra + rb * c) / s];
    if !held.iter().all(|d| d.is_finite() && *d > 0.0) {
        return Section::NoChamfer(SectionFailure::Offsets(
            "the chamfer's offsets put a setback on the straight section behind the edge",
        ));
    }
    Section::Fits([ra, rb])
}

/// The arc length along `b` where the ray from `from` along the unit `dir` meets it first.
fn ray_meets(b: &Support, from: V, dir: V) -> Option<f64> {
    let k = b.kappa;
    if k.abs() < STRAIGHT {
        let denom = cross(dir, b.t);
        if denom.abs() < 1e-14 {
            return None;
        }
        let lambda = -cross(from, b.t) / denom;
        return (lambda > 0.0)
            .then(|| b.arc_of(add(from, scale(dir, lambda))))
            .flatten();
    }
    let centre = scale(b.m, 1.0 / k);
    let radius = 1.0 / k.abs();
    let w = sub(from, centre);
    let half = dot(dir, w);
    let disc = half * half - (dot(w, w) - radius * radius);
    if disc.is_nan() || disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let mut hits: Vec<f64> = [-half - root, -half + root]
        .into_iter()
        .filter(|l| *l > 1e-14)
        .collect();
    hits.sort_by(f64::total_cmp);
    hits.into_iter()
        .find_map(|l| b.arc_of(add(from, scale(dir, l))))
}

/// The chord between the feet of equal setbacks `d` (straight distances from the edge), or
/// `None` where a face's circle is not `d` across.
fn chord_at(a: &Support, b: &Support, d: f64) -> Option<f64> {
    let v = sub(b.point(b.arc_at(d)?), a.point(a.arc_at(d)?));
    Some(dot(v, v).sqrt())
}

/// The offsets of a chamfer of `size` between supports of wedge `wedge` (radians, in
/// `(0, pi)`) that bend towards the other face by `kappa` (1/length, per support), the first
/// size along support 1.
///
/// [`Section::NoChamfer`] where the sizes do not fit (an angle's line misses the other face, a
/// chord longer than the faces allow) or fold (an offset of 0, a negative offset past its face's
/// centre of curvature, a setback on the straight section not positive).
///
/// # Errors
///
/// `InvalidInput` for a wedge outside `(0, pi)` or a size that is not finite and positive.
pub(crate) fn offsets(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> Result<Section> {
    if !(wedge.is_finite() && wedge > 0.0 && wedge < crate::math::PI) {
        return Err(invalid("the wedge is between 0 and pi"));
    }
    let [a, b] = supports(wedge, kappa);
    let (fa, fb) = match feet(&a, &b, wedge, size) {
        Ok(feet) => feet,
        Err(why) => return Ok(Section::NoChamfer(why)),
    };
    if !(fa.is_finite() && fb.is_finite() && fa > 0.0 && fb > 0.0) {
        return Err(invalid("the chamfer's setbacks are positive"));
    }
    Ok(offsets_at(&a, &b, fa, fb, det::sin_cos(wedge)))
}

/// The arc lengths along `a` and `b`, a wedge `wedge` apart, to the feet of a chamfer of `size`,
/// the first size along `a`; or why there are none.
fn feet(
    a: &Support,
    b: &Support,
    wedge: f64,
    size: ChamferSize,
) -> std::result::Result<(f64, f64), SectionFailure> {
    Ok(match size {
        ChamferSize::Distances([da, db]) => match (a.arc_at(da), b.arc_at(db)) {
            (Some(fa), Some(fb)) => (fa, fb),
            _ => return Err(LONGER_THAN_ACROSS),
        },
        ChamferSize::DistanceAngle { distance, angle } => {
            let Some(fa) = a.arc_at(distance) else {
                return Err(LONGER_THAN_ACROSS);
            };
            let from = a.point(fa);
            let Some(db) = ray_meets(b, from, a.leaving(fa, angle)) else {
                return Err(SectionFailure::MissingFoot(
                    "the chamfer's line does not meet the other face",
                ));
            };
            (fa, db)
        }
        ChamferSize::Chord(c) => {
            // the chord grows from nothing with the equal setbacks: bracket, then bisect
            // no setback passes a curved face's diameter, 2 / |kappa|
            let across = [a.kappa, b.kappa]
                .iter()
                .filter(|k| k.abs() >= STRAIGHT)
                .map(|k| 2.0 / k.abs())
                .fold(f64::INFINITY, f64::min);
            let mut hi = (c / (2.0 * det::sin(0.5 * wedge))).min(across);
            let mut grown = 0;
            loop {
                match chord_at(a, b, hi) {
                    Some(x) if x >= c => break,
                    Some(_) if hi < across && grown < 60 && (2.0 * hi).is_finite() => {
                        hi = (2.0 * hi).min(across);
                        grown += 1;
                    }
                    _ => {
                        return Err(SectionFailure::MissingFoot(
                            "the chamfer's chord does not fit the faces",
                        ));
                    }
                }
            }
            let mut lo = 0.0;
            for _ in 0..200 {
                let mid = 0.5 * (lo + hi);
                // up to `hi` every setback has its feet, and the chord grows with it there
                if chord_at(a, b, mid).is_some_and(|x| x < c) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let d = 0.5 * (lo + hi);
            match (a.arc_at(d), b.arc_at(d)) {
                (Some(fa), Some(fb)) => (fa, fb),
                _ => return Err(LONGER_THAN_ACROSS),
            }
        }
    })
}

/// The requested contacts on the crossing opposite the edge's local crossing, in each
/// support's own frame: along its tangent and towards the other support. The two circle/line
/// offsets can cross twice. Their normals' determinant has opposite signs at those crossings;
/// compare it with the determinant at the edge to identify the other one.
/// Keep the existing initialization on the local crossing, including a chamfer tangent to a
/// support at its contact: replacing that seed can lose a valid limiting section.
/// Uses the same chord-to-arc conversion as [`offsets`], including angle and chord sizes.
/// `None` on the local crossing or where the size has no feet; callers retain these only for
/// [`Section::Fits`].
pub(crate) fn contact_coordinates(
    wedge: f64,
    kappa: [f64; 2],
    size: ChamferSize,
) -> Option<[[f64; 2]; 2]> {
    let [a, b] = supports(wedge, kappa);
    let (fa, fb) = feet(&a, &b, wedge, size).ok()?;
    let other_crossing = cross(a.inward(fa), b.inward(fb)) * cross(a.m, b.m) < 0.0;
    if !other_crossing {
        return None;
    }
    Some([point_along(a.kappa, fa), point_along(b.kappa, fb)])
}

/// A chamfer on the section of a convex edge, as the line that cuts it off ([`cut`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cut {
    /// The chamfer's end on each face, from the edge, along support 1 and square to it towards support 2.
    pub(crate) feet: [V; 2],
    /// A point between the chamfer's line and the edge, off both faces, straight across the
    /// line from its middle.
    pub(crate) inside: V,
    /// Whether the chamfer has offsets that hold it ([`Section::Fits`]).
    pub(crate) held: bool,
}

impl Cut {
    /// Whether the chamfer takes off `x`, between the supports [`cut`] was given: past the
    /// chamfer's line by more than `near`, and on neither support's far side by more than that.
    pub(crate) fn takes(&self, wedge: f64, kappa: [f64; 2], x: V, near: f64) -> bool {
        let [p, q] = self.feet;
        let line = sub(q, p);
        // the edge is on the left of the line
        if cross(line, sub(x, p)) <= near * dot(line, line).sqrt() {
            return false;
        }
        let [a, b] = supports(wedge, kappa);
        let on_side = |f: &Support| dot(x, f.m) - 0.5 * f.kappa * dot(x, x) >= -near;
        // Past its end a face that bends away comes back to the line: what is cut there ends at
        // the straight line from the edge to that end.
        let before = |f: &Support, turn: f64, end: V| {
            f.kappa > -STRAIGHT || turn >= -near * dot(end, end).sqrt()
        };
        on_side(&a) && on_side(&b) && before(&a, cross(p, x), p) && before(&b, cross(x, q), q)
    }
}

/// Where a chamfer of `size` ends on the curves of supports `wedge` apart that bend towards the
/// other face by `kappa` (as [`offsets`]), in the section's coordinates. `None` where it has no
/// ends there.
pub(crate) fn ends(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> Option<[V; 2]> {
    let [a, b] = supports(wedge, kappa);
    let (fa, fb) = feet(&a, &b, wedge, size).ok()?;
    Some([a.point(fa), b.point(fb)])
}

/// The chamfer of `size` between supports of wedge `wedge` that bend towards the other face by
/// `kappa` (as [`offsets`]), as the line between its two ends. A chamfer can have its ends on both
/// faces and still have no offsets: the normals at its ends meet past the centre of a face, or
/// where the straight section has no setbacks. `None` where the size has no ends on the faces'
/// curves, where the line between them runs through a face, or where it passes outside the edge.
///
/// # Errors
///
/// As [`offsets`].
pub(crate) fn cut(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> Result<Option<Cut>> {
    let held = matches!(offsets(wedge, kappa, size)?, Section::Fits(_));
    let [a, b] = supports(wedge, kappa);
    let Ok((fa, fb)) = feet(&a, &b, wedge, size) else {
        return Ok(None);
    };
    let (p, q) = (a.point(fa), b.point(fb));
    // positive where `x` is on the other face's side of `f`'s curve
    let off = |f: &Support, x: V| dot(x, f.m) - 0.5 * f.kappa * dot(x, x);
    // The line leaves its end on `f` on the other face's side, and its other end is on that side
    // too. On a face that bends towards the other one the points between are then on it as well;
    // on one that bends away they are where it leaves so.
    let clear = |f: &Support, foot: V, arc: f64, other: V| {
        off(f, other) > 0.0 && dot(sub(other, foot), f.inward(arc)) > 0.0
    };
    let line = sub(q, p);
    let length = dot(line, line).sqrt();
    if !(length > 0.0 && length.is_finite() && clear(&a, p, fa, q) && clear(&b, q, fb, p)) {
        return Ok(None);
    }
    // The edge is off the line, on the side of what is cut: beside a thin wedge the line can pass
    // outside the edge and leave the corner standing.
    if cross(p, q) <= 1e-9 * length * length {
        return Ok(None);
    }
    let middle = scale(add(p, q), 0.5);
    // the edge is on the left of the line from support 1 to support 2
    let to_edge = [-line[1] / length, line[0] / length];
    // a fiftieth of the line's length: no face's circle, which runs through one end of the line,
    // lies wholly between its middle and that point
    let mut step = 0.02 * length;
    for _ in 0..40 {
        let inside = add(middle, scale(to_edge, step));
        if off(&a, inside) > 0.0 && off(&b, inside) > 0.0 {
            return Ok(Some(Cut {
                feet: [p, q],
                inside,
                held,
            }));
        }
        step *= 0.5;
    }
    Ok(None)
}

/// Whether `distance` at `angle` lies on the edge-connected `Fits` branch starting at `0+`.
/// At the edge the inward normals satisfy `det = cross(m_a, -m_b) = sin(wedge) > 0`; a point on
/// the connected branch cannot cross a parallel-normals pole (`det == 0`) to `det <= 0`.
fn on_edge_branch(
    a: &Support,
    b: &Support,
    sin_cos: (f64, f64),
    distance: f64,
    angle: f64,
) -> bool {
    let Some(fa) = a.arc_at(distance) else {
        return false;
    };
    let Some(fb) = ray_meets(b, a.point(fa), a.leaving(fa, angle)) else {
        return false;
    };
    if !(fa.is_finite() && fb.is_finite() && fa > 0.0 && fb > 0.0) {
        return false;
    }
    let det = cross(a.inward(fa), scale(b.inward(fb), -1.0));
    if !(det.is_finite() && det > 1e-12) {
        return false;
    }
    matches!(offsets_at(a, b, fa, fb, sin_cos), Section::Fits(_))
}

/// The open limit on the distance at a fixed angle, given a distance the exact section
/// refused. Bracket the edge-connected fitting branch starting at the edge before bisecting,
/// keeping the angle at the moving foot. A tangent ray, a missing foot, parallel normals, or a
/// setback fold can each end that branch before a later disconnected island. Keep the failing
/// end to identify the support in the way at the limit.
pub(crate) fn angle_limit(
    wedge: f64,
    kappa: [f64; 2],
    distance: f64,
    angle: f64,
) -> Result<(f64, Option<usize>)> {
    const SCAN_STEPS: usize = 256;
    if !(wedge.is_finite() && wedge > 0.0 && wedge < crate::math::PI) {
        return Err(invalid("the wedge is between 0 and pi"));
    }
    let size = |distance| ChamferSize::DistanceAngle { distance, angle };
    let [a, b] = supports(wedge, kappa);
    let sin_cos = det::sin_cos(wedge);
    let fits = |d: f64| on_edge_branch(&a, &b, sin_cos, d, angle);

    // Cap the search at the curved support's geometric domain so the bracket does not depend on
    // how far past the limit the caller asked.
    let mut hi_cap = distance;
    if a.kappa.abs() >= STRAIGHT {
        let dom = (2.0 / a.kappa.abs()) * (1.0 + 1e-9);
        if dom.is_finite() && dom < hi_cap && !fits(dom) {
            hi_cap = dom;
        }
    } else if b.kappa.abs() >= STRAIGHT {
        let sin_a = det::sin(angle);
        if sin_a > 1e-12 {
            let cb = scale(b.m, 1.0 / b.kappa);
            let dir = [-det::cos(angle), sin_a];
            let dom = ((cross(cb, dir) + 1.0 / b.kappa.abs()) / sin_a) * (1.0 + 1e-9);
            if dom.is_finite() && dom > 0.0 && dom < hi_cap && !fits(dom) {
                hi_cap = dom;
            }
        }
    }

    // Walk outward from the edge first so any gap before a second Fits island stops the scan.
    let mut first_fail = hi_cap;
    let mut probe = hi_cap * 1e-12;
    if probe > 0.0 {
        while probe < hi_cap {
            if !fits(probe) {
                first_fail = probe;
                break;
            }
            probe *= 1.25;
        }
    }

    let mut lo = 0.0;
    let mut hi = first_fail;
    for step in 1..=SCAN_STEPS {
        let d = first_fail * (step as f64 / SCAN_STEPS as f64);
        if fits(d) {
            lo = d;
        } else {
            hi = d;
            break;
        }
    }

    for _ in 0..100 {
        let mid = lo + 0.5 * (hi - lo);
        if mid == lo || mid == hi {
            break;
        }
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok((lo, blocked_by(wedge, kappa, size(hi))))
}

/// The offsets of a knife edge's chamfer of distances `[d_1, d_2]` (the first along support 1),
/// whose faces are tangent along the edge and fold back on each other (no wedge), each bending
/// towards the other by `kappa` (1/length, per support; they differ, or the faces would not
/// part). Each distance is the straight line from the edge to its foot on its face, as on any
/// other edge, so the chamfer is the line between those feet; the offsets are those of the
/// point that stands off both faces' curves at the feet (as [`offsets`]).
///
/// [`Section::NoChamfer`] where a face's circle is not that far across, or where the point does
/// not stand off both faces on their material side (an offset not positive). There is no
/// straight section to measure the size on instead: the caller refuses it.
///
/// # Errors
///
/// `InvalidInput` for a distance that is not finite and positive.
pub(crate) fn knife(kappa: [f64; 2], distances: [f64; 2]) -> Result<Section> {
    if !distances.iter().all(|d| d.is_finite() && *d > 0.0) {
        return Err(invalid("the chamfer's distances are positive"));
    }
    // the wedge of 0: both faces leave the edge along `t`, each bending towards the other
    let [a, b] = supports(0.0, kappa);
    let (Some(fa), Some(fb)) = (a.arc_at(distances[0]), b.arc_at(distances[1])) else {
        return Ok(Section::NoChamfer(LONGER_THAN_ACROSS));
    };
    Ok(match stand_off(&a, &b, fa, fb) {
        Ok([ra, rb]) if ra.is_finite() && rb.is_finite() && ra > 0.0 && rb > 0.0 => {
            Section::Fits([ra, rb])
        }
        Ok(_) => Section::NoChamfer(SectionFailure::Offsets(
            "the knife edge's chamfer would stand off a face on its far side: its feet cross",
        )),
        Err(why) => Section::NoChamfer(why),
    })
}

/// A cone about the unit `axis` through `origin`, of radius `radius + tan_angle h` at `h` along
/// the axis from `origin` (`surface::implicit::Implicit::Cone`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ConeAbout {
    pub(crate) origin: Point3,
    pub(crate) axis: Vec3,
    pub(crate) radius: f64,
    pub(crate) tan_angle: f64,
}

impl ConeAbout {
    /// `p`'s vector square to the axis, and the cone's radius at its height.
    fn beside(&self, p: Point3) -> (Vec3, f64) {
        let v = p - self.origin;
        let h = v.dot(self.axis);
        (v - self.axis * h, self.radius + self.tan_angle * h)
    }

    /// Whether `p` is inside the cone's nappe of positive radius, or on it.
    fn holds(&self, p: Point3) -> bool {
        let (out, radius) = self.beside(p);
        radius > 0.0 && out.length() <= radius
    }

    /// The cone's unit normal away from its axis at `p` on it; `None` on the axis.
    fn outward(&self, p: Point3) -> Option<Vec3> {
        let out = self.beside(p).0.unitize().ok()?;
        (out - self.axis * self.tan_angle).unitize().ok()
    }
}

/// The offsets `[off the flat, off the cone]` of the chamfer of distances `[on the flat, on the
/// cone]` at the point `at` of an edge between a flat and the cone `cone`. `into_flat` and
/// `into_cone` are the unit directions square to the edge there into the two faces. Each distance
/// is the straight line from `at` to its foot in the plane square to the edge, as in [`offsets`].
///
/// The foot on the cone is the point of the cone itself at that distance in that plane, not of
/// the circle that bends with it: along a ruling, with the flat through the apex, the circle's
/// foot is off by about `sin^2 a (d / rho)^2 / 8` of the distance `d`, for the half angle `a` and
/// the radius `rho` (2e-5 for 1 on a cone of radius 10 and 4 in 30, but 1/64 for half the radius
/// at 45 degrees). The point `P` that stands off both faces is on the cone's normal there, which
/// leaves that plane, and stands over the foot on the flat: `(P - at) . into_flat` is the
/// flat's distance.
///
/// `None` where there is no such chamfer: a distance that is not finite and positive, faces
/// tangent at the edge, a cone that is not that far across, or a point that does not stand off
/// both faces inside the wedge, short of the cone's axis where the cone bends towards the flat.
pub(crate) fn beside_a_cone(
    at: Point3,
    into_flat: Vec3,
    into_cone: Vec3,
    cone: &ConeAbout,
    distances: [f64; 2],
) -> Option<[f64; 2]> {
    let [on_flat, on_cone] = distances;
    if !distances.iter().all(|d| d.is_finite() && *d > 0.0) {
        return None;
    }
    // off each face towards the other, square to the face in the section
    let off_flat = (into_cone - into_flat * into_cone.dot(into_flat))
        .unitize()
        .ok()?;
    let off_cone = (into_flat - into_cone * into_flat.dot(into_cone))
        .unitize()
        .ok()?;
    // the cone bends to its axis, away from its tangent `into_cone`
    let bends_to_flat = cone.outward(at)?.dot(off_cone) < 0.0;
    let to_axis = if bends_to_flat { off_cone } else { -off_cone };
    let foot = |turn: f64| {
        let (s, c) = det::sin_cos(turn);
        at + (into_cone * c + to_axis * s) * on_cone
    };
    // the tangent is outside the cone; turned towards the axis, the distance's end meets it
    let (mut outside, mut inside) = (0.0, 0.5 * crate::math::PI);
    if !cone.holds(foot(inside)) {
        return None;
    }
    for _ in 0..80 {
        let middle = 0.5 * (outside + inside);
        if cone.holds(foot(middle)) {
            inside = middle;
        } else {
            outside = middle;
        }
    }
    let foot = foot(inside);
    let outward = cone.outward(foot)?;
    let normal = if bends_to_flat { -outward } else { outward };
    let reach = normal.dot(into_flat);
    if reach.abs() <= 1e-12 {
        return None;
    }
    let off_the_cone = (on_flat - (foot - at).dot(into_flat)) / reach;
    let off_the_flat = (foot - at + normal * off_the_cone).dot(off_flat);
    // the cone's normal meets the axis this far from the foot, its centre of curvature
    let to_centre = cone.beside(foot).0.length() * (1.0 + cone.tan_angle * cone.tan_angle).sqrt();
    let stands_off = off_the_flat.is_finite()
        && off_the_cone.is_finite()
        && off_the_flat > 0.0
        && off_the_cone > 0.0
        && (!bends_to_flat || off_the_cone < to_centre);
    stands_off.then_some([off_the_flat, off_the_cone])
}

/// The arc length along a face that bends by `kappa` to the point the straight distance `d`
/// from the edge, or `None` where its circle is not `d` across.
pub(crate) fn arc_at(kappa: f64, d: f64) -> Option<f64> {
    Support {
        t: [1.0, 0.0],
        m: [0.0, 1.0],
        kappa,
    }
    .arc_at(d)
}

/// The support (0 or 1, the size's first along 0) that is in the way of a chamfer of `size`: a
/// face that bends away from the other one, where the chamfer's line would run through it before
/// its foot there (a ring on a plate, chamfered wider than the line that touches its tube).
/// `None` where no face is in the way, and for a chord.
pub(crate) fn blocked_by(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> Option<usize> {
    let [a, b] = &supports(wedge, kappa);
    let bends_away = |f: &Support| f.kappa < -STRAIGHT;
    // the foot of the setback `d`; none on a face that bends away is farther than across it
    let foot = |f: &Support, d: f64| {
        let across = || bends_away(f).then(|| crate::math::PI / f.kappa.abs());
        Some(f.point(f.arc_at(d).or_else(across)?))
    };
    match size {
        ChamferSize::Distances([da, db]) => {
            let cuts = |f: &Support, d: f64, other: Option<V>| {
                bends_away(f) && other.is_some_and(|p| f.cuts(p, d))
            };
            if cuts(a, da, foot(b, db)) {
                Some(0)
            } else {
                cuts(b, db, foot(a, da)).then_some(1)
            }
        }
        ChamferSize::DistanceAngle { distance, angle } => {
            let fa = a.arc_at(distance);
            let meets = |fa| ray_meets(b, a.point(fa), a.leaving(fa, angle)).is_some();
            if fa.is_some_and(meets) {
                None
            } else if bends_away(b) {
                Some(1)
            } else {
                bends_away(a).then_some(0)
            }
        }
        ChamferSize::Chord(_) => None,
    }
}

/// The arc length along the support `on` to the foot of a chamfer of the offsets `r`: its point
/// `p` stands off each face's curve by its offset, `kappa |p|^2 - 2 p . m = kappa r^2 - 2 r`
/// (a straight face's `p . m = r`), so both `p . m` are linear in `|p|^2`. `None` where no point
/// stands off both.
pub(crate) fn foot_of_offsets(wedge: f64, kappa: [f64; 2], r: [f64; 2], on: usize) -> Option<f64> {
    let [a, b] = &supports(wedge, kappa);
    let across = cross(a.m, b.m);
    // the point whose `p . m` are `x` and `y`
    let at = |x: f64, y: f64| {
        [
            (x * b.m[1] - y * a.m[1]) / across,
            (y * a.m[0] - x * b.m[0]) / across,
        ]
    };
    let held = |f: &Support, r: f64| r - 0.5 * f.kappa * r * r;
    let fixed = at(held(a, r[0]), held(b, r[1]));
    let slope = at(0.5 * a.kappa, 0.5 * b.kappa);
    // |fixed + slope u|^2 = u, the root that is |fixed|^2 on straight faces
    let half = 0.5 - dot(fixed, slope);
    let root = (half * half - dot(fixed, fixed) * dot(slope, slope)).sqrt();
    let u = dot(fixed, fixed) / (half + root);
    u.is_finite()
        .then(|| add(fixed, scale(slope, u)))
        .and_then(|p| if on == 0 { a } else { b }.arc_of(p))
}

/// The section between the edge and a chamfer with its feet at the arc lengths `feet`: the
/// triangle of the edge and the feet, and the piece between each face's chord and its curve (its
/// circle's segment, `kappa s^3 / 12` to `(kappa s)^2 / 20` of itself).
fn taken(wedge: f64, kappa: [f64; 2], feet: [f64; 2]) -> f64 {
    let [k, l] = kappa;
    let [s, t] = feet;
    let across = |k: f64, s: f64| {
        if k.abs() < STRAIGHT {
            s
        } else {
            2.0 * det::sin(0.5 * k * s) / k
        }
    };
    0.5 * across(k, s) * across(l, t) * det::sin(wedge - 0.5 * (k * s + l * t))
        + (k * s * s * s + l * t * t * t) / 12.0
}

/// The feet (arc lengths) of the offsets `r` on both faces.
fn feet_of_offsets(wedge: f64, kappa: [f64; 2], r: [f64; 2]) -> Option<[f64; 2]> {
    Some([
        foot_of_offsets(wedge, kappa, r, 0)?,
        foot_of_offsets(wedge, kappa, r, 1)?,
    ])
}

/// The section of a chamfer with its feet at `feet`, as a part of that of the offsets `asked`.
fn part_of(wedge: f64, kappa: [f64; 2], asked: [f64; 2], feet: [f64; 2]) -> Option<f64> {
    let asked = feet_of_offsets(wedge, kappa, asked)?;
    let part = taken(wedge, kappa, feet) / taken(wedge, kappa, asked);
    part.is_finite().then_some(part)
}

/// The section a chamfer on the offsets `r` takes off, as a part of the section a chamfer of
/// `size` is asked to ([`offsets`]), on faces that bend towards each other by `kappa`. `None`
/// where either has no chamfer.
pub(crate) fn offsets_part(
    wedge: f64,
    kappa: [f64; 2],
    size: ChamferSize,
    r: [f64; 2],
) -> Option<f64> {
    let Ok(Section::Fits(asked)) = offsets(wedge, kappa, size) else {
        return None;
    };
    part_of(wedge, kappa, asked, feet_of_offsets(wedge, kappa, r)?)
}

/// The section a chamfer of `size` takes off where its sizes are held at every station
/// ([`ChamferDefinition::at_every_station`], [`ChamferDefinition::angle_at_every_station`]), as a
/// part of the section asked ([`offsets`]), on faces that bend towards each other by `kappa`. Such
/// a chamfer has its sizes on the faces' tangents at its own feet. Beside a face that bends those
/// meet off the edge, so a long setback on that face shortens the other (or lengthens it, for an
/// angle). `None` where either has no chamfer, or the feet do not settle.
pub(crate) fn held_part(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> Option<f64> {
    /// The feet are solved by putting them back into the wedge: each round leaves about
    /// `kappa` times the setbacks of the error.
    const ROUNDS: usize = 64;
    const SETTLED: f64 = 1e-10;
    let Ok(Section::Fits(asked)) = offsets(wedge, kappa, size) else {
        return None;
    };
    let mut held = feet_of_offsets(wedge, kappa, asked)?;
    for _ in 0..ROUNDS {
        let there = wedge - kappa[0] * held[0] - kappa[1] * held[1];
        let r = ChamferDefinition::new(size, there).ok()?.offsets().ok()?;
        let next = feet_of_offsets(wedge, kappa, r)?;
        let moved = (next[0] - held[0]).abs() + (next[1] - held[1]).abs();
        held = next;
        if moved <= SETTLED * (held[0] + held[1]) {
            return part_of(wedge, kappa, asked, held);
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * (1.0 + b.abs())
    }

    fn fits(wedge: f64, kappa: [f64; 2], size: ChamferSize) -> [f64; 2] {
        match offsets(wedge, kappa, size).unwrap() {
            Section::Fits(r) => r,
            Section::NoChamfer(why) => panic!("no chamfer: {why:?}"),
        }
    }

    #[test]
    fn straight_faces_give_the_planar_offsets() {
        let w = 0.7 * crate::math::PI;
        let [r1, r2] = fits(w, [0.0, 0.0], ChamferSize::Distances([1.0, 2.0]));
        let (s, c) = det::sin_cos(w);
        assert!(close(r1, (2.0 - c) / s) && close(r2, (1.0 - 2.0 * c) / s));
        let [q1, q2] = fits(
            w,
            [0.0, 0.0],
            ChamferSize::DistanceAngle {
                distance: 1.0,
                angle: 0.4,
            },
        );
        let d2 = det::sin(0.4) / det::sin(w + 0.4);
        assert!(close(q1, (d2 - c) / s) && close(q2, (1.0 - d2 * c) / s));
    }

    /// The feet are the asked straight distance from the edge: on the sphere's circle r 3 the
    /// chord 0.3 from the edge is `2 x 3 asin(0.3 / 6)` of arc round it.
    #[test]
    fn a_sphere_s_feet_are_the_asked_distance_from_the_edge() {
        // a cylinder r 2 with a spherical end r 3: they meet at 131.81 degrees inside
        let w = 2.3;
        let kappa = [0.0, 1.0 / 3.0];
        let [ra, rb] = fits(w, kappa, ChamferSize::Distances([0.3, 0.3]));
        let [a, b] = supports(w, kappa);
        let on_sphere = 6.0 * det::asin(0.3 / 6.0);
        let foot = b.point(on_sphere);
        assert!(close(dot(foot, foot).sqrt(), 0.3));
        let pa = add(a.point(0.3), scale(a.inward(0.3), ra));
        let pb = add(foot, scale(b.inward(on_sphere), rb));
        assert!(close(pa[0], pb[0]) && close(pa[1], pb[1]));
    }

    /// A face that bends very little keeps its rise off the tangent: 10 along a bend of
    /// 1e-10 rises k s^2 / 2 = 5e-9 (less 2e-28), where 1 - cos(k s) would cancel to nothing.
    #[test]
    fn a_slight_bend_keeps_its_rise() {
        let [a, _] = supports(1.0, [1e-10, 0.0]);
        let p = a.point(10.0);
        assert!((p[1] - 5e-9).abs() <= 1e-12 * 5e-9, "{}", p[1]);
        assert!((p[0] - 10.0).abs() <= 1e-12, "{}", p[0]);
    }

    /// A ring of tube radius 3 standing square on a plate (its section bends away from the
    /// plate's normal line by 1/3) is in the way of a chamfer wider than 3, where the line from
    /// the plate's foot, 6 from the tube's centre, touches the tube 60 degrees round, its foot:
    /// short of the tube's top (3 sqrt(2) from the edge), past it and past the tube's far side
    /// (6), whichever face the first size is along. Nothing is in the way of a narrower one, or
    /// where no face bends away.
    #[test]
    fn a_face_that_bends_away_is_in_the_way_of_a_chamfer_past_its_tangent() {
        let wedge = 0.5 * crate::math::PI;
        let ring = -1.0 / 3.0;
        let on_plate = |size| blocked_by(wedge, [0.0, ring], size);
        let on_ring = |size| blocked_by(wedge, [ring, 0.0], size);
        let distances = ChamferSize::Distances;
        for d in [1.0, 2.0, 2.99] {
            assert_eq!(on_plate(distances([d, d])), None, "{d}");
            assert_eq!(on_ring(distances([d, d])), None, "{d}");
        }
        for d in [3.01, 4.2, 4.5, 5.0, 7.0] {
            assert_eq!(on_plate(distances([d, d])), Some(1), "{d}");
            assert_eq!(on_ring(distances([d, d])), Some(0), "{d}");
        }
        assert_eq!(on_plate(distances([5.0, 2.0])), None);
        // from 5 out the tube is seen at up to asin(3 / 8) = 22.02 degrees
        let angle = |degrees: f64| ChamferSize::DistanceAngle {
            distance: 5.0,
            angle: degrees.to_radians(),
        };
        assert_eq!(on_plate(angle(22.0)), None);
        assert_eq!(on_plate(angle(22.1)), Some(1));
        for kappa in [[0.0, -ring], [0.0, 0.0]] {
            let size = distances([7.0, 7.0]);
            assert_eq!(blocked_by(wedge, kappa, size), None);
        }
    }

    /// Two bars of radii a and b with centres 5 apart. At the last possible foot
    /// the chamfer is tangent to b. Its normal projects the first radius to
    /// a cos(angle) and the line of centres to b - a cos(angle). The turn from
    /// the original radius to that foot therefore follows from two cosines.
    #[test]
    fn a_chamfer_between_bars_is_limited_by_the_tangent_to_the_other_bar() {
        let angle = crate::math::PI / 4.0;
        let wedge = det::acos(-0.2);
        for (a, b) in [(2.0, 5.0), (5.0, 2.0)] {
            let bends = [-1.0 / a, -1.0 / b];
            let start = det::acos((b * b - a * a - 25.0) / (10.0 * a));
            let turn = start - angle - det::acos((b - a * det::cos(angle)) / 5.0);
            let tangent = 2.0 * a * det::sin(0.5 * turn);
            for distance in [4.8, 4.1, 3.0] {
                let (limit, side) = angle_limit(wedge, bends, distance, angle).unwrap();
                assert!(close(limit, tangent), "{a} first: {limit} vs {tangent}");
                assert_eq!(side, Some(1));
            }
        }
    }

    /// The feet of given offsets: those of the offsets an exact section gives are the asked
    /// setbacks, and the offsets 5 and 5 beside the ring above stand at height 5, 8 from the
    /// tube's centre, so their foot on the tube is asin(5 / 8) round from the edge and the one
    /// on the plate sqrt(39) - 3 = 3.245 out.
    #[test]
    fn offsets_give_back_their_feet() {
        for (wedge, kappa, size) in [
            (1.2, [-0.05, 0.1], [2.0, 3.0]),
            (2.0, [0.0, -0.2], [1.5, 1.0]),
            (1.5, [0.0, 0.0], [2.0, 2.5]),
        ] {
            let r = fits(wedge, kappa, ChamferSize::Distances(size));
            for on in [0, 1] {
                let s = foot_of_offsets(wedge, kappa, r, on).unwrap();
                let asked = supports(wedge, kappa)[on].arc_at(size[on]).unwrap();
                assert!(
                    (s - asked).abs() < 1e-9,
                    "{wedge} {on}: {s} against {asked}"
                );
            }
        }
        let foot = |on| foot_of_offsets(0.5 * crate::math::PI, [0.0, -1.0 / 3.0], [5.0; 2], on);
        assert!(close(foot(0).unwrap(), 39.0_f64.sqrt() - 3.0));
        assert!(close(foot(1).unwrap(), 3.0 * det::asin(0.625)));
    }

    /// A bar 16 wide whose top is an arc of radius `r`: a wall (straight) and the arc meet at
    /// `90 + asin(8 / r)` degrees. Chamfers held at every station measured on such bars (their
    /// volume by the mm, over that of the chamfer without the round they run on into): 1 along the
    /// top and 0.1, 0.2 or 0.5 down the wall. On straight faces the part is all of it.
    #[test]
    fn a_chamfer_held_at_its_feet_takes_the_part_measured() {
        for (r, b, part) in [
            (18.6, 0.2, 0.8695),
            (18.6, 0.1, 0.74),
            (26.3, 0.2, 0.9087),
            (26.3, 0.1, 0.8179),
            (17.951, 0.5, 0.9516),
        ] {
            let wedge = 0.5 * crate::math::PI + det::asin(8.0 / r);
            let top_first = held_part(wedge, [1.0 / r, 0.0], ChamferSize::Distances([1.0, b]));
            let wall_first = held_part(wedge, [0.0, 1.0 / r], ChamferSize::Distances([b, 1.0]));
            for found in [top_first, wall_first] {
                let found = found.unwrap();
                assert!((found - part).abs() < 1e-3, "{r}, {b}: {found} for {part}");
            }
        }
        // one pair of offsets for a chain, read on the straight section, measured likewise
        let wedge = 0.5 * crate::math::PI + det::asin(8.0 / 22.137);
        let size = ChamferSize::Distances([1.0, 0.2]);
        let r = ChamferDefinition::new(size, wedge)
            .and_then(|c| c.offsets())
            .unwrap();
        let found = offsets_part(wedge, [1.0 / 22.137, 0.0], size, r).unwrap();
        assert!((found - 1.1407).abs() < 1e-3, "{found}");
        let angle = ChamferSize::DistanceAngle {
            distance: 0.4,
            angle: 0.7,
        };
        for size in [ChamferSize::Distances([1.0, 0.1]), angle] {
            assert!(close(held_part(2.0, [0.0; 2], size).unwrap(), 1.0));
        }
    }

    /// The half-round groove's knife edge: a wall (straight) and the groove of radius 5 that
    /// meets it tangentially, bending away from it, chamfered 3 on each. The wall's foot is 3
    /// down it; the groove's is the chord 3 round it, `2 asin(3 / 10)` about its axis, so
    /// `(3 sqrt(91) / 10, 9 / 10)` from the edge (down, out from the wall). The chamfer is the
    /// line between them, `sqrt(18 - 1.8 sqrt(91))` long, and its offsets stand off both
    /// faces there: `r_b = (3 - 3 sqrt(91) / 10) / (3 sqrt(91) / 50)` along the groove's normal
    /// (away from its axis), `r_a = 9 / 10 - (41 / 50) r_b` off the wall. Not the ball of
    /// radius 3 that touches both (its contact on the wall is `sqrt(60) = 7.75` down).
    #[test]
    fn a_knife_edge_s_feet_are_the_asked_distances_along_its_faces() {
        let kappa = [0.0, -0.2];
        let Section::Fits([ra, rb]) = knife(kappa, [3.0, 3.0]).unwrap() else {
            panic!("no chamfer");
        };
        let root = 91.0_f64.sqrt();
        let want_b = (3.0 - 0.3 * root) / (0.06 * root);
        assert!(close(rb, want_b), "{rb} vs {want_b}");
        assert!(close(ra, 0.9 - 0.82 * want_b), "{ra}");
        let [a, b] = supports(0.0, kappa);
        let (fa, fb) = (a.arc_at(3.0).unwrap(), b.arc_at(3.0).unwrap());
        let (pa, pb) = (a.point(fa), b.point(fb));
        assert!(close(pa[0], 3.0) && pa[1].abs() < 1e-15, "{pa:?}");
        // the groove bends away from the wall, so its foot is 0.9 off the wall's line
        assert!(close(pb[0], 0.3 * root) && close(pb[1], 0.9), "{pb:?}");
        let chord = sub(pb, pa);
        assert!(close(dot(chord, chord), 18.0 - 1.8 * root));
        // the faces in the other order give the offsets in the other order
        let Section::Fits(swapped) = knife([-0.2, 0.0], [3.0, 3.0]).unwrap() else {
            panic!("no chamfer");
        };
        assert!(
            close(swapped[0], rb) && close(swapped[1], ra),
            "{swapped:?}"
        );
        // unequal distances near enough: 3 down the wall, 3.1 round the groove
        let Section::Fits([qa, qb]) = knife(kappa, [3.0, 3.1]).unwrap() else {
            panic!("no chamfer");
        };
        assert!(qa > 0.0 && qb > 0.0, "{qa} {qb}");
        let foot = b.point(b.arc_at(3.1).unwrap());
        let p = add(a.point(3.0), scale(a.inward(3.0), qa));
        let q = add(foot, scale(b.inward(b.arc_at(3.1).unwrap()), qb));
        assert!(close(p[0], q[0]) && close(p[1], q[1]), "{p:?} {q:?}");
    }

    /// A knife edge's distance past its face's diameter has no foot, and distances that put
    /// the point behind a face are no chamfer either: at the edge the faces' normals are one
    /// line, so the point runs far off as the feet part (2 down the wall and 4 round the
    /// groove put it 3.15 off the wall and -2.27 off the groove). A distance that is not
    /// positive is an error.
    #[test]
    fn a_knife_edge_s_sizes_with_no_chamfer() {
        let kappa = [0.0, -0.2];
        assert!(matches!(
            knife(kappa, [3.0, 10.5]),
            Ok(Section::NoChamfer(_))
        ));
        // far down the wall and a hair round the groove: the groove's normal there crosses
        // the wall's line below the wall (its foot is behind the edge's tangent)
        assert!(matches!(
            knife(kappa, [9.0, 0.01]),
            Ok(Section::NoChamfer(_))
        ));
        assert!(matches!(
            knife(kappa, [2.0, 4.0]),
            Ok(Section::NoChamfer(_))
        ));
        assert!(knife(kappa, [0.0, 1.0]).is_err());
    }

    /// An offset may be negative: distances 1 and 0.1 at a wedge of 0.3 pi on straight faces
    /// stand off at the planar offsets `((0.1 - cos w) / sin w, (1 - 0.1 cos w) / sin w)`, the
    /// first -0.603 (0.1 < cos(0.3 pi) = 0.588: the point is past the first face), as
    /// `ChamferDefinition::offsets` signs them. On the bored ball's rim (as below), 1 round the
    /// ball and 2 down the bore stand 0.188 inside the bore: the point `F_a + r_a m_a` is the
    /// point `F_b + r_b m_b` with `r_b` negative, and each foot is still its point's nearest on
    /// its face's circle.
    #[test]
    fn an_offset_past_its_face_is_negative() {
        let w = 0.3 * crate::math::PI;
        let (s, c) = det::sin_cos(w);
        let [r1, r2] = fits(w, [0.0, 0.0], ChamferSize::Distances([1.0, 0.1]));
        assert!(
            close(r1, (0.1 - c) / s) && close(r2, (1.0 - 0.1 * c) / s),
            "{r1} {r2}"
        );
        assert!(r1 < 0.0);
        let [ra, rb] = fits(
            det::acos(0.4),
            [0.2, 0.0],
            ChamferSize::Distances([1.0, 2.0]),
        );
        // the feet: the chord 1 round the circle of radius 5 from the rim (2, sqrt 21), and
        // (2, sqrt 21 - 2) on the bore; the point is on the ball's radius through its foot at
        // the bore foot's height: ra = 5 (1 - z_P / z_Q), rb = rho_Q (1 - ra / 5) - 2
        let t = det::atan2(21f64.sqrt(), 2.0) - 2.0 * det::asin(0.1);
        let (sin_t, cos_t) = det::sin_cos(t);
        let (rho_q, z_q) = (5.0 * cos_t, 5.0 * sin_t);
        let want_a = 5.0 * (1.0 - (21f64.sqrt() - 2.0) / z_q);
        let want_b = rho_q * (1.0 - want_a / 5.0) - 2.0;
        assert!(
            close(ra, want_a) && close(rb, want_b),
            "{ra} {rb} against {want_a} {want_b}"
        );
        assert!(rb < 0.0);
    }

    /// At the bored ball's rim `E = (6, 8)`, the inward normals' determinant is `-4/5`.
    /// At the 12 mm contacts `Q = (234/25, -88/25)` and `P = (6, -4)` it is `44/125`:
    /// the other crossing. In the sphere's frame `(4/5, -3/5), (-3/5, -4/5)`, `Q - E`
    /// has coordinates `(48/5, 36/5)`; on the bore `P - E` is `(12, 0)`.
    /// Swapping supports swaps the coordinates and reverses both determinants, keeping
    /// their product. The 4 mm neighbour has Q above the equator and uses the local seed.
    #[test]
    fn only_the_other_offset_crossing_replaces_the_edge_seed() {
        let wedge = det::acos(0.6);
        for (bends, want) in [
            ([0.1, 0.0], [[48.0 / 5.0, 36.0 / 5.0], [12.0, 0.0]]),
            ([0.0, 0.1], [[12.0, 0.0], [48.0 / 5.0, 36.0 / 5.0]]),
        ] {
            let feet =
                contact_coordinates(wedge, bends, ChamferSize::Distances([12.0; 2])).unwrap();
            for (got, want) in feet.into_iter().flatten().zip(want.into_iter().flatten()) {
                assert!(close(got, want), "{got} vs {want}");
            }
            assert_eq!(
                contact_coordinates(wedge, bends, ChamferSize::Distances([4.0; 2])),
                None
            );
        }
    }

    /// A ring of tube radius 3 on a plate, chamfered 3 on both supports, has contacts
    /// `(3, 0)` on the plate and `(-3/2, 3 sqrt(3)/2)` on the wall, relative to the edge.
    /// The chord is tangent to the wall there. Its normal determinant is half the edge's,
    /// with the same sign, so it retains the local seed, also with the supports exchanged.
    /// Unconditional contact seeding broke this valid end section in the operation test
    /// `a_chamfer_wider_than_the_round_wall_beside_its_edge_is_refused_at_every_size`.
    #[test]
    fn a_tangent_wall_contact_keeps_the_local_seed() {
        for bends in [[0.0, -1.0 / 3.0], [-1.0 / 3.0, 0.0]] {
            let size = ChamferSize::Distances([3.0; 2]);
            assert!(matches!(
                offsets(0.5 * crate::math::PI, bends, size),
                Ok(Section::Fits(_))
            ));
            assert_eq!(
                contact_coordinates(0.5 * crate::math::PI, bends, size),
                None
            );
        }
    }

    /// Sizes the section has no chamfer for are a [`Section::NoChamfer`], not an error: a
    /// chord of 5 at a wedge of 1 between faces that bend away from each other on circles of
    /// radius 1, whose points are never more than 2 + 2 cos(1/2) = 3.76 apart, and distances 3
    /// and 1 at a bored ball's rim (the ball, radius 5, bending towards the bore by 1/5, at a
    /// wedge of acos(2/5) to the straight bore). Their feet, 3 round the ball and 1 down the
    /// bore, stand off at offsets -1.855 from the ball and 3.845 from the bore, whose setbacks on
    /// the straight section, `(r_b + r_a cos w) / sin w` and `(r_a + r_b cos w) / sin w`, are
    /// 3.386 and -0.346: the second is behind the edge. Distances 2 and 0.1 at a wedge of
    /// 0.05 pi, the first face bending towards the second by 1/2 and the second away from the
    /// first by 2, stand off -2.61 from the second face, past its circle's centre 1/2 behind it:
    /// the second foot is the farthest point of that circle from the point, not its nearest. A
    /// wedge outside (0, pi) is an error.
    #[test]
    fn sizes_with_no_chamfer_on_the_section_are_not_an_error() {
        let chord = offsets(1.0, [-1.0, -1.0], ChamferSize::Chord(5.0)).unwrap();
        assert!(matches!(chord, Section::NoChamfer(_)), "{chord:?}");
        let behind = offsets(
            det::acos(0.4),
            [0.2, 0.0],
            ChamferSize::Distances([3.0, 1.0]),
        );
        assert!(matches!(behind, Ok(Section::NoChamfer(_))), "{behind:?}");
        let past = offsets(
            0.05 * crate::math::PI,
            [0.5, -2.0],
            ChamferSize::Distances([2.0, 0.1]),
        );
        assert!(matches!(past, Ok(Section::NoChamfer(_))), "{past:?}");
        assert!(offsets(4.0, [0.0, 0.0], ChamferSize::Distances([1.0, 1.0])).is_err());
    }

    /// The cone of radius 12 at z = 0 narrowing by 4 in 30 about the z axis.
    fn narrowing() -> ConeAbout {
        ConeAbout {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 12.0,
            tan_angle: -4.0 / 30.0,
        }
    }

    /// The cone cut through its axis by the plane y = 0, the material at y < 0 (#38176), at the
    /// middle of its edge, (10, 0, 15). With `t = 4/30` and `c = 1 / sqrt(1 + t^2)`, the section
    /// square to the ruling is the conic `Y^2 = 2 p X - (1 - t^2) X^2` of depth `Y` under the flat
    /// at `X` along it, `p = 10 / c`. Its point 1 from the edge has `t^2 X^2 + 2 p X = 1`, so
    /// `X = 1 / (p + sqrt(p^2 + t^2))` and `Y = sqrt(1 - X^2)`. The cone's unit normal there, to
    /// the axis, has the parts `(p - (1 - t^2) X) / D` along the flat and `-Y / D` down, `D = p +
    /// t^2 X`. So the offset from the cone is `r = (1 - X) D / (p - (1 - t^2) X)` and the one from
    /// the flat `Y - r Y / D`. The other side of the flat (a bore: the material at y < 0 outside
    /// the cone) has the flat's foot at X = -1 and the normal turned: `r = (1 + X) D / (p - (1 -
    /// t^2) X)` and `Y + r Y / D`.
    #[test]
    fn a_cone_s_foot_is_the_asked_distance_from_the_edge_on_its_own_section() {
        let t: f64 = 4.0 / 30.0;
        let c = 1.0 / (1.0 + t * t).sqrt();
        let p = 10.0 / c;
        let x = 1.0 / (p + (p * p + t * t).sqrt());
        let y = (1.0 - x * x).sqrt();
        let d = p + t * t * x;
        let along = (p - (1.0 - t * t) * x) / d;
        let at = Point3::new(10.0, 0.0, 15.0);
        // square to the ruling (-t, 0, 1) in the flat, towards the axis
        let inward = Vec3::new(-c, 0.0, -t * c);
        let down = Vec3::new(0.0, -1.0, 0.0);
        let solid = beside_a_cone(at, inward, down, &narrowing(), [1.0, 1.0]).unwrap();
        let r = (1.0 - x) / along;
        assert!(close(solid[1], r), "{solid:?} against {r}");
        assert!(close(solid[0], y - r * y / d), "{solid:?}");
        let bore = beside_a_cone(at, -inward, down, &narrowing(), [1.0, 1.0]).unwrap();
        let r = (1.0 + x) / along;
        assert!(close(bore[1], r), "{bore:?} against {r}");
        assert!(close(bore[0], y + r * y / d), "{bore:?}");
    }

    /// A cone that does not narrow is a cylinder, whose section is a circle: the offsets are
    /// those [`offsets`] gives there, on a flat through the axis and on one 9 beside it, where the
    /// circle of radius 12 meets the flat at `acos(-9 / 12)`.
    #[test]
    fn a_cylinder_s_offsets_are_its_circle_s() {
        let cylinder = ConeAbout {
            tan_angle: 0.0,
            ..narrowing()
        };
        for beside in [0.0_f64, 9.0] {
            let across = (144.0 - beside * beside).sqrt();
            let at = Point3::new(across, beside, 15.0);
            let into_flat = Vec3::new(-1.0, 0.0, 0.0);
            let into_cone = Vec3::new(beside / 12.0, -across / 12.0, 0.0);
            for size in [[1.0, 1.0], [0.8, 1.2]] {
                let got = beside_a_cone(at, into_flat, into_cone, &cylinder, size).unwrap();
                let wedge = det::acos(-beside / 12.0);
                let want = fits(wedge, [0.0, 1.0 / 12.0], ChamferSize::Distances(size));
                assert!(
                    close(got[0], want[0]) && close(got[1], want[1]),
                    "{beside} {size:?}: {got:?} against {want:?}"
                );
            }
        }
    }

    /// No chamfer: a distance past the cone's far side (20 across at that height), and one that
    /// is not positive.
    #[test]
    fn a_distance_a_cone_is_not_across_has_no_chamfer() {
        let c = 1.0 / (1.0_f64 + 16.0 / 900.0).sqrt();
        let at = Point3::new(10.0, 0.0, 15.0);
        let inward = Vec3::new(-c, 0.0, -4.0 / 30.0 * c);
        let down = Vec3::new(0.0, -1.0, 0.0);
        for size in [[1.0, 25.0], [1.0, 0.0], [f64::NAN, 1.0]] {
            let got = beside_a_cone(at, inward, down, &narrowing(), size);
            assert_eq!(got, None, "{size:?}");
        }
    }

    #[test]
    fn angle_limit_brackets_the_edge_connected_branch_on_curved_supports() {
        // Mixed flat/curved section: accepts 0.49, rejects 0.6 (setback behind edge), and has a
        // disconnected island around 0.8..1.0. Any oversized request must report the same ~0.5
        // limit on the branch starting at the edge.
        let pi = crate::math::PI;
        let (lim_a, _) = angle_limit(pi / 6.0, [0.0, 1.0], 2.8, pi / 4.0).unwrap();
        let (lim_b, _) = angle_limit(pi / 6.0, [0.0, 1.0], 3.6, pi / 4.0).unwrap();
        assert!((lim_a - 0.5).abs() < 1e-6, "got {lim_a}");
        assert!((lim_a - lim_b).abs() < 1e-12, "{lim_a} vs {lim_b}");
        for k in 1..32 {
            let d = lim_a * (f64::from(k) / 32.0);
            assert!(
                matches!(
                    offsets(
                        pi / 6.0,
                        [0.0, 1.0],
                        ChamferSize::DistanceAngle {
                            distance: d,
                            angle: pi / 4.0,
                        }
                    )
                    .unwrap(),
                    Section::Fits(_)
                ),
                "expected Fits at {d}"
            );
        }

        // Right-angle section of R = 0.2 cylinders: the edge-connected branch ends near 0.0789,
        // well below the disconnected island near 0.398. Subtracting 0.01 must still fit.
        let (lim_c, _) = angle_limit(0.5 * pi, [5.0, 5.0], 0.796, pi / 6.0).unwrap();
        assert!(lim_c > 0.07 && lim_c < 0.08, "got {lim_c}");
        assert!(matches!(
            offsets(
                0.5 * pi,
                [5.0, 5.0],
                ChamferSize::DistanceAngle {
                    distance: lim_c - 0.01,
                    angle: pi / 6.0,
                }
            )
            .unwrap(),
            Section::Fits(_)
        ));

        // Flat/curved section where the normals cross parallel (det == 0) before the ray misses:
        // the edge-connected branch must stop at that pole (~0.1318), not cross it.
        let (lim_p, _) = angle_limit(
            0.4418549329049143,
            [0.0, 3.2384382967441034],
            18.97,
            1.5806108879846377,
        )
        .unwrap();
        assert!(lim_p > 0.12 && lim_p < 0.135, "got {lim_p}");
        for k in 1..32 {
            let d = lim_p * (f64::from(k) / 32.0);
            assert!(
                matches!(
                    offsets(
                        0.4418549329049143,
                        [0.0, 3.2384382967441034],
                        ChamferSize::DistanceAngle {
                            distance: d,
                            angle: 1.5806108879846377,
                        }
                    )
                    .unwrap(),
                    Section::Fits(_)
                ),
                "expected Fits at {d}"
            );
        }
    }

    /// A chamfer has its ends at the asked distances whether or not it has offsets.
    #[test]
    fn a_chamfer_with_no_offsets_still_has_its_ends_where_asked() {
        // a flat 0.973 from the middle of a shaft of radius 2.182
        let (radius, off) = (2.182_f64, 0.973_f64);
        let wedge = det::acos(off / radius);
        let size = ChamferSize::Distances([0.359, 1.124]);
        let kappa = [0.0, 1.0 / radius];
        assert!(matches!(
            offsets(wedge, kappa, size).unwrap(),
            Section::NoChamfer(_)
        ));
        let made = cut(wedge, kappa, size).unwrap().unwrap();
        assert!(!made.held);
        for (foot, d) in made.feet.into_iter().zip([0.359, 1.124]) {
            assert!(
                close(det::hypot(foot[0], foot[1]), d),
                "{foot:?} against {d}"
            );
        }
        // the shaft's end is on its circle
        let [x, y] = made.feet[1];
        let m = [det::sin(wedge), -det::cos(wedge)];
        assert!(close(
            det::hypot(x - radius * m[0], y - radius * m[1]),
            radius
        ));
        // the point inside is between the flat and the chamfer's line
        assert!(made.inside[1] > 0.0);
    }

    /// What a chamfer takes off is what lies between its line and the faces' own curves: on a face
    /// that bulges past the straight line to its end the bulge too, and on a hollow one nothing of
    /// what lies across the hollow.
    #[test]
    fn a_cut_takes_what_lies_between_its_line_and_the_faces() {
        let right = 0.5 * crate::math::PI;
        let takes = |bend: f64, sizes: [f64; 2], x: V| {
            let kappa = [0.0, bend];
            let made = cut(right, kappa, ChamferSize::Distances(sizes)).unwrap();
            made.unwrap().takes(right, kappa, x, 1e-6)
        };
        // two flats: the triangle, the points on the flats with it, its own two ends not
        assert!(takes(0.0, [1.0, 1.0], [0.3, 0.3]));
        assert!(takes(0.0, [1.0, 1.0], [0.5, 0.0]));
        for x in [[0.6, 0.6], [-0.1, 0.1], [1.0, 0.0], [0.0, 1.0]] {
            assert!(!takes(0.0, [1.0, 1.0], x), "{x:?}");
        }
        // a bar of radius 1 round (1, 0): its wall is past the straight line to the chamfer's end
        assert!(takes(1.0, [0.5, 1.2], [0.2, 0.6]));
        assert!(!takes(1.0, [0.5, 1.2], [0.1, 0.6]));
        // a hollow of radius 1 round (-1, 0): nothing in it, and nothing on its far side
        assert!(takes(-1.0, [2.0, 1.0], [0.1, 0.3]));
        assert!(!takes(-1.0, [2.0, 1.0], [-0.3, 0.3]));
        assert!(!takes(-1.0, [2.0, 1.0], [-3.0, 1.0]));
    }

    /// No cut where there is no such chamfer: a distance wider than the circle, a line that misses
    /// the other face, one that runs through a face, and one that passes outside the edge (a thin
    /// crescent, radii 7.618 and 6.81, 4.391 apart, chamfered 9.522 by 0.857).
    #[test]
    fn a_size_that_does_not_exist_has_no_cut() {
        let right = 0.5 * crate::math::PI;
        let none = |wedge, kappa, size| cut(wedge, kappa, size).unwrap().is_none();
        assert!(none(right, [1.0, 0.0], ChamferSize::Distances([2.1, 1.0])));
        assert!(none(
            101.54_f64.to_radians(),
            [-0.5, -0.2],
            ChamferSize::DistanceAngle {
                distance: 3.0,
                angle: 45.0_f64.to_radians(),
            }
        ));
        assert!(none(right, [-1.0, 0.0], ChamferSize::Distances([1.0, 0.1])));
        assert!(none(
            34.868_607_f64.to_radians(),
            [1.0 / 7.618, -1.0 / 6.81],
            ChamferSize::Distances([9.522, 0.857])
        ));
    }
}

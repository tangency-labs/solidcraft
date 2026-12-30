//! A curvature round (the G^n section, n >= 2) of one radius between two faces with one axis:
//! a plane square to a cylinder's or cone's axis, two coaxial cylinders or cones
//! (`docs/generic-blend.md` §4: "a G^n section with rotational symmetry is that section
//! revolved").
//!
//! There a turn about the axis carries the faces, the ball and so the section onto themselves:
//! the section is one curve of a half-plane through the axis, the same at every station. So the
//! round's net is one station's control points, each turned on its own circle: the tensor
//! product of the section's rational rows and the rational quadratic arcs the wall itself is
//! made of, on the wall's own turning parameter. It is exact but for the station's own accuracy
//! ([`super::recertify::precision_floor`]), and needs one station where the traced build proves
//! a cubic Hermite net span by span round the whole turn, each span with its own equal area
//! thumbweight: seconds to a minute for the rim of one hole.
//!
//! The definition's leader is the wall's circle through its foot, whose normal plane is the
//! half-plane of the section. Its certificate on reload ([`super::recertify`] with "Certify
//! geometry" on) is read from the definition alone ([`revolved_distance`]): the faces proved to
//! share an axis, the leader proved a circle about it, one station solved, and the net compared
//! with that station's rows turned along the leader.
//!
//! Anything else is left to the traced build (`None`): a law or two offsets, faces that share no
//! axis, a face whose net is not a turned profile, a round run on past what its wall's arcs
//! hold, a section that reaches the axis, a traced rail that is not this ball's, or a result
//! that does not evaluate back onto its faces.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                    | Upstream |
//! |-------------------------|----------|
//! | [`revolved_round`]      | none     |
//! | [`revolved_distance`]   | none     |
//!
//! Deviations: none (no upstream counterpart).

use super::form::gn_form_normalized;
use super::interval::Ivl;
use super::recertify::{
    extrapolate_curve, net_distance, pieces, precision_floor, section_growth, Hpt,
};
use super::section::{foot, param, GnSectionFsg, StationSystem, GN_THUMBWEIGHT_EQUAL_AREA};
use super::series::Trunc;
use super::station::{as_b_spline, GnStation};
use super::tay::{gn_half_angle, gn_target, GnAreaCells, Tay};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
use crate::nurbs::knots::Side;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
use crate::surface::surface::{Surface, SurfaceKind};
use core::cmp::Ordering;

/// How far, relative to its size, a round's faces may be from sharing one axis and its leader
/// from a circle about it: rounding of their placements and of the moves they are read after, a
/// few units in the last place, far below the bound's floor. What there is of it is added to the
/// bound.
const AXIS_REL: f64 = 1.0e3 * f64::EPSILON;

/// The same per unit of the round's distance from the origin: moving the faces and the leader to
/// the round's own frame rounds each of their points on its own ([`super::wall_plane`]'s
/// allowance for its leader).
const WORLD_REL: f64 = 64.0 * f64::EPSILON;

/// A foot moves by a face's displacement over the sine of the wedge; the bound takes this many
/// times what the faces and the leader are off their axis for the two feet and the ball's
/// centre.
const DISPLACED: f64 = 8.0;

/// How many inner points of a traced rail are checked against the section's circle.
const RAIL_SAMPLES: u32 = 7;

/// Whether `x` is above zero (false for NaN).
fn positive(x: f64) -> bool {
    x.partial_cmp(&0.0) == Some(Ordering::Greater)
}

/// Whether `x <= y` (false for NaN).
fn at_most(x: f64, y: f64) -> bool {
    matches!(x.partial_cmp(&y), Some(Ordering::Less | Ordering::Equal))
}

/// The axis two faces turn about, and how far they are from sharing it.
#[derive(Clone, Copy, Debug)]
struct Axis {
    o: Point3,
    a: Vec3,
    /// The most a point of a face within the size asked is off its place about this axis.
    off: f64,
}

impl Axis {
    /// The axis of `faces`, one of them a cylinder, cone or torus and the other one too, a
    /// sphere centred on the axis or a plane square to it, each within `room` over a round of
    /// `size`.
    fn of(faces: [&Surface; 2], size: f64, room: f64) -> Option<Self> {
        let [f0, f1] = faces;
        let forms = [
            AnalyticSupport::of(f0)?.implicit(),
            AnalyticSupport::of(f1)?.implicit(),
        ];
        let (o, a) = forms.iter().find_map(|f| match *f {
            Implicit::Cone { origin, axis, .. } => Some((origin, axis)),
            Implicit::Torus { centre, axis, .. } => Some((centre, axis)),
            _ => None,
        })?;
        let a = a.unitize().ok()?;
        let beside = |p: Point3| {
            let d = p - o;
            (d - a * d.dot(a)).length()
        };
        let mut off = 0.0_f64;
        for f in forms {
            let here = match f {
                Implicit::Plane { normal, .. } => normal.unitize().ok()?.cross(a).length() * size,
                Implicit::Cone { origin, axis, .. }
                | Implicit::Torus {
                    centre: origin,
                    axis,
                    ..
                } => {
                    beside(origin)
                        + axis.unitize().ok()?.cross(a).length() * (size + (origin - o).length())
                }
                Implicit::Sphere { centre, .. } => beside(centre),
            };
            off = off.max(here);
        }
        at_most(off, room).then_some(Self { o, a, off })
    }

    /// `x` as its height along the axis and its part square to it.
    fn split(&self, x: Point3) -> (f64, Vec3) {
        let d = x - self.o;
        let z = d.dot(self.a);
        (z, d - self.a * z)
    }

    /// The point at height `z` and `out` from the axis.
    fn at(&self, z: f64, out: Vec3) -> Point3 {
        self.o + self.a * z + out
    }
}

/// A rational quadratic arc of the unit circle about an axis: its homogeneous control
/// directions `(w D, w)` over a range of its parameter.
#[derive(Clone, Debug)]
struct Arc {
    s: [f64; 2],
    dirs: [Hpt; 3],
}

impl Arc {
    /// The direction in the middle, and how far the arc is from the unit circle square to `a`:
    /// `|D|^2 - 1` over it by the Bernstein form of `|w D|^2 - w^2`, degree 4, over the least
    /// weight squared (`||D| - 1| <= ||D|^2 - 1|`), and its largest part along `a`. `None` for a
    /// weight that is not positive.
    fn off_circle(&self, a: Vec3) -> Option<f64> {
        let [p, q, r] = self.dirs;
        let least = p.1.min(q.1).min(r.1);
        if !positive(least) {
            return None;
        }
        let g = |x: Hpt, y: Hpt| x.0.dot(y.0) - x.1 * y.1;
        let round = [
            g(p, p),
            g(p, q),
            (g(p, r) + 2.0 * g(q, q)) / 3.0,
            g(q, r),
            g(r, r),
        ]
        .iter()
        .fold(0.0_f64, |m, x| m.max(x.abs()));
        let along = self
            .dirs
            .iter()
            .fold(0.0_f64, |m, d| m.max(d.0.dot(a).abs()));
        let off = round / (least * least) + along / least;
        off.is_finite().then_some(off)
    }

    /// The unit direction at the middle of its range.
    fn middle(&self) -> Option<Vec3> {
        let [p, q, r] = self.dirs;
        (p.0 * 0.25 + q.0 * 0.5 + r.0 * 0.25).unitize().ok()
    }
}

/// The turning of a face of revolution's own net about the axis: the knots and the homogeneous
/// control directions of the rational quadratic its circles are made of, and which of the
/// net's parameters turns.
#[derive(Debug)]
struct Turning {
    knots: Vec<f64>,
    dirs: Vec<Hpt>,
    turns_v: bool,
}

impl Turning {
    fn of(net: &BSplineSurface, axis: &Axis, size: f64) -> Result<Option<Self>> {
        let c = net.canonical()?;
        let expand = |kn: &[f64], m: &[usize]| -> Vec<f64> {
            kn.iter()
                .zip(m)
                .flat_map(|(&x, &n)| core::iter::repeat_n(x, n))
                .collect()
        };
        let uk = expand(&c.u_knots, &c.u_multiplicities);
        let vk = expand(&c.v_knots, &c.v_multiplicities);
        let nu = uk.len().saturating_sub(c.u_degree + 1);
        let nv = vk.len().saturating_sub(c.v_degree + 1);
        if nu * nv != c.control_points.len() || nu == 0 || nv == 0 {
            return Ok(None);
        }
        let at = |turns_v: bool, i: usize, j: usize| -> Option<(Point3, f64)> {
            let q = if turns_v { j * nv + i } else { i * nv + j };
            let w = if c.weights.is_empty() {
                1.0
            } else {
                *c.weights.get(q)?
            };
            Some((*c.control_points.get(q)?, w))
        };
        for (turns_v, degree, count, rows, knots) in [
            (false, c.u_degree, nu, nv, &uk),
            (true, c.v_degree, nv, nu, &vk),
        ] {
            if degree != 2 || count < 3 {
                continue;
            }
            // the row farthest from the axis: its points on one height, its first on its circle
            let mut best: Option<(f64, usize)> = None;
            for j in 0..rows {
                let Some((p, _)) = at(turns_v, 0, j) else {
                    return Ok(None);
                };
                let out = axis.split(p).1.length();
                if best.is_none_or(|(b, _)| out > b) {
                    best = Some((out, j));
                }
            }
            let Some((radius, j)) = best.filter(|(r, _)| *r > AXIS_REL * size) else {
                continue;
            };
            let mut dirs = Vec::new();
            let mut level: Option<f64> = None;
            for i in 0..count {
                let Some((p, w)) = at(turns_v, i, j) else {
                    return Ok(None);
                };
                let (z, out) = axis.split(p);
                if (z - *level.get_or_insert(z)).abs() > AXIS_REL * size || !positive(w) {
                    break;
                }
                dirs.push((out * (w / radius), w));
            }
            if dirs.len() == count {
                return Ok(Some(Self {
                    knots: knots.clone(),
                    dirs,
                    turns_v,
                }));
            }
        }
        Ok(None)
    }

    /// Its arcs over `[lo, hi]` of its parameter, cut at its knots between, the first and last
    /// carried on where the range runs past them (each a rational quadratic, on the same circle
    /// past its ends): by the quadratic's blossom.
    fn arcs(&self, lo: f64, hi: f64) -> Option<Vec<Arc>> {
        if !positive(hi - lo) {
            return None;
        }
        let n = self.dirs.len();
        // the spans of positive length, by their first knot's index
        let spans: Vec<(usize, f64, f64)> = (2..n)
            .filter_map(|k| {
                let (a, b) = (*self.knots.get(k)?, *self.knots.get(k + 1)?);
                (b > a).then_some((k, a, b))
            })
            .collect();
        let mix = |a: Hpt, b: Hpt, x: f64, ta: f64, tb: f64| -> Hpt {
            let f = (x - ta) / (tb - ta);
            (a.0 * (1.0 - f) + b.0 * f, a.1 * (1.0 - f) + b.1 * f)
        };
        let blossom = |k: usize, x: f64, y: f64| -> Option<Hpt> {
            let t = |i: usize| self.knots.get(i).copied();
            let (t0, t1, t2, t3) = (t(k - 1)?, t(k)?, t(k + 1)?, t(k + 2)?);
            let d = |i: usize| self.dirs.get(i).copied();
            let (p, q, r) = (d(k - 2)?, d(k - 1)?, d(k)?);
            Some(mix(mix(p, q, x, t0, t2), mix(q, r, x, t1, t3), y, t1, t2))
        };
        // (a knot this close to an end of the range is that end)
        let near = 1.0e-9 * (hi - lo);
        let mut out = Vec::new();
        for (i, &(k, a, b)) in spans.iter().enumerate() {
            let from = if i == 0 || a <= lo + near { lo } else { a };
            let to = if i + 1 == spans.len() || b >= hi - near {
                hi
            } else {
                b
            };
            if to - from <= near
                || (i > 0 && a >= hi - near)
                || (i + 1 < spans.len() && b <= lo + near)
            {
                continue;
            }
            out.push(Arc {
                s: [from, to],
                dirs: [
                    blossom(k, from, from)?,
                    blossom(k, from, to)?,
                    blossom(k, to, to)?,
                ],
            });
        }
        (!out.is_empty()).then_some(out)
    }
}

/// The section of one station in the half-plane through the axis: its control points' heights and
/// distances from the axis with their weights, from the first foot to the second, how far they
/// are off that half-plane, and the ball's centre there.
struct Profile {
    points: Vec<[f64; 3]>,
    off: f64,
    centre: [f64; 2],
}

impl Profile {
    /// The section of `st`, in the half-plane from the axis along the unit vector `out`.
    fn of(st: &GnStation, axis: &Axis, out: Vec3, order: usize, thumbweight: f64) -> Option<Self> {
        let thumbweight = if thumbweight == GN_THUMBWEIGHT_EQUAL_AREA {
            st.w
        } else {
            thumbweight
        };
        let form = gn_form_normalized(order, thumbweight);
        let mut points = Vec::new();
        let mut off = 0.0_f64;
        for (j, &w) in form.w.iter().enumerate() {
            let mut p = Vec3::ZERO;
            for (f, gf) in form.g.iter().enumerate() {
                for (e, g) in gf.iter().enumerate().take(order + 1) {
                    p += foot(st, f, 0, e) * *g.get(j)?;
                }
            }
            if !positive(w) {
                return None;
            }
            let (z, side) = axis.split(p * (1.0 / w));
            let r = side.dot(out);
            off = off.max((side - out * r).length());
            points.push([z, r, w]);
        }
        let [x, y, z] = &st.v.a;
        let (height, side) = axis.split(Vec3::new(x.at(0, 0), y.at(0, 0), z.at(0, 0)));
        Some(Self {
            points,
            off,
            centre: [height, side.dot(out)],
        })
    }

    /// An arc's rows of it: its control points turned along `arc`, homogeneous, `[along the
    /// turn][across]`.
    fn turned(&self, axis: &Axis, arc: &Arc) -> Vec<Vec<Hpt>> {
        arc.dirs
            .iter()
            .map(|&(d, w)| {
                self.points
                    .iter()
                    .map(|&[z, r, v]| (axis.at(z, d * (r / w)) * (w * v), w * v))
                    .collect()
            })
            .collect()
    }
}

/// A rational quadratic curve on `arcs`, its Bezier pieces' control points `at` each direction
/// (homogeneous, `(w D, w)`) and its Greville parameter.
fn curve_on(
    model: &BSplineCurve,
    dim: u64,
    arcs: &[Arc],
    rational: bool,
    at: impl Fn(Hpt, f64) -> Point3,
) -> Result<BSplineCurve> {
    let (knots, mults) = arc_knots(arcs);
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (i, arc) in arcs.iter().enumerate() {
        let [from, to] = arc.s;
        let along = [from, 0.5 * (from + to), to];
        for (&d, s) in arc.dirs.iter().zip(along).skip(usize::from(i > 0)) {
            points.push(at(d, s));
            weights.push(d.1);
        }
    }
    let mut c = model.clone();
    c.set_canonical(&CanonicalData {
        dim,
        degree: 2,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mults,
        knots: &knots,
        knot_type: KnotType::Unspecified,
        weights: rational.then_some(weights.as_slice()),
        trim: None,
    })?;
    Ok(c)
}

/// The knots of a curve of quadratic pieces on `arcs`, and their multiplicities.
fn arc_knots(arcs: &[Arc]) -> (Vec<f64>, Vec<usize>) {
    let mut knots: Vec<f64> = arcs.iter().map(|a| a.s[0]).collect();
    knots.extend(arcs.last().map(|a| a.s[1]));
    let mut mults = vec![2; knots.len()];
    if let Some(m) = mults.first_mut() {
        *m = 3;
    }
    if let Some(m) = mults.last_mut() {
        *m = 3;
    }
    (knots, mults)
}

/// The curvature round of `order`, `thumbweight` and the ball's `radius` between the two faces
/// under `offsets` (the solver's offset surfaces, whatever they are set to), where they share an
/// axis: the net by its definition on the wall's turning, and the rails, uv curves and centre line
/// replaced by the net's rows. `None` (nothing changed) where they do not or the round is not such
/// a section turned (module notes).
///
/// # Errors
///
/// Those of the evaluations and the station; a failure of the closed form itself is `None`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn revolved_round(
    k: &Kernel,
    tol: f64,
    (order, thumbweight, radius): (usize, f64, f64),
    center: &mut BSplineCurve,
    rails: [&mut BSplineCurve; 2],
    offsets: [&Surface; 2],
    uvs: [&mut BSplineCurve; 2],
) -> Result<Option<Surface>> {
    let (SurfaceKind::OffsetSurface(o0), SurfaceKind::OffsetSurface(o1)) =
        (offsets[0].kind(), offsets[1].kind())
    else {
        return Ok(None);
    };
    let faces = [o0.base_surface(), o1.base_surface()];
    if order < 2 || !positive(tol) || !positive(radius) || !radius.is_finite() {
        return Ok(None);
    }
    let ivl = rails[0].natural_interval();
    let (c0, c1) = (ivl.min(), ivl.max());
    if !positive(c1 - c0) {
        return Ok(None);
    }
    // the size the axis is asked over: the rails' ends from a point of it
    let ends = [
        rails[0].evaluate_point(c0)?,
        rails[1].evaluate_point(c0)?,
        rails[0].evaluate_point(0.5 * (c0 + c1))?,
    ];
    let spread = ends
        .iter()
        .fold(radius, |m, &p| m.max((p - ends[0]).length()));
    let Some(anchor) = faces
        .iter()
        .find_map(|f| match AnalyticSupport::of(f)?.implicit() {
            Implicit::Cone { origin, .. } => Some(origin),
            Implicit::Torus { centre, .. } => Some(centre),
            _ => None,
        })
    else {
        return Ok(None);
    };
    let size = ends
        .iter()
        .fold(spread.max(1.0), |m, &p| m.max((p - anchor).length()));
    let far = ends.iter().fold(0.0_f64, |m, p| m.max(p.length())) + 2.0 * size;
    let room = AXIS_REL * size + WORLD_REL * far;
    let Some(axis) = Axis::of(faces, size, room) else {
        return Ok(None);
    };
    // the ball's sides, as the traced build reads them
    let centre0 = center.evaluate_point(c0)?;
    let mut sides = [0.0_f64; 2];
    let mut ends_uv = [[Point3::ZERO; 2]; 2];
    for (f, face) in faces.into_iter().enumerate() {
        let (Some(uv), Some(rail)) = (uvs.get(f), rails.get(f)) else {
            return Ok(None);
        };
        let q = uv.evaluate_point(c0)?;
        let normal = face
            .evaluate_normal(k, Point2::new(q.x, q.y), Side::Left, Side::Left)?
            .unitize()?;
        let up = (centre0 - rail.evaluate_point(c0)?).dot(normal) >= 0.0;
        if let (Some(s), Some(e)) = (sides.get_mut(f), ends_uv.get_mut(f)) {
            *s = if up { 1.0 } else { -1.0 };
            *e = [q, uv.evaluate_point(c1)?];
        }
    }
    // each face's arcs over what its traced rail covers, on the rails' parameter
    let mut turned: [Option<(Vec<Arc>, bool)>; 2] = [None, None];
    for ((slot, face), [from, to]) in turned.iter_mut().zip(faces).zip(ends_uv) {
        if matches!(face.kind(), SurfaceKind::Plane(_)) {
            continue;
        }
        let Some(net) = as_b_spline(k, face)? else {
            return Ok(None);
        };
        let Some(turning) = Turning::of(&net, &axis, size)? else {
            return Ok(None);
        };
        let (a, b) = if turning.turns_v {
            (from.y, to.y)
        } else {
            (from.x, to.x)
        };
        let Some(mut arcs) = turning.arcs(a.min(b), a.max(b)) else {
            return Ok(None);
        };
        for arc in &mut arcs {
            arc.s = arc.s.map(|u| c0 + (u - a) * (c1 - c0) / (b - a));
            if b < a {
                arc.s.reverse();
                arc.dirs.reverse();
            }
        }
        if b < a {
            arcs.reverse();
        }
        if let Some(first) = arcs.first_mut() {
            first.s[0] = c0;
        }
        if let Some(last) = arcs.last_mut() {
            last.s[1] = c1;
        }
        *slot = Some((arcs, turning.turns_v));
    }
    // the turning the round takes: its wall's, or that of two walls that turn alike
    let (iw, arcs) = match &turned {
        [Some((a, _)), None] => (0, a.clone()),
        [None, Some((b, _))] => (1, b.clone()),
        [Some((a, _)), Some((b, _))] => {
            let alike = a.len() == b.len()
                && a.iter().zip(b).all(|(x, y)| {
                    let same = |p: f64, q: f64| (p - q).abs() <= 1.0e-12 * (c1 - c0).max(c1.abs());
                    same(x.s[0], y.s[0])
                        && same(x.s[1], y.s[1])
                        && x.dirs.iter().zip(&y.dirs).all(|(p, q)| {
                            (p.0 * (1.0 / p.1) - q.0 * (1.0 / q.1)).length() <= AXIS_REL
                                && (p.1 * y.dirs[0].1 - q.1 * x.dirs[0].1).abs()
                                    <= AXIS_REL * p.1 * y.dirs[0].1
                        })
                });
            if !alike {
                return Ok(None);
            }
            (0, a.clone())
        }
        [None, None] => return Ok(None),
    };
    for arc in &arcs {
        if !arc
            .off_circle(axis.a)
            .is_some_and(|off| at_most(off, AXIS_REL))
        {
            return Ok(None);
        }
    }
    let Some(first) = arcs.first() else {
        return Ok(None);
    };
    // one station, in the middle of the first arc, its leader the wall's circle through its foot
    let wall_rail: &BSplineCurve = if iw == 0 { rails[0] } else { rails[1] };
    let (height, side) = axis.split(wall_rail.evaluate_point(c0)?);
    let out = side.length();
    let leader_radius = if out > 0.1 * radius { out } else { radius };
    let leader = curve_on(wall_rail, 3, &arcs, true, |(d, w), _| {
        axis.at(height, d * (leader_radius / w))
    })?;
    let s0 = 0.5 * (first.s[0] + first.s[1]);
    let Some(out0) = first.middle() else {
        return Ok(None);
    };
    // its seed: the first station's feet, turned
    let mut seed = [0.0_f64; 4];
    for f in 0..2 {
        let (Some(face), Some(&[from, to]), Some(turn)) =
            (faces.get(f), ends_uv.get(f), turned.get(f))
        else {
            return Ok(None);
        };
        let q = if let Some((_, turns_v)) = turn {
            let part = (s0 - c0) / (c1 - c0);
            if *turns_v {
                Point2::new(from.x, from.y + (to.y - from.y) * part)
            } else {
                Point2::new(from.x + (to.x - from.x) * part, from.y)
            }
        } else {
            let Some(plane) = super::wall_plane::PlaneFrame::of(face) else {
                return Ok(None);
            };
            let Some(rail) = rails.get(f) else {
                return Ok(None);
            };
            let (z, side) = axis.split(rail.evaluate_point(c0)?);
            plane.uv(axis.at(z, out0 * side.length()))
        };
        if let Some([x, y]) = seed.get_mut(2 * f..2 * f + 2) {
            *x = q.x;
            *y = q.y;
        }
    }
    let equal_area = thumbweight == GN_THUMBWEIGHT_EQUAL_AREA;
    let system = StationSystem {
        faces,
        leader: &leader,
        r: [radius, radius],
        side: sides,
        tr: Trunc::new(0, order)?,
        n: order,
        equal_area,
        law: None,
    };
    let station = system.solve_after(k, s0, seed, None)?;
    let Some(profile) = Profile::of(&station, &axis, out0, order, thumbweight) else {
        return Ok(None);
    };
    if !at_most(profile.off, 1.0e-3 * tol)
        || profile.points.iter().any(|p| !positive(p[1] - 10.0 * tol))
    {
        return Ok(None);
    }
    // the traced rails are this ball's, round the whole run
    for (rail, end) in rails
        .iter()
        .zip([profile.points.first(), profile.points.last()])
    {
        let Some(&[z, r, _]) = end else {
            return Ok(None);
        };
        for i in 0..=RAIL_SAMPLES + 1 {
            let s = c0 + (c1 - c0) * f64::from(i) / f64::from(RAIL_SAMPLES + 1);
            let (height, side) = axis.split(rail.evaluate_point(s)?);
            if det::hypot(height - z, side.length() - r) > tol {
                return Ok(None);
            }
        }
    }
    // the net
    let (knots, mults) = arc_knots(&arcs);
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (i, arc) in arcs.iter().enumerate() {
        for row in profile.turned(&axis, arc).iter().skip(usize::from(i > 0)) {
            for &(p, w) in row {
                points.push(p * (1.0 / w));
                weights.push(w);
            }
        }
    }
    let (lo, hi) = weights
        .iter()
        .fold((f64::INFINITY, 0.0_f64), |(lo, hi), &w| {
            (lo.min(w), hi.max(w))
        });
    if !positive(lo) {
        return Ok(None);
    }
    let scale = 1.0 / (lo * hi).sqrt();
    for w in &mut weights {
        *w *= scale;
    }
    let across = profile.points.len();
    let net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 2,
        v_degree: across - 1,
        control_points: &points,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &mults,
        v_multiplicities: &[across, across],
        u_knots: &knots,
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: Some(&weights),
        uv_domain: None,
    })?;
    // the net's rows: its rails, their uv curves and the centre line
    let mut new_rails = Vec::new();
    let mut new_uvs = Vec::new();
    for f in 0..2 {
        let (Some(face), Some(rail), Some(uv), Some(turn), Some(&[from, to])) = (
            faces.get(f),
            rails.get(f),
            uvs.get(f),
            turned.get(f),
            ends_uv.get(f),
        ) else {
            return Ok(None);
        };
        let Some(&[z, r, _]) = (if f == 0 {
            profile.points.first()
        } else {
            profile.points.last()
        }) else {
            return Ok(None);
        };
        let at = |(d, w): Hpt, _: f64| axis.at(z, d * (r / w));
        new_rails.push(curve_on(rail, 3, &arcs, true, at)?);
        new_uvs.push(if let Some((_, turns_v)) = turn {
            let fixed = param(&station, 2 * f + usize::from(!*turns_v), 0, 0);
            curve_on(uv, uv.dim, &arcs, false, |_, s| {
                let part = (s - c0) / (c1 - c0);
                if *turns_v {
                    Point3::new(fixed, from.y + (to.y - from.y) * part, 0.0)
                } else {
                    Point3::new(from.x + (to.x - from.x) * part, fixed, 0.0)
                }
            })?
        } else {
            let Some(plane) = super::wall_plane::PlaneFrame::of(face) else {
                return Ok(None);
            };
            curve_on(uv, uv.dim, &arcs, true, |d, s| {
                let q = plane.uv(at(d, s));
                Point3::new(q.x, q.y, 0.0)
            })?
        });
    }
    let [height, out] = profile.centre;
    let new_centre = curve_on(center, 3, &arcs, true, |(d, w), _| {
        axis.at(height, d * (out / w))
    })?;
    // the uv curves on the faces are the rails, all along
    for (&a, &b) in knots.iter().zip(knots.iter().skip(1)) {
        for part in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let s = a + (b - a) * part;
            for ((face, uv), rail) in faces.into_iter().zip(&new_uvs).zip(&new_rails) {
                let q = uv.evaluate_point(s)?;
                let on = face.evaluate_point(k, Point2::new(q.x, q.y))?;
                if !at_most((on - rail.evaluate_point(s)?).length(), 1.0e-3 * tol) {
                    return Ok(None);
                }
            }
        }
    }
    let [uv0, uv1] = new_uvs.as_slice() else {
        return Ok(None);
    };
    let Ok(order_u32) = u32::try_from(order) else {
        return Ok(None);
    };
    // the bound: three floors, one for the station the net is of, one for the station a reading
    // solves, one for the arithmetic between, and what the faces are off one axis
    let floor = precision_floor(k, faces, order_u32, &net)?;
    let input = BlendDefinitionInput {
        supports: faces,
        sides,
        offsets: [radius, radius],
        law: None,
        order: order_u32,
        thumbweight,
        leader: &leader,
        seeds: [uv0, uv1],
        bound: 3.0 * floor + DISPLACED * (axis.off + room),
        chamfer: None,
    };
    let blend = ProceduralBlend::create(k, &net, &input, |n, w| {
        GnSectionFsg::is_valid(n as usize, w)
    })?;
    if revolved_distance(k, &blend, input.bound, 0.0, far)?.is_none() {
        return Ok(None);
    }
    // and against the definition's own evaluation, on every arc (a check of the reading of the
    // faces, not the proof)
    for arc in &arcs {
        let s = arc.s[0] + 0.3 * (arc.s[1] - arc.s[0]);
        for t in [0.0, 0.4, 1.0] {
            let exact = super::definition::evaluate_definition(k, &blend, s, t, 0, 0, false)?;
            let Some(e) = exact.first().and_then(|r| r.first()).copied() else {
                return Ok(None);
            };
            let n = net.evaluate_point(Point2::new(s, t))?;
            if !at_most((n - e).length(), 2.0 * input.bound + 1.0e-9) {
                return Ok(None);
            }
        }
    }
    let [rail0, rail1] = rails;
    let [old0, old1] = uvs;
    let (Ok([r0, r1]), Ok([u0, u1])) = (
        <[BSplineCurve; 2]>::try_from(new_rails),
        <[BSplineCurve; 2]>::try_from(new_uvs),
    ) else {
        return Ok(None);
    };
    (*rail0, *rail1, *old0, *old1, *center) = (r0, r1, u0, u1, new_centre);
    Ok(Some(Surface::from(blend)))
}

/// The certified distance of a blend's net from its definition, and the equal area thumbweight's
/// enclosure, where the definition is a curvature round of one radius between two faces with one
/// axis and its leader a circle about it (the build's, [`revolved_round`]); `None` where it is
/// not, or where the net is not proved within `bound` this way (the caller then proves it as a
/// traced net). `shift` is the rounding of the move into the frame it is given in, `reach`
/// the blend's farthest control point from the origin before it.
///
/// A turn about the axis carries each face onto itself, so also the feet, the ball's centre and
/// the jets of a station at any point of the leader onto those at any other, and with them the
/// section and its equal area thumbweight. The definition is then one station's rows turned
/// along the leader, `H`, up to that station's accuracy (the floor) and what the faces and the
/// leader are off the axis. For each Bezier piece of the net, `|B - H|` is bounded by the two
/// control nets ([`net_distance`]), H cut to the piece; past the section's range the floor grows
/// as the continued section's does ([`section_growth`]).
///
/// # Errors
///
/// Those of the evaluations and the station; a net that is not this form is `None`.
#[allow(clippy::type_complexity)]
pub(super) fn revolved_distance(
    k: &Kernel,
    pb: &ProceduralBlend,
    bound: f64,
    shift: f64,
    reach: f64,
) -> Result<Option<(f64, Option<[f64; 2]>)>> {
    let def = pb.definition();
    let order = def.order as usize;
    if order < 2
        || def.law.is_some()
        || def.chamfer.is_some()
        || def.offsets[0] != def.offsets[1]
        || !positive(bound)
    {
        return Ok(None);
    }
    let radius = def.offsets[0];
    let faces = pb.supports();
    // the leader: rational quadratic arcs on one circle about the faces' axis
    let c = def.leader.canonical()?;
    if c.degree != 2 || c.weights.len() != c.control_points.len() || c.control_points.len() < 3 {
        return Ok(None);
    }
    let Some(anchor) = faces
        .iter()
        .find_map(|f| match AnalyticSupport::of(f)?.implicit() {
            Implicit::Cone { origin, .. } => Some(origin),
            Implicit::Torus { centre, .. } => Some(centre),
            _ => None,
        })
    else {
        return Ok(None);
    };
    let size = c.control_points.iter().fold(radius.max(1.0), |m, &p| {
        m.max((p - anchor).length() + radius)
    });
    let room = AXIS_REL * size + WORLD_REL * reach;
    let Some(axis) = Axis::of(faces, size, room) else {
        return Ok(None);
    };
    let Some(&start) = c.control_points.first() else {
        return Ok(None);
    };
    let (level, side) = axis.split(start);
    let leader_radius = side.length();
    if !positive(leader_radius) {
        return Ok(None);
    }
    let mut off = axis.off;
    let turning = Turning {
        knots: c
            .knots
            .iter()
            .zip(&c.knot_multiplicities)
            .flat_map(|(&x, &m)| core::iter::repeat_n(x, m))
            .collect(),
        dirs: c
            .control_points
            .iter()
            .zip(&c.weights)
            .map(|(&p, &w)| {
                let (z, out) = axis.split(p);
                off = off.max((z - level).abs());
                (out * (w / leader_radius), w)
            })
            .collect(),
        turns_v: false,
    };
    let (Some(&s_lo), Some(&s_hi)) = (c.knots.first(), c.knots.last()) else {
        return Ok(None);
    };
    let Some(arcs) = turning.arcs(s_lo, s_hi) else {
        return Ok(None);
    };
    for arc in &arcs {
        let Some(from_circle) = arc.off_circle(axis.a) else {
            return Ok(None);
        };
        off = off.max(from_circle * size);
    }
    if !at_most(off, 2.0 * room) {
        return Ok(None);
    }
    // one station
    let Some(first) = arcs.first() else {
        return Ok(None);
    };
    let s0 = 0.5 * (first.s[0] + first.s[1]);
    let Some(out0) = first.middle() else {
        return Ok(None);
    };
    let (w0, w1) = (
        def.seeds[0].evaluate_point(s0)?,
        def.seeds[1].evaluate_point(s0)?,
    );
    let equal_area = def.thumbweight == GN_THUMBWEIGHT_EQUAL_AREA;
    let system = StationSystem {
        faces,
        leader: &def.leader,
        r: def.offsets,
        side: def.sides,
        tr: Trunc::new(0, order)?,
        n: order,
        equal_area,
        law: None,
    };
    let station = system.solve_after(k, s0, [w0.x, w0.y, w1.x, w1.y], None)?;
    let Some(profile) = Profile::of(&station, &axis, out0, order, def.thumbweight) else {
        return Ok(None);
    };
    let floor = precision_floor(k, faces, def.order, pb.net())? + shift;
    let apart = DISPLACED * off + profile.off;
    let vary = if equal_area {
        let Some(range) = thumbweight_range(k, &station, order, radius, floor + apart) else {
            return Ok(None);
        };
        Some(range)
    } else {
        None
    };
    let v_hi = profile.points.iter().fold(0.0_f64, |m, p| m.max(p[2]));
    let Ok(net_pieces) = pieces(pb, profile.points.len(), 2) else {
        return Ok(None);
    };
    let mut achieved = 0.0_f64;
    for piece in &net_pieces {
        k.check_cancelled("blend::fillet_section::revolved")?;
        let ([a, b], [t0, t1]) = (piece.s, piece.t);
        if !(positive(b - a) && positive(t1 - t0) && t0.is_finite() && t1.is_finite()) {
            return Ok(None);
        }
        // (a piece lies on one of the leader's arcs, or runs on from an end one; the arc is
        // carried on with the leader's own blossom)
        let room = 1.0e-9 * (b - a);
        if a < s_lo - room || b > s_hi + room {
            return Ok(None);
        }
        let Some(mut cut) = turning.arcs(a.max(s_lo), b.min(s_hi)) else {
            return Ok(None);
        };
        let (Some(arc), None) = (cut.pop(), cut.pop()) else {
            return Ok(None);
        };
        let whole = profile.turned(&axis, &arc);
        let beyond = t0 < 0.0 || t1 > 1.0;
        let mut rounding = 0.0_f64;
        let mut rows = Vec::new();
        for row in whole {
            if t0 == 0.0 && t1 == 1.0 {
                rows.push(row);
            } else {
                let (cut, err) = extrapolate_curve(&row, t0, t1)?;
                rounding = rounding.max(err);
                rows.push(cut);
            }
        }
        let mut dist = net_distance(&piece.net, &rows)?;
        if rounding > 0.0 {
            // (as `recertify` counts a re-expression's rounding)
            let (w_min, reach) = rows
                .iter()
                .flatten()
                .fold((f64::INFINITY, 0.0_f64), |(m, r), &(p, w)| {
                    (m.min(w), r.max(p.length() / w))
                });
            if !positive(w_min - rounding) {
                return Ok(None);
            }
            dist += rounding * (2.0 + reach) / (w_min - rounding);
        }
        let grown = if beyond {
            // the section's own weights past its range, those of the turn left out
            let (cut, err) = extrapolate_curve(
                &profile
                    .points
                    .iter()
                    .map(|p| (Vec3::ZERO, p[2]))
                    .collect::<Vec<Hpt>>(),
                t0,
                t1,
            )?;
            let v_lo = cut.iter().fold(f64::INFINITY, |m, q| m.min(q.1)) - err;
            let reach = (2.0 * t0 - 1.0).abs().max((2.0 * t1 - 1.0).abs());
            let grown = section_growth(
                def.order,
                profile.points.len(),
                reach,
                [t0, t1],
                [v_hi, v_lo],
                Some(vary.unwrap_or([def.thumbweight; 2])),
            );
            match grown {
                Ok(g) => g.max(1.0),
                Err(_) => return Ok(None),
            }
        } else {
            1.0
        };
        let total = dist + grown * (apart + floor);
        if !at_most(total, bound) {
            return Ok(None);
        }
        achieved = achieved.max(total);
    }
    Ok(Some((achieved, vary)))
}

/// The equal area thumbweight's range over a round whose feet and centre are within `moved` of
/// `st`'s: the roots of the area's equation for every wedge that allows
/// ([`super::certificate::gn_w_root`]). `None` where it is not enclosed.
fn thumbweight_range(
    k: &Kernel,
    st: &GnStation,
    order: usize,
    radius: f64,
    moved: f64,
) -> Option<[f64; 2]> {
    let [x, y, z] = &st.v.a;
    let v = Vec3::new(x.at(0, 0), y.at(0, 0), z.at(0, 0));
    let (e0, e1) = (foot(st, 0, 0, 0) - v, foot(st, 1, 0, 0) - v);
    let cos = e0.dot(e1) / (radius * radius);
    // each of the two radii moves by at most twice `moved`; the last term is the arithmetic's
    let m = 2.0 * moved / radius;
    let wide = 2.0 * m * (1.0 + m) + 16.0 * f64::EPSILON;
    let mut wedge = Tay::<Ivl>::zero();
    wedge.set(0, Ivl::new(cos - wide, cos + wide));
    let target = gn_target(&gn_half_angle(&wedge)).at(0);
    let mut cells = GnAreaCells::default();
    cells.init(order, st.w - 1.0e-6, st.w + 1.0e-6, 1);
    let w = super::certificate::gn_w_root(k, &mut cells, st.w, target)?;
    Some([w.lo, w.hi])
}

#[cfg(test)]
mod tests {
    use super::super::recertify::recertify;
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::math::Vec2;
    use crate::surface::offset_surface::OffsetSurface;
    use crate::surface::plane::Plane;

    /// The tolerance the round is asked to.
    const TOL: f64 = 1.0e-3;
    const HALF: f64 = core::f64::consts::FRAC_1_SQRT_2;
    /// The nine points of a unit circle's four rational quadratic arcs.
    const RING: [(f64, f64); 9] = [
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
        (-1.0, 1.0),
        (-1.0, 0.0),
        (-1.0, -1.0),
        (0.0, -1.0),
        (1.0, -1.0),
        (1.0, 0.0),
    ];
    const KNOTS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
    const MULTS: [usize; 5] = [3, 2, 2, 2, 3];

    fn weight(i: usize) -> f64 {
        if i % 2 == 0 {
            1.0
        } else {
            HALF
        }
    }

    fn ring(r: f64, z: f64) -> BSplineCurve {
        let points = RING.map(|(x, y)| Point3::new(r * x, r * y, z));
        let weights: Vec<f64> = (0..9).map(weight).collect();
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &MULTS,
            knots: &KNOTS,
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            trim: None,
        })
        .unwrap()
    }

    fn line(dim: u64, a: Point3, b: Point3) -> BSplineCurve {
        BSplineCurve::create_canonical(&CanonicalData {
            dim,
            degree: 1,
            control_points: &[a, b],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 2],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap()
    }

    /// The rim of a rod of radius 15 about z, its flat end at z = 0 leaning by `lean`, and a ball
    /// of radius 3 under it: the build's round, with the rail on the wall traced `off` its place.
    fn rim(k: &Kernel, lean: f64, off: f64) -> Option<ProceduralBlend> {
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for (i, (x, y)) in RING.into_iter().enumerate() {
            for z in [-10.0, 0.0] {
                points.push(Point3::new(15.0 * x, 15.0 * y, z));
                weights.push(weight(i));
            }
        }
        let wall = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &MULTS,
            v_multiplicities: &[2, 2],
            u_knots: &KNOTS,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        let wall = AnalyticSupport::Cylinder {
            placement: Axis2Placement::default(),
            radius: 15.0,
        }
        .build(k, wall)
        .unwrap();
        let top = Plane::new(
            Point3::ZERO,
            Vec3::new(1.0, 0.0, lean).unitize().unwrap(),
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-30.0, -30.0, 30.0, 30.0),
        );
        let offset = |s: Surface| Surface::from(OffsetSurface::new(k, 0.0, s, true, 0).unwrap());
        let faces = [offset(wall), offset(top.into())];
        let mut center = ring(12.0, -3.0);
        let mut rails = [ring(15.0, -3.0 + off), ring(12.0, 0.0)];
        let mut uvs = [
            line(2, Point3::new(0.0, 0.7, 0.0), Point3::new(1.0, 0.7, 0.0)),
            line(2, Point3::new(12.0, 0.0, 0.0), Point3::new(12.0, 1.0, 0.0)),
        ];
        let [r0, r1] = &mut rails;
        let [u0, u1] = &mut uvs;
        let round = revolved_round(
            k,
            TOL,
            (2, GN_THUMBWEIGHT_EQUAL_AREA, 3.0),
            &mut center,
            [r0, r1],
            [&faces[0], &faces[1]],
            [u0, u1],
        )
        .unwrap()?;
        match round.kind() {
            SurfaceKind::ProceduralBlend(pb) => Some(pb.as_ref().clone()),
            _ => panic!("the turned round is a blend by its definition"),
        }
    }

    /// Whether the turned certificate takes `pb` within its own bound.
    fn taken(k: &Kernel, pb: &ProceduralBlend) -> bool {
        matches!(
            revolved_distance(k, pb, pb.bound(), 0.0, 40.0),
            Ok(Some((d, _))) if d <= pb.bound()
        )
    }

    /// The round of a rod's rim is one section turned: every point is as far from the axis and as
    /// high as the point a quarter turn on, it starts and ends on the ball's contact circles, and
    /// it is proved again where it is, moved and read far from the origin.
    #[test]
    fn a_rods_rim_is_one_section_turned_and_is_proved_again() {
        let k = Kernel::default();
        let pb = rim(&k, 0.0, 0.0).expect("a plane square to a cylinder");
        assert!(
            taken(&k, &pb) && pb.bound() < 1.0e-4 * TOL,
            "{}",
            pb.bound()
        );
        assert!(recertify(&k, &pb).unwrap() <= pb.bound());
        let far = pb.translated(&k, Vec3::new(4.0e3, -2.5e3, 7.0e2)).unwrap();
        assert!(recertify(&k, &far).unwrap() <= far.bound());
        let at = |s: f64, t: f64| {
            let p = pb.net().evaluate_point(Point2::new(s, t)).unwrap();
            (det::hypot(p.x, p.y), p.z)
        };
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let (r, z) = at(0.03, t);
            for s in [0.0, 0.17, 0.4, 0.61, 0.99, 1.0] {
                let (r1, z1) = at(s, t);
                assert!(det::hypot(r1 - r, z1 - z) < 1.0e-12, "{s} {t}");
            }
        }
        let (r, z) = at(0.4, 0.0);
        assert!(det::hypot(r - 15.0, z + 3.0) < 1.0e-11, "{r} {z}");
        let (r, z) = at(0.4, 1.0);
        assert!(det::hypot(r - 12.0, z) < 1.0e-11, "{r} {z}");
    }

    /// Faces that share no axis, and a rail that is another ball's, are the traced build's.
    #[test]
    fn a_leaning_end_and_another_balls_rail_are_left_alone() {
        let k = Kernel::default();
        assert!(rim(&k, 1.0e-6, 0.0).is_none());
        assert!(rim(&k, 0.0, 0.01).is_none());
    }

    /// The certificate proves the net of its own definition only: another radius, another weight
    /// rule, a leader off the axis and a net off by ten bounds are each refused.
    #[test]
    fn a_turned_round_changed_by_little_is_not_proved() {
        let k = Kernel::default();
        let pb = rim(&k, 0.0, 0.0).unwrap();
        let mut other = pb.clone();
        other.def.offsets = [3.0 + 1.0e-6; 2];
        assert!(!taken(&k, &other), "another radius");
        let mut other = pb.clone();
        other.def.thumbweight = 0.5;
        assert!(!taken(&k, &other), "another weight");

        let mut other = pb.clone();
        let c = other.def.leader.canonical().unwrap();
        let mut points = c.control_points.clone();
        points[3] += Vec3::new(0.0, 0.0, 1.0e-6);
        other
            .def
            .leader
            .set_canonical(&CanonicalData {
                dim: c.dim,
                degree: c.degree,
                control_points: &points,
                form: c.form,
                knot_multiplicities: &c.knot_multiplicities,
                knots: &c.knots,
                knot_type: c.knot_type,
                weights: Some(&c.weights),
                trim: None,
            })
            .unwrap();
        assert!(!taken(&k, &other), "a leader off the axis");

        let c = pb.net.canonical().unwrap();
        for i in [0, c.control_points.len() / 2, c.control_points.len() - 1] {
            let mut points = c.control_points.clone();
            points[i] += Vec3::new(0.0, 0.0, 10.0 * pb.bound());
            let mut other = pb.clone();
            other.net = BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: c.u_degree,
                v_degree: c.v_degree,
                control_points: &points,
                form: c.form,
                u_multiplicities: &c.u_multiplicities,
                v_multiplicities: &c.v_multiplicities,
                u_knots: &c.u_knots,
                v_knots: &c.v_knots,
                knot_type: c.knot_type,
                weights: Some(&c.weights),
                uv_domain: None,
            })
            .unwrap();
            assert!(!taken(&k, &other), "a net off at point {i}");
            assert!(recertify(&k, &other).is_err(), "a net off at point {i}");
        }
    }
}

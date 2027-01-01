//! Guide rails for a loft (#201): curves the loft follows between its sections. A rail runs from
//! the first section to the last and passes through every section's curve. Between each two
//! sections, stations are added: each is the plain loft there, moved so that the point of it a
//! rail guides lands on the rail. With one rail the station turns about the loft's direction
//! there and grows or shrinks about its middle (stretches across to the rail, with
//! [`RailFit::Stretch`]), shifted along the loft as far as the rail leads or lags; with two it
//! moves with the first rail, turns with the line between the rails and sizes with their distance
//! (stretches along that line), leaning to follow the second. A side whose edge lies in one plane
//! in every section (a half body's face on its symmetry plane) stays in it when a rail lies in
//! that plane: the station is sized along and across the plane instead of turned, where the
//! sizes the rails ask keep every such plane (decided from the geometry; else it turns:
//! solidcore's `loft_side_planes` and `move_rail_station`, #7746). Between two sections in
//! parallel planes, a closed loft's stations that one or two rails' turn would fold back through one another are
//! turned about the planes' normal instead, so each stays parallel to the sections ([`unfolded`],
//! #38029).
//! At the sections the move is none,
//! so the sections and the loft's caps stay exactly as drawn; the loft's smooth surfaces then run
//! through the sections and the stations together. The stations are evenly spaced, as
//! many in a span as keep the surface on its rails between them ([`spaced`]). With
//! [`RailFit::Stretch`], where the stations are turned over the whole height and doing so about the
//! loft's direction would lose more than a hundredth of the volume, or they turn too far from one to
//! the next, they are turned about the planes' normal and spaced by how far they turn and change
//! size ([`leans_too_far`], [`CLOSE_STEP`], #42907).
//!
//! Sections are exact NURBS curves ([`Section`], from the sketch segments' record curves); a
//! station is the plain loft's control points moved by an affine map, so each is exact too. Before
//! the stations are made, every section's k-th curve is brought to one form ([`unified`]: the same
//! degree and knots, the curve itself unchanged) so that the control points of a line pair with
//! those of an arc or a spline against it (#12512); a station's control points then go straight
//! between the sections' and its weights with them, so the weights need not agree either.

use solidcore_ops::sweep::railed::LoftFold;
use solidcore_record::{Plane, Seg2, Vec3};
use solidcraft_geom::bspline::{CurveN, HPoint};
use solidcraft_geom::prelude::*;

use crate::sweep_path::RailFit;
use crate::{KernelError, Result};

/// Most curves a railed loft is skinned through per column, sections and even stations together;
/// [`spaced`] halves the gaps between a span's stations where the loft would stray from a rail
/// between them.
pub(crate) const MAX_WIRES: usize = 33;
/// Most stations between two sections.
pub(crate) const MAX_PER_SPAN: usize = 15;
/// Steps between two even stations at which the rails are followed, to find where the loft would
/// stray from them between stations ([`spaced`]).
const TRACK_STEPS: usize = 16;
/// Fewest of those steps between two stations: one is left between them to follow the rails at.
const CLOSEST_STATIONS: usize = 2;
/// Fewest steps from one station to the next where stretched stations are placed by how far they
/// turn, a quarter of an even gap: at most 63 stations between two sections.
const FINEST_STEP: usize = 4;
/// How much of its volume a loft may lose or gain by stations that lean out of the planes of its
/// sections, as a share of what they hold turned in those planes, before they are turned there.
/// More of the leaning stations do not mend it: they close in on another solid.
const APART: f64 = 0.01;
/// How far a station may turn and change size from the one before where the leaning stations lose
/// or gain more than half of [`APART`]: past it the skin through them strays about as much again
/// as they do, and the two together may pass it.
const BOTH_STEP: f64 = 0.6;
/// How far a station may turn and change size from the one before
/// (`solidcore_ops::sweep::railed::loft_stations_step`) before there are too few: an eighth of a
/// turn. The cubic across the stations then strays from a point by 1/110 of its distance from the
/// middle, and by 1/60 beside a section.
const LARGEST_STEP: f64 = std::f64::consts::FRAC_PI_4;
/// How far a station turns and changes size from the one before, at most, where the stations are
/// placed by that: the cubic strays by 1/680 of the distance from the middle, and by 1/380 beside
/// a section.
const CLOSE_STEP: f64 = 0.5;

/// A loft section: its plane (when drawn on a sketch plane; `None` for 3D sketch curves) and its
/// curves in order, each a NURBS curve with homogeneous control points `[x w, y w, z w, w]`, and
/// the profile segments each curve stands for.
#[derive(Clone, Debug)]
pub(crate) struct Section {
    pub plane: Option<Plane>,
    pub curves: Vec<CurveN<4>>,
    pub numbers: Vec<Vec<usize>>,
    /// The sketch segments the curves are, on `plane` (empty for 3D sections).
    pub segs: Vec<Seg2>,
    /// How many of the section's pieces (`segs` where it has them) each curve joins, in
    /// order: one each where every curve is a piece of its own, more for a run of one drawn
    /// curve (#24886).
    pub pieces: Vec<usize>,
}

impl Section {
    /// The sketch segments `segs` on `plane` as a section (their exact record curves), segment i
    /// standing for the profile segments `numbers[i]`.
    pub(crate) fn of(plane: &Plane, segs: &[Seg2], numbers: Vec<Vec<usize>>) -> Result<Section> {
        let curves = segs.iter().map(|s| nurbs(&crate::freeform::segment(plane, s)?.0)).collect::<Result<Vec<_>>>()?;
        Ok(Section { plane: Some(*plane), curves, numbers, segs: segs.to_vec(), pieces: vec![1; segs.len()] })
    }
}

/// A record line or (rational) B-spline as a homogeneous NURBS curve.
pub(crate) fn nurbs(c: &solidcore_record::brep::Curve) -> Result<CurveN<4>> {
    use solidcore_record::brep::Curve;
    let degree = |knots: &[f64], n: usize| knots.len().checked_sub(n + 1).ok_or_else(|| KernelError::Invalid("spline degree".into()));
    Ok(match c {
        Curve::Line { start, end } => {
            CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[start[0], start[1], start[2], 1.0], [end[0], end[1], end[2], 1.0]] }
        }
        Curve::Spline { knots, points } => {
            CurveN { degree: degree(knots, points.len())?, knots: knots.clone(), ctrl: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect() }
        }
        Curve::RationalSpline { knots, homogeneous } => {
            CurveN { degree: degree(knots, homogeneous.len())?, knots: knots.clone(), ctrl: homogeneous.clone() }
        }
        _ => return Err(KernelError::Invalid("a loft section curve that is not a line or a spline".into())),
    })
}

/// A 3D path segment as an exact homogeneous NURBS curve on `[0, 1]`.
pub(crate) fn path_seg_nurbs(s: &crate::PathSeg) -> Result<CurveN<4>> {
    match *s {
        crate::PathSeg::Line { a, b } => {
            if !(a.is_finite() && b.is_finite() && a.dist(b) > 0.0) {
                return Err(KernelError::Invalid("a loft section line has no length or is not finite".into()));
            }
            Ok(CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]] })
        }
        crate::PathSeg::Arc { a, center, axis, angle } => {
            let (knots, ctrl) = solidcore_ops::sweep::railed::arc_nurbs(a.into(), center.into(), axis.into(), angle)
                .map_err(|e| KernelError::Invalid(e.to_string()))?;
            Ok(CurveN { degree: 2, knots, ctrl })
        }
        crate::PathSeg::Curve { plane, seg } => nurbs(&crate::freeform::segment(&plane, &seg)?.0),
        crate::PathSeg::Bezier(b) => {
            let degree = b.degree();
            let knots = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
            let ctrl: Vec<[f64; 4]> = b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
            if ctrl.len() != degree + 1 || ctrl.iter().any(|h| !h.iter().all(|v| v.is_finite()) || !(h[3] > 0.0)) {
                return Err(KernelError::Invalid("a loft section Bézier is not valid".into()));
            }
            Ok(CurveN { degree, knots, ctrl })
        }
    }
}

/// Split a homogeneous NURBS curve at the midpoint of its parameter range into two exact halves
/// normalized onto `[0, 1]`: how a 3D section whose pieces are each a run halves its longest.
pub(crate) fn split_curve_half(c: &CurveN<4>) -> Result<(CurveN<4>, CurveN<4>)> {
    let c = normalized(c)?;
    let h: Vec<HPoint> = c.ctrl.iter().map(|q| hpoint(*q)).collect();
    let fail = |e: solidcraft_geom::bspline::SplineError| KernelError::Failed(format!("loft section split: {e}"));
    let (k0, c0) = solidcraft_geom::bspline::segment(c.degree, &c.knots, &h, 0.0, 0.5).map_err(fail)?;
    let (k1, c1) = solidcraft_geom::bspline::segment(c.degree, &c.knots, &h, 0.5, 1.0).map_err(fail)?;
    let left = normalized(&CurveN { degree: c.degree, knots: k0, ctrl: c0.into_iter().map(array).collect() })?;
    let right = normalized(&CurveN { degree: c.degree, knots: k1, ctrl: c1.into_iter().map(array).collect() })?;
    Ok((left, right))
}

/// Arc length of a homogeneous NURBS curve (8-point Gauss–Legendre per knot span).
pub(crate) fn curve_length(c: &CurveN<4>) -> f64 {
    let (Some(&lo), Some(&hi)) = (c.knots.get(c.degree), c.knots.get(c.ctrl.len())) else { return 0.0 };
    let mut length = 0.0;
    for w in c.knots.windows(2) {
        let (a, b) = (w[0].max(lo), w[1].min(hi));
        if !(b > a) {
            continue;
        }
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        for (x, wt) in solidcraft_geom::bspline::GAUSS_8 {
            let Some(([hx, hy, hz, hw], [dx, dy, dz, dw])) = c.eval(mid + half * x) else { continue };
            if !(hw.abs() > 1e-300) {
                continue;
            }
            let p = Vec3::new(hx / hw, hy / hw, hz / hw);
            let speed = ((Vec3::new(dx, dy, dz) - p * dw) * (1.0 / hw)).len();
            length += wt * half * speed;
        }
    }
    length
}

/// Reverse the parameter direction of a homogeneous NURBS curve, normalized onto `[0, 1]`.
pub(crate) fn reverse_curve(c: &CurveN<4>) -> Result<CurveN<4>> {
    let c = normalized(c)?;
    let knots = c.knots.iter().rev().map(|&u| (1.0 - u).clamp(0.0, 1.0)).collect();
    let ctrl = c.ctrl.iter().rev().copied().collect();
    Ok(CurveN { degree: c.degree, knots, ctrl })
}

/// Start and end points of a homogeneous NURBS curve.
pub(crate) fn curve_ends(c: &CurveN<4>) -> Option<(Vec3, Vec3)> {
    Some((point_at(c, 0.0)?, point_at(c, 1.0)?))
}

/// A curve's control points (x, y, z) and weights.
fn points(c: &CurveN<4>) -> (Vec<Vec3>, Vec<f64>) {
    c.ctrl.iter().map(|h| (Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]), h[3])).unzip()
}

/// `c` with the control points `pts` (its own weights and knots).
fn with(c: &CurveN<4>, pts: &[Vec3]) -> CurveN<4> {
    let ctrl = pts.iter().zip(&c.ctrl).map(|(p, h)| [p.x * h[3], p.y * h[3], p.z * h[3], h[3]]).collect();
    CurveN { degree: c.degree, knots: c.knots.clone(), ctrl }
}

/// The point `f` (0…1) of the way along a curve's parameter range.
pub(crate) fn point_at(c: &CurveN<4>, f: f64) -> Option<Vec3> {
    let (t0, t1) = (*c.knots.get(c.degree)?, *c.knots.get(c.ctrl.len())?);
    let ([x, y, z, w], _) = c.eval(t0 + (t1 - t0) * f.clamp(0.0, 1.0))?;
    (w.abs() > 1e-300).then(|| Vec3::new(x / w, y / w, z / w))
}

/// `c` on t in [0, 1] (its knots mapped affinely; the curve is unchanged).
fn normalized(c: &CurveN<4>) -> Result<CurveN<4>> {
    let (p, n) = (c.degree, c.ctrl.len());
    let bad = || KernelError::Invalid("a loft section curve".into());
    let (Some(&t0), Some(&t1)) = (c.knots.get(p), c.knots.get(n)) else { return Err(bad()) };
    if n <= p || c.knots.len() != n + p + 1 || !(t1 > t0) || !t0.is_finite() || !t1.is_finite() {
        return Err(bad());
    }
    let knots = c.knots.iter().map(|u| ((u - t0) / (t1 - t0)).clamp(0.0, 1.0)).collect();
    Ok(CurveN { degree: p, knots, ctrl: c.ctrl.clone() })
}

fn hpoint(h: [f64; 4]) -> HPoint {
    HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }
}

fn array(h: HPoint) -> [f64; 4] {
    [h.x, h.y, h.z, h.w]
}

/// A section curve as solidcore's loft takes it (the same degree, knots and homogeneous points).
pub(crate) fn loft_curve(c: &CurveN<4>) -> solidcore_ops::sweep::LoftCurve {
    solidcore_ops::sweep::LoftCurve { degree: c.degree, knots: c.knots.clone(), points: c.ctrl.clone() }
}

/// [`loft_curve`] the other way.
pub(crate) fn curve_n(c: solidcore_ops::sweep::LoftCurve) -> CurveN<4> {
    CurveN { degree: c.degree, knots: c.knots, ctrl: c.points }
}

/// Every section's k-th curve brought to one form without changing any curve: each on t in
/// [0, 1], on the highest degree in its column and on one knot vector, by solidcore
/// (`solidcore_ops::sweep::unify_loft_curves`), so that their control points correspond one to
/// one; knots of two sections that nearly agree are shared, where two knots a breath apart would
/// put control points a breath apart. The weights stay each curve's own (a line's are all 1, an
/// arc's are not); a station between takes its control points straight between the sections'
/// and its weights between theirs.
pub(crate) fn unified(sections: &[Section]) -> Result<Vec<Section>> {
    let n = sections.first().map_or(0, |s| s.curves.len());
    let fail = |m: &str| KernelError::Failed(format!("loft rails: {m}"));
    let columns: Vec<Vec<solidcore_ops::sweep::LoftCurve>> = (0..n)
        .map(|k| sections.iter().map(|s| s.curves.get(k).map(loft_curve).ok_or_else(|| fail("sections"))).collect::<Result<Vec<_>>>())
        .collect::<Result<_>>()?;
    let columns = solidcore_ops::sweep::unify_loft_curves(&columns).map_err(|e| fail(&e.to_string()))?;
    let mut columns: Vec<std::vec::IntoIter<solidcore_ops::sweep::LoftCurve>> = columns.into_iter().map(Vec::into_iter).collect();
    sections
        .iter()
        .map(|s| {
            let curves = columns.iter_mut().map(|col| col.next().map(curve_n).ok_or_else(|| fail("sections"))).collect::<Result<Vec<_>>>()?;
            Ok(Section { plane: s.plane, curves, numbers: s.numbers.clone(), segs: s.segs.clone(), pieces: s.pieces.clone() })
        })
        .collect()
}

/// Where a rail meets a section: the point of the section it guides (as a wire parameter: the
/// curve's index plus how far along its parameter range), that point, the nudge onto it from where
/// the rail meets the section's plane, and how far along the rail that is (segment and fraction).
struct Anchor {
    g: f64,
    on: Vec3,
    nudge: Vec3,
    at: (usize, f64),
}

/// A rail as a polyline from the first section, and where it meets each section.
struct Rail {
    pts: Vec<Vec3>,
    anchors: Vec<Anchor>,
}

/// The loft's sections with stations added between them so that the loft follows `rails`
/// (polylines; see the module notes), in loft order: each entry one section's (or station's)
/// curves. `closed` says whether the sections close. Without rails the sections' own curves come
/// back. With rails, the sections' k-th curves are first brought to one form ([`unified`]) so
/// that their control points correspond. `reversed` says that the sections run last given first
/// (`crate::build::loft_reversed`), so that a rail that misses a section names it by its number as
/// given (#36713). `homogeneous_spacing` as
/// [`crate::LoftShape::homogeneous_spacing`]: the stations are then the ones such a loft was made
/// with.
pub(crate) fn railed(
    sections: &[Section],
    closed: bool,
    reversed: bool,
    rails: &[Vec<Vec3>],
    fit: RailFit,
    homogeneous_spacing: bool,
) -> Result<Vec<Vec<CurveN<4>>>> {
    railed_with_contacts(sections, closed, reversed, rails, fit, homogeneous_spacing).map(|rows| rows.curves)
}

/// Placed station rows and the interior rows where a bounded turn changes guide contact.
pub(crate) struct RailedRows {
    pub curves: Vec<Vec<CurveN<4>>>,
    pub contacts: Vec<usize>,
    /// The profile segments each column of the rows comes from, of every section.
    pub numbers: Vec<Vec<usize>>,
    /// Where each row lies along the loft (0 to 1); none without rails.
    pub along: Vec<f64>,
    /// The sections, by name, between which the rails turn the stretched stations over the whole
    /// height: what is made of these rows is asked whether it crosses itself
    /// ([`Self::refuse_crossed`]).
    pub turned: Option<String>,
}

impl RailedRows {
    fn of(sections: &[Section], curves: Vec<Vec<CurveN<4>>>, contacts: Vec<usize>, along: Vec<f64>) -> Self {
        let columns = sections.first().map_or(0, |s| s.numbers.len());
        let numbers = (0..columns).map(|k| sections.iter().filter_map(|s| s.numbers.get(k)).flatten().copied().collect()).collect();
        Self { curves, contacts, numbers, along, turned: None }
    }

    /// `made`, the loft through these rows (a `sheet` or a solid), refused by the names of its
    /// sections where stretched stations turn over the whole height and its walls run through each
    /// other: an edge of it proven to run through the inside of a face
    /// ([`crate::validity::crossing`]), or walls the skin was refused for. Where that can't be told
    /// the loft stays.
    pub fn refuse_crossed(&self, made: Result<crate::Body>, sheet: bool) -> Result<crate::Body> {
        let Some(between) = &self.turned else { return made };
        let crossed = match &made {
            Ok(body) => {
                let found = crate::watch::under_stop(|| {
                    if sheet { crate::validity::sheet_crossing(body) } else { crate::validity::crossing(body).map(|c| c.is_some()) }
                });
                // (a stop comes back as the check's own error, in words)
                if found.is_err() && crate::watch::stopped() {
                    return Err(KernelError::Stopped("loft rails: cancelled".into()));
                }
                found.unwrap_or(false)
            }
            Err(KernelError::Failed(why)) => why.contains(solidcore_ops::sweep::WALLS_CROSS),
            Err(_) => false,
        };
        if !crossed {
            return made;
        }
        Err(KernelError::Invalid(format!(
            "the two guide rails turn and stretch the loft so far between {between} that its walls run through each other: move the rails so \
             that the line between them turns less, or add a section between"
        )))
    }
}

/// [`railed`] with the contact rows the skin must split at. The shared kernel computes
/// those events only for the whole-height bounded turn; other constructions keep their rows.
pub(crate) fn railed_with_contacts(
    sections: &[Section],
    closed: bool,
    reversed: bool,
    rails: &[Vec<Vec3>],
    fit: RailFit,
    homogeneous_spacing: bool,
) -> Result<RailedRows> {
    railed_ending(sections, closed, reversed, rails, fit, false, homogeneous_spacing)
}

/// The rows of a loft to a point following rails ([`railed_to_point`]): the base and the
/// stations, and where each lies along the loft, the apex's 1 last (one more than the rows).
pub(crate) type ToPoint = (Vec<Vec<CurveN<4>>>, Vec<f64>);

/// [`railed`] for a loft from the closed section `base` to the point `apex` (#20985): the base and
/// the stations, in loft order, without the apex, and where each lies along the loft (0 at the
/// base, a station's that of the plain loft it was made from) with the apex's 1 after them. The
/// apex is the base shrunk onto it, in the base's plane moved there; the rails end at it. One or
/// two rails move each station as between sections ([`moved`]); three or more warp it, as
/// solidcore's loft along three or more rails warps its own.
pub(crate) fn railed_to_point(base: &Section, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<ToPoint> {
    railed_sections_to_point(std::slice::from_ref(base), apex, rails, fit, false)
}

/// [`railed_to_point`] through `sections` in loft order, the apex past the last (#15860): the
/// sections and the stations between them and on to the apex, without the apex, and where each
/// lies along the loft (0 at the first section) with the apex's 1 after them. The apex is the
/// last section shrunk onto it, in its plane moved there; the rails run through every section
/// and end at it. With one section, [`railed_to_point`]. `point_first` says that the point was
/// picked first, so the sections run last given first: a rail that misses one names it by its
/// number as picked, the point 1 (#36713).
pub(crate) fn railed_sections_to_point(sections: &[Section], apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit, point_first: bool) -> Result<ToPoint> {
    if rails.is_empty() || rails.len() > crate::MAX_LOFT_RAILS {
        return Err(KernelError::Invalid(format!("a loft to a point takes 1…{} guide rails", crate::MAX_LOFT_RAILS)));
    }
    if !apex.is_finite() {
        return Err(KernelError::Invalid("loft to a point: the apex".into()));
    }
    let Some(last) = sections.last() else { return Err(KernelError::Invalid("loft to a point: no section".into())) };
    let tip = Section {
        plane: last.plane.map(|p| Plane { origin: apex, ..p }),
        curves: last.curves.iter().map(|c| with(c, &vec![apex; c.ctrl.len()])).collect(),
        numbers: last.numbers.clone(),
        segs: Vec::new(),
        pieces: last.pieces.clone(),
    };
    let mut all = sections.to_vec();
    all.push(tip);
    // No loft to a point through several sections is older than the spacing its stations take.
    let mut rows = railed_ending(&all, true, point_first, rails, fit, true, false)?;
    rows.curves.pop();
    Ok((rows.curves, rows.along))
}

/// What a refusal calls the sections of a loft, by their place in loft order (#36713): a section by
/// its number as given (they run last given first when `reversed`), the point a loft closes at
/// (`to_point`: the last) the point, and the one section it closes from the profile.
struct Names {
    count: usize,
    reversed: bool,
    to_point: bool,
}

impl Names {
    fn is_point(&self, i: usize) -> bool {
        self.to_point && i + 1 == self.count
    }

    fn of(&self, i: usize) -> String {
        if self.is_point(i) {
            "the point".into()
        } else if self.to_point && self.count == 2 {
            "the profile".into()
        } else {
            format!("section {}", if self.reversed { self.count - i } else { i + 1 })
        }
    }

    /// Section `i` and the one after it, in the order given.
    fn between(&self, i: usize) -> String {
        let (a, b) = if self.reversed { (i + 1, i) } else { (i, i + 1) };
        format!("{} and {}", self.of(a), self.of(b))
    }
}

/// [`railed`]; `to_point` says that the last section is a point (every control point the same):
/// the rails meet there, and the point each guides is the one it guided at the section before.
/// `homogeneous_spacing` as [`railed`] takes it.
fn railed_ending(
    sections: &[Section],
    closed: bool,
    reversed: bool,
    rails: &[Vec<Vec3>],
    fit: RailFit,
    to_point: bool,
    homogeneous_spacing: bool,
) -> Result<RailedRows> {
    if rails.is_empty() {
        return Ok(RailedRows::of(sections, sections.iter().map(|s| s.curves.clone()).collect(), Vec::new(), Vec::new()));
    }
    // Three or more rails between sections are solidcore's loft (`smlib_sweeps::railed_skin`);
    // to a point they warp the stations made here (#20985).
    if rails.len() > 2 && !to_point {
        return Err(KernelError::Invalid("a loft takes one or two guide rails".into()));
    }
    if rails.len() > crate::MAX_LOFT_RAILS {
        return Err(KernelError::Invalid(format!("a loft takes 1…{} guide rails", crate::MAX_LOFT_RAILS)));
    }
    let many = rails.len() > 2;
    let fail = |m: &str| KernelError::Failed(format!("loft rails: {m}"));
    let count = sections.len();
    let lead = sections.first().map(|s| &s.curves).ok_or_else(|| fail("sections"))?;
    let n = lead.len();
    if count < 2 || n == 0 || sections.iter().any(|s| s.curves.len() != n) {
        return Err(KernelError::Invalid("the loft sections have different numbers of curves".into()));
    }
    let sections = &unified(sections)?;
    // Three or more rails warp each station, which moves its curves' control points: each curve
    // is given the spans the warp needs first, as solidcore gives its own loft's.
    let sections = &if many { refined_for_rails(sections, rails.len())? } else { sections.clone() };
    let lead = sections.first().map(|s| &s.curves).ok_or_else(|| fail("sections"))?;
    // Each section's control points in space with their weights (`pctrl`: x, y, z, w) and alone
    // (`ctrl`).
    let pctrl: Vec<Vec<Vec<[f64; 4]>>> = sections
        .iter()
        .map(|s| {
            s.curves
                .iter()
                .map(|c| {
                    let (pts, ws) = points(c);
                    pts.iter().zip(ws).map(|(p, w)| [p.x, p.y, p.z, w]).collect()
                })
                .collect()
        })
        .collect();
    let ctrl: Vec<Vec<Vec<Vec3>>> = sections.iter().map(|s| s.curves.iter().map(|c| points(c).0).collect()).collect();
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for p in ctrl.iter().flatten().flatten() {
        if !p.is_finite() {
            return Err(fail("sections"));
        }
        bounds.add(*p);
    }
    let size = bounds.diagonal();
    let tol = (size * 1e-4).max(1e-6);
    // The points the sections' parameters along the loft are measured at: the starts of the
    // matched pieces, on the planes the sections were drawn on. Where several pieces of one drawn
    // curve are joined into one run (#24886), a closed section is one curve, and its start alone
    // would set its parameter by how far that one point moves; the plain loft between the
    // sections can then overshoot a section where the rest of it moves less (#25934). Measured
    // at the pieces, the parameters are those of the loft of the pieces, however they are
    // joined. The pieces pair one to one where every section's curves join as many pieces
    // each, in the same order, and the section carries them; where they do not (open sections
    // whose runs join different numbers of pieces), or the section has no pieces (3D
    // sections), each curve's start.
    let runs = sections.first().map_or(&[][..], |s| s.pieces.as_slice());
    let pieces: usize = runs.iter().sum();
    let paired = pieces > 0 && sections.iter().all(|s| s.plane.is_some() && s.pieces.as_slice() == runs && s.segs.len() == pieces);
    let vertices: Vec<Vec<Vec3>> = if paired && pieces != n {
        sections.iter().map(|s| s.plane.map_or_else(Vec::new, |plane| s.segs.iter().map(|g| plane.to_world(g.start())).collect())).collect()
    } else {
        ctrl.iter().map(|s| s.iter().filter_map(|c| c.first().copied()).collect()).collect()
    };
    let sections = &section_planes(sections, &ctrl, tol);
    // The sections' parameters along the loft: in proportion to the mean distance between their
    // vertices.
    let mut along = vec![0.0];
    for w in vertices.windows(2) {
        let count = w[0].len().min(w[1].len()).max(1) as f64;
        let step = w[0].iter().zip(&w[1]).map(|(a, b)| a.dist(*b)).sum::<f64>() / count;
        along.push(along.last().copied().unwrap_or(0.0) + step);
    }
    let total = along.last().copied().unwrap_or(0.0);
    if !(total > 1e-9) || along.windows(2).any(|w| !(w[1] - w[0] > 1e-9 * total)) {
        return Err(KernelError::Invalid("two loft sections sit on top of each other".into()));
    }
    along.iter_mut().for_each(|u| *u /= total);
    // The plain loft between the sections: each control point (and its weight) straight between
    // two sections, the curve (quadratic, or cubic from four) through them across more. Where
    // some neighbouring sections are equal and only shifted, solidcore takes each point from
    // section to section instead, so the loft keeps their shape between them. A loft that keeps
    // its old spacing keeps the one curve it was made with.
    let held =
        if homogeneous_spacing { None } else { solidcore_ops::sweep::railed::HeldSections::of(&pctrl, &along).map_err(|e| fail(&e.to_string()))? };
    let degree = (count - 1).min(3);
    let across: Vec<Vec<CurveN<4>>> = if count == 2 || held.is_some() {
        Vec::new()
    } else {
        (0..n)
            .map(|k| {
                (0..lead.get(k).map_or(0, |c| c.ctrl.len()))
                    .map(|j| {
                        let pts: Vec<[f64; 4]> = pctrl.iter().filter_map(|s| s.get(k)?.get(j).copied()).collect();
                        CurveN::interpolate(&along, &pts, degree).map_err(|e| fail(&e.to_string()))
                    })
                    .collect::<Result<Vec<_>>>()
            })
            .collect::<Result<_>>()?
    };
    let plain = |v: f64| -> Result<Vec<Vec<[f64; 4]>>> {
        let (Some(a), Some(b)) = (pctrl.first(), pctrl.last()) else { return Err(fail("sections")) };
        if count == 2 {
            let lerp = |p: &[f64; 4], q: &[f64; 4]| [0, 1, 2, 3].map(|i| p[i] + (q[i] - p[i]) * v);
            return Ok(a.iter().zip(b).map(|(ea, eb)| ea.iter().zip(eb).map(|(p, q)| lerp(p, q)).collect()).collect());
        }
        if let Some(held) = &held {
            return held.at(v).map_err(|e| fail(&e.to_string()));
        }
        across.iter().map(|cs| cs.iter().map(|c| c.eval(v).map(|(h, _)| h).ok_or_else(|| fail("the plain loft"))).collect()).collect()
    };
    // The station curves: the lead's degree and knots, the plain loft's points and weights.
    let curves_of = |h: &[Vec<[f64; 4]>]| -> Result<Vec<CurveN<4>>> {
        lead.iter()
            .zip(h)
            .map(|(c, pts)| {
                if pts.iter().any(|q| !(q[3] > 0.0) || !q.iter().all(|x| x.is_finite())) {
                    return Err(fail("the plain loft"));
                }
                let ctrl = pts.iter().map(|q| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]]).collect();
                Ok(CurveN { degree: c.degree, knots: c.knots.clone(), ctrl })
            })
            .collect()
    };
    // The plain loft's middle and its direction there.
    let middle_at = |v: f64| -> Result<Vec3> { centroid(&curves_of(&plain(v)?)?).ok_or_else(|| fail("the plain loft")) };
    let middle = |v: f64| -> Result<(Vec3, Vec3)> {
        let h = 1e-4;
        let d = middle_at((v + h).min(1.0))? - middle_at((v - h).max(0.0))?;
        let d = d.normalized().ok_or_else(|| KernelError::Invalid("two loft sections sit on top of each other".into()))?;
        Ok((middle_at(v)?, d))
    };
    let mut planes = if many { Vec::new() } else { side_planes(sections, rails, size) };
    let count = sections.len();
    let names = Names { count, reversed, to_point };
    let mut rails: Vec<Rail> = rails.iter().enumerate().map(|(k, r)| rail(r, sections, tol, k + 1, &names)).collect::<Result<_>>()?;
    if to_point {
        // Every point of the apex is the apex: the rail guides there the point it guided before.
        for r in &mut rails {
            let before = r.anchors.len().checked_sub(2).and_then(|i| r.anchors.get(i)).map(|a| a.g);
            if let (Some(g), Some(last)) = (before, r.anchors.last_mut()) {
                last.g = g;
            }
        }
    }
    let meet = if to_point { count - 1 } else { count };
    for (i, a) in rails.iter().enumerate() {
        for b in rails.iter().skip(i + 1) {
            if a.anchors.iter().zip(&b.anchors).take(meet).any(|(p, q)| p.on.dist(q.on) <= tol) {
                return Err(KernelError::Invalid(
                    if many { "the guide rails meet a section at the same point" } else { "the two guide rails meet a section at the same point" }
                        .into(),
                ));
            }
        }
    }
    let normals = section_normals(sections, |v| middle(v).ok().map(|(_, d)| d), &along);
    let spans = count - 1;
    // How closely the loft keeps to two rails where stations can: within what the kernel takes for
    // one surface, so that a wall between them along a face drawn on the same curves lies on it
    // (#36616). One rail holds only one edge of a wall, so more stations would not bring the rest
    // of it onto such a face. Three or more warp each station. Both keep to the loft's own tolerance.
    let follow =
        if rails.len() != 2 { f64::INFINITY } else { solidcore_ops::sweep::zone_tolerance().map_err(|e| fail(&format!("zone tolerance: {e}")))? };
    let per = (MAX_WIRES.saturating_sub(count) / spans).clamp(1, MAX_PER_SPAN);
    let mut out = Vec::with_capacity(count + spans * per);
    let mut out_along = Vec::with_capacity(count + spans * per);
    let mut out_contacts = Vec::new();
    let mut turned_between = None;
    for i in 0..spans {
        out.push(sections.get(i).map(|s| s.curves.clone()).ok_or_else(|| fail("sections"))?);
        let (Some(&v0), Some(&v1), Some(&n0), Some(&n1)) = (along.get(i), along.get(i + 1), normals.get(i), normals.get(i + 1)) else {
            return Err(fail("sections"));
        };
        out_along.push(v0);
        let ends: Vec<(&Anchor, &Anchor)> =
            rails.iter().map(|r| r.anchors.get(i).zip(r.anchors.get(i + 1)).ok_or_else(|| fail("rail"))).collect::<Result<_>>()?;
        let start: Vec<(usize, f64)> = ends.iter().map(|(a0, _)| a0.at).collect();
        // The plain loft's station `f` of the way through the span, each guided point of it with
        // its rail's point and its wire parameter, and the station's plane's normal, walking each
        // rail on from `cursors`.
        let guided = |f: f64, cursors: &mut [(usize, f64)]| -> Result<Guided> {
            let station = curves_of(&plain(v0 + f * (v1 - v0))?)?;
            // The station's plane turns from one section's to the next's.
            let normal = n0.lerp(n1, f).normalized().ok_or_else(|| fail("section planes"))?;
            let mut pairs = Vec::with_capacity(rails.len());
            let mut gs = Vec::with_capacity(rails.len());
            for (k, ((r, (a0, a1)), cursor)) in rails.iter().zip(&ends).zip(cursors.iter_mut()).enumerate() {
                let g = interpolate_g(a0.g, a1.g, f, n, closed);
                gs.push(g);
                let anchor = wire_point(&station, g)?;
                // Where the rail crosses the station's plane through the point it guides, nudged so
                // that at each section it is the section's own point.
                let Some((hit, at)) = crate::sweep_path::rail_crossing(&r.pts, anchor, normal, *cursor, tol) else {
                    return Err(KernelError::Invalid(format!(
                        "guide rail {} turns back between {}: it has to run on from one section to the next",
                        k + 1,
                        names.between(i)
                    )));
                };
                *cursor = at;
                pairs.push((anchor, hit + a0.nudge * (1.0 - f) + a1.nudge * f));
            }
            Ok(Guided { station, pairs, gs, normal })
        };
        // Where two rails guide the same point of the section, the section has no size unless the
        // rails are at one point there too, whichever the fit: it would grow without bound up to that
        // height and go on past it turned half round.
        if let [(a0, a1), (b0, b1)] = ends.as_slice() {
            let passes = solidcore_ops::sweep::railed::scale_rails_pass([[a0.g, a1.g], [b0.g, b1.g]], n, closed).map_err(|e| match e {
                solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. } => KernelError::Stopped(format!("loft rails: {e}")),
                solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("loft rails: {m}")),
                e => fail(&e.to_string()),
            })?;
            for f in passes {
                let Guided { pairs, .. } = guided(f, &mut start.clone())?;
                if matches!(pairs.as_slice(), [(_, p), (_, q)] if p.dist(*q) <= tol) {
                    continue;
                }
                if fit == RailFit::Stretch {
                    return Err(KernelError::Invalid(format!(
                        "the points the two guide rails guide pass each other on the outline between {} while the rails are apart, so the \
                         stretch has no size there: move the rails so that they keep their order round the outline",
                        names.between(i)
                    )));
                }
                // Their numbers as given, the lower first: `reversed` runs through them last given first.
                let one = if reversed { count - i - 1 } else { i + 1 };
                let other = one + 1;
                return Err(KernelError::Invalid(format!(
                    "the two guide rails pass each other round the sections between sections {one} and {other}: each has to end on its own side \
                     of the other, or cross it at one point"
                )));
            }
        }
        // The kept map must use one construction throughout the height. Its kernel
        // decision covers whole polynomial pieces, including gaps between stations.
        let mut contacts = Vec::new();
        let mut stretched_whole = false;
        if count == 2
            && !to_point
            && !planes.is_empty()
            && let [(a0, a1), (b0, b1)] = ends.as_slice()
        {
            let rows: Vec<Vec<_>> = sections.iter().map(|s| s.curves.iter().map(loft_curve).collect()).collect();
            let turns = solidcore_ops::sweep::railed::loft_kept_direction_lost(&rows, [[a0.g, a1.g], [b0.g, b1.g]], closed, &planes).map_err(
                |e| match e {
                    solidcore_ops::Error::Cancelled | solidcore_ops::Error::OutOfFuel { .. } => KernelError::Stopped(format!("loft rails: {e}")),
                    solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("loft rails: {m}")),
                    e => fail(&e.to_string()),
                },
            )?;
            if turns {
                planes.clear();
                contacts = solidcore_ops::sweep::railed::guide_contact_stations(&[[a0.g, a1.g], [b0.g, b1.g]], n, closed)
                    .map_err(|e| fail(&e.to_string()))?;
                if fit == RailFit::Stretch {
                    stretched_whole = true;
                    turned_between = Some(names.between(i));
                }
            }
        }
        // Each rail's track: where it meets the stations at fine, even steps through the span,
        // from section to section. The steps' grid holds the even stations.
        let steps = TRACK_STEPS * (per + 1);
        let at = |s: usize| if s.is_multiple_of(TRACK_STEPS) { (s / TRACK_STEPS) as f64 / (per + 1) as f64 } else { s as f64 / steps as f64 };
        let mut cursors = start.clone();
        let mut tracks: Vec<Vec<Vec3>> = ends.iter().map(|(a0, _)| vec![a0.on]).collect();
        for s in 1..steps {
            let Guided { pairs, .. } = guided(at(s), &mut cursors)?;
            for (track, (_, q)) in tracks.iter_mut().zip(pairs) {
                track.push(q);
            }
        }
        for (track, (_, a1)) in tracks.iter_mut().zip(&ends) {
            track.push(a1.on);
        }
        // The stations every `step` steps of the tracks, with the contacts among them, and where
        // those are.
        let place = |step: usize| -> Result<(Vec<(f64, Guided)>, Vec<usize>)> {
            let mut fractions: Vec<f64> = every(step, per).map(at).collect();
            let mut places = Vec::new();
            if !contacts.is_empty() {
                (fractions, places) = solidcore_ops::sweep::railed::stations_with_contacts(&fractions, &contacts);
            }
            let mut cursors = start.clone();
            let stations = fractions
                .into_iter()
                .map(|f| -> Result<(f64, Guided)> { Ok((v0 + f * (v1 - v0), guided(f, &mut cursors)?)) })
                .collect::<Result<Vec<(f64, Guided)>>>()?;
            Ok((stations, places))
        };
        let mut step = spaced(&tracks, per, 0.5 * tol, follow, at);
        let (mut stations, mut places) = place(step)?;
        let rows = if many {
            stations.iter().map(|(_, g)| warped(&g.station, &g.gs, &g.pairs, g.normal, size, fit)).collect::<Result<Vec<_>>>()?
        } else {
            // Each of `stations` turned about `about`, or about the loft's direction there.
            let turned = |stations: &[(f64, Guided)], about: Option<Vec3>| -> Result<Vec<Vec<CurveN<4>>>> {
                stations
                    .iter()
                    .map(|(v, g)| {
                        let (mid, dir) = middle(*v)?;
                        moved(&g.station, &g.pairs, (mid, about.unwrap_or(dir)), fit, size, &planes)
                    })
                    .collect()
            };
            let beside = sections.get(i).zip(sections.get(i + 1)).ok_or_else(|| fail("sections"))?;
            let across = if closed && stretched_whole { across_planes(beside, (n0, n1), tol) } else { None };
            // The stations turned in the sections' planes, where they are not left as they come.
            let mut level = None;
            if let Some(normal) = across {
                let leaning = turned(&stations, None)?;
                if let Ok(kept) = turned(&stations, Some(normal))
                    && leans_too_far(apart(beside, &leaning, &kept)?, largest_step(&ends, &stations, normal))
                {
                    // More rows than a loft takes would refuse it: it then keeps the stations it has.
                    let rows = |step: usize| every(step, per).count() + contacts.len() + 2;
                    let fits = |step: usize| rows(step).saturating_mul(n) <= solidcore_ops::sweep::MAX_CURVES;
                    // Halving every gap keeps the stations even, so that the skin does not double back.
                    while largest_step(&ends, &stations, normal) > CLOSE_STEP
                        && step > FINEST_STEP
                        && fits(step / 2)
                        && runs_on(&tracks, per, step / 2, 0.5 * tol)
                    {
                        step /= 2;
                        (stations, places) = place(step)?;
                    }
                    level = Some(turned(&stations, Some(normal))?);
                }
            }
            match level {
                Some(rows) => rows,
                None if closed => unfolded(beside, (n0, n1), tol, |about| turned(&stations, about))?,
                // An open sheet keeps its stations as they come: turned about the planes' normal, the
                // skin through them swings past a section (#38029).
                None => turned(&stations, None)?,
            }
        };
        out_contacts.extend(places.into_iter().map(|j| out.len() + j));
        out.extend(rows);
        out_along.extend(stations.iter().map(|(v, _)| *v));
    }
    out.push(sections.last().map(|s| s.curves.clone()).ok_or_else(|| fail("sections"))?);
    out_along.push(along.last().copied().ok_or_else(|| fail("sections"))?);
    Ok(RailedRows { turned: turned_between, ..RailedRows::of(sections, out, out_contacts, out_along) })
}

/// The unit normal along which the loft goes from one of the sections `ends` (their normals
/// `normals`) to the next, where their planes are parallel and apart.
fn across_planes(ends: (&Section, &Section), normals: (Vec3, Vec3), tol: f64) -> Option<Vec3> {
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let from = (arr(ends.0.plane?.origin), arr(normals.0));
    let to = (arr(ends.1.plane?.origin), arr(normals.1));
    let [x, y, z] = solidcore_ops::sweep::railed::loft_span_normal(from, to, tol)?;
    Some(Vec3::new(x, y, z))
}

/// Whether stations turned about the loft's direction are not left as they come: they lose or gain
/// the share `apart` of the volume by leaning, and turn and change size by `step` at most from one
/// to the next.
fn leans_too_far(apart: f64, step: f64) -> bool {
    apart > APART || step > LARGEST_STEP || (apart > 0.5 * APART && step > BOTH_STEP)
}

/// The curves of a span's first section, its `stations` in order and its last section, as
/// solidcore takes them.
fn span_rows(ends: (&Section, &Section), stations: &[Vec<CurveN<4>>]) -> Vec<Vec<solidcore_ops::sweep::LoftCurve>> {
    std::iter::once(&ends.0.curves).chain(stations).chain(std::iter::once(&ends.1.curves)).map(|row| row.iter().map(loft_curve).collect()).collect()
}

/// How far apart the volumes are that the span between the sections `ends` holds with the stations
/// `leaning` and with the stations `level`, as a share of the second; 0 where solidcore does not say.
fn apart(ends: (&Section, &Section), leaning: &[Vec<CurveN<4>>], level: &[Vec<CurveN<4>>]) -> Result<f64> {
    solidcore_ops::sweep::railed::loft_stations_apart(&span_rows(ends, leaning), &span_rows(ends, level))
        .map(|share| share.unwrap_or(0.0))
        .map_err(|e| KernelError::Failed(format!("loft rails: {e}")))
}

/// The most two neighbours of a span's `stations` and its two sections, which its two rails meet at
/// `ends`, turn about `normal` and change size by; 0 where solidcore does not say.
fn largest_step(ends: &[(&Anchor, &Anchor)], stations: &[(f64, Guided)], normal: Vec3) -> f64 {
    let [(a0, a1), (b0, b1)] = ends else { return 0.0 };
    let pair = |(p, q): (Vec3, Vec3)| (<[f64; 3]>::from(p), <[f64; 3]>::from(q));
    // At a section each guided point is on its rail.
    let section = |a: &Anchor, b: &Anchor| [pair((a.on, a.on)), pair((b.on, b.on))];
    let mut all = vec![section(a0, b0)];
    for (_, g) in stations {
        let [a, b] = g.pairs.as_slice() else { return 0.0 };
        all.push([pair(*a), pair(*b)]);
    }
    all.push(section(a1, b1));
    solidcore_ops::sweep::railed::loft_stations_step(&all, normal.into()).unwrap_or(0.0)
}

/// The stations of the span between the sections `ends` (their normals `normals`), as `turned`
/// gives them: turned about the loft's direction, which leans from the planes' normal where the
/// sections' middles move sideways and then tips each station out of its plane. Between two
/// parallel planes, where the stations so tipped fold back through one another or through a
/// section, they are turned about the planes' normal instead, and each stays in the plane
/// through its rails' points. Stations not proven to fold back are left as they are, as are those
/// whose move about the normal is refused or is not proven to run on in order.
fn unfolded(
    ends: (&Section, &Section),
    normals: (Vec3, Vec3),
    tol: f64,
    turned: impl Fn(Option<Vec3>) -> Result<Vec<Vec<CurveN<4>>>>,
) -> Result<Vec<Vec<CurveN<4>>>> {
    let stations = turned(None)?;
    let Some(normal) = across_planes(ends, normals, tol) else { return Ok(stations) };
    let folds = |stations: &[Vec<CurveN<4>>]| -> Result<LoftFold> {
        solidcore_ops::sweep::railed::loft_stations_fold_back(&span_rows(ends, stations), normal.into(), tol)
            .map_err(|e| KernelError::Failed(format!("loft rails: {e}")))
    };
    if folds(&stations)? != LoftFold::Back {
        return Ok(stations);
    }
    match turned(Some(normal)) {
        Ok(kept) if folds(&kept)? == LoftFold::Nowhere => Ok(kept),
        _ => Ok(stations),
    }
}

/// A station of the plain loft before the rails move it: its curves, each guided point of it
/// with its rail's point, their wire parameters, and its plane's normal.
struct Guided {
    station: Vec<CurveN<4>>,
    pairs: Vec<(Vec3, Vec3)>,
    gs: Vec<f64>,
    normal: Vec3,
}

/// The sections' curves given the spans a warp by `rails` rails moves (solidcore's
/// `refine_for_rails`): each the same curve, the columns still paired.
fn refined_for_rails(sections: &[Section], rails: usize) -> Result<Vec<Section>> {
    let fail = |m: &str| KernelError::Failed(format!("loft rails: {m}"));
    let n = sections.first().map_or(0, |s| s.curves.len());
    let columns: Vec<Vec<solidcore_ops::sweep::LoftCurve>> = (0..n)
        .map(|k| sections.iter().map(|s| s.curves.get(k).map(loft_curve).ok_or_else(|| fail("sections"))).collect::<Result<Vec<_>>>())
        .collect::<Result<_>>()?;
    let columns = solidcore_ops::sweep::railed::refine_for_rails(&columns, rails).map_err(|e| fail(&e.to_string()))?;
    let mut columns: Vec<std::vec::IntoIter<solidcore_ops::sweep::LoftCurve>> = columns.into_iter().map(Vec::into_iter).collect();
    sections
        .iter()
        .map(|s| {
            let curves = columns.iter_mut().map(|col| col.next().map(curve_n).ok_or_else(|| fail("sections"))).collect::<Result<Vec<_>>>()?;
            Ok(Section { curves, ..s.clone() })
        })
        .collect()
}

/// `station` warped so that its points guided by three or more rails (`pairs`, at wire
/// parameters `gs`) land on the rails, by solidcore's warp (`warp_rail_station`), as its own
/// loft along three or more rails warps its stations.
fn warped(station: &[CurveN<4>], gs: &[f64], pairs: &[(Vec3, Vec3)], normal: Vec3, size: f64, fit: RailFit) -> Result<Vec<CurveN<4>>> {
    let leaning = fit == RailFit::LeaningWarp;
    let curves: Vec<solidcore_ops::sweep::LoftCurve> = station.iter().map(loft_curve).collect();
    let pairs: Vec<([f64; 3], [f64; 3])> = pairs.iter().map(|(p, q)| ([p.x, p.y, p.z], [q.x, q.y, q.z])).collect();
    let moved = solidcore_ops::sweep::railed::warp_rail_station(&curves, gs, &pairs, [normal.x, normal.y, normal.z], size, leaning)
        .map_err(|e| KernelError::Invalid(format!("loft along guide rails: {e}")))?;
    Ok(moved.into_iter().map(curve_n).collect())
}

/// The planes the loft's stations keep, by solidcore (`loft_side_planes`): a side whose edge lies
/// in one plane in every section stays in it when one of the rails lies in that plane. Never a
/// refusal: a column some section has no curve for keeps no plane.
fn side_planes(sections: &[Section], rails: &[Vec<Vec3>], size: f64) -> Vec<solidcore_ops::sweep::railed::SidePlane> {
    let n = sections.first().map_or(0, |s| s.curves.len());
    let columns: Vec<Vec<solidcore_ops::sweep::LoftCurve>> =
        (0..n).filter_map(|k| sections.iter().map(|s| s.curves.get(k).map(loft_curve)).collect::<Option<Vec<_>>>()).collect();
    let rails: Vec<Vec<[f64; 3]>> = rails.iter().map(|r| r.iter().map(|p| [p.x, p.y, p.z]).collect()).collect();
    solidcore_ops::sweep::railed::loft_side_planes(&columns, &rails, size)
}

/// `station` moved so that its points guided by one or two rails (`pairs`) land on the rails, by
/// solidcore (`move_rail_station`), as its own loft along rails moves its stations: turned about
/// the loft's direction `dir` and sized about the station's middle `middle`, or sized along and
/// across the `planes` the loft keeps.
fn moved(
    station: &[CurveN<4>],
    pairs: &[(Vec3, Vec3)],
    (middle, dir): (Vec3, Vec3),
    fit: RailFit,
    size: f64,
    planes: &[solidcore_ops::sweep::railed::SidePlane],
) -> Result<Vec<CurveN<4>>> {
    let curves: Vec<solidcore_ops::sweep::LoftCurve> = station.iter().map(loft_curve).collect();
    let pairs: Vec<([f64; 3], [f64; 3])> = pairs.iter().map(|(p, q)| ([p.x, p.y, p.z], [q.x, q.y, q.z])).collect();
    let fit = match fit {
        RailFit::Scale | RailFit::LeaningWarp => solidcore_ops::sweep::railed::RailFit::Scale,
        RailFit::Stretch => solidcore_ops::sweep::railed::RailFit::Stretch,
    };
    let moved =
        solidcore_ops::sweep::railed::move_rail_station(&curves, &pairs, [middle.x, middle.y, middle.z], [dir.x, dir.y, dir.z], fit, size, planes)
            .map_err(|e| KernelError::Invalid(format!("loft along guide rails: {e}")))?;
    Ok(moved.into_iter().map(curve_n).collect())
}

/// How many steps of the rails' `tracks` apart a span's stations are ([`every`]): the `per` even
/// ones, or twice as many (and one), still evenly spaced, where the loft would stray from a rail
/// between the even ones by more than `tol` (#13663); `at(s)` is step s as a fraction of the way
/// through the span.
/// Between its stations the loft follows a cubic across them, so each rail's points at the even
/// stations and the sections are interpolated by the cubic at their fractions, and compared
/// with the rail's track at every step between.
///
/// The gaps are then halved, down to [`CLOSEST_STATIONS`] steps, until the loft strays from no
/// rail by more than a tenth of `follow`, or by more than `follow` where that is as close as it gets. Where no even stations get that close (a rail with a corner, or
/// one given as a coarse polyline) the span keeps the stations it had before that.
///
/// The stations stay evenly spaced: closer stations in one gap than in the next make the skin
/// through them double back on itself, which the surface loft refuses. On the hull sides in the
/// tests, one extra station in the middle of a gap already does. Stations are added only
/// where every rail moves on by more than `tol` from each of them to the next ([`runs_on`]).
fn spaced(tracks: &[Vec<Vec3>], per: usize, tol: f64, follow: f64, at: impl Fn(usize) -> f64) -> usize {
    let steps = TRACK_STEPS * (per + 1);
    // Whether the cubic through every rail's points at each `step`-th step strays from its track
    // by more than `tol` at an `every`-th step between.
    let strays = |step: usize, every: usize, tol: f64| {
        let fits: Vec<usize> = (0..=steps).step_by(step).collect();
        let params: Vec<f64> = fits.iter().map(|&s| at(s)).collect();
        tracks.iter().any(|track| {
            let Some(pts) = fits.iter().map(|&s| track.get(s).map(|p| [p.x, p.y, p.z, 1.0])).collect::<Option<Vec<[f64; 4]>>>() else {
                return false;
            };
            // Interpolation through increasing fractions fails only on input the steps cannot
            // hold; the even stations then stay alone.
            let Ok(cubic) = CurveN::interpolate(&params, &pts, pts.len().saturating_sub(1).min(3)) else { return false };
            fits.windows(2).any(|w| {
                (w[0]..w[1])
                    .step_by(every)
                    .skip(1)
                    .any(|s| cubic.eval(at(s)).zip(track.get(s)).is_some_and(|(([x, y, z, h], _), q)| q.dist(Vec3::new(x / h, y / h, z / h)) > tol))
            })
        })
    };
    let moves = |step: usize| runs_on(tracks, per, step, tol);
    let half = TRACK_STEPS / 2;
    // Looked for at every other step, so that lofts which only hold `tol` (one rail, or three or
    // more) keep the stations they always had.
    let coarse = if strays(TRACK_STEPS, 2, tol) && moves(half) { half } else { TRACK_STEPS };
    // The fewest stations that hold the loft on its rails, where even stations can: to a tenth of
    // `follow`, as closely as the rails themselves are drawn, or else to `follow`. A wall that
    // strays by all of `follow` is only just on the face beside it, and a cut there can be refused.
    let holds = [0.1 * follow, follow].into_iter().find_map(|within| {
        std::iter::successors(Some(coarse), |step| Some(step / 2))
            .take_while(|&step| step >= CLOSEST_STATIONS && (step == coarse || moves(step)))
            .find(|&step| !strays(step, 1, within))
    });
    holds.unwrap_or(coarse)
}

/// The stations of a span `step` steps of its rails' tracks apart, between its `per` even ones
/// too, as steps.
fn every(step: usize, per: usize) -> impl Iterator<Item = usize> {
    (1..TRACK_STEPS * (per + 1) / step).map(move |q| q * step)
}

/// Whether each rail moves on by more than `tol` from each station to the next, `step` steps of
/// its track apart: a rail that lies in a station's plane (a stem drawn in the keel's plane, next
/// to the keel) meets it where it met the station before, and the stations would meet there.
fn runs_on(tracks: &[Vec<Vec3>], per: usize, step: usize, tol: f64) -> bool {
    tracks.iter().all(|t| (0..TRACK_STEPS * (per + 1)).step_by(step).all(|s| t.get(s).zip(t.get(s + step)).is_some_and(|(a, b)| a.dist(*b) > tol)))
}

/// The sections' normals, turned so that the stations between two sections turn the right way
/// whichever way the sections' sketches face (#12031). `along` holds the sections' parameters
/// along the loft, and `direction(v)` gives the loft's direction there, if it has one.
///
/// Two sections whose planes are within 60° of each other turn the short way, from one normal
/// to the next. That holds where the loft doubles back, too. Between planes further apart, the
/// short way is a guess (at 90° there is none), so each normal faces along the loft. A normal
/// that the loft cannot decide, because its plane lies along the loft's direction or the loft
/// has no direction there, takes the short way from the section before it. The first section
/// takes it from the nearest section the loft decides.
pub(crate) fn section_normals(sections: &[Section], direction: impl Fn(f64) -> Option<Vec3>, along: &[f64]) -> Vec<Vec3> {
    let turn = |n: Vec3, to: Vec3| if n.dot(to) < 0.0 { n * -1.0 } else { n };
    let raw: Vec<Option<Vec3>> =
        sections.iter().zip(along).map(|(s, &v)| s.plane.map(|p| p.normal()).or_else(|| direction(v).and_then(Vec3::normalized))).collect();
    let forward: Vec<Option<Vec3>> = sections
        .iter()
        .zip(along)
        .map(|(s, &v)| match s.plane {
            Some(plane) => {
                let n = plane.normal();
                let facing = direction(v).map_or(0.0, |d| n.dot(d));
                (facing.abs() > 1e-3).then(|| if facing < 0.0 { n * -1.0 } else { n })
            }
            None => direction(v).and_then(Vec3::normalized),
        })
        .collect();
    let mut normals: Vec<Vec3> = Vec::with_capacity(sections.len());
    for (raw_n, decided) in raw.iter().zip(&forward) {
        let Some(n) = *raw_n else {
            normals.push(normals.last().copied().or_else(|| forward.iter().flatten().copied().next()).unwrap_or(Vec3::Z));
            continue;
        };
        normals.push(match (normals.last(), decided) {
            (None, Some(f)) => *f,
            (None, None) => forward.iter().flatten().next().map_or(n, |f| turn(n, *f)),
            (Some(prev), Some(f)) if n.dot(*prev).abs() < 0.5 => *f,
            (Some(prev), _) => turn(n, *prev),
        });
    }
    normals
}

/// Orient the rail toward the first outline, then check that it meets every section in order.
/// It meets every section but the last at the first crossing after the section before, and the
/// last at the first crossing walking back from the end. Thus a rail may run on past either end.
///
/// A closed rail (curves that close into a ring, #17580) has no ends to run past: walking back
/// from its end would go round the other way, and the loft would follow the ring the long way
/// from one section to the next. It is opened where it first leaves the first section's plane at
/// a point of its curves ([`opened`]), and it meets every section, the last too, at the first
/// crossing after the section before: the ring is followed the way it runs from there (the other
/// way when that misses a section, as for any rail).
fn rail(pts: &[Vec3], sections: &[Section], tol: f64, which: usize, names: &Names) -> Result<Rail> {
    let not_reached = |i: usize| {
        KernelError::Invalid(format!(
            "guide rail {which} does not reach {}: a rail has to run from the first section to the last, through every one",
            names.of(i)
        ))
    };
    let pts = crate::sweep_path::clean(pts).map_err(|_| KernelError::Invalid("a guide rail needs 2…100000 finite points along its length".into()))?;
    let closed = pts.len() > 2 && pts.first().zip(pts.last()).is_some_and(|(a, b)| a.dist(*b) <= tol);
    let pts = if closed { opened(&pts, sections.first(), tol).ok_or_else(|| not_reached(0))? } else { pts };
    let mut reversed = pts.clone();
    reversed.reverse();
    let endpoint_distance = |points: &[Vec3]| {
        points
            .first()
            .and_then(|point| sections.first().and_then(|section| nearest_on(&section.curves, *point)))
            .map_or(f64::INFINITY, |(_, _, distance)| distance)
    };
    let (first, second) = if endpoint_distance(&reversed) < endpoint_distance(&pts) { (&reversed, &pts) } else { (&pts, &reversed) };
    let validate = |points: &[Vec3]| -> std::result::Result<Vec<Anchor>, (usize, KernelError)> {
        let mut cursor = (0usize, 0.0f64);
        let mut anchors = Vec::with_capacity(sections.len());
        for (i, section) in sections.iter().enumerate() {
            match section.plane {
                Some(plane) => {
                    let (hit, at) = if i + 1 == sections.len() && !closed {
                        let back: Vec<Vec3> = points.iter().rev().copied().collect();
                        let (hit, (k, u)) = crate::sweep_path::rail_crossing(&back, plane.origin, plane.normal(), (0, 0.0), tol)
                            .ok_or_else(|| (anchors.len(), not_reached(i)))?;
                        let at = (points.len().saturating_sub(2).saturating_sub(k), 1.0 - u);
                        if at < cursor {
                            return Err((anchors.len(), not_reached(i)));
                        }
                        (hit, at)
                    } else {
                        crate::sweep_path::rail_crossing(points, plane.origin, plane.normal(), cursor, tol)
                            .ok_or_else(|| (anchors.len(), not_reached(i)))?
                    };
                    cursor = at;
                    let (g, on, d) =
                        nearest_on(&section.curves, hit).ok_or_else(|| (anchors.len(), KernelError::Failed("loft rails: section".into())))?;
                    if d > tol && names.is_point(i) {
                        return Err((
                            anchors.len(),
                            KernelError::Invalid(format!(
                                "guide rail {which} passes the point {d:.3} mm away: it has to meet the point the loft closes at"
                            )),
                        ));
                    }
                    if d > tol {
                        return Err((
                            anchors.len(),
                            KernelError::Invalid(format!(
                                "guide rail {which} crosses {}'s plane {d:.3} mm from its curves: a guide rail runs along the outside of the loft, through a point of every section's outline (a single curve through the middle of every section is a centerline instead)",
                                names.of(i)
                            )),
                        ));
                    }
                    anchors.push(Anchor { g, on, nudge: on - hit, at });
                }
                None => {
                    let (hit, at, g, on) = if i + 1 == sections.len() && !closed {
                        let back: Vec<Vec3> = points.iter().rev().copied().collect();
                        let (hit, (k, u), g, on) =
                            rail_curve_hit(&back, &section.curves, (0, 0.0), tol).ok_or_else(|| (anchors.len(), not_reached(i)))?;
                        let at = (points.len().saturating_sub(2).saturating_sub(k), 1.0 - u);
                        if at < cursor {
                            return Err((anchors.len(), not_reached(i)));
                        }
                        (hit, at, g, on)
                    } else {
                        rail_curve_hit(points, &section.curves, cursor, tol).ok_or_else(|| (anchors.len(), not_reached(i)))?
                    };
                    cursor = at;
                    anchors.push(Anchor { g, on, nudge: on - hit, at });
                }
            }
        }
        Ok(anchors)
    };
    match validate(first) {
        Ok(anchors) => Ok(Rail { pts: first.to_vec(), anchors }),
        Err((first_passed, first_error)) => match validate(second) {
            Ok(anchors) => Ok(Rail { pts: second.to_vec(), anchors }),
            Err((second_passed, second_error)) => {
                if second_passed > first_passed {
                    Err(second_error)
                } else {
                    Err(first_error)
                }
            }
        },
    }
}

/// Where each of `rails` meets each of `sections` (planar sections as given, each its plane and
/// segments, in loft order): the section's piece and the fraction of that piece's own parameter
/// there. Found as a railed loft finds the points its rails guide ([`rail`]: where the rail
/// crosses the section's plane, and the section's point nearest that), read onto the segments as
/// given by solidcore ([`crate::loft_section_point`]),
/// so a loft's matching can take them before it cuts anything (#16528). A rail that does not meet
/// a section is [`rail`]'s error.
pub(crate) fn rail_points(sections: &[(Plane, &[Seg2])], rails: &[Vec<Vec3>]) -> Result<Vec<Vec<crate::LoftPoint>>> {
    let fail = |m: &str| KernelError::Failed(format!("loft rails: {m}"));
    let secs =
        sections.iter().map(|(plane, segs)| Section::of(plane, segs, (0..segs.len()).map(|i| vec![i]).collect())).collect::<Result<Vec<_>>>()?;
    let ctrl: Vec<Vec<Vec<Vec3>>> = secs.iter().map(|s| s.curves.iter().map(|c| points(c).0).collect()).collect();
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for p in ctrl.iter().flatten().flatten() {
        if !p.is_finite() {
            return Err(fail("sections"));
        }
        bounds.add(*p);
    }
    // The tolerance and the planes the railed loft meets its sections with.
    let tol = (bounds.diagonal() * 1e-4).max(1e-6);
    let planed = section_planes(&secs, &ctrl, tol);
    rails
        .iter()
        .enumerate()
        .map(|(k, r)| {
            let found = rail(r, &planed, tol, k + 1, &Names { count: planed.len(), reversed: false, to_point: false })?;
            found
                .anchors
                .iter()
                .zip(sections)
                .map(|(a, (plane, segs))| {
                    // The anchor's parameter on its record curve is not the segment's own: the
                    // point is read onto the section's segments.
                    crate::loft_section_point(plane, segs, a.on)?.map(|(point, _)| point).ok_or_else(|| fail("sections"))
                })
                .collect::<Result<Vec<_>>>()
        })
        .collect()
}

/// Whether each of `rails` meets each of the closed or open planar `sections` (in loft order), as a
/// loft along them needs ([`rail_points`]).
///
/// # Errors
/// The loft's refusal of a rail that misses a section.
pub fn loft_rails_meet(sections: &[(Plane, Vec<Seg2>)], rails: &[Vec<Vec3>]) -> Result<()> {
    let given: Vec<(Plane, &[Seg2])> = sections.iter().map(|(plane, segs)| (*plane, segs.as_slice())).collect();
    rail_points(&given, rails).map(|_| ())
}

/// Where a rail polyline first passes within `tol` of a 3D section's curves at or after `from`:
/// the refined point on the rail, its `(segment, fraction)` cursor, the section wire parameter
/// `g`, and the closest point on the section.
fn rail_curve_hit(rail: &[Vec3], curves: &[CurveN<4>], from: (usize, f64), tol: f64) -> Option<(Vec3, (usize, f64), f64, Vec3)> {
    const SEC_SAMPLES: usize = 128;
    let mut aabb = solidcraft_geom::Aabb3::EMPTY;
    let mut polys: Vec<Vec<Vec3>> = Vec::with_capacity(curves.len());
    let mut max_step = 0.0f64;
    for c in curves {
        for p in points(c).0 {
            aabb.add(p);
        }
        let pts: Vec<Vec3> = (0..=SEC_SAMPLES).filter_map(|j| point_at(c, j as f64 / SEC_SAMPLES as f64)).collect();
        for w in pts.windows(2) {
            max_step = max_step.max(w[0].dist(w[1]));
        }
        polys.push(pts);
    }
    let pad = tol + max_step;
    let padded = aabb.inflated(pad);
    let (k0, u0) = from;
    let mut best: Option<(Vec3, (usize, f64), f64, Vec3, f64)> = None;
    let ratio = 0.5 * (5f64.sqrt() - 1.0);
    for k in k0..rail.len().saturating_sub(1) {
        if k == k0 && u0 >= 1.0 - 1e-12 && k + 1 < rail.len().saturating_sub(1) {
            continue;
        }
        let (a_full, b) = (*rail.get(k)?, *rail.get(k + 1)?);
        let base = if k == k0 { u0 } else { 0.0 };
        let a = if k == k0 { a_full.lerp(b, u0) } else { a_full };
        let mut seg_box = solidcraft_geom::Aabb3::EMPTY;
        seg_box.add(a);
        seg_box.add(b);
        let overlaps = seg_box.max.x >= padded.min.x
            && seg_box.min.x <= padded.max.x
            && seg_box.max.y >= padded.min.y
            && seg_box.min.y <= padded.max.y
            && seg_box.max.z >= padded.min.z
            && seg_box.min.z <= padded.max.z;
        if !overlaps {
            if best.is_some() {
                break;
            }
            continue;
        }
        let mut approx: Option<(f64, f64)> = None;
        for poly in &polys {
            for w in poly.windows(2) {
                let Ok((s, d)) = solidcore_ops::sweep::railed::segment_segment_closest(a.into(), b.into(), w[0].into(), w[1].into()) else {
                    continue;
                };
                if approx.is_none_or(|(_, bd)| d < bd) {
                    approx = Some((s, d));
                }
            }
        }
        let Some((s0, d_approx)) = approx else { continue };
        if d_approx > pad {
            if best.is_some() {
                break;
            }
            continue;
        }
        let seg_len = a.dist(b);
        let half = if seg_len > 1e-12 { (2.0 * pad / seg_len).clamp(0.05, 1.0) } else { 1.0 };
        let (mut lo, mut hi) = ((s0 - half).max(0.0), (s0 + half).min(1.0));
        let eval = |s: f64| nearest_on(curves, a.lerp(b, s));
        for _ in 0..48 {
            let (x, y) = (hi - ratio * (hi - lo), lo + ratio * (hi - lo));
            let dx = eval(x).map_or(f64::INFINITY, |(_, _, d)| d);
            let dy = eval(y).map_or(f64::INFINITY, |(_, _, d)| d);
            if dx < dy {
                hi = y;
            } else {
                lo = x;
            }
        }
        let mut s_best = 0.5 * (lo + hi);
        let mut hit_info = eval(s_best)?;
        for cand in [0.0, 1.0, s0] {
            if let Some(info) = eval(cand)
                && info.2 < hit_info.2
            {
                s_best = cand;
                hit_info = info;
            }
        }
        let (g, on, d) = hit_info;
        if d <= tol {
            let hit = a.lerp(b, s_best);
            let at = (k, base + (1.0 - base) * s_best);
            if best.as_ref().is_none_or(|prev| d < prev.4) {
                best = Some((hit, at, g, on, d));
            } else {
                break;
            }
            if s_best < 1.0 - 1e-6 {
                break;
            }
        } else if best.is_some() {
            break;
        }
    }
    best.map(|(hit, at, g, on, _)| (hit, at, g, on))
}

/// The closed rail `ring` (its last point its first) opened where it first leaves `section`'s
/// plane at a point of its curves (within `tol`): where it crosses the plane, or where a run of
/// it along the plane (an edge of the section drawn into the rail) ends (the kernel's
/// departures). For a 3D section without a plane, opened where `ring` first meets `section`'s
/// curves within `tol`. It then runs from that point round the ring and back to it. `None` when
/// it leaves the section nowhere on its curves.
fn opened(ring: &[Vec3], section: Option<&Section>, tol: f64) -> Option<Vec<Vec3>> {
    let section = section?;
    let (k, hit) = match section.plane {
        Some(plane) => {
            let points: Vec<[f64; 3]> = ring.iter().map(|p| <[f64; 3]>::from(*p)).collect();
            let departures = solidcore_ops::sweep::polyline_plane_departures(&points, plane.origin.into(), plane.normal().into(), tol);
            departures
                .into_iter()
                .map(|(k, p)| (k, Vec3::from(p)))
                .find(|(_, p)| nearest_on(&section.curves, *p).is_some_and(|(_, _, d)| d <= tol))?
        }
        None => {
            let (hit, (k, _), ..) = rail_curve_hit(ring, &section.curves, (0, 0.0), tol)?;
            (k, hit)
        }
    };
    // From that point on to the end of the ring, which is its start, and on to the point again.
    let mut out = vec![hit];
    out.extend(ring.iter().skip(k + 1));
    out.extend(ring.iter().skip(1).take(k));
    out.push(hit);
    crate::sweep_path::clean(&out).ok()
}

/// The point of a section (its curves) nearest `p`: as a wire parameter, the point, and how far
/// it is. Each curve is searched from its nearest of 256 even samples by golden-section search.
fn nearest_on(section: &[CurveN<4>], p: Vec3) -> Option<(f64, Vec3, f64)> {
    const SAMPLES: usize = 256;
    let mut best: Option<(f64, Vec3, f64)> = None;
    for (k, c) in section.iter().enumerate() {
        let d = |f: f64| point_at(c, f).map_or(f64::INFINITY, |q| q.dist(p));
        let Some(i) = (0..=SAMPLES).min_by(|a, b| d(*a as f64 / SAMPLES as f64).total_cmp(&d(*b as f64 / SAMPLES as f64))) else { continue };
        let (mut lo, mut hi) = ((i as f64 - 1.0).max(0.0) / SAMPLES as f64, (i as f64 + 1.0).min(SAMPLES as f64) / SAMPLES as f64);
        let g = 0.5 * (5f64.sqrt() - 1.0);
        for _ in 0..80 {
            let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
            if d(a) < d(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        let f = 0.5 * (lo + hi);
        let q = point_at(c, f)?;
        if best.as_ref().is_none_or(|b| q.dist(p) < b.2) {
            best = Some((k as f64 + f, q, q.dist(p)));
        }
    }
    best
}

/// A wire parameter `f` of the way from `g0` to `g1`; round a closed wire of `n` edges the
/// shorter way.
pub(crate) fn interpolate_g(g0: f64, g1: f64, f: f64, n: usize, closed: bool) -> f64 {
    let n = n as f64;
    if !closed {
        return (g0 + f * (g1 - g0)).clamp(0.0, n);
    }
    let mut d = g1 - g0;
    if d > n / 2.0 {
        d -= n;
    } else if d < -n / 2.0 {
        d += n;
    }
    (g0 + f * d).rem_euclid(n)
}

/// The point at wire parameter `g` of a section's curves.
fn wire_point(section: &[CurveN<4>], g: f64) -> Result<Vec3> {
    let k = (g.floor().max(0.0) as usize).min(section.len().saturating_sub(1));
    section.get(k).and_then(|c| point_at(c, g - k as f64)).ok_or_else(|| KernelError::Failed("loft rails: section".into()))
}

/// Resolve straight-line planar sections' planes to face along the loft (leaving curved planar
/// sections and 3D sections without planes untouched).
pub(crate) fn resolve_planes(sections: &[Section]) -> Vec<Section> {
    let ctrl: Vec<Vec<Vec<Vec3>>> = sections.iter().map(|s| s.curves.iter().map(|c| points(c).0).collect()).collect();
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for p in ctrl.iter().flatten().flatten() {
        if p.is_finite() {
            bounds.add(*p);
        }
    }
    let tol = (bounds.diagonal() * 1e-4).max(1e-6);
    section_planes(sections, &ctrl, tol)
}

/// The sections with the planes the rails meet them in; `ctrl` holds each section's control
/// points. A section whose curves run along one line lies in every plane through that line, so
/// the plane of the sketch it was drawn in says nothing about the loft. It takes the plane
/// through its line that faces most nearly as the nearest curved section does, or along the loft
/// when every section is straight. A curved section's curves fix its plane (#4056).
fn section_planes(sections: &[Section], ctrl: &[Vec<Vec<Vec3>>], tol: f64) -> Vec<Section> {
    let lines: Vec<Option<Vec3>> = ctrl.iter().map(|s| line_of(&s.iter().flatten().copied().collect::<Vec<_>>(), tol)).collect();
    let middles: Vec<Option<Vec3>> = sections.iter().map(|s| centroid(&s.curves)).collect();
    let curved = |j: usize| lines.get(j).is_some_and(Option::is_none);
    let plane = |i: usize| -> Option<Plane> {
        let (Some(d), Some(mid)) = (lines.get(i).copied().flatten(), middles.get(i).copied().flatten()) else { return None };
        let nearest = (1..sections.len())
            .flat_map(|k| [i.checked_sub(k), Some(i + k)])
            .flatten()
            .find(|j| curved(*j) && sections.get(*j).is_some_and(|s| s.plane.is_some()));
        let facing = nearest.and_then(|j| sections.get(j)).and_then(|s| s.plane).map(|p| p.normal());
        let next = middles.get(i + 1).copied().flatten();
        let prev = i.checked_sub(1).and_then(|j| middles.get(j).copied().flatten());
        let along = next.map(|q| q - mid).or_else(|| prev.map(|q| mid - q));
        // The first way to face that is not along the line itself, turned square to it.
        [facing, along]
            .into_iter()
            .flatten()
            .filter_map(|r| r.normalized())
            .map(|r| r - d * r.dot(d))
            .find(|n| n.len() > 1e-6)
            .and_then(|n| Plane::new(mid, d, n.cross(d)))
    };
    sections.iter().enumerate().map(|(i, s)| Section { plane: s.plane.map(|p| plane(i).unwrap_or(p)), ..s.clone() }).collect()
}

/// The direction of the line every point of `pts` lies on (within `tol`), if there is one.
fn line_of(pts: &[Vec3], tol: f64) -> Option<Vec3> {
    let a = *pts.first()?;
    let far = pts.iter().copied().max_by(|p, q| p.dist(a).total_cmp(&q.dist(a)))?;
    let d = (far - a).normalized()?;
    pts.iter().all(|p| (*p - a - d * (*p - a).dot(d)).len() <= tol).then_some(d)
}

/// The middle of a section: the centroid of its curves by length, ∫ x ds / ∫ ds, each knot
/// span by 8-point Gauss–Legendre. It is the section's shape alone, whatever control points
/// describe it: a circle's is its centre, however many pieces it is drawn in (a whole circle as
/// one closed rational curve repeats its first control point as its last, and the mean of the
/// control points sat a ninth of the radius towards it). `None` for a section with no length.
fn centroid(section: &[CurveN<4>]) -> Option<Vec3> {
    let (mut sum, mut length) = (Vec3::ZERO, 0.0);
    for c in section {
        let (lo, hi) = (*c.knots.get(c.degree)?, *c.knots.get(c.ctrl.len())?);
        for w in c.knots.windows(2) {
            let (a, b) = (w[0].max(lo), w[1].min(hi));
            if !(b > a) {
                continue;
            }
            let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
            for (x, wt) in solidcraft_geom::bspline::GAUSS_8 {
                let ([hx, hy, hz, hw], [dx, dy, dz, dw]) = c.eval(mid + half * x)?;
                if !(hw.abs() > 1e-300) {
                    return None;
                }
                let p = Vec3::new(hx / hw, hy / hw, hz / hw);
                // The rational point's derivative: (h' − p w') / w.
                let speed = ((Vec3::new(dx, dy, dz) - p * dw) * (1.0 / hw)).len();
                let ds = wt * half * speed;
                sum += p * ds;
                length += ds;
            }
        }
    }
    if length > 0.0 {
        return sum.is_finite().then(|| sum * (1.0 / length));
    }
    // A section of no length is one point (the apex of a loft to a point, every control point
    // on it): that point.
    section.first().and_then(|c| points(c).0.first().copied())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod unify_tests {
    use super::*;
    use cad_geom::det::DetMath;
    use solidcore_record::Vec2;

    fn plane(z: f64) -> Plane {
        Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }
    }

    /// Each unified curve is the curve it was, point for point along its parameter.
    #[test]
    fn unified_curves_are_the_curves_they_were() {
        let half = [
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ];
        let rect = [
            Seg2::Line { a: Vec2::new(-20.0, -10.0), b: Vec2::new(20.0, -10.0) },
            Seg2::Line { a: Vec2::new(20.0, -10.0), b: Vec2::new(20.0, 10.0) },
            Seg2::Line { a: Vec2::new(20.0, 10.0), b: Vec2::new(-20.0, 10.0) },
            Seg2::Line { a: Vec2::new(-20.0, 10.0), b: Vec2::new(-20.0, -10.0) },
        ];
        // Arc against line, line against line, quarter arc against third-of-a-turn arc.
        let pie = |sweep: f64| {
            let end = Vec2::new(10.0 * sweep.det_cos(), 10.0 * sweep.det_sin());
            [
                Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep },
                Seg2::Line { a: end, b: Vec2::ZERO },
                Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) },
            ]
        };
        let cases: Vec<Vec<Section>> = vec![
            vec![
                Section::of(&plane(0.0), &half, vec![vec![0], vec![1]]).unwrap(),
                Section::of(&plane(40.0), &rect[..2], vec![vec![0], vec![1]]).unwrap(),
            ],
            vec![
                Section::of(&plane(0.0), &pie(std::f64::consts::FRAC_PI_2), vec![vec![0], vec![1], vec![2]]).unwrap(),
                Section::of(&plane(40.0), &pie(2.0 * std::f64::consts::PI / 3.0), vec![vec![0], vec![1], vec![2]]).unwrap(),
            ],
        ];
        for sections in &cases {
            let out = unified(sections).unwrap();
            for (s, u) in sections.iter().zip(&out) {
                for (c, d) in s.curves.iter().zip(&u.curves) {
                    assert_eq!(d.knots.len(), d.ctrl.len() + d.degree + 1, "{d:?}");
                    for k in 0..=100 {
                        let f = k as f64 / 100.0;
                        let (p, q) = (point_at(c, f).unwrap(), point_at(d, f).unwrap());
                        assert!(p.dist(q) < 1e-9, "at {f}: {p:?} vs {q:?}\n{c:?}\n{d:?}");
                    }
                }
                let lead = &out[0].curves;
                for (c, d) in lead.iter().zip(&u.curves) {
                    assert_eq!((c.degree, &c.knots, c.ctrl.len()), (d.degree, &d.knots, d.ctrl.len()));
                }
            }
        }
    }
}

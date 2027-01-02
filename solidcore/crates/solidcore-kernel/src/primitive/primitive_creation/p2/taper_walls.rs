//! The side walls of a draft extrusion that keep their curvature at the profile's
//! corners, or continue as their tangent planes there (SolidCraft change).
//!
//! Upstream: none at the pin. Ported from the SolidCraft fork of SMLib
//! (tangency-labs/smlib 54148db "draft corners that keep the curves' curvature" and
//! e8f23e0 "the tangent draft corner continues lines' and arcs' walls as their
//! tangent planes"), `source/SMLib/src/SmPrimitiveCreation.cpp`.
//!
//! | Rust                          | Fork                                  |
//! |-------------------------------|---------------------------------------|
//! | [`TaperCornerRefusal`]        | `SmTaperCornerRefusal`                |
//! | [`CornerRefusal`]             | `pOptRefusal`, `pOptRefusedCorner`    |
//! | `Wall` (private)              | `sm_DraftWall`                        |
//! | `Seam` (private)              | `sm_DraftSeam`                        |
//! | `section` (private)           | `sm_DraftSection`                     |
//! | `crossing` (private)          | `sm_DraftCrossing`                    |
//! | `off_section` (private)       | `sm_DraftOffSection`                  |
//! | `wall_normal` (private)       | `sm_DraftNormal`                      |
//! | `angle` (private)             | `sm_DraftAngle`                       |
//! | `param` (private)             | `sm_DraftParam`                       |
//! | `seam_point` (private)        | `sm_DraftSeamPoint`                   |
//! | `wall_curve` (private)        | `sm_DraftWallCurve`                   |
//! | `quartic` (private)           | `sm_Quartic`                          |
//! | `seam_pcurve` (private)       | `sm_DraftSeamPcurve`                  |
//! | `iso_pcurve` (private)        | `sm_DraftIsoPcurve`                   |
//! | `seam_curve` (private)        | `sm_DraftSeamCurve`                   |
//! | `draft_cone` (private)        | `sm_DraftCone`                        |
//! | `on_cone` (private)           | none (#2497)                          |
//! | `profile_plane` (private)     | none (#2497)                          |
//! | `lean_offsets` (private)      | none (#2497)                          |
//! | `seam_angles` (private)       | none (#2497)                          |
//! | `cone_face_angles` (private)  | none (#2497, WR-722)                  |
//! | `half_quadratic_roots` (private) | the quadratic of `sm_DraftSeamPcurve` |
//! | `has_corner`                  | `sm_DraftHasCorner`                   |
//! | `draft_input` (private)       | `sm_DraftInput`                       |
//! | `straight_bspline` (private)  | none (#16639)                         |
//! | `lines_and_arcs`              | `sm_DraftLinesAndArcs`                |
//! | `curvature_keeping_walls`     | `sm_CreateCurvatureKeepingWalls`      |
//! | `circle_closing_at_apex`      | none (#22149)                         |
//!
//! The method (from the fork): each profile curve's wall is the surface its draft
//! sweeps, a line's plane or an arc's cone, ruled from the curve to its offset at the
//! far end. At a sharp corner the two walls continue as themselves until they meet,
//! and the seam is their intersection, a conic: the rational quadratic through the
//! corner and the far crossing with the walls' common tangents there, through the
//! crossing at half height. On a plane wall its pcurve is its affine image; on a cone
//! wall a rational quartic in each of the cone's spans it crosses. An arc's wall whose
//! height runs along its axis is its exact cone (tangency-labs/smlib 3ae7bfa), any other
//! wall the surface ruled between its ends. A draft whose height leans off the profile's
//! plane (a normal near Z that `CreateTaperExtrude` snapped to Z) takes its sections in
//! planes parallel to the profile's, each line offset by its offset's part in the plane
//! (#2497; the fork reads the plane's normal as the height's, and refuses the draft). An
//! arc's wall on its cone covers just its face (WR-722), so the B-rep's shrink keeps its
//! exact pcurves. Every seam and pcurve is checked. With the tangent rule a
//! corner that opens a gap continues an arc's end along its tangent line (a flat
//! piece with no edge on the profile); a line's wall continues as itself.
//!
//! Deviations: out-params become return values (a refusal is
//! `Ok(Err(CornerRefusal))`, the fork's `SM_ERR_INVALID_INPUT` with its refusal set);
//! a profile curve is matched to its input by index into the caller's list; a cone
//! wall's seam pcurve has its weights scaled to start at 1 (the fork's grow with the
//! arc's radius, past the weight range of a B-spline, so a large arc's draft was refused); two
//! sections that touch within the rounding of computing their crossing touch (the fork's took
//! rounding's sign, so a tip where a line or an arc touches an arc was refused). No recursion;
//! every loop is bounded by the profile's curve count or a fixed sample count (the arc span
//! count is at most the arc's angle over a quarter turn). Walls whose sections all shrink to
//! one point close the whole section there, a pyramid's apex or a ridge's far end, where the
//! fork refused the draft (#17265). A profile that is one circle drafted inward past its
//! centre is its cone to the apex, where the fork's offset ran past the centre (#22149). A
//! B-spline input that is a straight line is a line (the fork takes only its lines, and
//! drafts a square of B-spline segments by the offset method, #16639).
//! A reflex corner that reaches a line wall across the section splits the section into two
//! loops there (the straight skeleton's split event), each going on and closing on its own;
//! the fork ran the walls through each other (solidcraft#33619).
//! A round whose radius the draft uses up before the far end is its cone to the apex, and
//! the walls it joined meet in a sharp corner from there up; the fork refused it
//! (solidcraft#38114).
//! A rounded reflex corner that reaches a wall across the section splits it the same way, where
//! it touches the wall, and so do two reflex corners that meet; a draft leaning out splits where
//! the space about the section does (a slot narrower at its mouth). Walls that close face to face
//! with nothing between them used up (a web between two slots) split it past either end of what
//! they share (solidcraft#41027), and a far end that would run through itself is refused.
//! The fork, and the split of #33619 at sharp corners, ran the walls through each other there
//! (solidcraft#38852).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // the fork's NaN-safe tests

use super::PrimitiveCreationAccess;
use crate::curve::composite_curve::{CompositeCurve, OffsetDirection};
use crate::curve::curve::p2::{CIRCLE_TYPE, LINE_TYPE};
use crate::curve::curve::{Curve, CurveKind};
use crate::error::primitive::PrimitiveFailure;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::gamma;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_line_closest_point;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{max2, min2, rad_to_deg, Point2, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p1::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::NOW;
use crate::surface::cone::Cone;
use crate::surface::surface::Surface;
use crate::topology::brep::p7::FaceCurvesInput;
use crate::topology::BrepId;

const OP: &str = "primitive::primitive_creation::p2::taper_walls";

/// Why a draft corner could not be closed (`SmTaperCornerRefusal`, SolidCraft change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaperCornerRefusal {
    /// `SM_TCR_APART`: the continued curves do not meet.
    Apart,
    /// `SM_TCR_NOT_EXACT`: a curve there is neither a line (or a straight B-spline) nor
    /// an arc, so its wall has
    /// no exact continuation (or the seam is not exact on its walls).
    NotExact,
    /// `SM_TCR_WALL_CLOSES`: a wall closes before the far end: its neighbours meet
    /// across it, or its arc shrinks to its centre (WR-571: a wall closes at the far end
    /// with the section still open there, the section closes with walls still apart, or an
    /// arc shrinks to its centre; a section that shrinks to one point closes there, #17265,
    /// on the far end too).
    WallCloses,
}

/// A refused draft corner: why, and the corner's point on the profile
/// (`pOptRefusal`, `pOptRefusedCorner`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerRefusal {
    /// Why the corner could not be closed.
    pub reason: TaperCornerRefusal,
    /// The corner's point on the profile curves.
    pub corner: Point3,
    /// Where a wall closes ([`TaperCornerRefusal::WallCloses`]), when it is known to be below
    /// the far end.
    pub closes: Option<WallClosing>,
}

/// Where a drafted wall closes before the far end (SolidCraft change, solidcraft#36572).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallClosing {
    /// The share of the height it closes at, above 0 and below 1.
    pub share: f64,
    /// What closes there.
    pub part: ClosingPart,
}

/// The part of the profile that closes ([`WallClosing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClosingPart {
    /// The strip between two parallel lines, twice as wide as the section is offset there.
    Strip,
    /// An arc, its radius the section's offset there.
    Arc,
    /// Walls that meet otherwise: the offset there gives no size of the profile.
    Other,
}

impl WallClosing {
    /// `part` closing at `share` of the height; none when that is not below the far end.
    pub(super) fn below_far_end(share: f64, part: ClosingPart) -> Option<Self> {
        (share > 0.0 && share < 1.0).then_some(Self { share, part })
    }
}

/// One profile curve, as its wall reads it (`sm_DraftWall`).
#[derive(Debug, Clone, Default)]
pub struct Wall {
    /// An arc of a circle, else a line.
    arc: bool,
    /// A line of no length on the profile: an arc's tangent plane at a corner.
    point: bool,
    /// Where the profile runs along it from.
    start: Point3,
    /// And to.
    end: Point3,
    // line
    /// Unit direction of travel.
    dir: Vec3,
    /// The offset at the far end, in the profile's plane.
    offset: Vec3,
    // arc
    center: Point3,
    /// The profile runs counterclockwise about it.
    axis: Vec3,
    x: Vec3,
    /// `axis x x`.
    y: Vec3,
    radius: f64,
    /// The radius at a fraction f of the height is `radius - f * shrink`.
    shrink: f64,
    /// Angles about `axis` from `x`, `end_ang > start_ang`.
    start_ang: f64,
    end_ang: f64,
    // the wall
    /// The parameter range its surface covers.
    lo: f64,
    hi: f64,
    /// Arc: the span ends, `lo` to `hi`.
    breaks: Vec<f64>,
    /// (not in the fork, solidcraft#38114) Arc: the fraction of the height at which its
    /// radius is used up, where that is not past the far end ([`runs_out`]). Its cone ends in
    /// its apex there.
    apex: Option<f64>,
}

/// A corner (or smooth joint) between the curve before and the curve after it
/// (`sm_DraftSeam`); with WR-571, a seam between
/// two walls next to each other over a stretch of the height: a corner of the profile,
/// or one where two walls meet once a wall between them has closed.
#[derive(Debug, Clone, Copy, Default)]
struct Seam {
    /// The seam's control points: the corner (its low end), its shoulder, the far end
    /// (its high end).
    p: Point3,
    s: Point3,
    x: Point3,
    /// The shoulder's weight.
    weight: f64,
    /// WR-571: the fractions of the height at `p` and at `x`.
    f0: f64,
    f1: f64,
}

/// A defect ([`PrimitiveFailure::Defect`]) with the status `SM_ERR` of the phrase it
/// replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::primitive(OP, PrimitiveFailure::Defect { why })
}

// Why each step that fails here is the kernel's fault (`PrimitiveFailure::Defect`).

/// Why an index into the walls' own lists is past them.
const WALL_INDEX: &str = "an index into the walls' own lists is past them, though each list \
     holds one entry per wall (or per span end, seam or piece) the walls were built with, and \
     each index is counted over that same list";
/// Why a piece's index is past the pieces.
const PIECE_INDEX: &str = "a wall piece's index is past the pieces, though every index a \
     wall's open ends hold is that of a piece pushed before it";
/// Why a seam piece's wall is past the walls.
const PIECE_WALL: &str = "a seam piece names a wall past the walls, though each piece is made \
     between two walls of the profile, by their indices";
/// Why an arc wall has fewer than two span ends.
const FEW_BREAKS: &str = "an arc wall has fewer than two span ends, though the walls' extents \
     give every arc wall the ends of its spans, at least its low and its high end";
/// Why a wall's cone has fewer than two V knots.
const FEW_V_KNOTS: &str = "the wall's cone has fewer than two V knots, though a cone's \
     B-spline form has at least one span along V";

/// Element `i` of one of the walls' own lists (a defect past it: upstream indexes
/// unchecked).
#[track_caller]
fn at<T: Copy>(v: &[T], i: usize) -> Result<T> {
    v.get(i).copied().ok_or_else(|| defect(WALL_INDEX))
}

/// Element `i` of one of the walls' own lists by reference (a defect past it).
#[track_caller]
fn at_ref<T>(v: &[T], i: usize) -> Result<&T> {
    v.get(i).ok_or_else(|| defect(WALL_INDEX))
}

/// The section of `w` at fraction `f` of the height, in the profile's plane: a line
/// (point, unit direction) or a circle (centre, radius) (`sm_DraftSection`).
fn section(w: &Wall, f: f64) -> (Point3, Vec3, f64) {
    if w.arc {
        (w.center, w.axis, w.radius - f * w.shrink)
    } else {
        (w.start + f * w.offset, w.dir, 0.0)
    }
}

/// Where the sections of `a` and `b` at fraction `f` cross, nearest `near` (all in the
/// profile's plane, whose unit normal is `n`); `None` when they do not cross
/// (`sm_DraftCrossing`). Sections that touch, as at a profile's tip where a line or an arc
/// meets an arc at 0 degrees, come out a hair apart or crossing by rounding: they are apart
/// only where the rounding bound proves it ([`touch_bound`], [`circles_may_meet`]), and touch at
/// one point otherwise.
///
/// Two walls that first touched partway up cross on both sides of that point, as far from it on
/// the one as on the other: `toward` says which of the two is meant ([`Piece::toward`]).
fn crossing(
    a: &Wall,
    b: &Wall,
    f: f64,
    n: Vec3,
    near: Point3,
    toward: Option<Vec3>,
) -> Option<Point3> {
    let mut it = crossings(a, b, f, n).into_iter();
    let mut x = it.next()?;
    for c in it {
        let better = match toward {
            Some(t) => (c - x).dot(t) > 0.0,
            None => c.distance_squared(near) < x.distance_squared(near),
        };
        if better {
            x = c;
        }
    }
    Some(x)
}

/// Where the sections of `a` and `b` at fraction `f` cross: at most two points ([`crossing`]).
fn crossings(a: &Wall, b: &Wall, f: f64, n: Vec3) -> Vec<Point3> {
    let (pa, da, ra) = section(a, f);
    let (pb, db, rb) = section(b, f);
    let mut cand: Vec<Point3> = Vec::new();
    if !a.arc && !b.arc {
        let den = da.cross(db).dot(n);
        if den.abs() < EFF_ZERO {
            return cand;
        }
        let s = (pb - pa).cross(db).dot(n) / den;
        cand.push(pa + s * da);
    } else if a.arc != b.arc {
        let l = if a.arc { pb } else { pa };
        let d = if a.arc { db } else { da };
        let c = if a.arc { pa } else { pb };
        let r = if a.arc { ra } else { rb };
        if r <= 0.0 {
            return cand;
        }
        let w = l - c;
        let bb = d.dot(w);
        let disc = bb * bb - (w.dot(w) - r * r);
        if disc >= 0.0 {
            let root = disc.sqrt();
            cand.push(l + (-bb - root) * d);
            cand.push(l + (-bb + root) * d);
        } else {
            // negative (or NaN) as computed: decided from the line's foot from the centre, c + q
            let dd = d.dot(d);
            let q = w - (bb / dd) * d;
            let qn = q.length();
            if !(qn - r <= touch_bound(w.length(), qn, r)) {
                return cand;
            }
            let root = ((r - qn) * (r + qn) / dd).max(0.0).sqrt();
            let foot = c + q;
            cand.push(foot - root * d);
            cand.push(foot + root * d);
        }
    } else {
        if ra <= 0.0 || rb <= 0.0 {
            return cand;
        }
        let mut e = pb - pa;
        let dd = e.length();
        if dd < EFF_ZERO {
            return cand;
        }
        let d2 = e.dot(e);
        e /= dd;
        let mut along = (ra * ra - rb * rb + dd * dd) / (2.0 * dd);
        let mut h2 = ra * ra - along * along;
        if h2 < 0.0 {
            // negative as computed: decided from the radii, the chord from the factored squares
            if !circles_may_meet(d2, ra, rb) {
                return cand;
            }
            along = ((ra - rb) * (ra + rb) + dd * dd) / (2.0 * dd);
            h2 = (ra - along) * (ra + along);
        }
        let h = h2.max(0.0).sqrt();
        let q = n.cross(e);
        cand.push(pa + along * e + h * q);
        cand.push(pa + along * e - h * q);
    }
    cand
}

/// A bound on how far [`crossing`]'s computed `|q| - r` lies from the exact one of the given
/// `l`, `c`, `d`, `r`, `q = w - (d.w / d.d) d` with `w = l - c` the line's foot from the
/// centre (the line `l + s d` meets the circle where `|q| <= r`), from the computed `wn = |w|`
/// and `qn = |q|`. Higham's model: `w` rounds once, `d.w` within `gamma_3 |d| |w|`
/// (Cauchy-Schwarz) and `d.d` within `gamma_3 |d|^2`, so their quotient times `d` within
/// `gamma_8` of `|d.w| / |d| <= |w|`, and the difference once, so `q` within `gamma_11 |w| + u
/// |q|`; `|q|` within `gamma_4`, and `|q| - r` rounds once. Taken as `gamma_16` of
/// `|w| + |q| + r` for the computed `|w|` and the bound's own rounding. A line that touches
/// its circle, as at a profile's tip where a line meets an arc at 0 degrees, has `|q| - r`
/// of about 0 and a computed one of either sign; within the bound the foot (or the points
/// either side of it) is within the bound of both sections. Read only where the discriminant
/// `(d.w)^2 - (w.w - r^2)` comes out negative (it rounds with `|w|^2`), so lines that crossed
/// as computed still do.
fn touch_bound(wn: f64, qn: f64, r: f64) -> f64 {
    gamma(16) * (wn + qn + r)
}

/// Whether two circles of radii `ra` and `rb` whose centres' computed squared distance is
/// `d2` are not proved apart (they touch or cross): they meet where
/// `(ra - rb)^2 <= D^2 <= (ra + rb)^2` (from
/// `4 D^2 h^2 = ((ra + rb)^2 - D^2)(D^2 - (ra - rb)^2)`, `h` the half chord), which
/// [`crossing`]'s `h^2 = ra^2 - along^2` decides badly conditioned (`along` divides by D);
/// where they meet, the chord is then taken from `(ra - rb)(ra + rb)` and
/// `(ra - along)(ra + along)`, which round little where the radii are close.
/// `d2` is within `gamma_5` of the exact `D^2` (the difference rounds once, the squares and
/// their sum), each square of a radius sum or difference within `gamma_3`; taken as
/// `gamma_12` of the two sides for the comparison's own rounding. Read only where `h^2` comes
/// out negative, so circles that crossed as computed still do.
fn circles_may_meet(d2: f64, ra: f64, rb: f64) -> bool {
    let lo = (ra - rb) * (ra - rb);
    let hi = (ra + rb) * (ra + rb);
    d2 + gamma(12) * (d2 + lo) >= lo && d2 - gamma(12) * (d2 + hi) <= hi
}

/// The distance from `q` (in the profile's plane) to the section of `w` at fraction
/// `f` (`sm_DraftOffSection`).
fn off_section(w: &Wall, f: f64, q: Point3) -> f64 {
    let (p, d, r) = section(w, f);
    let v = q - p;
    if w.arc {
        return (v.length() - r).abs();
    }
    (v - v.dot(d) * d).length()
}

/// The wall's normal (unnormalised) at `q`, a point of its section (in the profile's
/// plane), for the height `h`: the curve's tangent across the ruling there
/// (`sm_DraftNormal`).
fn wall_normal(w: &Wall, q: Point3, h: Vec3) -> Result<Vec3> {
    if !w.arc {
        return Ok(w.dir.cross(w.offset + h));
    }
    let r = (q - w.center).unitize()?;
    let t = w.axis.cross(r);
    Ok(t.cross(h - w.shrink * r))
}

/// The angle of `q` about the arc's axis, unwrapped to within half a turn of `near`
/// (`sm_DraftAngle`).
fn angle(w: &Wall, q: Point3, near: f64) -> f64 {
    let r = q - w.center;
    let mut a = det::atan2(r.dot(w.y), r.dot(w.x));
    while a < near - PI {
        a += 2.0 * PI;
    }
    while a > near + PI {
        a -= 2.0 * PI;
    }
    a
}

/// The wall's parameter of `q` (in the profile's plane, on its section at fraction
/// `f`) (`sm_DraftParam`).
fn param(w: &Wall, q: Point3, f: f64, near: f64) -> Result<f64> {
    if !w.arc {
        return Ok((q - w.start - f * w.offset).dot(w.dir));
    }
    // the span holding the angle, then its parameter: tan((a - mid)/2) = tan(half/2) (2 tau - 1)
    let a = angle(w, q, near);
    let n = w.breaks.len();
    let mut j = 0;
    while j + 2 < n && a > at(&w.breaks, j + 1)? {
        j += 1;
    }
    let t0 = at(&w.breaks, j)?;
    let t1 = at(&w.breaks, j + 1)?;
    let half = 0.5 * (t1 - t0);
    let tau = 0.5 * (det::tan(0.5 * (a - 0.5 * (t0 + t1))) / det::tan(0.5 * half) + 1.0);
    Ok(t0 + (t1 - t0) * tau)
}

/// The point of the seam at `s` in `[0, 1]` (`sm_DraftSeamPoint`).
fn seam_point(seam: &Seam, s: f64) -> Point3 {
    let b0 = (1.0 - s) * (1.0 - s);
    let b1 = 2.0 * s * (1.0 - s) * seam.weight;
    let b2 = s * s;
    (b0 * seam.p + b1 * seam.s + b2 * seam.x) / (b0 + b1 + b2)
}

/// `SmBSplineCurve::CreateCanonical` with piecewise Bezier knots and no trim.
fn canonical(
    dim: u64,
    degree: usize,
    points: &[Point3],
    form: BSplineCurveForm,
    mults: &[usize],
    knots: &[f64],
    weights: Option<&[f64]>,
) -> Result<BSplineCurve> {
    BSplineCurve::create_canonical(&CanonicalData {
        dim,
        degree,
        control_points: points,
        form,
        knot_multiplicities: mults,
        knots,
        knot_type: KnotType::PiecewiseBezierKnots,
        weights,
        trim: None,
    })
}

/// The wall's curve at fraction `f` (0 the profile's curve, 1 the far end's), over
/// `lo..hi` (`sm_DraftWallCurve`).
fn wall_curve(w: &Wall, f: f64, h: Vec3) -> Result<BSplineCurve> {
    let mut points = Vec::new();
    let mut weights = Vec::new();
    let mut mults = Vec::new();
    let mut knots = Vec::new();
    if !w.arc {
        let base = w.start + f * (w.offset + h);
        points.push(base + w.lo * w.dir);
        points.push(base + w.hi * w.dir);
        mults.push(2);
        mults.push(2);
        knots.push(w.lo);
        knots.push(w.hi);
        return canonical(
            3,
            1,
            &points,
            BSplineCurveForm::PolylineForm,
            &mults,
            &knots,
            None,
        );
    }
    let r = w.radius - f * w.shrink;
    let c = w.center + f * h;
    let n = w.breaks.len();
    let mut j = 0;
    while j + 1 < n {
        let t0 = at(&w.breaks, j)?;
        let t1 = at(&w.breaks, j + 1)?;
        let half = 0.5 * (t1 - t0);
        let mid = 0.5 * (t0 + t1);
        if j == 0 {
            points.push(c + r * (det::cos(t0) * w.x + det::sin(t0) * w.y));
            weights.push(1.0);
        }
        points.push(c + (r / det::cos(half)) * (det::cos(mid) * w.x + det::sin(mid) * w.y));
        weights.push(det::cos(half));
        points.push(c + r * (det::cos(t1) * w.x + det::sin(t1) * w.y));
        weights.push(1.0);
        knots.push(t0);
        mults.push(if j == 0 { 3 } else { 2 });
        j += 1;
    }
    knots.push(at(&w.breaks, n.wrapping_sub(1))?);
    mults.push(3);
    canonical(
        3,
        2,
        &points,
        BSplineCurveForm::CircularArc,
        &mults,
        &knots,
        Some(&weights),
    )
}

/// Bernstein coefficients of the product of two quadratics (`sm_Quartic`).
fn quartic(a: [f64; 3], b: [f64; 3]) -> [f64; 5] {
    const BINOM2: [f64; 3] = [1.0, 2.0, 1.0];
    const BINOM4: [f64; 5] = [1.0, 4.0, 6.0, 4.0, 1.0];
    let mut c = [0.0; 5];
    for (k, (ck, bk4)) in c.iter_mut().zip(BINOM4).enumerate() {
        *ck = 0.0;
        for (i, (ai, bi2)) in a.iter().zip(BINOM2).enumerate() {
            let Some(j) = k.checked_sub(i) else {
                continue;
            };
            let (Some(bj), Some(bj2)) = (b.get(j), BINOM2.get(j)) else {
                continue;
            };
            *ck += bi2 * bj2 * ai * bj;
        }
        *ck /= bk4;
    }
    c
}

/// The real roots of `qa s^2 + 2 qb s + qc`, `qa` taken for zero within `EFF_ZERO * scale`
/// (the linear root then), in the stable form.
fn half_quadratic_roots(qa: f64, qb: f64, qc: f64, scale: f64) -> Vec<f64> {
    let mut r = Vec::with_capacity(2);
    if qa.abs() <= EFF_ZERO * scale {
        if qb != 0.0 {
            r.push(-qc / (2.0 * qb));
        }
    } else {
        let disc = qb * qb - qa * qc;
        if disc >= 0.0 {
            let q = -(qb + if qb >= 0.0 { disc.sqrt() } else { -disc.sqrt() });
            if q != 0.0 {
                r.push(qc / q);
            }
            r.push(q / qa);
        }
    }
    r
}

/// The least and greatest angle about the arc wall `w`'s axis, unwrapped near `near`, of
/// the seam's points in the profile's plane (each less its height): at the seam's ends,
/// or where its angle turns. The point less its height and the centre is `Q(s) / W(s)`,
/// `Q` a quadratic (the height fraction is affine in space) and `W > 0`, so the angle
/// turns where `Q x Q'` about the axis vanishes, `(b x a) s^2 + 2 (c x a) s + c x b` for
/// `Q = a s^2 + b s + c`: a quadratic's roots (#2497).
fn seam_angles(w: &Wall, seam: &Seam, n: Vec3, h: Vec3, near: f64) -> (f64, f64) {
    let height = h.dot(n);
    let in_plane = |q: Point3| q - (seam.f0 + (q - seam.p).dot(n) / height) * h;
    let [q0, q1, q2] = [(seam.p, 1.0), (seam.s, seam.weight), (seam.x, 1.0)].map(|(c, wk)| {
        let r = in_plane(c) - w.center;
        (wk * r.dot(w.x), wk * r.dot(w.y))
    });
    let a = (q0.0 - 2.0 * q1.0 + q2.0, q0.1 - 2.0 * q1.1 + q2.1);
    let b = (2.0 * (q1.0 - q0.0), 2.0 * (q1.1 - q0.1));
    let cross = |u: (f64, f64), v: (f64, f64)| u.0 * v.1 - u.1 * v.0;
    let (qa, qb, qc) = (cross(b, a), cross(q0, a), cross(q0, b));
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let turns = half_quadratic_roots(qa, qb, qc, qa.abs() + qb.abs() + qc.abs());
    for t in [0.0, 1.0]
        .into_iter()
        .chain(turns.into_iter().filter(|t| *t > 0.0 && *t < 1.0))
    {
        let ang = angle(w, in_plane(seam_point(seam, t)), near);
        lo = min2(lo, ang);
        hi = max2(hi, ang);
    }
    (lo, hi)
}

/// (not in the fork, solidcraft#39472) The angle to unwrap `seam`'s points near on the arc wall `w`:
/// `end`, the angle of the wall's end it is at, for a seam from the profile. A seam that starts
/// further up can start anywhere along the arc (where a corner or a line split it) and reach its
/// other end, half a turn or more from `end`: its middle's, unwrapped from its low end, which is
/// on the arc.
fn seam_near(w: &Wall, seam: &Seam, n: Vec3, h: Vec3, end: f64) -> f64 {
    if !w.arc || !(seam.f0 > 0.0) {
        return end;
    }
    let at = |t: f64, near: f64| {
        let q = seam_point(seam, t);
        let f = seam.f0 + (q - seam.p).dot(n) / h.dot(n);
        angle(w, q - f * h, near)
    };
    at(0.5, at(0.0, 0.5 * (w.start_ang + w.end_ang)))
}

/// The seam's pcurve on wall `w`, whose surface parameters are
/// `(u0 + f (u1 - u0), v0 + (t - t0) * v_scale)` for the wall's fraction `f` and curve
/// parameter `t` (`sm_DraftSeamPcurve`). On an arc's wall the seam is cut where it
/// crosses from one span to the next, each piece the rational quartic of its span, its
/// weights scaled to start at 1. `SM_ERR` when a piece leaves its span or a weight is not
/// positive.
#[allow(clippy::too_many_arguments)] // the fork's arguments, and the WR-571 mode
fn seam_pcurve(
    w: &Wall,
    seam: &Seam,
    n: Vec3,
    h: Vec3,
    [u0, u1]: [f64; 2],
    t0: f64,
    v0: f64,
    v_scale: f64,
    apex: bool,
) -> Result<BSplineCurve> {
    let cp = [seam.p, seam.s, seam.x];
    let sw = [1.0, seam.weight, 1.0];
    let height = h.dot(n);
    // f of each control point (the height fraction is affine in space; WR-571: from the
    // seam's low end)
    let f0 = if apex { seam.f0 } else { 0.0 };
    let sf = cp.map(|c| f0 + (c - seam.p).dot(n) / height);
    let mut points = Vec::new();
    let mut weights = Vec::new();
    let knots = [0.0, 1.0];
    if !w.arc {
        // a plane: (f, t) affine in space
        for ((c, f), wk) in cp.iter().zip(sf).zip(sw) {
            let q = *c - f * h;
            let t = (q - w.start - f * w.offset).dot(w.dir);
            points.push(Point3::new(
                u0 + f * (u1 - u0),
                v0 + (t - t0) * v_scale,
                0.0,
            ));
            weights.push(wk);
        }
        return canonical(
            2,
            2,
            &points,
            BSplineCurveForm::Unspecified,
            &[3, 3],
            &knots,
            Some(&weights),
        );
    }
    // a cone: in each span of the wall's surface the seam crosses, its piece's pcurve is a
    // rational quartic (the span's parameter is a Moebius map of tan of the half angle, a
    // ratio of quadratics along the conic); the seam is cut where its angle crosses a
    // span's end (a quadratic's root) (the fork's tangency-labs/smlib@3ae7bfa)
    let nb = w.breaks.len();
    if nb < 2 {
        return Err(defect(FEW_BREAKS));
    }
    // the seam's homogeneous control points and their height fractions
    let swh = sw;
    let sfh = sf;
    let sph = [cp[0] * sw[0], cp[1] * sw[1], cp[2] * sw[2]];
    // the seam's parameters where it crosses a span's end: c(s) . n_b = 0 for the end's
    // half-plane normal n_b, c(s) the seam's homogeneous point less its height, less the
    // centre
    let mut cuts = vec![0.0];
    {
        let mut roots = Vec::new();
        for b in 1..nb.saturating_sub(1) {
            let db_ang = at(&w.breaks, b)?;
            let nrm = -det::sin(db_ang) * w.x + det::cos(db_ang) * w.y;
            let dir = det::cos(db_ang) * w.x + det::sin(db_ang) * w.y;
            let mut c = [0.0; 3];
            let mut d = [0.0; 3];
            for ((ck, dk), ((p, f), wk)) in c
                .iter_mut()
                .zip(d.iter_mut())
                .zip(cp.iter().zip(sf).zip(sw))
            {
                let r = *p - f * h - w.center;
                *ck = wk * r.dot(nrm);
                *dk = wk * r.dot(dir);
            }
            // c0 (1-s)^2 + 2 c1 s (1-s) + c2 s^2 = a s^2 + 2 b s + c0
            let qa = c[0] - 2.0 * c[1] + c[2];
            let qb = c[1] - c[0];
            let qc = c[0];
            let r = half_quadratic_roots(qa, qb, qc, c[0].abs() + c[1].abs() + c[2].abs());
            for t in r {
                if !(t > EFF_ZERO && t < 1.0 - EFF_ZERO) {
                    continue;
                }
                // on the end's own half-plane, not its opposite
                let dd = (1.0 - t) * (1.0 - t) * d[0] + 2.0 * t * (1.0 - t) * d[1] + t * t * d[2];
                if dd > 0.0 {
                    roots.push(t);
                }
            }
        }
        roots.sort_by(f64::total_cmp);
        cuts.extend(roots);
    }
    cuts.push(1.0);
    // the homogeneous seam point at blossom (x, y): B(x, x) is the point at x
    let blossom = |x: f64, y: f64| -> (Vec3, f64, f64) {
        let c0 = (1.0 - x) * (1.0 - y);
        let c1 = (1.0 - x) * y + x * (1.0 - y);
        let c2 = x * y;
        (
            c0 * sph[0] + c1 * sph[1] + c2 * sph[2],
            c0 * swh[0] + c1 * swh[1] + c2 * swh[2],
            c0 * swh[0] * sfh[0] + c1 * swh[1] * sfh[1] + c2 * swh[2] * sfh[2],
        )
    };
    // the homogeneous seam point at s (`fnAt`)
    let point_at = |t: f64| -> (Vec3, f64, f64) {
        let b0 = (1.0 - t) * (1.0 - t);
        let b1 = 2.0 * t * (1.0 - t);
        let b2 = t * t;
        (
            b0 * sph[0] + b1 * sph[1] + b2 * sph[2],
            b0 * swh[0] + b1 * swh[1] + b2 * swh[2],
            b0 * swh[0] * sfh[0] + b1 * swh[1] * sfh[1] + b2 * swh[2] * sfh[2],
        )
    };
    let mut prev_w = 0.0;
    for (piece, (&c0, &c1)) in cuts.iter().zip(cuts.iter().skip(1)).enumerate() {
        // the piece as a rational quadratic: its ends and the crossing of their tangents,
        // by blossoming the homogeneous curve: B(t0, t0), B(t0, t1), B(t1, t1)
        let q = [blossom(c0, c0), blossom(c0, c1), blossom(c1, c1)];
        // the span holding the piece: its middle's angle
        let (mid_p, mid_w, mid_f) = point_at(0.5 * (c0 + c1));
        let mid_q = mid_p / mid_w - (mid_f / mid_w) * h;
        let am = angle(w, mid_q, 0.5 * (w.lo + w.hi));
        let mut j = 0;
        while j + 2 < nb && am > at(&w.breaks, j + 1)? {
            j += 1;
        }
        let s0 = at(&w.breaks, j)?;
        let s1 = at(&w.breaks, j + 1)?;
        let mid = 0.5 * (s0 + s1);
        let tan_q = det::tan(0.25 * (s1 - s0));
        let xm = det::cos(mid) * w.x + det::sin(mid) * w.y;
        let ym = w.axis.cross(xm);
        // tau = (dy + tanq (rho + dx)) / (2 tanq (rho + dx)), each term affine in space
        let mut num = [0.0; 3];
        let mut den = [0.0; 3];
        let mut su = [0.0; 3];
        let mut wt = [0.0; 3];
        for (k, (qp, qw, qf)) in q.iter().copied().enumerate() {
            let f = qf / qw;
            let c = qp / qw;
            let r = c - f * h - w.center;
            let rho = w.radius - f * w.shrink;
            let dx = r.dot(xm);
            let dy = r.dot(ym);
            if let (Some(nk), Some(dk), Some(uk), Some(tk)) =
                (num.get_mut(k), den.get_mut(k), su.get_mut(k), wt.get_mut(k))
            {
                *nk = qw * (dy + tan_q * (rho + dx));
                *dk = qw * 2.0 * tan_q * (rho + dx);
                *uk = qw * (u0 + f * (u1 - u0));
                *tk = qw;
            }
        }
        let d4 = quartic(wt, den);
        let u4 = quartic(su, den);
        let t4 = quartic(num, wt);
        // the pieces join with one weight: scale this piece's to the last one's end, and the
        // first piece's to start at 1 (scaled by one factor the curve is the same; as built
        // the weights grow with the arc's radius, past the range a B-spline takes)
        let scale = if !(d4[0] > 0.0) {
            1.0
        } else if piece == 0 {
            1.0 / d4[0]
        } else {
            prev_w / d4[0]
        };
        for (k, ((dk, uk), tk)) in d4.iter().zip(u4).zip(t4).enumerate() {
            if !(*dk > 0.0) {
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::SeamWeightNotPositive { weight: *dk },
                ));
            }
            let tau = tk / dk;
            if tau < -EFF_ZERO_SQRT || tau > 1.0 + EFF_ZERO_SQRT {
                // the piece leaves its span
                return Err(SolidError::primitive(
                    OP,
                    PrimitiveFailure::SeamLeavesSpan { tau },
                ));
            }
            let t = s0 + (s1 - s0) * tau;
            if piece > 0 && k == 0 {
                // shared with the last piece's end
                continue;
            }
            points.push(Point3::new(uk / dk, v0 + (t - t0) * v_scale, 0.0));
            weights.push(*dk * scale);
        }
        prev_w = d4[4] * scale;
    }
    let last = cuts.len().saturating_sub(1);
    let mults: Vec<usize> = (0..cuts.len())
        .map(|k| if k == 0 || k == last { 5 } else { 4 })
        .collect();
    canonical(
        2,
        4,
        &points,
        BSplineCurveForm::Unspecified,
        &mults,
        &cuts,
        Some(&weights),
    )
}

/// A 2D line from `(ua, va)` to `(ub, vb)` over `[t0, t1]` (`sm_DraftIsoPcurve`).
fn iso_pcurve(ua: f64, va: f64, ub: f64, vb: f64, t0: f64, t1: f64) -> Result<BSplineCurve> {
    canonical(
        2,
        1,
        &[Point3::new(ua, va, 0.0), Point3::new(ub, vb, 0.0)],
        BSplineCurveForm::PolylineForm,
        &[2, 2],
        &[t0, t1],
        None,
    )
}

/// The seam as a curve: the rational quadratic on `[0, 1]` (`sm_DraftSeamCurve`).
fn seam_curve(seam: &Seam) -> Result<BSplineCurve> {
    canonical(
        3,
        2,
        &[seam.p, seam.s, seam.x],
        BSplineCurveForm::Unspecified,
        &[3, 3],
        &[0.0, 1.0],
        Some(&[1.0, seam.weight, 1.0]),
    )
}

/// An arc's wall as its exact cone, in the cone's own parametrization (`sm_DraftCone`,
/// the fork's tangency-labs/smlib@3ae7bfa): about the arc's axis (its angles the
/// wall's, from `x`), NURBS `u` along the height from the profile's curve (`f = 0`) to
/// the far end's (`f = 1`), NURBS `v` round the angles `lo..hi` in the cone's equal
/// spans of at most a quarter turn. Its normal is the ruled wall's. `None` for a line's
/// wall, or when the height is not along the axis (an oblique wall is no cone of
/// revolution about it). A round that runs out ([`runs_out`]) is its cone to the apex: `u`
/// ends there.
fn draft_cone(k: &Kernel, w: &Wall, h: Vec3) -> Result<Option<Cone>> {
    if !on_cone(w, h) {
        return Ok(None);
    }
    let (h, r1) = match w.apex {
        Some(f) => (f * h, 0.0),
        None => (h, w.radius - w.shrink),
    };
    let along = h.dot(w.axis);
    let r0 = w.radius;
    // the profile's end (f = 0) at the base when the height runs along the axis, else at
    // the top with the linear direction run top to bottom (the cone's `inside_out`)
    let down = along < 0.0;
    let origin = Axis2Placement::new(if down { w.center + h } else { w.center }, w.x, w.y);
    let mut cone = Cone::create_canonical(
        k,
        &origin,
        if down { r1 } else { r0 },
        if down { r0 } else { r1 },
        along.abs(),
        true,
        down,
    )?;
    // (not in the fork, solidcraft#39472) the cone takes angles within a turn of 0, and an arc from
    // half a turn to a whole one can end a rounding past it: the same angles a turn back
    let (lo, hi) = (rad_to_deg(w.lo), rad_to_deg(w.hi));
    let turn = if hi > 360.0 {
        -360.0
    } else if lo < -360.0 {
        360.0
    } else {
        0.0
    };
    cone.adjust_step_uv_domain(
        k,
        &Extent2d::from_bounds(lo + turn, 0.0, hi + turn, along.abs()),
    )?;
    Ok(Some(cone))
}

/// Whether `w` is an arc whose wall is its cone ([`draft_cone`]): the height `h` runs
/// along its axis.
fn on_cone(w: &Wall, h: Vec3) -> bool {
    let along = h.dot(w.axis);
    w.arc && (h - along * w.axis).length() <= EFF_ZERO * (1.0 + along.abs())
}

/// The angles an arc's wall on its cone covers (WR-722): just its face, from the least
/// angle of its seams to the greatest ([`seam_angles`]; the face's bottom and top arcs
/// run between the seams' ends), so `SmBrep::ShrinkGeometry` finds the face's domain its
/// surface's and keeps its exact pcurves. The reach padded past the seams leaves the face
/// short of its surface, which `ShrinkGeometry` trims, removing every trim curve to
/// project the edges again (#2497). `None` for any other wall.
fn cone_face_angles<'s>(
    w: &Wall,
    seams: impl IntoIterator<Item = (&'s Seam, f64)>,
    n: Vec3,
    h: Vec3,
) -> Option<(f64, f64)> {
    if !on_cone(w, h) {
        return None;
    }
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for (seam, near) in seams {
        let (a, b) = seam_angles(w, seam, n, h, near);
        lo = min2(lo, a);
        hi = max2(hi, b);
    }
    Some((lo, hi))
}

/// The tangent at `t` (`Evaluate(t, 1, TRUE, v)`), `None` when it fails.
fn tangent(k: &Kernel, c: &Curve, t: f64) -> Option<Vec3> {
    c.evaluate(k, t, 1, true, true)
        .ok()
        .and_then(|v| v.get(1).copied())
}

/// Whether the profile, its segments in `composite`, has a sharp corner
/// (`sm_DraftHasCorner`).
pub(super) fn has_corner(k: &Kernel, composite: &CompositeCurve, n: Vec3) -> bool {
    let canon = composite.canonical();
    let count = canon.curves.len();
    for i in 0..count {
        let prev = (i + count - 1) % count;
        let (Some(a), Some(b), Some(&sa), Some(&sb)) = (
            canon.curves.get(prev),
            canon.curves.get(i),
            canon.senses.get(prev),
            canon.senses.get(i),
        ) else {
            return false;
        };
        let (ia, ib) = (a.natural_interval(), b.natural_interval());
        let Some(mut va) = tangent(k, a, if sa { ia.max() } else { ia.min() }) else {
            return false;
        };
        let Some(mut vb) = tangent(k, b, if sb { ib.min() } else { ib.max() }) else {
            return false;
        };
        if !sa {
            va = -va;
        }
        if !sb {
            vb = -vb;
        }
        let Ok(turn) = n.ccw_angle_between(va, vb) else {
            return false;
        };
        if turn.abs() > EFF_ZERO_SQRT {
            return true;
        }
    }
    false
}

/// Whether `input` is a B-spline whose control points have positive weights (or none) and
/// lie within `tol` of the segment `a b` between its ends, which is longer than `tol`: the
/// whole curve lies in their convex hull, so within `tol` of that segment, and it is that
/// straight line (#16639; the fork takes only lines). Each point `q`'s distance from the
/// segment is proved: its foot on the chord (clamped to the segment) and the residual round
/// as in [`touch_bound`], the point's Euclidean form once more, taken as `gamma_16` of
/// `|q| + |a| + |b - a|`; the computed distance plus that bound is at most `tol`.
fn straight_bspline(input: &Curve, tol: f64) -> bool {
    let CurveKind::BSpline(c) = input.kind() else {
        return false;
    };
    let Some(nurb) = c.gw_nurb() else {
        return false;
    };
    let pts = nurb.cpts();
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
        return false;
    };
    let a = first.to_euclid();
    let d = last.to_euclid() - a;
    let dd = d.dot(d);
    let chord = dd.sqrt();
    if !(chord > tol) {
        return false;
    }
    pts.iter().all(|p| {
        if !(p.w == NOW || p.w > 0.0) {
            return false;
        }
        let q = p.to_euclid();
        let w = q - a;
        let t = (d.dot(w) / dd).clamp(0.0, 1.0);
        let off = (w - d * t).length();
        off + gamma(16) * (q.length() + a.length() + chord) <= tol
    })
}

/// Runs a line wall's far edge `top` over `[0, 1]` where its own parameters, kept from the
/// whole line, start too far along it (#32256). A parameter `t` rounds by up to
/// `f64::EPSILON |t|`, so by that over the edge's length of the edge. A trim is a line from
/// its parameter 0, and that of a cap no wider than the edge then misses its own ends by more
/// than the `EFF_ZERO` that [`Line::assert_valid`](crate::curve::line::Line::assert_valid)
/// allows. The edge's points stay, and so does any edge that rounds less.
fn from_its_start(top: &mut BSplineCurve) -> Result<()> {
    let own = top.natural_interval();
    let furthest = max2(own.min().abs(), own.max().abs());
    if f64::EPSILON * furthest > EFF_ZERO * own.length() {
        top.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
    }
    Ok(())
}

/// The line or circle among `inputs` that the profile's segment `c` is (its copy,
/// split at tangent breaks, is a plain B-spline; a line or a circle has none, so it is
/// the one with the same ends and middle), or `None` (`sm_DraftInput`). A straight
/// B-spline ([`straight_bspline`]) is a line here.
fn draft_input<'a>(
    k: &Kernel,
    c: &Curve,
    inputs: &'a [Curve],
    tol: f64,
) -> Result<Option<&'a Curve>> {
    let ivl = c.natural_interval();
    let start = c.evaluate_point(k, ivl.min())?;
    let end = c.evaluate_point(k, ivl.max())?;
    let mid = c.evaluate_point(k, ivl.mid())?;
    for input in inputs {
        if !(input.is_kind_of(CIRCLE_TYPE)
            || input.is_kind_of(LINE_TYPE)
            || straight_bspline(input, tol))
        {
            continue;
        }
        let j = input.natural_interval();
        // (GetEnds' status is ignored)
        let (a, b) = input
            .ends(k)
            .map_or((Point3::ZERO, Point3::ZERO), |e| (e.start, e.end));
        let m = input.evaluate_point(k, j.mid())?;
        let ends = (a.distance(start) <= tol && b.distance(end) <= tol)
            || (b.distance(start) <= tol && a.distance(end) <= tol);
        if ends && m.distance(mid) <= tol {
            return Ok(Some(input));
        }
    }
    Ok(None)
}

/// Whether every segment of the profile `composite` is a line (or a straight B-spline) or
/// an arc among
/// `inputs` (`sm_DraftLinesAndArcs`).
pub(super) fn lines_and_arcs(
    k: &Kernel,
    composite: &CompositeCurve,
    inputs: &[Curve],
    tol: f64,
) -> Result<bool> {
    for c in composite.canonical().curves {
        if draft_input(k, c, inputs, tol)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A refusal of `reason` at `corner`.
const fn refuse(reason: TaperCornerRefusal, corner: Point3) -> Walls {
    Err(CornerRefusal {
        reason,
        corner,
        closes: None,
    })
}

/// [`refuse`] of a wall that closes, at `corner`: `part` of the profile, at `f`.
fn refuse_closing_at(corner: Point3, f: f64, part: ClosingPart) -> Walls {
    refuse(TaperCornerRefusal::WallCloses, corner).map_err(|refusal| CornerRefusal {
        closes: WallClosing::below_far_end(f, part),
        ..refusal
    })
}

/// The far end's curves, or the refused corner.
type Walls = core::result::Result<Vec<Curve>, CornerRefusal>;

/// The inputs of [`curvature_keeping_walls`].
pub(super) struct WallsInput<'a> {
    /// (not in the fork, solidcraft#41027) Refuse a corner that opens a gap: its rule closes it
    /// with a round, which these walls don't make.
    pub(super) no_gaps: bool,
    /// `bTangent`: gaps closed by the walls' tangent planes.
    pub tangent: bool,
    /// The profile, one closed chain.
    pub composite: &'a CompositeCurve,
    /// The curves it was made from (its lines, straight B-splines and circles).
    pub inputs: &'a [Curve],
    /// The unit normal the height runs along (`CreateTaperExtrude`'s): the profile's
    /// plane's, or near it where `CreateTaperExtrude` snapped a normal near Z to Z (the
    /// draft then leans off the plane: `profile_plane`).
    pub normal: Vec3,
    /// `+` along the normal, `-` opposite.
    pub height: f64,
    /// How far the far end's section is offset (> 0).
    pub offset: f64,
    /// The side it is offset to.
    pub side: OffsetDirection,
    /// The B-rep's tolerance.
    pub tol: f64,
    /// The walls' edges are matched within the tolerance itself
    /// ([`super::taper::EdgeMatching::Exact`]).
    pub exact: bool,
}

/// One profile segment `pc`, run along `sense`, as its wall reads it: an arc of a circle
/// among the inputs (counterclockwise about its axis, its angles from `x`), or a line;
/// `Err` with its start point when it is neither (`sm_DraftInput` found none).
fn read_wall(
    k: &Kernel,
    input: &WallsInput<'_>,
    pc: &Curve,
    sense: bool,
) -> Result<core::result::Result<Wall, Point3>> {
    let WallsInput {
        inputs,
        normal: n,
        offset,
        side,
        tol,
        ..
    } = *input;
    let side = if side == OffsetDirection::LeftHandSide {
        1.0
    } else {
        -1.0
    };
    let mut w = Wall::default();
    let ivl = pc.natural_interval();
    w.start = pc.evaluate_point(k, if sense { ivl.min() } else { ivl.max() })?;
    w.end = pc.evaluate_point(k, if sense { ivl.max() } else { ivl.min() })?;
    let v = pc.evaluate(k, if sense { ivl.min() } else { ivl.max() }, 1, true, true)?;
    let v1 = at(&v, 1)?;
    let t = if sense { v1 } else { -v1 };
    let found = draft_input(k, pc, inputs, tol)?;
    match found.map(Curve::kind) {
        Some(CurveKind::Ellipse(circle)) if found.is_some_and(|c| c.is_kind_of(CIRCLE_TYPE)) => {
            let frame = circle.position();
            w.arc = true;
            w.center = frame.origin();
            w.radius = circle.radius();
            w.x = frame.x_axis().unitize()?;
            let kk = w.x.cross(frame.y_axis()).unitize()?;
            // counterclockwise about the axis it is run along
            w.axis = if kk.cross(w.start - w.center).dot(t) >= 0.0 {
                kk
            } else {
                -kk
            };
            w.y = w.axis.cross(w.x);
            w.shrink = side * n.dot(w.axis) * offset;
            w.start_ang = angle(&w, w.start, 0.0);
            w.end_ang = angle(&w, w.end, w.start_ang);
            if w.end_ang <= w.start_ang + EFF_ZERO_SQRT {
                w.end_ang += 2.0 * PI;
            }
        }
        Some(_) => {
            w.arc = false;
            w.dir = (w.end - w.start).unitize()?;
            w.offset = side * offset * n.cross(w.dir);
        }
        None => return Ok(Err(w.start)),
    }
    Ok(Ok(w))
}

/// The walls of the profile, read from its segments (the first loop of
/// `sm_CreateCurvatureKeepingWalls`). Of the arcs that close before the far end, the one that
/// closes lowest is refused (SolidCraft change, solidcraft#36572: the fork refuses the first).
fn read_walls(
    k: &Kernel,
    input: &WallsInput<'_>,
) -> Result<core::result::Result<Vec<Wall>, CornerRefusal>> {
    let canon = input.composite.canonical();
    let mut walls: Vec<Wall> = Vec::new();
    for (pc, &sense) in canon.curves.iter().zip(&canon.senses) {
        let w = match read_wall(k, input, pc, sense)? {
            Ok(w) => w,
            Err(start) => {
                return Ok(Err(CornerRefusal {
                    reason: TaperCornerRefusal::NotExact,
                    corner: start,
                    closes: None,
                }));
            }
        };
        walls.push(w);
    }
    // the arcs the draft uses up: a round between two walls ends in its cone's apex
    // (solidcraft#38114), any other is refused, the one that closes lowest
    let mut apexes = Vec::new();
    let mut lowest: Option<(f64, CornerRefusal)> = None;
    for (i, (w, pc)) in walls.iter().zip(&canon.curves).enumerate() {
        if !(w.arc && w.radius - w.shrink <= input.tol) {
            continue;
        }
        let share = w.radius / w.shrink;
        if runs_out(&walls, i, input)? {
            apexes.push((i, min2(share, 1.0)));
        } else if lowest.as_ref().is_none_or(|(least, _)| share < *least) {
            let refusal = CornerRefusal {
                reason: TaperCornerRefusal::WallCloses,
                corner: pc.evaluate_point(k, pc.natural_interval().mid())?,
                closes: WallClosing::below_far_end(share, ClosingPart::Arc),
            };
            lowest = Some((share, refusal));
        }
    }
    if let Some((_, refusal)) = lowest {
        return Ok(Err(refusal));
    }
    for (i, f) in apexes {
        walls.get_mut(i).ok_or_else(|| defect(WALL_INDEX))?.apex = Some(f);
    }
    Ok(Ok(walls))
}

/// (not in the fork, solidcraft#38114) Whether arc wall `i` of `walls`, whose radius the
/// draft uses up, is a round between its neighbours: under a half turn, joined to each
/// without a corner, and drafted along its axis, so that its wall is a cone. The neighbours
/// stay tangent to that cone all the way up, each offset by what the radius loses, so at the
/// apex both pass through its axis and cross there. From half a turn on they are parallel or
/// turn away from each other. A neighbour about the same axis is a piece of the same round,
/// which ends with it, so nothing is left to meet there.
fn runs_out(walls: &[Wall], i: usize, input: &WallsInput<'_>) -> Result<bool> {
    let count = walls.len();
    let w = at_ref(walls, i)?;
    if !(w.end_ang - w.start_ang < PI - EFF_ZERO_SQRT) || !on_cone(w, input.height * input.normal) {
        return Ok(false);
    }
    let before = at_ref(walls, (i + count - 1) % count)?;
    let after = at_ref(walls, (i + 1) % count)?;
    for (a, b) in [(before, w), (w, after)] {
        let turn = input
            .normal
            .ccw_angle_between(tangent_at(a, b.start)?, tangent_at(b, b.start)?)?;
        if !(turn.abs() <= EFF_ZERO_SQRT) {
            return Ok(false);
        }
    }
    let same_axis = |o: &Wall| o.arc && o.center.distance(w.center) <= input.tol;
    Ok(!same_axis(before) && !same_axis(after))
}

/// The unit normal of the profile's plane, on the side of `d`, the direction the height
/// runs along: `d` itself when every wall lies within `tol` of the plane through the
/// profile's first corner normal to `d` (an arc by its largest distance from it,
/// `|(c - p) . d| + r |(x . d, y . d)|`), else the plane the walls span (an arc's axis,
/// or the cross of the two lines' directions furthest from parallel). The two differ
/// where `CreateTaperExtrude` snapped the computed normal of a profile on a plane tilted
/// from XY (`|n.z| > 0.98`) to Z: the draft leans, each section in a plane parallel to
/// the profile's, moved along `d` (#2497; the fork takes `d` for the plane's normal, so
/// a leaning draft's seams leave their walls and it is refused).
fn profile_plane(walls: &[Wall], d: Vec3, tol: f64) -> Result<Vec3> {
    let first = at_ref(walls, 0)?.start;
    let off = |q: Point3| (q - first).dot(d).abs();
    let in_plane = walls.iter().all(|w| {
        if w.arc {
            off(w.center) + w.radius * det::hypot(w.x.dot(d), w.y.dot(d)) <= tol
        } else {
            off(w.start) <= tol && off(w.end) <= tol
        }
    });
    if in_plane {
        return Ok(d);
    }
    let m = if let Some(arc) = walls.iter().find(|w| w.arc) {
        arc.axis
    } else {
        let mut best = Vec3::ZERO;
        for (i, wa) in walls.iter().enumerate() {
            for wb in walls.iter().skip(i + 1) {
                let c = wa.dir.cross(wb.dir);
                if c.length_squared() > best.length_squared() {
                    best = c;
                }
            }
        }
        best.unitize()?
    };
    Ok(if m.dot(d) < 0.0 { -m } else { m })
}

/// A leaning draft's lines (the profile's plane `n` not normal to `d`): each line's
/// offset, `side offset d x dir`, becomes its part in the profile's plane,
/// `side offset (d . n) n x dir`, so the far end's section lies in a plane parallel to
/// the profile's, offset as an arc's is (`shrink = side offset (d . axis)`). A line's
/// offset lies in the plane already when it is normal to `d`.
fn lean_offsets(walls: &mut [Wall], n: Vec3, d: Vec3) {
    if n == d {
        return;
    }
    for w in walls.iter_mut().filter(|w| !w.arc) {
        w.offset -= w.offset.dot(n) * n;
    }
}

/// Tangent planes: where a corner opens a gap, an arc's end continues along its
/// tangent line, a wall of no length on the profile (a line's wall continues as
/// itself) (the `bTangent` step of `sm_CreateCurvatureKeepingWalls`).
fn with_tangent_planes(
    walls: &[Wall],
    n: Vec3,
    d: Vec3,
    offset: f64,
    side: f64,
) -> Result<Vec<Wall>> {
    let count = walls.len();
    let mut out = Vec::new();
    for i in 0..count {
        let a = at_ref(walls, (i + count - 1) % count)?;
        let b = at_ref(walls, i)?;
        let ta = if a.arc {
            a.axis.cross(b.start - a.center)
        } else {
            a.dir
        };
        let tb = if b.arc {
            b.axis.cross(b.start - b.center)
        } else {
            b.dir
        };
        let ta = ta.unitize()?;
        let tb = tb.unitize()?;
        let turn = n.ccw_angle_between(ta, tb)?;
        // the offset parts where the corner turns away from the side it goes to
        let gap = turn.abs() > EFF_ZERO_SQRT && side * turn < 0.0;
        if gap {
            for (arc, dir) in [(a.arc, ta), (b.arc, tb)] {
                if !arc {
                    continue;
                }
                // after the arc ending here (side 0), before the one starting here (side 1)
                out.push(Wall {
                    arc: false,
                    point: true,
                    start: b.start,
                    end: b.start,
                    dir,
                    offset: side * offset * d.cross(dir),
                    ..Wall::default()
                });
            }
        }
        out.push(b.clone());
    }
    Ok(out)
}

// ---- WR-571: walls that close partway up (the fork's tangency-labs/smlib@183ea65) ------

/// The unit tangent of `w`'s section at `q` (in the profile's plane), the way the
/// profile runs (`sm_DraftTangent`).
fn tangent_at(w: &Wall, q: Point3) -> Result<Vec3> {
    let t = if w.arc {
        w.axis.cross(q - w.center)
    } else {
        w.dir
    };
    t.unitize()
}

/// The seam where walls `a` and `b` cross, from `seam.p` (at the fraction `seam.f0` of
/// the height) to `seam.x` (at `seam.f1`), both on the crossing: the rational quadratic
/// through them with the walls' common tangents there, through their crossing halfway
/// up. A seam that is not that conic (checked on both walls) is refused
/// (`sm_DraftSharpSeam`).
fn sharp_seam(
    a: &Wall,
    b: &Wall,
    n: Vec3,
    h: Vec3,
    tol: f64,
    seam: &mut Seam,
    toward: Option<Vec3>,
) -> Result<core::result::Result<(), CornerRefusal>> {
    let height = h.dot(n);
    let p2 = seam.p - seam.f0 * h;
    let x2 = seam.x - seam.f1 * h;
    let f_mid = 0.5 * (seam.f0 + seam.f1);
    let refusal = |reason| {
        Ok(Err(CornerRefusal {
            reason,
            corner: p2,
            closes: None,
        }))
    };
    let Some(mut mid) = crossing(a, b, f_mid, n, p2, toward) else {
        return refusal(TaperCornerRefusal::Apart);
    };
    mid += f_mid * h;
    // the walls' normals at both ends
    let na = wall_normal(a, p2, h)?;
    let nb = wall_normal(b, p2, h)?;
    let na1 = wall_normal(a, x2, h)?;
    let nb1 = wall_normal(b, x2, h)?;
    let mut t0 = na.cross(nb);
    let mut t1 = na1.cross(nb1);
    if t1.dot(h) < 0.0 {
        t1 = -t1;
    }
    let p = seam.p;
    let chord = seam.x - p;
    let scale = chord.length();
    // (where the walls first touched partway up the seam starts level: it goes to its far end)
    if t0.dot(if toward.is_some() { chord } else { h }) < 0.0 {
        t0 = -t0;
    }
    let t0 = t0.unitize()?;
    let t1 = t1.unitize()?;
    let off_mid = (mid - p) - ((mid - p).dot(chord) / chord.dot(chord)) * chord;
    if off_mid.length() <= EFF_ZERO_SQRT * scale {
        // a straight seam (two planes)
        seam.s = 0.5 * (p + seam.x);
        seam.weight = 1.0;
    } else {
        // the shoulder where the end tangents cross, the weight from the halfway point; end
        // tangents that are parallel have none, and no conic through a middle off the chord
        let Ok((d0, d1)) = line_line_closest_point(p, t0, seam.x, t1) else {
            return refusal(TaperCornerRefusal::NotExact);
        };
        let s0 = p + d0 * t0;
        let s1 = seam.x + d1 * t1;
        if s0.distance(s1) > EFF_ZERO_SQRT * scale || !(d0 > 0.0) || !(d1 < 0.0) {
            return refusal(TaperCornerRefusal::NotExact);
        }
        seam.s = 0.5 * (s0 + s1);
        // M - P = b1 (S - P) + b2 (X - P)
        let e1 = seam.s - p;
        let e2 = seam.x - p;
        let m = mid - p;
        let a11 = e1.dot(e1);
        let a12 = e1.dot(e2);
        let a22 = e2.dot(e2);
        let r1 = m.dot(e1);
        let r2 = m.dot(e2);
        let det = a11 * a22 - a12 * a12;
        let b1 = (r1 * a22 - r2 * a12) / det;
        let b2 = (a11 * r2 - a12 * r1) / det;
        let b0 = 1.0 - b1 - b2;
        if !(det.abs() > 0.0) || !(b0 > 0.0) || !(b1 > 0.0) || !(b2 > 0.0) {
            return refusal(TaperCornerRefusal::NotExact);
        }
        seam.weight = b1 / (2.0 * (b0 * b2).sqrt());
    }
    // the seam must lie on both walls
    for k in 1..8 {
        let q = seam_point(seam, f64::from(k) / 8.0);
        let f = seam.f0 + (q - seam.p).dot(n) / height;
        let qp = q - f * h;
        if off_section(a, f, qp) > tol || off_section(b, f, qp) > tol {
            return refusal(TaperCornerRefusal::NotExact);
        }
    }
    Ok(Ok(()))
}

/// What a piece's seam follows (`sm_DraftPiece::eKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceKind {
    /// Where the two walls cross.
    Crossing,
    /// Their common ruling (a smooth joint).
    Ruling,
    /// The line where two walls facing each other meet, at one height.
    Ridge,
}

/// Two walls next to each other from one height to another, and the seam between them
/// there (`sm_DraftPiece`).
#[derive(Debug, Clone, Copy)]
struct Piece {
    /// The wall before.
    a: usize,
    /// The wall after.
    b: usize,
    kind: PieceKind,
    /// Its ends (`p`, `f0` and `x`, `f1`), then its curve.
    seam: Seam,
    /// Of no length: left out.
    none: bool,
    /// (not in the fork, solidcraft#38852) For walls that first touched partway up, side by
    /// side ([`Split::round`]): the way along them this seam goes from there.
    toward: Option<Vec3>,
}

/// Where the piece's seam is at fraction `f` of the height, in the profile's plane;
/// `None` when its walls do not cross there (`sm_DraftPieceAt`).
fn piece_at(walls: &[Wall], piece: &Piece, n: Vec3, h: Vec3, f: f64) -> Result<Option<Point3>> {
    let base = piece.seam.p - piece.seam.f0 * h;
    match piece.kind {
        PieceKind::Crossing => Ok(crossing(
            at_ref(walls, piece.a)?,
            at_ref(walls, piece.b)?,
            f,
            n,
            base,
            piece.toward,
        )),
        PieceKind::Ridge => Ok(Some(base)),
        PieceKind::Ruling => {
            let wb = at_ref(walls, piece.b)?;
            if !wb.arc {
                return Ok(Some(base + (f - piece.seam.f0) * wb.offset));
            }
            let Ok(r) = (base - wb.center).unitize() else {
                return Ok(None);
            };
            Ok(Some(base - (f - piece.seam.f0) * wb.shrink * r))
        }
    }
}

/// The state of the walls' sections followed up the height.
struct Sections<'a> {
    walls: &'a [Wall],
    pieces: Vec<Piece>,
    /// Each stretch's wall: a wall's section is one stretch until a corner splits it
    /// ([`walls_closing_at_apexes`]), each part a stretch of its own from there up.
    wall_of: Vec<usize>,
    /// A live stretch's open pieces: the one it starts from and the one it ends at.
    ins: Vec<usize>,
    outs: Vec<usize>,
    /// Each stretch of an arc: about where its angles start, and their extent.
    spans: Vec<(f64, f64)>,
    /// The walls that closed face to face over a part of their length
    /// ([`Sections::face_to_face`]): the ridge between them may take either end of what is left.
    parted: Vec<usize>,
    n: Vec3,
    h: Vec3,
}

impl Sections<'_> {
    /// Where piece `p` is at `f`, in the profile's plane.
    fn at(&self, p: usize, f: f64) -> Result<Option<Point3>> {
        piece_at(self.walls, at_ref(&self.pieces, p)?, self.n, self.h, f)
    }

    /// Piece `p` ends at `f`, at the point `q` of the profile's plane.
    fn end(&mut self, p: usize, f: f64, q: Point3) -> Result<()> {
        let h = self.h;
        let piece = self.pieces.get_mut(p).ok_or_else(|| defect(PIECE_INDEX))?;
        piece.seam.x = q + f * h;
        piece.seam.f1 = f;
        Ok(())
    }

    /// The wall of stretch `w`.
    fn wall(&self, w: usize) -> Result<&Wall> {
        at_ref(self.walls, at(&self.wall_of, w)?)
    }

    /// The length of live stretch `w`'s section at `f` (an arc's as an angle): its
    /// parameter where it crosses the wall after less where it crosses the wall before. An
    /// arc's start angle `start` is followed from the call before, its length from `hint`.
    /// `None` when a crossing is missing.
    fn length(&self, w: usize, f: f64, start: &mut f64, hint: f64) -> Result<Option<f64>> {
        let wall = self.wall(w)?;
        let (Some(xa), Some(xb)) = (
            self.at(at(&self.ins, w)?, f)?,
            self.at(at(&self.outs, w)?, f)?,
        ) else {
            return Ok(None);
        };
        if !wall.arc {
            *start = (xa - wall.start - f * wall.offset).dot(wall.dir);
            return Ok(Some(
                (xb - wall.start - f * wall.offset).dot(wall.dir) - *start,
            ));
        }
        *start = angle(wall, xa, *start);
        Ok(Some(angle(wall, xb, *start + hint) - *start))
    }

    /// Whether the whole section has closed at the point `q` of the profile's plane by
    /// height `f` (#17265), so that every live wall's seams may end at one apex `q + f h`
    /// within the B-rep's tolerance `tol` (the kernel's coincidence: points within it of one
    /// vertex are that vertex): a pyramid's apex, or a ridge's far end.
    ///
    /// Every live wall moves into the material at its own speed per unit of `f`, `s_w`: a
    /// line's `|offset|`, an arc's `|shrink|`. Let `s` be the least and `H = |h|`. If every
    /// live wall's two crossings at `f` lie within `reach = tol s / (s + H)` of `q`, the
    /// section there lies within `reach` of `q` (a line's section runs between its crossings;
    /// an arc's is the short arc between them, checked below), so each of its points is
    /// within `reach` of the nearest wall, which reaches it by `f + reach / s`: the section is
    /// gone by then. Every point of the true walls' meeting above `f` is then within
    /// `reach + (reach / s) H = tol` of the apex, by the triangle inequality. A wall that does
    /// not move (`s` not above 0) is not closed.
    ///
    /// An arc's section is followed up from `f_from` in [`SECTION_STEPS`] steps, as the
    /// closing search follows it, so that its angle stays continuous; the short arc over a
    /// chord of at most `2 reach` is at most a half circle on it, `PI reach` long, and the
    /// long one at least `2 PI r - PI reach`, more than `PI reach` while the radius `r` there
    /// is over `reach` (an arc of radius at most `reach` lies within `2 reach` of `q` either
    /// way, and one whose radius falls to `tol` closes at its own apex, [`runs_out`], or is
    /// refused by `read_walls`). A crossing that is
    /// missing, or a value that is NaN, is not closed.
    ///
    /// Crossings all within `tol` of `q` but not all within `reach` are within the
    /// tolerance of one vertex without the closure being bounded: neither one apex nor
    /// separate vertices (a ridge shorter than the tolerance) is right, so that is
    /// [`Closure::Ambiguous`], which the caller refuses. With no live wall left, nothing has
    /// closed here ([`Closure::Open`]).
    fn closed_at(
        &self,
        live: &[bool],
        f_from: f64,
        f: f64,
        q: Point3,
        tol: f64,
    ) -> Result<Closure> {
        let mut s = f64::INFINITY;
        for (w, &alive) in live.iter().enumerate() {
            if !alive {
                continue;
            }
            let wall = self.wall(w)?;
            let speed = if wall.arc {
                wall.shrink.abs()
            } else {
                wall.offset.length()
            };
            s = min2(s, speed);
        }
        let height = self.h.length();
        if !(s > 0.0 && s.is_finite() && height.is_finite()) {
            return Ok(Closure::Open);
        }
        let reach = tol * s / (s + height);
        let mut within_reach = true;
        for (w, &alive) in live.iter().enumerate() {
            if !alive {
                continue;
            }
            for p in [at(&self.ins, w)?, at(&self.outs, w)?] {
                let Some(x) = self.at(p, f)? else {
                    return Ok(Closure::Open);
                };
                let d = x.distance(q);
                if !(d <= tol) {
                    return Ok(Closure::Open);
                }
                if !(d <= reach) {
                    within_reach = false;
                }
            }
            let wall = self.wall(w)?;
            if !wall.arc {
                continue;
            }
            let radius = wall.radius - f * wall.shrink;
            if radius <= reach {
                continue;
            }
            let (mut start, hint) = at(&self.spans, w)?;
            let Some(mut len) = self.length(w, f_from, &mut start, hint)? else {
                return Ok(Closure::Open);
            };
            for k in 1..=SECTION_STEPS {
                let fk = f_from + (f - f_from) * f64::from(k) / f64::from(SECTION_STEPS);
                let Some(l) = self.length(w, fk, &mut start, len)? else {
                    return Ok(Closure::Open);
                };
                len = l;
            }
            let arc = radius * len.abs();
            if !(arc <= PI * tol) {
                return Ok(Closure::Open);
            }
            if !(arc <= PI * reach) {
                within_reach = false;
            }
        }
        Ok(if within_reach {
            Closure::Closed
        } else {
            Closure::Ambiguous
        })
    }

    /// Every live wall closes at `q` at height `f`: its pieces end there (#17265).
    fn close_all_at(&mut self, live: &mut [bool], f: f64, q: Point3) -> Result<()> {
        for (w, alive) in live.iter_mut().enumerate() {
            if !*alive {
                continue;
            }
            self.end(at(&self.ins, w)?, f, q)?;
            self.end(at(&self.outs, w)?, f, q)?;
            *alive = false;
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#33619) The section split at `split` ([`split_event`]):
    /// the corner's piece ends at the point; the stretch it reaches is cut there in two, its
    /// first part going on from the point to the corner's wall after, and a new stretch of
    /// the same wall, its second part, coming from the corner's wall before; the loop falls
    /// into the two loops those close.
    fn split(
        &mut self,
        live: &mut Vec<bool>,
        prev: &mut Vec<usize>,
        next: &mut Vec<usize>,
        split: &Split,
        n: Vec3,
    ) -> Result<()> {
        let Split {
            f,
            corner: wb,
            hit: s,
            point,
            round,
            meets,
        } = *split;
        if meets {
            return self.join_corners(prev, next, [wb, s], f, point, n);
        }
        let (wa, wb) = if round.is_some() {
            // the round is cut there in two: its first part is the corner's wall before, its
            // second, a stretch of its own, the wall after
            (wb, self.cut_round(live, prev, next, wb, point)?)
        } else {
            self.end(at(&self.ins, wb)?, f, point)?;
            (at(prev, wb)?, wb)
        };
        let seam = Seam {
            p: point + f * self.h,
            f0: f,
            ..Seam::default()
        };
        let wall = at(&self.wall_of, s)?;
        // the second part: a stretch of its own, from the corner's wall before
        let s2 = self.wall_of.len();
        self.wall_of.push(wall);
        self.ins.push(0);
        self.outs.push(at(&self.outs, s)?);
        let (from, len) = at(&self.spans, s)?;
        let cut = if at_ref(self.walls, wall)?.arc {
            angle(at_ref(self.walls, wall)?, point, from + 0.5 * len)
        } else {
            0.0
        };
        self.spans.push((cut, from + len - cut));
        if let Some(span) = self.spans.get_mut(s) {
            *span = (from, cut - from);
        }
        live.push(true);
        prev.push(wa);
        next.push(at(next, s)?);
        let (kind, toward) = self.kind(wa, s, point, n)?;
        self.pieces.push(Piece {
            a: at(&self.wall_of, wa)?,
            b: wall,
            kind,
            seam,
            none: false,
            toward: round.map(|t| -t).or(toward),
        });
        let q1 = self.pieces.len() - 1;
        // the first part, on to the corner's wall after
        let (kind, toward) = self.kind(s, wb, point, n)?;
        self.pieces.push(Piece {
            a: wall,
            b: at(&self.wall_of, wb)?,
            kind,
            seam,
            none: false,
            toward: round.or(toward),
        });
        let q2 = self.pieces.len() - 1;
        let set = |v: &mut Vec<usize>, i: usize, x: usize| -> Result<()> {
            *v.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = x;
            Ok(())
        };
        set(&mut self.outs, wa, q1)?;
        set(&mut self.ins, s2, q1)?;
        set(&mut self.outs, s, q2)?;
        set(&mut self.ins, wb, q2)?;
        let after = at(next, s)?;
        set(next, s, wb)?;
        set(prev, wb, s)?;
        set(next, wa, s2)?;
        set(prev, after, s2)?;
        Ok(())
    }

    /// (not in the fork, solidcraft#41027) The section where two of its lines have come `facing`
    /// each other, with nothing between them that closes there: a web between two slots that
    /// overlap. It closes along what the two share, a ridge, and falls into two loops, one past
    /// either end of it. A line that ends there goes on into a round, which touches the other line
    /// there and crosses it from there up, or turns away at a reflex corner. A round touches but
    /// for rounding, and the split is taken where every one has. The fraction of the height it is
    /// taken at; `None`, nothing changed, where a line ends in any other way.
    #[allow(clippy::too_many_arguments)] // the walk's state
    fn face_to_face(
        &mut self,
        live: &mut Vec<bool>,
        prev: &mut Vec<usize>,
        next: &mut Vec<usize>,
        facing: &Facing,
        moves: f64,
        tol: f64,
    ) -> Result<Option<f64>> {
        let n = self.n;
        let [a, b] = facing.lines;
        let [[a_low, b_low], [a_high, b_high]] = facing.ends;
        let (pa, na, pb, nb) = (at(prev, a)?, at(next, a)?, at(prev, b)?, at(next, b)?);
        let mut f = facing.f;
        let mut touching = Vec::new();
        // (`joint`: the stretch that starts where the line ends)
        for (ends, q, joint, on, line) in [
            (a_low, facing.low, a, pa, b),
            (b_low, facing.low, nb, nb, a),
            (a_high, facing.high, na, na, b),
            (b_high, facing.high, b, pb, a),
        ] {
            if !ends {
                continue;
            }
            if at_ref(&self.pieces, at(&self.ins, joint)?)?.kind != PieceKind::Ruling {
                if !reflex(self, prev, moves, joint, q)? {
                    return Ok(None);
                }
                continue;
            }
            if !self.grows(on)? {
                return Ok(None);
            }
            touching.push([on, line]);
        }
        // (two rounds that end one stretch each at one point touch each other too)
        for (both, x, y) in [(a_low && b_low, pa, nb), (a_high && b_high, na, pb)] {
            if both && self.grows(x)? && self.grows(y)? {
                touching.push([x, y]);
            }
        }
        for [round, other] in touching {
            let (round, other) = (self.wall(round)?, self.wall(other)?);
            let left = |f: f64| round_contact(round, other, moves, f, n).map(|(gap, _)| gap);
            let (Some(apart), Some(ahead)) = (left(facing.f), left(1.0)) else {
                return Ok(None);
            };
            if apart > 0.0 {
                let touch = facing.f + (1.0 - facing.f) * (apart / (apart - ahead));
                if !(ahead <= 0.0 && (touch - facing.f) * self.h.length() <= tol) {
                    return Ok(None);
                }
                f = max2(f, touch);
            }
        }
        if (a_low && b_low && pa == nb) || (a_high && b_high && pb == na) {
            return Ok(None);
        }
        for (ends, piece, q) in [
            (a_low, at(&self.ins, a)?, facing.low),
            (b_low, at(&self.outs, b)?, facing.low),
            (a_high, at(&self.outs, a)?, facing.high),
            (b_high, at(&self.ins, b)?, facing.high),
        ] {
            if ends {
                self.end(piece, f, q)?;
            }
        }
        // what is left of either line: the stretch itself before the ridge, and past it a new one,
        // or the stretch itself where nothing is left before
        let mut past = [a, b];
        for (slot, (closed_before, closed_past)) in
            past.iter_mut().zip([(a_low, a_high), (b_high, b_low)])
        {
            let w = *slot;
            if closed_before && closed_past {
                *live.get_mut(w).ok_or_else(|| defect(WALL_INDEX))? = false;
            } else if !closed_before && !closed_past {
                let (part, after) = (self.wall_of.len(), at(next, w)?);
                self.wall_of.push(at(&self.wall_of, w)?);
                self.ins.push(0);
                self.outs.push(at(&self.outs, w)?);
                self.spans.push(at(&self.spans, w)?);
                live.push(true);
                prev.push(w);
                next.push(after);
                *prev.get_mut(after).ok_or_else(|| defect(WALL_INDEX))? = part;
                *slot = part;
            }
        }
        let [a_past, b_past] = past;
        for w in [a, b] {
            self.parted.push(at(&self.wall_of, w)?);
        }
        self.pieces.push(Piece {
            a: at(&self.wall_of, a)?,
            b: at(&self.wall_of, b)?,
            kind: PieceKind::Ridge,
            seam: Seam {
                p: facing.high + f * self.h,
                f0: f,
                ..Seam::default()
            },
            none: false,
            toward: None,
        });
        self.end(self.pieces.len() - 1, f, facing.low)?;
        let low = (if a_low { pa } else { a }, if b_low { nb } else { b_past });
        let high = (
            if b_high { pb } else { b },
            if a_high { na } else { a_past },
        );
        for ((x, y), q) in [(low, facing.low), (high, facing.high)] {
            let (kind, toward) = self.kind(x, y, q, n)?;
            self.pieces.push(Piece {
                a: at(&self.wall_of, x)?,
                b: at(&self.wall_of, y)?,
                kind,
                seam: Seam {
                    p: q + f * self.h,
                    f0: f,
                    ..Seam::default()
                },
                none: false,
                toward,
            });
            let piece = self.pieces.len() - 1;
            for (list, i, to) in [
                (&mut *next, x, y),
                (&mut *prev, y, x),
                (&mut self.outs, x, piece),
                (&mut self.ins, y, piece),
            ] {
                *list.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = to;
            }
        }
        Ok(Some(f))
    }

    /// How stretch `y` goes on from stretch `x` at the point `q` of both: a corner or smoothly, and
    /// [`Piece::toward`]: two walls side by side there, one of them an arc, touch and from there up
    /// cross on both sides of `q`, and the corner is the one along `y`.
    fn kind(&self, x: usize, y: usize, q: Point3, n: Vec3) -> Result<(PieceKind, Option<Vec3>)> {
        let (a, b) = (self.wall(x)?, self.wall(y)?);
        let (ta, tb) = (tangent_at(a, q)?, tangent_at(b, q)?);
        let turn = n.ccw_angle_between(ta, tb)?;
        if !(turn.abs() > EFF_ZERO_SQRT) {
            return Ok((PieceKind::Ruling, None));
        }
        let touch = (a.arc || b.arc) && PI - turn.abs() <= EFF_ZERO_SQRT;
        Ok((PieceKind::Crossing, touch.then_some(tb)))
    }

    /// (not in the fork, solidcraft#38852) The corners stretches `c` and `d` start from meet at
    /// `point` at `f` (the lips of a slot that is narrower at its mouth): the walls before each go
    /// on into the other's, and the loop falls into the two loops those close.
    fn join_corners(
        &mut self,
        prev: &mut [usize],
        next: &mut [usize],
        [c, d]: [usize; 2],
        f: f64,
        point: Point3,
        n: Vec3,
    ) -> Result<()> {
        let (before_c, before_d) = (at(prev, c)?, at(prev, d)?);
        for w in [c, d] {
            self.end(at(&self.ins, w)?, f, point)?;
        }
        for (a, b) in [(before_c, d), (before_d, c)] {
            let (kind, toward) = self.kind(a, b, point, n)?;
            self.pieces.push(Piece {
                a: at(&self.wall_of, a)?,
                b: at(&self.wall_of, b)?,
                kind,
                seam: Seam {
                    p: point + f * self.h,
                    f0: f,
                    ..Seam::default()
                },
                none: false,
                toward,
            });
            let q = self.pieces.len() - 1;
            for (list, i, x) in [
                (&mut *next, a, b),
                (&mut *prev, b, a),
                (self.outs.as_mut_slice(), a, q),
                (self.ins.as_mut_slice(), b, q),
            ] {
                *list.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = x;
            }
        }
        Ok(())
    }

    /// (not in the fork, solidcraft#38852) A point where the far end's section runs through
    /// itself: where two of its stretches that are not beside each other cross, over `tol` from
    /// the ends of both. `None` for a section that is the outline of a cap.
    fn crosses_itself(&self, live: &[bool], prev: &[usize], tol: f64) -> Result<Option<Point3>> {
        let mut spans = Vec::new();
        for (w, &alive) in live.iter().enumerate() {
            if !alive {
                continue;
            }
            let (mut start, hint) = at(&self.spans, w)?;
            let Some(len) = self.length(w, 1.0, &mut start, hint)? else {
                continue;
            };
            spans.push((w, start, len));
        }
        let holds = |&(w, start, len): &(usize, f64, f64), q: Point3| -> Result<bool> {
            let (t, margin) = self.place(w, 1.0, q, start + 0.5 * len, tol)?;
            Ok(t > start + margin && t < start + len - margin)
        };
        for (i, a) in spans.iter().enumerate() {
            for b in spans.iter().skip(i + 1) {
                if at(prev, a.0)? == b.0 || at(prev, b.0)? == a.0 {
                    continue;
                }
                for q in crossings(self.wall(a.0)?, self.wall(b.0)?, 1.0, self.n) {
                    if holds(a, q)? && holds(b, q)? {
                        return Ok(Some(q));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Where `q`, a point of stretch `w`'s section at `f`, is along it (an arc's angle, near
    /// `near`), and the length `tol` there.
    fn place(&self, w: usize, f: f64, q: Point3, near: f64, tol: f64) -> Result<(f64, f64)> {
        let wall = self.wall(w)?;
        Ok(if wall.arc {
            let radius = wall.radius - f * wall.shrink;
            (angle(wall, q, near), tol / radius)
        } else {
            ((q - wall.start - f * wall.offset).dot(wall.dir), tol)
        })
    }

    /// (not in the fork, solidcraft#38852) Stretch `c`, a round, cut in two at `point`: it keeps
    /// the part before, and the new stretch returned, of the same wall, has the part after. The
    /// piece between the two is the caller's to make ([`Self::split`]).
    fn cut_round(
        &mut self,
        live: &mut Vec<bool>,
        prev: &mut Vec<usize>,
        next: &mut Vec<usize>,
        c: usize,
        point: Point3,
    ) -> Result<usize> {
        let (from, len) = at(&self.spans, c)?;
        let cut = angle(self.wall(c)?, point, from + 0.5 * len);
        let after = at(next, c)?;
        let c2 = self.wall_of.len();
        self.wall_of.push(at(&self.wall_of, c)?);
        self.ins.push(0);
        self.outs.push(at(&self.outs, c)?);
        self.spans.push((cut, from + len - cut));
        live.push(true);
        prev.push(c);
        next.push(after);
        *self.spans.get_mut(c).ok_or_else(|| defect(WALL_INDEX))? = (from, cut - from);
        *next.get_mut(c).ok_or_else(|| defect(WALL_INDEX))? = c2;
        *prev.get_mut(after).ok_or_else(|| defect(WALL_INDEX))? = c2;
        Ok(c2)
    }

    /// (not in the fork, solidcraft#39691) Where on stretch `s` the point `point` of its line or
    /// circle at `f` lies: `None` past its ends, and at one that is no smooth joint.
    #[allow(clippy::too_many_arguments)] // the walk's state, read only
    fn touched(
        &self,
        live: &[bool],
        prev: &[usize],
        next: &[usize],
        s: usize,
        f: f64,
        point: Point3,
        tol: f64,
    ) -> Result<Option<Touched>> {
        if self.within(s, f, point, tol)? {
            return Ok(Some(Touched::Inside));
        }
        for j in [s, at(next, s)?] {
            let p = at(&self.ins, j)?;
            if at_ref(&self.pieces, p)?.kind != PieceKind::Ruling
                || !at(live, j)?
                || !at(live, at(prev, j)?)?
            {
                continue;
            }
            if self
                .at(p, f)?
                .is_some_and(|q| q.distance(point) <= 2.0 * tol)
            {
                return Ok(Some(Touched::Joint(j)));
            }
        }
        Ok(None)
    }

    /// Whether stretch `w` is a round that grows as the walls move in.
    fn grows(&self, w: usize) -> Result<bool> {
        let wall = self.wall(w)?;
        Ok(wall.arc && wall.shrink < 0.0)
    }

    /// (not in the fork, solidcraft#39691) Twice the area the loop of stretch `w` goes about at
    /// `f`, counterclockwise about the profile's normal, and a point of it; `None` where a
    /// crossing is missing.
    fn loop_area(
        &self,
        live: &[bool],
        next: &[usize],
        w: usize,
        f: f64,
    ) -> Result<Option<(f64, Point3)>> {
        let Some(from) = self.at(at(&self.ins, w)?, f)? else {
            return Ok(None);
        };
        let mut area = 0.0;
        for (s, &member) in loop_of(live, next, w)?.iter().enumerate() {
            if !member {
                continue;
            }
            let (mut start, hint) = at(&self.spans, s)?;
            let (Some(a), Some(b), Some(len)) = (
                self.at(at(&self.ins, s)?, f)?,
                self.at(at(&self.outs, s)?, f)?,
                self.length(s, f, &mut start, hint)?,
            ) else {
                return Ok(None);
            };
            let wall = self.wall(s)?;
            area += if wall.arc {
                let radius = wall.radius - f * wall.shrink;
                (wall.center - from).cross(b - a).dot(self.n)
                    + radius * radius * len * wall.axis.dot(self.n)
            } else {
                (a - from).cross(b - from).dot(self.n)
            };
        }
        Ok(Some((area, from)))
    }

    /// (not in the fork, solidcraft#39691) A point of a loop of the far end's section that has
    /// turned inside out: where a touch went unseen the section runs on through itself, and once
    /// all of it has it crosses itself no more ([`Self::crosses_itself`]). `inward` is whether the
    /// walls lean in: then every loop goes about its area the way the profile does, of area
    /// `profile`. As they lean out one does, and the others are hollows, which go the other way.
    fn inside_out(
        &self,
        live: &[bool],
        next: &[usize],
        profile: f64,
        inward: bool,
    ) -> Result<Option<Point3>> {
        let mut seen = vec![false; live.len()];
        let mut outer = false;
        for (w, &alive) in live.iter().enumerate() {
            if !alive || at(&seen, w)? {
                continue;
            }
            for (known, member) in seen.iter_mut().zip(loop_of(live, next, w)?) {
                *known |= member;
            }
            let Some((area, q)) = self.loop_area(live, next, w, 1.0)? else {
                continue;
            };
            let same = area * profile > 0.0;
            if (inward && !same) || (!inward && same && outer) {
                return Ok(Some(q));
            }
            outer |= same;
        }
        Ok(None)
    }

    /// Whether `point`, on stretch `s`'s section at `f`, lies between its crossings with the
    /// stretches beside it, over `tol` from either.
    fn within(&self, s: usize, f: f64, point: Point3, tol: f64) -> Result<bool> {
        let (mut start, hint) = at(&self.spans, s)?;
        let Some(len) = self.length(s, f, &mut start, hint)? else {
            return Ok(false);
        };
        let (t, margin) = self.place(s, f, point, start + 0.5 * len, tol)?;
        Ok(t > start + margin && t < start + len - margin)
    }

    /// A refusal of `reason` at piece `p`'s low end, in the profile's plane.
    fn refuse(&self, reason: TaperCornerRefusal, p: usize) -> Result<Walls> {
        let seam = at_ref(&self.pieces, p)?.seam;
        Ok(refuse(reason, seam.p - seam.f0 * self.h))
    }

    /// Refuses a wall as [`TaperCornerRefusal::WallCloses`] at piece `p`'s low end, `part` of
    /// the profile closing at `f`.
    fn refuse_closing(&self, p: usize, f: f64, part: ClosingPart) -> Result<Walls> {
        let seam = at_ref(&self.pieces, p)?.seam;
        Ok(refuse_closing_at(seam.p - seam.f0 * self.h, f, part))
    }

    /// Refuses live wall `w` as [`TaperCornerRefusal::Apart`] at the corner of the piece it
    /// starts or ends at whose walls do not cross at `f`: where the continued curves part,
    /// as at a tip drafted outward, which may be its end. Two lines face to face that have come
    /// together by `f`, within `tol`, do not cross for another reason: the strip between them has
    /// closed, as where a reflex corner reaches the other side at the height the strip's end wall
    /// closes at, and rounding takes it first (SolidCraft change, solidcraft#36572).
    fn refuse_apart(&self, w: usize, f: f64, tol: f64) -> Result<Walls> {
        let p = at(&self.ins, w)?;
        let p = if self.at(p, f)?.is_some() {
            at(&self.outs, w)?
        } else {
            p
        };
        let piece = at_ref(&self.pieces, p)?;
        let (a, b) = (at_ref(self.walls, piece.a)?, at_ref(self.walls, piece.b)?);
        if !a.arc && !b.arc && a.dir.dot(b.dir) < -1.0 + EFF_ZERO_SQRT {
            let met = (b.start - a.start).dot(a.offset) / (a.offset - b.offset).dot(a.offset);
            if met > 0.0 && met <= f + tol / self.h.length() {
                return self.refuse_closing(p, met, ClosingPart::Strip);
            }
        }
        self.refuse(TaperCornerRefusal::Apart, p)
    }
}

/// Whether the whole section has closed at one point ([`Sections::closed_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closure {
    /// Every live wall's section is within the closure bound of the point.
    Closed,
    /// Within the tolerance of it, but not within the bound: refused.
    Ambiguous,
    /// Not closed there.
    Open,
}

/// Steps in which each live wall's section is followed up the height.
const SECTION_STEPS: u32 = 64;

/// Halvings to a wall's closing height.
const CLOSING_HALVINGS: u32 = 100;

/// Where a wall's seam pcurves go: the profile's plane normal, the height, and the
/// wall surface's `u` range, `v` origin and `v` scale.
struct PcurveFrame {
    n: Vec3,
    h: Vec3,
    u: [f64; 2],
    v0: f64,
    v_scale: f64,
}

/// A wall face's loop: its edges' curves (`None` for a cone's apex, a side of the surface
/// that is one point), pcurves and orientations, and each edge's seam (for a refusal's
/// corner).
#[derive(Default)]
struct EdgeLoop {
    curves: Vec<Option<BSplineCurve>>,
    pcurves: Vec<BSplineCurve>,
    orientations: Vec<OrientType>,
    of: Vec<Seam>,
}

impl EdgeLoop {
    fn push(&mut self, curve: BSplineCurve, pcurve: BSplineCurve, orient: OrientType, of: Seam) {
        self.curves.push(Some(curve));
        self.pcurves.push(pcurve);
        self.orientations.push(orient);
        self.of.push(of);
    }

    /// The sides of a round that runs out ([`runs_out`]), `end` and `start` its seams from the
    /// profile to its cone's apex: rulings of the cone at the ends of its `v` range, straight
    /// in the surface's parameters, and the apex between them (`u1`, all of `v`).
    fn apex_sides(
        &mut self,
        [start, end]: [&Seam; 2],
        [u0, u1]: [f64; 2],
        [v0, v1]: [f64; 2],
    ) -> Result<()> {
        let up = iso_pcurve(u0, v1, u1, v1, 0.0, 1.0)?;
        self.push(seam_curve(end)?, up, OrientType::Same, *end);
        self.curves.push(None);
        self.pcurves.push(iso_pcurve(u1, v0, u1, v1, 0.0, 1.0)?);
        self.orientations.push(OrientType::Opposite);
        self.of.push(*end);
        let down = iso_pcurve(u0, v0, u1, v0, 0.0, 1.0)?;
        self.push(seam_curve(start)?, down, OrientType::Opposite, *start);
        Ok(())
    }

    /// A seam's curve and pcurve on wall `w`; `Some(corner)` when the pcurve cannot be
    /// made (refused at the seam's low end, in the profile's plane).
    fn seam(
        &mut self,
        w: &Wall,
        seam: &Seam,
        frame: &PcurveFrame,
        orient: OrientType,
    ) -> Result<Option<Point3>> {
        let curve = seam_curve(seam)?;
        let pcurve = match seam_pcurve(
            w,
            seam,
            frame.n,
            frame.h,
            frame.u,
            w.lo,
            frame.v0,
            frame.v_scale,
            true,
        ) {
            Ok(pc) => pc,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(Some(seam.p - seam.f0 * frame.h)),
        };
        self.push(curve, pcurve, orient, *seam);
        Ok(None)
    }
}

/// The stretches of the loop of the section that holds live stretch `w`, as a mask over the
/// stretches: those reached from `w` by `next` (not in the fork, solidcraft#33619: a section
/// split by [`split_event`] is two loops, each closing on its own).
fn loop_of(live: &[bool], next: &[usize], w: usize) -> Result<Vec<bool>> {
    let mut mask = vec![false; live.len()];
    if !at(live, w)? {
        return Ok(mask);
    }
    let mut at_w = w;
    for _ in 0..live.len() {
        *mask.get_mut(at_w).ok_or_else(|| defect(WALL_INDEX))? = true;
        at_w = at(next, at_w)?;
        if at_w == w {
            return Ok(mask);
        }
    }
    Err(defect(LOOP_OPEN))
}

/// How many stretches the loop holding live stretch `w` has ([`loop_of`]).
fn loop_count(live: &[bool], next: &[usize], w: usize) -> Result<usize> {
    Ok(loop_of(live, next, w)?.iter().filter(|&&x| x).count())
}

/// Every stretch of the loop holding `w` closed ([`loop_of`]).
fn close_loop(live: &mut [bool], next: &[usize], w: usize) -> Result<()> {
    let mask = loop_of(live, next, w)?;
    for (alive, &member) in live.iter_mut().zip(&mask) {
        if member {
            *alive = false;
        }
    }
    Ok(())
}

/// Why a loop of the section's stretches does not close on itself.
const LOOP_OPEN: &str = "following the section's stretches from one, each to the next, does \
     not come back to it, though each event links the stretches it changes into loops";

/// The side of the profile its walls move to as the height grows, looking along `n`: `1` the
/// left of its direction of travel, `-1` the right, `0` where no wall moves. All walls move to
/// one side.
fn moving_side(walls: &[Wall], n: Vec3) -> f64 {
    for w in walls {
        let moved = if w.arc {
            w.shrink * w.axis.dot(n)
        } else {
            w.offset.dot(n.cross(w.dir))
        };
        if moved != 0.0 {
            return if moved > 0.0 { 1.0 } else { -1.0 };
        }
    }
    0.0
}

/// An edge of a split wall's face ([`walls_closing_at_apexes`]): its `j`th end or start
/// seam, or the far edge of a stretch, from its end's point there back to its start's (its
/// pieces in and out).
#[derive(Debug, Clone, Copy)]
enum WallStep {
    End(usize),
    Start(usize),
    Top(usize, usize),
}

/// A split of the section ([`split_event`]): at the fraction `f` of the height, the corner
/// where stretch `corner` starts (its piece in) reaches stretch `hit` at `point`, in the
/// profile's plane. With `round`, it is the round `corner` itself that touches `hit` there, side
/// by side, `round` its unit direction of travel at the point (solidcraft#38852).
#[derive(Debug, Clone, Copy)]
struct Split {
    f: f64,
    corner: usize,
    hit: usize,
    point: Point3,
    round: Option<Vec3>,
    /// The corner meets the corner stretch `hit` starts from instead, both at `point`.
    meets: bool,
}

/// Two lines of one loop face to face ([`facing_event`]).
#[derive(Debug, Clone, Copy)]
struct Facing {
    /// The fraction of the height.
    f: f64,
    /// The two stretches; the second runs against the first.
    lines: [usize; 2],
    /// The start of what they share there, along the first, in the profile's plane.
    low: Point3,
    /// Its end.
    high: Point3,
    /// At `low` and at `high`: whether the first line ends there, and whether the second does.
    ends: [[bool; 2]; 2],
}

/// Where on a stretch another touches it ([`Sections::touched`]).
#[derive(Debug, Clone, Copy)]
enum Touched {
    /// Between its ends.
    Inside,
    /// At the smooth joint this stretch starts from: its own start, or the next one's.
    Joint(usize),
}

/// Whether stretch `s` is beside neither stretch of the joint that stretch `j` starts from, and
/// is neither of them.
fn apart(prev: &[usize], j: usize, s: usize) -> Result<bool> {
    let before = at(prev, j)?;
    Ok(s != j && s != before && at(prev, s)? != j && at(prev, before)? != s)
}

/// The signed distance of `q` from wall `w`'s section at `f`: a line's along the normal `n x d`
/// of its direction `d` in the profile's plane, an arc's outward.
fn across(w: &Wall, f: f64, q: Point3, n: Vec3) -> f64 {
    let (p, d, r) = section(w, f);
    if w.arc {
        return q.distance(p) - r;
    }
    (q - p).dot(n.cross(d))
}

/// (not in the fork, solidcraft#38852) Where the round `c`, growing toward the side the walls
/// move to, and the wall `s` across the section from it first touch, both moving in: the
/// distance left between them at a height fraction, and the point they touch at there. The
/// round's centre stays, a line's distance from it and an arc's radius change by the height, so
/// the distance left is affine in it, and below 0 once they have touched, also where a line has
/// come past the centre. `None` for an arc about the round's own centre.
fn round_contact(c: &Wall, s: &Wall, moves: f64, f: f64, n: Vec3) -> Option<(f64, Point3)> {
    let (center, _, r) = section(c, f);
    let (p, d, rs) = section(s, f);
    if !s.arc {
        let m = moves * n.cross(d);
        return Some(((center - p).dot(m) - r, center - r * m));
    }
    let between = center.distance(p);
    if !(between > EFF_ZERO) {
        return None;
    }
    let u = (p - center) / between;
    Some(if s.shrink < 0.0 {
        // the two grow toward each other
        (between - r - rs, center + r * u)
    } else {
        // the round lies in the other's circle, which closes in on it
        (rs - between - r, center - r * u)
    })
}

/// (not in the fork, solidcraft#38852) The lowest fraction of the height in `[from, below)` at
/// which a round that grows as the walls move in touches a stretch of its loop across the
/// section, between the ends of both or at a smooth joint there ([`round_contact`]).
#[allow(clippy::too_many_arguments)] // the walk's state, read only
fn round_event(
    sections: &Sections<'_>,
    live: &[bool],
    prev: &[usize],
    next: &[usize],
    moves: f64,
    from: f64,
    below: f64,
    tol: f64,
) -> Result<Option<Split>> {
    let n = sections.n;
    let mut best: Option<Split> = None;
    for c in 0..sections.wall_of.len() {
        if !at(live, c)? {
            continue;
        }
        let round = sections.wall(c)?;
        if !(round.arc && round.shrink < 0.0) {
            continue;
        }
        let in_loop = loop_of(live, next, c)?;
        for (s, &member) in in_loop.iter().enumerate() {
            if !member
                || s == c
                || s == at(prev, c)?
                || s == at(next, c)?
                || at(&sections.wall_of, s)? == at(&sections.wall_of, c)?
            {
                continue;
            }
            let wall = sections.wall(s)?;
            if wall.point {
                continue;
            }
            let Some((g0, _)) = round_contact(round, wall, moves, from, n) else {
                continue;
            };
            // a line with the round's centre behind it faces away from the round
            if !wall.arc && !(g0 + section(round, from).2 > 0.0) {
                continue;
            }
            if g0 < -tol || (g0 <= tol && !(from > 0.0)) {
                // past it already, beyond the ends of one of them, or touching in the profile
                continue;
            }
            let f = if g0 <= 0.0 {
                // touching at the height of the event just taken
                from
            } else {
                // (also a hair above that event, as where two like rounds touch one wall: at its
                // height they are apart, and have no corner yet)
                let Some((g1, _)) = round_contact(round, wall, moves, below, n) else {
                    continue;
                };
                if !(g1 <= 0.0) {
                    continue;
                }
                from + (below - from) * (g0 / (g0 - g1))
            };
            let Some((_, point)) = round_contact(round, wall, moves, f, n) else {
                continue;
            };
            if best.is_some_and(|b| f >= b.f) {
                continue;
            }
            // two arcs that join there touch at the same height but for rounding: from the later
            // of the two on, both cross what they touched
            let later = |f: f64, pairs: &[[usize; 2]]| -> Result<f64> {
                let mut last = f;
                for &[x, y] in pairs {
                    let (wx, wy) = (sections.wall(x)?, sections.wall(y)?);
                    let gap = |f| round_contact(wx, wy, moves, f, n).map(|(gap, _)| gap);
                    if let (Some(g0), Some(g1)) = (gap(from), gap(below)) {
                        if g0 > 0.0 && g0 > g1 {
                            last = max2(last, from + (below - from) * min2(g0 / (g0 - g1), 1.0));
                        }
                    }
                }
                Ok(last)
            };
            let split = |f, corner, hit, round, meets| Split {
                f,
                corner,
                hit,
                point,
                round,
                meets,
            };
            let on_round = sections.touched(live, prev, next, c, f, point, tol)?;
            let on_wall = sections.touched(live, prev, next, s, f, point, tol)?;
            best = match (on_round, on_wall) {
                (Some(Touched::Inside), Some(Touched::Inside)) => {
                    Some(split(f, c, s, Some(tangent_at(round, point)?), false))
                }
                // (solidcraft#39691) a round drawn in two arcs that touches where they join: the
                // joint is where the section is cut, as at a corner
                (Some(Touched::Joint(j)), Some(Touched::Inside))
                    if sections.grows(j)?
                        && sections.grows(at(prev, j)?)?
                        && apart(prev, j, s)? =>
                {
                    Some(split(
                        later(f, &[[at(prev, j)?, s], [j, s]])?,
                        j,
                        s,
                        None,
                        false,
                    ))
                }
                (Some(Touched::Inside), Some(Touched::Joint(j))) if apart(prev, j, c)? => Some(
                    split(later(f, &[[c, at(prev, j)?], [c, j]])?, j, c, None, false),
                ),
                (Some(Touched::Joint(i)), Some(Touched::Joint(j)))
                    if sections.grows(i)?
                        && sections.grows(at(prev, i)?)?
                        && apart(prev, i, j)?
                        && apart(prev, i, at(prev, j)?)? =>
                {
                    let (before_i, before_j) = (at(prev, i)?, at(prev, j)?);
                    let pairs = [[i, j], [i, before_j], [before_i, j], [before_i, before_j]];
                    Some(split(later(f, &pairs)?, i, j, None, true))
                }
                _ => None,
            }
            .filter(|s| best.is_none_or(|b| s.f < b.f))
            .or(best);
        }
    }
    Ok(best)
}

/// (not in the fork, solidcraft#38852) The lowest fraction of the height in `[from, below]` at
/// which two lines of one loop come face to face, over more than `tol` of their lengths. The
/// section closes along all of what they share there at once: a web between two slots, or a slot
/// between two legs ([`Sections::face_to_face`]).
fn facing_event(
    sections: &Sections<'_>,
    live: &[bool],
    next: &[usize],
    moves: f64,
    from: f64,
    below: f64,
    tol: f64,
) -> Result<Option<Facing>> {
    let n = sections.n;
    let mut best: Option<Facing> = None;
    for a in 0..sections.wall_of.len() {
        if !at(live, a)? {
            continue;
        }
        let wa = sections.wall(a)?;
        if wa.arc {
            continue;
        }
        let mut in_loop = None;
        for b in a + 1..sections.wall_of.len() {
            if !at(live, b)? {
                continue;
            }
            let wb = sections.wall(b)?;
            if wb.arc || !(wa.dir.dot(wb.dir) < 0.0 && wa.dir.cross(wb.dir).length() <= EFF_ZERO) {
                continue;
            }
            // the distance left between them, on the side they move to, is affine in the height
            let side = moves * n.cross(wa.dir);
            let left = |f: f64| (section(wb, f).0 - section(wa, f).0).dot(side);
            let (g0, g1) = (left(from), left(below));
            let f = if g0.abs() <= tol && from > 0.0 {
                from
            } else if g0 > 0.0 && g1 <= 0.0 {
                from + (below - from) * (g0 / (g0 - g1))
            } else {
                continue;
            };
            if best.is_some_and(|least| f >= least.f) {
                continue;
            }
            if in_loop.is_none() {
                in_loop = Some(loop_of(live, next, a)?);
            }
            if !in_loop.as_ref().map_or(Ok(false), |l| at(l, b))? {
                continue;
            }
            // what they share of their common line there
            let p = section(wa, f).0;
            let mut ends = Vec::new();
            for w in [a, b] {
                for piece in [at(&sections.ins, w)?, at(&sections.outs, w)?] {
                    if let Some(q) = sections.at(piece, f)? {
                        ends.push((q - p).dot(wa.dir));
                    }
                }
            }
            let &[a0, a1, b1, b0] = ends.as_slice() else {
                continue;
            };
            let (lo, hi) = (max2(a0, b0), min2(a1, b1));
            if hi - lo > tol {
                best = Some(Facing {
                    f,
                    lines: [a, b],
                    low: p + lo * wa.dir,
                    high: p + hi * wa.dir,
                    ends: [
                        [a0 >= b0 - tol, b0 >= a0 - tol],
                        [a1 <= b1 + tol, b1 <= a1 + tol],
                    ],
                });
            }
        }
    }
    Ok(best)
}

/// Whether the corner stretch `c` starts from, at `q`, is reflex: its walls turn away from the
/// side they move to. The corner two walls that touched make from there up is none ([`Split::round`]:
/// at the touch they turn half a turn, which has no sign).
fn reflex(
    sections: &Sections<'_>,
    prev: &[usize],
    moves: f64,
    c: usize,
    q: Point3,
) -> Result<bool> {
    let piece = at_ref(&sections.pieces, at(&sections.ins, c)?)?;
    if piece.kind != PieceKind::Crossing || piece.toward.is_some() {
        return Ok(false);
    }
    let turn = sections.n.ccw_angle_between(
        tangent_at(sections.wall(at(prev, c)?)?, q)?,
        tangent_at(sections.wall(c)?, q)?,
    )?;
    Ok(turn * moves < -EFF_ZERO_SQRT)
}

/// The split where the reflex corner stretch `c` starts from comes onto the line or circle of
/// stretch `s`, at `point` at `f`: on the stretch itself, or, within `tol` of one of its ends, on
/// the reflex corner there. `None` past its ends.
#[allow(clippy::too_many_arguments)] // the walk's state, read only
fn reached(
    sections: &Sections<'_>,
    prev: &[usize],
    next: &[usize],
    moves: f64,
    [c, s]: [usize; 2],
    f: f64,
    point: Point3,
    tol: f64,
) -> Result<Option<Split>> {
    let split = |hit, point, meets| Split {
        f,
        corner: c,
        hit,
        point,
        round: None,
        meets,
    };
    if sections.within(s, f, point, tol)? {
        return Ok(Some(split(s, point, false)));
    }
    for d in [s, at(next, s)?] {
        // (two corners of one stretch meet where it closes)
        if d == c || at(prev, d)? == c || at(prev, c)? == d {
            continue;
        }
        let Some(other) = sections.at(at(&sections.ins, d)?, f)? else {
            continue;
        };
        if other.distance(point) <= 2.0 * tol && reflex(sections, prev, moves, d, other)? {
            return Ok(Some(split(d, 0.5 * (point + other), true)));
        }
    }
    Ok(None)
}

/// (not in the fork, solidcraft#33619) The lowest fraction of the height in `(from, below)`
/// at which a reflex corner of the section reaches a live stretch of its loop that is
/// not beside it, within that stretch's extent: there the section touches itself and splits
/// into two loops. This is the straight skeleton's split event (Aichholzer and Aurenhammer
/// 1995; Felkel and Obdrzalek 1998), the walls moving in at their own speeds. A corner is
/// reflex where its walls turn away from the `side` they move to ([`moving_side`]): a corner of
/// the profile's material as the draft leans in, of the space about it as it leans out (a U whose
/// slot closes, solidcraft#38852). A corner of two lines moves
/// straight, and the stretch's line moves at a constant speed, so the corner's signed distance
/// from it is affine in the height: its sign at the top of the range decides whether they meet
/// there, two evaluations a pair (an ordinary drafted extrude, with no split, pays only these).
/// A corner with an arc, or one reaching an arc, is followed up in
/// [`SECTION_STEPS`] steps. Where the corner's side of
/// the stretch's section changes, the height is halved to the root, and taken where the point
/// lies within the stretch's extent there (its crossings with the stretches beside it), to
/// `tol`. `None` for no split below `below`.
///
/// (solidcraft#38852) A round at a reflex corner has no such corner: it reaches the stretch
/// across the section itself, side by side ([`round_contact`]), and the section splits there the
/// same way.
#[allow(clippy::too_many_arguments)] // the walk's state, read only
fn split_event(
    sections: &Sections<'_>,
    live: &[bool],
    prev: &[usize],
    next: &[usize],
    moves: f64,
    from: f64,
    below: f64,
    tol: f64,
) -> Result<Option<Split>> {
    if moves == 0.0 || !(from < below) {
        return Ok(None);
    }
    let n = sections.n;
    let mut best = round_event(sections, live, prev, next, moves, from, below, tol)?;
    for c in 0..sections.wall_of.len() {
        if !at(live, c)? {
            continue;
        }
        let before = at(prev, c)?;
        let corner = at(&sections.ins, c)?;
        let piece = at_ref(&sections.pieces, corner)?;
        let Some(q0) = sections.at(corner, from)? else {
            continue;
        };
        if !reflex(sections, prev, moves, c, q0)? {
            continue;
        }
        // a corner of two lines moves on a straight line as the height grows (two lines
        // moving in at constant speeds cross at a point moving at constant velocity)
        let lines = |w: usize| at_ref(sections.walls, w).map(|w| !w.arc && !w.point);
        let straight_corner = lines(piece.a)? && lines(piece.b)?;
        let mut path: Vec<(f64, Option<Point3>)> = Vec::new();
        let in_loop = loop_of(live, next, c)?;
        for (s, &member) in in_loop.iter().enumerate() {
            if !member || s == c || s == before {
                continue;
            }
            let wall = sections.wall(s)?;
            if wall.point {
                continue;
            }
            let side = |f: f64| -> Result<Option<f64>> {
                Ok(sections.at(corner, f)?.map(|q| across(wall, f, q, n)))
            };
            let Some(g0) = side(from)? else {
                continue;
            };
            if !(g0.abs() > tol) {
                // (#33901 review) a corner already on the stretch where the search starts,
                // above the profile: a contact at the height of the event just taken (two
                // equal notches reach the base together, and the first split leaves the
                // other's tip on a stretch of the base). It splits there too. The corner
                // just split is not found again: its walls now cross the stretch's two parts
                // at convex corners.
                if from > 0.0 && best.is_none_or(|b| from < b.f) {
                    if let Some(hit) = reached(sections, prev, next, moves, [c, s], from, q0, tol)?
                    {
                        best = Some(hit);
                    }
                }
                continue;
            }
            let top = best.map_or(below, |b| b.f);
            let (mut f_lo, mut f_hi) = (from, from);
            let mut crosses = false;
            if straight_corner && !wall.arc {
                // the corner and the stretch's line both move straight: the side is affine in
                // the height, so its sign at `top` decides, and the root is bracketed by the
                // whole range
                if side(top)?.is_some_and(|g| g * g0 <= 0.0) {
                    f_hi = top;
                    crosses = true;
                }
            } else {
                // (the corner's way up is the same for every stretch: followed once)
                if path.is_empty() {
                    for k in 1..=SECTION_STEPS {
                        let f = from + (below - from) * f64::from(k) / f64::from(SECTION_STEPS);
                        path.push((f, sections.at(corner, f)?));
                    }
                }
                for &(f, q) in &path {
                    let Some(q) = q.filter(|_| f_lo < top) else {
                        break;
                    };
                    let g = across(wall, f, q, n);
                    if g * g0 <= 0.0 {
                        f_hi = f;
                        crosses = true;
                        break;
                    }
                    f_lo = f;
                }
            }
            if !crosses {
                continue;
            }
            for _ in 0..CLOSING_HALVINGS {
                let f = 0.5 * (f_lo + f_hi);
                if !(f_lo < f && f < f_hi) {
                    break;
                }
                let Some(g) = side(f)? else {
                    break;
                };
                if g * g0 > 0.0 {
                    f_lo = f;
                } else {
                    f_hi = f;
                }
            }
            let f = f_hi;
            let Some(point) = sections.at(corner, f)? else {
                continue;
            };
            if best.is_none_or(|b| f < b.f) {
                if let Some(hit) = reached(sections, prev, next, moves, [c, s], f, point, tol)? {
                    best = Some(hit);
                }
            }
        }
    }
    Ok(best)
}

/// [`curvature_keeping_walls`] (WR-571; the fork's
/// tangency-labs/smlib@183ea65): the seams come from following the section up. Each live
/// wall's length between its crossings with its neighbours is followed to the first
/// height where it is gone (halved to the root); there the wall ends at its apex and its
/// neighbours meet from that point up, a new seam built the same exact way. Two lines
/// brought face to face so (a slot's sides) close together along their common line, and
/// the walls beyond them meet from its other end. Each wall's face runs over its seams in
/// order; a closed wall has no far edge. Where every live wall's section has shrunk to one
/// point (a pyramid's apex, or the far end of a ridge two walls close along), the whole
/// section closes there and the walls end at that point (#17265; the fork refused it once
/// fewer than three walls were left). A wall closing within the tolerance of the far end
/// closes on it, and the section must shrink there to its apex or ridge, with no far cap
/// (a pyramid whose apex lands on the far end). A wall closing at the far end with the
/// section still open there (the far cap would pinch), a section that closes with walls
/// still apart, a closure within the tolerance of one point but beyond its bound
/// ([`Sections::closed_at`]), and an arc shrinking to its centre that is no round between
/// its neighbours ([`runs_out`]) are still refused.
///
/// (not in the fork, solidcraft#38114) A round that runs out closes at its cone's apex, on
/// the far end too: the section goes on through a sharp corner there. Nothing is followed
/// past the lowest such height before that round has closed, as its section has no radius
/// there.
#[allow(clippy::too_many_lines)] // one fork routine
fn walls_closing_at_apexes(
    a: &mut impl PrimitiveCreationAccess,
    kernel_brep: BrepId,
    target: BrepId,
    input: &WallsInput<'_>,
    mut walls: Vec<Wall>,
    n: Vec3,
    h: Vec3,
) -> Result<Walls> {
    let tol = input.tol;
    let count = walls.len();

    // The section at every height is the walls' sections, each from where it crosses the
    // wall before to where it crosses the wall after. Piece i starts at the profile's
    // corner where wall i-1 ends and wall i starts; each event ends pieces and starts one.
    let mut sections = Sections {
        walls: &walls,
        pieces: Vec::new(),
        wall_of: (0..count).collect(),
        ins: vec![0; count],
        outs: vec![0; count],
        spans: walls
            .iter()
            .map(|w| {
                if w.arc {
                    (w.start_ang, w.end_ang - w.start_ang)
                } else {
                    (0.0, 0.0)
                }
            })
            .collect(),
        parted: Vec::new(),
        n,
        h,
    };
    let mut prev = vec![0; count];
    let mut next = vec![0; count];
    let mut live = vec![true; count];
    // (not in the fork, solidcraft#33619) the side the walls move to: a corner turning away
    // from it is a reflex corner, which can split the section ([`split_event`])
    let moves = moving_side(&walls, n);
    for i in 0..count {
        let before = (i + count - 1) % count;
        let wa = at_ref(&walls, before)?;
        let wb = at_ref(&walls, i)?;
        let ta = tangent_at(wa, wb.start)?;
        let tb = tangent_at(wb, wb.start)?;
        let turn = n.ccw_angle_between(ta, tb)?;
        sections.pieces.push(Piece {
            a: before,
            b: i,
            kind: if turn.abs() > EFF_ZERO_SQRT {
                PieceKind::Crossing
            } else {
                PieceKind::Ruling
            },
            seam: Seam {
                p: wb.start,
                f0: 0.0,
                ..Seam::default()
            },
            none: false,
            toward: None,
        });
        *sections.ins.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = i;
        *sections
            .outs
            .get_mut(before)
            .ok_or_else(|| defect(WALL_INDEX))? = i;
        *prev.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = before;
        *next.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = (i + 1) % count;
    }
    let set = |v: &mut Vec<usize>, i: usize, x: usize| -> Result<()> {
        *v.get_mut(i).ok_or_else(|| defect(WALL_INDEX))? = x;
        Ok(())
    };
    let profile = sections
        .loop_area(&live, &next, 0, 0.0)?
        .map(|(area, _)| area);
    // the walls that have ended in their cones' apexes
    let mut ran_out = vec![false; count];
    let mut f_cur = 0.0;
    // (each event closes a stretch, or splits one at a reflex corner, which it uses up: a
    // split adds a stretch and a corner of a convex kind, so the events are bounded by the
    // walls and their reflex corners)
    for _event in 0..=4 * count + 4 {
        // the lowest height at which a live wall closes: its length followed up in steps
        // (an arc's angles stay continuous), the first step at which it is gone, then
        // halved to the root
        let mut f_event = 2.0;
        let mut w_event = 0;
        // the lowest height at which a live round runs out, which ends the search
        let mut top = 1.0;
        let mut round = None;
        for w in 0..sections.wall_of.len() {
            if !at(&live, w)? {
                continue;
            }
            if let Some(f) = sections.wall(w)?.apex {
                if round.is_none() || f < top {
                    top = f;
                    round = Some(w);
                }
            }
        }
        for w in 0..sections.wall_of.len() {
            if !at(&live, w)? {
                continue;
            }
            let wall = sections.wall(w)?;
            let (mut start, hint) = at(&sections.spans, w)?;
            let Some(mut len) = sections.length(w, f_cur, &mut start, hint)? else {
                return sections.refuse_apart(w, f_cur, tol);
            };
            let mut f_lo = f_cur;
            let mut f_hi = top;
            let mut closes = false;
            for k in 1..=SECTION_STEPS {
                if closes {
                    break;
                }
                let f = f_cur + (top - f_cur) * f64::from(k) / f64::from(SECTION_STEPS);
                let mut s = start;
                let Some(l) = sections.length(w, f, &mut s, len)? else {
                    return sections.refuse_apart(w, f, tol);
                };
                if l <= 0.0 {
                    closes = true;
                    f_hi = f;
                } else {
                    f_lo = f;
                    start = s;
                    len = l;
                }
            }
            if !closes {
                // a wall reaching the far end with no length closes there: its event is
                // the far end itself
                if top >= 1.0
                    && len <= if wall.arc { tol / wall.radius } else { tol }
                    && 1.0 < f_event
                {
                    f_event = 1.0;
                    w_event = w;
                }
                continue;
            }
            for _ in 0..CLOSING_HALVINGS {
                if !(f_lo < f_hi) {
                    break;
                }
                let f = 0.5 * (f_lo + f_hi);
                let mut s = start;
                let Some(l) = sections.length(w, f, &mut s, len)? else {
                    return sections.refuse_apart(w, f, tol);
                };
                if l > 0.0 {
                    if f <= f_lo {
                        break;
                    }
                    f_lo = f;
                    start = s;
                    len = l;
                } else {
                    if f >= f_hi {
                        break;
                    }
                    f_hi = f;
                }
            }
            let f = 0.5 * (f_lo + f_hi);
            if f < f_event {
                f_event = f;
                w_event = w;
            }
        }
        // (not in the fork, solidcraft#33619) a reflex corner reaching another stretch of its
        // section below that: the section splits there, into two loops
        let below = min2(f_event, top);
        let within = |lower: f64, upper: f64| (upper - lower) * input.height.abs() <= tol;
        let split = split_event(&sections, &live, &prev, &next, moves, f_cur, below, tol)?;
        let facing = facing_event(&sections, &live, &next, moves, f_cur, min2(below, 1.0), tol)?;
        let facing = facing.filter(|w| split.is_none_or(|s| within(s.f, w.f) || w.f < s.f));
        // two walls come face to face. Where a wall between them closes there, that event tells
        // what is left (a slot's end); with none, the section closes along what they share and
        // splits there
        if let Some(facing) = facing.filter(|w| !within(w.f, f_event)) {
            // (on the far end itself its cap would pinch along them)
            let split = if within(facing.f, 1.0) {
                None
            } else {
                sections.face_to_face(&mut live, &mut prev, &mut next, &facing, moves, tol)?
            };
            let Some(f) = split else {
                let q = 0.5 * (facing.low + facing.high);
                return Ok(refuse(TaperCornerRefusal::WallCloses, q + facing.f * h));
            };
            f_cur = f;
            continue;
        }
        if let Some(split) = split.filter(|_| facing.is_none()) {
            // Corners that all come to one point where the whole section closes, a star's, reach
            // each other there by rounding only: no split, but that closure. All walls then pass
            // through that point, so the section only shrinks toward it, and nothing splits it
            // lower.
            let in_loop = loop_of(&live, &next, split.corner)?;
            let closes = |f: f64, q: Point3| -> Result<bool> {
                Ok(sections.closed_at(&in_loop, f_cur, f, q, tol)? != Closure::Open)
            };
            let mut shrinks = false;
            if at(&in_loop, w_event)? && within(1.0, f_event) {
                let f_top = min2(f_event, 1.0);
                let start = sections.at(at(&sections.ins, w_event)?, f_top)?;
                let end = sections.at(at(&sections.outs, w_event)?, f_top)?;
                if let (Some(xa), Some(xb)) = (start, end) {
                    shrinks = closes(f_top, 0.5 * (xa + xb))?;
                }
            }
            if !shrinks && !closes(split.f, split.point)? {
                sections.split(&mut live, &mut prev, &mut next, &split, n)?;
                f_cur = split.f;
                continue;
            }
            if !shrinks {
                f_event = split.f;
                w_event = split.corner;
            }
        }
        // a round runs out first, also where another wall closes within the tolerance of its
        // apex: that wall's event follows from there
        let round = round.filter(|_| (top - f_event) * input.height.abs() <= tol);
        if f_event > 1.0 && round.is_none() {
            break;
        }
        let w = round.unwrap_or(w_event);
        let w_in = at(&sections.ins, w)?;
        if sections.wall(w)?.point {
            return sections.refuse_closing(w_in, f_event, ClosingPart::Other);
        }
        if round.is_some() {
            // still between the walls it was drawn between: with one of them closed before it,
            // its section meets the next one at a corner
            for p in [w_in, at(&sections.outs, w)?] {
                let piece = at_ref(&sections.pieces, p)?;
                if piece.kind != PieceKind::Ruling || piece.seam.f0 > 0.0 {
                    return sections.refuse_closing(w_in, top, ClosingPart::Arc);
                }
            }
            *ran_out
                .get_mut(at(&sections.wall_of, w)?)
                .ok_or_else(|| defect(WALL_INDEX))? = true;
        }
        // a wall closing within the tolerance of the far end closes on it: the section must
        // then shrink there to a point or a ridge, the far end's apex or ridge with no far
        // cap, as where the walls close lower; a section left open would pinch the far cap,
        // and is refused there
        let far_end = round.is_none() && (1.0 - f_event) * input.height.abs() <= tol;
        let mut f = if round.is_some() {
            top
        } else if far_end {
            1.0
        } else {
            f_event
        };
        // the wall ends at its apex
        let (Some(xa), Some(xb)) = (
            sections.at(w_in, f)?,
            sections.at(at(&sections.outs, w)?, f)?,
        ) else {
            return sections.refuse_apart(w, f, tol);
        };
        let mut apex = 0.5 * (xa + xb);
        let pinch = apex + f * sections.h;
        // every live wall of its loop closes there with it: the section shrinks to the apex
        // (#17265); a section split in loops goes on in the loops left
        let mut in_loop = loop_of(&live, &next, w)?;
        match sections.closed_at(&in_loop, f_cur, f, apex, tol)? {
            Closure::Closed => {
                sections.close_all_at(&mut in_loop, f, apex)?;
                close_loop(&mut live, &next, w)?;
                if live.iter().any(|&x| x) {
                    f_cur = f;
                    continue;
                }
                break;
            }
            Closure::Ambiguous if far_end => {
                return Ok(refuse(TaperCornerRefusal::WallCloses, pinch));
            }
            Closure::Ambiguous => {
                return sections.refuse_closing(w_in, f, ClosingPart::Other);
            }
            Closure::Open => {}
        }
        sections.end(w_in, f, apex)?;
        sections.end(at(&sections.outs, w)?, f, apex)?;
        let mut wa = at(&prev, w)?;
        let mut wb = at(&next, w)?;
        *live.get_mut(w).ok_or_else(|| defect(WALL_INDEX))? = false;
        set(&mut next, wa, wb)?;
        set(&mut prev, wb, wa)?;
        let mut live_count = loop_count(&live, &next, wa)?;
        // its neighbours meet from there up (each ridge closes two walls, so the loop ends
        // before every wall has closed)
        let mut met = false;
        let mut collapsed = false;
        for _ in 0..=count {
            if live_count < 3 || wa == wb {
                return sections.refuse_closing(w_in, f, ClosingPart::Other);
            }
            let ta = tangent_at(sections.wall(wa)?, apex)?;
            let tb = tangent_at(sections.wall(wb)?, apex)?;
            let lines = !sections.wall(wa)?.arc && !sections.wall(wb)?.arc;
            if lines && ta.dot(tb) < -1.0 + EFF_ZERO_SQRT {
                // face to face: both close along their common line, to where the walls
                // beyond meet them
                let (Some(ea), Some(eb)) = (
                    sections.at(at(&sections.ins, wa)?, f)?,
                    sections.at(at(&sections.outs, wb)?, f)?,
                ) else {
                    return sections.refuse(TaperCornerRefusal::Apart, at(&sections.ins, wa)?);
                };
                // where one ends before the other (`Some(true)`: `wa`), it alone closes there, and
                // the other goes on (solidcraft#39691)
                let early = (ea.distance(eb) > tol).then(|| ea.distance(apex) < eb.distance(apex));
                let c = if early == Some(false) {
                    wa
                } else {
                    at(&prev, wa)?
                };
                let d = if early == Some(true) {
                    wb
                } else {
                    at(&next, wb)?
                };
                if let Some(first) = early {
                    let (joint, on, other) = if first {
                        (at(&sections.ins, wa)?, c, d)
                    } else {
                        (at(&sections.outs, wb)?, d, c)
                    };
                    let smooth = at_ref(&sections.pieces, joint)?.kind == PieceKind::Ruling;
                    if !(smooth && sections.grows(on)?) {
                        // they close where the rest of the section is open: refused where they
                        // meet, at its height (as `walls_meet`)
                        return Ok(refuse_closing_at(apex + f * h, f, ClosingPart::Strip));
                    }
                    // it goes on smoothly into a round (a slot's side into its end), which
                    // touches the other wall at that height but for rounding, and crosses it from
                    // there on
                    let (round, wall) = (sections.wall(on)?, sections.wall(other)?);
                    let left = |f: f64| round_contact(round, wall, moves, f, n).map(|(g, _)| g);
                    if let (Some(g0), Some(g1)) = (left(f_cur), left(f)) {
                        if g1 > 0.0 {
                            let touch = f + (f - f_cur) * (g1 / (g0 - g1));
                            if !(g0 > g1 && touch <= 1.0 && within(f, touch)) {
                                return Ok(refuse_closing_at(apex + f * h, f, ClosingPart::Strip));
                            }
                            f = touch;
                        }
                    }
                }
                let end = match early {
                    Some(true) => ea,
                    Some(false) => eb,
                    None => 0.5 * (ea + eb),
                };
                sections.pieces.push(Piece {
                    a: at(&sections.wall_of, wa)?,
                    b: at(&sections.wall_of, wb)?,
                    kind: PieceKind::Ridge,
                    seam: Seam {
                        p: apex + f * h,
                        f0: f,
                        ..Seam::default()
                    },
                    none: false,
                    toward: None,
                });
                sections.end(sections.pieces.len() - 1, f, end)?;
                if d != wb {
                    sections.end(at(&sections.outs, wb)?, f, end)?;
                    *live.get_mut(wb).ok_or_else(|| defect(WALL_INDEX))? = false;
                }
                if c != wa {
                    sections.end(at(&sections.ins, wa)?, f, end)?;
                    *live.get_mut(wa).ok_or_else(|| defect(WALL_INDEX))? = false;
                }
                set(&mut next, c, d)?;
                set(&mut prev, d, c)?;
                // the walls left close at its far end with them: the section shrinks
                // along the ridge to that end (#17265)
                let mut in_loop = loop_of(&live, &next, c)?;
                match sections.closed_at(&in_loop, f_cur, f, end, tol)? {
                    Closure::Closed => {
                        sections.close_all_at(&mut in_loop, f, end)?;
                        close_loop(&mut live, &next, c)?;
                        collapsed = true;
                        met = true;
                        break;
                    }
                    Closure::Ambiguous => {
                        return sections.refuse_closing(w_in, f, ClosingPart::Strip);
                    }
                    Closure::Open => {}
                }
                live_count = loop_count(&live, &next, c)?;
                if live_count < 3 || c == wb || d == wa {
                    return sections.refuse_closing(w_in, f, ClosingPart::Strip);
                }
                wa = c;
                wb = d;
                apex = end;
                continue;
            }
            let (kind, toward) = sections.kind(wa, wb, apex, n)?;
            sections.pieces.push(Piece {
                a: at(&sections.wall_of, wa)?,
                b: at(&sections.wall_of, wb)?,
                kind,
                seam: Seam {
                    p: apex + f * h,
                    f0: f,
                    ..Seam::default()
                },
                none: false,
                toward,
            });
            let p = sections.pieces.len() - 1;
            set(&mut sections.outs, wa, p)?;
            set(&mut sections.ins, wb, p)?;
            met = true;
            break;
        }
        if !met {
            return Err(SolidError::invalid_input(
                OP,
                "draft wall closing bound exceeded",
            ));
        }
        if collapsed {
            if live.iter().any(|&x| x) {
                f_cur = f;
                continue;
            }
            break;
        }
        if far_end {
            // the section is still open on the far end: its cap would pinch where the wall
            // closed
            return Ok(refuse(TaperCornerRefusal::WallCloses, pinch));
        }
        f_cur = f;
    }
    if let Some(q) = sections.crosses_itself(&live, &prev, tol)? {
        return Ok(refuse(TaperCornerRefusal::WallCloses, q + h));
    }
    if let Some(area) = profile.filter(|_| moves != 0.0) {
        if let Some(q) = sections.inside_out(&live, &next, area, area * moves > 0.0)? {
            return Ok(refuse(TaperCornerRefusal::WallCloses, q + h));
        }
    }
    // the pieces still open reach the far end
    for w in 0..sections.wall_of.len() {
        if !at(&live, w)? {
            continue;
        }
        let p = at(&sections.outs, w)?;
        let Some(x) = sections.at(p, 1.0)? else {
            return sections.refuse(TaperCornerRefusal::Apart, p);
        };
        sections.end(p, 1.0, x)?;
    }
    // the seams' curves; a piece of no length is left out
    let Sections {
        mut pieces,
        wall_of,
        ins,
        outs,
        parted,
        ..
    } = sections;
    for piece in &mut pieces {
        let seam = &mut piece.seam;
        if seam.p.distance(seam.x) <= tol {
            piece.none = true;
            continue;
        }
        if piece.kind == PieceKind::Crossing {
            let wa = at_ref(&walls, piece.a)?;
            let wb = at_ref(&walls, piece.b)?;
            if let Err(refusal) = sharp_seam(wa, wb, n, h, tol, seam, piece.toward)? {
                return Ok(Err(refusal));
            }
        } else {
            // a ruling, or the line two walls close along
            seam.s = 0.5 * (seam.p + seam.x);
            seam.weight = 1.0;
        }
    }
    // each wall's seams from its start corner up and from its end corner up, in order
    let mut starts: Vec<Vec<Seam>> = vec![Vec::new(); count];
    let mut ends: Vec<Vec<Seam>> = vec![Vec::new(); count];
    for piece in &pieces {
        if piece.none {
            continue;
        }
        ends.get_mut(piece.a)
            .ok_or_else(|| defect(PIECE_WALL))?
            .push(piece.seam);
        starts
            .get_mut(piece.b)
            .ok_or_else(|| defect(PIECE_WALL))?
            .push(piece.seam);
    }
    // each wall's first and last start and end seams
    let mut chain_ends = Vec::new();
    for (i, (s, e)) in starts.iter().zip(&ends).enumerate() {
        let (Some(&s0), Some(&e0), Some(&s1), Some(&e1)) =
            (s.first(), e.first(), s.last(), e.last())
        else {
            return Ok(refuse(
                TaperCornerRefusal::WallCloses,
                at_ref(&walls, i)?.start,
            ));
        };
        chain_ends.push([s0, e0, s1, e1]);
    }

    // each wall's extent: from its start seams' reach to its end seams', in spans that
    // each hold a seam
    let h2 = h.dot(n);
    for (i, w) in walls.iter_mut().enumerate() {
        let chains = [at_ref(&starts, i)?, at_ref(&ends, i)?];
        let ref0 = if w.arc { w.start_ang } else { 0.0 };
        let ref1 = if w.arc {
            w.end_ang
        } else {
            (w.end - w.start).dot(w.dir)
        };
        let mut reach = [(0.0, 0.0); 2];
        for (slot, (chain, rf)) in reach.iter_mut().zip(chains.into_iter().zip([ref0, ref1])) {
            let mut lo = rf;
            let mut hi = rf;
            for seam in chain {
                let near = seam_near(w, seam, n, h, rf);
                for k in 0..=8 {
                    let q = seam_point(seam, f64::from(k) / 8.0);
                    let f = seam.f0 + (q - seam.p).dot(n) / h2;
                    let qp = q - f * h;
                    let t = if w.arc {
                        angle(w, qp, near)
                    } else {
                        (qp - w.start - f * w.offset).dot(w.dir)
                    };
                    lo = min2(lo, t);
                    hi = max2(hi, t);
                }
            }
            let pad = 0.05 * (hi - lo) + if w.arc { 1e-3 } else { 1e-3 * input.offset };
            *slot = (lo - pad, hi + pad);
        }
        let [(lo0, hi0), (lo1, hi1)] = reach;
        let first_start = at(at_ref(&starts, i)?, 0)?.p;
        let first_end = at(at_ref(&ends, i)?, 0)?.p;
        let chains = at_ref(&starts, i)?
            .iter()
            .map(|seam| (seam, ref0))
            .chain(at_ref(&ends, i)?.iter().map(|seam| (seam, ref1)))
            .map(|(seam, end)| (seam, seam_near(w, seam, n, h, end)));
        (w.lo, w.hi) = if at(&ran_out, i)? {
            // its seams are the cone's rulings at its ends (at the apex there is no angle)
            (w.start_ang, w.end_ang)
        } else {
            cone_face_angles(w, chains, n, h).unwrap_or((lo0, hi1))
        };
        w.breaks.clear();
        // an arc's wall on its cone: the cone's own equal spans (its seams' pcurves are cut
        // where they cross from one to the next) (the fork's tangency-labs/smlib@3ae7bfa)
        let wall_cone = if w.arc {
            draft_cone(a.kernel(kernel_brep)?, w, h)?
        } else {
            None
        };
        if let Some(cone) = wall_cone {
            let (v_knots, _) = Surface::from(cone).knots_with_nurb(
                a.kernel(kernel_brep)?,
                SurfParamType::V,
                None,
            )?;
            if v_knots.len() < 2 {
                return Err(defect(FEW_V_KNOTS));
            }
            let spans = v_knots.len() - 1;
            for k in 0..=spans {
                w.breaks
                    .push(w.lo + (w.hi - w.lo) * k as f64 / spans as f64);
            }
        } else if w.arc {
            let quarter = 0.5 * PI;
            w.breaks.push(lo0);
            if hi0 >= lo1 {
                // one span holds both ends' seams
                if hi1 - lo0 >= PI - EFF_ZERO_SQRT {
                    return Ok(refuse(TaperCornerRefusal::WallCloses, first_start));
                }
            } else {
                w.breaks.push(hi0);
                // (at most the arc's angle over a quarter turn: lo1 and hi0 lie within
                // a turn and a half of the arc's start angle)
                let spans = ((lo1 - hi0) / quarter).ceil() as u64;
                for k in 1..spans {
                    w.breaks.push(hi0 + (lo1 - hi0) * k as f64 / spans as f64);
                }
                w.breaks.push(lo1);
                if hi0 - lo0 >= PI - EFF_ZERO_SQRT || hi1 - lo1 >= PI - EFF_ZERO_SQRT {
                    let corner = if hi0 - lo0 >= hi1 - lo1 {
                        first_start
                    } else {
                        first_end
                    };
                    return Ok(refuse(TaperCornerRefusal::NotExact, corner));
                }
            }
            w.breaks.push(hi1);
        }
    }

    // the faces
    let mut far_curves = Vec::new();
    for (i, &[s0, e0, last_start, last_end]) in chain_ends.iter().enumerate() {
        let w = at_ref(&walls, i)?;
        let w_starts = at_ref(&starts, i)?;
        let w_ends = at_ref(&ends, i)?;
        let face = {
            let k = a.kernel(kernel_brep)?;
            let low = wall_curve(w, 0.0, h)?;
            // (none for a round that closes at its apex: nothing reads it)
            let high = wall_curve(w, if w.apex.is_some() { 0.0 } else { 1.0 }, h)?;
            // an arc's wall is its cone (as an undrafted arc's is its cylinder), any other
            // the surface ruled between its ends (the fork's tangency-labs/smlib@3ae7bfa)
            let cone = if w.arc { draft_cone(k, w, h)? } else { None };
            let (surface, domain) = if let Some(cone) = cone {
                let surface = Surface::from(cone);
                let domain = surface.natural_uv_domain_with_nurb(k)?;
                (surface, domain)
            } else {
                let surface = BSplineSurface::create_ruled_surface(&low, &high, SurfParamType::U)?;
                let domain = surface.natural_uv_domain();
                (Surface::from(surface), domain)
            };
            let u0 = domain.u_min();
            let u1 = domain.u_max();
            let v_scale = (domain.v_max() - domain.v_min()) / (w.hi - w.lo);
            let v0 = domain.v_min();
            let mid = if w.arc {
                0.5 * (w.start_ang + w.end_ang)
            } else {
                0.0
            };
            let near0 = if w.arc { w.start_ang } else { mid };
            let near1 = if w.arc { w.end_ang } else { mid };
            // the loop: the profile's curve (none for a tangent plane's piece), the end
            // seams up, the far end's curve back (none for a wall that closes), the start
            // seams down; each edge's seam, for a refusal's corner
            let frame = PcurveFrame {
                n,
                h,
                // (the cone of a round that runs out ends at its apex: `u` at the full height)
                u: [u0, w.apex.map_or(u1, |f| u0 + (u1 - u0) / f)],
                v0,
                v_scale,
            };
            let mut edges = EdgeLoop::default();
            if !w.point {
                let tp0 = param(w, s0.p, 0.0, near0)?;
                let tp1 = param(w, e0.p, 0.0, near1)?;
                let mut bottom = low.copy();
                bottom.trim(k, &mut Extent1d::from_min_max(tp0, tp1), TrimMode::Notify)?;
                let now = bottom.natural_interval();
                let pc_bottom = iso_pcurve(
                    u0,
                    v0 + (now.min() - w.lo) * v_scale,
                    u0,
                    v0 + (now.max() - w.lo) * v_scale,
                    now.min(),
                    now.max(),
                )?;
                edges.push(bottom, pc_bottom, OrientType::Same, s0);
            }
            // the far end's curve of a stretch that reaches it, from `x_end` back to `x_start`
            // (the stretch's end and start there)
            let top_edge = |start: &Seam, end: &Seam| -> Result<(BSplineCurve, BSplineCurve)> {
                let tx0 = param(w, start.x - h, 1.0, seam_near(w, start, n, h, near0))?;
                let tx1 = param(w, end.x - h, 1.0, seam_near(w, end, n, h, near1))?;
                let mut top = high.copy();
                top.trim(k, &mut Extent1d::from_min_max(tx0, tx1), TrimMode::Notify)?;
                let on_wall = top.natural_interval();
                if input.exact && !w.arc {
                    from_its_start(&mut top)?;
                }
                let top_now = top.natural_interval();
                let pc_top = iso_pcurve(
                    u1,
                    v0 + (on_wall.min() - w.lo) * v_scale,
                    u1,
                    v0 + (on_wall.max() - w.lo) * v_scale,
                    top_now.min(),
                    top_now.max(),
                )?;
                Ok((top, pc_top))
            };
            let mut top_curves = Vec::new();
            let stretches: Vec<usize> = (0..wall_of.len())
                .filter(|&t| wall_of.get(t) == Some(&i))
                .collect();
            if at(&ran_out, i)? {
                edges.apex_sides([&s0, &e0], [u0, u1], [v0, domain.v_max()])?;
            } else if stretches.len() < 2 && !parted.contains(&i) {
                for seam in w_ends {
                    if let Some(corner) = edges.seam(w, seam, &frame, OrientType::Same)? {
                        return Ok(refuse(TaperCornerRefusal::NotExact, corner));
                    }
                }
                if at(&live, i)? {
                    let (top, pc_top) = top_edge(&last_start, &last_end)?;
                    top_curves.push(top.copy());
                    edges.push(top, pc_top, OrientType::Opposite, last_end);
                }
                for seam in w_starts.iter().rev() {
                    if let Some(corner) = edges.seam(w, seam, &frame, OrientType::Opposite)? {
                        return Ok(refuse(TaperCornerRefusal::NotExact, corner));
                    }
                }
            } else {
                // (not in the fork, solidcraft#33619) a wall whose section a corner split:
                // above the split its face reaches the far end in a stretch on either side
                // of the corner's seams, which come down to the split's point between them.
                // Its loop is the edges' walk from the bottom, each edge on from where the
                // one before ends: the end seams up, a far edge back, the seams down to the
                // split and up again, the other far edge, the start seams down. (So too for a
                // wall that met another along a ridge, which is run from its end to its start:
                // the walls beyond the ridge may come up to it from either)
                let mut steps: Vec<(WallStep, Point3, Point3)> = Vec::new();
                for (j, seam) in w_ends.iter().enumerate() {
                    steps.push((WallStep::End(j), seam.p, seam.x));
                }
                for (j, seam) in w_starts.iter().enumerate() {
                    steps.push((WallStep::Start(j), seam.x, seam.p));
                }
                for &t in &stretches {
                    if !at(&live, t)? {
                        continue;
                    }
                    let (p_in, p_out) = (at(&ins, t)?, at(&outs, t)?);
                    let x_in = at_ref(&pieces, p_in)?.seam.x;
                    let x_out = at_ref(&pieces, p_out)?.seam.x;
                    steps.push((WallStep::Top(p_in, p_out), x_out, x_in));
                }
                let mut here = e0.p;
                let mut order = Vec::new();
                let mut used = vec![false; steps.len()];
                for _ in 0..steps.len() {
                    // the nearest unused step on from here (not the first listed: an end seam
                    // and a start seam may both start near the split's point)
                    let Some((j, (step, _, to))) = steps
                        .iter()
                        .enumerate()
                        .filter(|(j, (_, from, _))| {
                            !used.get(*j).copied().unwrap_or(true)
                                && from.distance(here) <= 10.0 * tol
                        })
                        .min_by(|(_, (_, a, _)), (_, (_, b, _))| {
                            a.distance(here).total_cmp(&b.distance(here))
                        })
                    else {
                        return Ok(refuse(TaperCornerRefusal::WallCloses, here - h));
                    };
                    if let Some(u) = used.get_mut(j) {
                        *u = true;
                    }
                    order.push(*step);
                    here = *to;
                }
                if here.distance(s0.p) > 10.0 * tol {
                    return Ok(refuse(TaperCornerRefusal::WallCloses, here - h));
                }
                for step in order {
                    let corner = match step {
                        WallStep::End(j) => {
                            edges.seam(w, at_ref(w_ends, j)?, &frame, OrientType::Same)?
                        }
                        WallStep::Start(j) => {
                            edges.seam(w, at_ref(w_starts, j)?, &frame, OrientType::Opposite)?
                        }
                        WallStep::Top(p_in, p_out) => {
                            let seams = [p_in, p_out].map(|p| at_ref(&pieces, p).map(|p| &p.seam));
                            let [seam_in, seam_out] = seams;
                            let (top, pc_top) = top_edge(seam_in?, seam_out?)?;
                            top_curves.push(top.copy());
                            edges.push(top, pc_top, OrientType::Opposite, last_end);
                            None
                        }
                    };
                    if let Some(corner) = corner {
                        return Ok(refuse(TaperCornerRefusal::NotExact, corner));
                    }
                }
            }
            let EdgeLoop {
                curves,
                pcurves,
                orientations,
                of,
            } = edges;
            // every pcurve must lift onto its curve
            for ((c, pc), seam) in curves.iter().zip(&pcurves).zip(&of) {
                let Some(c) = c else {
                    continue;
                };
                let ivl = c.natural_interval();
                for step in 0..=8 {
                    let t = ivl.evaluate(f64::from(step) / 8.0);
                    let uv = pc.evaluate_point(t)?;
                    let on = surface.evaluate_point(k, Point2::new(uv.x, uv.y))?;
                    let at_t = c.evaluate_point(t)?;
                    if on.distance(at_t) > tol {
                        return Ok(refuse(TaperCornerRefusal::NotExact, seam.p - seam.f0 * h));
                    }
                }
            }
            // the far end's curves, for its caps
            far_curves.extend(top_curves.into_iter().map(Curve::from));
            let face_curves = FaceCurvesInput {
                loops: vec![curves.len()],
                curves_3d: Some(curves.into_iter().map(|c| c.map(Curve::from)).collect()),
                uv_curves: Some(pcurves.into_iter().map(Curve::from).collect()),
                orientations,
                loop_points: Vec::new(),
            };
            (face_curves, surface, domain)
        };
        // the loop runs clockwise in (u, v): opposite to the surface's normal
        let (curves, surface, domain) = face;
        a.face_with_curves(
            target,
            curves,
            surface,
            domain,
            OrientType::Opposite,
            input.exact,
        )?;
    }
    Ok(Ok(far_curves))
}

/// The side faces of a draft extrusion of the closed profile `input.composite`, into
/// the B-rep `target`, and the far end's curves in order
/// (`sm_CreateCurvatureKeepingWalls`). Its walls keep their curvature at its corners;
/// with `input.tangent`, where a corner opens a gap, each continues as the plane
/// tangent to it there instead. A corner that cannot be closed is `Ok(Err(refusal))`
/// (upstream's `SM_ERR_INVALID_INPUT` with why and where). `kernel_brep` names the
/// B-rep whose kernel evaluates the curves.
pub(super) fn curvature_keeping_walls(
    a: &mut impl PrimitiveCreationAccess,
    kernel_brep: BrepId,
    target: BrepId,
    input: &WallsInput<'_>,
) -> Result<Walls> {
    let n = input.normal;
    let tol = input.tol;
    if input.composite.segments().is_empty() {
        return Err(SolidError::invalid_input(OP, "the profile has no curves"));
    }
    let h = input.height * n;
    let side = if input.side == OffsetDirection::LeftHandSide {
        1.0
    } else {
        -1.0
    };

    // the walls, and the plane they lie in (`n` from here on; the height `h` runs along
    // the draft's normal, `d`)
    let mut walls = match read_walls(a.kernel(kernel_brep)?, input)? {
        Ok(walls) => walls,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let d = n;
    let n = profile_plane(&walls, d, tol)?;
    if input.no_gaps {
        // each wall `b` with the wall `a` before it, the last one before the first
        let mut before = walls.last();
        for b in &walls {
            let Some(a) = before.replace(b) else { break };
            let turn = n.ccw_angle_between(tangent_at(a, b.start)?, tangent_at(b, b.start)?)?;
            if turn.abs() > EFF_ZERO_SQRT && side * turn < 0.0 {
                return Ok(refuse(TaperCornerRefusal::NotExact, b.start));
            }
        }
    }
    if input.tangent {
        walls = with_tangent_planes(&walls, n, d, input.offset, side)?;
    }
    lean_offsets(&mut walls, n, d);
    walls_closing_at_apexes(a, kernel_brep, target, input, walls, n, h)
}

/// The wall of a profile that is one circle, drafted inward so far that it closes before the
/// far end (#22149, a drill point; not in the fork, which ran the circle's offset past its
/// centre and built no closed solid). Its section at a fraction `f` of the height is the
/// circle of radius `r - f shrink` ([`read_wall`]), gone at `f = r / shrink`, the apex on the
/// axis; nothing of the profile is left above it, so the wall is the cone from the circle to
/// the apex ([`draft_cone`] to that height, its far radius 0), built into `target`, and there
/// is no far end to cap. A far radius within `tol` of 0 closes at the far end: the same cone,
/// to the full height (the closing [`read_walls`] refuses for an arc between corners).
/// `false`, nothing built, for any other profile or draft: not one segment that is a whole
/// circle among the inputs (its ends within `tol` and its angle over a half turn, so not an
/// open arc), a circle still open at the far end, a shrink or apex height that is not finite
/// or an apex within `tol` of the profile (every test is written to accept, so NaN is not
/// accepted), or a height not along the circle's axis (a draft leaning off the profile's
/// plane).
pub(super) fn circle_closing_at_apex(
    a: &mut impl PrimitiveCreationAccess,
    kernel_brep: BrepId,
    target: BrepId,
    input: &WallsInput<'_>,
) -> Result<bool> {
    let k = a.kernel(kernel_brep)?;
    let tol = input.tol;
    let canon = input.composite.canonical();
    let (Some(pc), Some(&sense), 1) = (
        canon.curves.first(),
        canon.senses.first(),
        canon.curves.len(),
    ) else {
        return Ok(false);
    };
    let Ok(mut w) = read_wall(k, input, pc, sense)? else {
        return Ok(false);
    };
    let whole = w.arc && w.start.distance(w.end) <= tol && w.end_ang - w.start_ang > PI;
    if !(whole && w.radius > tol && w.shrink.is_finite() && w.radius - w.shrink <= tol) {
        return Ok(false);
    }
    // the apex: where the radius reaches 0, at the far end at most
    let f = (w.radius / w.shrink).min(1.0);
    let apex = f * input.height;
    if !(apex.is_finite() && apex.abs() > tol) {
        return Ok(false);
    }
    let h = apex * input.normal;
    w.shrink = w.radius;
    // the whole turn from the profile's start, the cone's seam through it
    (w.lo, w.hi) = (w.start_ang, w.start_ang + 2.0 * PI);
    let Some(cone) = draft_cone(k, &w, h)? else {
        return Ok(false);
    };
    let surface = Surface::from(cone);
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let mut face = None;
    a.surface_face(target, surface, domain, &mut face)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The quadratic from (0, 0) to (2, 0) whose middle control point is at (1, `y`).
    fn quadratic(y: f64, weights: Option<&[f64]>) -> Result<Curve> {
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, y, 0.0),
                Point3::new(2.0, 0.0, 0.0),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights,
            trim: None,
        })
        .map(Curve::from)
    }

    #[test]
    fn a_straight_bspline_is_one_whose_control_points_are_on_its_chord() {
        let tol = 1e-6;
        let segment = |b: f64| {
            Curve::from(
                BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::new(b, 0.0, 0.0))
                    .unwrap(),
            )
        };
        assert!(straight_bspline(&segment(4.0), tol));
        // a chord no longer than the tolerance is no line
        assert!(!straight_bspline(&segment(0.5 * tol), tol));
        // bowed out by half its middle control point's offset
        assert!(straight_bspline(&quadratic(0.5 * tol, None).unwrap(), tol));
        assert!(!straight_bspline(&quadratic(4.0 * tol, None).unwrap(), tol));
        // rational: on the chord with positive weights; a negative weight is refused by
        // the constructor, or not straight
        // points beside the segment's start, within `tol` of its line and of its extension
        // by `tol` but 0.9 sqrt 2 `tol` from the segment: the curve leaves it by over `tol`
        let mut control = vec![Point3::new(-0.9 * tol, -0.9 * tol, 0.0); 9];
        control[0] = Point3::ZERO;
        control[8] = Point3::new(100.0, 0.0, 0.0);
        let hooked = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 8,
            control_points: &control,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[9, 9],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        assert!(!straight_bspline(&Curve::from(hooked), tol));
        let rational = quadratic(0.0, Some(&[1.0, 2.0, 1.0])).unwrap();
        assert!(straight_bspline(&rational, tol));
        if let Ok(negative) = quadratic(0.0, Some(&[1.0, -0.5, 1.0])) {
            assert!(!straight_bspline(&negative, tol));
        }
    }

    #[test]
    fn quartic_multiplies_bernstein_quadratics() {
        // (1 - t)^2 * t^2 = t^2 - 2t^3 + t^4: Bernstein coefficients [0, 0, 1/6, 0, 0]
        let c = quartic([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(c, [0.0, 0.0, 1.0 / 6.0, 0.0, 0.0]);
        // 1 * 1 = 1
        assert_eq!(quartic([1.0; 3], [1.0; 3]), [1.0; 5]);
    }

    #[test]
    fn seam_point_interpolates_the_conic() {
        let seam = Seam {
            p: Point3::new(0.0, 0.0, 0.0),
            s: Point3::new(1.0, 1.0, 0.0),
            x: Point3::new(2.0, 0.0, 0.0),
            weight: 1.0,
            ..Seam::default()
        };
        assert_eq!(seam_point(&seam, 0.0), seam.p);
        assert_eq!(seam_point(&seam, 1.0), seam.x);
        assert_eq!(seam_point(&seam, 0.5), Point3::new(1.0, 0.5, 0.0));
    }

    #[test]
    fn two_lines_cross_at_their_offset_corner() {
        let n = Vec3::Z;
        let a = Wall {
            start: Point3::new(0.0, 0.0, 0.0),
            dir: Vec3::X,
            offset: Vec3::new(0.0, 1.0, 0.0),
            ..Wall::default()
        };
        let b = Wall {
            start: Point3::new(10.0, 0.0, 0.0),
            dir: Vec3::Y,
            offset: Vec3::new(-1.0, 0.0, 0.0),
            ..Wall::default()
        };
        let x = crossing(&a, &b, 1.0, n, b.start, None);
        assert_eq!(x, Some(Point3::new(9.0, 1.0, 0.0)));
        // parallel lines do not cross
        assert_eq!(crossing(&a, &a, 1.0, n, b.start, None), None);
    }

    /// Two circles touching inside each other, as the arcs of a crescent at its tip: these
    /// centres and radii, as doubles, are exactly 63.6 = 591.6 - 528 apart, touching at
    /// (113.92, 0); `h^2` comes out -2.3e-10. Moved apart by a micrometre, they do not meet.
    #[test]
    fn two_circles_touching_within_rounding_touch() {
        let circle = |x: f64, r: f64| Wall {
            arc: true,
            center: Point3::new(x, 0.0, 0.0),
            axis: Vec3::Z,
            radius: r,
            ..Wall::default()
        };
        let a = circle(-477.68, 591.6);
        let b = circle(-414.08, 528.0);
        let tip = Point3::new(113.92, 0.0, 0.0);
        let x = crossing(&a, &b, 0.0, Vec3::Z, tip, None);
        assert!(x.is_some_and(|x| x.distance(tip) < 1e-9), "{x:?}");
        let c = circle(-414.081, 528.0);
        assert_eq!(crossing(&a, &c, 0.0, Vec3::Z, tip, None), None);
    }

    /// Two large circles touching inside each other, radii 1e8 and 1e8 - 1 with centres 1
    /// apart: `ra^2 - rb^2` rounds by 1, which put the touching point half a unit off both.
    #[test]
    fn two_large_circles_touching_inside_touch_where_they_do() {
        let circle = |x: f64, r: f64| Wall {
            arc: true,
            center: Point3::new(x, 0.0, 0.0),
            axis: Vec3::Z,
            radius: r,
            ..Wall::default()
        };
        let tip = Point3::new(1e8, 0.0, 0.0);
        let x = crossing(
            &circle(0.0, 1e8),
            &circle(1.0, 99_999_999.0),
            0.0,
            Vec3::Z,
            tip,
            None,
        );
        assert!(x.is_some_and(|x| x.distance(tip) < 1e-6), "{x:?}");
    }

    /// A line starting 1e8 from a circle of radius 1: `(d.w)^2` and `w.w` are 1e16 and round
    /// by units, so the discriminant's bound did not prove that the line y = 2 misses the
    /// circle (it touched at (0, 2), a radius off); its foot from the centre does.
    #[test]
    fn a_line_far_from_its_start_misses_a_circle_it_misses() {
        let circle = Wall {
            arc: true,
            axis: Vec3::Z,
            radius: 1.0,
            ..Wall::default()
        };
        let line = |y: f64| Wall {
            start: Point3::new(1e8, y, 0.0),
            dir: Vec3::X,
            ..Wall::default()
        };
        assert_eq!(
            crossing(&line(2.0), &circle, 0.0, Vec3::Z, Point3::ZERO, None),
            None
        );
    }

    /// A line touching a circle, as at the issue's lower horn's tip (the line from (406, s.y)
    /// to the circle's point t = (c + r, 0), leaning 1.6e-8 off x = 406): the discriminant
    /// `(d.w)^2 - (w.w - r^2)` came out -2.2e-11, the foot's `|q| - r` 0, and they meet at the
    /// line's foot from the centre, 5.3e-8 from t (the line
    /// crosses the circle at t and 1.1e-7 above it). Moved a micrometre off the circle, they do
    /// not meet.
    #[test]
    fn a_line_touching_a_circle_within_rounding_touches_it() {
        let c = Point3::new(-340.614_824_473_321_73, 0.0, 0.0);
        let r = 746.614_824_457_444_7;
        let t = Point3::new(405.999_999_984_122_95, 0.0, 0.0);
        let circle = Wall {
            arc: true,
            center: c,
            axis: Vec3::Z,
            radius: r,
            ..Wall::default()
        };
        let line = |x: f64| {
            let start = Point3::new(x, -223.013_212_796_215_44, 0.0);
            Wall {
                start,
                dir: (Point3::new(x - 406.0 + t.x, 0.0, 0.0) - start)
                    .unitize()
                    .unwrap_or(Vec3::Y),
                ..Wall::default()
            }
        };
        let x = crossing(&line(406.0), &circle, 0.0, Vec3::Z, t, None);
        assert!(x.is_some_and(|x| x.distance(t) < 1e-7), "{x:?}");
        assert_eq!(
            crossing(&line(406.001), &circle, 0.0, Vec3::Z, t, None),
            None
        );
    }

    #[test]
    fn has_corner_empty_composite_does_not_panic() {
        let k = Kernel::default();
        let empty = CompositeCurve::new(3);
        assert!(!has_corner(&k, &empty, Vec3::Z));
    }
}

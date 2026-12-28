//! Tack welds: the short welds that hold parts in place before they are welded, placed along a
//! joint ([`tack_weld`]) and spaced by [`tack_spans`].
//!
//! SolidCraft's own, as the spot welds are ([`crate::weld_spot`]): every body is a kernel call
//! that reads the parts and never changes them; this module adds the tack's rules. The tack is
//! its own weld type in the saved record ([`crate::weld::WeldSettings`]: type `tack`, its
//! `tack_mode` and sizes `l`, `e`, `n`); the `weld.tack` command comes with #15131.
//!
//! | Rust              | What it is                                                         |
//! |-------------------|--------------------------------------------------------------------|
//! | [`TackJoint`]     | The joint: its path of lines and arcs, and the two faces it joins; |
//! |                   | or one found between two parts ([`TackJoint::found`])              |
//! | [`TackPlacement`] | Length + pitch, count + length, or one tack at each picked point   |
//! | [`tack_spans`]    | Where the tacks start and end along the path                       |
//! | [`tack_weld`]     | The tacks' bodies, their count and length, and the notices         |
//! | [`TackRefusal`]   | Why tacks are refused                                              |
//!
//! # The geometry
//!
//! A tack is a dome lying in the joint's corner: an ellipsoid centred on the joint at the
//! tack's middle, `l / 2` along the joint's tangent there and [`RADIUS`] across it, whatever
//! the length, with both parts taken away, then kept on the inner side
//! of each flat face's plane, so it stays in the angle between the faces (a thin plate does not
//! let it through to the far side). A curved face gets no such plane, which would leave a gap
//! where the face curves away from it: the dome keeps the face itself, and of what is left only
//! the piece in the joint's corner stays (not one through a thin curved wall). On a T joint that
//! is a quarter of the ellipsoid, on a butt joint a half; on a tube standing on a plate it meets
//! the tube all along.
//!
//! Length + pitch puts the first tack at the joint's start and leaves what is over at its end;
//! count + length puts the first and last tack at the joint's ends (one tack: in the middle); a
//! picked point gets a tack centred on the joint's nearest place to it. A tack that would start
//! at or past the joint's end (only a pitch a hair under the room left rounds to one) is not made.
//!
//! # Off by a little
//!
//! A tack running past the joint's end is cut there, tacks that overlap (in any order) are
//! built, and a point off the joint is moved onto it: each with a notice. A point farther from
//! the joint than a tack is long is refused.
//!
//! Parts standing apart (Q226, Q227): each tack is read at the two faces' nearest points in the
//! joint's section at the tack's middle and centred midway between them, so it bridges the gap,
//! their distance, and stays at its place along the joint; a gap past the zone tolerance gives a
//! notice. ISO 5817 and AWS D1.1 judge the finished weld, not the tack that holds the fit-up, so
//! the tack notes any gap, as a plug weld does. A gap wider than the tack's radius (its own size
//! across, Q227) is refused, as is a path lying inside a part past the zone tolerance (the run of
//! a found joint along an edge sunk into the other part). Parts reaching into each other with the
//! path on their faces get the tack in the corner they show, as a fillet between parts is built
//! on the outer faces.
//!
//! # Not covered
//!
//! A traced intersection curve no profile takes (`curve_pieces` refuses it).

use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use cad_values::Plane;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane as Frame, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::curves;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{
    Body, BoolOp, FaceSurface, KernelError, PointClass, SectionNearest, affine, face_surface, half_space, intersect_prism, revolve,
};

use crate::weld_build::TOUCH;
use crate::weld_float::{self, TackAcross};
use crate::weld_joints::FoundJoint;
use crate::weld_repeat;
use crate::weld_seam::{add, len, scale, sub};

/// The radius of a tack's section, whatever its length (12 Dec: changing the length does not change
/// the height; it was the length / 2.25): the legs of the fillet the tool opens with, throat 3 mm
/// at a right angle (3·√2). No standard on hand sizes a tack's section (BS EN 1090-2:2008 7.5.7 and
/// AWS D1.1:2025 7.17 set its length and quality only).
pub const RADIUS: f64 = 3.0 * std::f64::consts::SQRT_2;

/// The most tacks one weld makes, as the saved spans allow ([`crate::weld::WeldSpans`]).
pub const MAX_TACKS: usize = 10_000;

/// Why tacks are refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum TackRefusal {
    /// Input the tacks cannot take: a length, pitch, count, point or path out of range.
    #[error("{0}")]
    Invalid(&'static str),
    /// Picked point `point` lies `distance` from the joint, farther than a tack is long: pick it
    /// nearer the joint.
    #[error("point {} lies {distance:.2} mm from the joint, farther than a tack is long; pick it nearer the joint", .point + 1)]
    PointOffJoint { point: usize, distance: f64 },
    /// At tack `tack` one of the joint's faces has no normal (the point is off the face, or on a
    /// pole or an apex).
    #[error("at tack {} a face of the joint has no normal there", .tack + 1)]
    NoNormal { tack: usize },
    /// At tack `tack` a face of the joint does not reach the joint's section there (it runs
    /// alongside the section off it, or ends short of it).
    #[error("at tack {} a face of the joint does not reach the joint's cross-section there", .tack + 1)]
    OffSection { tack: usize },
    /// At tack `tack` the faces' nearest points in the joint's section did not settle: their
    /// distance is not known, so no gap is claimed.
    #[error("at tack {} the gap between the joint's faces could not be measured", .tack + 1)]
    GapUnsettled { tack: usize },
    /// Tack `tack` lies wholly inside the parts.
    #[error("tack {} lies wholly inside the parts", .tack + 1)]
    Buried { tack: usize },
    /// At tack `tack` the parts stand `gap` apart, wider than the tack's radius `bridges`; or, `gap`
    /// negative, the joint's path lies that deep inside a part, past the zone tolerance.
    #[error(
        "at tack {} the parts stand {:.2} mm apart (negative: one reaches into the other); a tack bridges at most {:.2} mm: close the gap",
        .tack + 1, .gap, .bridges
    )]
    Gap { tack: usize, gap: f64, bridges: f64 },
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

impl TackRefusal {
    /// Whether one tack is refused at its place, which says nothing of the others.
    pub(crate) fn of_one_tack(&self) -> bool {
        matches!(self, Self::NoNormal { .. } | Self::OffSection { .. } | Self::GapUnsettled { .. } | Self::Buried { .. } | Self::Gap { .. })
    }

    /// The refusal with its tack counted on from the `before` tacks of the joints laid before.
    pub(crate) fn counted_on(mut self, before: usize) -> Self {
        if let Self::NoNormal { tack }
        | Self::OffSection { tack }
        | Self::GapUnsettled { tack }
        | Self::Buried { tack }
        | Self::Gap { tack, .. } = &mut self
        {
            *tack += before;
        }
        self
    }
}

type Result<T> = std::result::Result<T, TackRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(TackRefusal::Invalid(why))
}

/// Where the tacks go along the joint.
#[derive(Debug, Clone, PartialEq)]
pub enum TackPlacement {
    /// Tacks of `length` every `pitch` (start to start) along the joint, the first at its start.
    Pitch { length: f64, pitch: f64 },
    /// `count` tacks of `length`, the first and last at the joint's ends; one tack in the middle.
    /// Round a closed joint (a ring), which has no ends: spread evenly, one every ring / `count`.
    Count { count: usize, length: f64 },
    /// One tack of `length` centred on the joint's nearest place to each point.
    Points { length: f64, points: Vec<[f64; 3]> },
}

impl TackPlacement {
    pub(crate) fn length(&self) -> f64 {
        match *self {
            Self::Pitch { length, .. } | Self::Count { length, .. } | Self::Points { length, .. } => length,
        }
    }
}

/// The joint the tacks hold: its path, and the two faces it joins (a part and its face index;
/// both may be faces of one part).
#[derive(Debug, Clone)]
pub struct TackJoint<'a> {
    /// The joint's path: lines, arcs and free curves, end to end, as the kernel gives an edge's pieces.
    pub path: Vec<Curve>,
    pub faces: [(&'a Body, usize); 2],
}

impl<'a> TackJoint<'a> {
    /// The joint [`find_joints`](crate::weld_joints::find_joints) found between `parts` (given in
    /// the same order): its straight run, and its two faces (an inside corner's face the edge lies
    /// on and the face rising from it; a flush joint's two faces beside it). Parts standing apart
    /// are bridged by [`tack_weld`].
    ///
    /// # Errors
    /// [`TackRefusal::Invalid`] for a joint naming a part other than 0 or 1.
    pub fn found(parts: [&'a Body; 2], joint: &FoundJoint) -> Result<Self> {
        let [a, b] = joint.faces;
        let (Some(&pa), Some(&pb)) = (parts.get(a.part), parts.get(b.part)) else {
            return bad("a found joint names a part other than the two given");
        };
        let [start, end] = joint.path;
        Ok(Self { path: vec![Curve::Line { start, end }], faces: [(pa, a.face), (pb, b.face)] })
    }
}

/// Something about the tacks the user should know, though they build.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TackNotice {
    /// Tack `tack` ran past an end of the joint and was cut there to `length`.
    Cut { tack: usize, length: f64 },
    /// Tack `tack` overlaps another tack.
    Overlap { tack: usize },
    /// Tack `tack`'s point lay `distance` off the joint and was moved onto it.
    Moved { tack: usize, distance: f64 },
    /// Tack `tack` would have run into another part standing on the joint and was moved `by` along it.
    Beside { tack: usize, by: f64 },
    /// Another part stands in tack `tack`, with no free place on the joint beside it: that part cuts it.
    PartCut { tack: usize },
    /// Tack `tack` would have lain over an opening in the joint (a hole, a slot, a notch, a rolled tube's
    /// slit) and was moved `by` along it, off the opening.
    OffOpening { tack: usize, by: f64 },
    /// Tack `tack` of a floating weld would have run into a bend of its path tighter than it is wide: it was
    /// moved `by` along the path to one side of it, and is `length` long there where no stretch it lay on is
    /// long enough for it. (Round a sharp corner it bends, and nothing is told: AlexanderMech, 24 Dec 2026.)
    Corner { tack: usize, by: f64, length: Option<f64> },
    /// Tack `tack` reaches past a corner or a bend it could not be bent round: all around parts it was moved `by`
    /// along the joint to one side of it; on a sketch it runs straight on past it (`None`).
    NotRound { tack: usize, by: Option<f64> },
    /// `left` tacks of a row over an opening in the joint are left out; `tack` the row's first.
    Opening { tack: usize, left: usize },
    /// At tack `tack` the parts stand `gap` apart; the tack bridges it.
    Gap { tack: usize, gap: f64 },
}

impl TackNotice {
    /// The notice with its tack counted on from the `before` tacks of the joints laid before.
    pub(crate) fn counted_on(mut self, before: usize) -> Self {
        let (Self::Cut { tack, .. }
        | Self::Overlap { tack }
        | Self::Moved { tack, .. }
        | Self::Beside { tack, .. }
        | Self::PartCut { tack }
        | Self::OffOpening { tack, .. }
        | Self::Corner { tack, .. }
        | Self::NotRound { tack, .. }
        | Self::Opening { tack, .. }
        | Self::Gap { tack, .. }) = &mut self;
        *tack += before;
        self
    }
}

/// The tacks of one weld.
#[derive(Debug, Clone)]
pub struct Tacks {
    /// One body per tack, in placement order; each for display only, never united.
    pub bodies: Vec<Body>,
    /// The tacks' total length along the joint, for the weld table, where tacks are counted on
    /// their own.
    pub length: f64,
    pub notices: Vec<TackNotice>,
    /// Each tack's two ends on the joint, in `bodies`' order (the Weld panel's Instances to skip).
    pub places: Vec<[[f64; 3]; 2]>,
}

/// The joint's path laid out: each piece with where it starts along the path and its length.
struct Path {
    pieces: Vec<(f64, Curve, f64)>,
    length: f64,
}

impl Path {
    fn new(path: &[Curve], tol: f64) -> Result<Self> {
        if path.is_empty() {
            return bad("a tack joint with no path");
        }
        let mut pieces = Vec::new();
        let mut along = 0.0;
        for piece in path {
            let length = match *piece {
                Curve::Line { start, end } => len(sub(end, start)),
                Curve::Arc { radius, start, end, .. } => radius * (end - start),
                Curve::Nurbs { .. } => curves::arc_length(&record(piece)?, None).map_err(refused)?,
            };
            if !length.is_finite() || length < tol {
                return bad("a joint piece of no length, or not finite");
            }
            pieces.push((along, piece.clone(), length));
            along += length;
        }
        let path = Self { pieces, length: along };
        for w in path.pieces.windows(2) {
            let [(_, before, length), (_, after, _)] = w else { continue };
            if len(sub(point(before, *length)?.0, point(after, 0.0)?.0)) > tol {
                return bad("joint pieces that do not meet end to end");
            }
        }
        Ok(path)
    }

    /// Whether the path ends where it starts (a ring).
    fn closed(&self, tol: f64) -> Result<bool> {
        let (Some((_, first, _)), Some((_, last, length))) = (self.pieces.first(), self.pieces.last()) else {
            return Ok(false);
        };
        Ok(len(sub(point(first, 0.0)?.0, point(last, *length)?.0)) <= tol)
    }

    /// The piece of the path `s` along it lies on.
    fn piece(&self, s: f64) -> Option<&Curve> {
        let i = self.pieces.iter().rposition(|(start, _, _)| *start <= s).unwrap_or(0);
        self.pieces.get(i).map(|(_, curve, _)| curve)
    }

    /// The point `s` along the path and the path's unit tangent there.
    fn at(&self, s: f64) -> Result<([f64; 3], [f64; 3])> {
        let i = self.pieces.iter().rposition(|(start, _, _)| *start <= s).unwrap_or(0);
        match self.pieces.get(i) {
            Some((start, curve, length)) => point(curve, (s - start).clamp(0.0, *length)),
            None => bad("a tack joint with no path"),
        }
    }

    /// The path's nearest place to `p` (how far along it) and its distance from `p`.
    fn nearest(&self, p: [f64; 3]) -> Result<(f64, f64)> {
        let tol = profiles::zone_tolerance()?;
        let mut best = (0.0, f64::INFINITY);
        for (begun, curve, length) in &self.pieces {
            let k = match *curve {
                Curve::Line { start, end } => affine::distance_along(start, scale(sub(end, start), 1.0 / length), p).clamp(0.0, *length),
                Curve::Arc { center, axis, reference, radius, start, end } => {
                    let sweep = end - start;
                    // a point on the arc's axis is as near every point of it: take its start
                    let turned = match affine::orthonormal_axes(axis, sub(p, center)) {
                        Ok([_, u]) => (affine::signed_unit_angle(axis, reference, u)? - start).rem_euclid(TAU),
                        Err(_) => 0.0,
                    };
                    // past the arc's end: whichever end is nearer round the circle
                    let turned = if turned <= sweep {
                        turned
                    } else if turned - sweep < TAU - turned {
                        sweep
                    } else {
                        0.0
                    };
                    radius * turned
                }
                Curve::Nurbs { ref knots, .. } => {
                    let free = record(curve)?;
                    let Some(near) = curves::closest_point(&free, p, tol).map_err(refused)? else { continue };
                    let start = knots.first().copied().unwrap_or(0.0);
                    // (no length to measure up to the curve's own start)
                    if len(sub(near.point, point(curve, 0.0)?.0)) <= tol {
                        0.0
                    } else {
                        curves::arc_length(&free, Some([start, near.parameter])).map_err(refused)?
                    }
                }
            };
            let d = len(sub(p, self.at(begun + k)?.0));
            if d < best.1 {
                best = (begun + k, d);
            }
        }
        Ok(best)
    }
}

/// The point `k` along `curve` from its start and its unit tangent there.
fn point(curve: &Curve, k: f64) -> Result<([f64; 3], [f64; 3])> {
    match *curve {
        Curve::Line { start, end } => {
            let d = sub(end, start);
            let t = scale(d, 1.0 / len(d));
            Ok((add(start, scale(t, k)), t))
        }
        Curve::Arc { center, axis, reference, radius, start, .. } => {
            let turn = start + k / radius;
            let p = affine::apply_point(&affine::rotation(center, axis, turn)?, add(center, scale(reference, radius)));
            let t = affine::apply_point(&affine::rotation([0.0; 3], axis, turn + FRAC_PI_2)?, reference);
            Ok((p, t))
        }
        Curve::Nurbs { .. } => {
            let at = curves::point_at_arc_length(&record(curve)?, None, false, k).map_err(refused)?;
            match at.tangent {
                Some(tangent) => Ok((at.point, tangent)),
                None => bad("a joint piece that turns back on itself"),
            }
        }
    }
}

/// Free joint piece `curve` in the form the kernel's curve queries take.
fn record(curve: &Curve) -> Result<RecordCurve> {
    match curve {
        Curve::Nurbs { points, knots, .. } => {
            let homogeneous = points.iter().map(|&[x, y, z, w]| [x * w, y * w, z * w, w]).collect();
            Ok(RecordCurve::RationalSpline { knots: knots.clone(), homogeneous })
        }
        Curve::Line { .. } | Curve::Arc { .. } => bad("a joint piece that is no free curve"),
    }
}

fn refused(why: curves::CurveRefused) -> TackRefusal {
    TackRefusal::Profile(profiles::ProfileRefused(why.0))
}

/// Where the tacks start and end along a path of `length` (Pitch and Count; Points need the
/// path, [`tack_weld`]), and the notices: tacks cut at the path's ends, tacks that overlap.
///
/// # Errors
///
/// [`TackRefusal::Invalid`] for a length, pitch or count that is not finite and positive, or
/// more tacks than [`MAX_TACKS`].
pub fn tack_spans(length: f64, placement: &TackPlacement) -> Result<(Vec<[f64; 2]>, Vec<TackNotice>)> {
    let l = placement.length();
    if !(length.is_finite() && length > 0.0 && l.is_finite() && l > 0.0) {
        return bad("a tack or joint length that is not finite and positive");
    }
    let starts: Vec<f64> = match *placement {
        TackPlacement::Pitch { pitch, .. } => {
            if !(pitch.is_finite() && pitch > 0.0) {
                return bad("a tack pitch that is not finite and positive");
            }
            let room = (length - l).max(0.0);
            // a hair under a whole pitch still fits its tack
            let n = (room / pitch + 1e-9).floor() + 1.0;
            if n > MAX_TACKS as f64 {
                return bad("a tack pitch so small that the joint has too many tacks");
            }
            (0..n as usize).map(|i| i as f64 * pitch).collect()
        }
        TackPlacement::Count { count, .. } => {
            if count == 0 || count > MAX_TACKS {
                return bad("a tack count of none, or more than the most tacks");
            }
            if count == 1 {
                vec![(length - l) / 2.0]
            } else {
                let pitch = (length - l) / (count - 1) as f64;
                (0..count).map(|i| i as f64 * pitch).collect()
            }
        }
        TackPlacement::Points { .. } => return bad("tacks at points are placed by tack_weld"),
    };
    Ok(clip([0.0, length], starts.into_iter().map(|s| [s, s + l]).collect()))
}

/// The tacks along one path: where each starts and ends, and what to tell of them.
pub(crate) type LaidTacks = (Vec<[f64; 2]>, Vec<TackNotice>);

/// Where tacks of `length` at `points` lie along `paths` (a floating weld's, W89): for each path the
/// tacks of the points nearest it, in the points' order. A tack runs on past an end of the paths that `on` names.
///
/// # Errors
/// As [`tack_weld`]'s for its path and its points.
pub(crate) fn point_spans(paths: &[Vec<Curve>], on: &[bool], length: f64, points: &[[f64; 3]]) -> Result<Vec<LaidTacks>> {
    let tol = profiles::zone_tolerance()?;
    let paths = paths.iter().map(|path| Path::new(path, tol)).collect::<Result<Vec<_>>>()?;
    at_points(&paths, on, length, points, tol)
}

/// [`point_spans`] on `paths` already laid out. A path that closes has no end to cut a tack at.
fn at_points(paths: &[Path], on: &[bool], l: f64, points: &[[f64; 3]], tol: f64) -> Result<Vec<LaidTacks>> {
    if points.is_empty() || points.len() > MAX_TACKS || !(l.is_finite() && l > 0.0) {
        return bad("tacks at no points or too many, or a tack length that is not finite and positive");
    }
    let mut placed: Vec<LaidTacks> = paths.iter().map(|_| LaidTacks::default()).collect();
    for (i, &p) in points.iter().enumerate() {
        if !p.iter().all(|c| c.is_finite()) {
            return bad("a tack point that is not finite");
        }
        let mut near: Option<(usize, f64, f64)> = None;
        for (k, path) in paths.iter().enumerate() {
            let (s, distance) = path.nearest(p)?;
            if near.is_none_or(|(_, _, d)| distance < d) {
                near = Some((k, s, distance));
            }
        }
        let Some((k, s, distance)) = near else { return bad("a tack joint with no path") };
        if distance > l {
            return Err(TackRefusal::PointOffJoint { point: i, distance });
        }
        let Some((spans, moved)) = placed.get_mut(k) else { continue };
        if distance > tol {
            moved.push(TackNotice::Moved { tack: spans.len(), distance });
        }
        spans.push([s - l / 2.0, s + l / 2.0]);
    }
    let mut out = Vec::with_capacity(paths.len());
    for (k, (path, (spans, moved))) in paths.iter().zip(placed).enumerate() {
        let past = if on.get(k) == Some(&true) || path.closed(tol)? { l } else { 0.0 };
        let (spans, mut told) = clip([-past, path.length + past], spans);
        told.extend(moved);
        out.push((spans, told));
    }
    Ok(out)
}

/// `spans` along a path that closes, `round` long, each longer than that cut about its middle to all of the path
/// but [`TOUCH`] (the tack goes all round, its two ends beside each other), and told.
pub(crate) fn cut_to_ring(spans: &mut [[f64; 2]], round: f64) -> Vec<TackNotice> {
    let most = round - TOUCH;
    let mut told = Vec::new();
    for (tack, span) in spans.iter_mut().enumerate() {
        let [a, b] = *span;
        if most > 0.0 && b - a > most {
            *span = [(a + b - most) / 2.0, (a + b + most) / 2.0];
            told.push(TackNotice::Cut { tack, length: most });
        }
    }
    told
}

/// How far a tack may read past an end or another tack and still lie at it (mm): the rounding of a
/// row's own numbers (a last tack of 10.0 was told cut to 10.00, B49-8).
const HAIR: f64 = 1e-9;

/// The length of a joint's `path`.
///
/// # Errors
/// As [`tack_weld`]'s for its path.
pub(crate) fn path_length(path: &[Curve]) -> Result<f64> {
    Ok(Path::new(path, profiles::zone_tolerance()?)?.length)
}

/// The point halfway along `path` and its tangent there.
///
/// # Errors
/// As [`tack_weld`]'s for its path.
pub(crate) fn halfway(path: &[Curve]) -> Result<([f64; 3], [f64; 3])> {
    let path = Path::new(path, profiles::zone_tolerance()?)?;
    path.at(path.length / 2.0)
}

/// The point `s` along `path`.
///
/// # Errors
/// As [`tack_weld`]'s for its path.
pub(crate) fn point_along(path: &[Curve], s: f64) -> Result<[f64; 3]> {
    Ok(Path::new(path, profiles::zone_tolerance()?)?.at(s)?.0)
}

/// How far along `path` its place nearest `p` lies.
///
/// # Errors
/// As [`tack_weld`]'s for its path.
pub(crate) fn place_along(path: &[Curve], p: [f64; 3]) -> Result<f64> {
    Ok(Path::new(path, profiles::zone_tolerance()?)?.nearest(p)?.0)
}

/// Whether `path` ends where it starts (a ring).
///
/// # Errors
/// As [`tack_weld`]'s for its path.
pub(crate) fn runs_closed(path: &[Curve]) -> Result<bool> {
    let tol = profiles::zone_tolerance()?;
    Path::new(path, tol)?.closed(tol)
}

/// The spans cut to `[low, high]`, in their order, with a notice for each one cut and each one
/// that overlaps another (whatever their order); a span left with no length is dropped.
pub(crate) fn clip([low, high]: [f64; 2], spans: Vec<[f64; 2]>) -> LaidTacks {
    let mut notices = Vec::new();
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [a, b] in spans {
        let span = [a.max(low), b.min(high)];
        if span[1] <= span[0] {
            continue;
        }
        if span[0] - a > HAIR || b - span[1] > HAIR {
            notices.push(TackNotice::Cut { tack: out.len(), length: span[1] - span[0] });
        }
        out.push(span);
    }
    // by start: a span overlaps one starting no later when it starts before the farthest end so
    // far, and one starting later when the next start is before its end
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by(|&i, &j| out[i][0].total_cmp(&out[j][0]));
    let mut farthest = f64::NEG_INFINITY;
    for (k, &i) in order.iter().enumerate() {
        let [a, b] = out[i];
        if a < farthest - HAIR || order.get(k + 1).is_some_and(|&j| out[j][0] < b - HAIR) {
            notices.push(TackNotice::Overlap { tack: i });
        }
        farthest = farthest.max(b);
    }
    (out, notices)
}

/// The tacks of `placement` along `joint`: one dome per tack (see the module's notes), the
/// parts never changed.
///
/// # Errors
///
/// [`TackRefusal::Invalid`] for input out of range (see [`tack_spans`]), a path whose pieces do
/// not meet, or more points than [`MAX_TACKS`];
/// [`TackRefusal::PointOffJoint`]; [`TackRefusal::NoNormal`]; [`TackRefusal::OffSection`];
/// [`TackRefusal::GapUnsettled`]; [`TackRefusal::Buried`]; [`TackRefusal::Gap`]; the errors of
/// the kernel calls otherwise.
pub fn tack_weld(joint: &TackJoint, placement: &TackPlacement) -> Result<Tacks> {
    tacks_at(joint, &[], laid_along(&joint.path, placement)?, RADIUS)
}

/// Where the tacks of `placement` lie along `path`.
///
/// # Errors
/// As [`tack_weld`]'s for its path and its placement.
pub(crate) fn laid_along(path: &[Curve], placement: &TackPlacement) -> Result<LaidTacks> {
    let tol = profiles::zone_tolerance()?;
    let path = Path::new(path, tol)?;
    let l = placement.length();
    Ok(match placement {
        TackPlacement::Points { points, .. } => at_points(std::slice::from_ref(&path), &[], l, points, tol)?.pop().unwrap_or_default(),
        // a ring has no ends (pg2): the tacks spread evenly round it, not first and last side by
        // side at its seam
        &TackPlacement::Count { count, .. } if path.closed(tol)? => {
            if count == 0 || count > MAX_TACKS || !(l.is_finite() && l > 0.0) {
                return bad("a tack count of none or more than the most tacks, or a tack length that is not finite and positive");
            }
            let pitch = path.length / count as f64;
            clip([0.0, path.length], (0..count).map(|i| [i as f64 * pitch, i as f64 * pitch + l]).collect())
        }
        _ => tack_spans(path.length, placement)?,
    };
    let r = RADIUS;
    let mut bodies = Vec::new();
    for (i, &[a, b]) in spans.iter().enumerate() {
        let (body, gap) = dome(joint, &path, i, (a + b) / 2.0, b - a, r, tol, true)?;
        if gap > tol {
            notices.push(TackNotice::Gap { tack: i, gap });
        }
        bodies.push(body);
    }
    // stable: per tack, cut before overlap before moved before gap
    notices.sort_by_key(|n| match *n {
        TackNotice::Cut { tack, .. }
        | TackNotice::Overlap { tack }
        | TackNotice::Moved { tack, .. }
        | TackNotice::Beside { tack, .. }
        | TackNotice::PartCut { tack }
        | TackNotice::OffOpening { tack, .. }
        | TackNotice::Corner { tack, .. }
        | TackNotice::NotRound { tack, .. }
        | TackNotice::Opening { tack, .. }
        | TackNotice::Gap { tack, .. } => tack,
    });
    let places = spans.iter().map(|&[a, b]| Ok([path.at(a)?.0, path.at(b)?.0])).collect::<Result<_>>()?;
    Ok(Tacks { bodies, length: spans.iter().map(|[a, b]| b - a).sum(), notices, places })
}

/// Tack `i` and the gap it bridges: the ellipsoid of `length` along the path at `s` and radius `r`
/// across it, centred midway between the two faces' nearest points in the path's section there,
/// less the parts, kept on the inner side of each flat face's plane (through its point), and only
/// its piece in the corner. The nearest points and their distance, the gap, are the kernel's
/// ([`Body::nearest_in_section`]): each face's nearest point, slid along the face back into the
/// section, by turns until the gap stops shrinking. The section holds the tack at its station: a
/// face sloping along the path does not draw it away. A face that does not reach the section, or
/// a gap that does not settle, refuses the tack rather than guess a gap.
/// `quick`: two flat faces whose planes both hold the joint's line get the same dome from
/// [`wedge`] (false: tests only).
#[allow(clippy::too_many_arguments)]
fn dome(joint: &TackJoint, path: &Path, i: usize, s: f64, length: f64, r: f64, tol: f64, quick: bool) -> Result<(Body, f64)> {
    let (on, t) = path.at(s)?;
    let normal = |k: usize, p: [f64; 3]| -> Result<[f64; 3]> {
        let (body, face) = joint.faces[k];
        let n = body.face_normal_at(face, p.into())?.ok_or(TackRefusal::NoNormal { tack: i })?;
        Ok([n.x, n.y, n.z])
    };
    // (a free curve is fitted to the two faces, a hair in or out of them)
    let slack = if matches!(path.piece(s), Some(Curve::Nurbs { .. })) { TOUCH } else { tol };
    let mut touching = [None; 2];
    for (k, &(body, face)) in joint.faces.iter().enumerate() {
        let near = body.closest_to_point(&[face], &[], on)?.ok_or(TackRefusal::NoNormal { tack: i })?;
        touching[k] = (near.distance <= slack).then_some(near.to);
        // the path behind a face's outward normal: inside that part
        if affine::distance_along(near.to, normal(k, near.to)?, on) < -slack {
            return Err(TackRefusal::Gap { tack: i, gap: -near.distance, bridges: RADIUS });
        }
    }
    let [(a, face_a), (b, face_b)] = joint.faces;
    let (feet, gap) = match (a.nearest_in_section(face_a, b, face_b, on, t, tol)?, touching) {
        (SectionNearest::Found { points, gap }, _) => (points, gap),
        (_, [Some(on_a), Some(on_b)]) => ([on_a, on_b], 0.0),
        (SectionNearest::NoAnswer, _) => return Err(TackRefusal::NoNormal { tack: i }),
        (SectionNearest::OffSection, _) => return Err(TackRefusal::OffSection { tack: i }),
        (SectionNearest::Unsettled, _) => return Err(TackRefusal::GapUnsettled { tack: i }),
    };
    if gap > RADIUS {
        return Err(TackRefusal::Gap { tack: i, gap, bridges: RADIUS });
    }
    let normals = [normal(0, feet[0])?, normal(1, feet[1])?];
    let p = add(scale(feet[0], 0.5), scale(feet[1], 0.5));
    // across the joint: into the corner (both faces' normals point out of their parts, into it),
    // and square to that
    let [t, into] = affine::orthonormal_axes(t, add(normals[0], normals[1]))?;
    let side = affine::apply_point(&affine::rotation([0.0; 3], t, -FRAC_PI_2)?, into);
    let flat = [joint.faces[0].0.face_plane_normal(joint.faces[0].1)?.is_some(), joint.faces[1].0.face_plane_normal(joint.faces[1].1)?.is_some()];
    let at = Station { p, t, into, side, feet, normals, flat };
    let cuts = reaching(joint, &at, tol);
    let build = || domed(&at, &cuts, i, length, r, tol, quick);
    let body = match at.sizes(path.piece(s), &cuts, on, [length, r, gap], tol) {
        Some(sizes) => weld_repeat::body("tack", &sizes, &weld_repeat::frame([t, into, side], p), build)?,
        None => build()?,
    };
    Ok((body, gap))
}

/// Where a tack lies: its middle `p`, the joint's unit tangent `t` there, the way `into` the corner and
/// `side` square to both, and of each face the point nearest the other, the outward normal there and
/// whether it is flat.
#[derive(Clone, Copy)]
struct Station {
    p: [f64; 3],
    t: [f64; 3],
    into: [f64; 3],
    side: [f64; 3],
    feet: [[f64; 3]; 2],
    normals: [[f64; 3]; 2],
    flat: [bool; 2],
}

impl Station {
    /// Every number the tack's body comes from ([`domed`]) as read in its own frame: its `length`,
    /// radius and gap, the faces it lies between, and the parts cut from it (`cuts`) by their faces
    /// within its reach, where those run on alike along the joint's piece `curve` (`on`: the joint's
    /// point there). `None` where one does not: that tack is the only one of its shape.
    fn sizes(&self, curve: Option<&Curve>, cuts: &[&Body], on: [f64; 3], [length, r, gap]: [f64; 3], tol: f64) -> Option<Vec<f64>> {
        let read = |v: [f64; 3]| [self.t, self.into, self.side].map(|axis| affine::distance_along([0.0; 3], axis, v));
        let mut sizes = vec![length, r, gap];
        for k in 0..2 {
            sizes.extend(read(self.normals[k]));
            sizes.extend(read(sub(self.feet[k], self.p)));
            sizes.push(f64::from(u8::from(self.flat[k])));
        }
        if cuts.is_empty() {
            return Some(sizes);
        }
        let curve = curve?;
        sizes.extend(read(sub(on, self.p)));
        for &part in cuts {
            let near = part.faces_within(self.p.into(), r.max(length / 2.0) + tol).ok()?;
            if near.is_empty() || !near.iter().all(|&(face, _)| runs_along(part, face, curve, tol)) {
                return None;
            }
            // (a part by its address: the joint holds it where it is)
            sizes.extend([std::ptr::from_ref(part) as usize as f64, near.len() as f64]);
            sizes.extend(near.iter().map(|&(face, _)| face as f64));
        }
        Some(sizes)
    }
}

/// Whether the surface of record face `face` of `part` is the same all along `curve`: along a line a
/// plane it lies in or a cylinder about it; round an arc a plane square to its axis, or a cylinder or
/// cone about that axis.
fn runs_along(part: &Body, face: usize, curve: &Curve, tol: f64) -> bool {
    let (way, centre) = match *curve {
        Curve::Line { start, end } => (sub(end, start), None),
        Curve::Arc { center, axis, .. } => (axis, Some(center)),
        Curve::Nurbs { .. } => return false,
    };
    let Some(way) = affine::directed_unit(way) else { return false };
    let dot = |v: [f64; 3]| affine::distance_along([0.0; 3], way, v);
    let along = |v: [f64; 3]| dot(v).abs() >= 1.0 - SQUARE;
    // `q` on the arc's axis
    let on_axis = |q: [f64; 3]| {
        centre.is_none_or(|c| {
            let off = sub(q, c);
            len(sub(off, scale(way, dot(off)))) <= tol
        })
    };
    match face_surface(part, face) {
        Some(FaceSurface::Plane { normal, .. }) => {
            let n: [f64; 3] = normal.vec().into();
            if centre.is_some() { along(n) } else { dot(n).abs() <= SQUARE }
        }
        Some(FaceSurface::Cylinder { origin, axis, .. }) => along(axis.vec().into()) && on_axis(origin.into()),
        Some(FaceSurface::Cone { apex, axis, .. }) => centre.is_some() && along(axis.vec().into()) && on_axis(apex.into()),
        _ => false,
    }
}

/// The parts of `joint` a tack at `at` can reach into. The dome lies on the outer side of each flat
/// face's plane: a part lying wholly behind the plane of one of its joint faces cannot reach into it,
/// and is not cut (the cut across its face lying in the dome's side was the slow one). Its box first; a
/// box sticks out past a sloping face (a groove's bevel), so then a part of flat faces only by its
/// vertices, where such a part reaches farthest along any direction.
fn reaching<'a>(joint: &TackJoint<'a>, at: &Station, tol: f64) -> Vec<&'a Body> {
    let behind = |part: &Body| {
        let Ok(bounds) = part.exact_bounds() else { return false };
        let (lo, hi) = ([bounds.min.x, bounds.min.y, bounds.min.z], [bounds.max.x, bounds.max.y, bounds.max.z]);
        let planes: Vec<_> = (0..2).filter(|&k| at.flat[k] && std::ptr::eq(joint.faces[k].0, part)).map(|k| (at.feet[k], at.normals[k])).collect();
        let by_box = planes.iter().any(|&(on, n)| {
            // the box's corner farthest along the normal
            let corner = [0, 1, 2].map(|c| if n[c] >= 0.0 { hi[c] } else { lo[c] });
            affine::distance_along(on, n, corner) <= tol
        });
        by_box || (!planes.is_empty() && vertices_behind(part, &planes, tol))
    };
    both_parts(joint).into_iter().filter(|part| !behind(part)).collect()
}

/// The two parts of `joint`, or the one.
fn both_parts<'a>(joint: &TackJoint<'a>) -> Vec<&'a Body> {
    let [(a, _), (b, _)] = joint.faces;
    if std::ptr::eq(a, b) { vec![a] } else { vec![a, b] }
}

/// [`dome`]'s body at `at`, less the parts `cuts`.
fn domed(at: &Station, cuts: &[&Body], i: usize, length: f64, r: f64, tol: f64, quick: bool) -> Result<Body> {
    let Station { p, t, into, side, feet, normals, flat } = *at;
    // both flat planes hold the joint's line through `p`: no gap, or flush faces in one plane
    // across a gap
    let on_planes = (0..2).all(|k| affine::distance_along(feet[k], normals[k], p).abs() <= tol);
    let quick = if quick && on_planes && flat == [true, true] { wedge(p, t, normals, length / 2.0, r) } else { None };
    let body = match quick {
        Some(body) => body,
        None => {
            let mut body = ellipsoid(at, length, r)?;
            let dot = |a: [f64; 3], b: [f64; 3]| affine::distance_along([0.0; 3], a, b);
            if flat == [true, true] && normals.iter().all(|&n| dot(n, t).abs() <= SQUARE) {
                // both planes run along the joint (a groove's root gap keeps them off the dome's
                // axis, so no `wedge`): one boolean with the prism of the section between them,
                // where a cut per plane took 50-200 ms each
                let local = |v: [f64; 3]| [dot(v, into), dot(v, side)];
                let reach = 2.0 * r;
                let mut section = vec![[-reach, -reach], [reach, -reach], [reach, reach], [-reach, reach]];
                for (n, foot) in normals.into_iter().zip(feet) {
                    section = clip_to_half_plane(&section, local(n), local(sub(foot, p)), tol);
                }
                if section.len() < 3 {
                    return Err(TackRefusal::Buried { tack: i });
                }
                let v = |q: [f64; 2]| Vec2::new(q[0], q[1]);
                let segs = (0..section.len()).map(|k| Seg2::Line { a: v(section[k]), b: v(section[(k + 1) % section.len()]) }).collect();
                let frame = Frame { origin: Vec3::from(p), x: Vec3::from(into), y: Vec3::from(side) };
                body = intersect_prism(&body, &frame, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }, -length, length)?
                    .ok_or(TackRefusal::Buried { tack: i })?;
            } else {
                // the flat faces' planes before the parts (the same set either way): cut by one part
                // first, the dome has a face in that part's plane, where the other part's face often
                // lies too, and the second cut across the two took 10-25 times as long
                for ((n, foot), is_flat) in normals.into_iter().zip(feet).zip(flat) {
                    // a curved face's tangent plane would cut the dome off where the face curves away
                    if !is_flat {
                        continue;
                    }
                    // the flat face's plane; keep the side its outward normal points to
                    let plane = Plane::from_normal(foot.into(), n).ok_or(TackRefusal::Invalid("a face's plane the kernel cannot make"))?;
                    body = half_space(&body, &plane, true)?.0.ok_or(TackRefusal::Buried { tack: i })?;
                }
            }
            body
        }
    };
    less_parts(body, at, cuts, i, r)
}

/// Tack `i`'s `body` less the parts `cuts`: its piece in the corner.
fn less_parts(mut body: Body, at: &Station, cuts: &[&Body], i: usize, r: f64) -> Result<Body> {
    for part in cuts {
        body = solidcraft_kernel::boolean(&body, part, BoolOp::Cut)?.ok_or(TackRefusal::Buried { tack: i })?;
    }
    in_corner(body, at, i, r)
}

/// Whether `part`, all of whose faces are flat, lies within `tol` behind one of `planes` (a point
/// on it and its outward normal): all its vertices do. A body of flat faces has straight edges
/// only, so it reaches farthest along any direction at a vertex. False for a part with a face
/// that is not flat, no vertices, or a face or vertex the kernel cannot read.
fn vertices_behind(part: &Body, planes: &[([f64; 3], [f64; 3])], tol: f64) -> bool {
    let n = part.vertex_count();
    if n == 0 || !(0..part.face_count()).all(|f| matches!(part.face_plane_normal(f), Ok(Some(_)))) {
        return false;
    }
    let Some(points) = (0..n).map(|v| part.vertex_point(v).map(|p| [p.x, p.y, p.z])).collect::<Option<Vec<_>>>() else {
        return false;
    };
    planes.iter().any(|&(on, normal)| points.iter().all(|&p| affine::distance_along(on, normal, p) <= tol))
}

/// The convex polygon `section` (corners in order) cut to the side of the line through `on` that
/// `normal` points to. A corner on the line (within `tol`) is kept once, with no crossing made
/// beside it: across a gap at a square corner two of the corners lie on it but for rounding, and a
/// crossing 1e-16 from one was a side of no length, which the kernel refuses (B39-10).
fn clip_to_half_plane(section: &[[f64; 2]], normal: [f64; 2], on: [f64; 2], tol: f64) -> Vec<[f64; 2]> {
    let height = |q: [f64; 2]| {
        let h = normal[0] * (q[0] - on[0]) + normal[1] * (q[1] - on[1]);
        if h.abs() <= tol { 0.0 } else { h }
    };
    let mut out = Vec::new();
    for (k, &a) in section.iter().enumerate() {
        let b = section[(k + 1) % section.len()];
        let (ha, hb) = (height(a), height(b));
        if ha >= 0.0 {
            out.push(a);
        }
        if (ha > 0.0 && hb < 0.0) || (ha < 0.0 && hb > 0.0) {
            let f = ha / (ha - hb);
            out.push([a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1])]);
        }
    }
    out
}

/// How far from square to the joint (the cosine) a face's normal may be for [`wedge`] and [`domed`]'s prism.
pub(crate) const SQUARE: f64 = 1e-9;

/// [`dome`]'s ellipsoid centred at `p` (`half` along the unit `t`, `r` across) kept on the outer
/// side of the two flat faces' planes, built in one turn: both its radii across are `r`, so it is
/// the half ellipse `half` by `r` turned about the joint, and both planes hold the joint's line
/// (no gap, normals square to it), so the piece between them is that half ellipse turned through
/// the angle between the planes. `None` where that does not hold or the kernel refuses; the caller
/// then cuts the ellipsoid by the planes.
fn wedge(p: [f64; 3], t: [f64; 3], normals: [[f64; 3]; 2], half: f64, r: f64) -> Option<Body> {
    let dot = |a: [f64; 3], b: [f64; 3]| affine::distance_along([0.0; 3], a, b);
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let [n0, n1] = normals;
    if dot(n0, t).abs() > SQUARE || dot(n1, t).abs() > SQUARE {
        return None;
    }
    // the angle the two outer sides share
    let angle = PI - dot(n0, n1).clamp(-1.0, 1.0).det_acos();
    if angle <= SQUARE {
        return None;
    }
    // the turn starts in face 0's plane, on face 1's outer side, and turns towards face 0's normal
    // (a revolution turns towards its frame's normal, x across y)
    let c = cross(t, n0);
    let c = scale(c, 1.0 / len(c));
    let y = if dot(c, n1) >= 0.0 { c } else { scale(c, -1.0) };
    let x = if dot(cross(t, y), n0) >= 0.0 { t } else { scale(t, -1.0) };
    let (x, y) = (Vec3::from(x), Vec3::from(y));
    let v = Vec2::new;
    // a quarter ellipse is the rational quadratic on its box's corner, weight cos 45°
    let segs = vec![
        Seg2::Conic { a: v(half, 0.0), apex: v(half, r), b: v(0.0, r), w: FRAC_1_SQRT_2 },
        Seg2::Conic { a: v(0.0, r), apex: v(-half, r), b: v(-half, 0.0), w: FRAC_1_SQRT_2 },
        Seg2::Line { a: v(-half, 0.0), b: v(half, 0.0) },
    ];
    let frame = Frame { origin: Vec3::from(p), x, y };
    let mut made = revolve(&frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], Vec2::ZERO, v(1.0, 0.0), angle).ok()?;
    match (made.pop(), made.is_empty()) {
        (Some(body), true) => Some(body),
        _ => None,
    }
}

#[cfg(test)]
#[path = "weld_tack_tests.rs"]
mod tests;

fn ellipsoid(at: &Station, length: f64, r: f64) -> Result<Body> {
    let axis = |v: [f64; 3], k: f64| [v[0] * k, v[1] * k, v[2] * k, 0.0];
    let p = at.p;
    let place = [axis(at.t, length / 2.0), axis(at.into, r), axis(at.side, r), [p[0], p[1], p[2], 1.0]];
    Ok(profiles::ball([0.0; 3], 1.0, Some(&place))?)
}

fn in_corner(body: Body, at: &Station, i: usize, r: f64) -> Result<Body> {
    let lumps = body.lumps()?;
    if lumps.len() < 2 {
        return Ok(body);
    }
    let corner = add(at.p, scale(at.into, r / 2.0));
    for lump in lumps {
        if lump.classify_point(corner.into())? == PointClass::Inside {
            return Ok(lump);
        }
    }
    Err(TackRefusal::Buried { tack: i })
}

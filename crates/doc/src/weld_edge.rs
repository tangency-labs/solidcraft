//! Edge welds: the display body of one weld laid over the flush ends of plates standing side by
//! side ([`edge_weld`]), and where it sits on the plates the user picked ([`edge_weld_on`]) or along
//! a flush joint found between two plates ([`edge_weld_found`]).
//! Flanged butt and flanged corner joints are edge welds too (Q170; AWS A2.4 gives them the edge
//! weld symbol): the cap sits on the flange tips, the same build.
//!
//! SolidCraft's own, as [`crate::weld_spot`] is: every measurement and every body is a kernel call;
//! this module adds the weld's rules and sizes. The `weld.edge` command and its storage come with
//! #15131.
//!
//! # The geometry
//!
//! The path lies on the plates' end faces, along the joint, a line or a chain of lines and arcs as
//! a seam's ([`crate::weld_seam`]); `normal` points out of the end faces. Across the path the cap
//! spans the whole stack, from `across[0]` to `across[1]`, offsets to the path's left (about the
//! normal). A convex cap is a circular segment rising `height` in its middle (Q40; a new weld opens
//! at a quarter of the stack's width, Q169); a flush one is a mark [`FLUSH_MARK`] thick (Q169, as
//! the groove's seam mark). The section is extruded along a line and turned about an arc's centre;
//! at a corner of the path the section is turned about the corner on its outer side, so the cap
//! wraps round it. Display only: the parts are never changed.
//!
//! # Where it sits
//!
//! [`edge_weld_on`] reads the stack from the plates: each plate's end face must be flat and face the
//! same way as the first one's; a ray across the stack just below the ends, at the start of every
//! piece and at the path's end, reads where each plate lies; rays down at both sides of each
//! plate's width read where its end lies. The tolerances are the edge rows of
//! [`crate::weld_tolerance`] (Q190): within each the weld counts as perfect; past it the weld is
//! built where a sensible one exists, with a notice. Ends apart (one standing proud, or tilted):
//! the cap stands on the lowest end and fills the step, cut away where it would run into a plate,
//! while the step is less than the cap's height; a higher step is refused. A gap between plates is
//! bridged while it is less than the cap's height. Plates reaching into each other, ends leaning
//! and a stack whose width changes along the path (each piece takes the width at its start) give a
//! notice. Past the standard's own limit for a proud end the notice names it (Q135).

use std::f64::consts::FRAC_PI_2;

use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::bead::End;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, affine};

use crate::weld::WeldSettings;
use crate::weld_joints::{FoundJoint, JointKind};
use crate::weld_seam::{Laid, SeamNotice, SeamPiece, SeamRefusal, add, corners, lay, scale};
use crate::weld_spot::positive;
use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};

/// How thick a flush edge weld's mark is (Q169, the groove's seam mark, Q98).
pub const FLUSH_MARK: f64 = 0.2;

/// Why an edge weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EdgeRefusal {
    /// Input the weld cannot take: a size, point, normal or tolerance out of range, or sizes the
    /// model cannot hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The path is refused, in the seam's words.
    #[error(transparent)]
    Path(#[from] SeamRefusal),
    /// Fewer than two plates.
    #[error("an edge weld joins at least two plates")]
    OnePlate,
    /// The end face of plate `plate` is not flat.
    #[error("the end face of plate {plate} is not flat")]
    EndNotFlat { plate: usize },
    /// The end face of plate `plate` faces away from the first plate's (they cannot share a cap).
    #[error("the end face of plate {plate} faces away from the first plate's: the ends must lie side by side")]
    EndNotSquare { plate: usize },
    /// The ray across the stack does not cross plate `plate`: it does not stand beside the others
    /// at the path's start.
    #[error("plate {plate} does not stand beside the others where the edge weld starts")]
    NotAlongside { plate: usize },
    /// The plates' ends lie `step` apart: more than the cap's height can fill.
    #[error("the plates' ends lie {step} apart, more than the cap fills: weld it as a fillet, or trim the plates level")]
    EndsApart { step: f64 },
    /// Two plates stand `gap` apart: more than the cap bridges.
    #[error("two plates stand {gap} apart, more than the cap bridges: close the gap to at most {fits}")]
    GapTooWide { gap: f64, fits: f64 },
    /// An arc of the path turns tighter than the cap reaches across: the cap would cross its centre.
    #[error("arc {piece} of the edge weld turns tighter than the cap is wide")]
    ArcTighterThanCap { piece: usize },
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A curve call the kernel refused, in its words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, EdgeRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(EdgeRefusal::Invalid(why))
}

/// An edge weld's face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeFace {
    /// A circular segment rising `height` in its middle (the default, Q40).
    Convex { height: f64 },
    /// Flush with the ends: a mark [`FLUSH_MARK`] thick.
    Flush,
}

/// The cap height a new convex edge weld opens with: a quarter of the stack's width (Q169).
pub fn proposed_height(width: f64) -> f64 {
    width / 4.0
}

/// One edge weld.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeWeld {
    /// Where the path starts, on the plane the cap stands on.
    pub start: [f64; 3],
    /// The path, piece by piece, on that plane.
    pub path: Vec<SeamPiece>,
    /// The ends' normal, out of the plates (need not be unit).
    pub normal: [f64; 3],
    /// Where the cap's toes sit: offsets to the path's left about `normal`, `[lo, hi]` with `lo <
    /// hi`; one for the whole path, or one per piece (the stack read at each piece's start).
    pub across: Vec<[f64; 2]>,
    pub face: EdgeFace,
    /// The shapes of the weld's start end and last end (6c), as a fillet's: square, a 45-degree
    /// ramp as long as the cap is high, or rounded down within that height.
    pub ends: [End; 2],
}

/// Something about an edge weld the user should know, though it builds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeNotice {
    /// The path turns a corner (the seam's notice).
    Path(SeamNotice),
    /// The plates' ends lie `by` apart; the cap stands on the lowest and fills the step. `outside`
    /// names the standard whose limit the step passes.
    Step { by: f64, outside: Option<&'static str> },
    /// Two plates stand `by` apart; the cap bridges the gap.
    Gap { by: f64 },
    /// Two plates reach `by` into each other.
    Overlap { by: f64 },
    /// An end leans `degrees` off the first plate's; the cap meets each end where it is.
    Tilt { degrees: f64 },
    /// The stack's width changes by up to `by` along the path; each piece takes the width at its start.
    Drift { by: f64 },
}

/// An edge weld's body, and what the user should know about it.
#[derive(Debug)]
pub struct Edge {
    pub body: Body,
    pub notices: Vec<EdgeNotice>,
}

/// The body of `weld`.
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for a normal, offset or height that is not usable, and sizes the model
/// cannot hold; [`EdgeRefusal::Path`] for the path; [`EdgeRefusal::ArcTighterThanCap`] for an arc the
/// cap would cross the centre of. The errors of the kernel calls otherwise.
pub fn edge_weld(weld: &EdgeWeld) -> Result<Edge> {
    let n_pieces = weld.path.len();
    if !(weld.across.len() == 1 || weld.across.len() == n_pieces) {
        return bad("an edge weld needs one pair of toes, or one per piece of its path");
    }
    if !weld.across.iter().all(|&[lo, hi]| lo.is_finite() && hi.is_finite() && hi - lo > 0.0) {
        return bad("an edge weld whose toes are not finite or not apart");
    }
    let height = match weld.face {
        EdgeFace::Convex { height } if positive(height) => height,
        EdgeFace::Convex { .. } => return bad("an edge weld cap height that is not finite and positive"),
        EdgeFace::Flush => FLUSH_MARK,
    };
    if weld.normal == [0.0; 3] || !weld.normal.iter().all(|v| v.is_finite()) {
        return bad("an edge weld normal that is zero or not finite");
    }
    let tol = profiles::zone_tolerance()?;
    let [n, _] = affine::orthonormal_axes(weld.normal, [1.0, 0.0, 0.0])?;
    let laid = lay(weld.start, &weld.path, n, tol)?;
    let wide = weld.across.iter().fold(0.0_f64, |m, &[lo, hi]| m.max(lo.abs()).max(hi.abs()));
    let reach = laid.iter().map(Laid::reach).fold(0.0_f64, f64::max) + wide + height;
    if !reach.is_finite() || reach > profiles::MAX_COORD {
        return bad("an edge weld so large that it passes the model's size limit");
    }
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let convex = matches!(weld.face, EdgeFace::Convex { .. });
    let section = |i: usize| {
        let [lo, hi] = weld.across[if weld.across.len() == 1 { 0 } else { i }];
        Section { n, lo, hi, height, convex, tol }
    };

    let mut bodies = Vec::new();
    let last = n_pieces - 1;
    for (i, piece) in laid.iter().enumerate() {
        let (a, _) = piece.ends();
        let (t0, _) = piece.tangents();
        let sec = section(i);
        let s0 = affine::apply_point(&quarter, t0);
        if let Laid::Line { t, length, .. } = *piece {
            // the weld's own ends shaped where they are a line's (shortcut: an arc's end stays
            // square; every edge weld found today runs along one straight joint)
            let start = if i == 0 { weld.ends[0] } else { End::Square };
            let end = if i == last { weld.ends[1] } else { End::Square };
            bodies.extend(shaped_line(&sec, a, t, s0, length, [start, end])?);
            continue;
        }
        let Laid::Arc { c, axis, radius, sweep, .. } = *piece else { continue };
        let Some(profile) = sec.part_at(a, s0, Part::Whole)? else {
            return bad("an edge weld cap thinner than the zone tolerance");
        };
        // the centre lies to the left when turning left: the cap must not reach it
        let reaches = if axis == n { sec.hi } else { -sec.lo };
        if reaches >= radius - tol {
            return Err(EdgeRefusal::ArcTighterThanCap { piece: i });
        }
        bodies.push(profiles::revolve_curves(&profile, c, axis, sweep, true, None)?);
    }
    // at each corner, the section before it turned about the corner on its outer side
    let narrowest = weld.across.iter().fold(f64::INFINITY, |m, &[lo, hi]| m.min(hi - lo));
    let turns = corners(&laid, n, tol / narrowest)?;
    for notice in &turns {
        let SeamNotice::Corner { joint, angle } = *notice;
        let (_, b) = laid[joint - 1].ends();
        let (_, t1) = laid[joint - 1].tangents();
        // turning left (about n) the outer side is the right one, at negative offsets
        let (part, axis) = if angle > 0.0 { (Part::Right, n) } else { (Part::Left, scale(n, -1.0)) };
        if let Some(profile) = section(joint - 1).part_at(b, affine::apply_point(&quarter, t1), part)? {
            bodies.push(profiles::revolve_curves(&profile, b, axis, angle.abs(), true, None)?);
        }
    }
    let body = if bodies.len() == 1 { bodies.remove(0) } else { solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())? };
    Ok(Edge { body, notices: turns.into_iter().map(EdgeNotice::Path).collect() })
}

/// The cap along the line from `a` along unit `t`, `length` long (`s` the unit left of it), its
/// start and end shaped as `ends` say: a taper is the cap cut by a plane rising at 45 degrees
/// from the end's foot; a round end is the section `height` back from the end turned a quarter
/// over it, each height rounding down to the foot within that height.
/// (shortcut: on a line shorter than two cap heights each round end starts at the middle and
/// reaches past its end by the rest; upgrade if such short edge-weld lengths are wanted.)
fn shaped_line(sec: &Section, a: [f64; 3], t: [f64; 3], s: [f64; 3], length: f64, ends: [End; 2]) -> Result<Vec<Body>> {
    let round = |e: End| if matches!(e, End::Round) { sec.height.min(length / 2.0) } else { 0.0 };
    let [back0, back1] = ends.map(round);
    let from = add(a, scale(t, back0));
    let Some(profile) = sec.part_at(from, s, Part::Whole)? else {
        return bad("an edge weld cap thinner than the zone tolerance");
    };
    let mut body = profiles::extrude_curves(&profile, t, length - back0 - back1, true)?;
    let b = add(a, scale(t, length));
    for (end, foot, out) in [(ends[0], a, scale(t, -1.0)), (ends[1], b, t)] {
        if !matches!(end, End::Taper) {
            continue;
        }
        // the ramp: what lies past the plane through the foot, rising back at 45 degrees
        let normal = add(out, sec.n);
        let Some(plane) = solidcraft_kernel::api::Plane::from_normal(Vec3::from(foot), Vec3::from(normal)) else {
            return bad("an edge weld end with no direction");
        };
        body = solidcraft_kernel::half_space(&body, &plane, false)?.0.ok_or(EdgeRefusal::Invalid("an edge weld tapered away whole"))?;
    }
    let mut bodies = vec![body];
    // a round end: the section where the cap stops turned over towards the end, about the
    // line its foot lies on (turning n towards `out` is a turn about n × out)
    for (back, at, out) in [(back0, from, scale(t, -1.0)), (back1, add(a, scale(t, length - back1)), t)] {
        if back <= 0.0 {
            continue;
        }
        let Some(profile) = sec.part_at(at, s, Part::Whole)? else { continue };
        let axis = cross(sec.n, out);
        bodies.push(profiles::revolve_curves(&profile, at, axis, FRAC_PI_2, true, None)?);
    }
    Ok(bodies)
}

fn cross(u: [f64; 3], v: [f64; 3]) -> [f64; 3] {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

/// The cap's section: its toes at offsets `lo` and `hi`, `height` high, convex or a flat mark.
struct Section {
    n: [f64; 3],
    lo: f64,
    hi: f64,
    height: f64,
    convex: bool,
    tol: f64,
}

/// Which part of the section a profile takes: all of it, or its part on one side of the path.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Whole,
    /// At offsets from 0 up (the path's left).
    Left,
    /// At offsets up to 0 (the path's right).
    Right,
}

impl Section {
    /// The closed profile of `part` of the section at `at`, `s` the unit left of the path there;
    /// `None` where that side holds none of it.
    fn part_at(&self, at: [f64; 3], s: [f64; 3], part: Part) -> Result<Option<Vec<Curve>>> {
        let p = |o: f64, z: f64| add(add(at, scale(s, o)), scale(self.n, z));
        let (lo, hi) = match part {
            Part::Whole => (self.lo, self.hi),
            Part::Left => (self.lo.max(0.0), self.hi),
            Part::Right => (self.lo, self.hi.min(0.0)),
        };
        if hi - lo <= self.tol {
            return Ok(None);
        }
        if !self.convex {
            return Ok(Some(vec![
                line(p(lo, 0.0), p(hi, 0.0)),
                line(p(hi, 0.0), p(hi, self.height)),
                line(p(hi, self.height), p(lo, self.height)),
                line(p(lo, self.height), p(lo, 0.0)),
            ]));
        }
        let arc = curve::arc_through([p(self.lo, 0.0), p((self.lo + self.hi) / 2.0, self.height), p(self.hi, 0.0)])?;
        let whole = match part {
            Part::Whole => true,
            Part::Left => self.lo >= 0.0,
            Part::Right => self.hi <= 0.0,
        };
        if whole {
            let mut curves = profiles::curve_pieces(&arc, [0.0, 1.0])?;
            curves.push(line(p(self.hi, 0.0), p(self.lo, 0.0)));
            return Ok(Some(curves));
        }
        // the arc cut where the path's line, standing up along n, meets it
        let Some(cut) = curve::closest_to_ray(&arc, p(0.0, 0.0), self.n, self.tol)?.filter(|c| c.distance <= self.tol) else {
            return bad("an edge weld cap not met over its path");
        };
        let top = cut.point;
        let mut curves = Vec::new();
        if part == Part::Right {
            curves.extend(profiles::curve_pieces(&arc, [0.0, cut.parameter])?);
            curves.extend([line(top, p(0.0, 0.0)), line(p(0.0, 0.0), p(lo, 0.0))]);
        } else {
            curves.extend(profiles::curve_pieces(&arc, [cut.parameter, 1.0])?);
            curves.extend([line(p(hi, 0.0), p(0.0, 0.0)), line(p(0.0, 0.0), top)]);
        }
        Ok(Some(curves))
    }
}

/// One plate of an edge weld and the record face that is its end.
#[derive(Debug, Clone, Copy)]
pub struct EdgePlate<'a> {
    pub body: &'a Body,
    pub end: usize,
}

/// The edge weld along `path` from `start` on the end of `plates[0]`, over every plate listed (the
/// plates the user picked, by an edge or a face of each, Q171), with `face`; `None` opens a convex
/// cap at [`proposed_height`] of the stack's width at the start. The tolerances are the edge rows of
/// [`crate::weld_tolerance`] in `settings`' standard at `level`, with the user's own values (Q135,
/// Q190). `ends`: the shapes of the path's start end and last end ([`EdgeWeld::ends`]). The
/// plates are read, never changed.
///
/// The stack is read across the path at the start of every piece (each piece takes its own width)
/// and at the path's end; at each of those every gap between plates is checked and each plate's end
/// is read at both sides of its width, so an end that is tilted, stands proud or falls along the
/// path is met where it is. The cap stands on the lowest end met anywhere along the path.
///
/// # Errors
/// [`EdgeRefusal::OnePlate`], [`EdgeRefusal::EndNotFlat`], [`EdgeRefusal::EndNotSquare`] (an end
/// facing away from the first), [`EdgeRefusal::NotAlongside`], [`EdgeRefusal::EndsApart`] and
/// [`EdgeRefusal::GapTooWide`] where the plates do not take the weld; those of [`edge_weld`] for the
/// weld itself.
pub fn edge_weld_on(
    plates: &[EdgePlate],
    start: [f64; 3],
    path: &[SeamPiece],
    face: Option<EdgeFace>,
    ends: [End; 2],
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    if plates.len() < 2 {
        return Err(EdgeRefusal::OnePlate);
    }
    let tol = profiles::zone_tolerance()?;
    let Some(n) = plates[0].body.face_plane_normal(plates[0].end)? else {
        return Err(EdgeRefusal::EndNotFlat { plate: 0 });
    };
    let n = n.value;
    // each end's tilt against the first one's
    let mut tilt = 0.0_f64;
    for (i, p) in plates.iter().enumerate() {
        let Some(ni) = p.body.face_plane_normal(p.end)? else {
            return Err(EdgeRefusal::EndNotFlat { plate: i });
        };
        let cos = affine::distance_along([0.0; 3], n, ni.value);
        if cos <= 0.0 {
            return Err(EdgeRefusal::EndNotSquare { plate: i });
        }
        tilt = tilt.max(cos.min(1.0).acos().to_degrees());
    }
    let laid = lay(start, path, n, tol)?;
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let mut far = 1.0;
    for p in plates {
        let b = p.body.exact_bounds()?;
        far += (b.max.x - b.min.x) + (b.max.y - b.min.y) + (b.max.z - b.min.z);
    }
    let left = |t: [f64; 3]| affine::apply_point(&quarter, t);

    // the stack at the path's start: where each plate lies across, and where its end lies along n.
    // A first look just below the start finds the plates and the highest end; the stack is then
    // read below that by the cap's height (a plate whose end dips lower is refused as a step), and
    // each end is read at both sides of its plate's width.
    let s0 = left(laid[0].tangents().0);
    let levels = |at: [f64; 3], s: [f64; 3], spans: &[(f64, f64)]| -> Result<(f64, f64)> {
        let (mut top, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
        for (i, (p, &(lo, hi))) in plates.iter().zip(spans).enumerate() {
            let inset = ((hi - lo) / 100.0).min(0.01);
            for o in [lo + inset, hi - inset] {
                let from = add(add(at, scale(s, o)), scale(n, far));
                let Some(hit) = p.body.face_hits_by_ray(from, scale(n, -1.0))?.into_iter().next() else {
                    return Err(EdgeRefusal::NotAlongside { plate: i });
                };
                top = top.max(far - hit.distance);
                low = low.min(far - hit.distance);
            }
        }
        Ok((top, low))
    };
    let across_of = |sp: &[(f64, f64)]| [sp.iter().fold(f64::INFINITY, |m, s| m.min(s.0)), sp.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s.1))];
    let first_look = stack_at(plates, start, s0, n, far, tol, 10.0 * tol)?;
    let (top0, _) = levels(start, s0, &first_look)?;
    let rough = across_of(&first_look);
    let reads = match face {
        Some(EdgeFace::Convex { height }) => height,
        Some(EdgeFace::Flush) => 10.0 * tol,
        None => proposed_height(rough[1] - rough[0]),
    };
    // below the path's plane by this much, the stack is read at the highest end less the cap
    let depth = (reads - top0).max(10.0 * tol);

    // the stack at the path's start, at each further piece's start and at the path's end: where
    // each plate lies across (each piece takes its own width) and where its end lies along n
    let mut stations = vec![(start, s0)];
    for (i, piece) in laid.iter().enumerate() {
        let (a, b) = piece.ends();
        let (t0, t1) = piece.tangents();
        if i > 0 {
            stations.push((a, left(t0)));
        }
        stations.push((b, left(t1)));
    }
    let (mut top, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    let (mut gap, mut overlap) = (f64::NEG_INFINITY, 0.0_f64);
    let mut thinnest = f64::INFINITY;
    let mut reads_across = Vec::with_capacity(stations.len());
    for &(at, s) in &stations {
        let spans = stack_at(plates, at, s, n, far, tol, depth)?;
        let (t, l) = levels(at, s, &spans)?;
        top = top.max(t);
        low = low.min(l);
        thinnest = spans.iter().fold(thinnest, |m, s| m.min(s.1 - s.0));
        let mut sorted = spans.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in sorted.windows(2) {
            gap = gap.max(pair[1].0 - pair[0].1);
            overlap = overlap.max(pair[0].1 - pair[1].0);
        }
        reads_across.push(across_of(&spans));
    }
    let first = reads_across[0];
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(first[1] - first[0]) });
    let fills = match face {
        EdgeFace::Convex { height } => height,
        EdgeFace::Flush => 0.0,
    };
    let sizes = Sizes { t: thinnest, reach: Some(fills), ..Sizes::default() };
    let band = |d: Deviation| settings.tolerance(Joint::Edge, d, sizes, level);
    let silent = |d: Deviation| band(d).map_or(tol, |b| b.silent.max(tol));

    let mut notices = Vec::new();
    if gap > silent(Deviation::Gap) {
        if gap >= fills {
            return Err(EdgeRefusal::GapTooWide { gap, fits: fills });
        }
        notices.push(EdgeNotice::Gap { by: gap });
    }
    if overlap > silent(Deviation::Overlap) {
        notices.push(EdgeNotice::Overlap { by: overlap });
    }
    if tilt > band(Deviation::Tilt).map_or(0.0, |b| b.silent) {
        notices.push(EdgeNotice::Tilt { degrees: tilt });
    }
    let step = top - low;
    let base = if step <= silent(Deviation::Misalignment) {
        top
    } else if step < fills {
        let outside = band(Deviation::Misalignment).filter(|b| b.outside.is_some_and(|o| step > o)).map(|b| b.source);
        notices.push(EdgeNotice::Step { by: step, outside });
        low
    } else {
        return Err(EdgeRefusal::EndsApart { step });
    };

    // the stations run start, end of piece 0, start of piece 1, its end, …: piece i starts at 2 i
    // a width asked for (w): the cap that wide about the middle of the two ends, no wider than
    // they are together
    let across: Vec<[f64; 2]> = (0..laid.len())
        .map(|i| {
            let [lo, hi] = reads_across[2 * i];
            match settings.size.get("w").copied().filter(|w| *w > 0.0 && *w < hi - lo) {
                Some(w) => [(lo + hi - w) / 2.0, (lo + hi + w) / 2.0],
                None => [lo, hi],
            }
        })
        .collect();
    let mut drift = 0.0_f64;
    for pair in reads_across.windows(2) {
        drift = drift.max((pair[1][0] - pair[0][0]).abs()).max((pair[1][1] - pair[0][1]).abs());
    }
    if drift > silent(Deviation::Drift) {
        notices.push(EdgeNotice::Drift { by: drift });
    }

    let lift = scale(n, base);
    let weld = EdgeWeld { start: add(start, lift), path: path.iter().map(|p| moved(p, lift)).collect(), normal: n, across, face, ends };
    let mut edge = edge_weld(&weld)?;
    // the cap stands on the lowest end: cut away where it runs into a plate's end above it
    if top - base > tol {
        for p in plates {
            edge.body = solidcraft_kernel::boolean(&edge.body, p.body, BoolOp::Cut)?.ok_or(EdgeRefusal::Invalid("an edge weld cut away whole"))?;
        }
    }
    edge.notices.extend(notices);
    Ok(edge)
}

/// The edge weld along a flush joint [`find_joints`](crate::weld_joints::find_joints) found between
/// `parts` (given in the same order): the plates' ends are the joint's two flush faces, the path its
/// straight run, `ends` its start's and its last end's shapes; as [`edge_weld_on`] otherwise.
///
/// # Errors
/// [`EdgeRefusal::Invalid`] for an inside corner (a fillet's joint, not an edge weld's) or a joint
/// naming a part other than the two given; those of [`edge_weld_on`] otherwise.
pub fn edge_weld_found(
    parts: [&Body; 2],
    joint: &FoundJoint,
    face: Option<EdgeFace>,
    ends: [End; 2],
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    if joint.kind != JointKind::Flush {
        return Err(EdgeRefusal::Invalid("an edge weld needs a flush joint: the plates' ends side by side"));
    }
    let [a, b] = joint.faces;
    let (Some(&pa), Some(&pb)) = (parts.get(a.part), parts.get(b.part)) else {
        return Err(EdgeRefusal::Invalid("a found joint names a part other than the two given"));
    };
    let plates = [EdgePlate { body: pa, end: a.face }, EdgePlate { body: pb, end: b.face }];
    let [start, end] = joint.path;
    edge_weld_on(&plates, start, &[SeamPiece::Line { to: end }], face, ends, settings, level)
}

/// Where each of `plates` lies across the path at `at` (offsets along `s`, the path's left there):
/// one ray across, `depth` below the path's plane, from beyond every plate; deeper where a plate's
/// end lies lower than the ray, down to `far`.
fn stack_at(plates: &[EdgePlate], at: [f64; 3], s: [f64; 3], n: [f64; 3], far: f64, tol: f64, depth: f64) -> Result<Vec<(f64, f64)>> {
    let mut depth = depth;
    loop {
        let q = add(at, scale(n, -depth));
        let from = add(q, scale(s, -far));
        let mut spans = Vec::new();
        let mut missing = None;
        for (i, p) in plates.iter().enumerate() {
            let offsets: Vec<f64> = p.body.face_hits_by_ray(from, s)?.iter().map(|h| h.distance - far).collect();
            let lo = offsets.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = offsets.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if hi - lo > tol {
                spans.push((lo, hi));
            } else if missing.is_none() {
                missing = Some(i);
            }
        }
        match missing {
            None => return Ok(spans),
            Some(plate) if depth * 4.0 > far => return Err(EdgeRefusal::NotAlongside { plate }),
            Some(_) => depth *= 4.0,
        }
    }
}

/// `piece` moved by `by`.
fn moved(piece: &SeamPiece, by: [f64; 3]) -> SeamPiece {
    match *piece {
        SeamPiece::Line { to } => SeamPiece::Line { to: add(to, by) },
        SeamPiece::Arc { center, to, turn } => SeamPiece::Arc { center: add(center, by), to: add(to, by), turn },
    }
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// How near the ends of two runs of an edge weld lie where the runs meet (mm).
const MEET: f64 = 0.05;

/// One run of an edge weld laid along a flush joint, for [`edge_welds_joined`]: its weld, the
/// run's two ends (the joint's path) and the way out of the plates' ends there (the joint's
/// `air`).
#[derive(Debug)]
pub struct EdgeRun {
    pub edge: Edge,
    pub path: [[f64; 3]; 2],
    pub normal: [f64; 3],
}

/// For each of the runs `paths` (their two ends), whether its start and its end are free: no
/// other run starts or ends there. An end shape belongs at a weld's free ends only; runs with no
/// free end close a loop (all around).
pub fn free_ends(paths: &[[[f64; 3]; 2]]) -> Vec<[bool; 2]> {
    let met = |i: usize, p: [f64; 3]| paths.iter().enumerate().any(|(j, q)| j != i && q.iter().any(|e| apart(*e, p) <= MEET));
    paths.iter().enumerate().map(|(i, p)| [!met(i, p[0]), !met(i, p[1])]).collect()
}

/// How far `a` is from `b`.
fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    crate::weld_seam::len(crate::weld_seam::sub(a, b))
}

/// How two runs of an edge weld meet at an end they share.
enum Meeting {
    /// Not as one weld: they stay two.
    Apart,
    /// In line, or in an inside corner where each cap runs into the other: joined as they are.
    Touching,
    /// Over the plates' corner: joined by the cap's section turned about it.
    Turned(Body),
}

/// The welds of `runs`, those that meet end to end joined into one weld that runs round the
/// plates' corner (the top of two plates standing face to face, then down their side): there the
/// one cap's end is turned about the corner over to the other cap's, and the caps and the turn
/// are one body. Runs that go on in line are joined as they are. A run that meets no other, or
/// whose corner is not turned or joined by the kernel, stays a weld of its own. Each weld comes
/// with whether it closes a loop: it runs all around and has no free end.
///
/// A cap is joined where it ends square at the shared point: give a run square ends where
/// [`free_ends`] says it goes on.
///
/// # Errors
/// The errors of the kernel calls that read the caps.
pub fn edge_welds_joined(runs: Vec<EdgeRun>) -> Result<Vec<(Edge, bool)>> {
    let n = runs.len();
    // each run's group (named by the first run in it), its ends that go on into another run,
    // and the turns, each with a run of its group
    let mut group: Vec<usize> = (0..n).collect();
    let mut joined = vec![[false; 2]; n];
    let mut turns: Vec<(usize, Body)> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            for (ei, ej) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                if joined[i][ei] || joined[j][ej] || apart(runs[i].path[ei], runs[j].path[ej]) > MEET {
                    continue;
                }
                match meeting(&runs[i], ei, &runs[j], ej)? {
                    Meeting::Apart => continue,
                    Meeting::Touching => {}
                    Meeting::Turned(turn) => turns.push((i, turn)),
                }
                joined[i][ei] = true;
                joined[j][ej] = true;
                let (keep, gone) = (group[i].min(group[j]), group[i].max(group[j]));
                for g in &mut group {
                    if *g == gone {
                        *g = keep;
                    }
                }
            }
        }
    }
    let mut edges: Vec<Option<Edge>> = runs.into_iter().map(|r| Some(r.edge)).collect();
    let mut out = Vec::new();
    for (g, &first) in group.iter().enumerate() {
        if first != g {
            continue;
        }
        let members: Vec<usize> = (0..n).filter(|&i| group[i] == g).collect();
        let welds: Vec<Edge> = members.iter().filter_map(|&i| edges.get_mut(i).and_then(Option::take)).collect();
        let (mine, rest): (Vec<(usize, Body)>, Vec<(usize, Body)>) = turns.into_iter().partition(|(i, _)| group[*i] == g);
        turns = rest;
        if welds.len() < 2 {
            out.extend(welds.into_iter().map(|e| (e, false)));
            continue;
        }
        let closed = members.iter().all(|&i| joined[i] == [true, true]);
        let bodies: Vec<&Body> = welds.iter().map(|e| &e.body).chain(mine.iter().map(|(_, turn)| turn)).collect();
        match solidcraft_kernel::union_all(&bodies) {
            Ok(body) => out.push((Edge { body, notices: welds.into_iter().flat_map(|e| e.notices).collect() }, closed)),
            // the kernel does not join them: each is shown as it is, the turns between them
            Err(_) => {
                out.extend(welds.into_iter().map(|e| (e, false)));
                out.extend(mine.into_iter().map(|(_, body)| (Edge { body, notices: Vec::new() }, false)));
            }
        }
    }
    Ok(out)
}

/// How run `a`'s end `ea` and run `b`'s end `eb`, at one point, meet.
fn meeting(a: &EdgeRun, ea: usize, b: &EdgeRun, eb: usize) -> Result<Meeting> {
    // unit directions with a dot product past this run the same way
    const SAME: f64 = 0.9999;
    // and with one this near zero are square to each other
    const SQUARE: f64 = 1e-3;
    let dot = |u: [f64; 3], v: [f64; 3]| affine::distance_along([0.0; 3], u, v);
    let at = a.path[ea];
    // each cap's own way up, how far its foot lies off the run, and the way out of its end
    let (Some((na, lift)), Some((nb, _))) = (foot(&a.edge.body, a.normal, at)?, foot(&b.edge.body, b.normal, at)?) else {
        return Ok(Meeting::Apart);
    };
    let [_, out_a] = affine::orthonormal_axes(na, crate::weld_seam::sub(at, a.path[1 - ea]))?;
    let [_, out_b] = affine::orthonormal_axes(nb, crate::weld_seam::sub(b.path[eb], b.path[1 - eb]))?;
    // both caps end square at the point (an end shaped back from it does not reach the other)
    let (Some(end_a), Some(_)) = (end_face(&a.edge.body, out_a, at)?, end_face(&b.edge.body, out_b, at)?) else {
        return Ok(Meeting::Apart);
    };
    if dot(na, nb) > SAME {
        // on the same end faces: one weld only where the runs go on in line
        return Ok(if dot(out_a, out_b) < -SAME { Meeting::Touching } else { Meeting::Apart });
    }
    let (over_a, over_b) = (dot(nb, out_a), dot(na, out_b));
    if over_a < -SQUARE && over_b < -SQUARE {
        // an inside corner: each cap runs into the other
        return Ok(Meeting::Touching);
    }
    // an outside corner, the cap standing on the plates' ends there: else no turn
    let outside = over_a > SQUARE && over_b > SQUARE;
    if !outside || lift.abs() > MEET {
        return Ok(Meeting::Apart);
    }
    // over the plates' corner: the cap's end turned about the line its foot lies on there, from
    // its own way up over to the other cap's
    let cross = |u: [f64; 3], v: [f64; 3]| [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let (turn, along) = (cross(na, nb), cross(na, out_a));
    let (sine, side) = (crate::weld_seam::len(turn), dot(along, turn));
    if side.abs() < SAME * sine {
        // the two ends lean: no turn about the foot takes the one cap over to the other
        return Ok(Meeting::Apart);
    }
    let axis = if side > 0.0 { along } else { scale(along, -1.0) };
    let angle = sine.atan2(dot(na, nb));
    let Some(profile) = outline(&a.edge.body, end_a)? else {
        return Ok(Meeting::Apart);
    };
    // (a turn the kernel does not make: the two runs stay as they are)
    Ok(profiles::revolve_curves(&profile, add(at, scale(na, lift)), axis, angle, true, None).map_or(Meeting::Apart, Meeting::Turned))
}

/// The way the cap `cap` stands up off the plates' ends (unit) and how far its foot lies from
/// `at` along it: read from its lowest flat face that looks back along `normal`. None: it has no
/// such face.
fn foot(cap: &Body, normal: [f64; 3], at: [f64; 3]) -> Result<Option<([f64; 3], f64)>> {
    let mut found: Option<([f64; 3], f64)> = None;
    for f in 0..cap.face_count() {
        let Some(m) = cap.face_plane_normal(f)? else { continue };
        let up = scale(m.value, -1.0);
        if affine::distance_along([0.0; 3], normal, up) < 0.999 * crate::weld_seam::len(normal) {
            continue;
        }
        let Some(l) = cap.face_square_level(f, up.into(), at.into())? else { continue };
        if found.is_none_or(|(_, low)| l.level < low) {
            found = Some((up, l.level));
        }
    }
    Ok(found)
}

/// The flat face of `cap` square to `out` through `at`: where the cap ends there. None: it has
/// none (its end is shaped, or lies back from the point).
fn end_face(cap: &Body, out: [f64; 3], at: [f64; 3]) -> Result<Option<usize>> {
    for f in 0..cap.face_count() {
        if let Some(l) = cap.face_square_level(f, out.into(), at.into())?
            && l.level.abs() <= MEET
        {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// The outline of record face `face` of `body` as profile curves, in its loop's order. None: the
/// face is not bounded by one loop of edges.
fn outline(body: &Body, face: usize) -> Result<Option<Vec<Curve>>> {
    let record = body.record();
    let Some(f) = record.faces.get(face) else { return Ok(None) };
    let [solidcore_record::brep::Loop::Edges { edges }] = &f.loops[..] else { return Ok(None) };
    let mut out = Vec::new();
    for used in edges {
        let Some(edge) = record.edges.get(used.edge as usize) else { return Ok(None) };
        out.extend(profiles::curve_pieces(edge.nurbs.as_ref().unwrap_or(&edge.curve), edge.interval)?);
    }
    Ok(Some(out))
}

#[cfg(test)]
#[path = "weld_edge_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

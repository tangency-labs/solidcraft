//! Fusion spot and fusion seam welds on lapped sheets: arc, laser or electron beam welds made
//! through the top sheet into the one under it ([`fusion_weld`]). A fusion spot is one point; a
//! fusion seam runs along a path of lines and arcs, as a resistance seam does
//! ([`crate::weld_seam`]). Where they sit is a spot site ([`crate::weld_spot::spot_site`]) of the
//! weld's width, or a fusion seam site ([`fusion_seam_site`]).
//!
//! SolidCraft's own, as the spot and the seam are: every body comes from the kernel interface; this module adds the
//! weld's rules and sizes. The commands and their storage come with #15131.
//!
//! # The geometry
//!
//! Two sheets: the weld is made from the first sheet's outer face (the picked one), through the
//! first sheet and `depth` of the second (a fraction of its thickness; at 1 it melts through).
//! Of three sheets or more it goes through all but the last, and `depth` is the last one's.
//! `normal` points from the first sheet into the second. Of the weld's width `w` at the top face:
//!
//! - **the cap** stands `0.08 w` off the top face, a sphere's cap `w` across;
//! - **the fusion zone** runs from the top face down to its depth: [`FusionShape::Straight`]
//!   `0.7 w` across all the way, [`FusionShape::Tapered`] from `w` at the top to `0.35 w` at its
//!   bottom (a laser or electron beam's keyhole);
//! - **the root**, only when it melts through, stands `0.05 w` off the second sheet's outer face,
//!   `1.2` times the zone's bottom width across.
//!
//! These are display proportions, as spot look A's are. A fusion seam is the same cross-section
//! along its path: extruded along a line, turned about an arc's centre, half the spot's own bodies
//! at each end and a corner's outer side, each kind of body united into one, so the ends and a
//! corner come out round. Display only:
//! the parts are never changed, and nothing here is volume or mass.

use crate::weld_seam::{SeamFound, seam_site_as_found};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use cad_geom::round_dome;
use cad_geom::slant::{self, Slant};
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, PointClass, affine, boolean, transform_matrix};

use crate::weld_repeat;
use crate::weld_rolled::{Round, cross};
use crate::weld_build::TOUCH;
use crate::weld_seam::{Laid, SeamNotice, SeamPiece, SeamRefusal, SeamSite, add, corners, lay, scale, seam_site_curved, site, sub};
use crate::weld_spot::{SpotPiece, SpotRefusal, SpotSheet, SpotSide, SpotSite, SpotZone, check_sheets, positive};

/// Why a fusion weld is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FusionRefusal {
    /// Input the weld cannot take: a width, depth, point, normal or stack out of range, or sizes
    /// the model cannot hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The seam's path is refused, in the seam's words.
    #[error(transparent)]
    Path(#[from] SeamRefusal),
    /// Arc `piece` of the path turns tighter than the weld is wide. `fits` is the largest width
    /// it takes.
    #[error("arc {piece} of the fusion seam turns tighter than the seam is wide; at most {} fits", crate::weld_spot::hundredth(.fits))]
    ArcTighterThanSeam { piece: usize, fits: f64 },
    /// Inside a round sheet the face rises over the cap of a weld this wide. `fits` is the widest it takes.
    #[error("the fusion weld is too wide for the hollow of its sheet: its cap would not stand off it; at most {} fits", crate::weld_spot::hundredth(.fits))]
    TooWideForHollow { fits: f64 },
    /// A profile call the kernel refused, in the kernel's words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
    /// A curve call refused, in the kernel's words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
}

type Result<T> = std::result::Result<T, FusionRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(FusionRefusal::Invalid(why))
}

/// The fusion zone's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FusionShape {
    /// As wide all the way down: an arc weld's.
    Straight,
    /// Narrowing with depth: a laser or electron beam weld's keyhole.
    Tapered,
}

impl FusionShape {
    /// The zone's half widths for a weld `w` wide: at the top face and at its bottom.
    #[must_use]
    pub fn zone_radii(self, w: f64) -> (f64, f64) {
        match self {
            Self::Straight => (0.35 * w, 0.35 * w),
            Self::Tapered => (0.5 * w, 0.175 * w),
        }
    }
}

/// The share of the widest seam a hollow takes that one is drawn at there, as a leg or a face past what fits
/// is: right at that width its cap would not stand off the sheet.
const UNDER: f64 = 0.98;

/// The widest weld drawn in a hollow of radius `r`. The face, `a` across, rises to the cap's height k a (0.08 to
/// 0.5 of the width, [`checked`]) where r - root(r^2 - a^2) = k a: a = 2 k r / (1 + k^2).
fn fits_hollow(r: f64) -> f64 {
    const K: f64 = 0.08 / 0.5;
    UNDER * 4.0 * K * r / (1.0 + K * K)
}

/// Refuses `weld` in a hollow of radius `r` whose face rises over its cap.
fn in_hollow(weld: &FusionWeld, r: f64) -> Result<()> {
    let fits = fits_hollow(r);
    // (the width that fits, worked out again, may differ in its last digit)
    if weld.width > fits * (1.0 + 1e-9) { Err(FusionRefusal::TooWideForHollow { fits }) } else { Ok(()) }
}

/// The widest fusion weld the face `face` of `body` takes at `at`, where that is the hollow of a round sheet:
/// one asked wider is laid as wide as this. `None` on any other face.
pub(crate) fn widest_in_hollow(body: &Body, face: usize, at: [f64; 3]) -> Option<f64> {
    let out = body.face_normal_at(face, at.into()).ok().flatten()?;
    let into = scale([out.x, out.y, out.z], -1.0);
    let round = Round::at(body, face, at, into, profiles::zone_tolerance().ok()?)?;
    round.outward(into).then(|| fits_hollow(round.radius))
}

/// How deep a new fusion weld reaches into the second sheet, as a fraction of its thickness.
pub const DEPTH: f64 = 0.5;

/// One fusion weld: a spot (no path) or a seam.
#[derive(Debug, Clone, PartialEq)]
pub struct FusionWeld {
    /// The spot, or where the seam's path starts: on the faying face between the two sheets.
    pub start: [f64; 3],
    /// The seam's path, piece by piece, on that face; empty for a spot.
    pub path: Vec<SeamPiece>,
    /// That face's normal, from the first sheet (the one the weld is made from) into the second
    /// (need not be unit).
    pub normal: [f64; 3],
    /// The sheets' thicknesses, the first one first.
    pub thicknesses: Vec<f64>,
    /// The weld's width at the top face.
    pub width: f64,
    pub shape: FusionShape,
    /// How deep it reaches into the second sheet, as a fraction of its thickness: `0 < depth <=
    /// 1`; at 1 it melts through.
    pub depth: f64,
}

/// A fusion weld's bodies, and what the user should know about its path.
#[derive(Debug)]
pub struct Fusion {
    pub pieces: Vec<SpotPiece>,
    pub notices: Vec<SeamNotice>,
}

/// The weld's sizes along the line through it, from the first sheet's outer face (`z = -t1`)
/// through the faying face (`z = 0`) to the last sheet's outer face (`z = t2`).
struct Sizes {
    /// Where the zone's top and the cap's rim lie: both on the first sheet's outer face, where that is flat.
    top: f64,
    rim: f64,
    t1: f64,
    t2: f64,
    /// The cap: its radius and height.
    cap: (f64, f64),
    /// The zone: its radius at the top face and at its bottom, and the bottom's height.
    zone: (f64, f64, f64),
    /// The root, if it melts through: its radius and height.
    root: Option<(f64, f64)>,
}

/// The bodies of `weld`.
///
/// # Errors
/// [`FusionRefusal::Invalid`] for a start, normal or path point that is not finite, a zero normal,
/// fewer than two sheets, a thickness or width that is not finite and positive, a depth outside
/// `0 < depth <= 1`, and sizes the model cannot hold; [`FusionRefusal::Path`] for a path the seam
/// refuses; [`FusionRefusal::ArcTighterThanSeam`] for an arc tighter than the weld. The errors of
/// the ops calls otherwise.
pub fn fusion_weld(weld: &FusionWeld) -> Result<Fusion> {
    let Some((at, end)) = straight(weld) else { return built(weld) };
    let tapered = f64::from(u8::from(weld.shape == FusionShape::Tapered));
    let sizes = [&weld.thicknesses[..], &end, &[weld.width, weld.depth, tapered]].concat();
    // (a spot or a straight run turns no corner: nothing to tell)
    Ok(Fusion { pieces: weld_repeat::pieces("fusion", &sizes, &at, || built(weld).map(|f| f.pieces))?, notices: Vec::new() })
}

/// The frame of a spot, or of a seam of one straight piece (at its start, x along it, z the normal),
/// and the seam's end in it: what [`fusion_weld`]'s bodies depend on besides the sizes. `None` for any
/// other path.
fn straight(weld: &FusionWeld) -> Option<(affine::Matrix, [f64; 3])> {
    let way = match weld.path[..] {
        [] => [0.0; 3],
        [SeamPiece::Line { to }] => sub(to, weld.start),
        _ => return None,
    };
    let [n, x] = affine::orthonormal_axes(weld.normal, if weld.path.is_empty() { [1.0, 0.0, 0.0] } else { way }).ok()?;
    let axes = [x, affine::apply_point(&affine::rotation([0.0; 3], n, FRAC_PI_2).ok()?, x), n];
    Some((weld_repeat::frame(axes, weld.start), axes.map(|axis| affine::distance_along([0.0; 3], axis, way))))
}

/// [`fusion_weld`], every body built.
fn built(weld: &FusionWeld) -> Result<Fusion> {
    let (t1, t2) = check_sheets(&weld.thicknesses)
        .map_err(|_| FusionRefusal::Invalid("fewer than two sheets, or a thickness that is not finite and positive"))?;
    // the sheets between the first and the last, melted through
    let between: f64 = weld.thicknesses.iter().skip(1).rev().skip(1).sum();
    if !positive(weld.width) {
        return bad("a fusion weld width that is not finite and positive");
    }
    if !(weld.depth > 0.0 && weld.depth <= 1.0) {
        return bad("a fusion weld depth outside 0 < depth <= 1");
    }
    if weld.normal == [0.0; 3] || !weld.normal.iter().chain(&weld.start).all(|v| v.is_finite()) {
        return bad("a fusion weld normal that is zero, or a start or normal that is not finite");
    }
    let w = weld.width;
    let (top, bottom) = weld.shape.zone_radii(w);
    let through = weld.depth >= 1.0;
    let sizes = Sizes {
        top: -t1,
        rim: -t1,
        t1,
        t2: between + last,
        cap: (0.5 * w, 0.08 * w),
        zone: (top, bottom, between + weld.depth * last),
        root: through.then_some((1.2 * bottom, 0.05 * w)),
    };
    if [sizes.cap.1, bottom, 0.05 * w].iter().any(|&l| l < tol) {
        return bad("a fusion weld so small that a piece of it is thinner than the zone tolerance");
    }
    Ok(sizes)
}

/// [`fusion_weld`], every body built.
fn built(weld: &FusionWeld) -> Result<Fusion> {
    let tol = profiles::zone_tolerance()?;
    swept(weld, &checked(weld, tol)?, tol)
}

/// The bodies of `weld`, of `sizes`, at its spot or along its path.
fn swept(weld: &FusionWeld, sizes: &Sizes, tol: f64) -> Result<Fusion> {
    let (w, t1, t2, (top, _, _)) = (weld.width, sizes.t1, sizes.t2, sizes.zone);
    let [n, x] = affine::orthonormal_axes(weld.normal, [1.0, 0.0, 0.0])?;
    let laid = if weld.path.is_empty() { Vec::new() } else { lay(weld.start, &weld.path, n, tol)? };
    let reach = laid.iter().map(Laid::reach).fold(weld.start.iter().fold(0.0_f64, |m, c| m.max(c.abs())), f64::max) + w + t1 + t2;
    if !reach.is_finite() || reach > profiles::MAX_COORD {
        return bad("a fusion weld so large that it passes the model's size limit");
    }
    let widest = sizes.cap.0.max(top).max(sizes.root.map_or(0.0, |r| r.0));
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let left = |t: [f64; 3]| affine::apply_point(&quarter, t);
    let notices = if laid.is_empty() { Vec::new() } else { corners(&laid, n, tol / w)? };
    // the round at each joint, as (where, from which side, about which axis, how far): a spot a
    // whole turn; a seam's start a half turn behind it, its end a half turn ahead, a corner only
    // its outer side, as the resistance seam's nugget (each meets the swept pieces face to face:
    // a whole turn overlapping them touches their sides along a line, which the kernel's union
    // can fail on)
    let mut joints: Vec<([f64; 3], [f64; 3], [f64; 3], f64)> = Vec::new();
    match (laid.first(), laid.last()) {
        (Some(first), Some(last)) => {
            joints.push((first.ends().0, left(first.tangents().0), n, PI));
            joints.push((last.ends().1, scale(left(last.tangents().1), -1.0), n, PI));
            for notice in &notices {
                let SeamNotice::Corner { joint, angle } = *notice;
                let Some(before) = joint.checked_sub(1).and_then(|i| laid.get(i)) else {
                    continue;
                };
                let (at, s) = (before.ends().1, left(before.tangents().1));
                // a left turn opens on the right, a right turn on the left
                joints.push(if angle > 0.0 { (at, scale(s, -1.0), n, angle) } else { (at, s, scale(n, -1.0), -angle) });
            }
        }
        _ => joints.push((weld.start, x, n, TAU)),
    }

    let mut pieces = Vec::new();
    for (kind, zone, side) in [
        (Kind::Cap, SpotZone::Core, SpotSide::Lower),
        (Kind::Zone, SpotZone::Inside, SpotSide::Through),
        (Kind::Root, SpotZone::Core, SpotSide::Upper),
    ] {
        if kind == Kind::Root && sizes.root.is_none() {
            continue;
        }
        let mut bodies = Vec::new();
        for &(at, side, axis, angle) in &joints {
            let plane = Plane { origin: at, side, up: n };
            bodies.push(profiles::revolve_curves(&sizes.profile(kind, plane, false, tol)?, at, axis, angle, true, None)?);
        }
        for (i, piece) in laid.iter().enumerate() {
            let (a, _) = piece.ends();
            let (t0, _) = piece.tangents();
            let plane = Plane { origin: a, side: left(t0), up: n };
            let across = sizes.profile(kind, plane, true, tol)?;
            bodies.push(match *piece {
                Laid::Line { t, length, .. } => profiles::extrude_curves(&across, t, length, true)?,
                Laid::Arc { c, axis, radius, sweep, .. } => {
                    if radius - widest <= tol {
                        return Err(FusionRefusal::ArcTighterThanSeam { piece: i, fits: radius * w / widest });
                    }
                    profiles::revolve_curves(&across, c, axis, sweep, true, None)?
                }
            });
        }
        pieces.push(SpotPiece { body: solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?, zone, side });
    }
    Ok(Fusion { pieces, notices })
}

/// The site of a fusion seam of `width` drawn from `start` along `path` on record face `face` of
/// sheet `picked`: a seam site ([`crate::weld_seam::seam_site`]) whose arcs must turn wider than
/// this weld's widest part, the cap's `0.5 w` (the resistance seam's edge zone is wider). On curved
/// sheets [`seam_site_curved`]'s, for a path that runs level along them, within [`TOUCH`].
///
/// # Errors
/// [`FusionRefusal::Path`] with the seam site's refusal, [`SeamRefusal::ArcTighterThanSeam`] for
/// an arc the weld cannot follow, [`SeamRefusal::NotBuiltOnCurved`] for a path across a sheet's curve
/// but one run square round a tube, and one on a face that is neither flat nor a tube's.
pub fn fusion_seam_site(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamSite> {
    match site(sheets, picked, face, start, path, width, 0.5 * width) {
        Err(SeamRefusal::AtJoint { why: SpotRefusal::FaceNotFlat { .. }, .. }) => {
            let on = seam_site_curved(sheets, picked, face, start, path, width)?;
            if path.iter().any(|piece| affine::distance_along(start, on.normal, piece.to()).abs() > TOUCH)
                && !square_round(sheets, &on)?
                && !on.sheets.first().is_some_and(|first| sheets.get(first.sheet).is_some_and(|body| any_form(body, first.near)))
            {
                return Err(SeamRefusal::NotBuiltOnCurved("a fusion seam across the curve that is not one run square round a tube").into());
            }
            Ok(on)
        }
        found => Ok(found?),
    }
}

/// Whether the path of the site `on` is one straight run, seen from its start, square to the axis of a round
/// first sheet: a seam round the tube.
fn square_round(sheets: &[&Body], on: &SeamSite) -> Result<bool> {
    let ([SeamPiece::Line { to }], Some(first)) = (&on.path[..], on.sheets.first()) else { return Ok(false) };
    let Some(&body) = sheets.get(first.sheet) else { return Ok(false) };
    let top = add(on.start, scale(on.normal, -first.thickness));
    let round = Round::at(body, first.near, top, on.normal, profiles::zone_tolerance()?);
    Ok(round.is_some_and(|round| affine::distance_along(on.start, round.axis, *to).abs() <= TOUCH))
}

/// [`fusion_seam_site`] on sheets as found (W30): a gap or an overlap between two of them, or a face
/// tilted off square to the seam's line, builds and comes back as a notice past the zone tolerance, as
/// [`seam_site_as_found`] takes a resistance seam.
///
/// # Errors
/// [`fusion_seam_site`]'s, but for the sheets apart, overlapping or tilted; there
/// [`seam_site_as_found`]'s.
pub fn fusion_seam_site_as_found(
    sheets: &[&Body],
    picked: usize,
    face: usize,
    start: [f64; 3],
    path: &[SeamPiece],
    width: f64,
) -> Result<SeamFound> {
    match fusion_seam_site(sheets, picked, face, start, path, width) {
        Ok(site) => Ok(SeamFound { site, notices: Vec::new(), gaps: Vec::new() }),
        Err(FusionRefusal::Path(SeamRefusal::AtJoint {
            why: SpotRefusal::SheetsApart { .. } | SpotRefusal::SheetsOverlap { .. } | SpotRefusal::FaceNotSquare { .. },
            ..
        })) => {
            let found = seam_site_as_found(sheets, picked, face, start, path, width)?;
            if path.iter().any(|piece| affine::distance_along(start, found.site.normal, piece.to()).abs() > TOUCH)
                && !found.site.sheets.first().is_some_and(|first| sheets.get(first.sheet).is_some_and(|body| any_form(body, first.near)))
            {
                return Err(SeamRefusal::NotBuiltOnCurved("a fusion seam across the curve").into());
            }
            Ok(found)
        }
        Err(e) => Err(e),
    }
}
/// Which body of the weld.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cap,
    Zone,
    Root,
}

/// Where a profile lies: `origin + side · s + up · z` for the distance `s` across the weld and the
/// height `z` along the normal.
#[derive(Clone, Copy)]
struct Plane {
    origin: [f64; 3],
    side: [f64; 3],
    up: [f64; 3],
}

impl Plane {
    fn at(self, s: f64, z: f64) -> [f64; 3] {
        add(self.origin, add(scale(self.side, s), scale(self.up, z)))
    }
}

impl Sizes {
    /// The closed profile of body `kind` on `plane`: the whole cross-section (`whole`, swept along
    /// the path) or its half from the axis out (`!whole`, turned a whole turn about it).
    fn profile(&self, kind: Kind, plane: Plane, whole: bool, tol: f64) -> Result<Vec<Curve>> {
        let line = |s0: f64, z0: f64, s1: f64, z1: f64| Curve::Line { start: plane.at(s0, z0), end: plane.at(s1, z1) };
        match kind {
            Kind::Zone => {
                let (top, bottom, depth) = self.zone;
                let (zt, zb) = (self.top, depth);
                Ok(if whole {
                    vec![line(-top, zt, top, zt), line(top, zt, bottom, zb), line(bottom, zb, -bottom, zb), line(-bottom, zb, -top, zt)]
                } else {
                    vec![line(0.0, zt, top, zt), line(top, zt, bottom, zb), line(bottom, zb, 0.0, zb), line(0.0, zb, 0.0, zt)]
                })
            }
            Kind::Cap => self.dome(plane, self.cap, self.rim, -1.0, whole, tol),
            Kind::Root => {
                let Some(root) = self.root else {
                    return bad("a root on a fusion weld that does not melt through");
                };
                self.dome(plane, root, self.t2, 1.0, whole, tol)
            }
        }
    }

    /// A sphere's cap of radius `r` and height `h` standing off the face at `face` along `sense`:
    /// the face line, and the arc through its rims and its top ([`curve::arc_through`]), the whole
    /// of it or from the axis out.
    fn dome(&self, plane: Plane, (r, h): (f64, f64), face: f64, sense: f64, whole: bool, tol: f64) -> Result<Vec<Curve>> {
        let arc = curve::arc_through([plane.at(-r, face), plane.at(0.0, face + sense * h), plane.at(r, face)])?;
        let from = if whole { -r } else { 0.0 };
        let (ta, za) = param_at(&arc, plane, from, face, sense, tol)?;
        let (tb, _) = param_at(&arc, plane, r, face, sense, tol)?;
        let mut curves = vec![Curve::Line { start: plane.at(from, face), end: plane.at(r, face) }];
        curves.extend(profiles::curve_pieces(&arc, [ta.min(tb), ta.max(tb)])?);
        if !whole {
            curves.push(Curve::Line { start: za, end: plane.at(0.0, face) });
        }
        Ok(curves)
    }
}

/// The parameter where the arc `arc` crosses the line at `s` across `plane` (from the face at
/// `face`, out along `sense`), and the point there.
fn param_at(arc: &RecordCurve, plane: Plane, s: f64, face: f64, sense: f64, tol: f64) -> Result<(f64, [f64; 3])> {
    let found = curve::closest_to_ray(arc, plane.at(s, face), scale(plane.up, sense), tol)?;
    let Some(p) = found.filter(|p| p.distance <= tol) else {
        return bad("a cap whose height across it was not found");
    };
    Ok((p.parameter, p.point))
}

#[cfg(test)]
#[path = "weld_fusion_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

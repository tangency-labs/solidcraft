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

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use cad_geom::round_dome;
use cad_geom::slant::{self, Slant};
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, PointClass, affine, boolean, transform_matrix};

use crate::weld_build::TOUCH;
use crate::weld_repeat;
use crate::weld_rolled::{Round, cross};
use crate::weld_seam::{
    Laid, SeamFound, SeamNotice, SeamPiece, SeamRefusal, SeamSite, add, corners, lay, scale, seam_site_as_found, seam_site_curved, site, sub,
};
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

mod askew;
mod on_cone;
mod on_faces;

pub(crate) use on_cone::fusion_seam_on_cone;
pub(crate) use on_faces::{any_form, faying_places, seen_between};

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
    /// The sheets' thicknesses, the first one first. A gap between two of them is one of these: it is
    /// melted through as a sheet is.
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

/// The fusion spot `weld` on `site`, the site of its `sheets`, flat ([`crate::weld_spot::spot_site`]) or
/// curved ([`crate::weld_spot::spot_site_curved`]): [`fusion_weld`]'s where the first sheet's outer face
/// is flat; on a round one the same cap and zone, both ending on that face as it curves.
///
/// # Errors
/// [`fusion_weld`]'s; [`FusionRefusal::Invalid`] for a first sheet neither flat nor round there, or a weld
/// too wide for how it curves; [`FusionRefusal::TooWideForHollow`] for one too wide for the inside of a round sheet.
pub fn fusion_spot_on(sheets: &[&Body], site: &SpotSite, weld: &FusionWeld) -> Result<Fusion> {
    let Some((top, body)) = site.sheets.first().and_then(|s| Some((s, *sheets.get(s.sheet)?))) else {
        return bad("a sheet of the site not in the list");
    };
    if body.face_plane_normal(top.near)?.is_some() {
        return out_of_round(sheets, &site.sheets, weld)?.map_or_else(|| fusion_weld(weld), Ok);
    }
    let tol = profiles::zone_tolerance()?;
    let on = add(weld.start, scale(weld.normal, -top.thickness));
    match Round::at(body, top.near, on, weld.normal, tol) {
        Some(round) => {
            let far = Far::under(sheets, &site.sheets, weld, tol)?;
            Ok(Fusion { pieces: on_round(weld, &round, on, far.as_ref(), tol)?, notices: Vec::new() })
        }
        None => bad("a fusion spot on a sheet that is neither flat nor round (a cylinder) there is not built yet"),
    }
}

/// The spot, or the seam of one straight run along the axis, `weld` from a flat face through sheets whose last one's outer face
/// is round: [`fusion_weld`]'s cap, its zone ended by that face as it curves, and its root on it. `None` for any other weld.
/// shortcut: a seam across the axis or of more runs keeps its root on a plane; upgrade when one is asked for there.
fn out_of_round(sheets: &[&Body], on: &[SpotSheet], weld: &FusionWeld) -> Result<Option<Fusion>> {
    let curved = |s: &SpotSheet| sheets.get(s.sheet).is_some_and(|b| !matches!(b.face_plane_normal(s.far), Ok(Some(_))));
    if weld.path.len() > 1 || !on.iter().skip(1).any(curved) {
        return Ok(None);
    }
    let (tol, n) = (profiles::zone_tolerance()?, weld.normal);
    let Some(far) = Far::under(sheets, on, weld, tol)? else { return Ok(None) };
    let Some(round) = &far.round else { return Ok(None) };
    let axes = [round.axis, cross(n, round.axis), n];
    let [along, across] = match weld.path[..] {
        [] => [0.0; 2],
        [SeamPiece::Line { to }] => [axes[0], axes[1]].map(|axis| affine::distance_along(weld.start, axis, to)),
        _ => return Ok(None),
    };
    if !runs_level(round.radius, across) {
        return Ok(None);
    }
    let flat = checked(weld, tol)?;
    let (top, bottom, deep) = flat.zone;
    let (falls, past, (a, h)) = (round.outward(n), far.past(), far.root);
    let zone = (top, run_on(bottom, (top - bottom) / (flat.t1 + deep), past), deep + past);
    let (ball, drawn) = round_dome::along(round.radius, falls, a, h);
    let spot = weld.path.is_empty();
    // (a spot's root is a ball's cap on the face; a seam's the round under it, to a base clear of the face: [`fusion_seam_on`])
    let sizes = if spot {
        Sizes { zone, root: None, ..flat }
    } else {
        Sizes { zone, t2: flat.t2 + h - 0.72 * ball, root: Some((0.96 * ball, 0.72 * ball)), ..flat }
    };
    let mut kept = vec![flat.t1, sizes.cap.0, sizes.cap.1, top, bottom, deep, along, across];
    kept.extend(far.numbers(n));
    let build = || -> Result<Vec<SpotPiece>> {
        let clear = 4.0 * sizes.cap.0.max(top).max(a);
        let span = [along.min(0.0) - clear, along.max(0.0) + clear];
        let mut pieces = Vec::new();
        for mut piece in swept(weld, &sizes, tol)?.pieces {
            if piece.side == SpotSide::Upper {
                let body = if falls {
                    piece.body
                } else {
                    let across = affine::then(
                        &affine::inverse(&weld_repeat::frame(axes, weld.start))?,
                        &weld_repeat::frame([axes[0], scale(axes[1], drawn), n], weld.start),
                    )?;
                    transform_matrix(&piece.body, across)?
                };
                let op = if falls { BoolOp::Cut } else { BoolOp::Intersect };
                piece.body = boolean(&body, &round.solid(span)?, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's root that came out empty"))?;
            } else if piece.zone == SpotZone::Inside {
                piece.body = far.ended(piece.body, n, span)?;
            }
            pieces.push(piece);
        }
        if spot {
            pieces.push(SpotPiece { body: cap_on(round, far.on, scale(n, -1.0), far.root, span)?, zone: SpotZone::Core, side: SpotSide::Upper });
        }
        Ok(pieces)
    };
    let pieces = weld_repeat::pieces("fusion weld out of a round sheet", &kept, &weld_repeat::frame(axes, weld.start), build)?;
    Ok(Some(Fusion { pieces, notices: Vec::new() }))
}

/// Where a weld that melts through comes out: the last sheet's outer face, and the root on it.
struct Far {
    /// That face, where it is round. A flat one needs nothing of its own.
    round: Option<Round>,
    /// Where the weld's line leaves the sheet.
    on: [f64; 3],
    /// The root's radius and height; its rim no wider than the hollow it stands in lets it stand off.
    root: (f64, f64),
}

impl Far {
    /// Of `weld` on the stack `on`; `None` where it does not melt through.
    fn under(sheets: &[&Body], on: &[SpotSheet], weld: &FusionWeld, tol: f64) -> Result<Option<Self>> {
        let Sizes { t2, root: Some((a, h)), .. } = checked(weld, tol)? else { return Ok(None) };
        let at = add(weld.start, scale(weld.normal, t2));
        // the last of the sheets it joins, not of all under it
        let ends = |s: &SpotSheet, b: &Body| b.closest_to_point(&[s.far], &[], at).ok().flatten().is_some_and(|c| c.distance <= TOUCH);
        let Some((last, body)) = on.iter().skip(1).filter_map(|s| Some((s, *sheets.get(s.sheet)?))).find(|&(s, b)| ends(s, b)) else {
            return bad("a fusion weld that melts through round sheets apart along it is not built yet");
        };
        if body.face_plane_normal(last.far)?.is_some() {
            return Ok(Some(Self { round: None, on: at, root: (a, h) }));
        }
        let Some(round) = Round::at(body, last.far, at, weld.normal, tol) else {
            return bad("a fusion weld that melts through to a face neither flat nor round (a cylinder) is not built yet");
        };
        let r = round.radius;
        let most = if round.outward(weld.normal) { FRAC_1_SQRT_2 * r } else { UNDER * round_dome::level_rim(r, h) };
        let a = a.min(most);
        if a < tol || r <= 2.0 * h {
            return bad("a fusion weld too wide for the hollow it melts through to");
        }
        Ok(Some(Self { round: Some(round), on: at, root: (a, h) }))
    }

    /// What the bodies depend on of it.
    fn numbers(&self, n: [f64; 3]) -> [f64; 4] {
        let (r, falls) = self.round.as_ref().map_or((0.0, false), |round| (round.radius, round.outward(n)));
        [r, f64::from(u8::from(falls)), self.root.0, self.root.1]
    }

    /// How far past its level at the weld's line the zone runs on, for a round face to end it.
    fn past(&self) -> f64 {
        self.round.as_ref().map_or(0.0, |round| round_dome::sag(round.radius, self.root.0) + self.root.1)
    }

    /// `zone`, run on past a round face, ended by it: `solid` is all within its radius.
    fn ended(&self, zone: Body, n: [f64; 3], span: [f64; 2]) -> Result<Body> {
        let Some(round) = &self.round else { return Ok(zone) };
        let op = if round.outward(n) { BoolOp::Intersect } else { BoolOp::Cut };
        boolean(&zone, &round.solid(span)?, op)?.ok_or(FusionRefusal::Invalid("a fusion weld's zone that came out empty"))
    }
}

/// A zone's half width where it runs on `past` its foot, `bottom` wide there and `slope` narrower for each mm:
/// never under half the foot.
fn run_on(bottom: f64, slope: f64, past: f64) -> f64 {
    (bottom - slope * past).max(0.5 * bottom)
}

/// A ball's cap `h` high on the round face `round`, met at `on` by unit `into` its sheet: its rim on the face
/// `a` out along the axis and across it.
fn cap_on(round: &Round, on: [f64; 3], into: [f64; 3], (a, h): (f64, f64), span: [f64; 2]) -> Result<Body> {
    // the ball's centre `down` under the face; squeezed across the axis to meet the face `a` out
    let (down, along, across) = round_dome::squeezed(round.radius, !round.outward(into), a, h);
    let axis = |v: [f64; 3], k: f64| {
        let [x, y, z] = scale(v, k);
        [x, y, z, 0.0]
    };
    let [x, y, z] = add(on, scale(into, down));
    let place = [axis(round.axis, along), axis(cross(into, round.axis), across), axis(into, along), [x, y, z, 1.0]];
    let skin = round.skin(scale(into, -1.0), 2.0 * h, span)?;
    let lens = boolean(&profiles::ball([0.0; 3], 1.0, Some(&place))?, &skin, BoolOp::Intersect)?;
    // (a ball deeper than the tube comes out again at its sides)
    for lump in lens.map_or_else(|| Ok(Vec::new()), |lens| lens.lumps())? {
        if lump.classify_point(add(on, scale(into, -h / 2.0)).into())? == PointClass::Inside {
            return Ok(lump);
        }
    }
    bad("a fusion spot's cap that came out empty")
}

/// The cap and the zone of the spot `weld` (unit normal) on the round face `round` of its first sheet, met
/// at `on`, and its root where it melts through (`far`). The cap is [`Sizes::cap`]'s, its rim on the face
/// along the axis and across it; the root's likewise.
fn on_round(weld: &FusionWeld, round: &Round, on: [f64; 3], far: Option<&Far>, tol: f64) -> Result<Vec<SpotPiece>> {
    let flat = checked(weld, tol)?;
    let Sizes { t1, cap: (a, h), zone: (top, bottom, deep), .. } = flat;
    let (n, r) = (weld.normal, round.radius);
    let convex = !round.outward(n);
    if !convex {
        in_hollow(weld, r)?;
    }
    if a > FRAC_1_SQRT_2 * r {
        return bad("a fusion spot too wide for how its sheet curves");
    }
    // how far the face falls away under the cap's rim across the axis (it rises in a hollow)
    let sag = round_dome::sag(r, a);
    let mut sizes = vec![r, f64::from(u8::from(convex)), t1, a, h, top, bottom, deep];
    sizes.extend(far.iter().flat_map(|far| far.numbers(n)));
    let axes = [round.axis, cross(n, round.axis), n];
    let build = || -> Result<Vec<SpotPiece>> {
        let span = [-4.0 * a, 4.0 * a];
        let cap = cap_on(round, on, n, (a, h), span)?;
        // the zone, run on past the face and ended by it, past the last sheet's too
        let (over, slope) = (sag + h, (top - bottom) / (t1 + deep));
        let (wide, z) = (top + slope * over, -t1 - over);
        let past = far.map_or(0.0, Far::past);
        let (bottom, deep) = (run_on(bottom, slope, past), deep + past);
        let plane = Plane { origin: weld.start, side: round.askew(), up: n };
        let line = |s0: f64, z0: f64, s1: f64, z1: f64| Curve::Line { start: plane.at(s0, z0), end: plane.at(s1, z1) };
        let profile = [line(0.0, z, wide, z), line(wide, z, bottom, deep), line(bottom, deep, 0.0, deep), line(0.0, deep, 0.0, z)];
        let zone = profiles::revolve_curves(&profile, weld.start, n, TAU, true, None)?;
        let zone = boolean(&zone, &round.solid(span)?, if convex { BoolOp::Intersect } else { BoolOp::Cut })?
            .ok_or(FusionRefusal::Invalid("a fusion spot's zone that came out empty"))?;
        let mut pieces = vec![SpotPiece { body: cap, zone: SpotZone::Core, side: SpotSide::Lower }];
        let Some(far) = far else {
            pieces.push(SpotPiece { body: zone, zone: SpotZone::Inside, side: SpotSide::Through });
            return Ok(pieces);
        };
        pieces.push(SpotPiece { body: far.ended(zone, n, span)?, zone: SpotZone::Inside, side: SpotSide::Through });
        match &far.round {
            Some(round) => {
                let body = cap_on(round, far.on, scale(n, -1.0), far.root, span)?;
                pieces.push(SpotPiece { body, zone: SpotZone::Core, side: SpotSide::Upper });
            }
            // (on a flat face a flat weld's root)
            None => pieces.extend(swept(weld, &flat, tol)?.pieces.into_iter().filter(|piece| piece.side == SpotSide::Upper)),
        }
        Ok(pieces)
    };
    weld_repeat::pieces("fusion spot on a round sheet", &sizes, &weld_repeat::frame(axes, weld.start), build)
}

/// The fusion seam `weld` on `site`, the site of its `sheets` ([`fusion_seam_site`]): [`fusion_weld`]'s where
/// the first sheet's outer face is flat; along a round one the same cap and zone, both ending on that face
/// as it curves, the cap's rim on it across the seam. Square round a tube it is turned about the axis. On a face of any other form,
/// or melted through to one, its sections follow the face ([`on_faces`]).
///
/// # Errors
/// [`fusion_weld`]'s; [`FusionRefusal::Path`] for a path of more than one straight run on a curved sheet;
/// [`FusionRefusal::Invalid`] for a first sheet neither flat nor round there, or a weld too wide for how it
/// curves; [`FusionRefusal::TooWideForHollow`] for one too wide for the inside of a round sheet.
pub fn fusion_seam_on(sheets: &[&Body], site: &SeamSite, weld: &FusionWeld) -> Result<Fusion> {
    let Some((first, body)) = site.sheets.first().and_then(|s| Some((s, *sheets.get(s.sheet)?))) else {
        return bad("a sheet of the site not in the list");
    };
    let out_of = |last: &SpotSheet| sheets.get(last.sheet).is_some_and(|body| any_form(body, last.far));
    let straight = weld.path.iter().all(|piece| matches!(piece, SeamPiece::Line { .. }));
    if any_form(body, first.near) || (weld.depth >= 1.0 && straight && site.sheets.last().is_some_and(out_of)) {
        return on_faces::fusion_seam_on_faces(sheets, site, weld);
    }
    if body.face_plane_normal(first.near)?.is_some() {
        return out_of_round(sheets, &site.sheets, weld)?.map_or_else(|| fusion_weld(weld), Ok);
    }
    let [SeamPiece::Line { to }] = weld.path[..] else {
        return Err(SeamRefusal::NotBuiltOnCurved("a fusion seam of more than one straight run").into());
    };
    let (tol, n) = (profiles::zone_tolerance()?, weld.normal);
    let Some(round) = Round::at(body, first.near, add(weld.start, scale(n, -first.thickness)), n, tol) else {
        return bad("a fusion seam on a sheet that is neither flat nor round (a cylinder) there is not built yet");
    };
    let Sizes { t1, t2, cap: (a, h), zone: (top, bottom, deep), root, .. } = checked(weld, tol)?;
    let far = Far::under(sheets, &site.sheets, weld, tol)?;
    let (r, convex) = (round.radius, !round.outward(n));
    if !convex {
        in_hollow(weld, r)?;
    }
    if a > FRAC_1_SQRT_2 * r {
        return bad("a fusion seam too wide for how its sheet curves");
    }
    // how far the face falls away under the cap's rim across the seam (it rises in a hollow)
    let sag = round_dome::sag(r, a);
    // in a hollow that round meets the risen face before `a`: the cap is drawn out across the seam to meet it
    // there, as the spot's ([`on_round`]); its height and its ends along the seam stay
    let (ball, drawn) = round_dome::along(r, convex, a, h);
    // the root on the last sheet's round face, the same way from the other side
    let below = far.as_ref().and_then(|far| {
        let round = far.round.as_ref()?;
        let falls = round.outward(n);
        Some((far.root.1, falls, round_dome::along(round.radius, falls, far.root.0, far.root.1)))
    });
    // both bodies run on past the face, which then ends them: the zone over it, the cap's round under it,
    // to a base 0.72 of its radius down (0.96 out: a 7-24-25 triangle), clear of the face
    let over = sag + h;
    let slope = (top - bottom) / (t1 + deep);
    let wide = top + slope * over;
    let past = far.as_ref().map_or(0.0, Far::past);
    let zone = (wide, run_on(bottom, slope, past), deep + past);
    let (t2, root) = below.map_or((t2, root), |(h, _, (ball, _))| (t2 + h - 0.72 * ball, Some((0.96 * ball, 0.72 * ball))));
    let long = Sizes { top: -t1 - over, rim: 0.72 * ball - t1 - h, t1, t2, cap: (0.96 * ball, 0.72 * ball), zone, root };
    let axes = [round.axis, cross(n, round.axis), n];
    let [along, across, _] = axes.map(|axis| affine::distance_along(weld.start, axis, to));
    if !runs_level(r, across) {
        if along.abs() > TOUCH {
            return Err(SeamRefusal::NotBuiltOnCurved("a fusion seam askew to its sheets' axis").into());
        }
        let Some(angle) = round_dome::turn_to(r, across.abs()) else {
            return bad("a fusion seam that runs a quarter of the way round a tube that is not whole");
        };
        let way = scale(cross(n, round.axis), across.signum());
        return round_the_tube(weld, &round, far.as_ref(), (way, angle), tol);
    }
    let mut sizes = vec![r, f64::from(u8::from(convex)), t1, a, h, top, bottom, deep, along, across];
    sizes.extend(far.iter().flat_map(|far| far.numbers(n)));
    let build = || -> Result<Vec<SpotPiece>> {
        let past = 4.0 * a.max(wide);
        let span = [along.min(0.0) - past, along.max(0.0) + past];
        let solid = round.solid(span)?;
        let widen = |drawn: f64| -> Result<affine::Matrix> {
            Ok(affine::then(
                &affine::inverse(&weld_repeat::frame(axes, weld.start))?,
                &weld_repeat::frame([axes[0], scale(axes[1], drawn), n], weld.start),
            )?)
        };
        let mut pieces = Vec::new();
        for mut piece in swept(weld, &long, tol)?.pieces {
            if piece.side == SpotSide::Upper {
                // the root: whole on a flat face, else outside a round sheet and inside a hollow
                if let (Some((_, falls, (_, drawn))), Some(round)) = (below, far.as_ref().and_then(|far| far.round.as_ref())) {
                    let body = if falls { piece.body } else { transform_matrix(&piece.body, widen(drawn)?)? };
                    let op = if falls { BoolOp::Cut } else { BoolOp::Intersect };
                    piece.body =
                        boolean(&body, &round.solid(span)?, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's root that came out empty"))?;
                }
                pieces.push(piece);
                continue;
            }
            if !convex && piece.zone == SpotZone::Core {
                piece.body = transform_matrix(&piece.body, widen(drawn)?)?;
            }
            // the cap lies outside a round sheet and inside a hollow, the zone the other way
            let op = if (piece.zone == SpotZone::Core) == convex { BoolOp::Cut } else { BoolOp::Intersect };
            let mut body = boolean(&piece.body, &solid, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's piece that came out empty"))?;
            if let Some(far) = far.as_ref().filter(|_| piece.zone == SpotZone::Inside) {
                body = far.ended(body, n, span)?;
            }
            pieces.push(SpotPiece { body, ..piece });
        }
        Ok(pieces)
    };
    let pieces = weld_repeat::pieces("fusion seam on a round sheet", &sizes, &weld_repeat::frame(axes, weld.start), build)?;
    Ok(Fusion { pieces, notices: Vec::new() })
}

/// Whether a run that ends `across` the axis of a round face of radius `r` stays level on it, within [`TOUCH`].
fn runs_level(r: f64, across: f64) -> bool {
    across.abs() < r && round_dome::sag(r, across) <= TOUCH
}

/// The fusion seam `weld` from its start round whole tubes lapped one in the other, by `angle` (up to a whole turn)
/// about their axis, `about` pointing along it, climbing `rise` along that as it goes (then half a turn at most):
/// `site` is the site of its start, the same all the way round.
///
/// # Errors
/// As [`fusion_seam_on`]'s, but for the quarter turn that one ends at.
pub(crate) fn fusion_seam_round(
    sheets: &[&Body],
    site: &SeamSite,
    weld: &FusionWeld,
    (about, [angle, rise]): ([f64; 3], [f64; 2]),
) -> Result<Fusion> {
    let Some((first, body)) = site.sheets.first().and_then(|s| Some((s, *sheets.get(s.sheet)?))) else {
        return bad("a sheet of the site not in the list");
    };
    let (tol, n) = (profiles::zone_tolerance()?, weld.normal);
    let Some(round) = Round::at(body, first.near, add(weld.start, scale(n, -first.thickness)), n, tol) else {
        return bad("a fusion seam round a sheet that is not round (a cylinder) there");
    };
    if round.outward(n) {
        in_hollow(weld, round.radius)?;
    }
    if checked(weld, tol)?.cap.0 > FRAC_1_SQRT_2 * round.radius {
        return bad("a fusion seam too wide for how its sheet curves");
    }
    let far = Far::under(sheets, &site.sheets, weld, tol)?;
    if rise.abs() > 0.0 {
        let run = |about: [f64; 3], round: &Round| Slant {
            centre: round.centre.into(),
            axis: about.into(),
            out: round.way.into(),
            radius: round.radius,
            angle,
            rise,
        };
        let laid = on_a_slant(weld, &round, far.as_ref(), &run(about, &round), tol);
        if laid.is_ok() {
            return laid;
        }
        // (the same metal from its other end: the kernel may unite its pieces from there where it does not from here)
        let turned = affine::rotation(round.centre, about, angle)?;
        let start = add(affine::apply_point(&turned, weld.start), scale(about, rise));
        let normal = affine::apply_point(&affine::rotation([0.0; 3], about, angle)?, n);
        let back = FusionWeld { start, normal, ..weld.clone() };
        let Some(round) = Round::at(body, first.near, add(start, scale(normal, -first.thickness)), normal, tol) else { return laid };
        let Ok(far) = Far::under(sheets, &site.sheets, &back, tol) else { return laid };
        return on_a_slant(&back, &round, far.as_ref(), &run(scale(about, -1.0), &round), tol).or(laid);
    }
    round_the_tube(weld, &round, far.as_ref(), (cross(about, round.way), angle), tol)
}

/// How far on from a corner the run after it is cut where its round start does not unite with the round end of the run before it, of the
/// seam's width: what that leaves out beside the corner is a thousandth of the width.
const PAST_CORNER: f64 = 0.025;

/// Whether `whole` reaches as far as `run`, within [`TOUCH`]: the kernel has given one of two runs alone as their union. A box that can't be
/// read tells nothing.
fn reaches(whole: &Body, run: &Body) -> bool {
    let (Ok(whole), Ok(run)) = (whole.exact_bounds(), run.exact_bounds()) else { return true };
    let whole = whole.inflated(TOUCH);
    whole.contains(run.min) && whole.contains(run.max)
}

/// The run `one` of a seam `w` wide joined to `all`, which ends round at its start: `at`, that corner, and `to`, a place on from it the way the
/// run goes. Where the kernel does not unite the two round ends `one` goes without its own: what of it lies `w` behind the corner, `deep` out to
/// each side. `None` where they do not join.
pub(crate) fn met(all: &Body, one: &Body, [at, to]: [[f64; 3]; 2], deep: f64, w: f64) -> Option<Body> {
    let both = |one: &Body| solidcraft_kernel::union_all(&[all, one]).ok();
    let both = |one: &Body| both(one).filter(|whole| reaches(whole, all) && reaches(whole, one));
    both(one).or_else(|| {
        let way = sub(to, at);
        let on = scale(way, 1.0 / crate::weld_seam::len(way));
        let foot = add(at, scale(on, (PAST_CORNER - 1.0) * w));
        let start = crate::weld_plug::block(foot, on, deep.max(w), w).ok()?;
        both(&boolean(one, &start, BoolOp::Cut).ok().flatten()?)
    })
}

/// The fusion seam `weld` along `slant` on `round`, its first sheet's face: the flat weld's cross-section, square to the
/// run, carried along it as a screw goes, half of its spot at each end, all of it run on past the round faces, which then
/// end it. The cap's rim lies on the face across the run and at its ends.
fn on_a_slant(weld: &FusionWeld, round: &Round, far: Option<&Far>, slant: &Slant, tol: f64) -> Result<Fusion> {
    let (n, r, falls) = (weld.normal, round.radius, !round.outward(weld.normal));
    let Sizes { t1, t2, cap: (a, h), zone: (top, bottom, deep), .. } = checked(weld, tol)?;
    // the last sheet's round face, and whether it falls away from the root on it
    let below = match far {
        None => None,
        Some(far) => match &far.round {
            Some(face) => Some((face, face.outward(n), far.root)),
            None => return bad("a fusion seam round a tube that melts through to a flat face is not built yet"),
        },
    };
    let past = far.map_or(0.0, Far::past);
    if falls && t1 + deep + past >= r - tol {
        return bad("a fusion seam that reaches the axis of the tube it runs round");
    }
    let Some((plane, along)) = slant.section(weld.start.into(), n.into()) else {
        return bad("a fusion seam that climbs a tube by no length");
    };
    let steep = slant.steep(r);
    // each cap from its top to `under` the face, clear of it: its half width there and its height, and how much its
    // ends are drawn along the run
    let dome = |r: f64, falls: bool, (a, h): (f64, f64)| {
        let under = round_dome::sag(r, a) + h;
        let (ball, drawn) = slant::cap(r, steep, falls, a, h);
        (under, (round_dome::level_rim(ball, h + under), h + under), drawn)
    };
    let (over, cap, cap_drawn) = dome(r, falls, (a, h));
    let slope = (top - bottom) / (t1 + deep);
    let wide = top + slope * over;
    let mut long = Sizes { top: -t1 - over, rim: over - t1, t1, t2, cap, zone: (wide, run_on(bottom, slope, past), deep + past), root: None };
    let mut root_drawn = 1.0;
    if let Some((face, falls, root)) = below {
        let (under, root, drawn) = dome(face.radius, falls, root);
        (long.t2, long.root, root_drawn) = (t2 - under, Some(root), drawn);
    }
    let mut sizes = vec![r, f64::from(u8::from(falls)), t1, a, h, top, bottom, deep, slant.angle, slant.rise];
    sizes.extend(far.iter().flat_map(|far| far.numbers(n)));
    let about: [f64; 3] = slant.axis.into();
    let (along, left): ([f64; 3], [f64; 3]) = (along.into(), plane.x.into());
    let build = || -> Result<Vec<SpotPiece>> {
        let reach = 4.0 * a.max(wide);
        let climbs = if affine::distance_along([0.0; 3], round.axis, about) < 0.0 { -slant.rise } else { slant.rise };
        let to_end = affine::then(&affine::rotation(round.centre, about, slant.angle)?, &affine::translation(scale(about, slant.rise))?)?;
        let cut = |body: Body, face: &Round, inside: bool| -> Result<Body> {
            // (the face's own seam as far from the run as it gets)
            let face = Round { way: slant.out_at(0.5).into(), ..*face };
            let within = face.solid([climbs.min(0.0) - reach, climbs.max(0.0) + reach])?;
            let op = if inside { BoolOp::Intersect } else { BoolOp::Cut };
            boolean(&body, &within, op)?.ok_or(FusionRefusal::Invalid("a fusion seam's piece that came out empty"))
        };
        let mut pieces = Vec::new();
        for (kind, drawn, zone, side) in [
            (Kind::Cap, cap_drawn, SpotZone::Core, SpotSide::Lower),
            (Kind::Zone, 1.0, SpotZone::Inside, SpotSide::Through),
            (Kind::Root, root_drawn, SpotZone::Core, SpotSide::Upper),
        ] {
            let section = match (kind, long.root) {
                (Kind::Cap, _) => slant::dome_section(long.cap.0, long.rim, -t1 - h),
                (Kind::Zone, _) => {
                    let (wide, foot, deep) = long.zone;
                    slant::zone_section([wide, foot], [long.top, deep])
                }
                (Kind::Root, Some((half, high))) => slant::dome_section(half, long.t2, long.t2 + high),
                (Kind::Root, None) => continue,
            };
            let run = solidcraft_kernel::sweep_helix(&plane, &section, slant.centre, slant.axis, slant.pitch(), slant.turns())?;
            // the half of the spot from `side` round over the end, meeting the run face to face
            let end = |side: [f64; 3]| -> Result<Body> {
                let profile = long.profile(kind, Plane { origin: weld.start, side, up: n }, false, tol)?;
                let half = profiles::revolve_curves(&profile, weld.start, n, PI, true, None)?;
                if (drawn - 1.0).abs() < 1e-9 {
                    return Ok(half);
                }
                let draw = affine::then(
                    &affine::inverse(&weld_repeat::frame([along, left, n], weld.start))?,
                    &weld_repeat::frame([scale(along, drawn), left, n], weld.start),
                )?;
                Ok(transform_matrix(&half, draw)?)
            };
            let (first, last) = (end(left)?, transform_matrix(&end(scale(left, -1.0))?, to_end)?);
            // the cap and the root lie outside a round sheet and inside a hollow, the zone the other way
            let ended = |body: Body| -> Result<Body> {
                match (kind, below) {
                    (Kind::Cap, _) => cut(body, round, !falls),
                    (Kind::Zone, None) => cut(body, round, falls),
                    (Kind::Zone, Some((face, falls_there, _))) => cut(cut(body, round, falls)?, face, falls_there),
                    (Kind::Root, Some((face, falls_there, _))) => cut(body, face, !falls_there),
                    (Kind::Root, None) => Ok(body),
                }
            };
            // (under the face a cap's run winds away from the flat foot of its round ends, which it only touches there: the kernel may
            // not unite them so. Ended by the face first, all three stand on that)
            let body = if kind == Kind::Cap {
                solidcraft_kernel::union_all(&[&ended(run)?, &ended(first)?, &ended(last)?])?
            } else {
                ended(solidcraft_kernel::union_all(&[&run, &first, &last])?)?
            };
            pieces.push(SpotPiece { body, zone, side });
        }
        Ok(pieces)
    };
    let frame = weld_repeat::frame([about, cross(about, round.way), n], weld.start);
    Ok(Fusion { pieces: weld_repeat::pieces("fusion seam climbing a tube", &sizes, &frame, build)?, notices: Vec::new() })
}

/// The fusion seam `weld` round its tube, square to the axis: the flat weld's cross-section turned by `angle`
/// about the axis of `round`, its first sheet's face, setting off along unit `way`, with half the spot of
/// [`on_round`] at each end; none where it closes.
fn round_the_tube(weld: &FusionWeld, round: &Round, far: Option<&Far>, (way, angle): ([f64; 3], f64), tol: f64) -> Result<Fusion> {
    let (n, r) = (weld.normal, round.radius);
    let closes = angle >= TAU - 1e-6;
    let angle = if closes { TAU } else { angle };
    let mut flat = checked(weld, tol)?;
    if let Some(far) = far {
        if far.round.is_none() {
            return bad("a fusion seam round a tube that melts through to a flat face is not built yet");
        }
        flat.root = Some(far.root);
    }
    // how far in towards the axis the weld reaches, from the face it is made on
    let deep = flat.t1 + flat.zone.2 + flat.root.map_or(0.0, |(_, h)| h);
    if !round.outward(n) && deep >= r - tol {
        return bad("a fusion seam that reaches the axis of the tube it runs round");
    }
    let on = add(weld.start, scale(n, -flat.t1));
    let spot = if closes { Vec::new() } else { on_round(weld, round, on, far, tol)? };
    let about = cross(round.way, way);
    let mut sizes = vec![r, f64::from(u8::from(round.outward(n))), angle, flat.t1, flat.cap.0, flat.cap.1, flat.zone.0, flat.zone.1, flat.zone.2];
    sizes.extend(far.iter().flat_map(|far| far.numbers(n)));
    let build = || -> Result<Vec<SpotPiece>> {
        // the half of the spot on each side of the section, whose plane holds the axis: they meet the turned
        // piece face to face, as the round ends of a flat seam do
        let size = 4.0 * (flat.cap.0 + deep);
        let plane = Plane { origin: weld.start, side: round.axis, up: n };
        let line = |s0: f64, z0: f64, s1: f64, z1: f64| Curve::Line { start: plane.at(s0, z0), end: plane.at(s1, z1) };
        let square = [line(-size, -size, size, -size), line(size, -size, size, size), line(size, size, -size, size), line(-size, size, -size, -size)];
        let half = |out: [f64; 3], body: &Body| -> Result<Body> {
            let block = profiles::extrude_curves(&square, out, size, true)?;
            boolean(body, &block, BoolOp::Intersect)?.ok_or(FusionRefusal::Invalid("a fusion seam's round end that came out empty"))
        };
        let turn = affine::rotation(round.centre, about, angle)?;
        let mut pieces = Vec::new();
        let kinds = [
            (Kind::Cap, SpotZone::Core, SpotSide::Lower),
            (Kind::Zone, SpotZone::Inside, SpotSide::Through),
            (Kind::Root, SpotZone::Core, SpotSide::Upper),
        ];
        for (k, (kind, zone, side)) in kinds.into_iter().enumerate() {
            if kind == Kind::Root && far.is_none() {
                continue;
            }
            let run = profiles::revolve_curves(&flat.profile(kind, plane, true, tol)?, round.centre, about, angle, true, None)?;
            let body = match spot.get(k) {
                Some(end) => {
                    let first = half(scale(way, -1.0), &end.body)?;
                    let last = transform_matrix(&half(way, &end.body)?, turn)?;
                    solidcraft_kernel::union_all(&[&run, &first, &last])?
                }
                None => run,
            };
            pieces.push(SpotPiece { body, zone, side });
        }
        Ok(pieces)
    };
    let pieces = weld_repeat::pieces("fusion seam round a tube", &sizes, &weld_repeat::frame([about, way, n], weld.start), build)?;
    Ok(Fusion { pieces, notices: Vec::new() })
}

/// `weld`'s sizes, after [`fusion_weld`]'s checks of its numbers.
fn checked(weld: &FusionWeld, tol: f64) -> Result<Sizes> {
    let (t1, last) = check_sheets(&weld.thicknesses)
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
pub fn fusion_seam_site_as_found(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamFound> {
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

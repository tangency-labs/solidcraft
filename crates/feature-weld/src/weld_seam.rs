//! Resistance seam welds: the display bodies of one seam weld along a path on a stack of lapped
//! sheets ([`seam_weld`]), and where a seam drawn on a sheet's outer face sits ([`seam_site`]).
//!
//! SolidCraft's own, as [`crate::weld_spot`] is: every measurement and every body is a kernel call;
//! this module adds the seam's rules and sizes. The `weld.seam` command and its storage come with
//! #15131.
//!
//! | Rust              | What it is                                                         |
//! |-------------------|--------------------------------------------------------------------|
//! | [`SeamWeld`]      | One seam: its path, which way, the sheets, the width, the look     |
//! | [`SeamPiece`]     | One piece of the path: a line, or an arc turning left or right     |
//! | [`SeamLook`]      | A continuous band, or spots at a pitch along the path              |
//! | [`SeamShows`]     | The marks, the nugget inside the sheets, or both                   |
//! | [`seam_weld`]     | The seam's bodies, and a notice for every corner of its path        |
//! | [`seam_site`]     | The seam's frame and sheets, from a path drawn on a face           |
//! | [`seam_site_curved`] | The same on sheets that may be curved                           |
//! | [`seam_site_as_found`] | The same, taking gaps, overlaps and tilts with a notice       |
//! | [`seam_weld_on`]  | The seam's bodies on the faces of its site, curved or flat         |
//! | [`seam_weld_fitted`] | The seam's bodies on the sheets as found ([`SeamFound`])        |
//! | [`seam_laid_on`], [`seam_laid_fitted`] | The same two in either look                   |
//! | [`SeamRefusal`]   | Why a seam is refused                                              |
//!
//! # The geometry
//!
//! The path lies on the *faying face* between the first two sheets, as a spot's point does, and
//! `normal` points from the first sheet into the next. The seam is drawn in the style of spot look
//! A ([`MARKS`]) on both outer faces: a core, a band and an edge, each the region within its
//! radius of the path (core `0.55 w / 2`, band `w / 2`, edge `1.05 w / 2`), flat, `0.006 w` thick.
//! So the band's ends are round, as a seam wheel's run-on and run-off leave them, and a sharp
//! corner of the path is rounded on its outer side.
//!
//! Each zone is built as the union of one outline per piece (lines and arcs offset from the
//! piece, round at both its ends), extruded off the face; the band and the edge then have the zone
//! inside them taken away. [`SeamLook::Spots`] puts discs of the same zones at a pitch along the
//! path instead, overlapping where the pitch is under the width. Discs of a zone that would only
//! touch their neighbours are drawn [`CLEAR`] apart, so no body hangs together at a point. On a path
//! that ends where it starts the pitch is the nearest one that closes it. Every body is for display
//! only, as a spot's are; the bodies of one seam must never be united.
//!
//! The nugget ([`SeamShows`], T353) is the weld's penetration: a lens across the path, as wide as
//! the band, centred on the faying face and reaching `depth` of each sheet's thickness into it,
//! its two sides circular arcs through the band's rims. Along a line it is that lens extruded,
//! along an arc turned about the arc's centre; its ends are the half lens turned half round, and
//! the outer side of a corner the half lens turned through the corner's angle, so it is round
//! where the marks are. With [`SeamLook::Spots`] it is the lens turned whole round each spot. It
//! never reaches an outer face (`depth` under 1), so the marks are drawn as they are.
//!
//! # Curved sheets
//!
//! [`seam_site_curved`] takes a seam on sheets that may be curved (T343), as
//! [`crate::weld_spot::spot_site_curved`] takes a spot: one line through the stack, the picked
//! face's inward normal at the path's start, and the path seen along it (each point taken onto
//! the plane square to the line through the start). The seam's *column* within a radius is the
//! region within that radius of the path so seen, reaching along the line through the stack:
//! each piece's outline extruded along the line. Every face the line crosses must be
//! single-valued over the column (one piece there, its normals proved within a quarter turn of
//! the line, all the same way) and have no edge inside it. [`seam_weld_on`] then cuts each mark
//! zone from the outer face's part in the column thickened by the marks' thickness, as the
//! curved spot does.
//!
//! # Sheets as found
//!
//! [`seam_site_as_found`] takes a seam on flat sheets that are a little off, as
//! [`crate::weld_spot::spot_site_as_found`] takes a spot (#23629): every joint of the path is an
//! as-found spot site, and each gap, overlap and tilt past the zone tolerance comes back as a
//! notice with its largest size. [`seam_weld_fitted`] draws the marks on the outer faces where
//! they are, with the column build of curved sheets, and the nugget centred in the first gap, as
//! the spot centres its ball. The tolerance is the spot's: the zone
//! tolerance, no gap too large to build, until a standard value is found.
//!
//! # Not covered
//!
//! An arc of a whole circle is refused (give it as two arcs). On curved sheets the spots' pitch is
//! measured on the path as seen along the start's line, a little longer on the sheet; and on round
//! sheets the nugget but along one straight run, level along their axis or square to it
//! ([`nugget_builds`]), is not built yet; a seam whose faces turn past a quarter turn from the
//! start's line (round most of a tube, say) is refused: split it where the sheet curves away.

use crate::weld_surfacing::one_skin;
use cad_geom::det::DetMath;
use cad_geom::over_face::Place;
use cad_geom::round_dome;
use cad_geom::slant::{Slant, lens_section};
use cad_geom::taper::{Course, Taper};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, KernelError, PointClass, affine, face_surface, thicken};

use crate::weld_build::TOUCH;
use crate::weld_fusion::{FusionRefusal, any_form, faying_places, seen_between};
use crate::weld_repeat;
use crate::weld_rolled::{Round, cross};
use crate::weld_spot::{
    MARKS, MarkTop, SpotNotice, SpotPiece, SpotRefusal, SpotSheet, SpotSide, SpotSite, SpotZone, all_planes, along, check_sheets, crossed_sheets,
    curved_site as curved_spot, cut_down, hundredth, positive, reach as sheet_reach, spot_site, spot_site_as_found, stack_reach, told_by_surface,
};
use crate::weld_tack::SQUARE;

/// Why a seam is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SeamRefusal {
    /// Input the seam cannot take: a width, pitch, point, normal or path out of range, or sizes
    /// the model cannot hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The spot that joint `joint` of the path (0 its start, `i` the end of piece `i - 1`) would
    /// be is refused.
    #[error("at joint {joint} of the seam: {why}")]
    AtJoint { joint: usize, why: SpotRefusal },
    /// Joint `joint` of the path meets other sheets or faces than its start.
    #[error("joint {joint} of the seam lies on other sheets or faces than its start")]
    JointOnOtherFaces { joint: usize },
    /// Arc `piece` turns tighter than the seam's edge zone: its radius is no more than half the
    /// edge zone's width. `fits` is the largest seam width it takes.
    #[error("arc {piece} of the seam turns tighter than the seam is wide; at most {} fits", hundredth(.fits))]
    ArcTighterThanSeam { piece: usize, fits: f64 },
    /// Along piece `piece`, a seam of `width` passes the boundary of record face `face` of sheet
    /// `sheet`: an edge lies closer to the path than half the width. `fits` is the largest width
    /// that fits there.
    #[error(
        "along piece {piece}, a seam of width {} passes the edge of face {face} of sheet {sheet}; at most {} fits",
        hundredth(.width),
        hundredth(.fits)
    )]
    PastFaceEdge { piece: usize, sheet: usize, face: usize, width: f64, fits: f64 },
    /// How far the edges of record face `face` of sheet `sheet` lie from piece `piece` was not
    /// found, so the seam's room cannot be checked.
    #[error("how far the edges of face {face} of sheet {sheet} lie from piece {piece} of the seam was not found")]
    EdgeNotMeasured { piece: usize, sheet: usize, face: usize },
    /// On curved sheets, record face `face` of sheet `sheet` is not single-valued over the seam
    /// seen along the start's line: it folds or turns past a quarter turn from that line there.
    #[error("face {face} of sheet {sheet} turns away from the seam's line along the seam: split the seam where the sheet curves away")]
    FaceNotSingleValued { sheet: usize, face: usize },
    /// On curved sheets, an edge of record face `face` of sheet `sheet` lies within half the
    /// seam's width of its path, or the face does not reach under all of it.
    #[error("an edge of face {face} of sheet {sheet} lies within half the seam's width of its path")]
    EdgeInsideSeam { sheet: usize, face: usize },
    /// The nugget would reach deeper into a sheet than half the seam's width, where its circular
    /// sides would bulge past the band. `fits` is the largest depth fraction that fits.
    #[error("the seam's nugget is deeper than half the seam's width: at most {} % of each sheet fits", percent(.fits))]
    NuggetDeeperThanWide { fits: f64 },
    /// Something not built on curved sheets yet, named.
    #[error("{0} on curved sheets is not built yet")]
    NotBuiltOnCurved(&'static str),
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

type Result<T> = std::result::Result<T, SeamRefusal>;

/// A fraction in whole percent, never rounded up.
fn percent(fraction: &f64) -> f64 {
    cut_down(fraction * 100.0, 1.0)
}

fn bad<T>(why: &'static str) -> Result<T> {
    Err(SeamRefusal::Invalid(why))
}

/// Which way an arc of the path turns: about `normal` by the right-hand rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Turn {
    /// Counter-clockwise about `normal`.
    Left,
    /// Clockwise about `normal`.
    Right,
}

/// One piece of a seam's path, from where the piece before it ends (the first from the path's
/// start).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeamPiece {
    /// A straight line to `to`.
    Line { to: [f64; 3] },
    /// An arc about `center` to `to`, turning as `turn` says; less than a whole circle.
    Arc { center: [f64; 3], to: [f64; 3], turn: Turn },
}

/// How a seam is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeamLook {
    /// One continuous band along the path (the default).
    Band,
    /// Spots of the seam's width along the path, the first at its start, one every `pitch`
    /// along it: overlapping where `pitch` is under the width, separate otherwise.
    Spots { pitch: f64 },
}

/// How far apart two spots of a row are drawn that would only touch (mm): the accuracy weld bodies are
/// held to.
const CLEAR: f64 = 0.01;

impl SeamLook {
    /// The pitch, 0 for a band.
    fn pitch(self) -> f64 {
        match self {
            Self::Band => 0.0,
            Self::Spots { pitch } => pitch,
        }
    }

    /// The zones' `radii` along `laid`: a row's spots that would only touch are drawn [`CLEAR`] apart.
    fn held(self, laid: &[Laid], radii: [f64; 3], tol: f64) -> Result<[f64; 3]> {
        let Self::Spots { pitch } = self else { return Ok(radii) };
        let apart = neighbours(&stations(laid, pitch, tol)?);
        let [core, band, edge] = radii.map(|r| clear_of(r, &apart));
        Ok([core, band, edge.max(band)])
    }
}

/// How far each of `spots` lies from the next (mm), the last from the first too: neighbours on a path that closes.
fn neighbours(spots: &[[f64; 3]]) -> Vec<f64> {
    let next = spots.iter().skip(1).chain(spots.first().filter(|_| spots.len() > 2));
    spots.iter().zip(next).map(|(p, q)| len(sub(*q, *p))).collect()
}

/// Welds per inch by the thickness of the thinnest sheet (mm), low-carbon steel: AWS C1.1M/C1.1:2012 Table 3.
const WELDS_PER_INCH: [(f64, f64); 10] =
    [(0.25, 15.0), (0.53, 12.0), (0.79, 10.0), (1.02, 9.0), (1.27, 8.0), (1.57, 7.0), (1.98, 6.0), (2.38, 5.5), (2.77, 5.0), (3.18, 4.5)];

/// The pitch proposed for the spots of a resistance seam through sheets of `thicknesses` (mm): of the row of
/// [`WELDS_PER_INCH`] nearest the thinnest. None for one thinner or thicker than the table gives.
pub fn proposed_seam_pitch(thicknesses: &[f64]) -> Option<f64> {
    let thin = thicknesses.iter().copied().reduce(f64::min)?;
    let ([(least, _), ..], [.., (most, _)]) = (&WELDS_PER_INCH, &WELDS_PER_INCH);
    // (a thickness is measured on the part: 3.18 may read a hair more)
    if !(thin >= least - CLEAR && thin <= most + CLEAR) {
        return None;
    }
    let near = WELDS_PER_INCH.iter().min_by(|a, b| (a.0 - thin).abs().total_cmp(&(b.0 - thin).abs()))?;
    Some(25.4 / near.1)
}

/// How many spots `width` wide `look` lays at `site`, and their pitch along it (mm), where each stands clear of the
/// next: spots in series for the symbol (ISO 2553:2019 5.8). None for a band, and for spots that overlap: a seam (5.9).
///
/// # Errors
/// [`SeamRefusal::Invalid`] for a path or a pitch no seam is laid on.
pub fn spots_in_series(site: &SeamSite, width: f64, look: SeamLook) -> Result<Option<(u16, f64)>> {
    let SeamLook::Spots { pitch } = look else { return Ok(None) };
    let tol = profiles::zone_tolerance()?;
    let [n, _] = affine::orthonormal_axes(site.normal, [1.0, 0.0, 0.0])?;
    let laid = lay(site.start, &site.path, n, tol)?;
    let spots = stations(&laid, pitch, tol)?;
    if neighbours(&spots).iter().any(|d| *d < width - CLEAR / 2.0) {
        return Ok(None);
    }
    let start = start_of(&laid)?;
    let closed = laid.last().is_some_and(|piece| len(sub(piece.ends().1, start)) <= tol);
    let pitch = if closed { laid.iter().map(Laid::length).sum::<f64>() / spots.len().max(1) as f64 } else { pitch };
    Ok(u16::try_from(spots.len()).ok().map(|count| (count, pitch)))
}

/// The radius `r` of round spots whose neighbours lie `apart`, held under half of that where two would
/// only touch.
fn clear_of(mut r: f64, apart: &[f64]) -> f64 {
    // (held for one pair it may touch at a closer one)
    while let Some(d) = apart.iter().find(|&d| (d - 2.0 * r).abs() < CLEAR / 2.0) {
        r = (d - CLEAR) / 2.0;
    }
    r
}

/// The nugget's depth when nothing else is given: half of each sheet.
///
/// AWS D8.1M:2021 (resistance spot welds of steel) clause 5.2.2: penetration must exceed 20 % of
/// each sheet's thickness, and full penetration is undesirable; it names no upper value, nor does
/// any other standard on hand (BS EN 1090-2 7.5.14.2 sizes only the diameter). Half is drawn as a
/// value well inside that range, for seams by the same rule as spots.
pub const NUGGET_DEPTH: f64 = 0.5;

/// What a seam shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeamShows {
    /// The marks on both outer faces (the default).
    Marks,
    /// The marks and the nugget, reaching `depth` (a fraction, over 0 and under 1) of each of the
    /// two sheets' thickness from the faying face.
    MarksAndNugget { depth: f64 },
    /// The nugget alone.
    Nugget { depth: f64 },
}

/// One seam weld.
#[derive(Debug, Clone, PartialEq)]
pub struct SeamWeld {
    /// Where the path starts, on the faying face between the first two sheets.
    pub start: [f64; 3],
    /// The path, piece by piece, on that face.
    pub path: Vec<SeamPiece>,
    /// That face's normal, from the first sheet into the next (need not be unit).
    pub normal: [f64; 3],
    /// Every sheet's thickness, in stack order along `normal`: at least two.
    pub thicknesses: Vec<f64>,
    /// The seam's width: the band's, or each spot's diameter.
    pub width: f64,
    pub look: SeamLook,
    pub shows: SeamShows,
    /// How far the marks' edge zone may reach from the path: the site's room to the faces' edges
    /// ([`SeamSite::room`]), so it is drawn on the faces; left no wider than the band, it is not
    /// drawn. `f64::INFINITY` draws it whole (`1.05` times half the width).
    pub room: f64,
}

/// Something about a seam the user should know, though it builds.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SeamNotice {
    /// The path turns a sharp corner at joint `joint` (the end of piece `joint - 1`), by `angle`
    /// radians about `normal`: a seam wheel cannot follow it; the band is rounded there.
    Corner { joint: usize, angle: f64 },
}

/// A seam's bodies, and what the user should know about it.
#[derive(Debug)]
pub struct Seam {
    pub pieces: Vec<SpotPiece>,
    pub notices: Vec<SeamNotice>,
}

/// The bodies of `seam`.
///
/// # Errors
/// [`SeamRefusal::Invalid`] for a start, path point or normal that is not finite, a zero normal,
/// fewer than two sheets, a thickness, width or pitch that is not finite and positive, an empty
/// path, a line of no length, an arc whose ends are not as far from its centre, or of a whole
/// circle, and sizes the model cannot hold, and a nugget on more than two sheets or with a depth
/// not over 0 and under 1; [`SeamRefusal::ArcTighterThanSeam`] for an arc tighter than the band.
/// The errors of the kernel calls otherwise.
pub fn seam_weld(seam: &SeamWeld) -> Result<Seam> {
    let (first, _) =
        check_sheets(&seam.thicknesses).map_err(|_| SeamRefusal::Invalid("fewer than two sheets, or a thickness that is not finite and positive"))?;
    if !positive(seam.width) {
        return bad("a seam width that is not finite and positive");
    }
    if seam.normal == [0.0; 3] || !seam.normal.iter().all(|v| v.is_finite()) {
        return bad("a seam normal that is zero or not finite");
    }
    let MarkTop::Flat { thickness } = MARKS.top else {
        return bad("seam marks that are not flat");
    };
    let tol = profiles::zone_tolerance()?;
    let [n, _] = affine::orthonormal_axes(seam.normal, [1.0, 0.0, 0.0])?;
    let laid = lay(seam.start, &seam.path, n, tol)?;
    let w = seam.width;
    let h = thickness * w;
    let mut radii = [MARKS.core, MARKS.band, MARKS.edge].map(|f| f * w / 2.0);
    if seam.room.is_nan() || seam.room <= 0.0 {
        return bad("a seam room that is not positive");
    }
    // the edge zone held to the room, never under the band (the weld's own size)
    radii[2] = radii[2].min(seam.room).max(radii[1]);
    let radii = seam.look.held(&laid, radii, tol)?;
    let edge_drawn = radii[2] - radii[1] >= tol;
    let t_u: f64 = seam.thicknesses.iter().skip(1).sum();
    let reach = laid.iter().map(Laid::reach).fold(0.0_f64, f64::max) + radii[2] + t_u + first + h;
    if !reach.is_finite() || reach > profiles::MAX_COORD {
        return bad("a seam so large that it passes the model's size limit");
    }
    if h < tol {
        return bad("a seam so narrow that its marks are thinner than the zone tolerance");
    }
    let notices = corners(&laid, n, tol / w)?;
    let (marks, depth) = match seam.shows {
        SeamShows::Marks => (true, None),
        SeamShows::MarksAndNugget { depth } => (true, Some(depth)),
        SeamShows::Nugget { depth } => (false, Some(depth)),
    };
    let depths = match depth {
        None => None,
        Some(f) => Some(nugget_depths(&seam.thicknesses, f, radii[1], tol)?),
    };
    let quarter = affine::rotation([0.0; 3], n, FRAC_PI_2)?;
    let loops = |r: f64, lift: [f64; 3]| -> Result<Vec<Vec<Curve>>> {
        match seam.look {
            SeamLook::Band => laid.iter().enumerate().map(|(i, piece)| piece.outline(i, r, radii[2], lift, n, &quarter)).collect(),
            SeamLook::Spots { pitch } => {
                let [_, x] = affine::orthonormal_axes(n, [1.0, 0.0, 0.0])?;
                Ok(stations(&laid, pitch, tol)?.into_iter().map(|q| vec![disc(add(q, lift), n, x, r)]).collect())
            }
        }
    };
    // the marks are prisms along n, the same on both faces, and the same for every length of a seam of
    // one length: built once for the path and the look as read in the frame at the path's start
    let _repeats = weld_repeat::Repeats::start();
    let Some(way) = laid.first().map(|piece| piece.tangents().0) else {
        return bad("a seam with no path");
    };
    let axes = [way, affine::apply_point(&quarter, way), n];
    let mut path: Vec<f64> = laid.iter().flat_map(|piece| piece.numbers(seam.start, axes)).collect();
    path.push(seam.look.pitch());
    path.extend(radii);
    let mut pieces = Vec::new();
    for (side, base) in [(SpotSide::Upper, t_u), (SpotSide::Lower, -first - h)].into_iter().filter(|_| marks) {
        let lift = scale(n, base);
        let made = weld_repeat::pieces("seam marks", &path, &weld_repeat::frame(axes, add(seam.start, lift)), || {
            let mut solids = Vec::new();
            for &r in radii.iter().take(if edge_drawn { 3 } else { 2 }) {
                let bodies = loops(r, lift)?
                    .iter()
                    .map(|outline| profiles::extrude_curves(outline, n, h, true))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                solids.push(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?);
            }
            let mut solids = solids.into_iter();
            let (Some(core), Some(band)) = (solids.next(), solids.next()) else {
                return bad("a seam zone not built");
            };
            let band_only = less(&band, &core)?;
            let mut made = vec![SpotPiece { body: core, zone: SpotZone::Core, side }, SpotPiece { body: band_only, zone: SpotZone::Band, side }];
            if let Some(edge) = solids.next() {
                made.push(SpotPiece { body: less(&edge, &band)?, zone: SpotZone::Edge, side });
            }
            Ok(made)
        })?;
        pieces.extend(made.into_iter().map(|piece| SpotPiece { side, ..piece }));
    }
    if let Some(depths) = depths {
        path.extend(depths);
        let body = weld_repeat::body("seam nugget", &path, &weld_repeat::frame(axes, seam.start), || {
            let lens = Lens { n, quarter, a: radii[1], depths };
            let bodies = match seam.look {
                SeamLook::Band => lens.along(&laid, &notices)?,
                SeamLook::Spots { pitch } => {
                    let [_, x] = affine::orthonormal_axes(n, [1.0, 0.0, 0.0])?;
                    stations(&laid, pitch, tol)?.into_iter().map(|q| lens.turned(q, x, n, TAU)).collect::<Result<Vec<_>>>()?
                }
            };
            Ok::<_, SeamRefusal>(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?)
        })?;
        pieces.push(SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through });
    }
    Ok(Seam { pieces, notices })
}

/// How far a nugget of half width `a` reaches into each of the two sheets `thicknesses`, `f` of each.
fn nugget_depths(thicknesses: &[f64], f: f64, a: f64, tol: f64) -> Result<[f64; 2]> {
    let [lower, upper] = *thicknesses else {
        return bad("a seam's nugget is drawn between two sheets only: choose the marks alone for more sheets");
    };
    if !(f.is_finite() && f > 0.0 && f < 1.0) {
        return bad("a seam nugget depth that is not over 0 and under 1");
    }
    if f * lower.min(upper) < tol {
        return bad("a seam nugget so shallow that it is thinner than the zone tolerance");
    }
    // a circular side deeper than half the width would pass its widest point before
    // the rim and bulge past the band
    if f * lower.max(upper) > a {
        return Err(SeamRefusal::NuggetDeeperThanWide { fits: a / lower.max(upper) });
    }
    Ok([f * lower, f * upper])
}

/// The nugget's section across the path: half width `a`, reaching `depths` (against `n`, along
/// it) from the faying face; `quarter` turns a quarter about unit `n`.
struct Lens {
    n: [f64; 3],
    quarter: affine::Matrix,
    a: f64,
    depths: [f64; 2],
}

impl Lens {
    /// The arc of one side of the lens from its rim at `p + a e` over to the far rim (`whole`), or
    /// to the line through `p` along `n` (half), on the side `sense` of the faying face: centred on
    /// that line, through the rims and the depth there. `e` is a unit vector square to `n`.
    fn side(&self, p: [f64; 3], e: [f64; 3], sense: f64, whole: bool) -> Result<Curve> {
        let h = self.depths[usize::from(sense > 0.0)];
        let r = (self.a * self.a + h * h) / (2.0 * h);
        let toward = scale(self.n, sense);
        let center = add(p, scale(toward, h - r));
        let half = self.a.det_atan2(r - h);
        // about n x e, from the rim at -e over the depth to the rim at e, so the depth side is
        // reached from the reference turning towards e
        let axis = affine::apply_point(&self.quarter, e);
        let axis = if sense > 0.0 { axis } else { scale(axis, -1.0) };
        let rim = |e: [f64; 3]| scale(add(scale(e, self.a), scale(toward, r - h)), 1.0 / r);
        Ok(if whole {
            Curve::Arc { center, axis, reference: rim(scale(e, -1.0)), radius: r, start: 0.0, end: 2.0 * half }
        } else {
            Curve::Arc { center, axis, reference: toward, radius: r, start: 0.0, end: half }
        })
    }

    /// The whole lens at `p`, across `e`.
    fn section(&self, p: [f64; 3], e: [f64; 3]) -> Result<Vec<Curve>> {
        Ok(vec![self.side(p, e, 1.0, true)?, self.side(p, scale(e, -1.0), -1.0, true)?])
    }

    /// The half lens at `p` on the side `e`, turned `angle` about the line through `p` along
    /// `axis` (`n` or `-n`).
    fn turned(&self, p: [f64; 3], e: [f64; 3], axis: [f64; 3], angle: f64) -> Result<Body> {
        let [down, up] = self.depths;
        let (bottom, top) = (add(p, scale(self.n, -down)), add(p, scale(self.n, up)));
        // the upper side runs from the top to the rim; the lower one is turned back to run from
        // the rim to the bottom
        let upper = self.side(p, e, 1.0, false)?;
        let Curve::Arc { center, axis: ax, radius, end, .. } = self.side(p, e, -1.0, false)? else {
            return bad("a seam nugget side that is not an arc");
        };
        let rim = scale(add(scale(e, self.a), scale(self.n, down - radius)), 1.0 / radius);
        let lower = Curve::Arc { center, axis: scale(ax, -1.0), reference: rim, radius, start: 0.0, end };
        let curves = [line(bottom, top), upper, lower];
        Ok(profiles::revolve_curves(&curves, p, axis, angle, angle < TAU, None)?)
    }

    /// The nugget's bodies along `laid`: each piece's lens swept along it, the round ends, and the
    /// outer side of every corner `notices` names.
    fn along(&self, laid: &[Laid], notices: &[SeamNotice]) -> Result<Vec<Body>> {
        let left = |t: [f64; 3]| affine::apply_point(&self.quarter, t);
        let mut out = Vec::new();
        for piece in laid {
            out.push(match *piece {
                Laid::Line { a, t, length, .. } => profiles::extrude_curves(&self.section(a, left(t))?, t, length, true)?,
                Laid::Arc { a, c, axis, u, sweep, .. } => profiles::revolve_curves(&self.section(a, u[0])?, c, axis, sweep, true, None)?,
            });
        }
        let (Some(first), Some(last)) = (laid.first(), laid.last()) else {
            return bad("a seam with no path");
        };
        // the start's half turn behind it from its left, the end's ahead of it from its right
        out.push(self.turned(first.ends().0, left(first.tangents().0), self.n, PI)?);
        out.push(self.turned(last.ends().1, scale(left(last.tangents().1), -1.0), self.n, PI)?);
        for notice in notices {
            let SeamNotice::Corner { joint, angle } = *notice;
            let Some(before) = joint.checked_sub(1).and_then(|i| laid.get(i)) else {
                continue;
            };
            let (at, s) = (before.ends().1, left(before.tangents().1));
            // a left turn opens on the right, a right turn on the left
            out.push(if angle > 0.0 { self.turned(at, scale(s, -1.0), self.n, angle)? } else { self.turned(at, s, scale(self.n, -1.0), -angle)? });
        }
        Ok(out)
    }
}

/// `a` less `b`, which lies inside it: never empty.
fn less(a: &Body, b: &Body) -> Result<Body> {
    solidcraft_kernel::boolean(a, b, BoolOp::Cut)?.ok_or(SeamRefusal::Invalid("a seam zone left empty"))
}

/// Where a seam sits: what [`SeamWeld`] needs, and the faces it was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct SeamSite {
    /// Where the path starts: where the seam's line leaves the picked sheet, on the faying face
    /// between the first two sheets where they touch (on sheets as found, the picked sheet's
    /// inner face).
    pub start: [f64; 3],
    /// The path, moved there along the line.
    pub path: Vec<SeamPiece>,
    /// The seam's unit normal, from the picked face into the stack.
    pub normal: [f64; 3],
    /// The sheets in stack order along `normal`, the picked one first.
    pub sheets: Vec<SpotSheet>,
    /// How far the path lies from the nearest edge of every face it crosses: at least half the
    /// width. Give it to [`SeamWeld::room`] so the edge zone is drawn on the faces. Infinite when
    /// no face has an edge.
    pub room: f64,
}

/// The site of a seam of `width` drawn from `start` along `path` on record face `face` of sheet
/// `picked`, the sheets of the stack listed in `sheets` (any order, at least two).
///
/// Every joint of the path (its start, and every piece's end) must be a spot site
/// ([`spot_site`]) on the same sheets and faces; the whole path must keep half the width from
/// every edge of every face it crosses, measured from each piece by the kernel's exact
/// curve-to-edges solve. The sheets are read, never changed: the solves run on each body's kernel
/// form, never on its record.
///
/// # Errors
/// [`SeamRefusal::Invalid`] for an empty path or a path point that is not finite, and the
/// refusals of [`seam_weld`] for the path itself, [`SeamRefusal::ArcTighterThanSeam`] included;
/// [`SeamRefusal::AtJoint`] with the spot's refusal at a joint; [`SeamRefusal::JointOnOtherFaces`],
/// [`SeamRefusal::PastFaceEdge`] and [`SeamRefusal::EdgeNotMeasured`] where the stack does not
/// take the seam. The errors of the kernel calls otherwise.
pub fn seam_site(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamSite> {
    site(sheets, picked, face, start, path, width, MARKS.edge * width / 2.0)
}

/// [`seam_site`] for a weld along the path whose widest part reaches `widest` from it: every arc
/// of the path must turn wider than that, by more than the zone tolerance, so the site never
/// takes an arc the weld's build refuses.
pub fn site(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64, widest: f64) -> Result<SeamSite> {
    if path.is_empty() {
        return bad("a seam with no path");
    }
    let joints: Vec<[f64; 3]> = std::iter::once(start).chain(path.iter().map(SeamPiece::to)).collect();
    if !joints.iter().flatten().all(|v| v.is_finite()) {
        return bad("a seam path point that is not finite");
    }
    let at = |joint: usize, p: [f64; 3]| spot_site(sheets, picked, face, p, width).map_err(|why| SeamRefusal::AtJoint { joint, why });
    let first = at(0, start)?;
    for (joint, &p) in joints.iter().enumerate().skip(1) {
        let here = at(joint, p)?;
        let same = here.sheets.len() == first.sheets.len()
            && here.sheets.iter().zip(&first.sheets).all(|(a, b)| (a.sheet, a.near, a.far) == (b.sheet, b.near, b.far));
        if !same {
            return Err(SeamRefusal::JointOnOtherFaces { joint });
        }
    }
    on_joints(sheets, first, start, path, width, widest)
}

/// [`site`] once every joint is a spot site on the same faces as the start's, `first`.
fn on_joints(sheets: &[&Body], first: SpotSite, start: [f64; 3], path: &[SeamPiece], width: f64, widest: f64) -> Result<SeamSite> {
    let tol = profiles::zone_tolerance()?;
    let n = first.normal;
    let laid = lay(start, path, n, tol)?;
    // an arc the build refuses: tighter than the weld's widest part
    for (i, piece) in laid.iter().enumerate() {
        if let Laid::Arc { radius, .. } = *piece
            && radius - widest <= tol
        {
            return Err(SeamRefusal::ArcTighterThanSeam { piece: i, fits: radius * width / widest });
        }
    }

    // every face crossed, at its level along the line from the picked face
    let mut level = 0.0;
    let mut faces = Vec::new();
    for s in &first.sheets {
        faces.push((s.sheet, s.near, level));
        level += s.thickness;
        faces.push((s.sheet, s.far, level));
    }
    let mut tightest: Option<(f64, usize, usize, usize)> = None;
    for (i, piece) in laid.iter().enumerate() {
        for &(sheet, f, level) in &faces {
            let Some(b) = sheets.get(sheet) else {
                continue;
            };
            let edges = b.rim_edges(&[f])?;
            if edges.is_empty() {
                continue;
            }
            let (helper, edge) = piece.helper(scale(n, level), n, width, tol)?;
            let Some(c) = b.closest_to_edge_of(&[], &edges, &helper, edge)? else {
                return Err(SeamRefusal::EdgeNotMeasured { piece: i, sheet, face: f });
            };
            if tightest.is_none_or(|(room, ..)| c.distance < room) {
                tightest = Some((c.distance, i, sheet, f));
            }
        }
    }
    if let Some((room, piece, sheet, face)) = tightest.filter(|(room, ..)| 2.0 * room < width) {
        return Err(SeamRefusal::PastFaceEdge { piece, sheet, face, width, fits: 2.0 * room });
    }

    // the path moved from the picked face to the faying face
    let shift = sub(first.at, start);
    Ok(SeamSite {
        start: first.at,
        path: path.iter().map(|p| p.moved(shift)).collect(),
        normal: n,
        sheets: first.sheets,
        room: tightest.map_or(f64::INFINITY, |(room, ..)| room),
    })
}

/// The site of a seam of `width` drawn from `start` along `path` on record face `face` of sheet
/// `picked`, on sheets that may be curved (T343, module docs): [`seam_site`]'s, with one line
/// through the stack from the start, every face it crosses single-valued over the seam's column
/// and no edge inside it. The edge zone is held to the band ([`SeamSite::room`] half the width)
/// where it would reach an edge.
///
/// # Errors
/// [`SeamRefusal::Invalid`] for an empty path or a path point that is not finite;
/// [`SeamRefusal::AtJoint`] with [`crate::weld_spot::spot_site_curved`]'s refusal at the start, and at a later
/// joint [`SpotRefusal::PointOffFace`] off the picked face or the sheets apart or overlapping
/// along the line there; [`SeamRefusal::ArcTighterThanSeam`]; [`SeamRefusal::FaceNotSingleValued`] and
/// [`SeamRefusal::EdgeInsideSeam`] where the stack does not take the seam. The errors of the
/// kernel calls otherwise.
pub fn seam_site_curved(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamSite> {
    curved_site(sheets, picked, face, start, path, width, true).map(|found| found.site)
}

/// [`seam_site_curved`] when `strict`, else the same on sheets as found: a gap or an overlap builds
/// and comes back as a notice past the zone tolerance, the largest read at the joints and at the
/// middle of each piece. It is read there as at the start, along the picked face's own normal: along
/// the start's line a gap looks wider the more the sheet has turned.
///
/// shortcut: a gap that is widest elsewhere than at those places is told as the largest of them; read
/// more places if a user meets one.
fn curved_site(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64, strict: bool) -> Result<SeamFound> {
    if path.is_empty() {
        return bad("a seam with no path");
    }
    if !std::iter::once(start).chain(path.iter().map(SeamPiece::to)).flatten().all(f64::is_finite) {
        return bad("a seam path point that is not finite");
    }
    let first = curved_spot(sheets, picked, face, start, width, strict).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })?;
    let u = first.site.normal;
    let tol = profiles::zone_tolerance()?;
    // every joint picked on the picked face, as the start is: a point off it would be seen along
    // the line as if it were on it
    let Some(&on) = sheets.get(picked) else {
        return bad("a picked sheet not in the list");
    };
    for (i, piece) in path.iter().enumerate() {
        let to = piece.to();
        if on.face_normal_at(face, solidcraft_kernel::api::record::Vec3::new(to[0], to[1], to[2]))?.is_none() {
            return Err(SeamRefusal::AtJoint { joint: i + 1, why: SpotRefusal::PointOffFace });
        }
    }
    // the path seen along the line: each point taken onto the plane square to it at the start
    let onto = |p: [f64; 3]| sub(p, scale(u, dot(sub(p, start), u)));
    let seen: Vec<SeamPiece> = path
        .iter()
        .map(|piece| match *piece {
            SeamPiece::Line { to } => SeamPiece::Line { to: onto(to) },
            SeamPiece::Arc { center, to, turn } => SeamPiece::Arc { center: onto(center), to: onto(to), turn },
        })
        .collect();
    let laid = lay(start, &seen, u, tol)?;
    let edge = MARKS.edge * width / 2.0;
    for (i, piece) in laid.iter().enumerate() {
        if let Laid::Arc { radius, .. } = *piece
            && radius - edge <= tol
        {
            return Err(SeamRefusal::ArcTighterThanSeam { piece: i, fits: radius * width / edge });
        }
    }
    let room = column_room(sheets, &first.site.sheets, &laid, u, width, tol)?;
    // the sheets touching along the line at every joint, as at the start (each face crossed is
    // single-valued over the column now): a curved sheet that lifts away from the next one along
    // the seam is refused when `strict`, else told
    let mut notices = Vec::new();
    keep_largest(&mut notices, &first.notices);
    for (i, (piece, seen)) in path.iter().zip(&laid).enumerate() {
        let at = |why: SpotRefusal| SeamRefusal::AtJoint { joint: i + 1, why };
        let off = |p: [f64; 3], way: [f64; 3]| crossed_sheets(sheets, on, face, p, way, scale(way, -1.0), tol, strict).map(|(_, _, notices)| notices);
        if strict {
            off(piece.to(), u).map_err(at)?;
            continue;
        }
        let from = along(seen.middle()?, u, -sheet_reach(on, width).map_err(at)?);
        let middle = on.face_hits_by_ray(from, u)?.into_iter().find(|h| one_skin(on, face, h.face)).map(|h| h.point);
        for p in middle.into_iter().chain([piece.to()]) {
            let own = on.face_normal_at(face, p.into())?.map_or(u, |n| [-n.x, -n.y, -n.z]);
            keep_largest(&mut notices, &off(p, own).or_else(|_| off(p, u)).map_err(at)?);
        }
    }
    let shift = sub(first.site.at, start);
    let site = SeamSite { start: first.site.at, path: seen.iter().map(|p| p.moved(shift)).collect(), normal: u, sheets: first.site.sheets, room };
    let gaps = if notices.is_empty() { Vec::new() } else { first.fit.gaps };
    Ok(SeamFound { site, notices, gaps })
}

/// The room [`SeamSite::room`] of a seam of `width` along `laid`, seen along unit `u`, on the faces
/// of `on`: infinite where every face is single-valued over the column of the edge zone with no
/// edge inside it (module docs), half the width where the band's column is that and the edge
/// zone's is not.
///
/// # Errors
/// [`SeamRefusal::EdgeInsideSeam`] and [`SeamRefusal::FaceNotSingleValued`] for a face the band's
/// column does not take.
fn column_room(sheets: &[&Body], on: &[SpotSheet], laid: &[Laid], u: [f64; 3], width: f64, tol: f64) -> Result<f64> {
    let (band, edge) = (width / 2.0, MARKS.edge * width / 2.0);
    let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2)?;
    let reach = column_reach(sheets, on, laid, u, width)?;
    let ends = (start_of(laid)?, [-reach, reach], tol);
    let wide = column(laid, u, &quarter, edge, reach)?;
    let strips = strips(laid, u, reach)?;
    let mut narrow: Option<Body> = None;
    let mut room = f64::INFINITY;
    for s in on {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for f in [s.near, s.far] {
            // a flat or a round face says so itself; any other is cut to prove it
            if let Some(strips) = &strips
                && clear_by_surface(b, f, laid, strips, u, [edge, reach], tol)?
            {
                continue;
            }
            let sheet = face_sheet(b, f, tol)?;
            if under(&sheet, &wide, u, ends)? == Under::Fits {
                continue;
            }
            // the edge zone does not fit: the band must
            if narrow.is_none() {
                narrow = Some(column(laid, u, &quarter, band, reach)?);
            }
            let Some(narrow) = narrow.as_ref() else {
                return bad("a seam column not built");
            };
            match under(&sheet, narrow, u, ends)? {
                Under::Fits => room = band,
                Under::EdgeInside => return Err(SeamRefusal::EdgeInsideSeam { sheet: s.sheet, face: f }),
                Under::NotSingleValued => return Err(SeamRefusal::FaceNotSingleValued { sheet: s.sheet, face: f }),
            }
        }
    }
    Ok(room)
}

/// Each piece of `laid` as the flat strip it sweeps along unit `u`, `reach` each way: the column of a
/// radius is all within that radius of them. `None` where a piece is an arc.
fn strips(laid: &[Laid], u: [f64; 3], reach: f64) -> Result<Option<Vec<Body>>> {
    let mut out = Vec::new();
    for piece in laid {
        let Laid::Line { a, b, .. } = *piece else { return Ok(None) };
        let [low, high] = [-reach, reach].map(|s| scale(u, s));
        let (p, q, r, s) = (add(a, low), add(b, low), add(b, high), add(a, high));
        out.push(profiles::planar_faces(&[line(p, q), line(q, r), line(r, s), line(s, p)])?);
    }
    Ok(Some(out))
}

/// Whether face `f` of `b` fits the column `edge` wide and `reach` long of the straight pieces `laid`
/// ([`Under::Fits`]) by its surface and its edges alone: a plane, or a cylinder within an eighth of a
/// turn of the line ([`told_by_surface`]), is one single-valued piece in the column; the face holds the
/// path's start, so with none of its edges in the column (`strips`) it holds all of that piece. False
/// where they do not say.
fn clear_by_surface(b: &Body, f: usize, laid: &[Laid], strips: &[Body], u: [f64; 3], [edge, reach]: [f64; 2], tol: f64) -> Result<bool> {
    let start = start_of(laid)?;
    let across = match face_surface(b, f) {
        Some(FaceSurface::Plane { .. }) => edge,
        Some(FaceSurface::Cylinder { axis, .. }) => {
            let [low, high] = spread(laid, start, cross(u, axis.vec().into()));
            high.max(-low) + edge
        }
        _ => return Ok(false),
    };
    let hits = b.face_hits_by_ray(along(start, u, -reach), u)?;
    let Some(at) = hits.iter().find(|h| h.face == f).map(|h| h.point) else { return Ok(false) };
    if !told_by_surface(b, f, at, u, across, tol).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })? {
        return Ok(false);
    }
    for e in b.rim_edges(&[f])? {
        for strip in strips {
            if strip.closest_to_edge_of(&[0], &[], b, e)?.is_none_or(|c| c.distance < edge + tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// How far the path `laid` reaches from `from` along the unit direction `way`, lowest and highest (an
/// arc: its whole circle).
fn spread(laid: &[Laid], from: [f64; 3], way: [f64; 3]) -> [f64; 2] {
    let level = |p: [f64; 3]| dot(sub(p, from), way);
    laid.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], piece| {
        let [a, b] = match *piece {
            Laid::Line { a, b, .. } => [level(a).min(level(b)), level(a).max(level(b))],
            Laid::Arc { c, radius, .. } => [level(c) - radius, level(c) + radius],
        };
        [low.min(a), high.max(b)]
    })
}

/// A seam's site on sheets as found: the site, and what to tell the user.
#[derive(Debug, Clone, PartialEq)]
pub struct SeamFound {
    pub site: SeamSite,
    /// What was off, sheets by their place in the list given to [`seam_site_as_found`]: for each
    /// sheet, the largest gap and the largest overlap read at the path's joints (a sheet tilted
    /// across the path can be apart at one end and pressed in at the other), and each tilted face
    /// once, at its largest tilt.
    pub notices: Vec<SpotNotice>,
    /// The gap at each faying face along the seam's line at its start, however small (negative
    /// where the sheets overlap), as [`crate::weld_spot::SpotFit::gaps`]: the nugget is centred in
    /// the first. Empty where nothing was off.
    pub gaps: Vec<f64>,
}

/// [`seam_site`] on sheets as found (#23629, as [`spot_site_as_found`] takes a spot): every joint
/// is a [`spot_site_as_found`] site on the same sheets and faces, so a gap or an overlap between
/// sheets, or a flat face tilted off square to the seam's line, builds and comes back as a notice
/// past the zone tolerance. Where nothing was off, the site is [`seam_site`]'s. Otherwise the
/// path's room is its column's on every face crossed, as on curved sheets ([`seam_site_curved`]):
/// the faces are planes at any level and tilt, so the room is read from where they are, not from
/// levels along the line; it is infinite, or half the width where only the band fits.
///
/// Gaps and overlaps are read at the joints and at the middle of every arc. Between planes the
/// gap along a line changes linearly, so a line's largest is at a joint. shortcut: along an arc it
/// is a sinusoid of the angle and can peak elsewhere between its ends than the middle; its three
/// readings fix it, so solve for its peak if a user meets one off by more than the middle shows.
///
/// On sheets that are not flat, the site is [`seam_site_curved`]'s, a gap or an overlap told in the
/// same way (W81).
///
/// # Errors
/// [`SeamRefusal::Invalid`] for an empty path or a path point that is not finite;
/// [`SeamRefusal::AtJoint`] with [`spot_site_as_found`]'s refusal at a joint (an arc's middle named
/// by the joint the arc ends at); [`seam_site`]'s where nothing was off; on curved sheets
/// [`seam_site_curved`]'s, but for the sheets apart or overlapping;
/// [`SeamRefusal::JointOnOtherFaces`], [`SeamRefusal::ArcTighterThanSeam`],
/// [`SeamRefusal::EdgeInsideSeam`] and [`SeamRefusal::FaceNotSingleValued`] where the stack does
/// not take the seam. The errors of the kernel calls otherwise.
pub fn seam_site_as_found(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamFound> {
    if path.is_empty() {
        return bad("a seam with no path");
    }
    let joints: Vec<[f64; 3]> = std::iter::once(start).chain(path.iter().map(SeamPiece::to)).collect();
    if !joints.iter().flatten().all(|v| v.is_finite()) {
        return bad("a seam path point that is not finite");
    }
    match flat_as_found(sheets, picked, face, start, path, width) {
        Err(SeamRefusal::AtJoint { why: SpotRefusal::FaceNotFlat { .. }, .. }) => curved_site(sheets, picked, face, start, path, width, false),
        found => found,
    }
}

/// [`seam_site_as_found`] on flat sheets (module docs).
fn flat_as_found(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamFound> {
    let at = |joint: usize, p: [f64; 3]| spot_site_as_found(sheets, picked, face, p, width).map_err(|why| SeamRefusal::AtJoint { joint, why });
    let first = at(0, start)?;
    let tol = profiles::zone_tolerance()?;
    let u = first.site.normal;
    let laid = lay(start, path, u, tol)?;
    // every joint, and the middle of every arc (between planes a gap along an arc can peak there),
    // each named by the joint the piece ends at
    let mut points = Vec::new();
    for (i, piece) in laid.iter().enumerate() {
        if matches!(piece, Laid::Arc { .. }) {
            points.push((i + 1, piece.middle()?));
        }
        let (_, b) = piece.ends();
        points.push((i + 1, b));
    }
    let mut notices = Vec::new();
    keep_largest(&mut notices, &first.notices);
    for (joint, p) in points {
        let here = at(joint, p)?;
        let same = here.site.sheets.len() == first.site.sheets.len()
            && here.site.sheets.iter().zip(&first.site.sheets).all(|(a, b)| (a.sheet, a.near, a.far) == (b.sheet, b.near, b.far));
        if !same {
            return Err(SeamRefusal::JointOnOtherFaces { joint });
        }
        keep_largest(&mut notices, &here.notices);
    }
    if notices.is_empty() {
        // nothing off: the strict site, its room measured to the faces' edges
        let site = on_joints(sheets, first.site, start, path, width, MARKS.edge * width / 2.0)?;
        return Ok(SeamFound { site, notices, gaps: Vec::new() });
    }
    let edge = MARKS.edge * width / 2.0;
    for (i, piece) in laid.iter().enumerate() {
        if let Laid::Arc { radius, .. } = *piece
            && radius - edge <= tol
        {
            return Err(SeamRefusal::ArcTighterThanSeam { piece: i, fits: radius * width / edge });
        }
    }
    let room = column_room(sheets, &first.site.sheets, &laid, u, width, tol)?;
    // the path moved from the picked face to where the line leaves the picked sheet
    let shift = sub(first.site.at, start);
    let site = SeamSite { start: first.site.at, path: path.iter().map(|p| p.moved(shift)).collect(), normal: u, sheets: first.site.sheets, room };
    Ok(SeamFound { site, notices, gaps: first.fit.gaps })
}

/// Adds `from` to `into`, keeping one notice per kind and sheet (per face for a tilt): the largest.
fn keep_largest(into: &mut Vec<SpotNotice>, from: &[SpotNotice]) {
    let size = |n: SpotNotice| match n {
        SpotNotice::Gap { gap, .. } => gap,
        SpotNotice::Overlap { overlap, .. } => overlap,
        SpotNotice::Tilted { angle, .. } => angle,
    };
    for &n in from {
        let same = into.iter_mut().find(|m| match (**m, n) {
            (SpotNotice::Gap { sheet: a, .. }, SpotNotice::Gap { sheet: b, .. })
            | (SpotNotice::Overlap { sheet: a, .. }, SpotNotice::Overlap { sheet: b, .. }) => a == b,
            (SpotNotice::Tilted { sheet: a, face: f, .. }, SpotNotice::Tilted { sheet: b, face: g, .. }) => (a, f) == (b, g),
            _ => false,
        });
        match same {
            None => into.push(n),
            Some(m) if size(n) > size(*m) => *m = n,
            Some(_) => {}
        }
    }
}

/// The bodies of a seam of `width` showing `shows` on sheets as found ([`seam_site_as_found`]):
/// where nothing was off, [`seam_weld_on`]'s; otherwise each mark zone is cut from the real outer
/// face's part in the seam's column, thickened by the marks' thickness, as on curved sheets, so
/// the marks lie on the faces where they are (none buried, none floating), and the nugget is
/// [`seam_weld`]'s lens centred in the middle of the first gap at the seam's start (of an overlap,
/// where the sheets are pressed in), as a spot's ball is.
///
/// shortcut: the lens keeps the gap at the start all along the seam; on a sheet tilted across the
/// path the gap changes along it. Follow it piece by piece if a user needs the nugget there.
///
/// # Errors
/// [`seam_weld_on`]'s, and [`seam_weld`]'s for the nugget.
pub fn seam_weld_fitted(sheets: &[&Body], found: &SeamFound, width: f64, shows: SeamShows) -> Result<Seam> {
    seam_laid_fitted(sheets, found, width, SeamLook::Band, shows)
}

/// [`seam_weld_fitted`]'s bodies in the look `look`: one band, or spots at a pitch.
///
/// # Errors
/// [`seam_weld_fitted`]'s, and [`SeamRefusal::Invalid`] for a pitch that is not finite and positive.
pub fn seam_laid_fitted(sheets: &[&Body], found: &SeamFound, width: f64, look: SeamLook, shows: SeamShows) -> Result<Seam> {
    if found.notices.is_empty() {
        return seam_laid_on(sheets, &found.site, width, look, shows);
    }
    let site = &found.site;
    let depth = match shows {
        SeamShows::Marks => return marks_on_faces(sheets, site, width, look),
        SeamShows::MarksAndNugget { depth } | SeamShows::Nugget { depth } => depth,
    };
    let gap = found.gaps.first().copied().unwrap_or(0.0);
    if !all_planes(sheets, &site.sheets).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })? {
        return on_curved(sheets, site, gap, width, (look, shows));
    }
    let shift = scale(site.normal, gap / 2.0);
    let nugget = seam_weld(&SeamWeld {
        start: add(site.start, shift),
        path: site.path.iter().map(|p| p.moved(shift)).collect(),
        normal: site.normal,
        thicknesses: site.sheets.iter().map(|s| s.thickness).collect(),
        width,
        look,
        shows: SeamShows::Nugget { depth },
        room: site.room,
    })?;
    if !matches!(shows, SeamShows::MarksAndNugget { .. }) {
        return Ok(nugget);
    }
    let mut seam = marks_on_faces(sheets, site, width, look)?;
    seam.pieces.extend(nugget.pieces);
    Ok(seam)
}

/// The bodies of a seam of `width` showing `shows` on `site`, the site of its `sheets`
/// ([`seam_site_curved`] or [`seam_site`]). Where every face the seam's line crosses is a plane
/// square to it, they are [`seam_weld`]'s (a band); otherwise each mark zone is cut by the seam's
/// column of its radius from the outer face's part in the widest column, thickened by the marks'
/// thickness (module docs).
///
/// # Errors
/// [`seam_weld`]'s; on curved sheets also [`SeamRefusal::NotBuiltOnCurved`] for a nugget where
/// [`nugget_builds`] says no, and the kernel's refusal of a thickening.
pub fn seam_weld_on(sheets: &[&Body], site: &SeamSite, width: f64, shows: SeamShows) -> Result<Seam> {
    seam_laid_on(sheets, site, width, SeamLook::Band, shows)
}

/// [`seam_weld_on`]'s bodies in the look `look`: one band, or spots at a pitch.
///
/// # Errors
/// [`seam_weld_on`]'s, and [`SeamRefusal::Invalid`] for a pitch that is not finite and positive.
pub fn seam_laid_on(sheets: &[&Body], site: &SeamSite, width: f64, look: SeamLook, shows: SeamShows) -> Result<Seam> {
    let weld = SeamWeld {
        start: site.start,
        path: site.path.clone(),
        normal: site.normal,
        thicknesses: site.sheets.iter().map(|x| x.thickness).collect(),
        width,
        look,
        shows,
        room: site.room,
    };
    if flat_stack(sheets, site)? {
        return seam_weld(&weld);
    }
    on_curved(sheets, site, 0.0, width, (look, shows))
}

/// [`seam_laid_on`]'s bodies on sheets not all flat, `gap` apart at the seam's start: the marks on the
/// faces as they are, the nugget in the middle of the gap.
fn on_curved(sheets: &[&Body], site: &SeamSite, gap: f64, width: f64, (look, shows): (SeamLook, SeamShows)) -> Result<Seam> {
    let (marks, depth) = match shows {
        SeamShows::Marks => return marks_on_faces(sheets, site, width, look),
        SeamShows::MarksAndNugget { depth } => (true, depth),
        SeamShows::Nugget { depth } => (false, depth),
    };
    let body = nugget_on_rolled(sheets, site, gap, width, (look, depth))?;
    let mut seam = if marks { marks_on_faces(sheets, site, width, look)? } else { Seam { pieces: Vec::new(), notices: Vec::new() } };
    seam.pieces.push(SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through });
    Ok(seam)
}

/// Whether a seam from `start` on the faying face along `path`, its line `u` through the sheets `on`, can
/// show its nugget: between two flat sheets, or two round ones along one straight run, level along their
/// axis or square to it.
pub(crate) fn nugget_builds(sheets: &[&Body], on: &[SpotSheet], start: [f64; 3], u: [f64; 3], path: &[SeamPiece]) -> bool {
    let rolled = || -> Result<bool> {
        let [SeamPiece::Line { to }] = *path else { return Ok(false) };
        let tol = profiles::zone_tolerance()?;
        let seen = SeamPiece::Line { to: along(to, u, -dot(sub(to, start), u)) };
        Ok(rolled_run(sheets, on, &lay(start, &[seen], u, tol)?, u, tol)?.is_some())
    };
    on.len() == 2 && (all_planes(sheets, on).unwrap_or(false) || rolled().unwrap_or(false))
}

/// The first sheet's inner face where the seam `laid`, seen along unit `u`, is one straight run on round
/// sheets, and whether it runs round them, square to their axis, or level along it, both within [`TOUCH`].
/// `None` for any other seam.
fn rolled_run(sheets: &[&Body], on: &[SpotSheet], laid: &[Laid], u: [f64; 3], tol: f64) -> Result<Option<(Round, bool)>> {
    let [Laid::Line { a, t, length, .. }] = *laid else { return Ok(None) };
    let mut faces = Vec::new();
    for s in on {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for face in [s.near, s.far] {
            let Some(round) = Round::at(b, face, a, u, tol) else { return Ok(None) };
            faces.push(round);
        }
    }
    let Some(&inner) = faces.get(1) else { return Ok(None) };
    if faces.iter().any(|f| dot(f.way, inner.way) < 0.0 || len(cross(f.axis, inner.axis)) > SQUARE) {
        return Ok(None);
    }
    let r = inner.radius;
    // how far a run across the axis falls away from the line it is seen as, and one round it from square
    let across = length * dot(t, cross(u, inner.axis));
    if across * across <= 2.0 * r * TOUCH {
        return Ok(Some((inner, false)));
    }
    // (sheets about axes apart part from each other round the turn)
    let apart = faces.iter().map(|f| len(sub(f.centre, inner.centre))).fold(0.0_f64, f64::max);
    let square = (length * dot(t, inner.axis)).abs() <= TOUCH;
    Ok((square && length < r && apart * length * length <= 2.0 * r * r * TOUCH).then_some((inner, true)))
}

/// The nugget of a seam of `width` round two tubes lapped one in the other (H70), reaching `depth` (a fraction) of each of
/// `thicknesses`, the inner one's and the outer one's, along `run` on the faying face: [`seam_weld`]'s lens turned about
/// the axis, or carried along as a screw goes where the run climbs, with the half lens turned half round at each end; none
/// where the run closes.
pub(crate) fn nugget_round(thicknesses: [f64; 2], depth: f64, width: f64, run: &Slant) -> Result<Body> {
    if !positive(width) {
        return bad("a seam width that is not finite and positive");
    }
    let (tol, a, r) = (profiles::zone_tolerance()?, MARKS.band * width / 2.0, run.radius);
    let [down, up] = nugget_depths(&thicknesses, depth, a, tol)?;
    if a >= r {
        return bad("a seam as wide or as long as the round sheets it is on");
    }
    // the rims lie on the faying face as it falls away across the run, held as in [`nugget_on_rolled`]
    let level = (-round_dome::sag(r, a * run.steep(r))).max((-0.5 * down).max(up - a));
    let n: [f64; 3] = run.out.into();
    let at = along(run.at(0.0).into(), n, level);
    let Some((plane, _)) = run.section(at.into(), run.out) else {
        return bad("a seam round a tube by no length");
    };
    let (left, centre, about): ([f64; 3], [f64; 3], [f64; 3]) = (plane.x.into(), run.centre.into(), run.axis.into());
    let lens = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, a, depths: [down + level, up - level] };
    let climbs = run.rise.abs() > 0.0;
    let build = || -> Result<Body> {
        let whole = if climbs {
            let section = lens_section(a, down + level, up - level);
            solidcraft_kernel::sweep_helix(&plane, &section, run.centre, run.axis, run.pitch(), run.turns())?
        } else {
            profiles::revolve_curves(&lens.section(at, left)?, centre, about, run.angle, true, None)?
        };
        if !climbs && run.angle >= TAU - 1e-9 {
            return Ok(whole);
        }
        let to_end = affine::then(&affine::rotation(centre, about, run.angle)?, &affine::translation(scale(about, run.rise))?)?;
        let last = solidcraft_kernel::transform_matrix(&lens.turned(at, scale(left, -1.0), n, PI)?, to_end)?;
        Ok(solidcraft_kernel::union_all(&[&whole, &lens.turned(at, left, n, PI)?, &last])?)
    };
    let sizes = [r, a, down, up, run.angle, run.rise];
    weld_repeat::body("seam nugget round tubes", &sizes, &weld_repeat::frame([about, cross(about, n), n], at), build)
}

/// The nugget of a seam of `width` on two cones lapped one in the other (H102), as [`nugget_round`] is of tubes: `at` its start on the
/// faying face and the unit direction there from the first of `thicknesses` into the second, `wall` that face, `course` its run.
pub(crate) fn nugget_on_cone(
    thicknesses: [f64; 2],
    depth: f64,
    width: f64,
    (at, n): ([f64; 3], [f64; 3]),
    wall: &Taper,
    course: Course,
) -> Result<Body> {
    if !positive(width) {
        return bad("a seam width that is not finite and positive");
    }
    let (tol, a) = (profiles::zone_tolerance()?, MARKS.band * width / 2.0);
    let on = at.into();
    let (Some(out), Some(dir), Some(end)) = (wall.out(on), wall.sets_off(on, course), wall.ends(on, course)) else {
        return bad("a seam on a cone's own axis");
    };
    let r = wall.round(on).min(wall.round(end));
    if a >= r {
        return bad("a seam as wide or as long as the round sheets it is on");
    }
    let [down, up] = nugget_depths(&thicknesses, depth, a, tol)?;
    if matches!(course, Course::Askew { .. }) {
        return nugget_askew([down, up], a, (at, n), wall, course);
    }
    // along the wall the rims lie on the faying face as it falls away across the run, held as in [`nugget_on_rolled`]; round it the
    // face is straight there
    let falls = if dot(out.into(), n) > 0.0 { -1.0 } else { 1.0 };
    let level = match course {
        Course::Round(_) => 0.0,
        _ => (falls * round_dome::sag(r, a)).clamp((-0.5 * down).max(up - a).min(0.0), (0.5 * up).min(a - down).max(0.0)),
    };
    let (at, dir): ([f64; 3], [f64; 3]) = (along(at, n, level), dir.into());
    let left = cross(n, dir);
    let lens = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, a, depths: [down + level, up - level] };
    let (section, foot): (_, [f64; 3]) = (lens.section(at, left)?, wall.foot(on).into());
    let (whole, to_end) = match course {
        Course::Round(angle) => {
            let about = scale(wall.axis.into(), angle.signum());
            let whole = profiles::revolve_curves(&section, foot, about, angle.abs(), true, None)?;
            if angle.abs() >= TAU - 1e-9 {
                return Ok(whole);
            }
            (whole, affine::rotation(foot, about, angle.abs())?)
        }
        _ => {
            let length = course.goes().1.abs();
            (profiles::extrude_curves(&section, dir, length, true)?, affine::translation(scale(dir, length))?)
        }
    };
    let last = solidcraft_kernel::transform_matrix(&lens.turned(at, scale(left, -1.0), n, PI)?, to_end)?;
    Ok(solidcraft_kernel::union_all(&[&whole, &lens.turned(at, left, n, PI)?, &last])?)
}

/// [`nugget_on_cone`] along a run that climbs its cone askew (H120), `down` and `up` deep and `a` out to each side: the lens square to the
/// run at places along it, its rims on the faying face there, lofted through them, and half of it turned half round at each end.
fn nugget_askew([down, up]: [f64; 2], a: f64, (at, n): ([f64; 3], [f64; 3]), wall: &Taper, course: Course) -> Result<Body> {
    let falls = if wall.out(at.into()).is_some_and(|out| dot(out.into(), n) > 0.0) { -1.0 } else { 1.0 };
    let Some(places) = wall.stations(at.into(), course, -falls) else {
        return bad("a seam on a cone's own axis");
    };
    let mut sections = Vec::with_capacity(places.len());
    let mut ends: Vec<([f64; 3], [f64; 3], [f64; 3], [f64; 2])> = Vec::with_capacity(places.len());
    for (place, dir) in places {
        let off = falls * round_dome::sag(wall.round(place.at), a * wall.steep(place.at, course));
        let level = off.clamp((-0.5 * down).max(up - a).min(0.0), (0.5 * up).min(a - down).max(0.0));
        let n: [f64; 3] = place.out.into();
        let (at, depths) = (along(place.at.into(), n, level), [down + level, up - level]);
        let mut plane = place.section(dir, place.out);
        plane.origin = at.into();
        ends.push((at, n, plane.x.into(), depths));
        sections.push((plane, lens_section(a, depths[0], depths[1])));
    }
    let end = |k: usize, sense: f64| -> Result<Body> {
        let (at, n, left, depths) = ends[k];
        let lens = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, a, depths };
        lens.turned(at, scale(left, sense), n, PI)
    };
    let whole = solidcraft_kernel::loft_regions(&sections)?;
    Ok(solidcraft_kernel::union_all(&[&whole, &end(0, 1.0)?, &end(ends.len() - 1, -1.0)?])?)
}

/// The nugget of the seam of `width` at `site` on round sheets `gap` apart: [`seam_weld`]'s lens, its rims
/// on the faying face as it curves. Along the sheets' axis it is swept straight; round them it is turned
/// about their axis. Its ends are the half lens turned half round, as on flat sheets. Of a row of spots
/// it is the whole lens at each spot.
///
/// shortcut: where the sheets curve so tightly that the rims would lie past half the nugget's depth, they
/// are held there, a little off the faying face; follow it if a user welds a tube that small.
fn nugget_on_rolled(sheets: &[&Body], site: &SeamSite, gap: f64, width: f64, (look, depth): (SeamLook, f64)) -> Result<Body> {
    if !positive(width) {
        return bad("a seam width that is not finite and positive");
    }
    let (tol, u, a) = (profiles::zone_tolerance()?, site.normal, MARKS.band * width / 2.0);
    let thicknesses: Vec<f64> = site.sheets.iter().map(|x| x.thickness).collect();
    let [down, up] = nugget_depths(&thicknesses, depth, a, tol)?;
    let laid = lay(site.start, &site.path, u, tol)?;
    let (Some((face, round)), [Laid::Line { t, length, .. }]) = (rolled_run(sheets, &site.sheets, &laid, u, tol)?, &laid[..]) else {
        if let Some(body) = nugget_on_faces(sheets, site, &laid, (gap, width), (look, depth))? {
            return Ok(body);
        }
        return Err(SeamRefusal::NotBuiltOnCurved("a seam's nugget askew to the sheets' axis, round a corner or on sheets that are not round,"));
    };
    let (t, length) = (*t, *length);
    let at = along(site.start, u, gap / 2.0);
    let r = len(sub(at, face.centre));
    if a >= r || (round && length >= r) {
        return bad("a seam as wide or as long as the round sheets it is on");
    }
    // how far round the sheets a point `x` along the path as it is seen lies
    let round_by = |x: f64| x.det_atan2((r * r - x * x).sqrt());
    // a row's spots, by how far along the path each is
    let spots: Option<Vec<f64>> = match look {
        SeamLook::Band => None,
        SeamLook::Spots { pitch } => Some(stations(&laid, pitch, tol)?.into_iter().map(|q| affine::distance_along(site.start, t, q)).collect()),
    };
    let (a, [down, up]) = match &spots {
        None => (a, [down, up]),
        Some(spots) => {
            // (round the sheets two rims meet where their planes do, half way round)
            let apart = |pair: &[f64]| match *pair {
                [x, y] if round => 2.0 * r * ((round_by(y) - round_by(x)) / 2.0).det_tan(),
                [x, y] => y - x,
                _ => f64::INFINITY,
            };
            let a = clear_of(a, &spots.windows(2).map(apart).collect::<Vec<_>>());
            (a, nugget_depths(&thicknesses, depth, a, tol)?)
        }
    };
    // the rims' level: under the path's where the sheets fall away from it, over it in a hollow
    let sag = r - (r * r - a * a).sqrt();
    let level = if round {
        0.0
    } else {
        (if face.outward(u) { -sag } else { sag }).min((0.5 * up).min(a - down)).max((-0.5 * down).max(up - a))
    };
    let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2)?;
    let left = affine::apply_point(&quarter, t);
    let build = || -> Result<Body> {
        let lens = Lens { n: u, quarter, a, depths: [down + level, up - level] };
        let bodies = if let Some(spots) = &spots {
            let axis = cross(face.way, t);
            let spot = |&x: &f64| -> Result<Body> {
                if !round {
                    return lens.turned(along(along(at, u, level), t, x), left, u, TAU);
                }
                let turn = affine::rotation([0.0; 3], axis, round_by(x))?;
                let n = affine::apply_point(&turn, u);
                let there = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, ..lens };
                let on = affine::apply_point(&affine::rotation(face.centre, axis, round_by(x))?, at);
                there.turned(on, affine::apply_point(&turn, left), n, TAU)
            };
            spots.iter().map(spot).collect::<Result<Vec<_>>>()?
        } else if round {
            let axis = cross(face.way, t);
            let angle = round_by(length);
            let turn = affine::rotation([0.0; 3], axis, angle)?;
            let n = affine::apply_point(&turn, u);
            let last = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, ..lens };
            let end = affine::apply_point(&affine::rotation(face.centre, axis, angle)?, at);
            vec![
                profiles::revolve_curves(&lens.section(at, left)?, face.centre, axis, angle, true, None)?,
                lens.turned(at, left, u, PI)?,
                last.turned(end, scale(affine::apply_point(&turn, left), -1.0), n, PI)?,
            ]
        } else {
            let from = along(at, u, level);
            lens.along(&[Laid::Line { a: from, b: along(from, t, length), t, length }], &[])?
        };
        Ok(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?)
    };
    let sizes = [f64::from(u8::from(round)), f64::from(u8::from(face.outward(u))), r, length, a, down, up, look.pitch()];
    weld_repeat::body("seam nugget on round sheets", &sizes, &weld_repeat::frame([t, left, u], at), build)
}

/// [`nugget_on_rolled`] along straight runs `laid` between sheets of any other form (a dished head, a free form; H120): the lens square to
/// the run and to the faying face at places along it, its rims on that face there, lofted through them, and half of it turned half round
/// at each end of a run; of a row of spots the whole lens at each. `None` where the faying face is flat or a tube's.
fn nugget_on_faces(
    sheets: &[&Body],
    site: &SeamSite,
    laid: &[Laid],
    (gap, width): (f64, f64),
    (look, depth): (SeamLook, f64),
) -> Result<Option<Body>> {
    const OFF: &str =
        "a seam's nugget that leaves the face its sheets meet on, or is too wide for it: click its ends nearer together, or make it narrower";
    let Some((first, body)) = site.sheets.first().and_then(|s| Some((s, *sheets.get(s.sheet)?))) else { return Ok(None) };
    let runs = laid.iter().map(|piece| if let Laid::Line { a, b, t, .. } = *piece { Some(([a, b], t)) } else { None });
    let Some(runs) = runs.collect::<Option<Vec<_>>>().filter(|_| any_form(body, first.far)) else { return Ok(None) };
    let (tol, u, a) = (profiles::zone_tolerance()?, site.normal, MARKS.band * width / 2.0);
    let line = (u, column_reach(sheets, &site.sheets, laid, u, width)?);
    let off = |why: FusionRefusal| if let FusionRefusal::Kernel(why) = why { SeamRefusal::Kernel(why) } else { SeamRefusal::Invalid(OFF) };
    let read = |seen: &[[f64; 3]], way: [f64; 3]| faying_places(body, first.far, seen, way, line, a).map_err(off);
    let thicknesses: Vec<f64> = site.sheets.iter().map(|x| x.thickness).collect();
    // the lens `a` out at a place of the run, and its middle
    let lens = |(place, _, drop): &(Place, Vec3, f64), a: f64| -> Result<([f64; 3], Lens)> {
        let [down, up] = nugget_depths(&thicknesses, depth, a, tol)?;
        let level = (-drop).clamp((-0.5 * down).max(up - a), (0.5 * up).min(a - down));
        let n: [f64; 3] = place.out.into();
        let lens = Lens { n, quarter: affine::rotation([0.0; 3], n, FRAC_PI_2)?, a, depths: [down + level, up - level] };
        Ok((along(place.at.into(), n, level + gap / 2.0), lens))
    };
    let mut bodies = Vec::new();
    if let SeamLook::Spots { pitch } = look {
        let Some(&(_, way)) = runs.first() else { return Ok(None) };
        let places = read(&stations(laid, pitch, tol)?, way)?;
        let apart: Vec<f64> = places.windows(2).map(|two| len(sub(two[1].0.at.into(), two[0].0.at.into()))).collect();
        let a = clear_of(a, &apart);
        for one in &places {
            let (at, lens) = lens(one, a)?;
            bodies.push(lens.turned(at, one.0.section(one.1, one.0.out).x.into(), lens.n, TAU)?);
        }
        return Ok(Some(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?));
    }
    for (ends, way) in runs {
        let places = read(&seen_between(body, first.far, ends, line).map_err(off)?, way)?;
        let last = places.len() - 1;
        let mut sections = Vec::with_capacity(places.len());
        for (k, one) in places.iter().enumerate() {
            let (at, lens) = lens(one, a)?;
            let mut plane = one.0.section(one.1, one.0.out);
            plane.origin = at.into();
            // (a half turn behind the start from its left, ahead of the end from its right)
            if k == 0 || k == last {
                bodies.push(lens.turned(at, scale(plane.x.into(), if k == 0 { 1.0 } else { -1.0 }), lens.n, PI)?);
            }
            sections.push((plane, lens_section(a, lens.depths[0], lens.depths[1])));
        }
        bodies.push(solidcraft_kernel::loft_regions(&sections)?);
    }
    Ok(Some(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?))
}

/// The look's marks of a seam of `width` on `site`'s outer faces as they are: each zone cut by the
/// seam's column of its radius from the outer face's part in the widest column, thickened by the
/// marks' thickness (module docs).
fn marks_on_faces(sheets: &[&Body], site: &SeamSite, width: f64, look: SeamLook) -> Result<Seam> {
    let thicknesses: Vec<f64> = site.sheets.iter().map(|x| x.thickness).collect();
    check_sheets(&thicknesses).map_err(|_| SeamRefusal::Invalid("fewer than two sheets, or a thickness that is not finite and positive"))?;
    if !positive(width) {
        return bad("a seam width that is not finite and positive");
    }
    let MarkTop::Flat { thickness } = MARKS.top else {
        return bad("seam marks that are not flat");
    };
    let tol = profiles::zone_tolerance()?;
    let u = site.normal;
    let laid = lay(site.start, &site.path, u, tol)?;
    let notices = corners(&laid, u, tol / width)?;
    let h = thickness * width;
    let mut radii = [MARKS.core, MARKS.band, MARKS.edge].map(|f| f * width / 2.0);
    radii[2] = radii[2].min(site.room).max(radii[1]);
    let radii = look.held(&laid, radii, tol)?;
    let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2)?;
    let reach = column_reach(sheets, &site.sheets, &laid, u, width)?;
    let (Some(lower), Some(upper)) = (site.sheets.first(), site.sheets.last()) else {
        return bad("fewer than two sheets");
    };
    if let Some(pieces) = rolled_marks(sheets, site, &laid, radii, h, reach, look)? {
        return Ok(Seam { pieces, notices });
    }
    // the columns run through the whole stack: the same for both faces (the widest is the whole band's in
    // either look: one patch of the face, thickened once)
    let widest = column(&laid, u, &quarter, radii[2] + h, reach)?;
    let (mut columns, mut inner) = (Vec::new(), 0.0);
    for (zone, outer) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().zip(radii) {
        // an edge zone held to the band's width (no room past it) is not drawn
        if outer - inner >= tol {
            columns.push((zone, zone_column(&laid, u, &quarter, outer, reach, look, tol)?));
            inner = outer;
        }
    }
    let mut pieces = Vec::new();
    for (side, s, face) in [(SpotSide::Upper, upper, upper.far), (SpotSide::Lower, lower, lower.near)] {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        let sheet = face_sheet(b, face, tol)?;
        let Some(patch) = solidcraft_kernel::boolean(&sheet, &widest, BoolOp::Intersect)? else {
            return bad("a seam's part of a face that came out empty");
        };
        let mut rest = thicken(&patch, h, false)?;
        let mut inside: Option<&Body> = None;
        for (zone, col) in &columns {
            if let Some(within) = inside {
                rest = less(&rest, within)?;
            }
            let Some(body) = solidcraft_kernel::boolean(&rest, col, BoolOp::Intersect)? else {
                return bad("a seam mark zone that came out empty");
            };
            pieces.push(SpotPiece { body, zone: *zone, side });
            inside = Some(col);
        }
    }
    Ok(Seam { pieces, notices })
}

/// [`marks_on_faces`]' pieces where both outer faces are round: each zone is the part of a plain skin on
/// the face's cylinder in the zone's column, and a seam of the same path elsewhere on them (its lengths)
/// is the first one moved. The site has proved that the faces hold the column. `None` on any other face,
/// or where the path comes too near a quarter turn round one for its skin.
fn rolled_marks(sheets: &[&Body], site: &SeamSite, laid: &[Laid], radii: [f64; 3], h: f64, reach: f64, look: SeamLook) -> Result<Option<Vec<SpotPiece>>> {
    let (tol, start, u) = (profiles::zone_tolerance()?, site.start, site.normal);
    let (Some(lower), Some(upper)) = (site.sheets.first(), site.sheets.last()) else {
        return bad("fewer than two sheets");
    };
    let (Some(&b_low), Some(&b_up)) = (sheets.get(lower.sheet), sheets.get(upper.sheet)) else {
        return bad("a sheet of the site not in the list");
    };
    let (Some(up), Some(low)) = (Round::at(b_up, upper.far, start, u, tol), Round::at(b_low, lower.near, start, u, tol)) else {
        return Ok(None);
    };
    let past = |face: &Round| {
        let [a, b] = spread(laid, start, cross(u, face.axis));
        // the column's wall must meet the skin's before the skin's ends, a quarter turn round
        b.max(-a) + radii[2] + h > face.radius - h
    };
    if past(&up) || past(&low) {
        return Ok(None);
    }
    let axes = [up.axis, cross(u, up.axis), u];
    let mut sizes: Vec<f64> = laid.iter().flat_map(|piece| piece.numbers(start, axes)).collect();
    sizes.extend(radii);
    sizes.extend([h, look.pitch()]);
    for face in [&up, &low] {
        sizes.extend([face.radius, dot(sub(start, face.centre), u)]);
        sizes.extend(axes.map(|axis| dot(axis, face.axis)));
    }
    let build = || -> Result<Vec<SpotPiece>> {
        let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2)?;
        let (mut rings, mut within, mut inner) = (Vec::new(), None, 0.0);
        for (zone, outer) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().zip(radii) {
            // an edge zone held to the band's width (no room past it) is not drawn
            if outer - inner >= tol {
                let solid = zone_column(laid, u, &quarter, outer, reach, look, tol)?;
                rings.push((zone, if let Some(within) = &within { less(&solid, within)? } else { solid.clone() }));
                (within, inner) = (Some(solid), outer);
            }
        }
        let mut pieces = Vec::new();
        for (side, face, out) in [(SpotSide::Upper, &up, u), (SpotSide::Lower, &low, scale(u, -1.0))] {
            let [a, b] = spread(laid, face.centre, face.axis);
            let skin = face.skin(out, h, [a - 2.0 * radii[2], b + 2.0 * radii[2]])?;
            for (zone, ring) in &rings {
                let body = solidcraft_kernel::boolean(&skin, ring, BoolOp::Intersect)?
                    .ok_or(SeamRefusal::Invalid("a seam mark zone that came out empty"))?;
                pieces.push(SpotPiece { body, zone: *zone, side });
            }
        }
        Ok(pieces)
    };
    weld_repeat::pieces("seam marks on rolled sheets", &sizes, &weld_repeat::frame(axes, start), build).map(Some)
}

/// Where the path `laid` starts.
fn start_of(laid: &[Laid]) -> Result<[f64; 3]> {
    match laid.first() {
        Some(Laid::Line { a, .. } | Laid::Arc { a, .. }) => Ok(*a),
        None => bad("a seam with no path"),
    }
}

/// How far a seam's column reaches each way along its line `u`: past every sheet of the site and
/// the path's whole length, however far apart the sheets lie (sheets as found), but not to the far
/// side of a whole tube, which is the same face as the wall the seam is on.
pub(crate) fn column_reach(sheets: &[&Body], on: &[SpotSheet], laid: &[Laid], u: [f64; 3], width: f64) -> Result<f64> {
    let length: f64 = laid.iter().map(Laid::length).sum();
    let mut reach = length;
    let mut bodies = Vec::new();
    for s in on {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        reach += sheet_reach(b, width).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })?;
        bodies.push(b);
    }
    let apart = length + stack_reach(&bodies, width).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })?;
    let mut reach = reach.max(apart);
    let start = start_of(laid)?;
    for (s, b) in on.iter().zip(&bodies) {
        for face in [s.near, s.far] {
            let [low, high] = crate::weld_spot::own_wall(b, Some(face), start, u, [-reach, reach]);
            reach = reach.min(-low).min(high);
        }
    }
    Ok(reach)
}

/// The seam's column within `r` of the path `laid` seen along unit `u` (module docs), `reach`
/// each way off the path's plane: each piece's outline extruded along `u`, united. `quarter`
/// turns a quarter about `u`.
pub(crate) fn column(laid: &[Laid], u: [f64; 3], quarter: &affine::Matrix, r: f64, reach: f64) -> Result<Body> {
    // made from the end nearer the model's origin: the other end's arcs carried there (a column that ends on
    // the axis of a tube) keep the rounding of where they came from, more than their record allows there
    let from = if affine::distance_along([0.0; 3], u, start_of(laid)?) < 0.0 { 1.0 } else { -1.0 };
    let (lift, way) = (scale(u, from * reach), scale(u, -from));
    let bodies = laid
        .iter()
        .enumerate()
        .map(|(i, piece)| Ok(profiles::extrude_curves(&piece.outline(i, r, r, lift, u, quarter)?, way, 2.0 * reach, true)?))
        .collect::<Result<Vec<_>>>()?;
    Ok(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?)
}

/// The column of one zone of the seam `laid` in `look`: the band's ([`column`]), or a round one of radius
/// `r` through each spot of a row.
fn zone_column(laid: &[Laid], u: [f64; 3], quarter: &affine::Matrix, r: f64, reach: f64, look: SeamLook, tol: f64) -> Result<Body> {
    let SeamLook::Spots { pitch } = look else { return column(laid, u, quarter, r, reach) };
    // (from the end nearer the model's origin, as `column`)
    let from = if affine::distance_along([0.0; 3], u, start_of(laid)?) < 0.0 { 1.0 } else { -1.0 };
    let (lift, way) = (scale(u, from * reach), scale(u, -from));
    let [_, x] = affine::orthonormal_axes(u, [1.0, 0.0, 0.0])?;
    let bodies = stations(laid, pitch, tol)?
        .into_iter()
        .map(|q| Ok(profiles::extrude_curves(&[disc(add(q, lift), u, x, r)], way, 2.0 * reach, true)?))
        .collect::<Result<Vec<_>>>()?;
    Ok(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?)
}

/// How a face lies in a seam's column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
    /// One piece in it, single-valued along the line, no edge of the face inside it.
    Fits,
    /// An edge of the face inside it, or no part of the face in it.
    EdgeInside,
    /// Not proved single-valued along the line there.
    NotSingleValued,
}

/// How the face sheet `sheet` lies in `column` along unit `u`: its part there must be one piece,
/// have its normals proved within a quarter turn of `u`, all the same way, as
/// [`crate::weld_spot::spot_site_curved`] proves a spot's footprint, and have every rim edge on
/// the column's wall (an edge of the face inside the column leaves a rim edge inside it: one of
/// its points, classified exactly, is inside the column). `ends`: the path's start, how far the
/// column runs from it along `u`, and the tolerance; a face that runs on past them has turned away.
fn under(sheet: &Body, column: &Body, u: [f64; 3], ends: ([f64; 3], [f64; 2], f64)) -> Result<Under> {
    let Some(patch) = solidcraft_kernel::boolean(sheet, column, BoolOp::Intersect)? else {
        return Ok(Under::EdgeInside);
    };
    let faces: Vec<usize> = (0..patch.face_count()).collect();
    if patch.lumps()?.len() != 1 || crate::weld_spot::cut_short(&patch, ends.0, u, ends.1, ends.2) {
        return Ok(Under::NotSingleValued);
    }
    let (mut toward, mut away) = (true, true);
    for &f in &faces {
        let Some([lo, hi]) = patch.face_normal_angle_interval(f, u.into())? else {
            return Ok(Under::NotSingleValued);
        };
        toward &= hi < FRAC_PI_2;
        away &= lo > FRAC_PI_2;
    }
    if !(toward || away) {
        return Ok(Under::NotSingleValued);
    }
    let points = patch.edge_faces_and_points();
    for e in patch.rim_edges(&faces)? {
        let Some((_, along)) = points.get(e) else {
            return bad("a seam face's rim edge without points");
        };
        // a point inside the edge: its middle polyline point, or a straight edge's middle
        let mid = match along[..] {
            [a, b] => (a + b) / 2.0,
            [] | [_] => continue,
            _ => along[along.len() / 2],
        };
        if column.classify_point(mid)? == PointClass::Inside {
            return Ok(Under::EdgeInside);
        }
    }
    Ok(Under::Fits)
}

/// Whether every face the seam of `site` crosses is a plane square to its line.
fn flat_stack(sheets: &[&Body], site: &SeamSite) -> Result<bool> {
    for s in &site.sheets {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for face in [s.near, s.far] {
            if b.face_plane_normal(face)?.is_none() || b.face_square_level(face, site.normal.into(), site.start.into())?.is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl SeamPiece {
    pub(crate) fn to(&self) -> [f64; 3] {
        match *self {
            Self::Line { to } | Self::Arc { to, .. } => to,
        }
    }

    fn moved(&self, by: [f64; 3]) -> Self {
        match *self {
            Self::Line { to } => Self::Line { to: add(to, by) },
            Self::Arc { center, to, turn } => Self::Arc { center: add(center, by), to: add(to, by), turn },
        }
    }
}

/// A piece of the path laid out: its ends `a` and `b`, its unit tangents there, and for an arc
/// its centre, axis (the normal, or the normal reversed for a right turn), unit directions from
/// the centre to its ends, radius and turn (`0 < sweep < 2π` about the axis).
pub enum Laid {
    Line { a: [f64; 3], b: [f64; 3], t: [f64; 3], length: f64 },
    Arc { a: [f64; 3], b: [f64; 3], c: [f64; 3], axis: [f64; 3], u: [[f64; 3]; 2], t: [[f64; 3]; 2], radius: f64, sweep: f64 },
}

/// Lays `path` out from `start` on the plane square to unit `n`.
pub fn lay(start: [f64; 3], path: &[SeamPiece], n: [f64; 3], tol: f64) -> Result<Vec<Laid>> {
    if path.is_empty() {
        return bad("a seam with no path");
    }
    if !start.iter().all(|v| v.is_finite()) {
        return bad("a seam start that is not finite");
    }
    let mut from = start;
    let mut out = Vec::new();
    for piece in path {
        let laid = match *piece {
            SeamPiece::Line { to } => {
                let d = sub(to, from);
                let length = len(d);
                if !length.is_finite() || length < tol {
                    return bad("a seam line of no length, or not finite");
                }
                let [_, t] = affine::orthonormal_axes(n, d)?;
                Laid::Line { a: from, b: to, t, length }
            }
            SeamPiece::Arc { center, to, turn } => {
                let axis = match turn {
                    Turn::Left => n,
                    Turn::Right => scale(n, -1.0),
                };
                let (v0, v1) = (sub(from, center), sub(to, center));
                let radius = len(v0);
                if !(radius.is_finite() && len(v1).is_finite()) || radius < tol || (radius - len(v1)).abs() > tol {
                    return bad("a seam arc whose ends are not as far from its centre, or not finite");
                }
                let [_, u0] = affine::orthonormal_axes(axis, v0)?;
                let [_, u1] = affine::orthonormal_axes(axis, v1)?;
                let turned = affine::signed_unit_angle(axis, u0, u1)?;
                // a turn the other way round the axis is the rest of the circle
                let sweep = if turned > 0.0 { turned } else { turned + TAU };
                if len(sub(to, from)) < tol {
                    return bad("a seam arc of a whole circle: give it as two arcs");
                }
                let quarter = affine::rotation([0.0; 3], axis, FRAC_PI_2)?;
                let t = [affine::apply_point(&quarter, u0), affine::apply_point(&quarter, u1)];
                Laid::Arc { a: from, b: to, c: center, axis, u: [u0, u1], t, radius, sweep }
            }
        };
        out.push(laid);
        from = piece.to();
    }
    Ok(out)
}

impl Laid {
    pub fn ends(&self) -> ([f64; 3], [f64; 3]) {
        match *self {
            Self::Line { a, b, .. } | Self::Arc { a, b, .. } => (a, b),
        }
    }

    pub fn tangents(&self) -> ([f64; 3], [f64; 3]) {
        match *self {
            Self::Line { t, .. } => (t, t),
            Self::Arc { t, .. } => (t[0], t[1]),
        }
    }

    /// The piece as read in the frame of the unit `axes` at `start`: its end, and an arc's centre and
    /// its turn about its axis.
    fn numbers(&self, start: [f64; 3], axes: [[f64; 3]; 3]) -> Vec<f64> {
        let read = |v: [f64; 3]| axes.map(|axis| dot(axis, v));
        match *self {
            Self::Line { b, .. } => read(sub(b, start)).to_vec(),
            Self::Arc { b, c, axis, sweep, .. } => [read(sub(b, start)), read(sub(c, start)), read(scale(axis, sweep))].concat(),
        }
    }

    fn length(&self) -> f64 {
        match *self {
            Self::Line { length, .. } => length,
            Self::Arc { radius, sweep, .. } => radius * sweep,
        }
    }

    /// The point halfway along the piece.
    fn middle(&self) -> Result<[f64; 3]> {
        match *self {
            Self::Line { a, b, .. } => Ok(scale(add(a, b), 0.5)),
            Self::Arc { a, c, axis, sweep, .. } => Ok(affine::apply_point(&affine::rotation(c, axis, sweep / 2.0)?, a)),
        }
    }

    /// How far the piece reaches from the origin along any axis, at most: a line's largest end
    /// coordinate; an arc's largest centre coordinate plus its radius, which bounds an arc that
    /// bulges past its ends.
    pub fn reach(&self) -> f64 {
        let largest = |p: [f64; 3]| p.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
        match *self {
            Self::Line { a, b, .. } => largest(a).max(largest(b)),
            Self::Arc { c, radius, .. } => largest(c) + radius,
        }
    }

    /// The closed outline of the region within `r` of piece `i`, round at both its ends, moved by
    /// `lift`: the piece offset to its left, a half circle round its end, the piece offset to its
    /// right back to its start, a half circle round its start. `edge` is the widest zone's radius,
    /// which an arc must turn wider than.
    fn outline(&self, i: usize, r: f64, edge: f64, lift: [f64; 3], n: [f64; 3], quarter: &affine::Matrix) -> Result<Vec<Curve>> {
        let (a, b) = self.ends();
        let (t0, t1) = self.tangents();
        // the left of the path, about n
        let (s0, s1) = (affine::apply_point(quarter, t0), affine::apply_point(quarter, t1));
        let back = scale(n, -1.0);
        let cap = |at: [f64; 3], from: [f64; 3]| Curve::Arc { center: add(at, lift), axis: back, reference: from, radius: r, start: 0.0, end: PI };
        let sides = match *self {
            Self::Line { .. } => {
                let (left, right) = (scale(s0, r), scale(s0, -r));
                [line(add(add(a, left), lift), add(add(b, left), lift)), line(add(add(b, right), lift), add(add(a, right), lift))]
            }
            Self::Arc { c, axis, u, radius, sweep, .. } => {
                if radius - edge <= 0.0 {
                    return Err(SeamRefusal::ArcTighterThanSeam { piece: i, fits: 2.0 * radius / MARKS.edge });
                }
                // turning left, the left side lies towards the centre
                let (l, rr) = if axis == n { (radius - r, radius + r) } else { (radius + r, radius - r) };
                let arc = |axis: [f64; 3], from: [f64; 3], radius: f64| Curve::Arc {
                    center: add(c, lift),
                    axis,
                    reference: from,
                    radius,
                    start: 0.0,
                    end: sweep,
                };
                [arc(axis, u[0], l), arc(scale(axis, -1.0), u[1], rr)]
            }
        };
        let [left, right] = sides;
        Ok(vec![left, cap(b, s1), right, cap(a, scale(s0, -1.0))])
    }

    /// A one-face planar sheet with the piece, moved by `lift`, as one of its edges, and that
    /// edge's record index: a line closed by a triangle standing off it along `n`, an arc by the
    /// two lines to its centre.
    pub fn helper(&self, lift: [f64; 3], n: [f64; 3], size: f64, tol: f64) -> Result<(Body, usize)> {
        let (a, b) = self.ends();
        let (a, b) = (add(a, lift), add(b, lift));
        let curves = match *self {
            Self::Line { .. } => {
                let apex = add(a, scale(n, size));
                vec![line(a, b), line(b, apex), line(apex, a)]
            }
            Self::Arc { c, axis, u, radius, sweep, .. } => {
                let c = add(c, lift);
                vec![Curve::Arc { center: c, axis, reference: u[0], radius, start: 0.0, end: sweep }, line(b, c), line(c, a)]
            }
        };
        let sheet = profiles::planar_faces(&curves)?;
        // the piece is the one edge that reaches both its ends
        for e in 0..sheet.edge_count() {
            let on = |p: [f64; 3]| -> Result<bool> { Ok(sheet.closest_to_point(&[], &[e], p)?.is_some_and(|c| c.distance <= tol)) };
            if on(a)? && on(b)? {
                return Ok((sheet, e));
            }
        }
        bad("a seam piece's helper sheet without the piece as an edge")
    }
}

/// A notice for every sharp corner between two pieces of `laid`: a turn of more than `limit`
/// radians about unit `n`.
pub fn corners(laid: &[Laid], n: [f64; 3], limit: f64) -> Result<Vec<SeamNotice>> {
    let mut out = Vec::new();
    for (i, pair) in laid.windows(2).enumerate() {
        let [before, after] = pair else {
            continue;
        };
        let angle = affine::signed_unit_angle(n, before.tangents().1, after.tangents().0)?;
        if angle.abs() > limit {
            out.push(SeamNotice::Corner { joint: i + 1, angle });
        }
    }
    Ok(out)
}

/// The spots' centres along `laid`: the path's start, then one every `pitch` along it. On a path that ends
/// where it starts, at the pitch nearest `pitch` that goes round a whole number of times.
fn stations(laid: &[Laid], pitch: f64, tol: f64) -> Result<Vec<[f64; 3]>> {
    if !positive(pitch) {
        return bad("a seam spot pitch that is not finite and positive");
    }
    let total: f64 = laid.iter().map(Laid::length).sum();
    if total / pitch > 1e5 {
        return bad("a seam spot pitch so small that the seam has too many spots");
    }
    let start = start_of(laid)?;
    let closed = laid.last().is_some_and(|piece| len(sub(piece.ends().1, start)) <= tol);
    let pitch = if closed { total / (total / pitch).round().max(1.0) } else { pitch };
    let mut out = Vec::new();
    let mut begun = 0.0;
    let mut next = 0.0;
    for piece in laid {
        let length = piece.length();
        while next <= begun + length + tol {
            let along = (next - begun).min(length);
            out.push(match *piece {
                Laid::Line { a, t, .. } => add(a, scale(t, along)),
                Laid::Arc { a, c, axis, radius, .. } => affine::apply_point(&affine::rotation(c, axis, along / radius)?, a),
            });
            next += pitch;
        }
        begun += length;
    }
    // a station on a joint is counted by the piece it ends, not again by the next
    out.dedup_by(|p, q| len(sub(*p, *q)) <= tol);
    // (nor the start again by the end)
    if closed && out.len() > 1 && out.last().is_some_and(|q| len(sub(*q, start)) <= tol) {
        out.pop();
    }
    Ok(out)
}

/// A whole circle of radius `r` about `at`, square to unit `n`, from unit `x` square to it.
fn disc(at: [f64; 3], n: [f64; 3], x: [f64; 3], r: f64) -> Curve {
    Curve::Arc { center: at, axis: n, reference: x, radius: r, start: 0.0, end: TAU }
}

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

pub fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    a.map(|v| v * k)
}

/// The length of `v`. shortcut: plain arithmetic in the app (as the spot's sums are), not a
/// kernel call; move to solidcore if a reviewer asks.
/// Record face `face` of `b` as a sheet of its own, as [`crate::weld_spot::face_sheet`] makes it.
pub(crate) fn face_sheet(b: &Body, face: usize, tol: f64) -> Result<Body> {
    Ok(solidcraft_kernel::offset_surface(b, &[face], 0.0, tol.clamp(1e-6, 10.0))?)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn len(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

#[cfg(test)]
#[path = "weld_seam_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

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
//! path instead, overlapping where the pitch is under the width. Every body is for display only,
//! as a spot's are; the bodies of one seam must never be united.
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
//! An arc of a whole circle is refused (give it as two arcs). On curved sheets: the nugget, and
//! spots at a pitch, are not built yet; a seam whose faces turn past a quarter turn from the
//! start's line (round most of a tube, say) is refused: split it where the sheet curves away. On
//! sheets as found: curved sheets keep refusing a gap or an overlap, as
//! [`crate::weld_spot::spot_site_curved`] does, naming the size measured and the fix.

use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, PointClass, affine, thicken};

use crate::weld_spot::{
    MARKS, MarkTop, SpotNotice, SpotPiece, SpotRefusal, SpotSheet, SpotSide, SpotZone, apart_on_curved, check_sheets, crossed_sheets, positive,
    reach as sheet_reach, spot_site, spot_site_as_found, spot_site_curved, stack_reach,
};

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
    #[error("arc {piece} of the seam turns tighter than the seam is wide; at most {fits} fits")]
    ArcTighterThanSeam { piece: usize, fits: f64 },
    /// Along piece `piece`, a seam of `width` passes the boundary of record face `face` of sheet
    /// `sheet`: an edge lies closer to the path than half the width. `fits` is the largest width
    /// that fits there.
    #[error("along piece {piece}, a seam of width {width} passes the edge of face {face} of sheet {sheet}; at most {fits} fits")]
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
    #[error("a seam nugget this deep is deeper than half the seam's width; at most {fits} of each sheet fits")]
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
        Some(f) => {
            let [lower, upper] = seam.thicknesses[..] else {
                return bad("a seam nugget on more than two sheets");
            };
            if !(f.is_finite() && f > 0.0 && f < 1.0) {
                return bad("a seam nugget depth that is not over 0 and under 1");
            }
            if f * lower.min(upper) < tol {
                return bad("a seam nugget so shallow that it is thinner than the zone tolerance");
            }
            // a circular side deeper than half the width would pass its widest point before
            // the rim and bulge past the band
            if f * lower.max(upper) > radii[1] {
                return Err(SeamRefusal::NuggetDeeperThanWide { fits: radii[1] / lower.max(upper) });
            }
            Some([f * lower, f * upper])
        }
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
    let build_marks = || -> Result<Vec<SpotPiece>> {
        if !marks {
            return Ok(Vec::new());
        }
        let lift = scale(n, t_u);
        let zone_radii = &radii[..if edge_drawn { 3 } else { 2 }];
        let build_zone = |r: f64| -> Result<Body> {
            let bodies =
                loops(r, lift)?.iter().map(|outline| profiles::extrude_curves(outline, n, h, true)).collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?)
        };
        #[cfg(not(target_arch = "wasm32"))]
        let solids: Vec<Body> = {
            let mut results: Vec<Result<Body>> = Vec::with_capacity(zone_radii.len());
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(zone_radii.len());
                for &r in zone_radii {
                    let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, move || build_zone(r));
                    handles.push((r, h));
                }
                for (r, h) in handles {
                    match h {
                        Ok(join) => match join.join() {
                            Ok(res) => results.push(res),
                            Err(_) => results.push(bad("a seam zone worker panicked")),
                        },
                        Err(_) => results.push(build_zone(r)),
                    }
                }
            });
            results.into_iter().collect::<Result<Vec<_>>>()?
        };
        #[cfg(target_arch = "wasm32")]
        let solids: Vec<Body> = zone_radii.iter().map(|&r| build_zone(r)).collect::<Result<Vec<_>>>()?;

        let mut solids = solids.into_iter();
        let (Some(core), Some(band)) = (solids.next(), solids.next()) else {
            return bad("a seam zone not built");
        };
        let edge = solids.next();
        #[cfg(not(target_arch = "wasm32"))]
        let (band_only, edge_only) = match edge.as_ref() {
            Some(edge_body) => {
                let mut band_res: Option<Result<Body>> = None;
                let mut edge_res: Option<Result<Body>> = None;
                std::thread::scope(|scope| {
                    let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || less(edge_body, &band));
                    band_res = Some(less(&band, &core));
                    edge_res = Some(match h {
                        Ok(join) => match join.join() {
                            Ok(res) => res,
                            Err(_) => bad("a seam zone cut worker panicked"),
                        },
                        Err(_) => less(edge_body, &band),
                    });
                });
                let b = band_res.unwrap_or_else(|| bad("missing band cut"))?;
                let e = edge_res.unwrap_or_else(|| bad("missing edge cut"))?;
                (b, Some(e))
            }
            None => (less(&band, &core)?, None),
        };
        #[cfg(target_arch = "wasm32")]
        let (band_only, edge_only) = (less(&band, &core)?, edge.as_ref().map(|e| less(e, &band)).transpose()?);

        // Lower marks span [-first - h, -first] along n, an exact rigid translation of Upper
        // ([t_u, t_u + h]) by -(t_u + first + h) * n.
        let to_lower = affine::translation(scale(n, -(t_u + first + h)))?;
        let lower_core = solidcraft_kernel::transform_matrix(&core, to_lower)?;
        let lower_band = solidcraft_kernel::transform_matrix(&band_only, to_lower)?;
        let lower_edge = edge_only.as_ref().map(|e| solidcraft_kernel::transform_matrix(e, to_lower)).transpose()?;

        let mut out = Vec::with_capacity(if edge_only.is_some() { 6 } else { 4 });
        out.push(SpotPiece { body: core, zone: SpotZone::Core, side: SpotSide::Upper });
        out.push(SpotPiece { body: band_only, zone: SpotZone::Band, side: SpotSide::Upper });
        if let Some(e) = edge_only {
            out.push(SpotPiece { body: e, zone: SpotZone::Edge, side: SpotSide::Upper });
        }
        out.push(SpotPiece { body: lower_core, zone: SpotZone::Core, side: SpotSide::Lower });
        out.push(SpotPiece { body: lower_band, zone: SpotZone::Band, side: SpotSide::Lower });
        if let Some(e) = lower_edge {
            out.push(SpotPiece { body: e, zone: SpotZone::Edge, side: SpotSide::Lower });
        }
        Ok(out)
    };
    let build_nugget = |depths: [f64; 2]| -> Result<SpotPiece> {
        let lens = Lens { n, quarter, a: radii[1], depths };
        let bodies = match seam.look {
            SeamLook::Band => lens.along(&laid, &notices)?,
            SeamLook::Spots { pitch } => {
                let [_, x] = affine::orthonormal_axes(n, [1.0, 0.0, 0.0])?;
                stations(&laid, pitch, tol)?.into_iter().map(|q| lens.turned(q, x, n, TAU)).collect::<Result<Vec<_>>>()?
            }
        };
        let body = solidcraft_kernel::union_all(&bodies.iter().collect::<Vec<_>>())?;
        Ok(SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through })
    };
    #[cfg(not(target_arch = "wasm32"))]
    let mut pieces = match (marks, depths) {
        (true, Some(d)) => {
            let mut m_res: Option<Result<Vec<SpotPiece>>> = None;
            let mut n_res: Option<Result<SpotPiece>> = None;
            std::thread::scope(|scope| {
                let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || build_nugget(d));
                m_res = Some(build_marks());
                n_res = Some(match h {
                    Ok(join) => match join.join() {
                        Ok(res) => res,
                        Err(_) => bad("a seam nugget worker panicked"),
                    },
                    Err(_) => build_nugget(d),
                });
            });
            let mut out = m_res.unwrap_or_else(|| bad("missing seam marks"))?;
            out.push(n_res.unwrap_or_else(|| bad("missing seam nugget"))?);
            out
        }
        (true, None) => build_marks()?,
        (false, Some(d)) => vec![build_nugget(d)?],
        (false, None) => Vec::new(),
    };
    #[cfg(target_arch = "wasm32")]
    let mut pieces = {
        let mut out = build_marks()?;
        if let Some(d) = depths {
            out.push(build_nugget(d)?);
        }
        out
    };
    let _ = &mut pieces;
    Ok(Seam { pieces, notices })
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
/// [`SeamRefusal::AtJoint`] with [`spot_site_curved`]'s refusal at the start, and at a later
/// joint [`SpotRefusal::PointOffFace`] off the picked face or the sheets apart or overlapping
/// along the line there; [`SeamRefusal::ArcTighterThanSeam`]; [`SeamRefusal::FaceNotSingleValued`] and
/// [`SeamRefusal::EdgeInsideSeam`] where the stack does not take the seam. The errors of the
/// kernel calls otherwise.
pub fn seam_site_curved(sheets: &[&Body], picked: usize, face: usize, start: [f64; 3], path: &[SeamPiece], width: f64) -> Result<SeamSite> {
    if path.is_empty() {
        return bad("a seam with no path");
    }
    if !std::iter::once(start).chain(path.iter().map(SeamPiece::to)).flatten().all(f64::is_finite) {
        return bad("a seam path point that is not finite");
    }
    let first = spot_site_curved(sheets, picked, face, start, width).map_err(|why| SeamRefusal::AtJoint { joint: 0, why })?;
    let u = first.normal;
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
    let room = column_room(sheets, &first.sheets, &laid, u, width, tol)?;
    // the sheets touching along the line at every joint, as at the start (each face crossed is
    // single-valued over the column now): a curved sheet that lifts away from the next one along
    // the seam is refused
    for (i, piece) in path.iter().enumerate() {
        crossed_sheets(sheets, on, face, piece.to(), u, scale(u, -1.0), tol, true).map_err(|why| SeamRefusal::AtJoint { joint: i + 1, why })?;
    }
    let shift = sub(first.at, start);
    Ok(SeamSite { start: first.at, path: seen.iter().map(|p| p.moved(shift)).collect(), normal: u, sheets: first.sheets, room })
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
    let reach = column_reach(sheets, on, laid, width)?;
    let wide = column(laid, u, &quarter, edge, reach)?;
    let mut narrow: Option<Body> = None;
    let mut room = f64::INFINITY;
    for s in on {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for f in [s.near, s.far] {
            let sheet = face_sheet(b, f, tol)?;
            if under(&sheet, &wide, u)? == Under::Fits {
                continue;
            }
            // the edge zone does not fit: the band must
            if narrow.is_none() {
                narrow = Some(column(laid, u, &quarter, band, reach)?);
            }
            let Some(narrow) = narrow.as_ref() else {
                return bad("a seam column not built");
            };
            match under(&sheet, narrow, u)? {
                Under::Fits => room = band,
                Under::EdgeInside => return Err(SeamRefusal::EdgeInsideSeam { sheet: s.sheet, face: f }),
                Under::NotSingleValued => return Err(SeamRefusal::FaceNotSingleValued { sheet: s.sheet, face: f }),
            }
        }
    }
    Ok(room)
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
/// On sheets that are not flat, the site is [`seam_site_curved`]'s where the sheets touch along
/// the line at every joint, with nothing to tell; where they do not, the seam is refused with the
/// gap or overlap measured and the fix (W24: curved sheets as found come later).
///
/// # Errors
/// [`SeamRefusal::Invalid`] for an empty path or a path point that is not finite;
/// [`SeamRefusal::AtJoint`] with [`spot_site_as_found`]'s refusal at a joint (an arc's middle named
/// by the joint the arc ends at); [`seam_site`]'s where nothing was off; on curved sheets
/// [`seam_site_curved`]'s, with [`SpotRefusal::CurvedApart`] or [`SpotRefusal::CurvedOverlap`] in
/// place of the sheets apart or overlapping; [`SeamRefusal::JointOnOtherFaces`], [`SeamRefusal::ArcTighterThanSeam`],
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
        Err(SeamRefusal::AtJoint { why: SpotRefusal::FaceNotFlat { .. }, .. }) => curved_as_found(sheets, picked, face, &joints, path, width),
        found => found,
    }
}

/// [`seam_site_as_found`] on sheets that may be curved: [`seam_site_curved`]'s site where the sheets
/// touch along the line at every joint, with nothing to tell; where they do not, refused with the
/// gap or overlap measured there and the fix ([`apart_on_curved`]).
fn curved_as_found(sheets: &[&Body], picked: usize, face: usize, joints: &[[f64; 3]], path: &[SeamPiece], width: f64) -> Result<SeamFound> {
    let Some(&start) = joints.first() else {
        return bad("a seam with no path");
    };
    match seam_site_curved(sheets, picked, face, start, path, width) {
        Ok(site) => Ok(SeamFound { site, notices: Vec::new(), gaps: Vec::new() }),
        Err(refused @ SeamRefusal::AtJoint { joint, why: SpotRefusal::SheetsApart { .. } | SpotRefusal::SheetsOverlap { .. } }) => {
            let Some(&p) = joints.get(joint) else {
                return Err(refused);
            };
            match apart_on_curved(sheets, picked, face, p, width).map_err(|why| SeamRefusal::AtJoint { joint, why })? {
                Some(why) => Err(SeamRefusal::AtJoint { joint, why }),
                None => Err(refused),
            }
        }
        Err(e) => Err(e),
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
        if let Laid::Arc { a, c, axis, sweep, .. } = *piece {
            points.push((i + 1, affine::apply_point(&affine::rotation(c, axis, sweep / 2.0)?, a)));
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
        return Ok(SeamFound { site: seam_site(sheets, picked, face, start, path, width)?, notices, gaps: Vec::new() });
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
    if found.notices.is_empty() {
        return seam_weld_on(sheets, &found.site, width, shows);
    }
    let site = &found.site;
    let depth = match shows {
        SeamShows::Marks => return marks_on_faces(sheets, site, width),
        SeamShows::MarksAndNugget { depth } | SeamShows::Nugget { depth } => depth,
    };
    let shift = scale(site.normal, found.gaps.first().copied().unwrap_or(0.0) / 2.0);
    let nugget = seam_weld(&SeamWeld {
        start: add(site.start, shift),
        path: site.path.iter().map(|p| p.moved(shift)).collect(),
        normal: site.normal,
        thicknesses: site.sheets.iter().map(|s| s.thickness).collect(),
        width,
        look: SeamLook::Band,
        shows: SeamShows::Nugget { depth },
        room: site.room,
    })?;
    if !matches!(shows, SeamShows::MarksAndNugget { .. }) {
        return Ok(nugget);
    }
    let mut seam = marks_on_faces(sheets, site, width)?;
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
/// [`seam_weld`]'s; on curved sheets also [`SeamRefusal::NotBuiltOnCurved`] for the nugget, and
/// the kernel's refusal of a thickening.
pub fn seam_weld_on(sheets: &[&Body], site: &SeamSite, width: f64, shows: SeamShows) -> Result<Seam> {
    let weld = SeamWeld {
        start: site.start,
        path: site.path.clone(),
        normal: site.normal,
        thicknesses: site.sheets.iter().map(|x| x.thickness).collect(),
        width,
        look: SeamLook::Band,
        shows,
        room: site.room,
    };
    if flat_stack(sheets, site)? {
        return seam_weld(&weld);
    }
    if shows != SeamShows::Marks {
        return Err(SeamRefusal::NotBuiltOnCurved("a seam's nugget"));
    }
    marks_on_faces(sheets, site, width)
}

/// The look's marks of a seam of `width` on `site`'s outer faces as they are: each zone cut by the
/// seam's column of its radius from the outer face's part in the widest column, thickened by the
/// marks' thickness (module docs).
fn marks_on_faces(sheets: &[&Body], site: &SeamSite, width: f64) -> Result<Seam> {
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
    let quarter = affine::rotation([0.0; 3], u, FRAC_PI_2)?;
    let reach = column_reach(sheets, &site.sheets, &laid, width)?;
    let (Some(lower), Some(upper)) = (site.sheets.first(), site.sheets.last()) else {
        return bad("fewer than two sheets");
    };
    let mut active_zones: Vec<(SpotZone, f64)> = Vec::with_capacity(3);
    let mut prev_r = 0.0_f64;
    for (zone, outer) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().zip(radii) {
        if outer - prev_r >= tol {
            active_zones.push((zone, outer));
            prev_r = outer;
        }
    }
    // Build the widest column and every active zone column once, shared by both outer faces.
    let mut col_radii = Vec::with_capacity(active_zones.len() + 1);
    col_radii.push(radii[2] + h);
    for &(_, outer) in &active_zones {
        col_radii.push(outer);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mut cols: Vec<Body> = {
        let laid_ref: &[Laid] = &laid;
        let q_ref = &quarter;
        let mut results: Vec<Result<Body>> = Vec::with_capacity(col_radii.len());
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(col_radii.len());
            for &r in &col_radii {
                let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, move || column(laid_ref, u, q_ref, r, reach));
                handles.push((r, h));
            }
            for (r, h) in handles {
                match h {
                    Ok(join) => match join.join() {
                        Ok(res) => results.push(res),
                        Err(_) => results.push(bad("a seam column worker panicked")),
                    },
                    Err(_) => results.push(column(laid_ref, u, q_ref, r, reach)),
                }
            }
        });
        results.into_iter().collect::<Result<Vec<_>>>()?
    };
    #[cfg(target_arch = "wasm32")]
    let mut cols: Vec<Body> = col_radii.iter().map(|&r| column(&laid, u, &quarter, r, reach)).collect::<Result<Vec<_>>>()?;
    let wide_col = cols.remove(0);
    let zone_cols: Vec<(SpotZone, Body)> = active_zones.into_iter().map(|(z, _)| z).zip(cols).collect();

    let build_side = |side: SpotSide, s: &SpotSheet, face: usize| -> Result<Vec<SpotPiece>> {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        let sheet = face_sheet(b, face, tol)?;
        let Some(patch) = solidcraft_kernel::boolean(&sheet, &wide_col, BoolOp::Intersect)? else {
            return bad("a seam's part of a face that came out empty");
        };
        let mut rest = thicken(&patch, h, false)?;
        let mut inside: Option<&Body> = None;
        let mut out = Vec::with_capacity(zone_cols.len());
        for (zone, col) in &zone_cols {
            if let Some(prev) = inside.take() {
                rest = less(&rest, prev)?;
            }
            let Some(body) = solidcraft_kernel::boolean(&rest, col, BoolOp::Intersect)? else {
                return bad("a seam mark zone that came out empty");
            };
            out.push(SpotPiece { body, zone: *zone, side });
            inside = Some(col);
        }
        Ok(out)
    };

    #[cfg(not(target_arch = "wasm32"))]
    let pieces = {
        let mut upper_res: Option<Result<Vec<SpotPiece>>> = None;
        let mut lower_res: Option<Result<Vec<SpotPiece>>> = None;
        std::thread::scope(|scope| {
            let h = std::thread::Builder::new().stack_size(8 * 1024 * 1024).spawn_scoped(scope, || build_side(SpotSide::Lower, lower, lower.near));
            upper_res = Some(build_side(SpotSide::Upper, upper, upper.far));
            lower_res = Some(match h {
                Ok(join) => match join.join() {
                    Ok(res) => res,
                    Err(_) => bad("a seam side worker panicked"),
                },
                Err(_) => build_side(SpotSide::Lower, lower, lower.near),
            });
        });
        let mut out = upper_res.unwrap_or_else(|| bad("missing upper seam marks"))?;
        out.extend(lower_res.unwrap_or_else(|| bad("missing lower seam marks"))?);
        out
    };
    #[cfg(target_arch = "wasm32")]
    let pieces = {
        let mut out = build_side(SpotSide::Upper, upper, upper.far)?;
        out.extend(build_side(SpotSide::Lower, lower, lower.near)?);
        out
    };
    Ok(Seam { pieces, notices })
}

/// How far a seam's column reaches each way along its line: past every sheet of the site and
/// the path's whole length, however far apart the sheets lie (sheets as found).
fn column_reach(sheets: &[&Body], on: &[SpotSheet], laid: &[Laid], width: f64) -> Result<f64> {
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
    Ok(reach.max(apart))
}

/// The seam's column within `r` of the path `laid` seen along unit `u` (module docs), `reach`
/// each way off the path's plane: each piece's outline extruded along `u`, united. `quarter`
/// turns a quarter about `u`.
fn column(laid: &[Laid], u: [f64; 3], quarter: &affine::Matrix, r: f64, reach: f64) -> Result<Body> {
    let lift = scale(u, -reach);
    let bodies = laid
        .iter()
        .enumerate()
        .map(|(i, piece)| Ok(profiles::extrude_curves(&piece.outline(i, r, r, lift, u, quarter)?, u, 2.0 * reach, true)?))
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
/// its points, classified exactly, is inside the column).
fn under(sheet: &Body, column: &Body, u: [f64; 3]) -> Result<Under> {
    let Some(patch) = solidcraft_kernel::boolean(sheet, column, BoolOp::Intersect)? else {
        return Ok(Under::EdgeInside);
    };
    let faces: Vec<usize> = (0..patch.face_count()).collect();
    if patch.lumps()?.len() != 1 {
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

    fn length(&self) -> f64 {
        match *self {
            Self::Line { length, .. } => length,
            Self::Arc { radius, sweep, .. } => radius * sweep,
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

/// The spots' centres along `laid`: the path's start, then one every `pitch` along it.
fn stations(laid: &[Laid], pitch: f64, tol: f64) -> Result<Vec<[f64; 3]>> {
    if !positive(pitch) {
        return bad("a seam spot pitch that is not finite and positive");
    }
    let total: f64 = laid.iter().map(Laid::length).sum();
    if total / pitch > 1e5 {
        return bad("a seam spot pitch so small that the seam has too many spots");
    }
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
fn face_sheet(b: &Body, face: usize, tol: f64) -> Result<Body> {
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

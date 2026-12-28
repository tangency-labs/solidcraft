//! Spot welds (#18407): the display bodies of one resistance spot weld through a stack of lapped
//! sheets ([`spot_weld`]), where a spot picked on a sheet's outer face sits ([`spot_site`]), and
//! the named looks a weld tool offers ([`SpotLook`]).
//!
//! SolidCraft's own: solidcore and solidcore-ops hold no weld (jyviko and bherbruck on #18409,
//! #21393). Every measurement and every body here is a kernel call; what this module adds is the
//! weld's rules and sizes. The `weld.spot` command and its storage come with #15131.
//!
//! | Rust                       | What it is                                                  |
//! |----------------------------|-------------------------------------------------------------|
//! | [`SpotWeld`]               | One spot: where, which way, the sheets, the diameter        |
//! | [`SpotStyle`]              | What the spot is drawn with, as data: marks, ball, pin      |
//! | [`SpotLook`]               | The six named styles, and the default                       |
//! | [`SpotZone`], [`SpotSide`] | Which part of the style a body is, and where it lies        |
//! | [`spot_weld`]              | The spot's bodies                                           |
//! | [`spot_site`]              | The spot's frame and sheets, from a point picked on a face  |
//! | [`spot_site_as_found`]     | The same, taking gaps, overlaps and tilts with a notice     |
//! | [`spot_weld_fitted`]       | The spot's bodies on the sheets as found ([`SpotFit`])      |
//! | [`spot_site_curved`]       | The same on curved sheets: each face single-valued round the line |
//! | [`spot_site_curved_as_found`] | That, taking gaps and overlaps with a notice             |
//! | [`spot_weld_found`]        | The spot's bodies on sheets as found, curved or flat        |
//! | [`spot_weld_on`]           | The spot's bodies on the faces of its site, curved or flat  |
//! | [`proposed_spot_diameter`] | The diameter a weld tool proposes, `5 √t`                   |
//! | [`SpotRefusal`]            | Why a spot is refused                                       |
//! | [`SpotNotice`]             | What was off in a stack that still takes the spot           |
//!
//! # The geometry
//!
//! A spot joins a stack of two or more sheets. It sits on the *faying face* where the first two
//! touch; `normal` points from the first sheet into the next, and the sheets' thicknesses are
//! listed in that order. The first sheet's outer face lies its thickness against `normal`, the last
//! sheet's outer face the other thicknesses along it. A [`SpotStyle`] gives every size as a
//! fraction: of the spot diameter `d` (marks, ball, pin), or of a sheet's thickness (a pin's dish),
//! so a style keeps its proportions at any diameter.
//!
//! The *marks* show the spot on an outer face, as a real spot's electrode imprint does: a core, a
//! band and an edge, three bodies lying on the face, flat or with a dished top. Resistance spot
//! welding adds no filler, so a body inside the sheets ([`SpotZone::Inside`]) overlaps metal the
//! parts already have: every body is for display only, never volume, mass or anything a model
//! depends on. The bodies of one spot share the faces where their pieces meet; they must never be
//! united.
//!
//! Each body is a profile in the local XZ plane (the spot at the origin, its normal along +Z)
//! revolved about Z, or a sphere, then placed at the spot. A dish is the arc through its rim and
//! its middle ([`curve::arc_through`]), cut where each zone ends ([`curve::closest_to_ray`]).
//!
//! # Sheets as found
//!
//! Real models are a little off: sheets a hair apart, pressed into each other, or tilted. Weld
//! tolerances are per weld type and kind of deviation, from the standards (tracker Q135, Q190).
//! [`spot_site`] keeps the rule agreed on #21144: anything past the zone tolerance is refused.
//! [`spot_site_as_found`] builds instead: every gap, overlap and tilt past the zone tolerance comes
//! back as a [`SpotNotice`] with its size, and [`spot_weld_fitted`] puts the marks on the faces as
//! they are (a gap within the tolerance included, so no mark is buried).
//!
//! ISO 14373:2024 (clauses 7 and 8.2, as far as its preview shows) asks for good contact between the
//! sheets and no excessive parallelism error, but names no number, and no other standard value was
//! found: no gap is too large to build. Which of these notices the user is told is the weld tolerance's
//! ([`crate::weld_tolerance`], its resistance rows): the weld's build applies it.
//!
//! # Curved sheets
//!
//! [`spot_site_curved`] takes a spot on curved sheets (#21144): the line runs along the picked
//! face's inward normal at the point, and every face it crosses must be single-valued over the
//! spot's footprint (each line along the spot's line within half the diameter of it meets the
//! face once there), with its edges at least half the diameter from the line itself. Two checks
//! give that: the kernel proves the footprint's normals all within a quarter turn of the line, or
//! all past it (`Body::face_normal_angle_interval`), so the projection along the line is a local
//! diffeomorphism; and the footprint is one piece whose rim is the footprint's cylinder (no edge
//! of the face inside it), so the projection is a covering of the footprint's disc, which, the
//! disc being simply connected, is one-to-one. [`spot_weld_on`] builds on such a site: where
//! every face is a plane square to the line, the bodies are [`spot_weld`]'s; otherwise each mark
//! zone is the solid between the outer face and its offset by the mark's thickness (the face's
//! footprint thickened), cut by the cylinders of the zone's radii about the line, and a pin is a
//! cylinder about the line cut by the two outer faces. A thickening the kernel refuses names the
//! largest diameter whose marks build ([`SpotRefusal::OffsetFolds`]). A dished top or a dished pin
//! end is the flat look's own sphere, placed where the line crosses that outer face: a dished mark
//! is the solid between the face and the sphere's cap (refused, with the largest diameter that
//! clears, where the face reaches the sphere: [`SpotRefusal::DishUnderFace`]), and a dished pin
//! end is cut by the sphere, so its rim follows the face's sag.
//!
//! # Not covered
//!
//! [`spot_weld`] and [`spot_site`] take flat sheets only: the marks are flat or revolved and the
//! pins straight, so the outer faces must be planes square to `normal` at the spot (seam,
//! projection and fusion welds build on [`spot_site`]). [`spot_site_as_found`] takes planes too,
//! a tilted one with a notice; where the last sheet's outer face tilts, [`spot_weld_fitted`] draws
//! its marks tilted on it, but a pin's end there stays square to the spot's line (off the face by
//! at most its radius times the tilt's tangent). [`spot_site_curved`] keeps the rule of #21144: a
//! gap or an overlap past the zone tolerance is refused there, as on [`spot_site`];
//! [`spot_site_curved_as_found`] takes both, by the rule for flat sheets. On curved
//! sheets the kernel's angle interval proves planes, cylinders, cones, spheres, ring tori, ball
//! patches, B-spline faces and extrusions of a B-spline curve (#24081); a face it proves nothing
//! on (a revolution, an offset, a blend, a swept wall kept as a fitted net) is refused as not
//! proved, [`SpotRefusal::FaceNotSingleValued`] with no diameter that fits. A ball only for two
//! sheets: in a stack every faying face has its own nugget, which no look draws.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};

use solidcraft_kernel::api::FaceHit;
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::curves as curve;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{
    Body, BoolOp, CommonAxis, FaceSurface, KernelError, Members, PointClass, affine, boolean, common_axis, cylinder, face_surface, offset_surface,
    point_closest, segment_closest, split_body_by_sheet_where_it_cuts, thicken,
};

use crate::weld_repeat;
use crate::weld_rolled::{Round, dot, turned};
use crate::weld_seam::{len, sub};
use crate::weld_surfacing::{one_skin, whole_face};
use crate::weld_tack::SQUARE;

/// Why a spot is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SpotRefusal {
    /// Input the spot cannot take: a size, point, normal or style out of range, a sheet or face
    /// not in the list, or sizes the model cannot hold.
    #[error("{0}")]
    Invalid(&'static str),
    /// The spot's point is not on the picked face: the line from it along the face's inward
    /// normal does not meet that face within the zone tolerance of the point.
    #[error("the spot's point is not on the picked face")]
    PointOffFace,
    /// The picked face is not an outer face of the stack: listed sheet `sheet` lies beyond it.
    #[error("the spot's picked face is not an outer face: sheet {sheet} lies beyond it")]
    FaceNotOuter { sheet: usize },
    /// The spot's line misses listed sheet `sheet`.
    #[error("the spot's line misses sheet {sheet}")]
    SheetMissed { sheet: usize },
    /// The spot's line crosses sheet `sheet`'s faces an odd number of times, three or more: it runs
    /// through an edge, or along a face.
    #[error("the spot's line crosses sheet {sheet} more than once")]
    SheetCrossedAgain { sheet: usize },
    /// Along the spot's line, sheet `sheet` starts before the sheet before it ends.
    #[error("sheet {sheet} overlaps the sheet before it along the spot's line")]
    SheetsOverlap { sheet: usize },
    /// Along the spot's line, sheet `sheet` starts `gap` past the end of the sheet before it,
    /// more than the zone tolerance.
    #[error("sheet {sheet} lies {gap:.2} mm from the sheet before it along the spot's line")]
    SheetsApart { sheet: usize, gap: f64 },
    /// Record face `face` of sheet `sheet`, under the spot, is not flat. The fix: a curved spot
    /// (#21144).
    #[error("face {face} of sheet {sheet} under the spot is not flat: place a curved spot there")]
    FaceNotFlat { sheet: usize, face: usize },
    /// Record face `face` of sheet `sheet` is flat but not square to the spot's line.
    #[error("face {face} of sheet {sheet} is not square to the spot's line")]
    FaceNotSquare { sheet: usize, face: usize },
    /// A spot of `diameter` passes the boundary of record face `face` of sheet `sheet`: an edge
    /// lies closer to the spot's line than half the diameter. `fits` is the largest diameter that
    /// fits on every face the spot crosses.
    #[error(
        "a spot of diameter {} passes the edge of face {face} of sheet {sheet}; at most {} fits",
        hundredth(.diameter),
        hundredth(.fits)
    )]
    PastFaceEdge { sheet: usize, face: usize, diameter: f64, fits: f64 },
    /// Record face `face` of sheet `sheet` is not proved single-valued over the footprint of a spot
    /// of `diameter` ([`spot_site_curved`]): the kernel does not prove its normals there within a
    /// quarter turn of the spot's line (it folds or turns away), or the footprint cuts it in pieces.
    /// `fits` is the largest diameter at which every face crossed is proved single-valued, if a
    /// search halving the footprint found one.
    #[error("face {face} of sheet {sheet} is not proved single-valued over a spot of diameter {}{}", hundredth(.diameter), fit_words(.fits))]
    FaceNotSingleValued { sheet: usize, face: usize, diameter: f64, fits: Option<f64> },
    /// The marks of a spot of `diameter` on record face `face` of sheet `sheet` do not build: the
    /// kernel refuses to offset the face by the marks' thickness (it curves tighter than they are
    /// thick, so the offset would fold). `fits` is the largest diameter whose marks build there:
    /// the kernel's largest wall, where it names one, else the largest a search halving the
    /// diameter built.
    #[error(
        "the marks of a spot of diameter {} on face {face} of sheet {sheet} are thicker than the face curves, so its offset would fold; at most {} fits",
        hundredth(.diameter),
        hundredth(.fits)
    )]
    OffsetFolds { sheet: usize, face: usize, diameter: f64, fits: f64 },
    /// The dished marks of a spot of `diameter` on record face `face` of sheet `sheet` do not fit:
    /// the face curves up into the dish's sphere (or comes within the zone tolerance of it), so the
    /// marks would dip under the face. `fits` is the largest diameter at which the face stays
    /// below the sphere by at least half the dish's middle height, if a search halving the
    /// diameter found one.
    #[error(
        "the dished marks of a spot of diameter {} on face {face} of sheet {sheet} would dip under the face{}",
        hundredth(.diameter),
        fit_words(.fits)
    )]
    DishUnderFace { sheet: usize, face: usize, diameter: f64, fits: Option<f64> },
    /// How far the edges of record face `face` of sheet `sheet` lie from the spot was not found,
    /// so the footprint cannot be checked.
    #[error("how far the edges of face {face} of sheet {sheet} lie from the spot was not found")]
    EdgeNotMeasured { sheet: usize, face: usize },
    /// The spot is picked on a round bar or wire of `radius`, not a sheet: the part is as thick
    /// along the spot's line as it is round, so it has no flat or sheet face to press.
    #[error(
        "the spot is on a round bar of radius {radius:.2} mm, not a sheet: a spot joins flat or curved sheets; join round bars with a fillet or a flare groove weld"
    )]
    RoundBar { radius: f64 },
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
    /// A curve call refused, in the kernel's words.
    #[error(transparent)]
    Curve(#[from] curve::CurveRefused),
}

type Result<T> = std::result::Result<T, SpotRefusal>;

/// The words a refusal ends with when it names a fit, or none.
fn fit_words(fits: &Option<f64>) -> String {
    fits.map(|f| format!("; at most {} fits", hundredth(&f))).unwrap_or_default()
}

/// `v` cut down to a whole number of `parts` of 1, never up: a size said to fit does.
pub fn cut_down(v: f64, parts: f64) -> f64 {
    // (a millionth of a part: 7.8 worked out as 7.7999999999 is 7.8)
    (v * parts + 1e-6).floor() / parts
}

/// A size in a refusal's words: to 0.01 mm, not a float's every digit.
pub(crate) fn hundredth(v: &f64) -> f64 {
    cut_down(*v, 100.0)
}

fn bad<T>(why: &'static str) -> Result<T> {
    Err(SpotRefusal::Invalid(why))
}

/// The top of a spot's marks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MarkTop {
    /// Flat, `thickness` (a fraction of `d`) off the face.
    Flat { thickness: f64 },
    /// Dished: a sphere's cap, `rim` (a fraction of `d`) off the face at the edge's outer radius
    /// and `middle` on the axis, `0 < middle < rim`, at most a half sphere (`rim - middle <= edge /
    /// 2`). The face itself is not dented.
    Dish { rim: f64, middle: f64 },
}

/// On which outer faces a spot's marks are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkFaces {
    /// On both outer faces.
    Both,
    /// Only on an outer face the spot's ball does not reach (its radius is no more than that
    /// sheet's thickness), so the spot shows on both faces whatever the sheets; on both faces when
    /// the style has no ball.
    WhereBallHidden,
    /// Only on the last sheet's outer face (along `normal`).
    Upper,
    /// Only on the first sheet's outer face (against `normal`).
    Lower,
}

/// The marks of a [`SpotStyle`]: three zones on an outer face, a core out to diameter `core`, a
/// band out to `band` and an edge out to `edge` (fractions of `d`, `0 < core < band <= edge`; an
/// edge no wider than the band, as [`SpotStyle::within`] can leave it, is not drawn).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotMarks {
    pub core: f64,
    pub band: f64,
    pub edge: f64,
    pub top: MarkTop,
    pub faces: MarkFaces,
}

/// The ball of a [`SpotStyle`]: a sphere of diameter `diameter` (a fraction of `d`) centred on the
/// faying face. It shows on an outer face only where its radius is more than that sheet's
/// thickness, and there it is cut flush with the face: it never stands out of the sheets. Two
/// sheets only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotBall {
    pub diameter: f64,
}

/// The pin of a [`SpotStyle`]: a cylinder of diameter `diameter` (a fraction of `d`) through every
/// sheet, flush with the outer faces, each end dished in when `dish` is set: the depth as a
/// fraction of the outer sheet that end lies in, held to the pin's radius (a half sphere, whose
/// rim meets the pin's wall tangentially). The two ends must leave at least the zone tolerance
/// between them on the axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotPin {
    pub diameter: f64,
    pub dish: Option<f64>,
}

/// What a spot is drawn with: any of marks, a ball and a pin, each sized as fractions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotStyle {
    pub marks: Option<SpotMarks>,
    pub ball: Option<SpotBall>,
    pub pin: Option<SpotPin>,
}

/// Which part of a style a body is, so the app can colour it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpotZone {
    Core,
    Band,
    Edge,
    /// A body through or between the sheets: the ball or the pin.
    Inside,
}

/// Which outer face a mark lies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpotSide {
    /// The last sheet's outer face (along `normal`).
    Upper,
    /// The first sheet's outer face (against `normal`).
    Lower,
    /// Neither: a body through or between the sheets.
    Through,
}

/// One body of a spot weld.
#[derive(Debug)]
pub struct SpotPiece {
    pub body: Body,
    pub zone: SpotZone,
    pub side: SpotSide,
}

/// One spot weld.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotWeld {
    /// The spot's centre on the faying face between the first two sheets.
    pub at: [f64; 3],
    /// That face's normal, from the first sheet into the next (need not be unit).
    pub normal: [f64; 3],
    /// Every sheet's thickness, in stack order along `normal`: at least two.
    pub thicknesses: Vec<f64>,
    /// The spot diameter: a user setting; [`proposed_spot_diameter`] is a tool's proposal.
    pub diameter: f64,
    pub style: SpotStyle,
}

/// The marks every look but [`SpotLook::Ball`] draws on both outer faces: a core of `0.55 d`, a
/// band out to `d` and an edge out to `1.05 d`, flat, `0.006 d` thick.
pub const MARKS: SpotMarks = SpotMarks { core: 0.55, band: 1.0, edge: 1.05, top: MarkTop::Flat { thickness: 0.006 }, faces: MarkFaces::Both };

/// How a spot weld is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpotLook {
    /// The marks on both outer faces, nothing else (the default).
    Marks,
    /// A ball of the spot diameter centred on the faying face; the marks only on an outer face the
    /// ball does not reach. Two sheets only.
    Ball,
    /// The marks and a ball of `0.6 d`. Two sheets only.
    MarksSmallBall,
    /// The marks and a pin of the core's diameter through every sheet.
    MarksThinPin,
    /// The marks and a pin of the spot diameter, each end dished in by `0.3` of its outer sheet.
    MarksPinConcaveEnds,
    /// The marks dished into a shallow inverted dome: `0.04 d` high at the rim, `0.004 d` in the
    /// middle, read as the electrode's dent.
    Dent,
}

impl SpotStyle {
    /// This style for a spot of `diameter` on a site with `room` to the faces' edges
    /// ([`SpotSite::room`]): the marks' edge zone held to that room, so it is drawn on the faces;
    /// left no wider than the band, it is not drawn. The core and the band, the weld's own size,
    /// are never changed: [`spot_site`] has checked that they fit.
    #[must_use]
    pub fn within(self, diameter: f64, room: f64) -> Self {
        let Some(m) = self.marks else {
            return self;
        };
        Self { marks: Some(SpotMarks { edge: m.edge.min(2.0 * room / diameter).max(m.band), ..m }), ..self }
    }
}

impl SpotLook {
    /// Every look, in the order a weld tool lists them.
    pub const ALL: [Self; 6] = [Self::Marks, Self::Ball, Self::MarksSmallBall, Self::MarksThinPin, Self::MarksPinConcaveEnds, Self::Dent];

    /// The look a new spot weld starts with.
    pub const DEFAULT: Self = Self::Marks;

    /// The look's style.
    #[must_use]
    pub const fn style(self) -> SpotStyle {
        let none = SpotStyle { marks: None, ball: None, pin: None };
        match self {
            Self::Marks => SpotStyle { marks: Some(MARKS), ..none },
            Self::Ball => {
                SpotStyle { marks: Some(SpotMarks { faces: MarkFaces::WhereBallHidden, ..MARKS }), ball: Some(SpotBall { diameter: 1.0 }), ..none }
            }
            Self::MarksSmallBall => SpotStyle { marks: Some(MARKS), ball: Some(SpotBall { diameter: 0.6 }), ..none },
            Self::MarksThinPin => SpotStyle { marks: Some(MARKS), pin: Some(SpotPin { diameter: 0.55, dish: None }), ..none },
            Self::MarksPinConcaveEnds => SpotStyle { marks: Some(MARKS), pin: Some(SpotPin { diameter: 1.0, dish: Some(0.3) }), ..none },
            Self::Dent => SpotStyle { marks: Some(SpotMarks { top: MarkTop::Dish { rim: 0.04, middle: 0.004 }, ..MARKS }), ..none },
        }
    }
}

/// The spot diameter a weld tool proposes: `5 √t`, `t` the thinnest sheet in mm.
///
/// A sizing rule, not a shape: BS EN 1090-2:2008+A1:2011 7.5.14.2 asks for a spot diameter as
/// close as practicable to the electrode tip diameter `5 √t`, its `t` the sheet the electrode
/// touches; the AWS C1.1 guidelines take the thinner sheet's parameters for sheets of different
/// thickness, and this takes the thinnest sheet. The user can always set another diameter.
///
/// # Errors
/// [`SpotRefusal::Invalid`] for fewer than two sheets, or a thickness not finite and positive.
pub fn proposed_spot_diameter(thicknesses: &[f64]) -> Result<f64> {
    check_sheets(thicknesses)?;
    Ok(5.0 * thicknesses.iter().fold(f64::INFINITY, |m, &t| m.min(t)).sqrt())
}

pub fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The first and the last sheet's thickness; refuses fewer than two sheets, or a thickness that is
/// not finite and positive.
pub fn check_sheets(thicknesses: &[f64]) -> Result<(f64, f64)> {
    let [first, .., last] = *thicknesses else {
        return bad("fewer than two sheets");
    };
    if !thicknesses.iter().all(|&t| positive(t)) {
        return bad("a sheet thickness that is not finite and positive");
    }
    Ok((first, last))
}

/// The bodies of `spot`, placed at the spot.
///
/// # Errors
/// [`SpotRefusal::Invalid`] for a non-finite point, a zero or non-finite normal, fewer than two
/// sheets, a thickness or diameter that is not finite and positive, a style with no piece or a
/// fraction out of its range (see [`SpotStyle`]), a ball on more than two sheets, a pin whose dished
/// ends meet, and sizes the model cannot hold: a piece thinner than the zone tolerance, or a spot
/// past [`profiles::MAX_COORD`]. The errors of the kernel calls otherwise.
pub fn spot_weld(spot: &SpotWeld) -> Result<Vec<SpotPiece>> {
    let (layout, tol) = checked_layout(spot)?;
    let placement = placement(spot.at, spot.normal)?;
    local_pieces(&layout, tol, &placement, None)
}

/// How the sheets under a spot differ from flush sheets square to its line, as
/// [`spot_site_as_found`] measured them. The default is flush and square.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpotFit {
    /// One per faying face, in stack order along `normal`: how far the next sheet starts past the
    /// end of the one before, along the spot's line; negative where they overlap. Empty for none.
    pub gaps: Vec<f64>,
    /// Where the last sheet's outer face is not square to the line: the point where the line
    /// meets it and its outward unit normal. The marks there are drawn on it.
    pub upper: Option<([f64; 3], [f64; 3])>,
}

/// The bodies of `spot` on sheets as found: [`spot_weld`]'s, with the outer face beyond each gap
/// moved by it (back by an overlap), a ball centred in the first gap, and the last sheet's marks
/// laid on its tilted face where `fit.upper` says so.
///
/// # Errors
/// [`spot_weld`]'s, and [`SpotRefusal::Invalid`] for gaps that are not finite or not one per
/// faying face, or a tilted face whose point or normal is not finite or whose normal has no length.
pub fn spot_weld_fitted(spot: &SpotWeld, fit: &SpotFit) -> Result<Vec<SpotPiece>> {
    let (layout, tol) = fitted_layout(spot, fit)?;
    let place = placement(spot.at, spot.normal)?;
    let upper = fit.upper.map(|(p, n)| placement(p, n)).transpose()?;
    local_pieces(&layout, tol, &place, upper.as_ref())
}

/// The spot's sizes in model units, and the zone tolerance, after [`spot_weld`]'s checks.
fn checked_layout(spot: &SpotWeld) -> Result<(Layout, f64)> {
    fitted_layout(spot, &SpotFit::default())
}

/// [`checked_layout`] on sheets as `fit` gives them, after [`spot_weld_fitted`]'s checks.
fn fitted_layout(spot: &SpotWeld, fit: &SpotFit) -> Result<(Layout, f64)> {
    let (first, last) = check_sheets(&spot.thicknesses)?;
    if !(fit.gaps.is_empty() || fit.gaps.len() + 1 == spot.thicknesses.len()) || !fit.gaps.iter().all(|g| g.is_finite()) {
        return bad("spot gaps that are not finite or not one per faying face");
    }
    if fit.upper.is_some_and(|(p, n)| !p.iter().chain(&n).all(|v| v.is_finite()) || n == [0.0; 3]) {
        return bad("a tilted spot face whose point or normal is not finite or zero");
    }
    if !positive(spot.diameter) {
        return bad("a spot diameter that is not finite and positive");
    }
    if !spot.at.iter().chain(&spot.normal).all(|v| v.is_finite()) {
        return bad("a spot point or normal that is not finite");
    }
    if spot.normal == [0.0; 3] {
        return bad("a zero normal");
    }
    check_style(&spot.style)?;
    if spot.style.ball.is_some() && spot.thicknesses.len() > 2 {
        return bad("a spot's ball is drawn between two sheets only: choose a look without a ball for more sheets");
    }
    let mut layout = Layout::of(spot, first, last, &fit.gaps);
    let tol = profiles::zone_tolerance()?;
    // an edge zone narrower than the zone tolerance (held to a site's room) is not drawn
    if let Some(zones) = &mut layout.zones
        && zones[2] - zones[1] < tol
    {
        zones[2] = zones[1];
    }
    check_sizes(spot, &layout, tol)?;
    Ok((layout, tol))
}

/// Refuses a style with no piece, or a fraction out of its range.
fn check_style(style: &SpotStyle) -> Result<()> {
    if style.marks.is_none() && style.ball.is_none() && style.pin.is_none() {
        return bad("a spot style with no marks, ball or pin");
    }
    if let Some(m) = style.marks {
        if !(positive(m.core) && positive(m.band) && positive(m.edge)) || m.core >= m.band || m.band > m.edge {
            return bad("spot marks whose diameters are not positive and increasing");
        }
        match m.top {
            MarkTop::Flat { thickness } if !positive(thickness) => return bad("flat spot marks whose thickness is not positive"),
            MarkTop::Dish { rim, middle } if !(positive(rim) && positive(middle) && middle < rim) => {
                return bad("a spot dish whose middle is not between 0 and its rim");
            }
            // past a half sphere the cap's profile turns back over itself
            MarkTop::Dish { rim, middle } if rim - middle > m.edge / 2.0 => {
                return bad("a spot dish deeper than its outer radius (past a half sphere)");
            }
            _ => {}
        }
    }
    if style.ball.is_some_and(|b| !positive(b.diameter)) {
        return bad("a spot ball whose diameter is not positive");
    }
    if style.pin.is_some_and(|p| !positive(p.diameter) || p.dish.is_some_and(|c| !positive(c))) {
        return bad("a spot pin whose diameter or dish is not positive");
    }
    Ok(())
}

/// The marks' top in model units: flat, this high off the face; or dished, `rim` and `middle` off
/// the face.
#[derive(Debug, Clone, Copy)]
enum Top {
    Flat(f64),
    Dish { rim: f64, middle: f64 },
}

/// Every size of a spot in model units, local frame: the first faying face `z = 0` (where the line
/// leaves the first sheet), the last sheet's outer face `z = t_u` (every gap included), the first
/// sheet's outer face `z = -t_l`.
struct Layout {
    t_u: f64,
    t_l: f64,
    thinnest: f64,
    /// Where the ball is centred: the middle of the first gap, `0` for touching sheets.
    ball_at: f64,
    /// Zone radii: core, band, edge.
    zones: Option<[f64; 3]>,
    top: Option<Top>,
    /// Marks on the upper and on the lower face.
    marks_on: [bool; 2],
    ball: Option<f64>,
    /// A pin's radius, and each end's dish depth (upper, lower).
    pin: Option<(f64, [Option<f64>; 2])>,
}

impl Layout {
    /// `first` and `last` are the outer sheets' thicknesses; `gaps` one per faying face, or empty.
    fn of(spot: &SpotWeld, first: f64, last: f64, gaps: &[f64]) -> Self {
        let (d, style) = (spot.diameter, &spot.style);
        let t_u = spot.thicknesses.iter().skip(1).sum::<f64>() + gaps.iter().sum::<f64>();
        let ball_at = gaps.first().map_or(0.0, |g| g / 2.0);
        let ball = style.ball.map(|b| b.diameter * d / 2.0);
        // the ball reaches an outer face `t` from its centre
        let shows = |t: f64| ball.is_some_and(|r| r > t);
        let pin = style.pin.map(|p| {
            let r = p.diameter * d / 2.0;
            let end = |t: f64| p.dish.map(|f| (f * t).min(r));
            (r, [end(last), end(first)])
        });
        Self {
            t_u,
            t_l: first,
            thinnest: spot.thicknesses.iter().fold(f64::INFINITY, |m, &v| m.min(v)),
            ball_at,
            zones: style.marks.map(|m| [m.core * d / 2.0, m.band * d / 2.0, m.edge * d / 2.0]),
            top: style.marks.map(|m| match m.top {
                MarkTop::Flat { thickness } => Top::Flat(thickness * d),
                MarkTop::Dish { rim, middle } => Top::Dish { rim: rim * d, middle: middle * d },
            }),
            marks_on: match style.marks.map(|m| m.faces) {
                None => [false, false],
                Some(MarkFaces::Both) => [true, true],
                Some(MarkFaces::WhereBallHidden) => [!shows(t_u - ball_at), !shows(first + ball_at)],
                Some(MarkFaces::Upper) => [true, false],
                Some(MarkFaces::Lower) => [false, true],
            },
            ball,
            pin,
        }
    }

    /// Every number [`curved_pieces`] reads of the layout.
    fn numbers(&self) -> Vec<f64> {
        let mut out = vec![self.t_u, self.t_l, self.ball_at, self.ball.unwrap_or(0.0)];
        out.extend(self.zones.unwrap_or_default());
        out.extend(match self.top {
            None => [0.0; 3],
            Some(Top::Flat(h)) => [1.0, h, 0.0],
            Some(Top::Dish { rim, middle }) => [2.0, rim, middle],
        });
        out.extend(self.marks_on.map(|on| f64::from(u8::from(on))));
        let (r, ends) = self.pin.unwrap_or_default();
        out.push(r);
        out.extend(ends.map(|c| c.unwrap_or(0.0)));
        out
    }

    /// The widest footprint [`curved_pieces`] cuts from a face, its margins past the pin, the ball and
    /// the marks included.
    fn widest(&self) -> f64 {
        let edge = self.zones.map_or(0.0, |z| z[2]);
        let high = if let Some(Top::Flat(h)) = self.top { h } else { 0.0 };
        let inside = self.ball.unwrap_or(0.0).max(self.pin.map_or(0.0, |p| p.0));
        (edge + high).max(1.1 * edge.max(inside))
    }

    /// Every length the spot builds with: its pieces' radii, heights, widths and depths.
    fn lengths(&self) -> Vec<f64> {
        let mut out = vec![self.t_l, self.thinnest];
        if let Some([core, band, edge]) = self.zones {
            out.extend([core, band - core, edge]);
            if edge > band {
                out.push(edge - band);
            }
        }
        match self.top {
            Some(Top::Flat(h)) => out.push(h),
            Some(Top::Dish { rim, middle }) => out.extend([rim, middle, rim - middle]),
            None => {}
        }
        out.extend(self.ball);
        if let Some((r, ends)) = self.pin {
            out.push(r);
            out.extend(ends.into_iter().flatten());
        }
        out
    }
}

/// Refuses sizes the model cannot hold, before any piece is built (a kernel call would refuse them
/// with its own, misleading reason).
fn check_sizes(spot: &SpotWeld, layout: &Layout, tol: f64) -> Result<()> {
    let lengths = layout.lengths();
    let largest = lengths.iter().fold(layout.t_u.abs(), |m, &l| m.max(l));
    let reach = spot.at.iter().fold(0.0_f64, |m, &c| m.max(c.abs())) + largest;
    if !layout.t_u.is_finite() || lengths.iter().any(|l| !l.is_finite()) || reach > profiles::MAX_COORD {
        return bad("a spot diameter or sheet so large that the spot passes the model's size limit");
    }
    // the last sheet's outer face is a coordinate (every gap and overlap in it), not a length: it
    // must lie past the first faying face, or the fit's overlaps put it inside the first sheet
    if layout.t_u < tol {
        return bad("a spot fit whose overlaps put the last sheet's outer face inside the first sheet");
    }
    if let Some((_, [upper, lower])) = layout.pin {
        let between = (layout.t_u - upper.unwrap_or(0.0)) - (-layout.t_l + lower.unwrap_or(0.0));
        if between < tol {
            return bad("a spot pin whose dished ends meet or cross on its axis");
        }
    }
    if lengths.iter().any(|&l| l < tol) {
        return bad("a spot diameter or sheet so small that a piece of the spot is thinner than the zone tolerance");
    }
    Ok(())
}

/// The map from the local frame (the spot at the origin, its normal along +Z) to the spot.
fn placement(at: [f64; 3], normal: [f64; 3]) -> Result<affine::Matrix> {
    let [n, u] = affine::orthonormal_axes(normal, [1.0, 0.0, 0.0]).map_err(|_| SpotRefusal::Invalid("a zero normal"))?;
    // the third axis, n × u: u turned a quarter about n
    let w = affine::apply_point(&affine::rotation([0.0; 3], n, FRAC_PI_2)?, u);
    Ok([[u[0], u[1], u[2], 0.0], [w[0], w[1], w[2], 0.0], [n[0], n[1], n[2], 0.0], [at[0], at[1], at[2], 1.0]])
}

/// The pieces, each made in the local frame and moved by `place` to the spot; the upper marks,
/// where `tilted` is given, made on the local `z = 0` and moved by it onto the tilted face.
fn local_pieces(layout: &Layout, tol: f64, place: &affine::Matrix, tilted: Option<&affine::Matrix>) -> Result<Vec<SpotPiece>> {
    let (t_u, t_l) = (layout.t_u, layout.t_l);
    // (the marks of the second face are the first's, moved, also where one spot is built alone)
    let _repeats = weld_repeat::Repeats::start();
    let mut pieces = Vec::new();
    let inside = |body| SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through };
    if let Some(r) = layout.ball {
        let ball = weld_repeat::body("spot ball", &[r, layout.ball_at, t_u, t_l], place, || {
            let ball = profiles::ball([0.0, 0.0, layout.ball_at], r, Some(place))?;
            // held between the two outer faces, flush where it reaches them (guide SP16, SP02)
            if r > t_u - layout.ball_at || r > t_l + layout.ball_at {
                let (at, n) = (affine::apply_point(place, [0.0; 3]), [place[2][0], place[2][1], place[2][2]]);
                return boolean(&ball, &column(at, n, 2.0 * r, [-t_l, t_u])?, BoolOp::Intersect)?
                    .ok_or(SpotRefusal::Invalid("a spot ball that came out empty between the outer faces"));
            }
            Ok(ball)
        })?;
        pieces.push(inside(ball));
    }
    if let Some((r, [upper, lower])) = layout.pin {
        let sizes = [r, t_u, t_l, upper.unwrap_or(0.0), lower.unwrap_or(0.0)];
        pieces.push(inside(weld_repeat::body("spot pin", &sizes, place, || pin(r, t_u, t_l, upper, lower, tol, place))?));
    }
    if let (Some(zones), Some(top)) = (layout.zones, layout.top) {
        let _zones_span = solidcraft_profile::span("weld", "spot_zones");
        let radii = [0.0, zones[0], zones[1], zones[2]];
        // a zone is one body whatever face of whatever sheet it lies on: standing on z = 0 of its own
        // frame, which is laid on the face
        let (h, dish, shape) = match top {
            Top::Flat(h) => (h, None, [h, 0.0, 0.0]),
            Top::Dish { rim, middle } => (rim, Some(Dish::of(0.0, 1.0, zones[2], rim, middle, &radii, tol)?), [rim, middle, zones[2]]),
        };
        let upper = tilted.map_or((t_u, place), |m| (0.0, m));
        for ((side, (face, place), sense), on) in
            [(SpotSide::Upper, upper, 1.0), (SpotSide::Lower, (-t_l, place), -1.0)].into_iter().zip(layout.marks_on)
        {
            if !on {
                continue;
            }
            let at = standing(place, face, sense);
            for (i, zone) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().enumerate() {
                let (inner, outer) = (radii[i], radii[i + 1]);
                // an edge zone held to the band's width (no room past it) is not drawn
                if outer <= inner {
                    continue;
                }
                let body = weld_repeat::body("spot mark", &[inner, outer, shape[0], shape[1], shape[2]], &at, || {
                    let mut curves = vec![line((inner, 0.0), (outer, 0.0))];
                    match &dish {
                        Some(dish) => {
                            curves.push(line((outer, 0.0), (outer, dish.heights[i + 1])));
                            curves.extend(profiles::curve_pieces(&dish.arc, [dish.at[i], dish.at[i + 1]])?);
                            curves.push(line((inner, dish.heights[i]), (inner, 0.0)));
                        }
                        None => curves.extend([line((outer, 0.0), (outer, h)), line((outer, h), (inner, h)), line((inner, h), (inner, 0.0))]),
                    }
                    revolve(&curves, &at)
                })?;
                pieces.push(SpotPiece { body, zone, side });
            }
        }
    }
    Ok(pieces)
}

/// The frame of marks on the face at height `face` of the frame `place`: standing up along its z
/// (`sense` 1), or turned half a turn about its x to stand down (-1).
fn standing(place: &affine::Matrix, face: f64, sense: f64) -> affine::Matrix {
    let [u, w, n, at] = *place;
    let turned = |v: [f64; 4]| v.map(|c| sense * c);
    [u, turned(w), turned(n), std::array::from_fn(|k| at[k] + face * n[k])]
}

/// A dished top on one face: the arc of its sphere through the rim and the middle, in the profile
/// plane, and the arc's parameter and height at each zone radius.
struct Dish {
    arc: RecordCurve,
    at: [f64; 4],
    heights: [f64; 4],
}

impl Dish {
    /// On the face at `face`, standing out along `sense`: `rim` off it at radius `ro`, `middle` on
    /// the axis; at each of `radii`, ascending from 0 to `ro`.
    fn of(face: f64, sense: f64, ro: f64, rim: f64, middle: f64, radii: &[f64; 4], tol: f64) -> Result<Self> {
        let (zr, zm) = (face + sense * rim, face + sense * middle);
        let arc = curve::arc_through([[-ro, 0.0, zr], [0.0, 0.0, zm], [ro, 0.0, zr]])?;
        let (mut at, mut heights) = ([0.0; 4], [0.0; 4]);
        for (i, &rho) in radii.iter().enumerate() {
            let (t, z) = where_at(&arc, rho, face, sense, tol)?;
            at[i] = t;
            heights[i] = z;
        }
        Ok(Self { arc, at, heights })
    }
}

/// The parameter and height where the profile arc `arc` crosses the line at radius `rho`, found from
/// the face at `face` out along `sense`.
fn where_at(arc: &RecordCurve, rho: f64, face: f64, sense: f64, tol: f64) -> Result<(f64, f64)> {
    let found = curve::closest_to_ray(arc, [rho, 0.0, face], [0.0, 0.0, sense], tol)?;
    let Some(p) = found.filter(|p| p.distance <= tol) else {
        return bad("a dish whose height at a zone's radius was not found");
    };
    Ok((p.parameter, p.point[2]))
}

/// The line from `a` to `b`, each `(ρ, z)` in the profile plane (local XZ).
fn line((ra, za): (f64, f64), (rb, zb): (f64, f64)) -> Curve {
    Curve::Line { start: [ra, 0.0, za], end: [rb, 0.0, zb] }
}

/// The body swept by revolving the closed profile `curves` once about the local Z axis, moved by
/// `place`.
fn revolve(curves: &[Curve], place: &affine::Matrix) -> Result<Body> {
    Ok(profiles::revolve_curves(curves, [0.0; 3], [0.0, 0.0, 1.0], TAU, true, Some(place))?)
}

/// The pin of radius `r` from `z = -t_l` to `z = t_u`, each end flat or dished by the depth given,
/// moved by `place`.
fn pin(r: f64, t_u: f64, t_l: f64, upper: Option<f64>, lower: Option<f64>, tol: f64, place: &affine::Matrix) -> Result<Body> {
    // an end dished `c` into the face at `face`, from the axis out to the pin's wall
    let dished = |face: f64, sense: f64, c: f64| -> Result<Vec<Curve>> {
        let arc = curve::arc_through([[-r, 0.0, face], [0.0, 0.0, face - sense * c], [r, 0.0, face]])?;
        let (t, _) = where_at(&arc, 0.0, face, -sense, tol)?;
        Ok(profiles::curve_pieces(&arc, [t, 1.0])?)
    };
    let mut curves = vec![line((r, -t_l), (r, t_u))];
    match upper {
        None => curves.push(line((r, t_u), (0.0, t_u))),
        Some(c) => curves.extend(dished(t_u, 1.0, c)?),
    }
    curves.push(line((0.0, t_u - upper.unwrap_or(0.0)), (0.0, -t_l + lower.unwrap_or(0.0))));
    match lower {
        None => curves.push(line((0.0, -t_l), (r, -t_l))),
        Some(c) => curves.extend(dished(-t_l, -1.0, c)?),
    }
    revolve(&curves, place)
}

/// One sheet a spot joins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpotSheet {
    /// The sheet, by its place in the list given to [`spot_site`].
    pub sheet: usize,
    /// The record face the spot's line enters it by.
    pub near: usize,
    /// The record face it leaves it by.
    pub far: usize,
    /// The distance between the two along the line.
    pub thickness: f64,
}

/// Where a spot weld sits: what [`SpotWeld`] needs, and the faces it was read from.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotSite {
    /// The spot's centre on the faying face between the first two sheets.
    pub at: [f64; 3],
    /// The spot's unit line, from the picked face into the stack.
    pub normal: [f64; 3],
    /// The sheets in stack order along `normal`, the picked one first.
    pub sheets: Vec<SpotSheet>,
    /// How far the spot's line lies from the nearest edge of every face it crosses: at least half
    /// the diameter. The marks' edge zone is held to it ([`SpotStyle::within`]) so it stays on the
    /// faces. Infinite when no face has an edge.
    pub room: f64,
}

/// The site of a spot of `diameter` picked at `point` on record face `face` of sheet `picked`, the
/// sheets of the stack listed in `sheets` (any order, at least two).
///
/// The spot's line runs from the point along the picked face's inward normal, through the stack.
/// Each listed sheet must be crossed (a folded one once for each of its layers in the stack, a
/// hem), the sheets must follow one another along the line without a gap or an overlap, every face
/// crossed must be flat and square to the line, and
/// the spot's footprint must lie inside every such face. The sheets are read, never changed: the
/// solves run on each body's kernel form, never on its record. [`spot_site_as_found`] builds where
/// this refuses a gap, an overlap or a tilt.
///
/// # Errors
/// [`SpotRefusal::Invalid`] for fewer than two sheets, a picked sheet not in the list, a face the
/// picked sheet does not have, a point that is not finite or a diameter that is not finite and
/// positive. The other [`SpotRefusal`]s where the stack does not take the spot. The errors of the
/// kernel calls otherwise.
pub fn spot_site(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64) -> Result<SpotSite> {
    flat_site(sheets, picked, face, point, diameter, true).map(|found| found.site)
}

/// Something off in a stack that still takes the spot, past the zone tolerance; sheets by their
/// place in the list given to [`spot_site_as_found`].
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum SpotNotice {
    /// Along the spot's line, sheet `sheet` starts `gap` past the end of the sheet before it.
    Gap { sheet: usize, gap: f64 },
    /// Along the spot's line, sheet `sheet` starts `overlap` before the sheet before it ends.
    Overlap { sheet: usize, overlap: f64 },
    /// Record face `face` of sheet `sheet` is tilted `angle` (radians) off square to the line.
    Tilted { sheet: usize, face: usize, angle: f64 },
}

/// A spot's site on sheets as found: the site, how the sheets differ from flush and square, and
/// what to tell the user.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotFound {
    pub site: SpotSite,
    /// For [`spot_weld_fitted`].
    pub fit: SpotFit,
    pub notices: Vec<SpotNotice>,
}

/// [`spot_site`] on sheets as found: a gap or an overlap between sheets, or a flat face tilted off
/// square to the line, builds and comes back as a [`SpotNotice`] past the zone tolerance; every gap
/// measured, however small, is in [`SpotFound::fit`]. The sheets' thicknesses are measured along
/// the line.
///
/// # Errors
/// [`spot_site`]'s, but for [`SpotRefusal::SheetsApart`], [`SpotRefusal::SheetsOverlap`] between
/// sheets crossed whole and [`SpotRefusal::FaceNotSquare`]. A point inside another sheet is still
/// [`SpotRefusal::SheetsOverlap`]: that sheet covers the picked face.
pub fn spot_site_as_found(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64) -> Result<SpotFound> {
    flat_site(sheets, picked, face, point, diameter, false)
}

/// [`spot_site`] when `strict`, else [`spot_site_as_found`].
fn flat_site(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64, strict: bool) -> Result<SpotFound> {
    let body = picked_body(sheets, picked, face, point, diameter)?;
    let tol = profiles::zone_tolerance()?;
    let out = flat_normal(body, picked, face)?;
    let normal = out.map(|v| -v);
    let (crossed, gaps, mut notices) = crossed_sheets(sheets, body, face, point, normal, out, tol, strict)?;

    // every face crossed flat (square, or tilted with a notice), and the footprint inside it
    let mut upper = None;
    let last = crossed.last().map(|(sheet, _, far)| (*sheet, far.face));
    let mut tightest: Option<(f64, usize, usize)> = None;
    for &(sheet, near, far) in &crossed {
        let Some(&b) = sheets.get(sheet) else {
            continue;
        };
        let reach = reach(b, diameter)?;
        for hit in [near, far] {
            let n = flat_normal(b, sheet, hit.face)?;
            if b.face_square_level(hit.face, v3(normal), v3(point))?.is_none() {
                if strict {
                    return Err(SpotRefusal::FaceNotSquare { sheet, face: hit.face });
                }
                notices.push(SpotNotice::Tilted { sheet, face: hit.face, angle: tilt(normal, n)? });
                if last == Some((sheet, hit.face)) {
                    upper = Some((hit.point, n));
                }
            }
            let edges = b.rim_edges(&[hit.face])?;
            if edges.is_empty() {
                continue;
            }
            // from the spot's line (a segment of it through the sheet, past the sheet's box both
            // ways), not from where it crosses the face: on a tilted face the two differ
            let (from, to) = (along(hit.point, normal, -reach), along(hit.point, normal, reach));
            let Some(c) = segment_closest(v3(from), v3(to), b, Members::Edges(&edges))? else {
                return Err(SpotRefusal::EdgeNotMeasured { sheet, face: hit.face });
            };
            if tightest.is_none_or(|(room, ..)| c.distance < room) {
                tightest = Some((c.distance, sheet, hit.face));
            }
        }
    }
    if let Some((room, sheet, face)) = tightest.filter(|(room, ..)| 2.0 * room < diameter) {
        return Err(SpotRefusal::PastFaceEdge { sheet, face, diameter, fits: 2.0 * room });
    }
    let site = site_of(point, normal, crossed, tightest.map_or(f64::INFINITY, |(room, ..)| room));
    Ok(SpotFound { site, fit: SpotFit { gaps, upper }, notices })
}

/// The picked sheet, after the input checks [`spot_site`], [`spot_site_as_found`] and
/// [`spot_site_curved`] share.
fn picked_body<'a>(sheets: &[&'a Body], picked: usize, face: usize, point: [f64; 3], diameter: f64) -> Result<&'a Body> {
    if !point.iter().all(|v| v.is_finite()) {
        return bad("a spot point that is not finite");
    }
    if !positive(diameter) {
        return bad("a spot diameter that is not finite and positive");
    }
    let Some(&body) = sheets.get(picked) else {
        return bad("a picked sheet not in the list");
    };
    if face >= body.face_count() {
        return bad("a picked face the picked sheet does not have");
    }
    Ok(body)
}

/// How far outside the picked face a ray into the stack starts (mm), as [`crate::weld_build`]'s
/// other rays do: past the kernel's reach at a ray's end (its 0.001 curve tolerance).
const RAY_BACK: f64 = 0.01;

/// How many times the zone tolerance apart two pieces of one round face may be met by a line through the seam between
/// them: the kernel tells one crossing by as much.
const SEAM: f64 = 2.0;

/// Where the line from `point`, on a face of the stack, along unit `normal` meets the faces of `b`,
/// nearest first, each distance measured from the point. A point on a face is on it only to within
/// rounding, and whether a ray started there meets that face is then left to the kernel's solve of
/// the ray's end, which finds it or not by where the point is: the ray starts [`RAY_BACK`] outside.
/// A round face parted along the line it closes on ([`whole_face`]) is met once there, not once a piece (SP17: a
/// sheet clicked on that line read as 0 thick).
///
/// # Errors
/// The kernel's.
pub(crate) fn hits_from(b: &Body, point: [f64; 3], normal: [f64; 3], tol: f64) -> std::result::Result<Vec<FaceHit>, KernelError> {
    let mut hits = b.face_hits_by_ray(along(point, normal, -RAY_BACK), normal)?;
    for hit in &mut hits {
        hit.distance -= RAY_BACK;
    }
    hits.retain(|hit| hit.distance >= -tol);
    hits.dedup_by(|next, hit| next.distance - hit.distance <= SEAM * tol && one_skin(b, hit.face, next.face));
    Ok(hits)
}

/// Whether the line in from `point` on record face `face` of `body` goes through more than one layer
/// of the body itself, one on the other (a hem): a stack of one part.
pub(crate) fn folded_under(body: &Body, face: usize, point: [f64; 3]) -> bool {
    let (Ok(tol), Ok(Some(n))) = (profiles::zone_tolerance(), body.face_normal_at(face, v3(point))) else {
        return false;
    };
    let out = [n.x, n.y, n.z];
    crossed_sheets(&[body], body, face, point, out.map(|v| -v), out, tol, false).is_ok()
}

/// Whether a later wall of a sheet, starting at `near` along the line, is a layer of the stack on the
/// layer `before` (its two ends): nearer it than that one is thick.
fn is_layer(before: [f64; 2], near: f64, tol: f64) -> bool {
    near - before[1] < before[1] - before[0] - tol
}

/// How far in from `point`, on record face `face` of the first of `sheets`, that sheet's next wall
/// starts that is no layer of the stack: a tube's far wall. A part met past it is not lapped under
/// the sheet. Infinite where there is none.
pub(crate) fn far_wall(sheets: &[&Body], face: usize, point: [f64; 3]) -> f64 {
    let normal = sheets.first().and_then(|top| top.face_normal_at(face, v3(point)).ok().flatten());
    let (Ok(tol), Some(n)) = (profiles::zone_tolerance(), normal) else {
        return f64::INFINITY;
    };
    let inward = [-n.x, -n.y, -n.z];
    let mut walls = Vec::new();
    for (sheet, b) in sheets.iter().enumerate() {
        for (i, [near, far]) in hits_from(b, point, inward, tol).unwrap_or_default().as_chunks::<2>().0.iter().enumerate() {
            walls.push((sheet, [near.distance, far.distance], i == 0));
        }
    }
    walls.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
    let mut before: Option<[f64; 2]> = None;
    for (sheet, wall, first) in walls {
        if first || before.is_some_and(|before| is_layer(before, wall[0], tol)) {
            before = Some(wall);
        } else if sheet == 0 {
            return wall[0];
        }
    }
    f64::INFINITY
}

/// Each sheet the line from `point` along `normal` crosses (`out` the other way), with where it
/// enters and leaves it, in stack order: the point on the picked face first, every sheet crossed
/// once, or once for each of its layers in the stack (a hem, a sheet held in one); and the gap
/// along the line at each faying face. A later wall of a sheet is a layer where it lies nearer the
/// layer before it than that one is thick, as a sheet past the stack's reach is one of it: a tube's
/// far wall is not (SP30, its first wall is the sheet welded). A gap or an overlap beyond the zone
/// tolerance `tol` between one sheet and the next is refused when `strict`, else a [`SpotNotice`].
pub(crate) fn crossed_sheets(
    sheets: &[&Body],
    body: &Body,
    face: usize,
    point: [f64; 3],
    normal: [f64; 3],
    out: [f64; 3],
    tol: f64,
    strict: bool,
) -> Result<(Vec<(usize, FaceHit, FaceHit)>, Vec<f64>, Vec<SpotNotice>)> {
    let on_face = hits_from(body, point, normal, tol)?.first().is_some_and(|h| h.distance <= tol && one_skin(body, face, h.face));
    if !on_face {
        return Err(SpotRefusal::PointOffFace);
    }
    // every wall the line goes through, and whether it is its sheet's first
    let mut walls: Vec<(usize, FaceHit, FaceHit, bool)> = Vec::new();
    for (sheet, b) in sheets.iter().enumerate() {
        // shortcut: a line through an edge meets both its faces at one distance and is refused as
        // crossed again, not as past the face's edge; merge hits at one distance if the app needs
        // the right name
        match hits_from(b, point, normal, tol)?.as_slice() {
            [] if b.face_hits_by_ray(point, out)?.is_empty() => return Err(SpotRefusal::SheetMissed { sheet }),
            [] => return Err(SpotRefusal::FaceNotOuter { sheet }),
            // one hit: the point lies inside that sheet
            [_] => return Err(SpotRefusal::SheetsOverlap { sheet }),
            hits if hits.len().is_multiple_of(2) => {
                for (i, [near, far]) in hits.as_chunks::<2>().0.iter().enumerate() {
                    walls.push((sheet, *near, *far, i == 0));
                }
            }
            _ => return Err(SpotRefusal::SheetCrossedAgain { sheet }),
        }
    }
    walls.sort_by(|a, b| a.1.distance.total_cmp(&b.1.distance));
    let mut crossed: Vec<(usize, FaceHit, FaceHit)> = Vec::new();
    for (sheet, near, far, first) in walls {
        let layer = crossed.last().is_some_and(|(_, n, f)| is_layer([n.distance, f.distance], near.distance, tol));
        if first || layer {
            crossed.push((sheet, near, far));
        }
    }
    if crossed.len() < 2 {
        return bad("fewer than two sheets");
    }
    let (mut gaps, mut notices) = (Vec::new(), Vec::new());
    for pair in crossed.windows(2) {
        let [(_, _, before), (sheet, next, _)] = pair else {
            continue;
        };
        let gap = next.distance - before.distance;
        gaps.push(gap);
        let notice = if gap < -tol {
            SpotNotice::Overlap { sheet: *sheet, overlap: -gap }
        } else if gap > tol {
            SpotNotice::Gap { sheet: *sheet, gap }
        } else {
            continue;
        };
        if strict {
            return Err(match notice {
                SpotNotice::Gap { sheet, gap } => SpotRefusal::SheetsApart { sheet, gap },
                _ => SpotRefusal::SheetsOverlap { sheet: *sheet },
            });
        }
        notices.push(notice);
    }
    // the last sheet's outer face must lie past the first sheet's far face (both kernel distances
    // along the line): an overlap past it leaves no stack to build on
    if let (Some((_, _, first)), Some((sheet, _, top))) = (crossed.first(), crossed.last())
        && top.distance - first.distance < tol
    {
        return Err(SpotRefusal::SheetsOverlap { sheet: *sheet });
    }
    Ok((crossed, gaps, notices))
}

/// The site of the line from `point` along `normal` through the sheets `crossed`, `room` from the
/// line to the nearest edge of a face it crosses.
fn site_of(point: [f64; 3], normal: [f64; 3], crossed: Vec<(usize, FaceHit, FaceHit)>, room: f64) -> SpotSite {
    SpotSite {
        room,
        // where the line leaves the picked sheet
        at: crossed.first().map_or(point, |(_, _, far)| far.point),
        normal,
        sheets: crossed
            .into_iter()
            .map(|(sheet, near, far)| SpotSheet { sheet, near: near.face, far: far.face, thickness: far.distance - near.distance })
            .collect(),
    }
}

/// The stack under `point` on record face `face` of the first of `sheets`, flat or curved, before a
/// spot there has a size: the sheets the line crosses, the room to their faces' edges, and what is
/// off between them. Nothing of the faces round the line is proved.
///
/// # Errors
/// [`crossed_sheets`]'s, [`SpotRefusal::PointOffFace`] and the kernel's.
pub(crate) fn crossed_site(sheets: &[&Body], face: usize, point: [f64; 3]) -> Result<(SpotSite, Vec<SpotNotice>)> {
    let Some(&body) = sheets.first() else {
        return bad("a picked sheet not in the list");
    };
    let Some(n) = body.face_normal_at(face, v3(point))? else {
        return Err(SpotRefusal::PointOffFace);
    };
    let out = [n.x, n.y, n.z];
    let normal = out.map(|v| -v);
    let (crossed, _, notices) = crossed_sheets(sheets, body, face, point, normal, out, profiles::zone_tolerance()?, false)?;
    let mut room = f64::INFINITY;
    for &(sheet, near, far) in &crossed {
        let Some(&b) = sheets.get(sheet) else {
            continue;
        };
        let reach = reach(b, 0.0)?;
        for hit in [near, far] {
            let edges = b.rim_edges(&whole_face(b, hit.face))?;
            if edges.is_empty() {
                continue;
            }
            // (a hole in a tube's far wall is in the same face, but not by the spot)
            let [low, high] = own_wall(b, Some(hit.face), hit.point, normal, [-reach, reach]);
            let (from, to) = (along(hit.point, normal, low), along(hit.point, normal, high));
            if let Some(c) = segment_closest(v3(from), v3(to), b, Members::Edges(&edges))? {
                room = room.min(c.distance);
            }
        }
    }
    Ok((site_of(point, normal, crossed, room), notices))
}

/// The site of a spot of `diameter` picked at `point` on record face `face` of sheet `picked`, on
/// sheets that may be curved: [`spot_site`]'s, with the line along the picked face's inward
/// normal at the point, and in place of "flat and square" every face crossed single-valued over
/// the spot's footprint (the faces within half the diameter of the line, each plane square to the
/// line meeting it once), its edges at least half the diameter from the line itself (not from the
/// point where it crosses the face); its room is measured to the line too. On flat, square
/// sheets it is [`spot_site`]'s site.
///
/// # Errors
/// [`spot_site`]'s, with [`SpotRefusal::FaceNotSingleValued`] in place of
/// [`SpotRefusal::FaceNotFlat`] and [`SpotRefusal::FaceNotSquare`], and
/// [`SpotRefusal::PastFaceEdge`] measured to the line.
pub fn spot_site_curved(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64) -> Result<SpotSite> {
    curved_site(sheets, picked, face, point, diameter, true).map(|found| found.site)
}

/// [`spot_site_curved`] on sheets as found, by [`spot_site_as_found`]'s rule: a gap or an overlap
/// between sheets builds and comes back as a [`SpotNotice`] past the zone tolerance, every gap
/// measured in [`SpotFound::fit`]. For [`spot_weld_found`].
///
/// # Errors
/// [`spot_site_curved`]'s, but for [`SpotRefusal::SheetsApart`] and [`SpotRefusal::SheetsOverlap`]
/// between sheets crossed whole.
pub fn spot_site_curved_as_found(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64) -> Result<SpotFound> {
    curved_site(sheets, picked, face, point, diameter, false)
}

/// [`spot_site_curved`] when `strict`, else [`spot_site_curved_as_found`].
pub(crate) fn curved_site(sheets: &[&Body], picked: usize, face: usize, point: [f64; 3], diameter: f64, strict: bool) -> Result<SpotFound> {
    let _span = solidcraft_profile::span("weld", "spot_spot_site_curved");
    let body = picked_body(sheets, picked, face, point, diameter)?;
    let tol = profiles::zone_tolerance()?;
    let Some(n) = body.face_normal_at(face, v3(point))? else {
        return Err(SpotRefusal::PointOffFace);
    };
    let out = [n.x, n.y, n.z];
    let normal = out.map(|v| -v);
    let (crossed, gaps, notices) = crossed_sheets(sheets, body, face, point, normal, out, tol, strict)?;

    let r = diameter / 2.0;
    let mut tightest: Option<(f64, usize, usize)> = None;
    // the first face not proved single-valued, and the largest radius proved on every such face
    let mut folded: Option<(usize, usize)> = None;
    let mut proved = r;
    for &(sheet, near, far) in &crossed {
        let Some(&b) = sheets.get(sheet) else {
            continue;
        };
        let reach = reach(b, diameter)?;
        for hit in [near, far] {
            let edges = b.rim_edges(&whole_face(b, hit.face))?;
            if !edges.is_empty() {
                // (a hole in a tube's far wall is in the same face, but not by the spot)
                let [low, high] = own_wall(b, Some(hit.face), hit.point, normal, [-reach, reach]);
                let (from, to) = (along(hit.point, normal, low), along(hit.point, normal, high));
                let Some(c) = segment_closest(v3(from), v3(to), b, Members::Edges(&edges))? else {
                    return Err(SpotRefusal::EdgeNotMeasured { sheet, face: hit.face });
                };
                if tightest.is_none_or(|(room, ..)| c.distance < room) {
                    tightest = Some((c.distance, sheet, hit.face));
                }
            }
            // a flat or a round face says so itself; the footprint of any other is cut to prove it
            if told_by_surface(b, hit.face, hit.point, normal, r, tol)? {
                continue;
            }
            let face_sheet = face_sheet(b, hit.face, tol)?;
            if !single_valued(&face_sheet, hit.point, normal, r)? {
                folded = folded.or(Some((sheet, hit.face)));
                // the largest radius proved on every face so far, if this one holds there too
                if proved > 0.0 && !(proved < r && single_valued(&face_sheet, hit.point, normal, proved)?) {
                    proved = largest_that(proved, |x| single_valued(&face_sheet, hit.point, normal, x))?.unwrap_or(0.0);
                }
            }
        }
    }
    if let Some((room, sheet, face)) = tightest.filter(|(room, ..)| 2.0 * room < diameter) {
        return Err(SpotRefusal::PastFaceEdge { sheet, face, diameter, fits: 2.0 * room });
    }
    if let Some((sheet, face)) = folded {
        let fits = (proved > 0.0).then_some(2.0 * proved.min(tightest.map_or(f64::INFINITY, |(room, ..)| room)));
        return Err(SpotRefusal::FaceNotSingleValued { sheet, face, diameter, fits });
    }
    let site = site_of(point, normal, crossed, tightest.map_or(f64::INFINITY, |(room, ..)| room));
    Ok(SpotFound { site, fit: SpotFit { gaps, upper: None }, notices })
}

/// The angle between the lines of the unit vectors `a` and `b` (`0` to a quarter turn), from the
/// kernel: `b`'s turn from `a` about the axis square to both (`a` and its square in their plane,
/// that one turned a quarter about `a`), folded to the line's.
fn tilt(a: [f64; 3], b: [f64; 3]) -> Result<f64> {
    let [x, y] = affine::orthonormal_axes(a, b)?;
    let axis = affine::apply_point(&affine::rotation([0.0; 3], x, FRAC_PI_2)?, y);
    let turn = affine::signed_unit_angle(axis, x, b)?;
    Ok(turn.min(PI - turn))
}

/// How many times [`largest_that`] tries a size: the diameter it names is then within `1 / 4096` of
/// the one it starts from (past the first half, which halving finds).
const FIT_TRIES: usize = 12;

/// The largest size under `size` for which `works` holds, as far as [`FIT_TRIES`] tries find it:
/// halving from `size` until one works, then halving the gap between the largest that works and
/// the smallest that does not. `None` where none tried works.
fn largest_that(size: f64, mut works: impl FnMut(f64) -> Result<bool>) -> Result<Option<f64>> {
    let _span = solidcraft_profile::span("weld", "spot_largest_that");
    let (mut found, mut over) = (None, size);
    let mut x = size / 2.0;
    for _ in 0..FIT_TRIES {
        if works(x)? {
            found = Some(x);
        } else {
            over = x;
        }
        x = match found {
            Some(f) => f + (over - f) / 2.0,
            None => x / 2.0,
        };
    }
    Ok(found)
}

/// A length past which the line from any point of `b`, both ways, leaves it: its box's three
/// sides together, and `d` more.
pub fn reach(b: &Body, d: f64) -> Result<f64> {
    let bb = b.exact_bounds()?;
    Ok(cad_geom::space_points::sides(bb.min, bb.max) + d)
}

/// A length past which the line from any point among `bodies`, both ways, leaves every one of
/// them, however far apart they lie: the three sides of their joint box, and `d` more.
pub fn stack_reach(bodies: &[&Body], d: f64) -> Result<f64> {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for b in bodies {
        let bb = b.exact_bounds()?;
        for (k, (min, max)) in [(bb.min.x, bb.max.x), (bb.min.y, bb.max.y), (bb.min.z, bb.max.z)].into_iter().enumerate() {
            lo[k] = lo[k].min(min);
            hi[k] = hi[k].max(max);
        }
    }
    Ok((0..3).map(|k| (hi[k] - lo[k]).max(0.0)).sum::<f64>() + d)
}

/// The point `s` along `u` from `p` (a frame point, as the spot's placement's).
pub fn along(p: [f64; 3], u: [f64; 3], s: f64) -> [f64; 3] {
    [p[0] + s * u[0], p[1] + s * u[1], p[2] + s * u[2]]
}

/// Record face `face` of `b` as a sheet of its own, to cut footprints from: its offset by `0`
/// (the face itself, at a fitting tolerance the zone tolerance `tol`, kept in the call's range), a round one whole ([`whole_face`]).
pub fn face_sheet(b: &Body, face: usize, tol: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("weld", "spot_face_sheet");
    Ok(offset_surface(b, &whole_face(b, face), 0.0, tol.clamp(1e-6, 10.0))?)
}

/// How far `b` reaches along the line through `at` along unit `u`, `[low, high]`, and `margin`
/// more each way: its box's span, so every point of `b` lies within it and a column over it holds
/// all of `b` within its radius of the line. Columns as long as the sheets' boxes summed (some
/// 950 mm, 16 a spot) cost the kernel seconds a spot on a tilted line.
fn span(b: &Body, at: [f64; 3], u: [f64; 3], margin: f64) -> Result<[f64; 2]> {
    let bb = b.exact_bounds()?;
    let [low, high] = affine::span_along([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z], at, u)?;
    Ok([low - margin, high + margin])
}

/// The cylinder of radius `r` about the line through `at` along unit `u`, from `low` to `high`
/// along it.
fn column(at: [f64; 3], u: [f64; 3], r: f64, [low, high]: [f64; 2]) -> Result<Body> {
    Ok(cylinder(v3(along(at, u, low)), v3(u), r, high - low)?)
}

/// The stretch of `whole`, along the line through `at` along unit `u`, that holds of face `face` of
/// `b` (all of a face sheet's where `None`) only the wall by `at`, on that wall or near it: a whole
/// tube is one face, which the line meets again on the tube's far side. It ends level with a
/// cylinder's axis, on any other face half way to the next place the line meets it. All of `whole`
/// where the face is met once.
pub(crate) fn own_wall(b: &Body, face: Option<usize>, at: [f64; 3], u: [f64; 3], whole: [f64; 2]) -> [f64; 2] {
    let [low, high] = whole;
    // (the axis, not the next crossing: the line may leave through a hole in the far wall)
    if let Some(FaceSurface::Cylinder { origin, axis, .. }) = face_surface(b, face.unwrap_or(0)) {
        let (origin, axis): ([f64; 3], [f64; 3]) = (origin.into(), axis.vec().into());
        if affine::distance_along([0.0; 3], u, axis).abs() <= SQUARE {
            let level = affine::distance_along(at, u, along(origin, axis, affine::distance_along(origin, axis, at)));
            return if level > 0.0 { [low, level.min(high)] } else { [level.max(low), high] };
        }
    }
    let hits = b.face_hits_by_ray(along(at, u, low), u).unwrap_or_default();
    let skin = face.map(|f| whole_face(b, f));
    let levels: Vec<f64> = hits.iter().filter(|h| skin.as_ref().is_none_or(|skin| skin.contains(&h.face))).map(|h| low + h.distance).collect();
    let Some(own) = levels.iter().copied().min_by(|a, b| a.abs().total_cmp(&b.abs())) else {
        return whole;
    };
    // (the pieces of a round face are both met on the seam between them, a last digit apart)
    let seam = SEAM * profiles::zone_tolerance().unwrap_or(0.0);
    let before = levels.iter().copied().filter(|&l| l < own - seam).fold(f64::NEG_INFINITY, f64::max);
    let after = levels.iter().copied().filter(|&l| l > own + seam).fold(f64::INFINITY, f64::min);
    [if before.is_finite() { (before + own) / 2.0 } else { low }, if after.is_finite() { (own + after) / 2.0 } else { high }]
}

/// Whether `patch`, cut from a face by a column that runs over `ends` along the line through `at`
/// along unit `u`, reaches an end of it: the face goes on there, and the patch is not all of it.
pub(crate) fn cut_short(patch: &Body, at: [f64; 3], u: [f64; 3], ends: [f64; 2], tol: f64) -> bool {
    let edges = patch.edge_faces_and_points();
    edges.iter().flat_map(|(_, points)| points).any(|p| {
        let level = affine::distance_along(at, u, [p.x, p.y, p.z]);
        level <= ends[0] + tol || level >= ends[1] - tol
    })
}

/// The part of the face sheet `sheet` within `r` of the line through `at` along `u`, of the wall by
/// `at` alone ([`own_wall`]); `None` where there is none.
fn footprint(sheet: &Body, at: [f64; 3], u: [f64; 3], r: f64) -> Result<Option<Body>> {
    let _span = solidcraft_profile::span("weld", "spot_footprint");
    let ends = own_wall(sheet, None, at, u, span(sheet, at, u, r)?);
    Ok(boolean(sheet, &column(at, u, r, ends)?, BoolOp::Intersect)?)
}

/// Whether face `face` of `b` is single-valued within `r` of the line through `at`, a point on it,
/// along unit `u` by its surface alone, as [`single_valued`] proves it from the face's footprint: a
/// plane, or a cylinder or a ball that the line runs straight out from the axis or the middle of, its normals within an
/// eighth of a turn of the line (nearer the quarter turn the kernel's proof decides); a whole tube's far side
/// is not in the footprint. The caller checks the face's edges, as for [`single_valued`]. False where
/// the surface does not say.
pub(crate) fn told_by_surface(b: &Body, face: usize, at: [f64; 3], u: [f64; 3], r: f64, tol: f64) -> Result<bool> {
    let lean = |v: [f64; 3]| affine::distance_along([0.0; 3], u, v).abs();
    match face_surface(b, face) {
        Some(FaceSurface::Plane { normal, .. }) => Ok(lean(normal.vec().into()) >= FRAC_1_SQRT_2),
        Some(FaceSurface::Cylinder { origin, axis, radius }) => {
            let (origin, axis): ([f64; 3], [f64; 3]) = (origin.into(), axis.vec().into());
            // the axis' point level with `at`, which the line passes through
            let middle = along(origin, axis, affine::distance_along(origin, axis, at));
            let on_line = along(at, u, affine::distance_along(at, u, middle));
            Ok(r <= FRAC_1_SQRT_2 * radius && lean(axis) <= SQUARE && len(sub(middle, on_line)) <= tol)
        }
        Some(FaceSurface::Sphere { center, radius }) => {
            let center: [f64; 3] = center.into();
            let on_line = along(at, u, affine::distance_along(at, u, center));
            Ok(r <= FRAC_1_SQRT_2 * radius && len(sub(center, on_line)) <= tol)
        }
        _ => Ok(false),
    }
}

/// Whether the face sheet `sheet` is proved single-valued within `r` of the line through `at`
/// along `u` (module docs): one piece there, that does not run on to a tube's far side, every face of
/// it with its normals proved within a quarter turn of the line, all the same way. The caller has
/// checked that the face's edges lie at least `r` from the line.
fn single_valued(sheet: &Body, at: [f64; 3], u: [f64; 3], r: f64) -> Result<bool> {
    let _span = solidcraft_profile::span("weld", "spot_single_valued");
    let Some(patch) = footprint(sheet, at, u, r)? else {
        return Ok(false);
    };
    let ends = own_wall(sheet, None, at, u, span(sheet, at, u, r)?);
    if patch.lumps()?.len() != 1 || cut_short(&patch, at, u, ends, profiles::zone_tolerance()?) {
        return Ok(false);
    }
    let (mut toward, mut away) = (true, true);
    for f in 0..patch.face_count() {
        let Some([lo, hi]) = patch.face_normal_angle_interval(f, v3(u))? else {
            return Ok(false);
        };
        toward &= hi < FRAC_PI_2;
        away &= lo > FRAC_PI_2;
    }
    Ok(toward || away)
}

/// The bodies of a spot of `diameter` and `style` on `site`, the site of its `sheets`
/// ([`spot_site_curved`] or [`spot_site`]). Where every face the spot crosses is a plane square
/// to its line, they are [`spot_weld`]'s; otherwise each mark zone is cut from the outer face's
/// footprint thickened by the marks' thickness (a dished top: the solid between the face and the
/// flat look's sphere, placed where the line crosses the face), the pin from a cylinder about the
/// line cut by the two outer faces (each dished end cut by its sphere, placed the same way), and
/// the ball is [`spot_weld`]'s, at the spot.
///
/// # Errors
/// [`spot_weld`]'s. On curved sheets also [`SpotRefusal::OffsetFolds`] for marks the kernel does
/// not thicken (with the largest diameter that builds; where none does, the kernel's refusal),
/// [`SpotRefusal::DishUnderFace`] for dished marks the face curves up into, and
/// [`SpotRefusal::Invalid`] for a sheet of the site not in the list.
pub fn spot_weld_on(sheets: &[&Body], site: &SpotSite, diameter: f64, style: SpotStyle) -> Result<Vec<SpotPiece>> {
    if flat_stack(sheets, site)? {
        return spot_weld(&spot_at(site, diameter, style));
    }
    on_faces(sheets, site, &SpotFit::default(), diameter, style)
}

/// The bodies of a spot of `diameter` and `style` on `found`, the site of its `sheets` as found
/// ([`spot_site_as_found`] or [`spot_site_curved_as_found`]): [`spot_weld_fitted`]'s where every
/// face crossed is a plane, else [`spot_weld_on`]'s on the outer faces where they are, across the
/// gaps, a ball centred in the first gap.
///
/// # Errors
/// [`spot_weld_fitted`]'s and [`spot_weld_on`]'s.
pub fn spot_weld_found(sheets: &[&Body], found: &SpotFound, diameter: f64, style: SpotStyle) -> Result<Vec<SpotPiece>> {
    if all_planes(sheets, &found.site.sheets)? {
        return spot_weld_fitted(&spot_at(&found.site, diameter, style), &found.fit);
    }
    on_faces(sheets, &found.site, &found.fit, diameter, style)
}

/// The spot of `diameter` and `style` at `site`.
fn spot_at(site: &SpotSite, diameter: f64, style: SpotStyle) -> SpotWeld {
    SpotWeld { at: site.at, normal: site.normal, thicknesses: site.sheets.iter().map(|s| s.thickness).collect(), diameter, style }
}

/// Whether every face the stack `on` crosses is a plane, square to its line or not.
pub(crate) fn all_planes(sheets: &[&Body], on: &[SpotSheet]) -> Result<bool> {
    for s in on {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for face in [s.near, s.far] {
            if b.face_plane_normal(face)?.is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// [`spot_weld_on`]'s bodies cut from the faces, the sheets apart or pressed in as `fit` gives them.
fn on_faces(sheets: &[&Body], site: &SpotSite, fit: &SpotFit, diameter: f64, style: SpotStyle) -> Result<Vec<SpotPiece>> {
    let _span = solidcraft_profile::span("weld", "spot_spot_weld_on");
    let (layout, tol) = fitted_layout(&spot_at(site, diameter, style), fit)?;
    let build = || curved_pieces(sheets, site, diameter, &layout, tol);
    match rolled_frame(sheets, site)?.filter(|_| site.room >= layout.widest()) {
        Some((at, mut sizes)) => {
            sizes.extend(layout.numbers());
            weld_repeat::pieces("spot on rolled sheets", &sizes, &at, || match rolled_pieces(sheets, site, &layout, tol)? {
                Some(pieces) => Ok(pieces),
                None => build(),
            })
        }
        None => build(),
    }
}

/// The frame of a spot at `site` on rolled sheets, every face it crosses a cylinder about one axis:
/// x along that axis, z along the spot's line. On the same faces, with room round it for what its look
/// cuts from them, a spot comes out the same in this frame wherever it is; the numbers name the faces.
/// `None` on any other sheets.
fn rolled_frame(sheets: &[&Body], site: &SpotSite) -> Result<Option<(affine::Matrix, Vec<f64>)>> {
    let (mut faces, mut names) = (Vec::new(), Vec::new());
    for s in &site.sheets {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        // (a sheet by its address: the weld being built holds the parts where they are)
        names.push(std::ptr::from_ref(b) as usize as f64);
        for face in [s.near, s.far] {
            if !matches!(face_surface(b, face), Some(FaceSurface::Cylinder { .. })) {
                return Ok(None);
            }
            faces.push((b, face));
            names.push(face as f64);
        }
    }
    let Ok(CommonAxis::About { axis, .. }) = common_axis(&faces) else {
        return Ok(None);
    };
    let [n, x] = affine::orthonormal_axes(site.normal, axis)?;
    let y = affine::apply_point(&affine::rotation([0.0; 3], n, FRAC_PI_2)?, x);
    Ok(Some((weld_repeat::frame([x, y, n], site.at), names)))
}

/// [`curved_pieces`] on round sheets about one axis ([`rolled_frame`], with its room round the spot):
/// each piece is the part of a plain tube wall in a plain column. `None` where that does not hold: dished
/// marks, a spot that reaches past an eighth of a turn, the two outer faces on either side of the axis.
fn rolled_pieces(sheets: &[&Body], site: &SpotSite, layout: &Layout, tol: f64) -> Result<Option<Vec<SpotPiece>>> {
    let h = match layout.top {
        Some(Top::Dish { .. }) => return Ok(None),
        Some(Top::Flat(h)) => h,
        None => 0.0,
    };
    let (Some(lower), Some(upper)) = (site.sheets.first(), site.sheets.last()) else {
        return bad("fewer than two sheets");
    };
    let (Some(&b_low), Some(&b_up)) = (sheets.get(lower.sheet), sheets.get(upper.sheet)) else {
        return bad("a sheet of the site not in the list");
    };
    let (at, u) = (site.at, site.normal);
    let down = u.map(|v| -v);
    let (up_at, low_at) = (along(at, u, layout.t_u), along(at, u, -layout.t_l));
    let (Some(up), Some(low)) = (Round::at(b_up, upper.far, up_at, u, tol), Round::at(b_low, lower.near, low_at, u, tol)) else {
        return Ok(None);
    };
    let radii = [up.radius.min(low.radius), up.radius.max(low.radius)];
    let widest = layout.widest();
    if widest > FRAC_1_SQRT_2 * radii[0] || dot(up.way, low.way) < 0.0 {
        return Ok(None);
    }
    // past the spot both ways: along the axis, and along the line past where the faces curve away
    let ends = [-2.0 * widest, 2.0 * widest];
    let mut pieces = Vec::new();
    let inside = |body| SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through };
    if let Some(r) = layout.ball {
        let mut ball = profiles::ball(along(at, u, layout.ball_at), r, None)?;
        // held between the two outer faces where it reaches them; one that only touches them is whole
        if r > layout.t_u - layout.ball_at + tol || r > layout.t_l + layout.ball_at + tol {
            ball = boolean(&ball, &up.wall(radii, ends)?, BoolOp::Intersect)?
                .ok_or(SpotRefusal::Invalid("a spot ball that came out empty between the outer faces"))?;
        }
        pieces.push(inside(ball));
    }
    if let Some((r, [upper_end, lower_end])) = layout.pin {
        let column = turned(at, u, up.askew(), [0.0, r], [ends[0] - layout.t_l, ends[1] + layout.t_u], TAU)?;
        let pin = boolean(&column, &up.wall(radii, ends)?, BoolOp::Intersect)?
            .ok_or(SpotRefusal::Invalid("a spot pin that came out empty between the outer faces"))?;
        pieces.push(inside(dished_ends(pin, r, [(upper_end, up_at, u), (lower_end, low_at, down)])?));
    }
    if let Some(zones) = layout.zones {
        let _zones_span = solidcraft_profile::span("weld", "spot_zones_rolled");
        let radii = [0.0, zones[0], zones[1], zones[2]];
        for ((side, face, p, out), on) in [(SpotSide::Upper, &up, up_at, u), (SpotSide::Lower, &low, low_at, down)].into_iter().zip(layout.marks_on) {
            if !on {
                continue;
            }
            let skin = face.skin(out, h, ends)?;
            for (i, zone) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().enumerate() {
                let (inner, outer) = (radii[i], radii[i + 1]);
                // an edge zone held to the band's width (no room past it) is not drawn
                if outer <= inner {
                    continue;
                }
                let ring = turned(p, out, face.askew(), [inner, outer], ends, TAU)?;
                let body = boolean(&skin, &ring, BoolOp::Intersect)?.ok_or(SpotRefusal::Invalid("a spot mark zone that came out empty"))?;
                pieces.push(SpotPiece { body, zone, side });
            }
        }
    }
    Ok(Some(pieces))
}

/// `pin` of radius `r`, each of its `ends` (a depth, where the line crosses the face there, the way out)
/// dished in by the flat look's sphere through the end's rim and its middle, that depth in.
fn dished_ends(mut pin: Body, r: f64, ends: [(Option<f64>, [f64; 3], [f64; 3]); 2]) -> Result<Body> {
    for (c, p, out) in ends {
        let Some(c) = c else {
            continue;
        };
        let radius = (r * r + c * c) / (2.0 * c);
        let Some(cut) = boolean(&pin, &profiles::ball(along(p, out, radius - c), radius, None)?, BoolOp::Cut)? else {
            return bad("a spot pin that its dished ends took away");
        };
        pin = cut;
    }
    Ok(pin)
}

/// [`spot_weld_on`]'s bodies on sheets that are not all flat and square to the spot's line.
fn curved_pieces(sheets: &[&Body], site: &SpotSite, diameter: f64, layout: &Layout, tol: f64) -> Result<Vec<SpotPiece>> {
    let (Some(lower), Some(upper)) = (site.sheets.first(), site.sheets.last()) else {
        return bad("fewer than two sheets");
    };
    let (Some(&b_low), Some(&b_up)) = (sheets.get(lower.sheet), sheets.get(upper.sheet)) else {
        return bad("a sheet of the site not in the list");
    };
    let (at, u) = (site.at, site.normal);
    let down = u.map(|v| -v);
    // where the line crosses the two outer faces (the site's thicknesses are lengths along it)
    let (up_at, low_at) = (along(at, u, layout.t_u), along(at, u, -layout.t_l));
    let up_sheet = face_sheet(b_up, upper.far, tol)?;
    let low_sheet = face_sheet(b_low, lower.near, tol)?;

    let mut pieces = Vec::new();
    let inside = |body| SpotPiece { body, zone: SpotZone::Inside, side: SpotSide::Through };
    if let Some(r) = layout.ball {
        // held between the two outer faces, flush where it reaches them (guide SP16)
        let middle = along(at, u, layout.ball_at);
        let mut ball = vec![profiles::ball(middle, r, None)?];
        for (face_sheet, p) in [(&up_sheet, up_at), (&low_sheet, low_at)] {
            if let Some(cutter) = footprint(face_sheet, p, u, 1.05 * r)? {
                ball = split_by(ball, &cutter)?;
            }
        }
        let ball = piece_holding(ball, middle)?.ok_or(SpotRefusal::Invalid("a spot ball whose piece between the outer faces was not found"))?;
        pieces.push(inside(ball));
    }
    if let Some((r, [upper_end, lower_end])) = layout.pin {
        let pin = curved_pin(at, u, r, [(&up_sheet, up_at), (&low_sheet, low_at)])?;
        pieces.push(inside(dished_ends(pin, r, [(upper_end, up_at, u), (lower_end, low_at, down)])?));
    }
    if let (Some(zones), Some(top)) = (layout.zones, layout.top) {
        let _zones_span = solidcraft_profile::span("weld", "spot_zones_curved");
        let outers =
            [(SpotSide::Upper, upper.sheet, upper.far, &up_sheet, up_at, u), (SpotSide::Lower, lower.sheet, lower.near, &low_sheet, low_at, down)];
        for ((side, sheet, face, face_sheet, p, out), on) in outers.into_iter().zip(layout.marks_on) {
            if !on {
                continue;
            }
            let slab = match top {
                Top::Flat(h) => match mark_slab(face_sheet, p, out, zones[2] + h, h)? {
                    Ok(slab) => slab,
                    Err(e) => return Err(fold_fit(e, face_sheet, p, out, diameter, zones[2], h, sheet, face)?),
                },
                Top::Dish { rim, middle } => {
                    let dish = DishSphere::of(zones[2], rim, middle);
                    if !dish_clear(face_sheet, p, out, &dish, tol)? {
                        let fits = largest_that(diameter, |d| {
                            let k = d / diameter;
                            dish_clear(face_sheet, p, out, &dish.scaled(k), (0.5 * k * middle).max(tol))
                        })?;
                        return Err(SpotRefusal::DishUnderFace { sheet, face, diameter, fits });
                    }
                    dish_solid(face_sheet, p, out, &dish)?
                }
            };
            let slab_span = span(&slab, p, out, zones[2])?;
            let radii = [0.0, zones[0], zones[1], zones[2]];
            for (i, zone) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().enumerate() {
                let (inner, outer) = (radii[i], radii[i + 1]);
                // an edge zone held to the band's width (no room past it) is not drawn
                if outer <= inner {
                    continue;
                }
                let Some(mut body) = boolean(&slab, &column(p, out, outer, slab_span)?, BoolOp::Intersect)? else {
                    return bad("a spot mark zone that came out empty");
                };
                if inner > 0.0 {
                    let Some(cut) = boolean(&body, &column(p, out, inner, slab_span)?, BoolOp::Cut)? else {
                        return bad("a spot mark zone that came out empty");
                    };
                    body = cut;
                }
                pieces.push(SpotPiece { body, zone, side });
            }
        }
    }
    Ok(pieces)
}

/// Whether every face the spot of `site` crosses is a plane square to its line.
fn flat_stack(sheets: &[&Body], site: &SpotSite) -> Result<bool> {
    for s in &site.sheets {
        let Some(&b) = sheets.get(s.sheet) else {
            return bad("a sheet of the site not in the list");
        };
        for face in [s.near, s.far] {
            if b.face_plane_normal(face)?.is_none() || b.face_square_level(face, v3(site.normal), v3(site.at))?.is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The footprint of the face sheet `face_sheet` within `r` of the line through `p` along `out`,
/// thickened by `h` off the face (the side the face looks out to): `Err` inside for the kernel's
/// refusal of the thickening.
pub fn mark_slab(face_sheet: &Body, p: [f64; 3], out: [f64; 3], r: f64, h: f64) -> Result<std::result::Result<Body, KernelError>> {
    let _span = solidcraft_profile::span("weld", "spot_mark_slab");
    let Some(patch) = footprint(face_sheet, p, out, r)? else {
        return bad("a spot footprint that came out empty");
    };
    Ok(thicken(&patch, h, false))
}

/// [`SpotRefusal::OffsetFolds`] for marks whose thickening the kernel refused with `refusal`, at
/// a spot of `diameter` (edge radius `r_edge`, marks `h` thick, both in proportion to it): the
/// diameter whose marks are as thick as the kernel's largest wall, where it names one, else the
/// largest diameter a search finds the marks build at. Where none builds, the kernel's refusal.
pub fn fold_fit(
    refusal: KernelError,
    face_sheet: &Body,
    p: [f64; 3],
    out: [f64; 3],
    diameter: f64,
    r_edge: f64,
    h: f64,
    sheet: usize,
    face: usize,
) -> Result<SpotRefusal> {
    let fits = match &refusal {
        KernelError::WallFolds { largest: Some(w), .. } if positive(*w) && *w < h => Some(diameter * *w / h),
        _ => largest_that(diameter, |d| {
            let k = d / diameter;
            Ok(mark_slab(face_sheet, p, out, k * (r_edge + h), k * h)?.is_ok())
        })?,
    };
    Ok(match fits {
        Some(fits) => SpotRefusal::OffsetFolds { sheet, face, diameter, fits },
        None => SpotRefusal::Kernel(refusal),
    })
}

/// The sphere of a dished top in the frame of one outer face, the face's point at height 0 and its
/// outward direction up: its cap stands `middle` off on the axis and passes through the rim at
/// radius `ro`, the flat look's sphere ([`Dish`]).
#[derive(Debug, Clone, Copy)]
struct DishSphere {
    ro: f64,
    middle: f64,
    radius: f64,
}

impl DishSphere {
    /// The sphere of a dish `rim` high at radius `ro` and `middle` high on the axis.
    fn of(ro: f64, rim: f64, middle: f64) -> Self {
        let c = rim - middle;
        Self { ro, middle, radius: (ro * ro + c * c) / (2.0 * c) }
    }

    /// The same dish `k` times the size.
    fn scaled(self, k: f64) -> Self {
        Self { ro: k * self.ro, middle: k * self.middle, radius: k * self.radius }
    }

    /// The height of its centre.
    fn centre(self) -> f64 {
        self.middle + self.radius
    }
}

/// Whether the face sheet `face_sheet`, within the dish's rim radius of the line through `p`
/// along `out`, stays outside the dish's sphere (placed at `p`) by at least `gap`: the kernel's
/// closest point of the footprint to the sphere's centre is at least the radius and `gap` away.
fn dish_clear(face_sheet: &Body, p: [f64; 3], out: [f64; 3], dish: &DishSphere, gap: f64) -> Result<bool> {
    let _span = solidcraft_profile::span("weld", "spot_dish_clear");
    let Some(patch) = footprint(face_sheet, p, out, dish.ro)? else {
        return Ok(false);
    };
    let faces: Vec<usize> = (0..patch.face_count()).collect();
    let Some(c) = point_closest(v3(along(p, out, dish.centre())), &patch, Members::Faces(&faces))? else {
        return Ok(false);
    };
    Ok(c.distance >= dish.radius + gap)
}

/// The solid of dished marks on the face sheet `face_sheet` at `p`, standing out along `out`: the
/// part of a column about the line, a little wider than the dish, between the face and the height
/// of the sphere's centre (where the sphere is wider than the dish), less the sphere. The caller
/// cuts each zone from it by cylinders no wider than the dish, so the column's own wall is never
/// a zone's.
fn dish_solid(face_sheet: &Body, p: [f64; 3], out: [f64; 3], dish: &DishSphere) -> Result<Body> {
    let _span = solidcraft_profile::span("weld", "spot_dish_solid");
    let top = dish.centre();
    let Some(cutter) = footprint(face_sheet, p, out, 1.1 * dish.ro)? else {
        return bad("a spot footprint that came out empty");
    };
    // from past the cutter's far side
    let [low, _] = span(&cutter, p, out, dish.ro)?;
    let col = column(p, out, 1.05 * dish.ro, [low, top])?;
    let above = piece_holding(split_by(vec![col], &cutter)?, along(p, out, 0.5 * dish.middle))?
        .ok_or(SpotRefusal::Invalid("a dished spot mark whose piece above the face was not found"))?;
    let Some(solid) = boolean(&above, &profiles::ball(along(p, out, top), dish.radius, None)?, BoolOp::Cut)? else {
        return bad("a dished spot mark that came out empty");
    };
    Ok(solid)
}

/// Every piece of `pieces` split where the sheet `cutter` cuts it, the others as they are.
fn split_by(pieces: Vec<Body>, cutter: &Body) -> Result<Vec<Body>> {
    let mut next = Vec::new();
    for b in pieces {
        match split_body_by_sheet_where_it_cuts(&b, cutter, 0)? {
            Some(parts) => next.extend(parts),
            None => next.push(b),
        }
    }
    Ok(next)
}

/// The first of `pieces` that holds `at` inside it.
fn piece_holding(pieces: Vec<Body>, at: [f64; 3]) -> Result<Option<Body>> {
    for b in pieces {
        if b.classify_point(v3(at))? == PointClass::Inside {
            return Ok(Some(b));
        }
    }
    Ok(None)
}

/// A pin of radius `r` about the line through `at` along `u`: the cylinder about the line cut by
/// each outer face (given as a face sheet and where the line crosses it), the piece that holds
/// `at`.
fn curved_pin(at: [f64; 3], u: [f64; 3], r: f64, outers: [(&Body, [f64; 3]); 2]) -> Result<Body> {
    let _span = solidcraft_profile::span("weld", "spot_curved_pin");
    let mut cutters = Vec::new();
    // the column runs from `at` past both cutters
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for (face_sheet, p) in outers {
        // a footprint a little wider than the pin, so its rim stays clear of the pin's wall
        let Some(cutter) = footprint(face_sheet, p, u, 1.05 * r)? else {
            return bad("a spot footprint that came out empty");
        };
        let [l, h] = span(&cutter, at, u, r)?;
        (low, high) = (low.min(l), high.max(h));
        cutters.push(cutter);
    }
    let mut pieces = vec![column(at, u, r, [low, high])?];
    for cutter in &cutters {
        pieces = split_by(pieces, cutter)?;
    }
    piece_holding(pieces, at)?.ok_or(SpotRefusal::Invalid("a spot pin whose piece between the outer faces was not found"))
}

/// The outward unit normal of flat record face `face` of sheet `sheet`.
fn flat_normal(b: &Body, sheet: usize, face: usize) -> Result<[f64; 3]> {
    match b.face_plane_normal(face)? {
        Some(n) => Ok(n.value),
        None => Err(SpotRefusal::FaceNotFlat { sheet, face }),
    }
}

fn v3(p: [f64; 3]) -> solidcraft_kernel::api::record::Vec3 {
    p.into()
}

#[cfg(test)]
#[path = "weld_spot_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

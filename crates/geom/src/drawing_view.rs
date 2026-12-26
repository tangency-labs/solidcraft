//! Drawing views as data (W17a, #4816): which way a view looks, its scale, and the map from the
//! model's millimetres to the paper's. Nothing here draws or measures; the view commands (W07)
//! and the hidden-line and section producers feed it.
//!
//! - A view's **basis** is a [`Plane`]: paper x along `x`, paper y along `y`, and its normal
//!   `x × y` toward the viewer. [`NamedView`] gives the principal views and the four upper
//!   isometric corners exactly, never from a camera, which tilts a top view by its pitch clamp;
//!   [`basis_looking`] gives any other view from its direction and up.
//! - A **projected view** sits on one side of its parent ([`ProjectedSide`]) and looks from that
//!   side in third angle, from the side away from it in first ([`projected_basis`]); its frame
//!   lines up with the parent's ([`ViewFrame::aligned`]).
//! - A **[`Scale`]** is a ratio of two numbers from 0.000001 to 1000000, written `"1:2"` (paper :
//!   model), from 1:100000 to 1000:1. It may also be typed as one number (`"3"` is 3:1) or a
//!   fraction (`"1/4"` is 1:4), or as inches to the foot (`1/2" = 1'-0"` is 1:24). [`Scale::fit`]
//!   picks the largest of the preset scales ([`PRESETS`]: ISO 5455's, with a few steps between 2:1
//!   and 1:10) at which a view fits a space. A drawing may write its scales as inches to the foot
//!   ([`ScaleNotation`]) and fit its views at the [`ARCHITECTURAL`] scales.
//! - A **[`ViewFrame`]** places a view on paper: the point of the view's plane at `centre` lands at
//!   `position_mm`, everything scaled by the scale. Its [`ViewFrame::paper_map`] moves the view's
//!   curves ([`Seg2Geom::similar`]) onto paper; their accuracy follows by the kernel adapter's
//!   `hlr::accuracy_on_paper`.

use crate::prelude::*;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::cell::Projection;
use crate::paper::MAX_SIDE_MM;
use crate::section::{MAX_NUMBER, validate_plane};
use crate::{Aabb2, Similarity2};
use cad_values::{Plane, Seg2, Vec2, Vec3};

/// The smallest scale: one paper millimetre for 100 m of model.
pub const MIN_SCALE: f64 = 1e-5;
/// The largest scale: 1000 paper millimetres for one of model.
pub const MAX_SCALE: f64 = 1000.0;
/// The smallest and largest number either side of a scale may be: `"1:100000"` and `"1000:1"`
/// with room to spare, and never more than about 50 characters written out.
pub const MIN_PART: f64 = 1e-6;
pub const MAX_PART: f64 = 1e6;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("drawing view: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

pub(crate) fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

/// Two directions closer to parallel than this (the sine of their angle) give no view. Drawing
/// measurement (`solidcraft_doc::drawing::measure`) tests a line against the view's plane by it too.
pub const PARALLEL: f64 = 1e-9;

/// A view with a name: the six principal views and the isometric views from the four upper
/// corners. Each looks at the model from where its name says; `iso` reads as the front-right one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NamedView {
    Front,
    Back,
    Top,
    Bottom,
    Left,
    Right,
    #[serde(alias = "iso")]
    IsoFrontRight,
    IsoFrontLeft,
    IsoBackRight,
    IsoBackLeft,
}

impl NamedView {
    pub const ALL: [NamedView; 10] = [
        NamedView::Front,
        NamedView::Back,
        NamedView::Top,
        NamedView::Bottom,
        NamedView::Left,
        NamedView::Right,
        NamedView::IsoFrontRight,
        NamedView::IsoFrontLeft,
        NamedView::IsoBackRight,
        NamedView::IsoBackLeft,
    ];

    /// The view's basis, through the world origin. The principal views' axes are exact unit
    /// vectors, with no -0 to write out, each the front view folded about the edge it shares with
    /// it: the top and bottom views keep paper x along +X (the bottom's y is -Y), and the back and
    /// side views keep paper y along +Z. An isometric view looks from its corner, `(±1, ±1, 1)`,
    /// toward the origin, with paper x horizontal (along the view direction × Z) and paper y up.
    pub fn basis(self) -> Plane {
        let (x, y) = match self {
            NamedView::Front => (Vec3::X, Vec3::Z),
            NamedView::Back => (Vec3::new(-1.0, 0.0, 0.0), Vec3::Z),
            NamedView::Top => (Vec3::X, Vec3::Y),
            NamedView::Bottom => (Vec3::X, Vec3::new(0.0, -1.0, 0.0)),
            NamedView::Left => (Vec3::new(0.0, -1.0, 0.0), Vec3::Z),
            NamedView::Right => (Vec3::Y, Vec3::Z),
            NamedView::IsoFrontRight => iso(1.0, -1.0),
            NamedView::IsoFrontLeft => iso(-1.0, -1.0),
            NamedView::IsoBackRight => iso(1.0, 1.0),
            NamedView::IsoBackLeft => iso(-1.0, 1.0),
        };
        Plane { origin: Vec3::ZERO, x, y }
    }
}

/// The view through `origin` looking along `direction`, with `up` toward the top of the paper:
/// paper x = direction × up, paper y = x × direction, so the normal points back at the viewer as
/// the named views' do. `up` need not be square to the direction, only not along it.
pub fn basis_looking(direction: Vec3, up: Vec3, origin: Vec3) -> Result<Plane> {
    let d = direction.normalized().ok_or(Invalid("the view direction is zero or not finite"))?;
    let up = up.normalized().ok_or(Invalid("`up` is zero or not finite"))?;
    let across = d.cross(up);
    require(across.len() >= PARALLEL, "`up` lies along the view direction: give another up")?;
    require(
        origin.is_finite() && [origin.x, origin.y, origin.z].iter().all(|v| v.abs() <= MAX_NUMBER),
        "a view's origin is finite and within 1e12 mm of the world's",
    )?;
    // Square to the direction again: near the threshold the cross product's rounding is a large
    // share of its length, which would tilt the normal by up to 1e-8 rad.
    let across = across - d * across.dot(d);
    let x = across * (1.0 / across.len());
    let basis = Plane { origin, x, y: x.cross(d) };
    validate_plane(&basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    Ok(basis)
}

/// The side of its parent a projected view sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectedSide {
    Left,
    Right,
    Above,
    Below,
}

impl ProjectedSide {
    pub const ALL: [ProjectedSide; 4] = [ProjectedSide::Left, ProjectedSide::Right, ProjectedSide::Above, ProjectedSide::Below];

    /// `point`'s coordinate on this side's free axis, the one a view lined up with its parent keeps
    /// its own place along: x for a view to the left or right of its parent, y for one above or below.
    pub fn along(self, point: Vec2) -> f64 {
        match self {
            ProjectedSide::Left | ProjectedSide::Right => point.x,
            ProjectedSide::Above | ProjectedSide::Below => point.y,
        }
    }

    /// `point` with its coordinate on this side's free axis ([`ProjectedSide::along`]) set to `along`.
    pub fn on_free_axis(self, point: Vec2, along: f64) -> Vec2 {
        match self {
            ProjectedSide::Left | ProjectedSide::Right => Vec2::new(along, point.y),
            ProjectedSide::Above | ProjectedSide::Below => Vec2::new(point.x, along),
        }
    }
}

/// The basis of the view projected from `parent` onto `side` of it, in `projection` (ISO 5456-2):
/// in third angle a view shows the side of the model it sits on (one to the right looks from the
/// right), and in first angle the side away from it. It is the parent's basis turned a quarter
/// turn about one of its paper axes, through the parent's origin, with no rounding beyond the
/// parent's normal (a principal view's projections are exact), and it lines up with the parent: a
/// view to the left or right keeps the parent's paper y, one above or below its paper x.
pub fn projected_basis(parent: &Plane, side: ProjectedSide, projection: Projection) -> Result<Plane> {
    validate_plane(parent).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    // 1 when the view looks from the side it sits on, -1 when from the side away from it.
    let from = match projection {
        Projection::Third => 1.0,
        Projection::First => -1.0,
    };
    // The normal, toward the parent's viewer, becomes the paper axis the turn doesn't keep.
    let normal = parent.x.cross(parent.y);
    let (x, y) = match side {
        ProjectedSide::Right => (normal * -from, parent.y),
        ProjectedSide::Left => (normal * from, parent.y),
        ProjectedSide::Above => (parent.x, normal * -from),
        ProjectedSide::Below => (parent.x, normal * from),
    };
    Ok(Plane { origin: parent.origin, x: positive_zeros(x), y: positive_zeros(y) })
}

/// `v` with any -0 made 0 (turning by a sign makes a zero component -0), so a view's axes write
/// out as `[0.0, 1.0, 0.0]`, never `[-0.0, 1.0, -0.0]`.
fn positive_zeros(v: Vec3) -> Vec3 {
    let positive = |c: f64| if c == 0.0 { 0.0 } else { c };
    Vec3::new(positive(v.x), positive(v.y), positive(v.z))
}

/// Paper x and y for an isometric view from the upper corner `(cx, cy, 1)`: x is horizontal, the
/// view direction × Z, and y = x × direction, so the normal points back at the corner.
fn iso(cx: f64, cy: f64) -> (Vec3, Vec3) {
    let toward = Vec3::new(-cx, -cy, -1.0) * (1.0 / 3f64.sqrt());
    let x = Vec3::new(-cy, cx, 0.0) * (1.0 / 2f64.sqrt());
    (x, x.cross(toward))
}

/// A drawing scale, paper : model, as two positive numbers so `"1:3"` stays exactly what was
/// written. Read and written as that text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    paper: f64,
    model: f64,
}

/// The preset scales, largest first: ISO 5455's recommended enlargements, full size and reductions, with 1.5:1,
/// 1:3, 1:4, 1:6 and 1:8 added, where ISO 5455's steps halve or more and a view would jump past the size that fits.
pub const PRESETS: &[Scale] = &[
    Scale { paper: 50.0, model: 1.0 },
    Scale { paper: 20.0, model: 1.0 },
    Scale { paper: 10.0, model: 1.0 },
    Scale { paper: 5.0, model: 1.0 },
    Scale { paper: 2.0, model: 1.0 },
    Scale { paper: 1.5, model: 1.0 },
    Scale { paper: 1.0, model: 1.0 },
    Scale { paper: 1.0, model: 2.0 },
    Scale { paper: 1.0, model: 3.0 },
    Scale { paper: 1.0, model: 4.0 },
    Scale { paper: 1.0, model: 5.0 },
    Scale { paper: 1.0, model: 6.0 },
    Scale { paper: 1.0, model: 8.0 },
    Scale { paper: 1.0, model: 10.0 },
    Scale { paper: 1.0, model: 20.0 },
    Scale { paper: 1.0, model: 50.0 },
    Scale { paper: 1.0, model: 100.0 },
    Scale { paper: 1.0, model: 200.0 },
    Scale { paper: 1.0, model: 500.0 },
    Scale { paper: 1.0, model: 1000.0 },
    Scale { paper: 1.0, model: 2000.0 },
    Scale { paper: 1.0, model: 5000.0 },
    Scale { paper: 1.0, model: 10000.0 },
];

/// The architectural scales, largest first: so many inches on paper to a foot of the model, as
/// drawings in feet and inches are drawn, from 6" = 1'-0" (1:2) to 1/16" = 1'-0" (1:192).
pub const ARCHITECTURAL: &[Scale] = &[
    Scale { paper: 1.0, model: 2.0 },
    Scale { paper: 1.0, model: 4.0 },
    Scale { paper: 1.0, model: 8.0 },
    Scale { paper: 1.0, model: 12.0 },
    Scale { paper: 1.0, model: 16.0 },
    Scale { paper: 1.0, model: 24.0 },
    Scale { paper: 1.0, model: 32.0 },
    Scale { paper: 1.0, model: 48.0 },
    Scale { paper: 1.0, model: 64.0 },
    Scale { paper: 1.0, model: 96.0 },
    Scale { paper: 1.0, model: 128.0 },
    Scale { paper: 1.0, model: 192.0 },
];

/// How a drawing writes its scales in view labels and its title block's scale field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleNotation {
    /// Paper to model, `1:24` (ISO 5455).
    #[default]
    Ratio,
    /// Inches on paper to a foot of the model, `1/2" = 1'-0"`, for a reduction that is a whole
    /// number of 64ths of an inch to the foot; any other scale is written as a ratio.
    Architectural,
}

impl ScaleNotation {
    pub fn is_default(&self) -> bool {
        *self == ScaleNotation::default()
    }

    /// The scales a view given none is fitted at, largest first: [`PRESETS`], or with the
    /// architectural notation the presets from full size up and the [`ARCHITECTURAL`] reductions.
    pub fn presets(self) -> Vec<Scale> {
        match self {
            ScaleNotation::Ratio => PRESETS.to_vec(),
            ScaleNotation::Architectural => PRESETS.iter().copied().filter(|s| s.factor() >= 1.0).chain(ARCHITECTURAL.iter().copied()).collect(),
        }
    }
}

impl Scale {
    /// `paper : model`, each from [`MIN_PART`] to [`MAX_PART`] (so the text stays short), their
    /// ratio from [`MIN_SCALE`] to [`MAX_SCALE`].
    pub fn new(paper: f64, model: f64) -> Result<Scale> {
        let parts = [paper, model].into_iter().all(|v| (MIN_PART..=MAX_PART).contains(&v));
        let message = "a scale is two numbers from 0.000001 to 1000000, from 1:100000 to 1000:1";
        require(parts && (MIN_SCALE..=MAX_SCALE).contains(&(paper / model)), message)?;
        Ok(Scale { paper, model })
    }

    /// Paper millimetres per model millimetre.
    pub fn factor(self) -> f64 {
        self.paper / self.model
    }

    /// Twice this scale, a detail view's default: `X:1` and `1:X` as `2X:1` and `1:X/2` (1:1 is
    /// 2:1, 1:5 is 1:2.5, 1:2 is 1:1), and any other pair with its paper side doubled, in the
    /// smallest whole numbers when both sides are whole (2:3 is 4:3, 3:4 is 3:2), not rebuilt from
    /// the factor, which wrote 2:3's double as 1.3333333333333333:1 (#33774).
    ///
    /// # Errors
    /// The doubled scale past [`MAX_SCALE`] or a side past [`MAX_PART`], as [`Scale::new`].
    pub fn doubled(self) -> Result<Scale> {
        let (paper, model) = (self.paper * 2.0, self.model);
        let factor = paper / model;
        let by_factor = || Scale::new(factor.max(1.0), (1.0 / factor).max(1.0));
        if self.paper == 1.0 || self.model == 1.0 {
            return by_factor();
        }
        let whole = |v: f64| v.fract() == 0.0 && v <= 1e15;
        let mut divisor = 1.0;
        if whole(paper) && whole(model) {
            let (mut a, mut b) = (paper, model);
            while b != 0.0 {
                (a, b) = (b, a % b);
            }
            divisor = a;
        }
        // A pair whose doubled side is past MAX_PART (600000:600001 is 1200000:600001) is
        // written from the factor, as before.
        Scale::new(paper / divisor, model / divisor).or_else(|_| by_factor())
    }

    /// The largest preset at which a view `size_mm` wide and high (in model millimetres) fits
    /// within `room_mm` on paper, if any does. Compared as `size * paper <= room * model`, so an
    /// exact fit at 1:5 isn't lost to 0.2's rounding. A size of 0 sets no limit that way (a view of
    /// a line along the other), so a view of a point fits at the largest preset; a size or room
    /// that is negative or not finite fits none.
    pub fn fit(size_mm: Vec2, room_mm: Vec2) -> Option<Scale> {
        Scale::fit_among(size_mm, room_mm, PRESETS)
    }

    /// The largest of `presets` (largest first) at which a view `size_mm` fits `room_mm`, as
    /// [`Scale::fit`] picks among [`PRESETS`].
    pub fn fit_among(size_mm: Vec2, room_mm: Vec2, presets: &[Scale]) -> Option<Scale> {
        if ![size_mm, room_mm].into_iter().all(|v| v.is_finite() && v.x >= 0.0 && v.y >= 0.0) {
            return None;
        }
        presets.iter().copied().find(|s| size_mm.x * s.paper <= room_mm.x * s.model && size_mm.y * s.paper <= room_mm.y * s.model)
    }

    /// The scale written in `notation`: `1:24`, or `1/2" = 1'-0"` ([`ScaleNotation::Architectural`]).
    pub fn written(self, notation: ScaleNotation) -> String {
        match notation {
            ScaleNotation::Ratio => self.to_string(),
            ScaleNotation::Architectural => self.architectural().unwrap_or_else(|| self.to_string()),
        }
    }

    /// The scale as inches on paper to a foot of the model (`1/2" = 1'-0"`, `1-1/2" = 1'-0"`,
    /// `6" = 1'-0"`), when it is a reduction of a whole number of 64ths of an inch to the foot.
    pub fn architectural(self) -> Option<String> {
        let per_foot = 12.0 * self.paper / self.model;
        let sixty_fourths = (per_foot * 64.0).round();
        let exact = (sixty_fourths - per_foot * 64.0).abs() <= 1e-6;
        if !(per_foot < 12.0 && sixty_fourths >= 1.0 && exact) {
            return None;
        }
        let count = sixty_fourths as u64;
        let (whole, rest) = (count / 64, count % 64);
        let common = greatest_common_divisor(rest, 64).max(1);
        let fraction = format!("{}/{}", rest / common, 64 / common);
        let inches = match (whole, rest) {
            (whole, 0) => whole.to_string(),
            (0, _) => fraction,
            (whole, _) => format!("{whole}-{fraction}"),
        };
        Some(format!("{inches}\" = 1'-0\""))
    }
}

impl fmt::Display for Scale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.paper, self.model)
    }
}

/// Plain decimal numbers only (`2`, `2.5`): digits, then at most one point with digits after it;
/// no sign, exponent or space.
fn decimal(text: &str) -> Option<f64> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let plain = match text.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(text),
    };
    plain.then(|| text.parse().ok()).flatten()
}

/// A plain decimal number ([`decimal`]) as an exact fraction over a power of ten (`2.5` is 25/10),
/// or `None` when it isn't one or has more digits than a `u64` holds.
fn decimal_fraction(text: &str) -> Option<(u64, u64)> {
    decimal(text)?;
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| s.bytes().try_fold(0u64, |n, b| n.checked_mul(10)?.checked_add(u64::from(b - b'0')));
    let below = 10u64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
    Some((digits(whole)?.checked_mul(below)?.checked_add(digits(fraction)?)?, below))
}

fn greatest_common_divisor(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { greatest_common_divisor(b, a % b) }
}

/// A whole number of plain ASCII digits.
fn whole(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

/// An amount as an exact fraction (numerator, denominator): a plain decimal (`0.75`), a fraction
/// (`3/4`) or a whole number and a fraction joined by a dash or a space (`1-1/2`, `1 1/2`).
fn amount(text: &str) -> Option<(u64, u64)> {
    let text = text.trim();
    let Some((over, under)) = text.split_once('/') else { return decimal_fraction(text) };
    let (units, over) = match over.trim().rsplit_once(['-', ' ']) {
        Some((units, over)) => (whole(units.trim())?, over),
        None => (0, over),
    };
    let (over, under) = (whole(over.trim())?, whole(under.trim())?);
    (under > 0).then_some(())?;
    Some((units.checked_mul(under)?.checked_add(over)?, under))
}

/// A length in inches as an exact fraction: feet and inches (`1'-0"`, `1' 6"`, `1'`), inches
/// (`12"`, `1-1/2"`), or, where `bare_inches`, a number with no mark read as inches (`1/2`).
fn inches(text: &str, bare_inches: bool) -> Option<(u64, u64)> {
    let text = text.trim();
    let (feet, rest) = match text.split_once('\'') {
        Some((feet, rest)) => (Some(amount(feet)?), rest.trim().trim_start_matches('-').trim()),
        None => (None, text),
    };
    let inches = match rest.strip_suffix('"') {
        Some(rest) => Some(amount(rest)?),
        None if rest.is_empty() => None,
        None if bare_inches && feet.is_none() => Some(amount(rest)?),
        None => return None,
    };
    let add = |(a, b): (u64, u64), (c, d): (u64, u64)| Some((a.checked_mul(d)?.checked_add(c.checked_mul(b)?)?, b.checked_mul(d)?));
    match (feet, inches) {
        (Some((a, b)), Some(i)) => add((a.checked_mul(12)?, b), i),
        (Some((a, b)), None) => Some((a.checked_mul(12)?, b)),
        (None, i) => i,
    }
}

/// A scale written as a length on paper for one of the model (`1/2" = 1'-0"`, `3" = 1'`,
/// `1" = 10'`), as paper : model in the smallest whole numbers.
fn architectural(text: &str) -> Option<Result<Scale>> {
    let (paper, model) = text.split_once('=')?;
    let (paper, model) = (inches(paper, true)?, inches(model, false)?);
    let over = paper.0.checked_mul(model.1)?;
    let under = paper.1.checked_mul(model.0)?;
    let common = greatest_common_divisor(over, under).max(1);
    // Whole numbers below 2^53 are exact as f64; anything larger is past MAX_PART and refused.
    Some(Scale::new((over / common) as f64, (under / common) as f64))
}

impl FromStr for Scale {
    type Err = Invalid;

    /// `paper:model` (`1:2`), a fraction read as paper/model (`1/4` is 1:4), or one number, paper
    /// millimetres per model millimetre, read as the smallest whole numbers (`3` is 3:1, `0.1` is
    /// 1:10, `2.5` is 5:2), or a length on paper for one of the model (`1/2" = 1'-0"` is 1:24).
    /// Spaces round the numbers are ignored.
    fn from_str(text: &str) -> Result<Scale> {
        let form = Invalid(
            "a scale is written paper:model, such as 1:2, as one number (3 is 3:1, 0.1 is 1:10), as a fraction (1/4) or as inches to the foot (1/2\" = 1'-0\")",
        );
        let text = text.trim();
        if text.contains('=') {
            return architectural(text).ok_or(form)?;
        }
        if let Some((paper, model)) = text.split_once(':').or_else(|| text.split_once('/')) {
            let (paper, model) = decimal(paper.trim()).zip(decimal(model.trim())).ok_or(form)?;
            return Scale::new(paper, model);
        }
        let (over, under) = decimal_fraction(text).ok_or(form)?;
        // Whole numbers below 2^53 are exact as f64; anything larger is past MAX_PART and refused.
        let common = greatest_common_divisor(over, under).max(1);
        Scale::new((over / common) as f64, (under / common) as f64)
    }
}

impl Serialize for Scale {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Scale {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Scale, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

/// Whether `v` can place a view on paper: finite and at most [`MAX_SIDE_MM`] from the sheet's
/// origin either way.
pub fn is_paper_coordinate(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_SIDE_MM
}

/// A view placed on paper: its basis, its scale, and where it sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrame {
    basis: Plane,
    scale: Scale,
    map: Similarity2,
}

impl ViewFrame {
    /// The view through `basis` at `scale`, with the point `centre` of the view's plane (in its
    /// own coordinates, [`Plane::to_local`]) at `position_mm` on paper.
    pub fn new(basis: Plane, scale: Scale, centre: Vec2, position_mm: Vec2) -> Result<ViewFrame> {
        validate_plane(&basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
        require(centre.is_finite() && centre.x.abs() <= MAX_NUMBER && centre.y.abs() <= MAX_NUMBER, "a view's centre is finite")?;
        let on_paper = is_paper_coordinate(position_mm.x) && is_paper_coordinate(position_mm.y);
        require(on_paper, "a view's position is finite and at most 5000 mm from the sheet's origin")?;
        let factor = scale.factor();
        let map = Similarity2::new(factor, 0.0, position_mm - centre * factor).ok_or(Invalid("a view's position is finite"))?;
        Ok(ViewFrame { basis, scale, map })
    }

    /// The view projected from this one onto `side` of it in `projection`, at this view's scale and
    /// lined up with it: the point `centre` of its plane lands at `position_mm` along the free axis
    /// (paper x for a view to the left or right, y above or below), and on this view's line along
    /// the other, so each point of the model sits as high in both views (or as far across).
    pub fn aligned(&self, side: ProjectedSide, projection: Projection, centre: Vec2, position_mm: Vec2) -> Result<ViewFrame> {
        let basis = projected_basis(&self.basis, side, projection)?;
        // The kept axis's coordinate of `centre` is the same in this view's plane, and this view's
        // map turns nothing, so across the free axis `centre` lands where this view puts it.
        let position = side.on_free_axis(self.map.apply(centre), side.along(position_mm));
        ViewFrame::new(basis, self.scale, centre, position)
    }

    pub fn basis(&self) -> Plane {
        self.basis
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// The map from the view's plane coordinates to paper millimetres, for its curves. Plane
    /// coordinates are the plane's own ([`Plane::to_local`]: from the basis's origin along its x
    /// and y), as section curves are. Points measured along x and y from the world origin (as the
    /// hidden-line output is planned to be) first lose the origin's own `(origin · x, origin · y)`;
    /// a named view's origin is the world origin, so for it the two are the same.
    pub fn paper_map(&self) -> Similarity2 {
        self.map
    }

    /// Where a model point appears on paper.
    pub fn to_paper(&self, p: Vec3) -> Vec2 {
        self.map.apply(self.basis.to_local(p))
    }

    /// A box of the view's plane (in plane coordinates, as [`Self::paper_map`]'s) on paper: the box
    /// around its four corners, mapped. A box that is inside out, or not finite on paper, has none.
    pub fn boundary(&self, model: &Aabb2) -> Result<Aabb2> {
        let corners = [model.min, Vec2::new(model.max.x, model.min.y), model.max, Vec2::new(model.min.x, model.max.y)].map(|c| self.map.apply(c));
        require(!model.is_empty() && corners.iter().all(|c| c.is_finite()), "a view's box is not inside out and is finite on paper")?;
        Ok(corners.into_iter().collect())
    }

    /// A curve of the view's plane (in plane coordinates, as [`Self::paper_map`]'s), on paper.
    pub fn seg_to_paper(&self, seg: &Seg2) -> Seg2 {
        seg.similar(&self.map)
    }
}

#[cfg(test)]
#[path = "drawing_view_tests.rs"]
mod tests;

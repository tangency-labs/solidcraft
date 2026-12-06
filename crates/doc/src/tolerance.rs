//! Semantic dimension annotations and text formatting, independent of layout, UI language and saved data.

use serde::{Deserialize, Serialize};

use crate::display_units::{MAX_DECIMALS, NumberFormat, Shown, format_number, format_value, grouped_digits};
use crate::{DocError, Result, expr};

/// The largest deviation a tolerance or a general tolerance may give, in internal units.
const MAX_DEVIATION: f64 = 1e6;
/// The most rows a general tolerance has, and the largest end a range may have (mm).
const MAX_ROWS: usize = 64;
const MAX_SIZE_MM: f64 = 1e12;

/// Deviations are offsets from the unrounded nominal, in internal units (mm or rad).
#[derive(Clone, Debug, PartialEq)]
pub enum Tolerance {
    None,
    Symmetric {
        deviation: f64,
    },
    Deviations {
        upper: f64,
        lower: f64,
    },
    /// A fit code only; no ISO 286 deviation table is supplied.
    Fit {
        class: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TolerancePresentation {
    Deviations,
    Limits,
}

/// A dimension's role and its frame. Auxiliary and exact roles refuse tolerances.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// A regular, unframed dimension.
    Normal,
    /// An auxiliary dimension, shown in parentheses.
    Auxiliary,
    /// An exact dimension, shown in a box.
    Exact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indicator {
    Diameter,
    Radius,
    Square,
    SphericalDiameter,
    SphericalRadius,
}

/// A drafting profile keeps it, so it is saved with the profile (W09d).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    Times,
    X,
}

/// Text runs for a future paper layout; the symmetric run already includes its ± sign.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToleranceText {
    None,
    Symmetric(String),
    /// Signed deviations beside the nominal; zero is unsigned and has no decimals.
    Stacked {
        upper: String,
        lower: String,
    },
    /// Absolute bounds that replace the nominal in the displayed dimension.
    Limits {
        upper: String,
        lower: String,
    },
    Code(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    None,
    Box,
    Parentheses,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimensionWarning {
    /// Rounding moved the nominal, leaving the unrounded value outside the bounds
    /// centred on the rounded nominal. An unchanged nominal never raises this warning.
    RoundingOutsideTolerance,
}

impl Tolerance {
    pub(crate) fn validate(&self) -> Result<()> {
        let deviation = |v: f64, name: &str| {
            if !v.is_finite() {
                Err(DocError::Invalid(format!("{name} deviation must be finite")))
            } else if v.abs() > MAX_DEVIATION {
                Err(DocError::Invalid(format!("{name} deviation magnitude must be at most 1e6")))
            } else {
                Ok(())
            }
        };
        match self {
            Self::None => Ok(()),
            Self::Symmetric { deviation: d } => {
                deviation(*d, "symmetric")?;
                if *d <= 0.0 {
                    return Err(DocError::Invalid("symmetric deviation must be greater than zero".into()));
                }
                Ok(())
            }
            Self::Deviations { upper, lower } => {
                deviation(*upper, "upper")?;
                deviation(*lower, "lower")?;
                if upper <= lower {
                    return Err(DocError::Invalid("upper deviation must be greater than lower deviation".into()));
                }
                Ok(())
            }
            Self::Fit { class } if valid_fit(class) => Ok(()),
            Self::Fit { .. } => {
                Err(DocError::Invalid("fit class must have a permitted all-upper-case or all-lower-case letter code and grade 01, 0 or 1–18".into()))
            }
        }
    }

    pub(crate) fn deviations(&self) -> Option<(f64, f64)> {
        match *self {
            Self::Symmetric { deviation } => Some((deviation, -deviation)),
            Self::Deviations { upper, lower } => Some((upper, lower)),
            Self::None | Self::Fit { .. } => None,
        }
    }
}

pub fn valid_fit(class: &str) -> bool {
    // The longest accepted code is two ASCII letters and a two-digit grade.
    // Refuse hostile strings before allocating or scanning their contents.
    if class.len() > 4 {
        return false;
    }
    let code = class.trim_end_matches(|c: char| c.is_ascii_digit());
    let grade = class.get(code.len()..).unwrap_or_default();
    let upper = code.to_ascii_uppercase();
    let uniform_case = code == upper || code == code.to_ascii_lowercase();
    uniform_case
        && matches!(
            upper.as_str(),
            "A" | "B"
                | "C"
                | "CD"
                | "D"
                | "E"
                | "EF"
                | "F"
                | "FG"
                | "G"
                | "H"
                | "J"
                | "JS"
                | "K"
                | "M"
                | "N"
                | "P"
                | "R"
                | "S"
                | "T"
                | "U"
                | "V"
                | "X"
                | "Y"
                | "Z"
                | "ZA"
                | "ZB"
                | "ZC"
        )
        && matches!(
            grade,
            "01" | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12" | "13" | "14" | "15" | "16" | "17" | "18"
        )
}

/// The unrounded measurement and semantic annotations of one dimension.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionValue {
    pub nominal: f64,
    pub kind: expr::Kind,
    pub tolerance: Tolerance,
    pub presentation: TolerancePresentation,
    pub role: Role,
    pub indicator: Option<Indicator>,
    pub count: u32,
    pub not_to_scale: bool,
}

/// Drawing-owned presentation; independent of the user's UI locale.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionStyle {
    pub unit: String,
    pub number: NumberFormat,
    /// Decimal places of the displayed unit; for degree/minute angles, places of a minute.
    pub decimals: u8,
    /// Maximum precision of both stacked values, in the displayed unit (minutes for
    /// degree/minute angles). Trailing-zero suppression removes only shared zeros,
    /// so their decimal places match (except an unsigned zero deviation).
    pub tolerance_decimals: u8,
    pub repeat: Repeat,
}

/// Typed runs and layout metadata, with a single-line form for headless consumers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DimensionText {
    pub count: Option<String>,
    pub indicator: Option<String>,
    /// Retained for inspection; limits replace this run in both plain text and layout.
    pub nominal: String,
    pub tolerance: ToleranceText,
    pub frame: Frame,
    pub underline: bool,
    pub warnings: Vec<DimensionWarning>,
}

impl DimensionText {
    /// Limits replace the nominal; boxes and underlines remain layout metadata.
    pub fn plain(&self) -> String {
        let mut text = String::new();
        if self.frame == Frame::Parentheses {
            text.push('(');
        }
        if let Some(count) = &self.count {
            text.push_str(count);
        }
        if let Some(indicator) = &self.indicator {
            text.push_str(indicator);
        }
        if !matches!(&self.tolerance, ToleranceText::Limits { .. }) {
            text.push_str(&self.nominal);
        }
        match &self.tolerance {
            ToleranceText::None => {}
            ToleranceText::Symmetric(t) | ToleranceText::Code(t) => {
                text.push(' ');
                text.push_str(t);
            }
            ToleranceText::Stacked { upper, lower } => {
                text.push(' ');
                text.push_str(upper);
                text.push('/');
                text.push_str(lower);
            }
            ToleranceText::Limits { upper, lower } => {
                text.push_str(upper);
                text.push('/');
                if let Some(indicator) = &self.indicator {
                    text.push_str(indicator);
                }
                text.push_str(lower);
            }
        }
        if self.frame == Frame::Parentheses {
            text.push(')');
        }
        text
    }
}

/// Format a dimension without changing its value or dropping incompatible annotations.
///
/// # Errors
///
/// Returns [`DocError::Invalid`] for non-finite or out-of-range display values, a precision
/// over eight places, a count outside 1 to 10,000, an incompatible role and tolerance,
/// an invalid tolerance or fit code, or an unknown or wrong-kind unit. When limits are
/// displayed, they are computed from the unrounded nominal and deviations and must also
/// fit the number formatter's display range.
pub fn format_dimension(value: &DimensionValue, style: &DimensionStyle) -> Result<DimensionText> {
    if !value.nominal.is_finite() {
        return Err(DocError::Invalid("dimension nominal must be finite".into()));
    }
    if style.decimals > MAX_DECIMALS {
        return Err(DocError::Invalid(format!("dimension decimals must be at most {MAX_DECIMALS}")));
    }
    if style.tolerance_decimals > MAX_DECIMALS {
        return Err(DocError::Invalid(format!("dimension tolerance_decimals must be at most {MAX_DECIMALS}")));
    }
    if !(1..=10_000).contains(&value.count) {
        return Err(DocError::Invalid("dimension count must be between 1 and 10000".into()));
    }
    if value.role != Role::Normal && !matches!(&value.tolerance, Tolerance::None) {
        return Err(DocError::Invalid("auxiliary and exact dimension roles cannot have a tolerance".into()));
    }
    value.tolerance.validate()?;
    let shown = format_value(value.nominal, value.kind, &style.unit, style.decimals, &style.number)?;
    let tolerance = match &value.tolerance {
        Tolerance::None => ToleranceText::None,
        Tolerance::Fit { class } => ToleranceText::Code(class.clone()),
        t if value.presentation == TolerancePresentation::Limits => {
            let (upper, lower) = t.deviations().ok_or_else(|| DocError::Invalid("limits require numeric deviations".into()))?;
            let (upper, lower) = dimension_pair(value.nominal + upper, value.nominal + lower, value.kind, style)?;
            ToleranceText::Limits { upper: upper.text, lower: lower.text }
        }
        Tolerance::Symmetric { deviation } => {
            let d = dimension_deviation(*deviation, value.kind, style)?;
            ToleranceText::Symmetric(format!("±{}", d.text))
        }
        Tolerance::Deviations { upper, lower } => {
            let (upper, lower) = dimension_pair(*upper, *lower, value.kind, style)?;
            ToleranceText::Stacked { upper: signed_deviation(upper), lower: signed_deviation(lower) }
        }
    };
    let mut warnings = Vec::new();
    if let Some((upper, lower)) = value.tolerance.deviations() {
        // Shown.value is in display units. Centre the interval on the shown nominal,
        // in internal units. Compare endpoints directly: subtracting the nominal can
        // manufacture an outside offset at an inclusive decimal boundary (1.1 - 1).
        let (_, scale) = expr::unit_info(&style.unit).ok_or_else(|| DocError::Invalid("unknown number display unit".into()))?;
        let centre = shown.value * scale;
        // A non-identity unit conversion can put an unchanged decimal nominal
        // a few floating-point steps from its original value. Account for both
        // conversions here, never an absolute margin or slack at the tolerance bounds.
        let conversion_roundoff = if scale == 1.0 { 0.0 } else { 2.0 * f64::EPSILON * centre.abs().max(value.nominal.abs()) };
        let moved = (centre - value.nominal).abs() > conversion_roundoff;
        if moved && !(centre + lower..=centre + upper).contains(&value.nominal) {
            warnings.push(DimensionWarning::RoundingOutsideTolerance);
        }
    }
    let count = if value.count > 1 {
        let repeat = match style.repeat {
            Repeat::Times => '×',
            Repeat::X => 'X',
        };
        Some(format!("{}{repeat} ", format_number(f64::from(value.count), 0, &style.number)?.text))
    } else {
        None
    };
    Ok(DimensionText {
        count,
        indicator: value.indicator.map(|i| {
            match i {
                Indicator::Diameter => "Ø",
                Indicator::Radius => "R",
                Indicator::Square => "□",
                Indicator::SphericalDiameter => "SØ",
                Indicator::SphericalRadius => "SR",
            }
            .into()
        }),
        nominal: shown.text,
        tolerance,
        frame: match value.role {
            Role::Normal => Frame::None,
            Role::Auxiliary => Frame::Parentheses,
            Role::Exact => Frame::Box,
        },
        underline: value.not_to_scale,
        warnings,
    })
}

fn dimension_deviation(deviation: f64, kind: expr::Kind, style: &DimensionStyle) -> Result<Shown> {
    let mut shown = format_value(deviation, kind, &style.unit, style.tolerance_decimals, &style.number)?;
    if shown.value == 0.0 {
        shown.text = "0".into();
    }
    Ok(shown)
}

/// Format upper and lower limit values with shared decimal precision in `style`'s units.
pub(crate) fn format_limits_pair(upper: f64, lower: f64, kind: expr::Kind, style: &DimensionStyle) -> Result<(String, String)> {
    let (upper, lower) = dimension_pair(upper, lower, kind, style)?;
    Ok((upper.text, lower.text))
}

/// Pad already-rounded fractions to their shared precision without rounding again.
fn dimension_pair(upper: f64, lower: f64, kind: expr::Kind, style: &DimensionStyle) -> Result<(Shown, Shown)> {
    let mut upper = format_value(upper, kind, &style.unit, style.tolerance_decimals, &style.number)?;
    let mut lower = format_value(lower, kind, &style.unit, style.tolerance_decimals, &style.number)?;
    let marker = style.number.marker.char();
    let places = |text: &str| text.split_once(marker).map_or(0, |(_, fraction)| fraction.chars().filter(char::is_ascii_digit).count());
    let precision = places(&upper.text).max(places(&lower.text));
    for shown in [&mut upper, &mut lower] {
        if places(&shown.text) == precision {
            continue;
        }
        let (integer, fraction) = shown.text.split_once(marker).unwrap_or((&shown.text, ""));
        let mut digits: String = fraction.chars().filter(char::is_ascii_digit).collect();
        // W09b has already bounded precision to at most eight decimal places.
        digits.extend(std::iter::repeat_n('0', precision - digits.len()));
        let mut text = if integer == "0" && !style.number.leading_zero { String::new() } else { integer.to_owned() };
        text.push(marker);
        grouped_digits(&mut text, &digits, false, style.number.groups);
        shown.text = text;
    }
    Ok((upper, lower))
}

fn signed_deviation(shown: Shown) -> String {
    if shown.value == 0.0 {
        "0".into()
    } else if shown.value > 0.0 {
        format!("+{}", shown.text)
    } else {
        shown.text
    }
}

/// A drawing's general tolerance (#4896): the ± a dimension with no tolerance of its own takes,
/// stated once on the drawing. Deviations are in internal units (mm, rad), as [`Tolerance`]'s
/// are; `unit` is the length unit the block is stated in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GeneralTolerance {
    #[default]
    None,
    /// By the decimals a length is shown with (`25` ±0.5, `25.0` ±0.1), for lengths shown in
    /// `unit`; angles take `angle`.
    ByDecimals { unit: String, linear: Vec<DecimalsRow>, angle: Option<f64> },
    /// By the size a length is shown with, rows going up, their ends in `unit`; angles take `angle`.
    ByRange { unit: String, ranges: Vec<RangeRow>, angle: Option<f64> },
}

/// A length shown with `decimals` takes ±`deviation`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecimalsRow {
    pub decimals: u8,
    pub deviation: f64,
}

/// A length shown over the row before's end (from 0 for the first row) and up to `up_to`, in the
/// block's `unit`, takes ±`deviation` (mm). Only the last row may have no end, for every size
/// above the one before.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeRow {
    pub up_to: Option<f64>,
    pub deviation: f64,
}

impl GeneralTolerance {
    /// Whether there is no block: a profile with none saves without one.
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    /// What a block may hold, in a profile that writes numbers in `number`.
    pub(crate) fn validate(&self, number: &NumberFormat) -> Result<()> {
        let (unit, rows, angle) = match self {
            Self::None => return Ok(()),
            Self::ByDecimals { unit, linear, angle } => (unit, linear.len(), angle),
            Self::ByRange { unit, ranges, angle } => (unit, ranges.len(), angle),
        };
        self.readable(number)?;
        if !matches!(expr::unit_info(unit), Some((expr::Kind::Length, _))) {
            return Err(invalid("a general tolerance's unit is a length unit"));
        }
        if !(1..=MAX_ROWS).contains(&rows) {
            return Err(invalid("a general tolerance has 1 to 64 rows"));
        }
        if angle.is_some_and(|a| a.is_nan() || a <= 0.0 || a > std::f64::consts::PI) {
            return Err(invalid("a general tolerance's angle is more than 0 and at most π"));
        }
        let deviation = |d: f64| {
            if d > 0.0 && d <= MAX_DEVIATION { Ok(()) } else { Err(invalid("a general tolerance's deviations are more than 0 and at most 1e6")) }
        };
        match self {
            Self::None => {}
            Self::ByDecimals { linear, .. } => {
                for (i, row) in linear.iter().enumerate() {
                    deviation(row.deviation)?;
                    if row.decimals > MAX_DECIMALS || linear.iter().take(i).any(|before| before.decimals == row.decimals) {
                        return Err(invalid(&format!("a general tolerance's decimals are 0 to {MAX_DECIMALS}, each once")));
                    }
                }
            }
            Self::ByRange { ranges, .. } => {
                let mut below = 0.0;
                for (i, row) in ranges.iter().enumerate() {
                    deviation(row.deviation)?;
                    match row.up_to {
                        Some(up) if up > below && up <= MAX_SIZE_MM => below = up,
                        Some(_) => return Err(invalid("a general tolerance's ranges go up: each end is above the one before and at most 1e12")),
                        None if i + 1 == ranges.len() => {}
                        None => return Err(invalid("only a general tolerance's last range may have no end")),
                    }
                }
            }
        }
        Ok(())
    }

    /// A decimal-places block needs trailing zeros: without them `25` and `25.0` would read the
    /// same and mean different tolerances.
    fn readable(&self, number: &NumberFormat) -> Result<()> {
        if matches!(self, Self::ByDecimals { .. }) && !number.trailing_zeros {
            return Err(invalid("a general tolerance by decimal places needs trailing zeros: `25` and `25.0` mean different tolerances"));
        }
        Ok(())
    }

    /// The ± (internal units) dimension `value` takes from this block, judged on its nominal as
    /// `style` shows it, the number the drawing states. None for a dimension with a tolerance of
    /// its own (a fit code too) or an auxiliary or exact one (ISO 129-1 4.1.4, 4.1.5), and none
    /// where no row covers it: it is then untoleranced. A decimal-places block holds for lengths
    /// shown in its own unit only; a range's ends are read in the block's unit. A shown size within
    /// 1e-9 mm of a range's end is at it, so a unit's conversion never moves it into the next row.
    /// A block its check refuses is refused here too.
    pub fn effective(&self, value: &DimensionValue, style: &DimensionStyle) -> Result<Option<f64>> {
        let (Self::ByDecimals { unit, angle, .. } | Self::ByRange { unit, angle, .. }) = self else { return Ok(None) };
        self.validate(&style.number)?;
        if value.role != Role::Normal || value.tolerance != Tolerance::None {
            return Ok(None);
        }
        let shown = format_value(value.nominal, value.kind, &style.unit, style.decimals, &style.number)?;
        if value.kind == expr::Kind::Angle {
            return Ok(*angle);
        }
        let scale = |unit: &str| expr::unit_info(unit).map(|(_, scale)| scale);
        let size_mm = scale(&style.unit).map(|scale| shown.value.abs() * scale);
        Ok(match self {
            Self::ByDecimals { linear, .. } if scale(unit) == scale(&style.unit) => {
                linear.iter().find(|row| row.decimals == style.decimals).map(|row| row.deviation)
            }
            Self::ByRange { ranges, .. } => {
                let end_mm = scale(unit);
                let within = |size: f64, up: f64| end_mm.is_some_and(|scale| size <= up * scale + solidcraft_geom::EPS);
                size_mm.and_then(|size| ranges.iter().find(|row| row.up_to.is_none_or(|up| within(size, up))).map(|row| row.deviation))
            }
            _ => None,
        })
    }
}

fn invalid(message: &str) -> DocError {
    DocError::Invalid(message.into())
}

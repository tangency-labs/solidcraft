//! Surface texture indications, independent of model surfaces and sheet placement.
//!
//! ISO 21920-1:2021 and ASME Y14.36-2018 are distinct specifications; changing a drawing's
//! profile must not reinterpret these records. The supported ISO subset is the eight parameters
//! with defined defaults. No ISO 1302 import or implicit acceptance-rule conversion is provided.
//! [`Indication::text`] is an explicit, lossless human-readable description, not ASME's normative
//! textual presentation grammar. [`Indication::preview_geometry`] produces original construction strokes
//! and text slots in local paper millimetres. See `docs/surface-texture.md` for evidence limits:
//! these constructions are previews, not a certificate of standard-conforming proportions.
//!
//! Public records can be edited or deserialized without validation. Text and geometry methods
//! revalidate. Derived serialization does not validate; validate before encoding too. Transport
//! callers must also cap encoded bytes/nesting before serde allocates.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};

use cad_values::{Seg2, Vec2};

use crate::paper::Item;

mod proportions;

/// Resource limits, not limits imposed by a drafting standard.
pub const MAX_PARAMETER_LINES: usize = 16;
pub const MAX_PROCESS_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    AnyProcess,
    RemovalRequired,
    RemovalProhibited,
}

/// Lay relative to the plane of projection. Feature-referenced directions are later work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lay {
    Parallel,
    Perpendicular,
    Crossed,
    Multidirectional,
    Circular,
    Radial,
    Particulate,
}

impl IsoParameter {
    /// Stable printed parameter name, independent of Rust's debug representation.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ra => "Ra",
            Self::Rz => "Rz",
            Self::Rp => "Rp",
            Self::Rv => "Rv",
            Self::Rq => "Rq",
            Self::Rmax => "Rmax",
            Self::Rt => "Rt",
            Self::Pt => "Pt",
        }
    }
}

impl AsmeParameter {
    /// Stable printed parameter name, independent of Rust's debug representation.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ra => "Ra",
            Self::Rq => "Rq",
            Self::Rz => "Rz",
            Self::Rt => "Rt",
            Self::Rp => "Rp",
            Self::Rv => "Rv",
        }
    }
}

impl Lay {
    pub fn text(self) -> &'static str {
        match self {
            Self::Parallel => "parallel",
            Self::Perpendicular => "perpendicular",
            Self::Crossed => "crossed",
            Self::Multidirectional => "multidirectional",
            Self::Circular => "circular",
            Self::Radial => "radial",
            Self::Particulate => "particulate",
        }
    }
}

/// ISO parameters for which ISO 21920-3 supplies default settings (study §11.31).
/// Other parameters require operators not implemented by this subset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IsoParameter {
    Ra,
    Rz,
    Rp,
    Rv,
    Rq,
    Rmax,
    Rt,
    Pt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToleranceType {
    Upper,
    Lower,
}

/// Always explicit in data: absence of a printed rule must not become a legacy 16% default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcceptanceRule {
    Maximum,
    SixteenPercent,
    Median,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IsoParameterLine {
    pub parameter: IsoParameter,
    pub tolerance: ToleranceType,
    /// Parameter amplitude in micrometres. Not a length in model millimetres.
    pub limit_um: f64,
    pub acceptance: AcceptanceRule,
}

impl<'de> Deserialize<'de> for IsoParameterLine {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let mut r = crate::path_de::PathObjReader::deserialize_from(deserializer)?;
        let res = (|| -> std::result::Result<Self, crate::path_de::JsonError> {
            let parameter = r.req_key("parameter")?;
            let tolerance = r.req_key("tolerance")?;
            let limit_um = r.req_key("limit_um")?;
            let acceptance = r.req_key("acceptance")?;
            r.deny_unknown(&["parameter", "tolerance", "limit_um", "acceptance"])?;
            Ok(Self { parameter, tolerance, limit_um, acceptance })
        })();
        res.map_err(crate::path_de::map_json_err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AmplitudeUnit {
    Micrometre,
    Microinch,
}

/// A deliberately small ASME amplitude subset. Wavelength domains and filters require a later
/// extension, rather than accepting uninterpreted text as a validated parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AsmeParameter {
    Ra,
    Rq,
    Rz,
    Rt,
    Rp,
    Rv,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AsmeParameterLine {
    pub parameter: AsmeParameter,
    /// A maximum when `minimum` is absent, otherwise the upper end of an inclusive range.
    pub maximum: f64,
    pub minimum: Option<f64>,
}

impl<'de> Deserialize<'de> for AsmeParameterLine {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let mut r = crate::path_de::PathObjReader::deserialize_from(deserializer)?;
        let res = (|| -> std::result::Result<Self, crate::path_de::JsonError> {
            let parameter = r.req_key("parameter")?;
            let maximum = r.req_key("maximum")?;
            let minimum = r.opt_null_key("minimum")?;
            r.deny_unknown(&["parameter", "maximum", "minimum"])?;
            Ok(Self { parameter, maximum, minimum })
        })();
        res.map_err(crate::path_de::map_json_err)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "standard", rename_all = "snake_case")]
pub enum Specification {
    #[serde(rename = "iso_21920_1_2021")]
    Iso21920_1_2021 { lines: Vec<IsoParameterLine> },
    #[serde(rename = "asme_y14_36_2018")]
    AsmeY14_36_2018 { unit: AmplitudeUnit, lines: Vec<AsmeParameterLine> },
}

impl<'de> Deserialize<'de> for Specification {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let r = crate::path_de::PathObjReader::deserialize_from(deserializer)?;
        Self::deserialize_tagged(r).map_err(crate::path_de::map_json_err)
    }
}

impl Specification {
    #[inline(never)]
    fn deserialize_tagged(mut r: crate::path_de::PathObjReader) -> std::result::Result<Self, crate::path_de::JsonError> {
        let tag = r.take_tag("standard")?;
        match tag.as_str() {
            "iso_21920_1_2021" => {
                let lines = r.vec_req_key("lines")?;
                r.deny_unknown(&["lines"])?;
                Ok(Self::Iso21920_1_2021 { lines })
            }
            "asme_y14_36_2018" => {
                let unit = r.req_key("unit")?;
                let lines = r.vec_req_key("lines")?;
                r.deny_unknown(&["unit", "lines"])?;
                Ok(Self::AsmeY14_36_2018 { unit, lines })
            }
            other => Err(crate::path_de::PathObjReader::unknown_variant(other, &["iso_21920_1_2021", "asme_y14_36_2018"])),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Indication {
    pub specification: Specification,
    pub kind: SymbolKind,
    pub lay: Option<Lay>,
    /// A single plain-text line, never markup, a font, or a grammar escape hatch.
    pub process: Option<String>,
    /// Retained as semantic intent. This module does not attach the mark to a leader.
    pub all_round: bool,
}

impl<'de> Deserialize<'de> for Indication {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let r = crate::path_de::PathObjReader::deserialize_from(deserializer)?;
        Self::deserialize_map(r).map_err(crate::path_de::map_json_err)
    }
}

impl Indication {
    #[inline(never)]
    fn deserialize_map(mut r: crate::path_de::PathObjReader) -> std::result::Result<Self, crate::path_de::JsonError> {
        let specification = r.req_key("specification")?;
        let kind = r.req_key("kind")?;
        let lay = r.opt_null_key("lay")?;
        let process = r.opt_null_key("process")?;
        let all_round = r.req_key("all_round")?;
        r.deny_unknown(&["specification", "kind", "lay", "process", "all_round"])?;
        Ok(Self { specification, kind, lay, process, all_round })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("surface texture: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(ok: bool, reason: &'static str) -> Result<()> {
    if ok { Ok(()) } else { Err(Invalid(reason)) }
}

/// An arithmetic/resource bound, not a standard's maximum roughness value.
fn amplitude(n: f64) -> bool {
    n.is_finite() && n > 0.0 && n <= 1e6
}

impl Indication {
    pub fn validate(&self) -> Result<()> {
        let count = match &self.specification {
            Specification::Iso21920_1_2021 { lines } => lines.len(),
            Specification::AsmeY14_36_2018 { lines, .. } => lines.len(),
        };
        require((1..=MAX_PARAMETER_LINES).contains(&count), "one to sixteen parameter lines are required")?;
        if let Some(process) = &self.process {
            require(!process.is_empty() && process.len() <= MAX_PROCESS_BYTES, "process must contain one to 256 UTF-8 bytes")?;
            // Reject controls, format controls/bidi overrides and non-ASCII whitespace; never trim
            // or normalize the user's process into a different instruction.
            require(
                process.trim() == process && crate::plain_text::is_visible_line(process),
                "process must be plain single-line text without controls or surrounding whitespace",
            )?;
        }
        match &self.specification {
            Specification::Iso21920_1_2021 { lines } => {
                for (i, line) in lines.iter().enumerate() {
                    require(amplitude(line.limit_um), "ISO limit must be finite, above zero and at most 1e6 micrometres")?;
                    for previous in lines.iter().take(i).filter(|p| p.parameter == line.parameter) {
                        require(previous.tolerance != line.tolerance, "duplicate ISO parameter and tolerance type")?;
                        require(previous.acceptance == line.acceptance, "paired ISO limits must use the same acceptance rule")?;
                        let (lower, upper) = if line.tolerance == ToleranceType::Lower {
                            (line.limit_um, previous.limit_um)
                        } else {
                            (previous.limit_um, line.limit_um)
                        };
                        require(lower <= upper, "ISO lower limit exceeds upper limit")?;
                    }
                }
            }
            Specification::AsmeY14_36_2018 { lines, .. } => {
                for (i, line) in lines.iter().enumerate() {
                    require(amplitude(line.maximum), "ASME maximum must be finite, above zero and at most 1e6")?;
                    require(
                        line.minimum.is_none_or(|n| amplitude(n) && n <= line.maximum),
                        "ASME minimum must be positive, finite and no greater than maximum",
                    )?;
                    require(!lines.iter().take(i).any(|p| p.parameter == line.parameter), "duplicate ASME parameter")?;
                }
            }
        }
        Ok(())
    }

    /// Ordered, lossless diagnostic fragments, independent of drawing formatting.
    pub fn parameter_texts(&self) -> Result<Vec<String>> {
        self.parameter_texts_with(&|n| Ok((n.to_string(), n)), false)
    }

    /// Format the ordered fragments for a drawing before measuring and placing them.
    /// The caller returns the drawing formatter's text and rounded value in the stored
    /// amplitude unit. Positive limits rounded to zero and unbounded text are rejected.
    pub fn formatted_parameter_texts(&self, format_number: impl Fn(f64) -> Result<(String, f64)>) -> Result<Vec<String>> {
        self.parameter_texts_with(&format_number, true)
    }

    fn parameter_texts_with(&self, format_number: &impl Fn(f64) -> Result<(String, f64)>, for_preview: bool) -> Result<Vec<String>> {
        self.validate()?;
        let shown = |n| {
            let (text, rounded) = format_number(n)?;
            if for_preview {
                require(rounded.is_finite() && rounded > 0.0, "formatted positive limit must not round to zero")?;
                // Every U+202F-separated piece must be non-empty plain text without surrounding
                // whitespace, so the limit can neither be blank nor padded.
                require(
                    !text.is_empty()
                        && text.len() <= 128
                        && text
                            .split('\u{202f}')
                            .all(|piece| !piece.is_empty() && piece.trim() == piece && crate::plain_text::is_visible_line(piece)),
                    "formatted limit must be bounded single-line text",
                )?;
            }
            Ok::<(String, f64), Invalid>((text, rounded))
        };
        // Check the same formatter results that will be displayed. Unequal stored limits
        // must remain distinct and ordered after rounding.
        let check_range = |lower, upper, rounded_lower, rounded_upper| {
            require(
                !for_preview || lower == upper || rounded_lower < rounded_upper,
                "formatted lower limit must stay below the formatted upper limit",
            )
        };
        match &self.specification {
            Specification::Iso21920_1_2021 { lines } => {
                let formatted = lines.iter().map(|line| shown(line.limit_um)).collect::<Result<Vec<_>>>()?;
                lines
                    .iter()
                    .zip(&formatted)
                    .map(|(line, (text, rounded))| {
                        let paired =
                            lines.iter().zip(&formatted).find(|(other, _)| other.parameter == line.parameter && other.tolerance != line.tolerance);
                        // Provisional convention: a lone upper limit has no prefix.
                        let tolerance = match line.tolerance {
                            ToleranceType::Lower => {
                                if let Some((upper, (_, rounded_upper))) = paired {
                                    check_range(line.limit_um, upper.limit_um, *rounded, *rounded_upper)?;
                                }
                                "L "
                            }
                            ToleranceType::Upper if paired.is_some() => "U ",
                            ToleranceType::Upper => "",
                        };
                        let rule = match line.acceptance {
                            AcceptanceRule::Maximum => "",
                            AcceptanceRule::SixteenPercent => " T16%",
                            AcceptanceRule::Median => " Tmed",
                        };
                        Ok(format!("{tolerance}{} {text}{rule}", line.parameter.name()))
                    })
                    .collect()
            }
            Specification::AsmeY14_36_2018 { lines, .. } => lines
                .iter()
                .map(|line| {
                    let (maximum, rounded_maximum) = shown(line.maximum)?;
                    match line.minimum {
                        Some(minimum) => {
                            let (text, rounded_minimum) = shown(minimum)?;
                            check_range(minimum, line.maximum, rounded_minimum, rounded_maximum)?;
                            Ok(format!("{} {text}-{maximum}", line.parameter.name()))
                        }
                        None => Ok(format!("{} {maximum}", line.parameter.name())),
                    }
                })
                .collect(),
        }
    }

    /// Explicit description with standard, units, removal, ordered parameters, lay and process.
    /// Delimiters in process text are quoted using Rust string escaping.
    pub fn text(&self) -> Result<String> {
        let lines = self.parameter_texts()?;
        let standard = match self.specification {
            Specification::Iso21920_1_2021 { .. } => "ISO 21920-1:2021; um; default rule=maximum",
            Specification::AsmeY14_36_2018 { unit: AmplitudeUnit::Micrometre, .. } => "ASME Y14.36-2018; um",
            Specification::AsmeY14_36_2018 { unit: AmplitudeUnit::Microinch, .. } => "ASME Y14.36-2018; uin",
        };
        let kind = match self.kind {
            SymbolKind::AnyProcess => "any process",
            SymbolKind::RemovalRequired => "material removal required",
            SymbolKind::RemovalProhibited => "material removal prohibited",
        };
        let mut text = format!("{standard}; {kind}; {}", lines.join(" / "));
        if let Some(lay) = self.lay {
            text.push_str(&format!("; lay={}", lay.text()));
        }
        if let Some(process) = &self.process {
            text.push_str(&format!("; process={process:?}"));
        }
        if self.all_round {
            text.push_str("; all-round");
        }
        Ok(text)
    }
}

/// An unlaid-out text slot, separate from any future `paper` text runs or font metrics.
#[derive(Clone, Debug, PartialEq)]
pub struct TextSlot {
    pub text: String,
    /// Left baseline in local coordinates, x right, y up.
    pub baseline_mm: Vec2,
    pub height_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SymbolGeometry {
    pub strokes: Vec<Item>,
    pub parameters: Vec<TextSlot>,
    pub process: Option<TextSlot>,
    /// All-round preview circle in the same coordinates as `strokes`, at the reference-line
    /// corner. Its diameter and the ISO convention still require standards review.
    pub all_round_mark: Vec<Item>,
}

impl Indication {
    /// Original construction preview with its apex at the origin. No view scale, rotation,
    /// leader or model attachment is accepted here. `reference_width_mm` comes from a future
    /// text measurer; it must span all text (this module cannot verify font widths).
    ///
    /// ISO accepts only nominal text heights 2.5, 3.5, 5, 7, 10, 14 and 20 mm; ASME accepts
    /// finite heights in 2.5..=20 mm. Both retain unchecked preview proportions, documented
    /// in `docs/surface-texture.md`. ISO's distinguishing bar is not the removal crossbar.
    /// `format_number` uses the drawing's number policy and returns its text and rounded
    /// value in the same amplitude unit. Errors and positive values rounded to zero are
    /// rejected. The caller must provide matching text/value and measure the resulting text.
    pub fn preview_geometry(
        &self,
        height_mm: f64,
        reference_width_mm: f64,
        format_number: impl Fn(f64) -> Result<(String, f64)>,
    ) -> Result<SymbolGeometry> {
        let texts = self.formatted_parameter_texts(format_number)?;
        let iso = matches!(self.specification, Specification::Iso21920_1_2021 { .. });
        let dimensions = proportions::resolve(iso, height_mm, texts.len())?;
        require(
            reference_width_mm.is_finite() && (height_mm..=1000.0).contains(&reference_width_mm),
            "reference width must be finite, at least the text height and at most 1000 mm",
        )?;
        let h = height_mm;
        let profile = dimensions.profile;
        let short = dimensions.short;
        let top = dimensions.top;
        let slope = proportions::LEG_ANGLE_RAD.det_tan();
        let right = top / slope;
        let corner = Vec2::new(right, top);
        let width = dimensions.stroke;
        let margin = profile.text_margin_h * h;
        let lay_width = if self.lay == Some(Lay::Circular) { profile.circular_lay_width_h } else { profile.lay_width_h } * h;
        let lay_origin = Vec2::new(right + reference_width_mm + profile.lay_gap_h * h, top + profile.lay_baseline_h * h);
        let mut end = right + reference_width_mm + 2.0 * margin;
        if self.lay.is_some() {
            end = end.max(lay_origin.x + lay_width + margin);
        }
        // One connected stroke gives the tip and shoulder the paper scene's miter joins.
        // Three separately butt-capped lines would leave notches at these corners.
        let mut strokes = vec![Item::Stroke {
            path: vec![
                Seg2::Line { a: Vec2::new(-short / slope, short), b: Vec2::ZERO },
                Seg2::Line { a: Vec2::ZERO, b: corner },
                Seg2::Line { a: corner, b: Vec2::new(end, top) },
            ],
            closed: false,
            width_mm: width,
            pattern: None,
        }];
        let mut line = |a, b| strokes.push(stroke(Seg2::Line { a, b }, width, false));
        if self.kind == SymbolKind::RemovalRequired {
            line(Vec2::new(-short / slope, short), Vec2::new(short / slope, short));
        }
        if iso {
            let half = dimensions.identifier_length / 2.0;
            line(Vec2::new(-half, dimensions.identifier_height), Vec2::new(half, dimensions.identifier_height));
        }
        if self.kind == SymbolKind::RemovalProhibited {
            // Circle tangent to the two 60-degree legs, strictly below the crossbar location.
            let radius = profile.prohibited_radius_h * h;
            strokes.push(circle(Vec2::new(0.0, 2.0 * radius), radius, width));
        }
        if let Some(lay) = self.lay {
            strokes.extend(lay_strokes(lay, lay_origin, lay_width, profile.lay_height_h * h, width));
        }
        let parameters = texts
            .into_iter()
            .enumerate()
            .map(|(i, text)| TextSlot {
                text,
                baseline_mm: Vec2::new(right + margin, top - (profile.parameter_top_gap_h + i as f64 * profile.line_pitch_h) * h),
                height_mm: h,
            })
            .collect();
        let process = self.process.as_ref().map(|text| TextSlot {
            text: text.clone(),
            baseline_mm: Vec2::new(right + margin, top + profile.process_baseline_h * h),
            height_mm: h,
        });
        // ASME supports the corner anchor. For ISO this remains a provisional interpretation
        // of the stored intent, not a verified ISO 21920 modifier. Both diameters are unchecked.
        let all_round_mark = if self.all_round { vec![circle(corner, profile.all_round_radius_h * h, width)] } else { Vec::new() };
        Ok(SymbolGeometry { strokes, parameters, process, all_round_mark })
    }
}

fn stroke(seg: Seg2, width_mm: f64, closed: bool) -> Item {
    Item::Stroke { path: vec![seg], width_mm, closed, pattern: None }
}

fn circle(center: Vec2, radius: f64, width: f64) -> Item {
    stroke(Seg2::Arc { center, radius, start: 0.0, sweep: TAU }, width, true)
}

/// Original line/arc constructions, including letter-shaped marks; no font glyphs or assets.
fn lay_strokes(lay: Lay, origin: Vec2, w: f64, h: f64, width: f64) -> Vec<Item> {
    let mut strokes = Vec::new();
    let mut line = |x0, y0, x1, y1| {
        strokes.push(stroke(Seg2::Line { a: origin + Vec2::new(x0 * w, y0 * h), b: origin + Vec2::new(x1 * w, y1 * h) }, width, false))
    };
    match lay {
        Lay::Parallel => {
            line(0.0, 0.25, 1.0, 0.25);
            line(0.0, 0.75, 1.0, 0.75);
        }
        Lay::Perpendicular => {
            line(0.0, 0.0, 1.0, 0.0);
            line(0.5, 0.0, 0.5, 1.0);
        }
        Lay::Crossed => {
            line(0.0, 0.0, 1.0, 1.0);
            line(0.0, 1.0, 1.0, 0.0);
        }
        Lay::Multidirectional => {
            line(0.0, 0.0, 0.0, 1.0);
            line(0.0, 1.0, 0.5, 0.0);
            line(0.5, 0.0, 1.0, 1.0);
            line(1.0, 1.0, 1.0, 0.0);
        }
        Lay::Circular => strokes.push(stroke(
            Seg2::Arc { center: origin + Vec2::new(0.5 * w, 0.5 * h), radius: 0.5 * h, start: PI / 4.0, sweep: 1.5 * PI },
            width,
            false,
        )),
        Lay::Radial => {
            line(0.0, 0.0, 0.0, 1.0);
            line(0.0, 1.0, 0.5, 1.0);
            line(0.5, 0.5, 0.0, 0.5);
            line(0.0, 0.5, 1.0, 0.0);
            strokes.push(stroke(
                Seg2::Arc { center: origin + Vec2::new(0.5 * w, 0.75 * h), radius: 0.25 * h, start: -PI / 2.0, sweep: PI },
                width,
                false,
            ));
        }
        Lay::Particulate => {
            line(0.0, 0.0, 0.0, 1.0);
            line(0.0, 1.0, 0.5, 1.0);
            line(0.5, 0.5, 0.0, 0.5);
            strokes.push(stroke(
                Seg2::Arc { center: origin + Vec2::new(0.5 * w, 0.75 * h), radius: 0.25 * h, start: -PI / 2.0, sweep: PI },
                width,
                false,
            ));
        }
    }
    strokes
}

#[cfg(test)]
#[path = "surface_texture_tests.rs"]
mod tests;

//! Single-row geometrical tolerance indicators and datum identifiers, below the UI.
//!
//! These are bounded semantic records, not model associations or manufacturing certification.
//! [`Frame::validate`] checks the supported grammar; [`Frame::warnings`] reports context that
//! only a future drawing checker can resolve. Text and geometry entry points validate again,
//! including records obtained through serde. Encoded-input callers must also bound input bytes.
//!
//! Geometry includes explicitly provisional proportions, isolated for later standards correction.
//! It must not be treated as standards-compliant manufacturing annotation.
//! The supported editions, rules, original symbol construction and evidence limits are recorded
//! in `docs/drawing-gdt.md`. No sheet placement, leaders, targets or composite frames live here.

use serde::{Deserialize, Serialize};

mod geometry;
pub use geometry::{Layout, Style, sign, symbol};

/// The complete edition choice for this subset. ISO uses ISO 1101:2017 and ISO 5459:2024;
/// ASME uses Y14.5-2018 (reaffirmed 2024). Neither is an alias for the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standard {
    Iso1101_2017Iso5459_2024,
    AsmeY14_5_2018,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Characteristic {
    Straightness,
    Flatness,
    Roundness,
    Cylindricity,
    LineProfile,
    SurfaceProfile,
    Parallelism,
    Perpendicularity,
    Angularity,
    Position,
    /// ISO only in the supported editions; includes the coaxiality indication.
    Concentricity,
    /// ISO only in the supported editions.
    Symmetry,
    CircularRunout,
    TotalRunout,
}

impl Characteristic {
    pub const ALL: &'static [Self] = {
        use Characteristic::*;
        &[
            Straightness,
            Flatness,
            Roundness,
            Cylindricity,
            LineProfile,
            SurfaceProfile,
            Parallelism,
            Perpendicularity,
            Angularity,
            Position,
            Concentricity,
            Symmetry,
            CircularRunout,
            TotalRunout,
        ]
    };

    /// A text transcription, never used as a font glyph to draw the symbol.
    pub fn text(self) -> &'static str {
        match self {
            Self::Straightness => "⏤",
            Self::Flatness => "⏥",
            Self::Roundness => "○",
            Self::Cylindricity => "⌭",
            Self::LineProfile => "⌒",
            Self::SurfaceProfile => "⌓",
            Self::Parallelism => "∥",
            Self::Perpendicularity => "⟂",
            Self::Angularity => "∠",
            Self::Position => "⌖",
            Self::Concentricity => "◎",
            Self::Symmetry => "⌯",
            Self::CircularRunout => "↗",
            Self::TotalRunout => "⌰",
        }
    }

    /// Runout controls a surface of revolution, never a derived feature.
    pub fn is_runout(self) -> bool {
        matches!(self, Self::CircularRunout | Self::TotalRunout)
    }

    fn is_form(self) -> bool {
        matches!(self, Self::Straightness | Self::Flatness | Self::Roundness | Self::Cylindricity)
    }

    fn requires_datums(self) -> bool {
        matches!(
            self,
            Self::Parallelism
                | Self::Perpendicularity
                | Self::Angularity
                | Self::Concentricity
                | Self::Symmetry
                | Self::CircularRunout
                | Self::TotalRunout
        )
    }
}

/// A semantic distinction needed to validate material modifiers and zone shapes. It does not
/// attach anything to a face, edge or dimension. The caller must eventually verify it on a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Surface,
    DerivedFeatureOfSize,
    /// A feature of size given by its diameter. What a characteristic controls there is
    /// [`Feature::under`]'s: runout the surface of revolution, any other its derived feature.
    DiameterOfSize,
}

impl Feature {
    /// What `characteristic` controls on this feature: a surface or a derived feature of size.
    pub fn under(self, characteristic: Characteristic) -> Feature {
        match self {
            Self::DiameterOfSize if characteristic.is_runout() => Self::Surface,
            Self::DiameterOfSize => Self::DerivedFeatureOfSize,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZoneShape {
    Width,
    Diameter,
    SphericalDiameter,
}

/// ISO: maximum/least material requirement (ISO 2692 governs the associated evaluation).
/// ASME: maximum/least material condition on the tolerance, maximum/least material boundary
/// on a datum reference. Absence means the family's default; no obsolete circled S is emitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialModifier {
    Maximum,
    Least,
}

impl MaterialModifier {
    fn text(self) -> &'static str {
        match self {
            Self::Maximum => "Ⓜ",
            Self::Least => "Ⓛ",
        }
    }
}

/// One tolerance compartment. Values are millimetres, independent of view scale.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
    pub value_mm: f64,
    pub shape: ZoneShape,
    pub material: Option<MaterialModifier>,
    /// Supported only for ASME position, where the positive height is inside the frame.
    /// ISO's externally dimensioned projected zone is deliberately not represented this way.
    pub projected_height_mm: Option<f64>,
}

/// One datum compartment; its vector order in [`Frame`] is primary to tertiary. A single datum, or
/// a common datum (`A-B`) that several datum features make together: two bearing seats give one
/// axis. `A-B` in one compartment is one datum; `A` and `B` in two are two, one after the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatumReference {
    pub identifier: String,
    pub material: Option<MaterialModifier>,
    /// The other datum features of a common datum, in the order they are written: none for a
    /// single datum.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub common: Vec<CommonDatum>,
}

/// A further datum feature of a common datum, with the modifier on it alone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommonDatum {
    pub identifier: String,
    pub material: Option<MaterialModifier>,
}

/// The most datum features one common datum names: a layout limit, not a standards rule.
pub const MAX_COMMON: usize = 4;

impl DatumReference {
    /// Every datum feature the compartment names, as written: one, or each of a common datum.
    pub fn members(&self) -> impl Iterator<Item = (&str, Option<MaterialModifier>)> + '_ {
        std::iter::once((self.identifier.as_str(), self.material)).chain(self.common.iter().map(|d| (d.identifier.as_str(), d.material)))
    }

    /// The letters of [`Self::members`].
    pub fn letters(&self) -> impl Iterator<Item = &str> + '_ {
        self.members().map(|(letters, _)| letters)
    }

    /// The compartment's text: `A`, `BⓂ` or `A-B`.
    pub fn text(&self) -> String {
        let one = |(letters, material): (&str, Option<MaterialModifier>)| format!("{letters}{}", material.map_or("", MaterialModifier::text));
        self.members().map(one).collect::<Vec<_>>().join("-")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub standard: Standard,
    pub characteristic: Characteristic,
    pub feature: Feature,
    pub zone: Zone,
    /// Words or a mark beside the tolerance value, in its compartment ([`check_tolerance_text`]):
    /// empty for none. The rules above don't read it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tolerance_text: String,
    pub datums: Vec<DatumReference>,
}

/// A boxed datum label, without a triangle/leader or model attachment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatumIdentifier {
    pub standard: Standard,
    pub letters: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("geometrical tolerance: {0}")]
pub struct Invalid(pub &'static str);

pub type Result<T> = std::result::Result<T, Invalid>;

/// Why runout is refused on a size that is not a diameter.
pub const RUNOUT_NEEDS_SURFACE: &str = "runout controls a surface: pick its face, its edge or, on a drawing, its diameter dimension";

/// Why a text beside the tolerance is refused.
pub const TOLERANCE_TEXT_RULE: &str =
    "a text beside the tolerance is at most 24 capital letters A to Z, digits, spaces and . , - / ( ) * and starts with a letter, a bracket or *";

/// The most characters of a text beside the tolerance: a layout limit, not a standards rule.
pub const MAX_TOLERANCE_TEXT: usize = 24;

/// Whether `text` can stand beside a tolerance value: characters the lettering has, and no digit,
/// point or dash first, which would read as part of the number. Empty is no text.
pub fn check_tolerance_text(text: &str) -> Result<()> {
    let known = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || " .,-/()*".contains(c);
    let starts = text.starts_with(|c: char| c.is_ascii_uppercase() || c == '(' || c == '*');
    let stands = text.len() <= MAX_TOLERANCE_TEXT && starts && !text.ends_with(' ') && text.chars().all(known);
    require(text.is_empty() || stands, TOLERANCE_TEXT_RULE)
}

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

fn identifier(letters: &str) -> Result<()> {
    require(
        (1..=2).contains(&letters.len()) && letters.bytes().all(|b| b.is_ascii_uppercase() && !matches!(b, b'I' | b'O' | b'Q')),
        "a datum identifier is one or two capital ASCII letters, excluding I, O and Q",
    )
}

// Resource limits, not standards limits. The lower positive bound also bounds text length.
fn positive_length(value: f64) -> bool {
    (1e-9..=10_000.0).contains(&value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// Legal syntax for a pattern; the drawing checker must establish the pattern context.
    DatumFreePositionNeedsPatternContext,
}

impl Frame {
    pub fn validate(&self) -> Result<()> {
        use Characteristic::*;
        require(self.datums.len() <= 3, "at most three ordered datum compartments are supported")?;
        require(
            self.standard != Standard::AsmeY14_5_2018 || !matches!(self.characteristic, Concentricity | Symmetry),
            "concentricity and symmetry are not supported by ASME Y14.5-2018",
        )?;
        require(!self.characteristic.is_form() || self.datums.is_empty(), "form tolerances have no datum references")?;
        require(!self.characteristic.requires_datums() || !self.datums.is_empty(), "this characteristic requires a datum reference")?;
        require(self.datums.iter().all(|d| d.members().count() <= MAX_COMMON), "a common datum names at most four datum features")?;
        let mut named: Vec<&str> = Vec::new();
        for letters in self.datums.iter().flat_map(DatumReference::letters) {
            identifier(letters)?;
            require(!named.contains(&letters), "a datum cannot recur in an ordered datum system")?;
            named.push(letters);
        }
        let derived = self.feature.under(self.characteristic) == Feature::DerivedFeatureOfSize;
        require(!derived || !self.characteristic.is_runout(), RUNOUT_NEEDS_SURFACE)?;
        let derived_allowed = matches!(
            self.characteristic,
            Straightness | Flatness | Parallelism | Perpendicularity | Angularity | Position | Concentricity | Symmetry
        );
        require(!derived || derived_allowed, "this characteristic controls a surface in the supported subset")?;
        require(
            !matches!(self.characteristic, Position | Concentricity | Symmetry) || derived,
            "this characteristic requires a derived feature of size in the supported subset",
        )?;
        let diameter_allowed =
            derived && matches!(self.characteristic, Straightness | Parallelism | Perpendicularity | Angularity | Position | Concentricity);
        require(self.zone.shape == ZoneShape::Width || diameter_allowed, "a diameter zone is not supported for this feature and characteristic")?;
        require(
            self.zone.shape != ZoneShape::SphericalDiameter || self.characteristic == Position,
            "a spherical zone is supported only for position",
        )?;
        require(
            self.characteristic != Concentricity || self.zone.shape == ZoneShape::Diameter,
            "the supported ISO concentricity/coaxiality indication uses a diameter zone",
        )?;
        require(
            self.zone.material.is_none()
                || (derived && matches!(self.characteristic, Straightness | Flatness | Parallelism | Perpendicularity | Angularity | Position)),
            "a material modifier is supported only for a size feature's straightness, flatness, orientation or position",
        )?;
        require(
            positive_length(self.zone.value_mm) || (self.zone.value_mm == 0.0 && self.zone.material == Some(MaterialModifier::Maximum)),
            "tolerance is finite, 1e-9 to 10000 mm, or zero at maximum material",
        )?;
        if let Some(height) = self.zone.projected_height_mm {
            require(
                self.standard == Standard::AsmeY14_5_2018 && self.characteristic == Position,
                "an in-frame projected height is supported only for ASME position",
            )?;
            require(self.zone.shape != ZoneShape::SphericalDiameter, "a spherical zone cannot be projected")?;
            require(positive_length(height), "projected height is finite and 1e-9 to 10000 mm")?;
        }
        check_tolerance_text(&self.tolerance_text)
    }

    pub fn warnings(&self) -> Result<Vec<Warning>> {
        self.validate()?;
        Ok(if self.characteristic == Characteristic::Position && self.datums.is_empty() {
            vec![Warning::DatumFreePositionNeedsPatternContext]
        } else {
            Vec::new()
        })
    }

    /// Compartments in reading order. This is a transcription, not a parser or interchange format.
    pub fn compartments(&self) -> Result<Vec<String>> {
        self.validate()?;
        let mut cells = vec![self.characteristic.text().into(), self.zone.text(&self.tolerance_text)];
        cells.extend(self.datums.iter().map(DatumReference::text));
        Ok(cells)
    }

    /// `⌖ | ⌀0.1Ⓜ | A | B | C`, for example. Decimal point and millimetres are fixed here;
    /// locale, unit conversion and display precision belong to the later annotation layer.
    pub fn text(&self) -> Result<String> {
        Ok(self.compartments()?.join(" | "))
    }

    /// Compartments formatted with the caller's number formatting policy for paper presentation.
    /// Rejects positive tolerance and projected height values that round to zero while permitting
    /// explicitly zero tolerance at maximum material.
    pub fn formatted_compartments(&self, format_number: impl Fn(f64) -> Result<(String, f64)>) -> Result<Vec<String>> {
        self.validate()?;
        let mut cells = vec![self.characteristic.text().into(), self.zone.formatted_text(&self.tolerance_text, &format_number)?];
        cells.extend(self.datums.iter().map(DatumReference::text));
        Ok(cells)
    }

    pub fn layout(&self, style: Style, format_number: impl Fn(f64) -> Result<(String, f64)>) -> Result<Layout> {
        geometry::frame(self, style, format_number)
    }
}

fn push_beside(text: &mut String, beside: &str) {
    if !beside.is_empty() {
        text.push(' ');
        text.push_str(beside);
    }
}

impl Zone {
    /// The compartment, with `beside` right after the value.
    fn text(&self, beside: &str) -> String {
        let mut text = match self.shape {
            ZoneShape::Width => String::new(),
            ZoneShape::Diameter => "⌀".into(),
            ZoneShape::SphericalDiameter => "S⌀".into(),
        };
        // Normalise negative zero; no accepted finite value is rounded away.
        text.push_str(&if self.value_mm == 0.0 { "0".into() } else { self.value_mm.to_string() });
        push_beside(&mut text, beside);
        if let Some(material) = self.material {
            text.push_str(material.text());
        }
        if let Some(height) = self.projected_height_mm {
            text.push_str(&format!("Ⓟ{height}"));
        }
        text
    }

    fn formatted_text(&self, beside: &str, format_number: &impl Fn(f64) -> Result<(String, f64)>) -> Result<String> {
        let (val_text, val_rounded) = format_number(if self.value_mm == 0.0 { 0.0 } else { self.value_mm })?;
        require(val_rounded.is_finite() && val_rounded >= 0.0, "formatted tolerance must be finite and non-negative")?;
        if self.value_mm == 0.0 {
            require(val_rounded == 0.0, "explicit zero tolerance must not round to positive")?;
        } else {
            require(val_rounded > 0.0, "formatted positive tolerance must not round to zero")?;
        }
        require(!val_text.is_empty() && val_text.len() <= 128, "formatted tolerance must be bounded text")?;

        let mut text = match self.shape {
            ZoneShape::Width => String::new(),
            ZoneShape::Diameter => "⌀".into(),
            ZoneShape::SphericalDiameter => "S⌀".into(),
        };
        text.push_str(&val_text);
        push_beside(&mut text, beside);
        if let Some(material) = self.material {
            text.push_str(material.text());
        }
        if let Some(height) = self.projected_height_mm {
            let (h_text, h_rounded) = format_number(height)?;
            require(h_rounded.is_finite() && h_rounded > 0.0, "formatted projected height must not round to zero")?;
            require(!h_text.is_empty() && h_text.len() <= 128, "formatted projected height must be bounded text")?;
            text.push_str(&format!("Ⓟ{h_text}"));
        }
        Ok(text)
    }
}

impl DatumIdentifier {
    pub fn validate(&self) -> Result<()> {
        identifier(&self.letters)
    }

    pub fn text(&self) -> Result<String> {
        self.validate()?;
        Ok(format!("[{}]", self.letters))
    }

    pub fn layout(&self, style: Style) -> Result<Layout> {
        geometry::datum(self, style)
    }
}

#[cfg(test)]
#[path = "gdt_tests.rs"]
mod tests;

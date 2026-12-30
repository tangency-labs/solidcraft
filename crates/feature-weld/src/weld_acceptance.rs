//! Which document's limits a design's welds are accepted by (#40780): a choice of its own beside
//! the symbols' standard, since a customer may take ISO 2553 symbols and accept by AWS D1.1, or the
//! other way round. The limits themselves are [`crate::weld_tolerance`]'s; this only picks whose.
//!
//! The choice is the design's. Each weld carries a copy that is not saved
//! ([`WeldSettings::acceptance`]), so a builder that is handed one weld judges it by the design's.

use crate::weld::WeldSettings;
use crate::weld_tolerance::{Family, Level};
use serde::{Deserialize, Serialize};

/// Whose limits welds are accepted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum Acceptance {
    /// The symbols' standard's own: ISO 5817 for ISO 2553, AWS D1.1 for AWS A2.4, and none for a
    /// standard this build knows no limits for ([`Family::of`]).
    #[default]
    #[serde(rename = "from_symbols")]
    FromSymbols,
    /// ISO 5817 (ISO 10042 for a weld whose quality names it), whatever the symbols.
    #[serde(rename = "iso5817")]
    Iso5817,
    /// AWS D1.1, whatever the symbols.
    #[serde(rename = "aws_d1_1")]
    AwsD11,
}

impl Acceptance {
    pub const ALL: [Self; 3] = [Self::FromSymbols, Self::Iso5817, Self::AwsD11];

    /// Its name in commands and in a design.
    pub fn name(self) -> &'static str {
        match self {
            Self::FromSymbols => "from_symbols",
            Self::Iso5817 => "iso5817",
            Self::AwsD11 => "aws_d1_1",
        }
    }

    /// The choice named `name`, if it is one.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }

    /// Whether the symbols' standard decides, as in every design saved before the choice: not saved.
    pub fn is_from_symbols(&self) -> bool {
        *self == Self::FromSymbols
    }
}

/// A design's choice, read leniently: one this build does not know leaves the symbols deciding, as
/// the last release does, rather than refusing the design.
pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Acceptance, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.as_ref().and_then(serde_json::Value::as_str).and_then(Acceptance::named).unwrap_or_default())
}

impl WeldSettings {
    /// The family this weld's limits come from: the design's choice, else its symbols' standard's.
    pub fn family(&self) -> Family {
        let quality = self.quality.as_deref();
        match self.acceptance {
            Acceptance::FromSymbols => Family::of_weld(&self.symbol_standard, quality),
            Acceptance::Iso5817 => Family::Iso.for_quality(quality),
            Acceptance::AwsD11 => Family::Aws,
        }
    }

    /// The family a groove weld's plate offset and concave face are judged by: [`Self::family`], but
    /// where the symbols decide an AWS weld keeps ISO 5817's, as it was always told.
    pub(crate) fn groove_family(&self) -> Family {
        match self.family() {
            Family::Aws if self.acceptance.is_from_symbols() => Family::Iso,
            family => family,
        }
    }

    /// Whether the weld is of a type that is accepted by these limits: a fillet, groove or edge weld.
    /// The others' own rules (ISO 14373 for spots) are the same whatever the choice.
    pub fn is_judged(&self) -> bool {
        matches!(self.weld_type.as_str(), "fillet" | "butt" | "edge")
    }

    /// The document and level this weld is judged by, as the Weld panel names them: `ISO 5817, level
    /// C`, `AWS D1.1`. `None` with no limits chosen, or for a type they do not judge.
    pub fn judged_by(&self) -> Option<&'static str> {
        if !self.is_judged() {
            return None;
        }
        if self.weld_type == "butt" {
            // (its plate offset is held to level B whatever its own level)
            return match self.groove_family() {
                Family::Iso | Family::IsoAluminium => Some("ISO 5817, level B"),
                Family::Aws => Some("AWS D1.1"),
                Family::NoLimits => None,
            };
        }
        let level = |names: [&'static str; 3]| match crate::weld_build::level(self) {
            Level::B => names[0],
            Level::C => names[1],
            Level::D => names[2],
        };
        match self.family() {
            Family::Iso => Some(level(["ISO 5817, level B", "ISO 5817, level C", "ISO 5817, level D"])),
            Family::IsoAluminium => Some(level(["ISO 10042, level B", "ISO 10042, level C", "ISO 10042, level D"])),
            Family::Aws => Some("AWS D1.1"),
            Family::NoLimits => None,
        }
    }
}

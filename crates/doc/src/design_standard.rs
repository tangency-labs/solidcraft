//! One standard for the whole design (#40777): Automatic, ISO or ASME. It fills every area where
//! nothing nearer was chosen: a component's or a drawing's own standard comes before it, and what
//! SolidCraft takes by itself (the design's units, a drawing's first sheet) after it.
//!
//! [`Document::design_standard`] is none for Automatic, so a design that never chose saves nothing.
//! Each area keeps the edition it was given ([`Areas`]), not only the standard's name: a later
//! SolidCraft that gives ASME another edition leaves a saved design as it was. What a newer
//! SolidCraft saved and this one can't read stays as it came ([`Saved::Newer`]) and has its name
//! shown; until a person chooses again, that area reads as if the design had chosen nothing.
//!
//! A drawing is read without its design in most places, so it carries the two areas that are about
//! drawings ([`ForDrawings`]), which it never saves. [`Document::share_design_standard`] puts them
//! there, whenever the design's choice or its drawings change.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use solidcraft_geom::gdt::Standard;

use crate::Document;
use crate::drafting_profile::DraftingProfile;

/// The id of the choice that SolidCraft makes by itself: the one a design without a record has.
pub const AUTOMATIC: &str = "automatic";
pub const ISO: &str = "iso";
pub const ASME: &str = "asme";
/// The longest id a design may hold (bytes).
const MAX_ID: usize = 64;

/// The design's choice, and what each area took from it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesignStandard {
    /// [`ISO`], [`ASME`] or the name of one that a newer SolidCraft has. [`AUTOMATIC`] when only
    /// areas that stayed behind are left of an earlier choice.
    #[serde(deserialize_with = "read_id")]
    pub id: String,
    /// Which edition of SolidCraft's own table for `id` the areas were filled from.
    pub revision: u32,
    #[serde(default)]
    pub areas: Areas,
    /// What a newer SolidCraft saves beside these.
    #[serde(flatten)]
    pub newer: BTreeMap<String, Value>,
}

/// What each area uses. One that is left out reads as if the design had chosen nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Areas {
    /// Feature control frames, datum features and dimensions on the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_tolerances: Option<Saved<Standard>>,
    /// The same on the drawings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_tolerances: Option<Saved<Standard>>,
    /// How the drawings write their numbers: a copy, as a drawing keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawing_numbers: Option<Saved<DraftingProfile>>,
    /// The symbols new welds take, one of [`crate::weld::SYMBOL_STANDARDS`], while
    /// [`Document::weld_standard`] doesn't say it already: a design whose welds were converted has it there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weld_symbols: Option<Saved<WeldSymbols>>,
    /// The system that standard parts and sheet thicknesses are offered in first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_choice: Option<Saved<FirstChoice>>,
    /// Areas that a newer SolidCraft has.
    #[serde(flatten)]
    pub newer: BTreeMap<String, Value>,
}

/// A saved value of one area: one this SolidCraft knows, or what a newer one wrote.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Saved<T> {
    Known(T),
    Newer(Value),
}

impl<T> Saved<T> {
    pub fn known(&self) -> Option<&T> {
        match self {
            Saved::Known(value) => Some(value),
            Saved::Newer(_) => None,
        }
    }

    /// The name of a value this SolidCraft can't read.
    pub fn newer_name(&self) -> Option<&str> {
        match self {
            Saved::Known(_) => None,
            Saved::Newer(value) => Some(value.as_str().or_else(|| value.get("id")?.as_str()).unwrap_or("?")),
        }
    }
}

/// An area's value as a design saves it: none for one that this SolidCraft can't read.
trait Read: Sized {
    fn read(value: &Value) -> Option<Self>;
}

impl Read for Standard {
    fn read(value: &Value) -> Option<Self> {
        Standard::deserialize(value).ok()
    }
}

impl Read for DraftingProfile {
    fn read(value: &Value) -> Option<Self> {
        DraftingProfile::from_record(value.clone()).ok()
    }
}

impl Read for WeldSymbols {
    fn read(value: &Value) -> Option<Self> {
        crate::weld::SYMBOL_STANDARDS.iter().find(|word| value.as_str() == Some(word)).map(|word| WeldSymbols(word))
    }
}

impl Read for FirstChoice {
    fn read(value: &Value) -> Option<Self> {
        FirstChoice::deserialize(value).ok()
    }
}

impl<'de, T: Read> Deserialize<'de> for Saved<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        Ok(T::read(&value).map_or(Saved::Newer(value), Saved::Known))
    }
}

/// One of [`crate::weld::SYMBOL_STANDARDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct WeldSymbols(pub &'static str);

/// The system that standard parts and sheet thicknesses are offered in first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirstChoice {
    Metric,
    Inch,
}

impl FirstChoice {
    /// The word `parts.library` has for it as a family's `system`.
    pub fn word(self) -> &'static str {
        match self {
            FirstChoice::Metric => "metric",
            FirstChoice::Inch => "inch",
        }
    }
}

fn read_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let id = String::deserialize(deserializer)?;
    if id.trim().is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
        return Err(serde::de::Error::custom(format!("a design's standard has a name of 1 to {MAX_ID} characters")));
    }
    Ok(id)
}

/// What a drawing takes from its design's choice. Never saved with the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct ForDrawings {
    pub tolerances: Option<Standard>,
    pub numbers: Option<DraftingProfile>,
}

impl DesignStandard {
    /// The standard `id` with every area it fills, but the welds': those follow what the design's
    /// welds are. None for a name this SolidCraft doesn't have, and for [`AUTOMATIC`].
    pub fn built_in(id: &str) -> Option<DesignStandard> {
        let [iso, _, asme] = DraftingProfile::built_ins();
        let (standard, numbers, first) = match id {
            ISO => (Standard::Iso1101_2017Iso5459_2024, iso, FirstChoice::Metric),
            ASME => (Standard::AsmeY14_5_2018, asme, FirstChoice::Inch),
            _ => return None,
        };
        Some(DesignStandard {
            id: id.into(),
            revision: 1,
            areas: Areas {
                model_tolerances: Some(Saved::Known(standard)),
                drawing_tolerances: Some(Saved::Known(standard)),
                drawing_numbers: Some(Saved::Known(numbers.clone())),
                weld_symbols: None,
                first_choice: Some(Saved::Known(first)),
                newer: BTreeMap::new(),
            },
            newer: BTreeMap::new(),
        })
    }
}

/// The standard that a design in `units` reads its model's annotations by when nobody chose one:
/// ASME in inches or feet and ISO in any other, as a drawing reads its paper size.
pub fn by_units(units: &str) -> Standard {
    if matches!(units, "in" | "ft") { Standard::AsmeY14_5_2018 } else { Standard::Iso1101_2017Iso5459_2024 }
}

impl Document {
    /// The areas of the design's choice.
    pub fn standard_areas(&self) -> Option<&Areas> {
        self.design_standard.as_ref().map(|standard| &standard.areas)
    }

    /// The standard of the annotations of every component that chose none: the design's, else the
    /// one by its units.
    pub fn model_standard(&self) -> Standard {
        let chosen = self.standard_areas().and_then(|areas| areas.model_tolerances.as_ref()?.known());
        chosen.copied().unwrap_or_else(|| by_units(&self.units))
    }

    /// The standard component `component`'s annotations read in.
    pub fn annotation_standard(&self, component: u64) -> Standard {
        self.annotations.standard_in_use(component, self.model_standard())
    }

    /// The system that standard parts and sheet thicknesses are offered in first: the design's, else
    /// the one of its units.
    pub fn first_choice(&self) -> FirstChoice {
        let chosen = self.standard_areas().and_then(|areas| areas.first_choice.as_ref()?.known());
        chosen.copied().unwrap_or_else(|| {
            if matches!(crate::display_units::unit_scale(&self.units).1, "in" | "ft") { FirstChoice::Inch } else { FirstChoice::Metric }
        })
    }

    /// The symbols new welds take, if the design says: those of its one standard, else those of its
    /// welds ([`Document::weld_standard`]).
    pub fn weld_standard_in_use(&self) -> Option<&str> {
        let chosen = self.standard_areas().and_then(|areas| areas.weld_symbols.as_ref()?.known());
        chosen.map(|word| word.0).or(self.weld_standard.as_deref())
    }

    /// What the design's choice gives its drawings.
    fn for_drawings(&self) -> Option<Arc<ForDrawings>> {
        let areas = self.standard_areas()?;
        let tolerances = areas.drawing_tolerances.as_ref().and_then(Saved::known).copied();
        let numbers = areas.drawing_numbers.as_ref().and_then(Saved::known).cloned();
        (tolerances.is_some() || numbers.is_some()).then(|| Arc::new(ForDrawings { tolerances, numbers }))
    }

    /// Whether every drawing has what the design's choice says of it.
    pub fn shares_design_standard(&self) -> bool {
        let shared = self.for_drawings();
        self.drawings.iter().all(|drawing| drawing.design_standard == shared)
    }

    /// Give every drawing what the design's choice says of it. A drawing that has it already stays
    /// the one it is.
    pub fn share_design_standard(&mut self) {
        let shared = self.for_drawings();
        for drawing in &mut self.drawings {
            if drawing.design_standard != shared {
                Arc::make_mut(drawing).design_standard = shared.clone();
            }
        }
    }
}

#[cfg(test)]
#[path = "design_standard_tests.rs"]
mod tests;

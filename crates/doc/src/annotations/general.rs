//! The general tolerance of a component (#36553): what a dimension or a face takes when it has no
//! tolerance of its own.
//!
//! - **One for each component** ([`GeneralSpecification`], `annotations.general`), as a component has
//!   one GD&T standard. It holds a table of deviations for dimensions, a surface profile for faces, a
//!   line of text, or several of them.
//! - **Nothing is worked out ahead.** The record holds what was typed. What a dimension takes from it
//!   is asked for each time ([`GeneralSpecification::dimension`]), from its length now, so no saved
//!   value can differ from the design.
//! - **A tolerance of its own always goes first**, and a theoretically exact or an auxiliary dimension
//!   never takes a general one (ISO 129-1 4.1.4 and 4.1.5).
//! - **Sizes, distances and angles are chosen each for itself** ([`Covers`]). ISO 2768:2026 and
//!   ISO 22081:2021 say in their scope that they don't apply to distances, so with one of them named
//!   ([`Edition`]) distances can't be chosen. The dates and scopes are the ones ISO publishes. No table
//!   of a standard comes with SolidCraft.
//! - **Text is text.** "ISO 2768-mK" in [`GeneralSpecification::text`] gives no values.
//! - **Only a surface profile of its own replaces the general one** on a face. Another tolerance on the
//!   face is a requirement beside it.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use solidcraft_geom::gdt::{self, Characteristic, DatumReference, Feature, Standard, Zone};

use super::{Annotations, MAX_PER_PLANE, require};
use crate::display_units::NumberFormat;
use crate::drawing::dimension::check_face;
use crate::drawing::gdt::check_letters;
use crate::model_ref::{ModelFace, Reference, Status};
use crate::tolerance::{GeneralTolerance, Role};
use crate::{Document, Model, Result};

/// The longest text of a general tolerance, in bytes.
pub const MAX_TEXT_BYTES: usize = 256;

/// The general tolerance of one component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneralSpecification {
    pub id: u64,
    /// The component it is for (0 = the design's root), as an annotation plane has one.
    #[serde(default)]
    pub component: u64,
    /// The standard it is given by, where that says what may be covered. None: the company's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standard: Option<Edition>,
    /// The table for dimensions, by ranges: a table by decimal places reads the number a drawing
    /// shows, which the model has none of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sizes: Option<GeneralTolerance>,
    /// What the table applies to, each once in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applies_to: Vec<Covers>,
    /// The surface profile that a face without one of its own takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<GeneralSurface>,
    /// What a person reads beside it, such as "company standard 4711".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// The general surface profile of a component.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneralSurface {
    pub zone: Zone,
    /// Primary, secondary and tertiary, as many as it has: datum features of the component.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datums: Vec<DatumReference>,
    /// The faces it isn't for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub except: Vec<ModelFace>,
}

/// A kind of dimension a table can apply to. A size is of one feature, such as a hole's diameter or
/// the width between two opposite faces; a distance is any other length, such as the one between two
/// holes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Covers {
    Sizes,
    Distances,
    Angles,
}

/// A standard a general tolerance can name, with its date: what one covers changed between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edition {
    /// Withdrawn. For linear and angular dimensions without a tolerance of their own.
    #[serde(rename = "iso2768_1_1989")]
    Iso2768Part1Of1989,
    /// For linear sizes from 0.5 mm to 4000 mm and angular sizes, not for distances.
    #[serde(rename = "iso2768_2026")]
    Iso2768Of2026,
    /// For sizes, not for any other dimension.
    #[serde(rename = "iso22081_2021")]
    Iso22081Of2021,
}

impl Edition {
    pub const ALL: [Self; 3] = [Self::Iso2768Part1Of1989, Self::Iso2768Of2026, Self::Iso22081Of2021];

    /// Its designation, as a drawing names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Iso2768Part1Of1989 => "ISO 2768-1:1989",
            Self::Iso2768Of2026 => "ISO 2768:2026",
            Self::Iso22081Of2021 => "ISO 22081:2021",
        }
    }

    /// Whether its scope takes in `covers`.
    pub fn allows(self, covers: Covers) -> bool {
        covers != Covers::Distances || self == Self::Iso2768Part1Of1989
    }

    /// Whether its scope takes in angular sizes only, so an angle between two directions is outside.
    pub fn only_sizes(self) -> bool {
        self != Self::Iso2768Part1Of1989
    }

    /// The linear sizes its scope takes in, mm: the smallest and the largest.
    pub fn lengths_mm(self) -> Option<(f64, f64)> {
        (self == Self::Iso2768Of2026).then_some((0.5, 4000.0))
    }
}

/// What a dimension is, as far as the general tolerance has to know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// Its value now, mm or radians; none while it can't be measured.
    pub nominal: Option<f64>,
    /// None for a length that can't be told to be a size or a distance.
    pub covers: Option<Covers>,
    pub role: Role,
    /// Whether it has a tolerance or a fit of its own.
    pub toleranced: bool,
}

/// Which tolerance holds for a dimension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Applies {
    /// Its own.
    Own,
    /// None: the dimension is theoretically exact.
    Exact,
    /// None: the dimension is auxiliary.
    Auxiliary,
    /// The general one: ± mm or radians.
    General(f64),
    /// None, though it needs one.
    Nothing(NotCovered),
    /// It can't be told.
    Unchecked(Unknown),
}

/// Why the general tolerance gives a dimension no value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotCovered {
    /// The component has no general tolerance.
    NoGeneral,
    /// It has no table for dimensions, only a surface profile or a text.
    NoTable,
    /// The table isn't for this kind of dimension.
    NotChosen(Covers),
    /// No range of the table takes in the length (mm).
    NoRange(f64),
    /// The length (mm) is outside the scope of the standard it names.
    OutsideStandard(f64, Edition),
}

/// Why it can't be told which tolerance holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// The dimension can't be measured now.
    NotMeasured,
    /// The table is for sizes or for distances, and it can't be told which of them this is.
    SizeOrDistance,
}

impl GeneralSpecification {
    pub fn covers(&self, covers: Covers) -> bool {
        self.applies_to.contains(&covers)
    }

    /// Which tolerance holds for `dimension`.
    pub fn dimension(&self, dimension: &Measured) -> Applies {
        if let Some(own) = own(dimension) {
            return own;
        }
        let Some(table) = &self.sizes else { return Applies::Nothing(NotCovered::NoTable) };
        let Some(length) = dimension.nominal.map(f64::abs).filter(|length| length.is_finite()) else {
            return Applies::Unchecked(Unknown::NotMeasured);
        };
        let covers = match dimension.covers {
            Some(covers) if self.covers(covers) => covers,
            Some(covers) => return Applies::Nothing(NotCovered::NotChosen(covers)),
            None if self.covers(Covers::Sizes) && self.covers(Covers::Distances) => Covers::Distances,
            None if self.covers(Covers::Sizes) || self.covers(Covers::Distances) => return Applies::Unchecked(Unknown::SizeOrDistance),
            None => return Applies::Nothing(NotCovered::NotChosen(Covers::Sizes)),
        };
        if covers == Covers::Angles {
            return table.of_angle().map_or(Applies::Nothing(NotCovered::NotChosen(covers)), Applies::General);
        }
        if let Some(edition) = self.standard
            && let Some((least, most)) = edition.lengths_mm()
            && (length < least - solidcraft_geom::EPS || length > most + solidcraft_geom::EPS)
        {
            return Applies::Nothing(NotCovered::OutsideStandard(length, edition));
        }
        table.of_length(length).map_or(Applies::Nothing(NotCovered::NoRange(length)), Applies::General)
    }

    /// The general surface profile as [`gdt`] reads a frame.
    pub fn frame(&self, standard: Standard) -> Option<gdt::Frame> {
        self.surface.as_ref().map(|surface| gdt::Frame {
            standard,
            characteristic: Characteristic::SurfaceProfile,
            feature: Feature::Surface,
            zone: surface.zone.clone(),
            tolerance_text: String::new(),
            datums: surface.datums.clone(),
        })
    }

    /// The letters its surface profile names that no datum feature of its component has.
    pub fn missing_datums(&self, annotations: &Annotations) -> Vec<String> {
        let datums = self.surface.iter().flat_map(|surface| &surface.datums);
        datums.filter(|d| annotations.datum_lettered(self.component, &d.identifier).is_none()).map(|d| d.identifier.clone()).collect()
    }

    /// The record's own rules.
    pub fn validate(&self) -> Result<()> {
        require(self.sizes.is_some() || self.surface.is_some() || !self.text.is_empty(), || {
            "a general tolerance has a table for dimensions, a surface profile or a text".into()
        })?;
        require(self.text.len() <= MAX_TEXT_BYTES && !self.text.chars().any(char::is_control), || {
            format!("a general tolerance's text is one line of at most {MAX_TEXT_BYTES} bytes")
        })?;
        match &self.sizes {
            Some(table) => {
                require(matches!(table, GeneralTolerance::ByRange { .. }), || {
                    "a part's general tolerance goes by ranges of length: decimal places are a drawing's".into()
                })?;
                table.validate(&NumberFormat::default())?;
                require(!self.applies_to.is_empty(), || "a general tolerance's table applies to sizes, distances or angles".into())?;
                require(!self.covers(Covers::Angles) || table.of_angle().is_some(), || {
                    "a general tolerance for angles needs the angle's deviation".into()
                })?;
            }
            None => require(self.applies_to.is_empty(), || "a general tolerance without a table applies to no dimensions".into())?,
        }
        require(self.applies_to.windows(2).all(|two| matches!(two, [a, b] if a < b)), || {
            "what a general tolerance applies to is sizes, distances and angles, in this order and each once".into()
        })?;
        if let Some(edition) = self.standard
            && let Some(covers) = self.applies_to.iter().find(|covers| !edition.allows(**covers))
        {
            let covers = if *covers == Covers::Distances { "distances" } else { "this kind of dimension" };
            return Err(crate::DocError::Invalid(format!("{} does not apply to {covers}", edition.name())));
        }
        if let Some(surface) = &self.surface {
            require(surface.zone.value_mm.is_finite() && surface.zone.projected_height_mm.is_none_or(f64::is_finite), || {
                "a general tolerance's surface profile is a finite number".into()
            })?;
            require(surface.datums.len() <= 3, || "a general tolerance names at most three datums".into())?;
            surface.datums.iter().try_for_each(|datum| check_letters(&datum.identifier))?;
            require(surface.except.len() <= MAX_PER_PLANE, || format!("a general tolerance leaves out at most {MAX_PER_PLANE} faces"))?;
            surface.except.iter().try_for_each(check_face)?;
        }
        Ok(())
    }
}

/// Which tolerance holds for `dimension` whatever is general.
fn own(dimension: &Measured) -> Option<Applies> {
    match (dimension.role, dimension.toleranced) {
        (_, true) => Some(Applies::Own),
        (Role::Exact, _) => Some(Applies::Exact),
        (Role::Auxiliary, _) => Some(Applies::Auxiliary),
        (Role::Normal, false) => None,
    }
}

/// `chosen` without repeats, in the order the record keeps.
pub fn in_order(chosen: impl IntoIterator<Item = Covers>) -> Vec<Covers> {
    chosen.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

impl Annotations {
    /// The general tolerance of component `component`.
    pub fn general_of(&self, component: u64) -> Option<&GeneralSpecification> {
        self.general.iter().find(|general| general.component == component)
    }

    /// Which tolerance holds for `dimension` of component `component`: with no general tolerance, its own
    /// or none.
    pub fn dimension_tolerance(&self, component: u64, dimension: &Measured) -> Applies {
        match self.general_of(component) {
            Some(general) => general.dimension(dimension),
            None => own(dimension).unwrap_or(Applies::Nothing(NotCovered::NoGeneral)),
        }
    }

    /// The general tolerances' rules, their ids among `ids`, the other annotations'.
    pub(super) fn validate_general(&self, ids: &mut BTreeSet<u64>) -> Result<()> {
        let mut components = BTreeSet::new();
        for general in &self.general {
            require(general.id != 0 && ids.insert(general.id), || format!("general tolerance {} repeats an id", general.id))?;
            require(components.insert(general.component), || format!("component {} has two general tolerances", general.component))?;
            general.validate()?;
        }
        Ok(())
    }
}

impl Document {
    /// Where `face`, one a general tolerance leaves out, stands with the model now. One that later
    /// features cut in pieces is found: every piece of it is left out.
    pub fn left_out_face_status(&self, model: &Model, face: &ModelFace) -> Status {
        if self.reference_parts(model, Reference::Face(face)).is_empty() { self.annotated_face_status(model, face) } else { Status::Ok }
    }
}

#[cfg(test)]
#[path = "general_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;

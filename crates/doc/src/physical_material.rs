//! Candidate engineering data, separate from assigned density and visual appearance.
//! Validation establishes numerical consistency, not certification or solver support.

use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use crate::{DocError, Result};

/// The most properties a card holds. Thick plate needs more than 32: strengths in three grain
/// directions at two bases, bearing values at two edge distances, and the physical properties.
const MAX_PROPERTIES: usize = 64;
/// The most a schema 1 or 2 reader takes, so a card with more is schema 3.
const MAX_PROPERTIES_BEFORE_VERSION_3: usize = 32;

/// Everything a schema 2 card adds is optional and left out when empty, so a schema 1 card
/// saves the same bytes as before schema 2 existed.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialCard {
    /// 1, or 2 when the card holds anything schema 1 can't (`needed_version`).
    pub schema_version: u32,
    pub designation: String,
    pub family: Family,
    /// Schema 2: free text about the material. Line breaks and tabs are allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Schema 2: the same grade under other names, which search treats as this one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub designations: Vec<String>,
    /// Schema 2: near equivalents, which are not the same grade.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar_to: Vec<String>,
    pub sources: Vec<Source>,
    pub properties: Vec<Property>,
}

/// Design-owned candidate data. Private storage prevents bypassing admission;
/// validation does not certify sources, applicability or analysis capability.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson)]
#[serde(transparent)]
pub struct ValidatedCard(MaterialCard);

impl ValidatedCard {
    pub fn from_value(value: &Value) -> Result<Self> {
        let card = admit_card(value)?;
        card.validate()?;
        Ok(Self(card))
    }

    pub fn card(&self) -> &MaterialCard {
        &self.0
    }
}

impl<'de> Deserialize<'de> for ValidatedCard {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = crate::json_budget::deserialize_bounded_value(deserializer, crate::json_budget::MAX_SMALL_VALUE_BYTES)?;
        Self::from_value(&value).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Wood,
    Polymer,
    Glass,
    Metal,
    Other,
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub title: String,
    pub kind: SourceKind,
    /// A caller's claim, never an approval to redistribute or proof of authenticity.
    pub license: Option<String>,
    pub reference: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    UserSupplied,
    Measurement,
    PublicReference,
    Illustrative,
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub data: PropertyData,
    pub source_id: String,
    #[serde(default)]
    pub conditions: Conditions,
    /// Schema 2: what the value promises.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<Basis>,
}

/// Schema 1's four fields are written even when empty (`null`): their bytes are in library
/// revisions. Schema 2's fields are left out when empty.
#[derive(Clone, Debug, Default, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditions {
    pub temperature_k: Option<f64>,
    /// kg water / kg dry material; unlike wet-basis fraction, may exceed one.
    pub moisture_dry_basis_kg_kg: Option<f64>,
    pub strain_rate_per_s: Option<f64>,
    pub state: Option<String>,
    /// Schema 2: the direction the value was measured in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<Direction>,
    /// Schema 2: the test method as text, such as "ISO 527-2, 1A" or "HBW 10/3000".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// Schema 3: the product form the value holds for, such as sheet or extrusion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_form: Option<ProductForm>,
    /// Schema 3: the thinnest stock the value holds for, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_min_m: Option<f64>,
    /// Schema 3: the thickest stock the value holds for, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_max_m: Option<f64>,
    /// Schema 4: the end of the temperature range the value holds over, from `temperature_k`, such
    /// as a mean thermal expansion's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_max_k: Option<f64>,
    /// Schema 4: the least and greatest outside diameter of round stock or tube, in metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_min_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_max_m: Option<f64>,
    /// Schema 4: the least and greatest cross-section area of the stock, in square metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_min_m2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_max_m2: Option<f64>,
    /// Schema 4: a casting's strength class as its specification names it, such as "2" or "10".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub casting_class: Option<String>,
    /// Schema 4: where in a casting the value holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub casting_location: Option<CastingLocation>,
}

impl Conditions {
    /// The thickness range, open where an end isn't given.
    fn thickness(&self) -> (f64, f64) {
        (self.thickness_min_m.unwrap_or(0.), self.thickness_max_m.unwrap_or(f64::INFINITY))
    }
    /// Schema 4 lets a value repeat when no stock has both thicknesses, or when the test methods
    /// differ, such as two gauge lengths. Ranges may share an end, as "to 0.5" and "over 0.5" do; one
    /// exact thickness given twice is the same thickness, not two that meet.
    fn apart_from(&self, other: &Self) -> bool {
        let ((min, max), (other_min, other_max)) = (self.thickness(), other.thickness());
        let thicknesses_apart = (max <= other_min || other_max <= min) && (min, max) != (other_min, other_max);
        thicknesses_apart || (self.method.is_some() && other.method.is_some() && self.method != other.method)
    }
}

/// Where in a casting a value holds. A drawing designates the critical areas, and the foundry assures
/// a higher strength there than in the other areas.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CastingLocation {
    DesignatedArea,
    OtherArea,
    AnyArea,
}

/// The form a metal was made into. A design value of wrought metal depends on it.
/// `bar` includes rod and rolled shapes, and `tube` includes pipe.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductForm {
    Sheet,
    Plate,
    Bar,
    Wire,
    Tube,
    Extrusion,
    Forging,
    HandForging,
    Casting,
}

/// What a value promises (MatML calls it a qualifier). A and B basis are the 95 % lower
/// confidence bounds on the 1st and 10th percentile.
#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    Minimum,
    Typical,
    Nominal,
    Characteristic,
    ABasis,
    BBasis,
    Maximum,
}

/// The direction a value was measured in: the card's material axes, wood's grain axes, or a
/// printed part's layers (`xy` in the layer, `z` across the layers). Wrought metal's grain
/// directions are `longitudinal` (the direction of rolling or extrusion), and, from schema 3,
/// `long_transverse` (across it, in the width) and `short_transverse` (through the thickness). From
/// schema 4, `transverse` is any direction across the grain, for stock whose source doesn't tell those
/// two apart, and `diagonal` is 45° to the rolling direction, in the plane of the sheet.
#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Axis1,
    Axis2,
    Axis3,
    Longitudinal,
    Radial,
    Tangential,
    Xy,
    Xz,
    Z,
    LongTransverse,
    ShortTransverse,
    Transverse,
    Diagonal,
}

impl Direction {
    fn since_version_3(self) -> bool {
        matches!(self, Self::LongTransverse | Self::ShortTransverse)
    }
    fn since_version_4(self) -> bool {
        matches!(self, Self::Transverse | Self::Diagonal)
    }
}

/// A hardness scale: Brinell (HBW), Vickers (HV), Rockwell B and C (HRB, HRC), Shore A and D.
#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardnessScale {
    Brinell,
    Vickers,
    RockwellB,
    RockwellC,
    ShoreA,
    ShoreD,
}

#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialAxes {
    Material123,
    WoodLrt,
}

/// One property's value, in SI units. The kinds from `ElongationBreak` on are schema 2:
/// - `ElongationBreak`: strain at break as a ratio (0.58 is 58 %).
/// - `ProofStress`: a fastener's stress under its proof load (ISO 898-1 Sp). Rp0.2 is `YieldStrength`.
/// - `Hardness`: a hardness number on its scale.
/// - `HeatDeflection`: heat deflection temperature (ISO 75), with its test stress when it is known.
/// - `FlexuralStrength` and `FlexuralModulus`: ISO 178 values.
/// - `TensileModulus`: Young's modulus from a tensile test in one direction, as printed parts'
///   sheets give it. `Elasticity` stays the complete stiffness.
///
/// The kinds from `CompressiveYieldStrength` on are schema 3:
/// - `CompressiveYieldStrength`: the compressive stress at 0.2 % offset (Fcy). `CompressiveStrength`
///   is the ultimate.
/// - `BearingUltimateStrength` and `BearingYieldStrength`: a pin bearing on the edge of a hole (Fbru,
///   Fbry), at the ratio of the hole centre's distance from the edge to the hole's diameter (e/D).
/// - `CompressionModulus`: Young's modulus in compression (Ec), when it differs from the tensile one.
/// - `ShearModulus`: a measured or printed shear modulus (G). An isotropic `Elasticity` stays the
///   complete stiffness: its own G follows from E and Poisson's ratio, and may differ a little.
///
/// The kinds from `ReductionOfArea` on are schema 4:
/// - `ReductionOfArea`: the loss of cross-section where a tensile specimen broke, as a ratio (RA).
/// - `PoissonRatio`: Poisson's ratio alone, for a source that gives Young's modulus by direction.
///   `Elasticity` stays the complete stiffness.
/// - `SecondaryModulus` and `SecondaryCompressionModulus`: the lower modulus of clad sheet once its
///   cladding has yielded. `Elasticity` and `CompressionModulus` hold the first, primary one.
#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PropertyData {
    Density { kg_m3: f64 },
    Elasticity { model: Elasticity },
    TensileStrength { pa: f64 },
    CompressiveStrength { pa: f64 },
    YieldStrength { pa: f64 },
    ShearStrength { pa: f64 },
    ThermalConductivity { w_m_k: [f64; 3], axes: MaterialAxes },
    ThermalExpansion { per_k: [f64; 3], axes: MaterialAxes },
    SpecificHeat { j_kg_k: f64 },
    ElongationBreak { ratio: f64 },
    ProofStress { pa: f64 },
    Hardness { scale: HardnessScale, value: f64 },
    HeatDeflection { k: f64, load_pa: Option<f64> },
    FlexuralStrength { pa: f64 },
    FlexuralModulus { pa: f64 },
    TensileModulus { pa: f64 },
    CompressiveYieldStrength { pa: f64 },
    BearingUltimateStrength { pa: f64, edge_distance_ratio: f64 },
    BearingYieldStrength { pa: f64, edge_distance_ratio: f64 },
    CompressionModulus { pa: f64 },
    ShearModulus { pa: f64 },
    ReductionOfArea { ratio: f64 },
    PoissonRatio { ratio: f64 },
    SecondaryModulus { pa: f64 },
    SecondaryCompressionModulus { pa: f64 },
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(tag = "symmetry", rename_all = "snake_case", deny_unknown_fields)]
pub enum Elasticity {
    Isotropic {
        young_modulus_pa: f64,
        poisson_ratio: f64,
    },
    /// E1,E2,E3; G12,G23,G31; nu12,nu23,nu31, with nu_ij = -eps_j/eps_i
    /// under uniaxial stress in i. Reciprocal ratios follow nu_ij/Ei = nu_ji/Ej.
    Orthotropic {
        axes: MaterialAxes,
        young_moduli_pa: [f64; 3],
        shear_moduli_pa: [f64; 3],
        poisson_ratios: [f64; 3],
    },
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct IsotropicModuli {
    pub shear_pa: f64,
    pub bulk_pa: f64,
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
pub struct Validation {
    pub schema_version: u32,
    pub property_kinds: Vec<String>,
    pub isotropic_moduli: Option<IsotropicModuli>,
    pub unspecified_conditions: Vec<String>,
    /// Property label -> absent condition fields under the existing family policy.
    /// Empty when reading an older report that did not include this detail.
    #[serde(default)]
    pub missing_condition_fields: BTreeMap<String, Vec<String>>,
    /// The labels of properties that don't say their basis. Empty in an older report.
    #[serde(default)]
    pub unspecified_basis: Vec<String>,
    pub source_review_required: Vec<String>,
    pub analysis_solver_available: bool,
    pub rendering_properties_available: bool,
}

fn invalid(message: impl Into<String>) -> DocError {
    DocError::Invalid(message.into())
}
fn text(value: &str, limit: usize, field: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(char::is_control) {
        return Err(invalid(format!("{field}: expected nonempty text of at most {limit} UTF-8 bytes without controls")));
    }
    Ok(())
}
/// Like `text`, but line breaks and tabs are allowed: a description is written in paragraphs.
fn prose(value: &str, limit: usize, field: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > limit || value.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
        return Err(invalid(format!(
            "{field}: expected nonempty text of at most {limit} UTF-8 bytes without controls other than line breaks and tabs"
        )));
    }
    Ok(())
}
/// The name a value of one of the card's enums is saved under, such as `shore_a`.
pub fn schema_id(value: &impl Serialize) -> String {
    crate::json_layout::to_value(value).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}
fn number(value: f64, low: f64, high: f64, field: &str) -> Result<()> {
    if !value.is_finite() || value < low || value > high {
        return Err(invalid(format!("{field}: expected a finite value in [{low}, {high}]")));
    }
    Ok(())
}
fn positive(value: f64, high: f64, field: &str) -> Result<()> {
    number(value, 0., high, field)?;
    if value == 0. {
        return Err(invalid(format!("{field}: must be positive")));
    }
    Ok(())
}

impl Elasticity {
    pub fn validate(&self) -> Result<Option<IsotropicModuli>> {
        match self {
            Self::Isotropic { young_modulus_pa: e, poisson_ratio: nu } => {
                positive(*e, 1e15, "young_modulus_pa")?;
                if !e.recip().is_finite() {
                    return Err(invalid("young_modulus_pa produces unrepresentable compliance"));
                }
                if !nu.is_finite() || *nu <= -1. || *nu >= 0.5 {
                    return Err(invalid("poisson_ratio: isotropic stability requires -1 < nu < 0.5"));
                }
                let result = IsotropicModuli { shear_pa: e / (2. * (1. + nu)), bulk_pa: e / (3. * (1. - 2. * nu)) };
                if !result.shear_pa.is_finite()
                    || !result.bulk_pa.is_finite()
                    || result.shear_pa <= 0.
                    || result.bulk_pa <= 0.
                    || !result.shear_pa.recip().is_finite()
                    || !result.bulk_pa.recip().is_finite()
                {
                    return Err(invalid("elastic moduli exceed numeric limits"));
                }
                Ok(Some(result))
            }
            Self::Orthotropic { young_moduli_pa: e, shear_moduli_pa: g, poisson_ratios: nu, .. } => {
                for value in e.iter().chain(g) {
                    positive(*value, 1e15, "orthotropic modulus_pa")?;
                    if !value.recip().is_finite() {
                        return Err(invalid("orthotropic modulus produces unrepresentable compliance"));
                    }
                }
                for value in nu {
                    number(*value, -1e6, 1e6, "orthotropic poisson_ratio")?;
                }
                // Diagonal scaling of the reciprocal, symmetric normal compliance
                // gives unit diagonal and these off-diagonal entries. Sylvester's
                // criterion proves positive definiteness without dimensional cutoffs.
                let [e1, e2, e3] = *e;
                let [n12, n23, n31] = *nu;
                let [a, b, c] = [-n12 * (e2.sqrt() / e1.sqrt()), -n23 * (e3.sqrt() / e2.sqrt()), -n31 * (e1.sqrt() / e3.sqrt())];
                let determinant = 1. + 2. * a * b * c - a * a - b * b - c * c;
                if ![a, b, c, determinant].iter().all(|v| v.is_finite()) || 1. - a * a <= 0. || determinant <= 0. {
                    return Err(invalid("orthotropic compliance must be finite and positive definite"));
                }
                Ok(None)
            }
        }
    }
}

impl PropertyData {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Density { .. } => "density",
            Self::Elasticity { .. } => "elasticity",
            Self::TensileStrength { .. } => "tensile_strength",
            Self::CompressiveStrength { .. } => "compressive_strength",
            Self::YieldStrength { .. } => "yield_strength",
            Self::ShearStrength { .. } => "shear_strength",
            Self::ThermalConductivity { .. } => "thermal_conductivity",
            Self::ThermalExpansion { .. } => "thermal_expansion",
            Self::SpecificHeat { .. } => "specific_heat",
            Self::ElongationBreak { .. } => "elongation_break",
            Self::ProofStress { .. } => "proof_stress",
            Self::Hardness { .. } => "hardness",
            Self::HeatDeflection { .. } => "heat_deflection",
            Self::FlexuralStrength { .. } => "flexural_strength",
            Self::FlexuralModulus { .. } => "flexural_modulus",
            Self::TensileModulus { .. } => "tensile_modulus",
            Self::CompressiveYieldStrength { .. } => "compressive_yield_strength",
            Self::BearingUltimateStrength { .. } => "bearing_ultimate_strength",
            Self::BearingYieldStrength { .. } => "bearing_yield_strength",
            Self::CompressionModulus { .. } => "compression_modulus",
            Self::ShearModulus { .. } => "shear_modulus",
            Self::ReductionOfArea { .. } => "reduction_of_area",
            Self::PoissonRatio { .. } => "poisson_ratio",
            Self::SecondaryModulus { .. } => "secondary_modulus",
            Self::SecondaryCompressionModulus { .. } => "secondary_compression_modulus",
        }
    }
    /// A kind card schema 3 doesn't have.
    fn since_version_4(&self) -> bool {
        matches!(
            self,
            Self::ReductionOfArea { .. } | Self::PoissonRatio { .. } | Self::SecondaryModulus { .. } | Self::SecondaryCompressionModulus { .. }
        )
    }
    /// A kind card schema 2 doesn't have.
    fn since_version_3(&self) -> bool {
        matches!(
            self,
            Self::CompressiveYieldStrength { .. }
                | Self::BearingUltimateStrength { .. }
                | Self::BearingYieldStrength { .. }
                | Self::CompressionModulus { .. }
                | Self::ShearModulus { .. }
        )
    }
    /// A kind card schema 1 doesn't have.
    fn since_version_2(&self) -> bool {
        matches!(
            self,
            Self::ElongationBreak { .. }
                | Self::ProofStress { .. }
                | Self::Hardness { .. }
                | Self::HeatDeflection { .. }
                | Self::FlexuralStrength { .. }
                | Self::FlexuralModulus { .. }
                | Self::TensileModulus { .. }
        )
    }
    /// A kind a card holds once. Elasticity and the thermal values carry their own axes, and
    /// one density keeps the density comparison unambiguous.
    fn single(&self) -> bool {
        matches!(
            self,
            Self::Density { .. }
                | Self::Elasticity { .. }
                | Self::ThermalConductivity { .. }
                | Self::ThermalExpansion { .. }
                | Self::SpecificHeat { .. }
        )
    }
    /// A test value that can differ with the direction it was measured in.
    fn takes_direction(&self) -> bool {
        !self.single() && !matches!(self, Self::HeatDeflection { .. })
    }
    fn validate(&self) -> Result<Option<IsotropicModuli>> {
        match self {
            Self::Density { kg_m3 } => positive(*kg_m3, 1e6, "density.kg_m3")?,
            Self::Elasticity { model } => return model.validate(),
            Self::TensileStrength { pa }
            | Self::CompressiveStrength { pa }
            | Self::YieldStrength { pa }
            | Self::ShearStrength { pa }
            | Self::ProofStress { pa }
            | Self::FlexuralStrength { pa }
            | Self::FlexuralModulus { pa }
            | Self::TensileModulus { pa }
            | Self::CompressiveYieldStrength { pa }
            | Self::CompressionModulus { pa }
            | Self::ShearModulus { pa }
            | Self::SecondaryModulus { pa }
            | Self::SecondaryCompressionModulus { pa } => positive(*pa, 1e15, self.kind())?,
            Self::ReductionOfArea { ratio } => positive(*ratio, 1., "reduction_of_area.ratio")?,
            // The bound an orthotropic stiffness keeps: a laminate's ratio can pass 0.5.
            Self::PoissonRatio { ratio } => number(*ratio, -1e6, 1e6, "poisson_ratio.ratio")?,
            Self::BearingUltimateStrength { pa, edge_distance_ratio } | Self::BearingYieldStrength { pa, edge_distance_ratio } => {
                positive(*pa, 1e15, self.kind())?;
                positive(*edge_distance_ratio, 100., "edge_distance_ratio")?;
            }
            Self::ElongationBreak { ratio } => positive(*ratio, 100., "elongation_break.ratio")?,
            // Brinell and Vickers numbers start above zero; Rockwell B runs to 130 by its definition.
            Self::Hardness { scale, value } => match scale {
                HardnessScale::Brinell | HardnessScale::Vickers => positive(*value, 1e5, "hardness.value")?,
                HardnessScale::RockwellB => number(*value, 0., 130., "hardness.value")?,
                HardnessScale::RockwellC | HardnessScale::ShoreA | HardnessScale::ShoreD => number(*value, 0., 100., "hardness.value")?,
            },
            Self::HeatDeflection { k, load_pa } => {
                positive(*k, 20000., "heat_deflection.k")?;
                if let Some(load) = load_pa {
                    positive(*load, 1e9, "heat_deflection.load_pa")?;
                }
            }
            Self::ThermalConductivity { w_m_k, .. } => {
                for k in w_m_k {
                    positive(*k, 1e9, "thermal_conductivity.w_m_k")?;
                }
            }
            Self::ThermalExpansion { per_k, .. } => {
                for a in per_k {
                    number(*a, -1., 1., "thermal_expansion.per_k")?;
                }
            }
            Self::SpecificHeat { j_kg_k } => positive(*j_kg_k, 1e9, "specific_heat.j_kg_k")?,
        }
        Ok(None)
    }
}

impl Property {
    /// The property's name in reports: its kind, then what tells its repeats apart, such as
    /// `tensile_strength:z`, `hardness:shore_a`, `yield_strength:minimum` or
    /// `bearing_yield_strength:e_d_1.5`. A schema 1 property's label is its kind. Two properties of a
    /// card share it only when their thickness or test method tells them apart (`MaterialCard::labels`).
    pub fn label(&self) -> String {
        let mut parts = vec![self.data.kind().to_string()];
        match &self.data {
            PropertyData::Hardness { scale, .. } => parts.push(schema_id(scale)),
            PropertyData::HeatDeflection { load_pa: Some(load), .. } => parts.push(format!("{load}_pa")),
            PropertyData::BearingUltimateStrength { edge_distance_ratio, .. } | PropertyData::BearingYieldStrength { edge_distance_ratio, .. } => {
                parts.push(format!("e_d_{edge_distance_ratio}"))
            }
            _ => {}
        }
        parts.extend(self.conditions.direction.map(|d| schema_id(&d)));
        parts.extend(self.basis.map(|b| schema_id(&b)));
        parts.join(":")
    }
}

impl MaterialCard {
    /// The oldest card schema that holds this card. A reader never rewrites a card's version, so
    /// a card's bytes, and the revisions and fingerprints made from them, never move under it.
    pub fn needed_version(&self) -> u32 {
        if self.version_4_use().is_some() {
            4
        } else if self.version_3_use().is_some() {
            3
        } else if self.version_2_use().is_some() {
            2
        } else {
            1
        }
    }

    /// Every property's own label, in the card's order: [`Property::label`], and for values that share
    /// it, the thickness in metres and the test method they hold for, such as
    /// `elongation_break:minimum:t_0.0005-0.001`. No two properties of a valid card have the same one.
    pub fn labels(&self) -> Vec<String> {
        let shared: Vec<String> = self.properties.iter().map(Property::label).collect();
        let own = |(property, label): (&Property, &String)| {
            let mut parts = vec![label.clone()];
            if shared.iter().filter(|other| *other == label).count() > 1 {
                let c = &property.conditions;
                if c.thickness_min_m.is_some() || c.thickness_max_m.is_some() {
                    let end = |t: Option<f64>| t.map(|t| t.to_string()).unwrap_or_default();
                    parts.push(format!("t_{}-{}", end(c.thickness_min_m), end(c.thickness_max_m)));
                }
                parts.extend(c.method.as_ref().map(|method| format!("method_{method}")));
            }
            parts.join(":")
        };
        self.properties.iter().zip(&shared).map(own).collect()
    }

    /// The first thing the card holds that schema 3 can't.
    fn version_4_use(&self) -> Option<&'static str> {
        let new = self.properties.iter().find_map(|property| {
            let c = &property.conditions;
            if property.data.since_version_4() {
                return Some(property.data.kind());
            }
            [
                (c.direction.is_some_and(Direction::since_version_4), "a transverse or diagonal direction"),
                (c.temperature_max_k.is_some(), "a temperature range"),
                (c.diameter_min_m.is_some() || c.diameter_max_m.is_some(), "a diameter range"),
                (c.area_min_m2.is_some() || c.area_max_m2.is_some(), "a cross-section area range"),
                (c.casting_class.is_some(), "a casting class"),
                (c.casting_location.is_some(), "a casting location"),
            ]
            .into_iter()
            .find_map(|(used, what)| used.then_some(what))
        });
        let repeats = || {
            let labels: Vec<String> = self.properties.iter().map(Property::label).collect();
            self.properties.iter().zip(&labels).enumerate().any(|(i, (property, label))| {
                let earlier = self.properties.iter().zip(&labels).take(i);
                !property.data.single() && earlier.filter(|(_, l)| *l == label).any(|(p, _)| p.conditions.apart_from(&property.conditions))
            })
        };
        new.or_else(|| repeats().then_some("a value that repeats by its thickness or test method"))
    }

    /// The first thing the card holds that schema 2 can't.
    fn version_3_use(&self) -> Option<&'static str> {
        if self.properties.len() > MAX_PROPERTIES_BEFORE_VERSION_3 {
            return Some("more than 32 properties");
        }
        self.properties.iter().find_map(|property| {
            let c = &property.conditions;
            if property.data.since_version_3() {
                Some(property.data.kind())
            } else if c.direction.is_some_and(Direction::since_version_3) {
                Some("a grain direction across the rolling direction")
            } else if c.product_form.is_some() {
                Some("a product form")
            } else if c.thickness_min_m.is_some() || c.thickness_max_m.is_some() {
                Some("a thickness range")
            } else {
                None
            }
        })
    }

    /// The first thing the card holds that schema 1 can't. Repeats and more than 16 properties
    /// need no check of their own: schema 1's nine kinds can only repeat by a direction or a
    /// basis, and the labels refuse any other repeat.
    fn version_2_use(&self) -> Option<&'static str> {
        for property in &self.properties {
            if property.data.since_version_2() {
                return Some(property.data.kind());
            }
            for (used, what) in [
                (property.basis.is_some(), "a basis"),
                (property.conditions.direction.is_some(), "a direction"),
                (property.conditions.method.is_some(), "a test method"),
            ] {
                if used {
                    return Some(what);
                }
            }
        }
        [
            (self.description.is_some(), "a description"),
            (!self.designations.is_empty(), "other designations"),
            (!self.similar_to.is_empty(), "similar designations"),
        ]
        .into_iter()
        .find_map(|(used, what)| used.then_some(what))
    }

    pub fn validate(&self) -> Result<Validation> {
        let (version, needed) = (self.schema_version, self.needed_version());
        if !(1..=4).contains(&version) {
            return Err(invalid("unsupported material card schema_version (expected 1, 2, 3 or 4)"));
        }
        if version < needed {
            let what = match needed {
                4 => self.version_4_use(),
                3 => self.version_3_use(),
                _ => self.version_2_use(),
            };
            return Err(invalid(format!("material card uses {}: use schema_version {needed}", what.unwrap_or("newer data"))));
        }
        if version > needed {
            return Err(invalid(format!("material card fits schema_version {needed}: use schema_version {needed}")));
        }
        text(&self.designation, 256, "designation")?;
        if self.sources.len() > 32 || self.properties.len() > MAX_PROPERTIES {
            return Err(invalid(format!("material card exceeds 32 sources or {MAX_PROPERTIES} properties")));
        }
        if let Some(description) = &self.description {
            prose(description, 4096, "description")?;
        }
        for (list, field) in [(&self.designations, "designations"), (&self.similar_to, "similar_to")] {
            if list.len() > 32 {
                return Err(invalid(format!("{field}: at most 32 designations")));
            }
            for designation in list {
                text(designation, 128, field)?;
            }
        }
        let mut sources = BTreeSet::new();
        for source in &self.sources {
            text(&source.id, 128, "source.id")?;
            text(&source.title, 256, "source.title")?;
            if let Some(value) = &source.license {
                text(value, 512, "source.license")?;
            }
            if let Some(value) = &source.reference {
                text(value, 2048, "source.reference")?;
            }
            if !sources.insert(source.id.clone()) {
                return Err(invalid("duplicate source id"));
            }
        }
        let mut kinds = BTreeSet::new();
        let own_labels = self.labels();
        // Each shared label with the conditions of the values that have it.
        let mut labels: BTreeMap<String, Vec<&Conditions>> = BTreeMap::new();
        let mut used_sources = BTreeSet::new();
        let mut unspecified = Vec::new();
        let mut missing_condition_fields = BTreeMap::new();
        let mut unspecified_basis = Vec::new();
        let mut isotropic_moduli = None;
        for (property, label) in self.properties.iter().zip(own_labels) {
            let kind = property.data.kind();
            if !kinds.insert(kind.to_string()) && property.data.single() {
                return Err(invalid(format!("duplicate property kind: {kind} (a card holds one)")));
            }
            let conditions = &property.conditions;
            let shared = property.label();
            let others = labels.entry(shared.clone()).or_default();
            let clash = others.iter().find(|other| !conditions.apart_from(other)).map(|other| other.temperature_k);
            others.push(conditions);
            if let Some(other) = clash {
                let label = shared;
                return Err(invalid(if other == conditions.temperature_k {
                    format!(
                        "two {label} values: repeats need another direction, basis, hardness scale, test load, edge distance or test method, or a thickness range apart"
                    )
                } else {
                    format!("two {label} values at other temperatures: temperature tables come later")
                }));
            }
            if conditions.direction.is_some() && !property.data.takes_direction() {
                return Err(invalid(format!("{label}: {kind} takes no direction")));
            }
            if !sources.contains(&property.source_id) {
                return Err(invalid(format!("{label}: unknown source_id")));
            }
            used_sources.insert(property.source_id.clone());
            if let Some(method) = &conditions.method {
                text(method, 256, "conditions.method")?;
            }
            if property.basis.is_none() {
                unspecified_basis.push(label.clone());
            }
            if let Some(t) = conditions.temperature_k {
                positive(t, 20000., "temperature_k")?;
            }
            if let Some(max) = conditions.temperature_max_k {
                positive(max, 20000., "temperature_max_k")?;
                if conditions.temperature_k.is_none_or(|min| min > max) {
                    return Err(invalid(format!("{label}: temperature_max_k needs a temperature_k at or below it")));
                }
            }
            if let Some(m) = conditions.moisture_dry_basis_kg_kg {
                number(m, 0., 1e6, "moisture_dry_basis_kg_kg")?;
            }
            if let Some(r) = conditions.strain_rate_per_s {
                positive(r, 1e12, "strain_rate_per_s")?;
            }
            if let Some(state) = &conditions.state {
                text(state, 1024, "conditions.state")?;
            }
            for (min, max, high, least, most) in [
                (conditions.thickness_min_m, conditions.thickness_max_m, 10., "thickness_min_m", "thickness_max_m"),
                (conditions.diameter_min_m, conditions.diameter_max_m, 10., "diameter_min_m", "diameter_max_m"),
                (conditions.area_min_m2, conditions.area_max_m2, 100., "area_min_m2", "area_max_m2"),
            ] {
                for (end, field) in [(min, least), (max, most)] {
                    if let Some(end) = end {
                        positive(end, high, field)?;
                    }
                }
                if let (Some(min), Some(max)) = (min, max)
                    && min > max
                {
                    return Err(invalid(format!("{label}: {least} is above {most}")));
                }
            }
            if let Some(class) = &conditions.casting_class {
                text(class, 64, "conditions.casting_class")?;
            }
            if (conditions.casting_class.is_some() || conditions.casting_location.is_some())
                && conditions.product_form.is_some_and(|form| form != ProductForm::Casting)
            {
                return Err(invalid(format!("{label}: a casting class or location needs the product form casting")));
            }
            let mut missing = Vec::new();
            for (absent, field) in [
                (conditions.temperature_k.is_none(), "temperature_k"),
                (conditions.state.is_none(), "state"),
                (self.family == Family::Wood && conditions.moisture_dry_basis_kg_kg.is_none(), "moisture_dry_basis_kg_kg"),
                (self.family == Family::Polymer && conditions.strain_rate_per_s.is_none(), "strain_rate_per_s"),
                (matches!(property.data, PropertyData::HeatDeflection { load_pa: None, .. }), "load_pa"),
            ] {
                if absent {
                    missing.push(field.to_string());
                }
            }
            if !missing.is_empty() {
                unspecified.push(label.clone());
                missing_condition_fields.insert(label, missing);
            }
            if let Some(moduli) = property.data.validate()? {
                isotropic_moduli = Some(moduli);
            }
        }
        Ok(Validation {
            schema_version: self.schema_version,
            property_kinds: kinds.into_iter().collect(),
            isotropic_moduli,
            unspecified_conditions: unspecified,
            missing_condition_fields,
            unspecified_basis,
            source_review_required: used_sources.into_iter().collect(),
            analysis_solver_available: false,
            rendering_properties_available: false,
        })
    }
}

/// Bound JSON traversal before cloning/deserializing it. Metadata and numeric
/// bounds are admission limits, not claims about a real material's valid range.
pub fn validate_card(value: &Value) -> Result<Validation> {
    admit_card(value)?.validate()
}

/// Bound and deserialize a candidate before cloning it. Semantic checks belong
/// to `validate` or the derived query; this alone does not validate the numbers.
pub fn admit_card(value: &Value) -> Result<MaterialCard> {
    let mut pending = vec![(value, 0usize)];
    let (mut nodes, mut bytes) = (0usize, 0usize);
    while let Some((value, depth)) = pending.pop() {
        nodes += 1;
        bytes += 32;
        if nodes > 2048 || depth > 12 {
            return Err(invalid("material card exceeds JSON node/depth budget"));
        }
        match value {
            Value::String(s) => {
                if s.len() > 256 * 1024 {
                    return Err(invalid("material card string exceeds admission budget"));
                }
                bytes += s.len();
            }
            Value::Array(a) => {
                if a.len() > MAX_PROPERTIES {
                    return Err(invalid(format!("material card array exceeds {MAX_PROPERTIES} entries")));
                }
                pending.extend(a.iter().map(|v| (v, depth + 1)));
            }
            Value::Object(o) => {
                if o.len() > 32 {
                    return Err(invalid("material card object exceeds 32 fields"));
                }
                for (key, v) in o {
                    if key.len() > 256 * 1024 {
                        return Err(invalid("material card key exceeds admission budget"));
                    }
                    bytes += key.len();
                    pending.push((v, depth + 1));
                }
            }
            _ => {}
        }
        if bytes > 256 * 1024 {
            return Err(invalid("material card exceeds 256 KiB admission budget"));
        }
    }
    let card: MaterialCard = serde_json::from_value(value.clone()).map_err(|e| invalid(format!("material card: {e}")))?;
    Ok(card)
}

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson)]
pub struct DirectionalModulus {
    pub direction: [f64; 3],
    pub axes: Option<MaterialAxes>,
    pub young_modulus_pa: f64,
    pub validation: Validation,
}

impl MaterialCard {
    /// Uniaxial small-strain modulus in the supplied material-local direction.
    /// This is a constitutive query, not a body load case or structural solver.
    pub fn directional_modulus(&self, direction: [f64; 3]) -> Result<DirectionalModulus> {
        let validation = self.validate()?;
        if !direction.iter().all(|x| x.is_finite()) {
            return Err(invalid("direction: expected three finite components"));
        }
        let scale = direction.iter().fold(0.0_f64, |a, x| a.max(x.abs()));
        if scale == 0. {
            return Err(invalid("direction: must be nonzero"));
        }
        let scaled = direction.map(|x| x / scale);
        let length = scaled.iter().map(|x| x * x).sum::<f64>().sqrt();
        let direction = scaled.map(|x| x / length);
        let model = self
            .properties
            .iter()
            .find_map(|p| match &p.data {
                PropertyData::Elasticity { model } => Some(model),
                _ => None,
            })
            .ok_or_else(|| invalid("elasticity is unspecified"))?;
        let (axes, modulus) = match model {
            Elasticity::Isotropic { young_modulus_pa, .. } => (None, *young_modulus_pa),
            Elasticity::Orthotropic { axes, young_moduli_pa, shear_moduli_pa, poisson_ratios } => {
                let [x, y, z] = direction;
                let [e1, e2, e3] = *young_moduli_pa;
                let [g12, g23, g31] = *shear_moduli_pa;
                let [n12, n23, n31] = *poisson_ratios;
                let [a, b, c] = [-n12 * (e2.sqrt() / e1.sqrt()), -n23 * (e3.sqrt() / e2.sqrt()), -n31 * (e1.sqrt() / e3.sqrt())];
                let minor = 1. - a * a;
                let determinant = 1. + 2. * a * b * c - a * a - b * b - c * c;
                // Cholesky of the scaled normal compliance: evaluate the energy
                // as sums of squares instead of cancelling positive/negative terms.
                let l22 = minor.sqrt();
                let l32 = (b - a * c) / l22;
                let l33 = (determinant / minor).sqrt();
                let [u, v, w] = [x * x / e1.sqrt(), y * y / e2.sqrt(), z * z / e3.sqrt()];
                let terms = [u + a * v + c * w, l22 * v + l32 * w, l33 * w];
                let compliance =
                    terms.iter().map(|t| t * t).sum::<f64>() + (x * y).det_powi(2) / g12 + (y * z).det_powi(2) / g23 + (z * x).det_powi(2) / g31;
                if !compliance.is_finite() || compliance <= 0. {
                    return Err(invalid("directional compliance is unrepresentable"));
                }
                (Some(*axes), compliance.recip())
            }
        };
        if !modulus.is_finite() || modulus <= 0. {
            return Err(invalid("directional modulus is unrepresentable"));
        }
        Ok(DirectionalModulus { direction, axes, young_modulus_pa: modulus, validation })
    }
}

#[cfg(test)]
#[path = "physical_material_tests.rs"]
mod tests;

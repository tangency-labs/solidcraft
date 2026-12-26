//! From SolidCraft's document and kernel to the snapshot's types: the one place both meet.

mod body;
mod features;

pub(crate) use body::body;
pub(crate) use features::features;

use solidcraft_doc::Document;
use solidcraft_doc::expr::{Kind, unit_info};
use solidcraft_doc::physical_material::{self as pm, PropertyData, ValidatedCard};

use crate::schema::{
    Conditions, Elasticity, Grams, Material, MaterialAxes, MaterialName, MaterialProperty, Mm, Mm2, Mm3, Parameter, ParameterName, ParameterSource,
    ParameterValue, Property, Quantity, Radians,
};

/// What is left of the snapshot's face, triangle and control point limits.
pub(crate) struct Budget {
    pub(crate) faces: usize,
    pub(crate) triangles: usize,
    pub(crate) control_points: usize,
}

/// A value of `kind` in its canonical unit (mm, radians, grams, mm³, mm²) as a quantity.
pub(crate) fn quantity(kind: Kind, v: f64) -> Quantity {
    match kind {
        Kind::Length => Quantity::Length(Mm(v)),
        Kind::Angle => Quantity::Angle(Radians(v)),
        Kind::Unitless => Quantity::Number(v),
        Kind::Mass => Quantity::Mass(Grams(v)),
        Kind::Volume => Quantity::Volume(Mm3(v)),
        Kind::Area => Quantity::Area(Mm2(v)),
    }
}

pub(crate) fn parameters(doc: &Document) -> Vec<Parameter> {
    doc.param_rows()
        .into_iter()
        .map(|r| {
            let value = if let Some(text) = r.text {
                ParameterValue::Text(text)
            } else if solidcraft_doc::text_params::is_text_unit(&r.unit) {
                ParameterValue::Text(r.expression.clone())
            } else {
                // The table's value is in its kind's canonical unit (mm, grams, mm³, mm²) whatever
                // unit the row shows, except that an angle is in degrees; the snapshot's is radians.
                match (r.value.filter(|v| v.is_finite()), unit_info(&r.unit)) {
                    (Some(v), Some((Kind::Angle, _))) => ParameterValue::Quantity(quantity(Kind::Angle, v.to_radians())),
                    (Some(v), Some((kind, _))) => ParameterValue::Quantity(quantity(kind, v)),
                    _ => ParameterValue::Invalid,
                }
            };
            let source = match r.source {
                "user" => ParameterSource::User,
                "sketch" => ParameterSource::Sketch,
                "feature" => ParameterSource::Feature,
                _ => ParameterSource::Other,
            };
            Parameter { name: ParameterName(r.name), expression: r.expression, value, display_unit: r.unit, source, comment: r.comment }
        })
        .collect()
}

/// A material by name: its density and, for a design material with a card, its engineering data.
pub(crate) fn material(doc: &Document, name: &str) -> Material {
    // g/cm³ to kg/m³.
    let density_kg_m3 = doc.material_density(name).map(|d| d * 1000.0);
    let properties = doc.user_material(name).and_then(|m| m.physical_card.as_ref()).map(card_properties).unwrap_or_default();
    Material { name: MaterialName(name.to_string()), density_kg_m3, properties }
}

fn axes(a: pm::MaterialAxes) -> MaterialAxes {
    match a {
        pm::MaterialAxes::Material123 => MaterialAxes::Material123,
        pm::MaterialAxes::WoodLrt => MaterialAxes::WoodLrt,
    }
}

fn card_properties(card: &ValidatedCard) -> Vec<MaterialProperty> {
    card.card()
        .properties
        .iter()
        .map(|p| {
            // The snapshot's kinds and conditions are card schema 1's. A later schema's kind, or a
            // value the snapshot's conditions can't qualify (one direction, product form or place in a
            // casting, or a range of size or temperature), is a kind this version doesn't know: `Other`, never the value
            // without what it holds for.
            let c = &p.conditions;
            let sizes = [c.thickness_min_m, c.thickness_max_m, c.diameter_min_m, c.diameter_max_m, c.area_min_m2, c.area_max_m2];
            let qualified = c.direction.is_some()
                || c.product_form.is_some()
                || c.temperature_max_k.is_some()
                || c.casting_class.is_some()
                || c.casting_location.is_some()
                || sizes.iter().any(Option::is_some);
            let property = if qualified {
                Property::Other
            } else {
                match &p.data {
                    PropertyData::Density { kg_m3 } => Property::Density { kg_m3: *kg_m3 },
                    PropertyData::Elasticity { model: pm::Elasticity::Isotropic { young_modulus_pa, poisson_ratio } } => Property::Elasticity {
                        elasticity: Elasticity::Isotropic { young_modulus_pa: *young_modulus_pa, poisson_ratio: *poisson_ratio },
                    },
                    PropertyData::Elasticity { model: pm::Elasticity::Orthotropic { axes: a, young_moduli_pa, shear_moduli_pa, poisson_ratios } } => {
                        Property::Elasticity {
                            elasticity: Elasticity::Orthotropic {
                                axes: axes(*a),
                                young_moduli_pa: *young_moduli_pa,
                                shear_moduli_pa: *shear_moduli_pa,
                                poisson_ratios: *poisson_ratios,
                            },
                        }
                    }
                    PropertyData::TensileStrength { pa } => Property::TensileStrength { pa: *pa },
                    PropertyData::CompressiveStrength { pa } => Property::CompressiveStrength { pa: *pa },
                    PropertyData::YieldStrength { pa } => Property::YieldStrength { pa: *pa },
                    PropertyData::ShearStrength { pa } => Property::ShearStrength { pa: *pa },
                    PropertyData::ThermalConductivity { w_m_k, axes: a } => Property::ThermalConductivity { w_m_k: *w_m_k, axes: axes(*a) },
                    PropertyData::ThermalExpansion { per_k, axes: a } => Property::ThermalExpansion { per_k: *per_k, axes: axes(*a) },
                    PropertyData::SpecificHeat { j_kg_k } => Property::SpecificHeat { j_kg_k: *j_kg_k },
                    PropertyData::ElongationBreak { .. }
                    | PropertyData::ProofStress { .. }
                    | PropertyData::Hardness { .. }
                    | PropertyData::HeatDeflection { .. }
                    | PropertyData::FlexuralStrength { .. }
                    | PropertyData::FlexuralModulus { .. }
                    | PropertyData::TensileModulus { .. }
                    | PropertyData::CompressiveYieldStrength { .. }
                    | PropertyData::BearingUltimateStrength { .. }
                    | PropertyData::BearingYieldStrength { .. }
                    | PropertyData::CompressionModulus { .. }
                    | PropertyData::ShearModulus { .. }
                    | PropertyData::ReductionOfArea { .. }
                    | PropertyData::PoissonRatio { .. }
                    | PropertyData::SecondaryModulus { .. }
                    | PropertyData::SecondaryCompressionModulus { .. } => Property::Other,
                }
            };
            let c = &p.conditions;
            let conditions = Conditions {
                temperature_k: c.temperature_k,
                moisture_dry_basis_kg_kg: c.moisture_dry_basis_kg_kg,
                strain_rate_per_s: c.strain_rate_per_s,
                state: c.state.clone(),
            };
            MaterialProperty { property, conditions, source: p.source_id.clone() }
        })
        .collect()
}

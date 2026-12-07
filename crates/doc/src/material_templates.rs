//! Sourced physical-material presets. Selecting one creates a design-owned copy;
//! IDs are not reserved assignment names and cannot shadow an existing material.
use crate::{DocError, Result, appearance::Look, pbr_appearance::PbrParameters, physical_material::ValidatedCard};

pub struct MaterialTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub density_g_cm3: f64,
    color: [u8; 3],
    roughness: f64,
    card_json: &'static str,
}

impl MaterialTemplate {
    pub fn card(&self) -> Result<ValidatedCard> {
        serde_json::from_str(self.card_json).map_err(|error| DocError::Invalid(format!("material reference {}: {error}", self.id)))
    }

    /// An illustrative solid-color finish, independent of the sourced physical card.
    pub fn look(&self) -> Result<Look> {
        Ok(Look {
            name: self.name.into(),
            color: self.color,
            opacity: 1.0,
            pbr: Some(PbrParameters::new(0.0, self.roughness, 1.5).map_err(|error| DocError::Invalid(error.to_string()))?),
        })
    }
}

pub const MATERIAL_TEMPLATES: &[MaterialTemplate] = &[
    MaterialTemplate {
        id: "material-granite-sierra-white",
        name: "Granite (Sierra White)",
        density_g_cm3: 2.68,
        color: [176, 175, 169],
        roughness: 0.26,
        card_json: include_str!("../embedded/assets/materials/granite-sierra-white.json"),
    },
    MaterialTemplate {
        id: "material-silicon-carbide-cerasic-b",
        name: "Silicon Carbide (CeraSiC-B)",
        density_g_cm3: 3.10,
        color: [45, 46, 49],
        roughness: 0.56,
        card_json: include_str!("../embedded/assets/materials/silicon-carbide-cerasic-b.json"),
    },
];

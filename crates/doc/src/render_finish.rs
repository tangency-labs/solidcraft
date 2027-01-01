//! Render-only, opaque substitutions for evaluated body looks.
use crate::{DocError, Result, pbr_appearance::PbrParameters, render_settings::RenderSettings, render_surface::RenderBodyTarget};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    pub target: RenderBodyTarget,
    pub name: String,
    pub color: [u8; 3],
    pub pbr: Option<PbrParameters>,
    pub keep_faces: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishVariant {
    #[serde(deserialize_with = "crate::render_surface::bounded_sequence::<_, _, 32>")]
    pub shots: Vec<String>,
    #[serde(deserialize_with = "crate::render_surface::bounded_sequence::<_, _, 64>")]
    pub finishes: Vec<Finish>,
}

pub fn validate_finishes(rows: &[Finish]) -> Result<()> {
    let mut targets = BTreeSet::new();
    if rows.len() > 64 {
        return Err(DocError::Invalid("a finish variant holds at most 64 targets".into()));
    }
    for row in rows {
        row.target.validate()?;
        RenderSettings::validate_name(&row.name)?;
        if !targets.insert(&row.target) {
            return Err(DocError::Invalid("duplicate finish target".into()));
        }
    }
    Ok(())
}

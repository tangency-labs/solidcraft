//! Editable pipe settings and generated segment records.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SegmentOverride {
    pub diameter: Option<f64>,
    pub samples: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PipeSettings {
    pub diameter: f64,
    pub section_density: usize,
    pub path_samples: usize,
    pub overrides: BTreeMap<String, SegmentOverride>,
}
impl Default for PipeSettings {
    fn default() -> Self {
        Self { diameter: 10.0, section_density: 1, path_samples: 3, overrides: BTreeMap::new() }
    }
}
impl PipeSettings {
    pub fn validate(&self) -> Result<()> {
        let diameter = |d: f64| d.is_finite() && (0.1..=10_000.0).contains(&d);
        if !diameter(self.diameter)
            || !(1..=12).contains(&self.section_density)
            || !(1..=20).contains(&self.path_samples)
            || self.overrides.len() > 128
            || self.overrides.keys().map(String::len).sum::<usize>() > 131_072
            || self.overrides.iter().any(|(key, value)| {
                key.is_empty()
                    || key.contains('\0')
                    || value.diameter.is_some_and(|d| !diameter(d))
                    || value.samples.is_some_and(|s| !(1..=20).contains(&s))
            })
        {
            return Err(bad("pipe diameter must be 0.1..10000 mm, section density 1..12 and path samples 1..20, with bounded segment overrides"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentGeometry {
    pub key: String,
    pub diameter: f64,
    pub samples: usize,
    pub path: Vec<Vec3>,
    pub faces: Vec<usize>,
}
pub struct BuiltPipe {
    pub cage: Cage,
    pub segments: Vec<SegmentGeometry>,
}

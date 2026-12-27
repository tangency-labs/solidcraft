//! Editable pipe settings and generated segment records.
use super::*;
use serde::{Deserialize, Serialize};
use solidcraft_kernel_api::pipe::PipeEnd;
use solidcraft_values::wire::Arr;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SegmentOverride {
    pub diameter: Option<f64>,
    pub samples: Option<usize>,
}
/// How a free end of a pipe is finished: an end of the path that no other path segment meets.
/// Closed loops have no ends, and an end at a junction joins the other segments there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndShape {
    /// Closed by a flat grid of quads whose rim the surface rounds off.
    #[default]
    Soft,
    /// Closed flat behind a sharp rim.
    Flat,
    /// Closed by a half sphere of the pipe's radius.
    Round,
    /// Closed by a cone one radius long to a creased tip.
    Point,
    /// Left open: the Form finishes to a surface.
    Open,
}
impl EndShape {
    fn is_soft(&self) -> bool {
        *self == Self::Soft
    }
    /// The kernel's finish of an end.
    pub fn kernel(self) -> PipeEnd {
        match self {
            Self::Soft => PipeEnd::Soft,
            Self::Flat => PipeEnd::Flat,
            Self::Round => PipeEnd::Round,
            Self::Point => PipeEnd::Point,
            Self::Open => PipeEnd::Open,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PipeSettings {
    pub diameter: f64,
    pub section_density: usize,
    pub path_samples: usize,
    pub overrides: BTreeMap<String, SegmentOverride>,
    /// The free ends where a path segment starts. Saved only when not soft.
    #[serde(skip_serializing_if = "EndShape::is_soft")]
    pub start: EndShape,
    /// The free ends where a path segment ends. Saved only when not soft.
    #[serde(skip_serializing_if = "EndShape::is_soft")]
    pub end: EndShape,
}
impl Default for PipeSettings {
    fn default() -> Self {
        Self { diameter: 10.0, section_density: 1, path_samples: 3, overrides: BTreeMap::new(), start: EndShape::Soft, end: EndShape::Soft }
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
#[serde_with::serde_as]
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentGeometry {
    pub key: String,
    pub diameter: f64,
    pub samples: usize,
    #[serde_as(as = "Vec<Arr>")]
    pub path: Vec<Vec3>,
    pub faces: Vec<usize>,
    /// The segment is a closed loop of the source, so it has no start and no end. Written only
    /// when true, so a record without it reads as it always did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}
pub struct BuiltPipe {
    pub cage: Cage,
    pub segments: Vec<SegmentGeometry>,
}

//! How a body looks beyond its colour, for export: its opacity, its faces' own colours, the
//! colour's name and the layer it is exported on ([`Paint`]), and the cleaning of a colour name
//! read from a file ([`colour_name`]). Moved unchanged from solidcore's adapter, which re-exports
//! them, so a build with no kernel names them too.

use serde::{Deserialize, Serialize};

/// How a body looks beyond its colour, for export: its opacity and its faces' own colours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paint {
    /// 1 = opaque.
    pub opacity: f32,
    pub faces: Vec<FacePaint>,
    /// The body colour's name in the file it came from (a STEP `COLOUR_RGB` name), if it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The presentation layer the body is exported on (a STEP `PRESENTATION_LAYER_ASSIGNMENT`):
    /// the browser folder it sits in, as a path (`Frame/Rails`), if it sits in one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
}

impl Paint {
    /// The paint as a body keeps it: opacities clamped to 0..=1 (1 where not finite), names
    /// cleaned ([`colour_name`]), the layer trimmed, face colours with a channel that is not finite
    /// dropped and the rest clamped. `None` when nothing is left to keep: opaque with no face
    /// colours, no name and no layer (an opaque body colour's name is kept, as a layer is).
    #[must_use]
    pub fn cleaned(mut self) -> Option<Paint> {
        let clean = |x: f32| if x.is_finite() { x.clamp(0.0, 1.0) } else { 1.0 };
        self.opacity = clean(self.opacity);
        self.name = self.name.as_deref().and_then(colour_name);
        self.layer = self.layer.as_deref().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
        self.faces.retain(|f| f.color.iter().all(|x| x.is_finite()));
        for f in &mut self.faces {
            f.color = f.color.map(|x| x.clamp(0.0, 1.0));
            f.opacity = clean(f.opacity);
            f.name = f.name.as_deref().and_then(colour_name);
        }
        (self.opacity < 1.0 || !self.faces.is_empty() || self.name.is_some() || self.layer.is_some()).then_some(self)
    }
}

/// A face's own colour: the B-rep face index (`face_iter` order), sRGB as 0..1, opacity, and
/// its name in the file it came from, if it had one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FacePaint {
    pub face: usize,
    pub color: [f32; 3],
    pub opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A display colour a body keeps: each channel clamped to 0..1; none when a channel is not finite.
#[must_use]
pub fn clean_color(c: Option<[f32; 3]>) -> Option<[f32; 3]> {
    c.filter(|c| c.iter().all(|x| x.is_finite())).map(|c| c.map(|x| x.clamp(0.0, 1.0)))
}

/// The most characters a colour name read from a file keeps (as a design look's name).
pub const COLOUR_NAME_MAX: usize = 128;

/// A colour name read from a file, made safe to show and keep: control characters dropped,
/// surrounding space trimmed, at most [`COLOUR_NAME_MAX`] characters. `None` when nothing is left.
pub fn colour_name(raw: &str) -> Option<String> {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let name: String = cleaned.trim().chars().take(COLOUR_NAME_MAX).collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_string())
}

//! Data-only appearance tracks. Step zero is the origin of the study clock.
//! Evaluate on a fresh copy *after* applying configuration and placement keys.
use crate::{Document, ModelState, appearance::Look, emissive::Emissive, ids::ObjectId, pbr_appearance::PbrParameters};
use serde::{Deserialize, Serialize};
use solidcraft_color::srgb::{decode8, encode8};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    pub fps: f64,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    /// Explicit membership. Equal colours and equal names never link two parts.
    pub owners: Vec<Owner>,
    pub input: Input,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<Sequence>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub feature: u64,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decal: Option<ObjectId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    BaseColor,
    Roughness,
    EmissionColor,
    Strength,
    Mask,
    OffsetX,
    OffsetY,
    Scale,
    Angle,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub step: u32,
    pub value: Value,
    pub curve: Curve,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Color([u8; 3]),
    Number(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Hold,
    Linear,
    Ease,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sequence {
    pub start: u32,
    pub fps: f64,
    pub repeat: bool,
    pub missing: Missing,
    /// Existing design image IDs in playback order. No paths or external programs.
    pub images: Vec<ObjectId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    Error,
    Hold,
    Hide,
}

impl Input {
    pub fn decal(self) -> bool {
        matches!(self, Self::Mask | Self::OffsetX | Self::OffsetY | Self::Scale | Self::Angle | Self::Image)
    }

    pub fn limits(self) -> Option<(f64, f64)> {
        Some(match self {
            Self::Strength => (0., crate::emissive::MAX_STRENGTH),
            Self::Roughness => (solidcraft_viewport::surface::MIN_ROUGHNESS, 1.),
            Self::Mask => (0., 1.),
            Self::OffsetX | Self::OffsetY => (-1e6, 1e6),
            Self::Angle => (-36000., 36000.),
            Self::Scale => (0.001, 1000.),
            _ => return None,
        })
    }
}

impl Sequence {
    /// Clamp at the last image or loop. Before the start the saved decal is shown.
    pub fn index(&self, step: f64, fps: f64) -> Option<usize> {
        if step < f64::from(self.start) || self.images.is_empty() || fps <= 0. {
            return None;
        }
        let image = (((step - f64::from(self.start)) * self.fps / fps) + 1e-9).floor() as usize;
        Some(if self.repeat { image % self.images.len() } else { image.min(self.images.len() - 1) })
    }
}

impl Track {
    pub fn sample(&self, step: f64) -> Option<Value> {
        let i = self.keys.partition_point(|k| f64::from(k.step) <= step);
        let a = self.keys.get(i.saturating_sub(1))?;
        let Some(b) = self.keys.get(i) else { return Some(a.value) };
        if i == 0 || a.curve == Curve::Hold {
            return Some(a.value);
        }
        let t = (step - f64::from(a.step)) / (f64::from(b.step) - f64::from(a.step));
        let t = if a.curve == Curve::Ease { t * t * (3. - 2. * t) } else { t };
        let mix = |a: f64, b: f64| a + (b - a) * t;
        match (a.value, b.value) {
            (Value::Number(x), Value::Number(y)) => Some(Value::Number(mix(x, y).clamp(x.min(y), x.max(y)))),
            (Value::Color(x), Value::Color(y)) => Some(Value::Color(std::array::from_fn(|i| encode8(mix(decode8(x[i]), decode8(y[i])))))),
            _ => None,
        }
    }
}

impl Timeline {
    pub fn check(&self, steps: u32) -> Result<(), String> {
        if !(1.0..=50.).contains(&self.fps) || self.tracks.len() > 256 {
            return Err("Use 1–50 frames per second and at most 256 appearance tracks.".into());
        }
        let mut used = BTreeSet::new();
        let mut count = 0;
        for t in &self.tracks {
            count += t.keys.len() + t.sequence.as_ref().map_or(0, |s| s.images.len());
            if count > 10000 || t.owners.is_empty() || t.owners.len() > 128 {
                return Err("Use 1–128 owners per track and at most 10000 keys and images.".into());
            }
            for o in &t.owners {
                if o.feature == 0
                    || o.body.trim().is_empty()
                    || o.body.len() > 1024
                    || o.decal.is_some() != t.input.decal()
                    || !used.insert((o, t.input))
                {
                    return Err(format!("Check the owner of {:?}. Only one track can drive an input.", t.input));
                }
            }
            if let Some(seq) = &t.sequence {
                if t.input != Input::Image || !t.keys.is_empty() || seq.images.is_empty() || seq.start > steps || !(0.001..=240.).contains(&seq.fps) {
                    return Err("Choose images, a start within the study and an image rate of 0.001–240 fps.".into());
                }
                continue;
            }
            if t.keys.is_empty() || t.input == Input::Image || t.keys.windows(2).any(|p| p[0].step >= p[1].step) {
                return Err("Give each appearance key a distinct step in increasing order.".into());
            }
            for k in &t.keys {
                let valid = match (t.input.limits(), k.value) {
                    (Some((lo, hi)), Value::Number(n)) => (lo..=hi).contains(&n),
                    (None, Value::Color(_)) => true,
                    _ => false,
                };
                if k.step > steps || !valid {
                    return Err(format!("Check the step and value for {:?} at {}.", t.input, k.step));
                }
            }
        }
        Ok(())
    }

    /// The caller owns a throwaway document. No accumulated transforms or carried glow.
    pub fn apply(&self, doc: &mut Document, state: &ModelState, steps: u32, step: f64, preview: bool) -> Result<(), String> {
        self.check(steps)?;
        if !(0.0..=f64::from(steps)).contains(&step) {
            return Err("Choose a frame within the study.".into());
        }
        let mut looks = BTreeMap::new();
        let originals = if self.tracks.iter().any(|t| t.input.decal()) {
            doc.canvases.iter().map(|c| (c.id, c.clone())).collect::<BTreeMap<_, _>>()
        } else {
            BTreeMap::new()
        };
        for t in &self.tracks {
            let value = t.sample(step);
            for o in &t.owners {
                let body =
                    state.body(&o.body).filter(|b| b.feature == o.feature).ok_or_else(|| format!("Rebind the appearance track for {}.", o.body))?;
                if let Some(id) = o.decal {
                    let original = originals
                        .get(&id)
                        .filter(|c| c.on_face() && c.anchor.is_none() && doc.canvas_face(c, state).is_some_and(|(b, _, _)| b.name == o.body))
                        .ok_or_else(|| format!("Select a face decal on {} without a sketch anchor.", o.body))?;
                    let c = doc.canvases.iter_mut().find(|c| c.id == id).ok_or("Missing display decal.")?;
                    match (t.input, value) {
                        (Input::Mask, Some(Value::Number(n))) => c.opacity = n,
                        (Input::OffsetX, Some(Value::Number(n))) => c.center.x = original.center.x + n,
                        (Input::OffsetY, Some(Value::Number(n))) => c.center.y = original.center.y + n,
                        (Input::Scale, Some(Value::Number(n))) => {
                            c.width = original.width * n;
                            c.height = Some(original.height() * n);
                        }
                        (Input::Angle, Some(Value::Number(n))) => c.angle = original.angle + n.to_radians(),
                        (Input::Image, _) => {
                            let seq = t.sequence.as_ref().ok_or("Choose a display sequence.")?;
                            let Some(i) = seq.index(step, self.fps) else { continue };
                            let source = |k| seq.images.get(k).and_then(|id| originals.get(id)).filter(|im| !im.bytes().is_empty());
                            let image = match seq.missing {
                                Missing::Hold => (0..=i).rev().find_map(source),
                                _ => source(i),
                            };
                            let Some(im) = image else {
                                if seq.missing == Missing::Hide {
                                    c.visible = false;
                                    continue;
                                }
                                return Err(format!("Restore image {i} for {} or change the missing image policy.", o.body));
                            };
                            // Keep the display's physical extent when source aspect ratios differ.
                            c.height.get_or_insert_with(|| original.height());
                            c.data = im.data.clone();
                            c.format.clone_from(&im.format);
                            c.pixels = im.pixels;
                            c.orientation = im.orientation;
                        }
                        _ => return Err("Invalid decal key.".into()),
                    }
                    if !c.width.is_finite() || !c.height().is_finite() || c.width > 1e9 || c.height() > 1e9 {
                        return Err("Reduce the decal scale.".into());
                    }
                    continue;
                }
                let (look, color, strength) = looks.entry(&o.body).or_insert_with(|| {
                    let look = doc.model_display_look(body).unwrap_or_else(|| Look::custom([176, 186, 198], 1.));
                    let color = look.emissive.map_or([255; 3], Emissive::color);
                    let strength = look.emissive.map_or(0., Emissive::strength);
                    (look, color, strength)
                });
                match (t.input, value) {
                    (Input::BaseColor, Some(Value::Color(rgb))) => look.color = rgb,
                    (Input::EmissionColor, Some(Value::Color(rgb))) => *color = rgb,
                    (Input::Strength, Some(Value::Number(n))) => *strength = n,
                    (Input::Roughness, Some(Value::Number(n))) => {
                        if look.opacity != 1. {
                            return Err(format!("Choose an opaque finish for {}.", o.body));
                        }
                        let p = look.pbr.unwrap_or_default();
                        look.pbr = Some(PbrParameters::new(p.metallic(), n, p.dielectric_ior()).map_err(|e| e.to_string())?);
                    }
                    _ => return Err("Invalid appearance key.".into()),
                }
            }
        }
        for (name, (mut look, color, strength)) in looks {
            look.emissive = Emissive::new(color, strength)?;
            // Viewport snapshots have no light transport. Show the luminous colour there.
            if preview && strength > 0. {
                look.color = std::array::from_fn(|i| encode8((decode8(look.color[i]) + strength * decode8(color[i])) / (1. + strength)));
            }
            doc.appearances.bodies.insert(name.clone(), look);
        }
        Ok(())
    }
}

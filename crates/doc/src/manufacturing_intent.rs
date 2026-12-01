//! Manufacturing intent (#21070, RFC 0023): what the design says about how it is made, kept
//! apart from the features and the geometry, so the model gains things (a floor over a hole that
//! would print unsupported, later a thread callout or an insert bore) without gaining anything in
//! its timeline or its B-rep. An export reads the intent of the design's *fabrication mode* and
//! applies it to its own copy; a view can draw it. The same part can mean different things in
//! different modes.
//!
//! The document holds only data here: the mode, the settings of each mode, and the items. The
//! kinds of item (print bridges first) and the searches that find them live in the engine
//! (`solidcraft_engine::intent`); an item names its kind by a string and its target by exact
//! face names, so it follows edits that keep the face and says what became of it when they don't.
//! Each item is `auto` (follows the kind's search), `on` (applies wherever the search finds it)
//! or `off`; only `on` and `off` choices (and values) are saved.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{DocError, Document, Result};

/// Most items a design keeps.
pub const MAX_ITEMS: usize = 10_000;
/// The layer height a design starts with, in mm.
pub const DEFAULT_LAYER_HEIGHT: f64 = 0.2;
/// The thinnest layer height, in mm.
pub const MIN_LAYER_HEIGHT: f64 = 0.01;
/// The thickest layer height, in mm.
pub const MAX_LAYER_HEIGHT: f64 = 5.0;
/// Longest face, body or kind name a saved item may hold (characters).
const MAX_NAME_CHARS: usize = 512;
/// Most faces one item targets.
const MAX_TARGET_FACES: usize = 16;
/// Most characters of a text value.
const MAX_TEXT_CHARS: usize = 512;

fn default_direction() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

fn default_layer_height() -> f64 {
    DEFAULT_LAYER_HEIGHT
}

/// How the design is meant to be made. The mode picks which intent applies and shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FabricationMode {
    /// No process chosen: no intent applies, nothing is drawn, exports are as they always were.
    #[default]
    None,
    /// Fused deposition printing (a layer height and a print direction).
    Fdm,
    /// Machining.
    Cnc,
}

impl FabricationMode {
    /// Every mode, the default first.
    pub const ALL: &[FabricationMode] = &[Self::None, Self::Fdm, Self::Cnc];

    /// The mode a name stands for: `none`, `fdm` or `cnc`.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|m| m.name() == name)
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fdm => "fdm",
            Self::Cnc => "cnc",
        }
    }

    /// No process chosen.
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

/// The settings of the FDM mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FdmSettings {
    /// The direction the layers stack along (up when printing): any non-zero vector in design
    /// coordinates. Default +Z.
    #[serde(default = "default_direction")]
    pub direction: [f64; 3],
    /// The thickness of a layer, in mm. Default 0.2.
    #[serde(default = "default_layer_height")]
    pub layer_height: f64,
}

impl Default for FdmSettings {
    fn default() -> Self {
        Self { direction: default_direction(), layer_height: DEFAULT_LAYER_HEIGHT }
    }
}

impl FdmSettings {
    /// Nothing is set.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Check a direction and a layer height before they are kept: a finite, non-zero
    /// direction and a layer from [`MIN_LAYER_HEIGHT`] to [`MAX_LAYER_HEIGHT`].
    pub fn check(direction: [f64; 3], layer_height: f64) -> Result<()> {
        let longest = direction.iter().fold(0.0_f64, |m, c| m.max(c.abs()));
        if !direction.iter().all(|c| c.is_finite() && c.abs() <= 1e9) || longest < 1e-6 {
            return Err(DocError::Invalid("the print direction must be a finite, non-zero [x, y, z]".into()));
        }
        if !(MIN_LAYER_HEIGHT..=MAX_LAYER_HEIGHT).contains(&layer_height) {
            return Err(DocError::Invalid(format!("the layer height must be from {MIN_LAYER_HEIGHT} to {MAX_LAYER_HEIGHT} mm")));
        }
        Ok(())
    }
}

/// What becomes of one item: follow the kind's search, or the user's say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    /// Applies where the kind's search finds it.
    #[default]
    Auto,
    /// Applies, whether or not the search would add it (but only where the search finds the
    /// thing: nothing is guessed).
    On,
    /// Never applies.
    Off,
}

impl IntentState {
    /// The state a name stands for: `auto`, `on` or `off`.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "auto" => Some(Self::Auto),
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    /// The next state when a pick toggles the item: auto, off, on, auto. (A thing the search
    /// finds already applies under `auto`, so the first pick takes it away.)
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Off,
            Self::Off => Self::On,
            Self::On => Self::Auto,
        }
    }
}

/// A value a kind keeps for one mode of one item (a thread spec, an insert size). Typed and
/// tagged, so a design file says what each value is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IntentValue {
    /// A number (a length in mm, a count).
    Number { value: f64 },
    /// Text (a preset or a thread name).
    Text { value: String },
    /// A yes or no.
    Flag { value: bool },
}

/// What an item is about: a body and the exact names of its faces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntentTarget {
    /// The body (its definition name).
    pub body: String,
    /// The faces by persistent name. The first is the one the item is held by (for a print
    /// bridge, the hole's wall); the others are for the report and for kinds that need more.
    pub faces: Vec<String>,
}

/// One thing the design says about how to make it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IntentItem {
    /// Stable within the design: kind, body and first face.
    pub id: String,
    /// The kind of item, by name (`print_bridge`).
    pub kind: String,
    /// What it is about.
    pub target: IntentTarget,
    /// `on` or `off` (an item that is `auto`, visible and has no values is not saved).
    #[serde(default)]
    pub state: IntentState,
    /// The kind's value for each mode that has one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<FabricationMode, IntentValue>,
    /// Whether the view draws this item (its eye). Apart from `state`: a hidden item still
    /// applies in an export.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub visible: bool,
}

/// The manufacturing intent of a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ManufacturingIntent {
    /// How the design is made now. Default none.
    #[serde(default, skip_serializing_if = "FabricationMode::is_none")]
    pub mode: FabricationMode,
    /// The settings of the FDM mode.
    #[serde(default, skip_serializing_if = "FdmSettings::is_default")]
    pub fdm: FdmSettings,
    /// The things the user chose, for any mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<IntentItem>,
}

impl ManufacturingIntent {
    /// Nothing is set: the design saves no manufacturing intent.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The saved item of this kind held by this body's face, if any.
    pub fn item(&self, kind: &str, body: &str, face: &str) -> Option<&IntentItem> {
        self.items.iter().find(|x| x.kind == kind && x.target.body == body && x.target.faces.first().is_some_and(|f| f == face))
    }
}

/// What [`Document::set_intent_item`] should do with the item's value for one mode.
#[derive(Clone, Debug, PartialEq)]
pub enum ValueChange {
    /// Leave the values as they are.
    Keep,
    /// Set the value for this mode.
    Set(FabricationMode, IntentValue),
    /// Forget the value for this mode.
    Clear(FabricationMode),
}

impl Document {
    /// The design's fabrication mode.
    pub fn fabrication_mode(&self) -> FabricationMode {
        self.manufacturing_intent.mode
    }

    /// Choose how the design is made. Nothing else changes: the items are kept for every mode.
    pub fn set_fabrication_mode(&mut self, mode: FabricationMode) {
        self.manufacturing_intent.mode = mode;
    }

    /// Keep the user's choice for one item: `auto` without values, and visible, forgets it, anything else is
    /// saved. `faces` are the target's face names, the first being the one the item is held by.
    pub fn set_intent_item(
        &mut self,
        kind: &str,
        body: &str,
        faces: &[String],
        state: IntentState,
        value: ValueChange,
        visible: Option<bool>,
    ) -> Result<()> {
        let long = |s: &str| s.is_empty() || s.chars().count() > MAX_NAME_CHARS;
        if long(kind) || long(body) || faces.is_empty() || faces.len() > MAX_TARGET_FACES || faces.iter().any(|f| long(f)) {
            return Err(DocError::Invalid("an intent item needs its kind, its body's name and 1 to 16 face names (1 to 512 characters each)".into()));
        }
        match &value {
            ValueChange::Set(_, IntentValue::Text { value }) if value.chars().count() > MAX_TEXT_CHARS => {
                return Err(DocError::Invalid(format!("an intent value holds at most {MAX_TEXT_CHARS} characters of text")));
            }
            ValueChange::Set(_, IntentValue::Number { value }) if !value.is_finite() => {
                return Err(DocError::Invalid("an intent value must be a finite number".into()));
            }
            _ => {}
        }
        let items = &mut self.manufacturing_intent.items;
        let first = faces.first().map(String::as_str).unwrap_or_default();
        let at = items.iter().position(|x| x.kind == kind && x.target.body == body && x.target.faces.first().is_some_and(|f| f == first));
        match at {
            Some(i) => {
                let mut forget = false;
                if let Some(x) = items.get_mut(i) {
                    x.state = state;
                    x.target.faces = faces.to_vec();
                    if let Some(v) = visible {
                        x.visible = v;
                    }
                    match value {
                        ValueChange::Keep => {}
                        ValueChange::Set(mode, v) => {
                            x.values.insert(mode, v);
                        }
                        ValueChange::Clear(mode) => {
                            x.values.remove(&mode);
                        }
                    }
                    forget = x.state == IntentState::Auto && x.values.is_empty() && x.visible;
                }
                if forget {
                    items.remove(i);
                }
            }
            None => {
                let mut values = BTreeMap::new();
                if let ValueChange::Set(mode, v) = value {
                    values.insert(mode, v);
                }
                let visible = visible.unwrap_or(true);
                if state == IntentState::Auto && values.is_empty() && visible {
                    return Ok(());
                }
                if items.len() >= MAX_ITEMS {
                    return Err(DocError::Invalid(format!("a design keeps at most {MAX_ITEMS} intent items")));
                }
                items.push(IntentItem {
                    id: format!("{kind}:{body}:{first}"),
                    kind: kind.to_string(),
                    target: IntentTarget { body: body.to_string(), faces: faces.to_vec() },
                    state,
                    values,
                    visible,
                });
            }
        }
        Ok(())
    }

    /// A body was renamed: its saved intent follows it.
    pub(crate) fn rename_intent_body(&mut self, old: &str, new: &str) {
        for x in self.manufacturing_intent.items.iter_mut().filter(|x| x.target.body == old) {
            x.target.body = new.to_string();
            x.id = format!("{}:{}:{}", x.kind, new, x.target.faces.first().map_or("", String::as_str));
        }
    }
}

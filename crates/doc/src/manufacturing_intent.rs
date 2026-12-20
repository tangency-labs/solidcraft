//! Manufacturing intent (#21070, RFC 0023): what the design says about how it is made, kept
//! apart from the features and the geometry, so the model gains things (a floor over a hole that
//! would print unsupported, later a thread callout or an insert bore) without gaining anything in
//! its timeline or its B-rep. A design has *setups*: each names a process (none, FDM, CNC), what
//! it is for (the whole design or one body) and the process's profile (for FDM the layer height,
//! print direction, line width and minimum wall). One setup is active: the view draws its intent.
//! File > Export applies the active setup's intent to the export's own copy exactly when the view
//! shows it (else it writes the plain design); exporting *from a setup* always applies that
//! setup's intent. The same part can mean different things in different
//! processes.
//!
//! The document holds only data here: the setups, the active one, and the items. The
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
/// The nozzle's line width a profile starts with, in mm.
pub const DEFAULT_LINE_WIDTH: f64 = 0.45;
/// The thinnest line width, in mm.
pub const MIN_LINE_WIDTH: f64 = 0.05;
/// The widest line width, in mm.
pub const MAX_LINE_WIDTH: f64 = 5.0;
/// The thinnest wall a profile starts with, in mm: an item that would leave a wall thinner than
/// this is skipped in an export from the setup. 0 turns the check off.
pub const DEFAULT_MIN_WALL: f64 = 0.8;
/// The thickest minimum wall, in mm.
pub const MAX_MIN_WALL: f64 = 100.0;
/// Most setups a design keeps.
pub const MAX_SETUPS: usize = 64;
/// Longest setup name (characters).
const MAX_SETUP_NAME_CHARS: usize = 128;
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

fn default_line_width() -> f64 {
    DEFAULT_LINE_WIDTH
}

fn default_min_wall() -> f64 {
    DEFAULT_MIN_WALL
}

/// The process a setup is for. It picks which intent applies and shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FabricationMode {
    /// No process chosen: no intent applies and nothing is drawn.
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

/// The profile of an FDM setup (the process's settings).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FdmSettings {
    /// The direction the layers stack along (up when printing): any non-zero vector in design
    /// coordinates. Default +Z.
    #[serde(default = "default_direction")]
    pub direction: [f64; 3],
    /// The thickness of a layer, in mm. Default 0.2.
    #[serde(default = "default_layer_height")]
    pub layer_height: f64,
    /// The nozzle's line width, in mm: what a hole's size is measured in to choose a bridge's
    /// style. Default 0.45.
    #[serde(default = "default_line_width")]
    pub line_width: f64,
    /// The thinnest wall the print may keep, in mm: an intent item whose application would thin
    /// a wall below it is skipped in an export from the setup. 0 turns the check off. Default 0.8.
    #[serde(default = "default_min_wall")]
    pub min_wall: f64,
}

impl Default for FdmSettings {
    fn default() -> Self {
        Self { direction: default_direction(), layer_height: DEFAULT_LAYER_HEIGHT, line_width: DEFAULT_LINE_WIDTH, min_wall: DEFAULT_MIN_WALL }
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

    /// Check the whole profile: [`FdmSettings::check`], a line width from [`MIN_LINE_WIDTH`] to
    /// [`MAX_LINE_WIDTH`] and a minimum wall from 0 to [`MAX_MIN_WALL`].
    pub fn validate(&self) -> Result<()> {
        Self::check(self.direction, self.layer_height)?;
        if !(MIN_LINE_WIDTH..=MAX_LINE_WIDTH).contains(&self.line_width) {
            return Err(DocError::Invalid(format!("the line width must be from {MIN_LINE_WIDTH} to {MAX_LINE_WIDTH} mm")));
        }
        if !(0.0..=MAX_MIN_WALL).contains(&self.min_wall) {
            return Err(DocError::Invalid(format!("the minimum wall must be from 0 to {MAX_MIN_WALL} mm")));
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

/// What a setup is for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SetupTarget {
    /// The whole design.
    #[default]
    Design,
    /// One body (its definition name): intent on other bodies is left out.
    Body { body: String },
}

impl SetupTarget {
    /// The setup is for the whole design.
    pub fn is_design(&self) -> bool {
        *self == Self::Design
    }

    /// Whether the body with this definition name is in the target.
    pub fn includes(&self, body: &str) -> bool {
        match self {
            Self::Design => true,
            Self::Body { body: only } => only == body,
        }
    }
}

/// One way the design is made: a process, what it covers and the process's profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IntentSetup {
    /// Stable within the design (`setup-1`).
    pub id: String,
    /// What the person calls it (`Prusa PLA`, `Mill`).
    pub name: String,
    /// The process: its intent applies and shows while this setup is active or exported from.
    pub process: FabricationMode,
    /// What it covers. Default the whole design.
    #[serde(default, skip_serializing_if = "SetupTarget::is_design")]
    pub target: SetupTarget,
    /// The process settings (read for FDM).
    #[serde(default, skip_serializing_if = "FdmSettings::is_default")]
    pub profile: FdmSettings,
}

/// The manufacturing intent of a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ManufacturingIntent {
    /// The ways the design is made. None by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setups: Vec<IntentSetup>,
    /// The id of the setup the view shows and the Manufacturing window edits; none: no setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_setup: Option<String>,
    /// The things the user chose, for any process.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<IntentItem>,
}

impl ManufacturingIntent {
    /// Nothing is set: the design saves no manufacturing intent.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The saved item of this kind held by this body's face, if any. An item saved without a
    /// body (one saved without a body name) is held by its face alone and matches any body.
    pub fn item(&self, kind: &str, body: &str, face: &str) -> Option<&IntentItem> {
        let held = |x: &&IntentItem| x.kind == kind && x.target.faces.first().is_some_and(|f| f == face);
        self.items.iter().find(|x| held(x) && x.target.body == body).or_else(|| self.items.iter().find(|x| held(x) && x.target.body.is_empty()))
    }

    /// The setup with this id, or else this name.
    pub fn setup(&self, id_or_name: &str) -> Option<&IntentSetup> {
        self.setups.iter().find(|s| s.id == id_or_name).or_else(|| self.setups.iter().find(|s| s.name == id_or_name))
    }

    /// The active setup.
    pub fn active(&self) -> Option<&IntentSetup> {
        self.active_setup.as_deref().and_then(|id| self.setups.iter().find(|s| s.id == id))
    }
}

/// What [`Document::update_setup`] changes: each `Some` replaces that part of the setup.
#[derive(Clone, Debug, Default)]
pub struct SetupChange {
    pub name: Option<String>,
    pub process: Option<FabricationMode>,
    pub target: Option<SetupTarget>,
    pub profile: Option<FdmSettings>,
}

/// Check a setup's name, target and profile before they are kept.
fn check_setup(name: &str, target: &SetupTarget, profile: &FdmSettings) -> Result<()> {
    if name.trim().is_empty() || name.chars().count() > MAX_SETUP_NAME_CHARS {
        return Err(DocError::Invalid(format!("a setup needs a name of 1 to {MAX_SETUP_NAME_CHARS} characters")));
    }
    if let SetupTarget::Body { body } = target
        && (body.is_empty() || body.chars().count() > MAX_NAME_CHARS)
    {
        return Err(DocError::Invalid("a setup for a body needs the body's name".into()));
    }
    profile.validate()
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
    /// The process of the active setup (none when no setup is active).
    pub fn fabrication_mode(&self) -> FabricationMode {
        self.manufacturing_intent.active().map_or(FabricationMode::None, |s| s.process)
    }

    /// The active setup.
    pub fn active_setup(&self) -> Option<&IntentSetup> {
        self.manufacturing_intent.active()
    }

    /// The profile of the active setup (the defaults when none is active).
    pub fn intent_profile(&self) -> FdmSettings {
        self.manufacturing_intent.active().map(|s| s.profile.clone()).unwrap_or_default()
    }

    /// Add a setup and return its id (`setup-<n>`, the first number unused). The first setup
    /// added becomes the active one.
    pub fn add_setup(&mut self, name: &str, process: FabricationMode, target: SetupTarget, profile: FdmSettings) -> Result<String> {
        check_setup(name, &target, &profile)?;
        let intent = &mut self.manufacturing_intent;
        if intent.setups.len() >= MAX_SETUPS {
            return Err(DocError::Invalid(format!("a design keeps at most {MAX_SETUPS} setups")));
        }
        if intent.setups.iter().any(|s| s.name == name) {
            return Err(DocError::Invalid(format!("there is already a setup named `{name}`")));
        }
        let id = (1..).map(|n| format!("setup-{n}")).find(|id| intent.setups.iter().all(|s| s.id != *id)).unwrap_or_default();
        intent.setups.push(IntentSetup { id: id.clone(), name: name.to_string(), process, target, profile });
        if intent.active_setup.is_none() {
            intent.active_setup = Some(id.clone());
        }
        Ok(id)
    }

    /// Change a setup (by id or name).
    pub fn update_setup(&mut self, id_or_name: &str, change: SetupChange) -> Result<()> {
        let intent = &mut self.manufacturing_intent;
        let at = intent.setups.iter().position(|s| s.id == id_or_name).or_else(|| intent.setups.iter().position(|s| s.name == id_or_name));
        let Some(i) = at else { return Err(DocError::Invalid(format!("no setup `{id_or_name}`"))) };
        let was = intent.setups.get(i).cloned().ok_or_else(|| DocError::Invalid("no setup".into()))?;
        let name = change.name.unwrap_or(was.name.clone());
        let target = change.target.unwrap_or(was.target.clone());
        let profile = change.profile.unwrap_or(was.profile.clone());
        check_setup(&name, &target, &profile)?;
        if intent.setups.iter().enumerate().any(|(k, s)| k != i && s.name == name) {
            return Err(DocError::Invalid(format!("there is already a setup named `{name}`")));
        }
        if let Some(s) = intent.setups.get_mut(i) {
            s.name = name;
            s.process = change.process.unwrap_or(was.process);
            s.target = target;
            s.profile = profile;
        }
        Ok(())
    }

    /// Remove a setup (by id or name). The items stay: they belong to the design. When it was
    /// the active setup, none is active.
    pub fn remove_setup(&mut self, id_or_name: &str) -> Result<IntentSetup> {
        let intent = &mut self.manufacturing_intent;
        let at = intent.setups.iter().position(|s| s.id == id_or_name).or_else(|| intent.setups.iter().position(|s| s.name == id_or_name));
        let Some(i) = at else { return Err(DocError::Invalid(format!("no setup `{id_or_name}`"))) };
        let gone = intent.setups.remove(i);
        if intent.active_setup.as_deref() == Some(gone.id.as_str()) {
            intent.active_setup = None;
        }
        Ok(gone)
    }

    /// Make a setup (by id or name) the active one; `None` leaves none active.
    pub fn set_active_setup(&mut self, id_or_name: Option<&str>) -> Result<()> {
        let intent = &mut self.manufacturing_intent;
        match id_or_name {
            None => intent.active_setup = None,
            Some(x) => {
                let id = intent.setup(x).map(|s| s.id.clone()).ok_or_else(|| DocError::Invalid(format!("no setup `{x}`")))?;
                intent.active_setup = Some(id);
            }
        }
        Ok(())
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
        let held = |x: &IntentItem| x.kind == kind && x.target.faces.first().is_some_and(|f| f == first);
        let at =
            items.iter().position(|x| held(x) && x.target.body == body).or_else(|| items.iter().position(|x| held(x) && x.target.body.is_empty()));
        match at {
            Some(i) => {
                let mut forget = false;
                if let Some(x) = items.get_mut(i) {
                    x.state = state;
                    x.target.faces = faces.to_vec();
                    if x.target.body.is_empty() {
                        // A body-less item is held by this body from now on.
                        x.target.body = body.to_string();
                        x.id = format!("{kind}:{body}:{first}");
                    }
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

    /// Bodies were renamed: their saved intent follows them, all at once, so a swap of two
    /// names swaps their intent instead of merging it.
    pub(crate) fn rename_intent_bodies(&mut self, renames: &std::collections::HashMap<&str, &str>) {
        for setup in self.manufacturing_intent.setups.iter_mut() {
            if let SetupTarget::Body { body } = &mut setup.target
                && let Some(&new) = renames.get(body.as_str())
            {
                *body = new.to_string();
            }
        }
        for x in self.manufacturing_intent.items.iter_mut() {
            if let Some(&new) = renames.get(x.target.body.as_str()) {
                x.target.body = new.to_string();
                x.id = format!("{}:{}:{}", x.kind, new, x.target.faces.first().map_or("", String::as_str));
            }
        }
    }
}

//! Print intent (#21070): what the design says about how it is meant to be printed, kept apart
//! from the features and the geometry. The bodies never change; an export reads the intent and
//! adds to its own copy.
//!
//! The first piece is **print bridges**: a one-layer floor in a hole that would print unsupported
//! (a counterbore printed upside down, a hole opening onto a ledge above, the round roof of a
//! horizontal hole). The search is exact geometry ([`solidcraft_kernel::print_bridges`]) along the
//! design's print direction. A bridge is held by the exact name of the hole's wall face, so it
//! follows edits that keep the face, and says what became of it when they don't. Each hole is
//! `auto` (follows the search), `on` (a floor wherever the search finds the hole) or `off`; only
//! `on` and `off` are saved.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use solidcraft_kernel::api::hole_stacks::{Finding, Kind};

use crate::{DocError, Document, ModelState, Result};

/// Most saved bridge choices a design keeps.
pub const MAX_BRIDGES: usize = 10_000;
/// The layer height a design starts with, in mm.
pub const DEFAULT_LAYER_HEIGHT: f64 = 0.2;
/// The thinnest layer height, in mm.
pub const MIN_LAYER_HEIGHT: f64 = 0.01;
/// The thickest layer height, in mm.
pub const MAX_LAYER_HEIGHT: f64 = 5.0;
/// Longest face or body name a saved bridge may hold (characters).
const MAX_NAME_CHARS: usize = 512;

fn default_direction() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

fn default_layer_height() -> f64 {
    DEFAULT_LAYER_HEIGHT
}

/// What becomes of one hole: follow the search, or the user's say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeState {
    /// A floor where the search finds one.
    #[default]
    Auto,
    /// A floor, whether or not the search would add it.
    On,
    /// No floor.
    Off,
}

impl BridgeState {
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

    /// The next state when a pick toggles the hole: auto, off, on, auto. (A hole the search
    /// finds already has its floor under `auto`, so the first pick takes it away.)
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Off,
            Self::Off => Self::On,
            Self::On => Self::Auto,
        }
    }
}

/// One saved choice for a hole, held by the exact name of its wall face.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintBridge {
    /// The body (its definition name) the hole is in.
    pub body: String,
    /// The hole's wall face, by its persistent name (the face a step's narrow hole rises in, or
    /// a horizontal hole's wall).
    pub wall: String,
    /// The step face the floor sits on, by its persistent name; empty for a horizontal hole.
    /// Kept for the report: the choice is matched by `wall`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub face: String,
    /// `on` or `off` (a hole that is `auto` has no entry).
    pub state: BridgeState,
}

/// The print intent of a design.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrintIntent {
    /// The direction the layers stack along (up when printing), a unit vector in design
    /// coordinates. Default +Z.
    #[serde(default = "default_direction")]
    pub direction: [f64; 3],
    /// The thickness of a layer, in mm. Default 0.2.
    #[serde(default = "default_layer_height")]
    pub layer_height: f64,
    /// The holes the user switched on or off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridges: Vec<PrintBridge>,
}

impl Default for PrintIntent {
    fn default() -> Self {
        Self { direction: default_direction(), layer_height: DEFAULT_LAYER_HEIGHT, bridges: Vec::new() }
    }
}

impl PrintIntent {
    /// Nothing is set: the design saves no print intent.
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

/// One hole of the design: what the search says and what the user chose.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeFinding {
    /// The body as the model shows it.
    pub instance: String,
    /// The body's definition name, which a saved choice is held under.
    pub body: String,
    /// The step face's persistent name; empty for a horizontal hole.
    pub face: String,
    /// The hole wall's persistent name.
    pub wall: String,
    /// The user's choice (`auto` when none is saved).
    pub state: BridgeState,
    /// The search finds this hole now. A saved choice whose hole the search no longer finds
    /// (the face is gone, or no longer needs a floor) says `false` and has no shape.
    pub detected: bool,
    /// An export adds a floor here: `on` and found, or `auto` and found.
    pub active: bool,
    /// Where the floor goes; `None` when the search does not find the hole.
    pub shape: Option<Finding>,
}

impl Document {
    /// Every hole that wants a floor along the design's print direction in `state`, with what the
    /// user chose for it, and the saved choices whose hole is not found now. Changes nothing.
    pub fn print_bridge_report(&self, state: &ModelState) -> Result<Vec<BridgeFinding>> {
        let intent = &self.print_intent;
        PrintIntent::check(intent.direction, intent.layer_height)?;
        let direction = intent.direction;
        let mut out: Vec<BridgeFinding> = Vec::new();
        let mut matched: BTreeSet<(String, String)> = BTreeSet::new();
        for b in &state.bodies {
            if b.body.is_mesh() {
                continue;
            }
            let found = solidcraft_kernel::print_bridges(b.body.record(), direction).map_err(|e| DocError::Invalid(e.to_string()))?;
            let names = crate::naming::face_names(b);
            let name = |i: usize| names.get(i).map(|n| crate::naming::strip_piece(n).to_string());
            for f in found {
                let (Some(wall), Some(face)) = (name(f.wall), name(f.face)) else { continue };
                let kind = f.kind;
                let key = b.definition_name().to_string();
                let choice = intent.bridges.iter().find(|x| x.body == key && x.wall == wall).map_or(BridgeState::Auto, |x| x.state);
                matched.insert((key.clone(), wall.clone()));
                let step = kind == Kind::Step;
                out.push(BridgeFinding {
                    instance: b.name.clone(),
                    body: key,
                    face: if step { face } else { String::new() },
                    wall,
                    state: choice,
                    detected: true,
                    active: choice != BridgeState::Off,
                    shape: Some(f),
                });
                if out.len() >= MAX_BRIDGES {
                    return Ok(out);
                }
            }
        }
        for x in &intent.bridges {
            if !matched.contains(&(x.body.clone(), x.wall.clone())) {
                out.push(BridgeFinding {
                    instance: x.body.clone(),
                    body: x.body.clone(),
                    face: x.face.clone(),
                    wall: x.wall.clone(),
                    state: x.state,
                    detected: false,
                    active: false,
                    shape: None,
                });
            }
        }
        Ok(out)
    }

    /// Keep the user's choice for one hole: `auto` forgets it, `on` and `off` are saved.
    pub fn set_print_bridge(&mut self, body: &str, wall: &str, face: &str, state: BridgeState) -> Result<()> {
        let long = |s: &str| s.is_empty() || s.chars().count() > MAX_NAME_CHARS;
        if long(body) || long(wall) || face.chars().count() > MAX_NAME_CHARS {
            return Err(DocError::Invalid("a bridge needs the body's and the hole wall's names (1 to 512 characters)".into()));
        }
        let bridges = &mut self.print_intent.bridges;
        let at = bridges.iter().position(|x| x.body == body && x.wall == wall);
        match (at, state) {
            (Some(i), BridgeState::Auto) => {
                bridges.remove(i);
            }
            (None, BridgeState::Auto) => {}
            (Some(i), _) => {
                if let Some(x) = bridges.get_mut(i) {
                    x.state = state;
                    x.face = face.to_string();
                }
            }
            (None, _) => {
                if bridges.len() >= MAX_BRIDGES {
                    return Err(DocError::Invalid(format!("a design keeps at most {MAX_BRIDGES} bridge choices")));
                }
                bridges.push(PrintBridge { body: body.to_string(), wall: wall.to_string(), face: face.to_string(), state });
            }
        }
        Ok(())
    }

    /// A body was renamed: its saved bridge choices follow it.
    pub(crate) fn rename_print_bridge_body(&mut self, old: &str, new: &str) {
        for x in self.print_intent.bridges.iter_mut().filter(|x| x.body == old) {
            x.body = new.to_string();
        }
    }
}

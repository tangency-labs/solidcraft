//! A live screen (capability `screen@0.1`, world `screen-plugin`): a picture the plugin draws frame
//! by frame, which the host shows in a panel or on a face of the model. The plugin gets the keys
//! and pointer while the screen has the focus. The manifest says the screen's size, its rate and,
//! optionally, a file the user may pick for it; the host owns everything else: the worker that
//! ticks it, scaling, focus, and where it is shown.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Result, invalid, plain};

/// The capability a screen needs.
pub const CAPABILITY: &str = "screen";
/// The largest screen, in pixels on a side.
pub const MAX_SIDE: u32 = 1024;
/// The fastest rate a plugin may ask for.
pub const MAX_RATE_HZ: u32 = 60;
/// How long one tick may run, in milliseconds, whatever the manifest's deadline: a slow tick drops
/// frames but never holds the screen for long.
pub const TICK_DEADLINE_MS: u64 = 250;
/// The most input events one tick gets; older ones are dropped first.
pub const MAX_INPUT_EVENTS: usize = 256;
/// A screen plugin may carry its own data (a game's levels): its component may be this large.
pub const MAX_COMPONENT_BYTES: usize = crate::MAX_IMPORTER_COMPONENT_BYTES;

/// `runtime.screen` in the manifest.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenSpec {
    /// What the app's menus call it, in the plugin's words (e.g. "Play the game").
    pub title: String,
    /// The frame size in pixels, 1..=1024 on a side.
    pub width: u32,
    pub height: u32,
    /// The shape it is shown at, `[width, height]`, when its pixels are not square (a 320x200
    /// picture made for a 4:3 screen says `[4, 3]`). Default: the frame's own shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<[u32; 2]>,
    /// Ticks a second while it is shown, 1..=60.
    pub rate_hz: u32,
    /// A file the user may pick for it; the plugin reads it with `source.read("", ...)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<ScreenFile>,
}

/// The file a screen may be given.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenFile {
    /// What the file is, in the plugin's words (e.g. "Level file").
    pub label: String,
    /// Extensions the file picker offers, lowercase, without the dot: at most 8.
    pub extensions: Vec<String>,
}

impl ScreenSpec {
    pub fn validate(&self) -> Result<()> {
        const FIELD: &str = "runtime.screen";
        if !plain(&self.title, 64) {
            return Err(invalid(format!("{FIELD}.title"), "requires 1..64 printable characters"));
        }
        if !(1..=MAX_SIDE).contains(&self.width) || !(1..=MAX_SIDE).contains(&self.height) {
            return Err(invalid(format!("{FIELD}.width"), format!("width and height must each be 1..{MAX_SIDE} pixels")));
        }
        if let Some([w, h]) = self.aspect
            && (!(1..=10_000).contains(&w) || !(1..=10_000).contains(&h))
        {
            return Err(invalid(format!("{FIELD}.aspect"), "requires [width, height], each 1..10000"));
        }
        if !(1..=MAX_RATE_HZ).contains(&self.rate_hz) {
            return Err(invalid(format!("{FIELD}.rate_hz"), format!("must be 1..{MAX_RATE_HZ} ticks a second")));
        }
        if let Some(file) = &self.file {
            if !plain(&file.label, 64) {
                return Err(invalid(format!("{FIELD}.file.label"), "requires 1..64 printable characters"));
            }
            if file.extensions.is_empty()
                || file.extensions.len() > 8
                || file.extensions.iter().any(|e| !(1..=16).contains(&e.len()) || !e.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
            {
                return Err(invalid(format!("{FIELD}.file.extensions"), "requires 1..8 lowercase extensions without the dot"));
            }
        }
        Ok(())
    }

    /// The shape it is shown at, width over height.
    pub fn display_aspect(&self) -> f32 {
        match self.aspect {
            Some([w, h]) => w as f32 / h as f32,
            None => self.width as f32 / self.height as f32,
        }
    }

    /// The bytes of one full frame.
    pub fn frame_bytes(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// A frame a tick returned, checked against the screen's size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8, rows top to bottom.
    pub rgba: Vec<u8>,
}

impl Frame {
    /// Refuse a frame larger than the screen, or whose bytes don't match its size.
    pub fn check(&self, spec: &ScreenSpec) -> Result<()> {
        if self.width == 0 || self.height == 0 || self.width > spec.width || self.height > spec.height {
            return Err(crate::HostError::InvalidInput {
                field: "frame".into(),
                reason: format!("a {}x{} frame; this screen is at most {}x{}", self.width, self.height, spec.width, spec.height),
            });
        }
        if self.rgba.len() != self.width as usize * self.height as usize * 4 {
            return Err(crate::HostError::InvalidInput { field: "frame.rgba".into(), reason: "must hold 4 bytes per pixel".into() });
        }
        Ok(())
    }
}

/// What the user did, in the order they did it; WIT `screen-provider.input`.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    KeyDown(String),
    KeyUp(String),
    PointerMove { x: f32, y: f32, dx: f32, dy: f32 },
    PointerDown(u8),
    PointerUp(u8),
    Focus(bool),
}

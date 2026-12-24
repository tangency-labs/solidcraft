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
// A screen has no size, rate, scale or input limit and its tick no time limit: it runs on a worker
// of its own, so a slow tick only drops frames, and closing the screen cancels it. A picture larger
// than the graphics card can hold is refused when the app shows it.

/// `runtime.screen` in the manifest.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenSpec {
    /// What the app's menus call it, in the plugin's words (e.g. "Play the game").
    pub title: String,
    /// The frame size in pixels, at least 1 on a side.
    pub width: u32,
    pub height: u32,
    /// The shape it is shown at, `[width, height]`, when its pixels are not square (a 320x200
    /// picture made for a 4:3 screen says `[4, 3]`). Default: the frame's own shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aspect: Option<[u32; 2]>,
    /// Ticks a second while it is shown, at least 1.
    pub rate_hz: u32,
    /// A file the user may pick for it; the plugin reads it with `source.read("", ...)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<ScreenFile>,
    /// One of the plugin's shaders, `"kind": "screen"` (`shaders@0.2`), that draws the picture
    /// shown: from each frame (its `sc_frame`), or alone for a screen declared without a runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<String>,
    /// The shader's picture is this many times the frame's size, at least 1, so an effect can be
    /// finer than the frame's pixels (a 320x200 game at 3: 960x600).
    /// Default 1. Needs `shader`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<u32>,
}

/// The file a screen may be given.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScreenFile {
    /// What the file is, in the plugin's words (e.g. "Level file").
    pub label: String,
    /// Extensions the file picker offers, lowercase, without the dot.
    pub extensions: Vec<String>,
}

impl ScreenSpec {
    pub fn validate(&self) -> Result<()> {
        self.validate_at("runtime.screen")
    }

    /// [`Self::validate`], naming the declaration `field` in its refusals.
    pub fn validate_at(&self, field: &str) -> Result<()> {
        if !plain(&self.title) {
            return Err(invalid(format!("{field}.title"), "requires printable characters"));
        }
        if self.width == 0 || self.height == 0 {
            return Err(invalid(format!("{field}.width"), "width and height must each be at least 1 pixel"));
        }
        if let Some([w, h]) = self.aspect
            && (w == 0 || h == 0)
        {
            return Err(invalid(format!("{field}.aspect"), "requires [width, height], each at least 1"));
        }
        if self.rate_hz == 0 {
            return Err(invalid(format!("{field}.rate_hz"), "must be at least 1 tick a second"));
        }
        if let Some(scale) = self.scale {
            if self.shader.is_none() {
                return Err(invalid(format!("{field}.scale"), "scales the shader's picture: name a shader too"));
            }
            if scale == 0 || self.width.checked_mul(scale).is_none() || self.height.checked_mul(scale).is_none() {
                return Err(invalid(format!("{field}.scale"), "must be at least 1, with the picture's size a whole number of pixels"));
            }
        }
        if let Some(file) = &self.file {
            if !plain(&file.label) {
                return Err(invalid(format!("{field}.file.label"), "requires printable characters"));
            }
            if file.extensions.is_empty()
                || file.extensions.iter().any(|e| e.is_empty() || !e.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
            {
                return Err(invalid(format!("{field}.file.extensions"), "requires lowercase extensions without the dot"));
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

    /// The size of the picture shown: the shader's (the frame's size times `scale`), else the
    /// frame's.
    pub fn picture_size(&self) -> [u32; 2] {
        let scale = if self.shader.is_some() { self.scale.unwrap_or(1).max(1) } else { 1 };
        [self.width.saturating_mul(scale), self.height.saturating_mul(scale)]
    }

    /// The bytes of one full frame.
    pub fn frame_bytes(&self) -> usize {
        (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4)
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

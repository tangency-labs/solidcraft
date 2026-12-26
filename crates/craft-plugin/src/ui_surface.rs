//! A surface replaces the panel's initial layout with one data-bound view. The manifest
//! approves entry names once. A replacement view can only reference these same entries.
use std::collections::BTreeSet;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{EventKind, MAX_PANEL_BYTES, UiEvent, UiValue, check_path, command_entry, limit};
use crate::{Effect, EntryKind, HostError, Manifest, Result, RuntimeManifest, invalid, plain};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSpec {
    /// Panel datum containing the entire view as JSON text.
    pub bind: String,
    pub actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_show: Option<String>,
}

/// Called by both manifest loading and the Wasm host, including directly constructed manifests.
pub fn check_capability(manifest: &Manifest) -> Result<()> {
    let asks = |prefix: &str| manifest.capabilities.iter().any(|cap| cap.starts_with(prefix));
    let surface = manifest.runtime.as_ref().and_then(|runtime| runtime.ui.as_ref()).is_some_and(|ui| ui.panels.iter().any(|p| p.surface.is_some()));
    if asks("panel-surface@") != surface || (surface && !asks("ui@")) {
        return Err(invalid(
            "capabilities",
            "a surface panel requires both ui@0.1 and panel-surface@0.1, and panel-surface@0.1 needs a surface panel",
        ));
    }
    Ok(())
}

impl SurfaceSpec {
    pub(super) fn validate(&self, runtime: &RuntimeManifest) -> Result<()> {
        check_path(&self.bind)?;
        let mut names = BTreeSet::new();
        if self.actions.iter().any(|name| !command_entry(runtime, name) || !names.insert(name)) {
            return Err(invalid("runtime.ui.panels.surface.actions", "distinct declared command entries required"));
        }
        if let Some(name) = &self.on_show {
            if self.actions.contains(name) {
                return Err(invalid("runtime.ui.panels.surface.on_show", "the initializer must be separate from surface actions"));
            }
            if !runtime
                .entries
                .iter()
                .any(|e| &e.name == name && e.kind == EntryKind::Command && e.effect == Effect::Read && !e.job && !e.dialog_hook)
            {
                return Err(invalid("runtime.ui.panels.surface.on_show", "a declared read-only command without a job or dialog hook is required"));
            }
        }
        Ok(())
    }

    pub(super) fn entry_for(&self, event: &UiEvent) -> Option<&str> {
        if event.event == EventKind::Press && event.row.is_none() && event.value.is_none() && self.on_show.as_ref() == Some(&event.path) {
            return self.on_show.as_deref();
        }
        if !is_action(event) {
            return None;
        }
        self.actions.iter().find(|name| **name == event.path).map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub id: String,
    #[serde(default)]
    pub header: f32,
    #[serde(default)]
    pub footer: f32,
    #[serde(default)]
    pub height: f32,
    #[serde(default)]
    pub reveal: Option<String>,
    #[serde(default)]
    pub focus: Option<String>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub id: String,
    #[serde(default)]
    pub zone: String,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub icon: String,
    /// A small, self-contained PNG encoded as hex. No path or URL is resolved.
    #[serde(default)]
    pub png: String,
    #[serde(skip)]
    pub picture: Option<Arc<Picture>>,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub tip: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub double: String,
    /// Entry to receive a drop of this row on the model canvas.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drop: String,
    /// Optional saved design for a display-only placement preview, relative to a named grant.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drag_preview: String,
    #[serde(default)]
    pub context: Vec<MenuItem>,
    #[serde(default)]
    pub row: String,
    #[serde(default)]
    pub input: bool,
    #[serde(default)]
    pub submit: String,
    #[serde(default)]
    pub cancel: String,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
}

fn decode_picture(hex: &str) -> Result<Picture> {
    if hex.len() > 2 * crate::swatches::MAX_BYTES || !hex.len().is_multiple_of(2) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("expected at most 64 KiB of PNG data as pairs of hex digits"));
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks_exact(2) {
        let byte = std::str::from_utf8(pair).ok().and_then(|s| u8::from_str_radix(s, 16).ok());
        bytes.push(byte.ok_or_else(|| bad("invalid PNG hex data"))?);
    }
    let image = crate::swatches::decode("preview.png", &bytes).map_err(bad)?;
    Ok(Picture { size: image.size, rgba: image.rgba })
}

#[derive(Clone, Debug, PartialEq, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MenuItem {
    pub label: String,
    pub action: String,
}

fn printable(s: &str, bytes: usize) -> bool {
    s.len() <= bytes && !s.chars().any(char::is_control)
}

// Only the shape of the reference is checked here. The desktop checks the
// installed manifest, current read grant and native file type before decoding.
fn preview_reference(reference: &str) -> bool {
    let Some((grant, path)) = reference.strip_prefix("grant:").and_then(|s| s.split_once('/')) else { return false };
    crate::valid_id(grant)
        && printable(path, 1024)
        && !path.contains(['\\', ':'])
        && path.split('/').all(|name| !name.is_empty() && !name.starts_with('.') && !name.ends_with([' ', '.']))
}

/// A drop uses the existing press event with an inline point, never a file path.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CanvasDrop {
    point_mm: [f64; 3],
}

fn is_action(event: &UiEvent) -> bool {
    match (event.event, &event.value) {
        (EventKind::Press, None) => true,
        (EventKind::Press, Some(UiValue::Text(text))) => {
            event.row.as_deref().is_some_and(|row| plain(row, 1024))
                && printable(text, 128)
                && text.trim_start().starts_with('{')
                && serde_json::from_str::<CanvasDrop>(text).is_ok_and(|drop| drop.point_mm.into_iter().all(f64::is_finite))
        }
        (EventKind::Change, Some(UiValue::Text(text))) => printable(text, 4096),
        _ => false,
    }
}

impl View {
    /// Resolve against the current view as well as the declaration. A disabled or removed
    /// target, or a menu action addressed to a different row, cannot receive an event.
    pub fn allows(&self, event: &UiEvent) -> bool {
        if !is_action(event) || event.path.is_empty() {
            return false;
        }
        self.elements.iter().any(|e| {
            if e.disabled || e.style == "line" || event.row.as_deref() != (!e.row.is_empty()).then_some(e.row.as_str()) {
                return false;
            }
            match event.event {
                EventKind::Change => e.input && (e.action == event.path || e.submit == event.path || e.cancel == event.path),
                EventKind::Press if event.value.is_some() => !e.input && e.drop == event.path,
                EventKind::Press => {
                    !e.input && (e.action == event.path || e.double == event.path || e.context.iter().any(|item| item.action == event.path))
                }
                _ => false,
            }
        })
    }
}

fn identifier(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn bad(reason: impl Into<String>) -> HostError {
    HostError::InvalidInput { field: "ui.surface".into(), reason: reason.into() }
}

/// Validate a complete view before replacing the retained one. Coordinates are logical points.
pub fn parse(spec: &SurfaceSpec, text: &str) -> Result<View> {
    if text.len() > MAX_PANEL_BYTES {
        return Err(limit("ui.surface: at most 1 MiB"));
    }
    let mut view: View = serde_json::from_str(text).map_err(|e| bad(format!("invalid view at line {}, column {}", e.line(), e.column())))?;
    if view.elements.len() > 10_000 {
        return Err(limit("ui.surface: at most 10000 elements"));
    }
    if !identifier(&view.id)
        || !(0.0..=1024.0).contains(&view.header)
        || !(0.0..=1024.0).contains(&view.footer)
        || !(0.0..=2_000_000.0).contains(&view.height)
    {
        return Err(bad("invalid view id or dimensions"));
    }
    let mut ids = BTreeSet::new();
    let mut pictures = 0;
    for e in &mut view.elements {
        if !identifier(&e.id) || !ids.insert(e.id.as_str()) {
            return Err(bad("each element needs a distinct id of 1 to 128 letters, digits, dots, hyphens or underscores"));
        }
        if !matches!(e.zone.as_str(), "" | "body" | "header" | "footer")
            || !(-4096.0..=4096.0).contains(&e.x)
            || !(-4096.0..=4096.0).contains(&e.w)
            || !(0.0..=2_000_000.0).contains(&e.y)
            || !(e.h > 0.0 && e.h <= 2048.0)
        {
            return Err(bad(format!("invalid zone or bounds for {}", e.id)));
        }
        if !matches!(e.style.as_str(), "" | "muted" | "heading" | "accent" | "selected" | "tab" | "line" | "button" | "primary")
            || e.icon.len() > 128
            || !(e.icon.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')) || crate::images::valid_path(&e.icon))
            || !printable(&e.text, 4096)
            || !printable(&e.tip, 1024)
            || (!e.row.is_empty() && (!printable(&e.row, 1024) || e.row.trim().is_empty()))
        {
            return Err(bad(format!("invalid style, icon, text or row for {}", e.id)));
        }
        if e.context.len() > 8 {
            return Err(limit("ui.surface: at most 8 menu items per element"));
        }
        let secondary = !e.double.is_empty() || !e.context.is_empty();
        if !e.png.is_empty() {
            pictures += 1;
            if pictures > 1 || e.input || e.style == "line" || !e.icon.is_empty() || !e.text.is_empty() {
                return Err(bad("one picture per view, on a region without text, icon or input"));
            }
            e.picture = Some(Arc::new(decode_picture(&e.png)?));
        }
        if [&e.submit, &e.cancel].iter().any(|a| !a.is_empty() && (!e.input || !spec.actions.contains(a))) {
            return Err(bad("submit and cancel require a declared action on an input"));
        }
        if !e.drop.is_empty() && (e.row.is_empty() || e.input || e.style == "line" || !spec.actions.contains(&e.drop)) {
            return Err(bad("drop requires a declared action and a row on a non-input, non-divider element"));
        }
        if !e.drag_preview.is_empty() && (e.drop.is_empty() || !preview_reference(&e.drag_preview)) {
            return Err(bad("drag_preview requires a drop action and a grant-relative design reference"));
        }
        if e.style == "line" && (e.input || !e.action.is_empty() || secondary) {
            return Err(bad(format!("divider {} cannot receive events", e.id)));
        }
        if e.input && (e.action.is_empty() || secondary) {
            return Err(bad(format!("input {} needs a change action and cannot have a double action or menu", e.id)));
        }
        if (!e.action.is_empty() && !spec.actions.contains(&e.action))
            || (!e.double.is_empty() && !spec.actions.contains(&e.double))
            || e.context.iter().any(|item| !plain(&item.label, 240) || !spec.actions.contains(&item.action))
        {
            return Err(bad(format!("invalid menu label or undeclared action for {}", e.id)));
        }
    }
    if view.reveal.as_deref().is_some_and(|id| !ids.contains(id)) {
        return Err(bad("reveal must name an element of this view"));
    }
    if view.focus.as_ref().is_some_and(|id| !view.elements.iter().any(|e| &e.id == id && e.input && !e.disabled)) {
        return Err(bad("focus must name an enabled input"));
    }
    Ok(view)
}

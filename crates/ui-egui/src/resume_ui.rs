//! Recover the egui chrome after the display wakes from sleep (#8749).
//!
//! On Linux (Wayland + NVIDIA especially) the window can stay black after wake: the device is not
//! reported lost, so SolidCraft does not restart, but GPU-backed egui textures (font atlas, icons)
//! are stale. The viewport often comes back on scroll or a tab change because it rebuilds its own
//! meshes; the ribbon and panels stay blank until those textures are uploaded again.
//!
//! When egui's frame clock jumps by more than [`LONG_PAUSE`], treat that as a wake and refresh,
//! unless the frames before it were as far apart: then they are only slow to draw.

use std::sync::Arc;

use egui::{ImageData, TextureId, TextureOptions};

/// A gap this long between frames means the process was not painting (sleep, lock screen, …).
pub const LONG_PAUSE: f64 = 1.5;

/// A pause is at least this many times as long as the gap between the two frames before it.
const STANDS_OUT: f64 = 3.0;

/// When the last frame was drawn and how long after the one before, to tell a wake from slow frames.
/// A refresh asks for another frame: if each frame of a slow computer (over [`LONG_PAUSE`] on the
/// software renderer) counted as a wake, the window would never stop drawing (#30323).
#[derive(Default)]
pub struct Pace {
    time: f64,
    gap: f64,
}

impl Pace {
    /// A frame starts at `now` (seconds on egui's clock); every pass of it may say so. `true` when
    /// the window wakes with it.
    pub fn wakes(&mut self, now: f64) -> bool {
        let gap = now - self.time;
        if !gap.is_finite() || gap == 0.0 {
            return false;
        }
        let woke = is_long_pause(self.time, now) && gap >= STANDS_OUT * self.gap;
        *self = Pace { time: now, gap };
        woke
    }
}

/// Re-upload the font atlas, drop cached icon GPU textures, and ask for another frame.
pub fn after_long_pause(ctx: &egui::Context) {
    refresh_font_atlas(ctx);
    crate::icons::clear_texture_cache(ctx);
    crate::home::forget_design_icon(ctx);
    ctx.forget_all_images();
    ctx.request_repaint();
}

/// Push the full font atlas so the backend replaces TextureId::default on the GPU.
fn refresh_font_atlas(ctx: &egui::Context) {
    let image = ctx.fonts(|fonts| fonts.image());
    let delta = egui::epaint::ImageDelta::full(ImageData::Color(Arc::new(image)), TextureOptions::default());
    ctx.tex_manager().write().set(TextureId::default(), delta);
}

/// True when `now` is more than [`LONG_PAUSE`] after `previous` (and both are finite and ordered).
pub fn is_long_pause(previous: f64, now: f64) -> bool {
    previous.is_finite() && now.is_finite() && previous > 0.0 && now > previous && (now - previous) > LONG_PAUSE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_pause_is_a_jump_in_frame_time() {
        assert!(!is_long_pause(0.0, 10.0), "first frame has no previous");
        assert!(!is_long_pause(1.0, 1.2));
        assert!(is_long_pause(1.0, 1.0 + LONG_PAUSE + 0.01));
        assert!(!is_long_pause(f64::NAN, 10.0));
    }

    /// Frames that each take long to draw are no wake; a sleep among them still is.
    #[test]
    fn slow_frames_are_not_a_pause() {
        let mut pace = Pace::default();
        let mut at = |now: f64| pace.wakes(now);
        assert!(!at(1.0) && !at(1.02), "the first frames");
        assert!(at(3.5), "a rest, then input");
        assert!(!at(3.5), "another pass of that frame");
        assert!(!at(5.5) && !at(7.5) && !at(10.0), "two seconds a frame");
        assert!(!at(f64::NAN));
        assert!(at(3600.0), "asleep meanwhile");
        assert!(!at(3601.0));
    }

    /// The software renderer on an old processor takes seconds a frame. Waking the window there
    /// draws a few frames, not one after the other for as long as it shows (#30323).
    #[test]
    fn a_window_slow_to_draw_comes_to_rest() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames_at_rest(60.0, 0.0);
        let drawn = h.frames_at_rest(60.0, 2.0);
        assert!(drawn <= 6, "{drawn} frames in a minute at rest");
    }

    /// The New design cards' picture is a texture of its own: it is uploaded once, and again after a wake.
    #[test]
    fn after_long_pause_uploads_the_design_icon_again() {
        let ctx = egui::Context::default();
        let uploads = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                crate::home::design_icon(ui.painter(), egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::splat(64.0)), 1.0);
            });
            let uploads = out.textures_delta.set.keys().filter(|id| **id != TextureId::default()).count();
            out.textures_delta.clear();
            uploads
        };
        assert_eq!(uploads(), 1);
        assert_eq!(uploads(), 0, "kept from frame to frame");
        after_long_pause(&ctx);
        assert_eq!(uploads(), 1);
    }

    #[test]
    fn after_long_pause_queues_a_full_font_atlas_upload() {
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        // Build the atlas once so TextureId::default exists.
        let mut primed = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("wake");
        });
        primed.textures_delta.clear();
        after_long_pause(&ctx);
        // The refresh is applied as a tex_manager delta taken at the start of the next pass.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.label("again");
        });
        let font = out.textures_delta.set.get(&TextureId::default());
        assert!(
            font.is_some_and(|deltas| deltas
                .iter()
                .any(|d| d.pos.is_none() && matches!(&d.image, ImageData::Color(img) if !img.pixels().is_empty()))),
            "full font atlas delta with pixels"
        );
        out.textures_delta.clear();
    }
}

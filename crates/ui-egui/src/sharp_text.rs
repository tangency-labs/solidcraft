//! Letters without smoothed edges (#2648), through egui's own hook for drawing letters
//! ([`egui::Context::add_glyph_rasterizer`]).
//!
//! egui smooths every letter. For the Sharp setting a second set of egui's fonts, the same as the
//! window's, draws each letter into an atlas of its own; every pixel of it is then made whole or
//! empty and handed to the window's fonts. So the letters keep egui's shapes, hinting and widths.

use egui::epaint::text::{Fonts, LayoutJob, TextOptions};
use egui::{Color32, ColorImage, FontDefinitions, FontId, FontPriority, GlyphBitmap, GlyphRasterizer, GlyphRasterizerRequest, RasterizedGlyph};
use std::sync::{Arc, Mutex, PoisonError};

/// How much of a pixel a letter must cover for the pixel to be drawn, of 255: a little below half,
/// so that thin strokes that fall between two pixels stay.
const LIMIT: u8 = 115;

/// The fonts that draw the sharp letters, shared with the hook; `None` while text is smooth.
type SharpFonts = Arc<Mutex<Option<Fonts>>>;

/// Draws the interface's letters sharp, or smooth as egui does, from the next frame on. Called
/// every frame, after the theme, whose visuals start from egui's own text options.
pub(crate) fn apply(ctx: &egui::Context, sharp: bool) {
    let id = egui::Id::unique("solidcraft_sharp_text");
    let drawn = ctx.data(|d| d.get_temp::<SharpFonts>(id));
    if sharp {
        let shared = drawn.unwrap_or_else(|| {
            let shared = SharpFonts::default();
            ctx.data_mut(|d| d.insert_temp(id, shared.clone()));
            ctx.add_glyph_rasterizer(rasterizer(shared.clone()));
            shared
        });
        let mut fonts = shared.lock().unwrap_or_else(PoisonError::into_inner);
        ctx.fonts(|window| {
            let now = window.definitions();
            if !fonts.as_ref().is_some_and(|fonts| same_fonts(fonts.definitions(), now)) {
                *fonts = Some(sharp_fonts(now.clone()));
            }
        });
    } else if let Some(shared) = drawn {
        *shared.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
    // Sharp letters start on whole pixels, or the same letter would look different from place to
    // place. The change also makes egui draw every letter again.
    if ctx.global_style().visuals.text_options.subpixel_binning == sharp {
        ctx.global_style_mut(|style| style.visuals.text_options.subpixel_binning = !sharp);
        ctx.request_repaint();
    }
}

fn sharp_fonts(definitions: FontDefinitions) -> Fonts {
    Fonts::new(TextOptions { subpixel_binning: false, ..TextOptions::default() }, definitions)
}

/// Whether both have the same faces (the same loaded data) in the same order.
fn same_fonts(a: &FontDefinitions, b: &FontDefinitions) -> bool {
    a.families == b.families
        && a.font_data.len() == b.font_data.len()
        && a.font_data.iter().zip(&b.font_data).all(|(a, b)| a.0 == b.0 && Arc::ptr_eq(a.1, b.1))
}

fn rasterizer(fonts: SharpFonts) -> GlyphRasterizer {
    GlyphRasterizer::new("solidcraft::sharp_text", move |request: &GlyphRasterizerRequest<'_>| {
        fonts.lock().unwrap_or_else(PoisonError::into_inner).as_mut().and_then(|fonts| sharp_letter(fonts, request))
    })
    .with_priority(FontPriority::Highest)
}

/// Whether letters of `c`'s script stand alone: those of others (Arabic, Devanagari, Thai and more) join or
/// move with the letters beside them, which only egui sees, so it draws them.
fn stands_alone(c: char) -> bool {
    matches!(c, '!'..='\u{2ff}' | '\u{370}'..='\u{52f}' | '\u{1e00}'..='\u{1fff}' | '\u{2010}'..='\u{22ff}' | '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' | '\u{ff00}'..='\u{ffef}')
}

/// The letter `request` asks for, without half-covered pixels; `None` leaves it to egui.
fn sharp_letter(fonts: &mut Fonts, request: &GlyphRasterizerRequest<'_>) -> Option<RasterizedGlyph> {
    if !request.cluster.chars().all(stands_alone) || !fonts.definitions().families.contains_key(request.family) {
        return None;
    }
    let font = FontId::new(request.font_size_px, request.family.clone());
    let mut view = fonts.with_pixels_per_point(1.0);
    // A letter no font here has is egui's to find (the browser's, on the web).
    if !view.has_glyphs(&font, request.cluster) {
        return None;
    }
    let galley = view.layout_job(LayoutJob::simple_singleline(request.cluster.to_owned(), font, Color32::WHITE));
    let [glyph] = galley.rows.first()?.glyphs.as_slice() else { return None };
    let uv = glyph.uv_rect;
    if glyph.is_color {
        return None;
    }
    let atlas = fonts.image();
    let (left, top) = (usize::from(uv.min[0]), usize::from(uv.min[1]));
    let size = [usize::from(uv.max[0]).checked_sub(left)?, usize::from(uv.max[1]).checked_sub(top)?];
    let [width, height] = size;
    let pixels = (0..height).flat_map(|y| (0..width).map(move |x| (left + x, top + y)));
    let atlas_width = atlas.resolution()[0];
    let covered = |(x, y): (usize, usize)| atlas.pixels().get(y * atlas_width + x).is_some_and(|pixel| pixel.a() >= LIMIT);
    let pixels = pixels.map(|at| if covered(at) { Color32::WHITE } else { Color32::TRANSPARENT }).collect();
    Some(RasterizedGlyph {
        bitmap: GlyphBitmap { image: ColorImage::new(size, pixels), offset_px: uv.offset, is_color: false },
        advance_px: glyph.advance_width,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The widest and the half-covered pixels of `text` as the window draws it.
    fn drawn(ctx: &egui::Context, text: &str) -> (f32, usize) {
        ctx.fonts_mut(|fonts| {
            let galley = fonts.layout_no_wrap(text.to_owned(), FontId::proportional(13.0), Color32::WHITE);
            let atlas = fonts.image();
            let glyphs = galley.rows.iter().flat_map(|row| &row.glyphs);
            let half = glyphs
                .flat_map(|glyph| {
                    let (min, max) = (glyph.uv_rect.min, glyph.uv_rect.max);
                    (min[1]..max[1]).flat_map(move |y| (min[0]..max[0]).map(move |x| (usize::from(x), usize::from(y))))
                })
                .filter(|&at| !matches!(atlas[at].a(), 0 | 255))
                .count();
            (galley.size().x, half)
        })
    }

    fn frames(ctx: &egui::Context, sharp: bool) {
        for _ in 0..3 {
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| apply(ui.ctx(), sharp));
        }
    }

    /// #2648: sharp letters have no half-covered pixel and take about the room smooth ones do; back
    /// to smooth, text is as it was. Letters that join their neighbours stay egui's.
    #[test]
    fn sharp_letters_have_hard_edges_and_smooth_ones_come_back() {
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        let text = "Sketch 0123 oval, 45.70 mm";
        frames(&ctx, false);
        let smooth = drawn(&ctx, text);
        assert!(smooth.1 > 0);
        frames(&ctx, true);
        let sharp = drawn(&ctx, text);
        assert_eq!(sharp.1, 0);
        assert!((sharp.0 - smooth.0).abs() < 0.03 * smooth.0, "{sharp:?} {smooth:?}");
        frames(&ctx, false);
        assert_eq!(drawn(&ctx, text), smooth);
        assert!(!stands_alone('\u{627}') && !stands_alone('\u{915}') && !stands_alone('\u{301}'));
    }

    /// Other fonts chosen while text is sharp reach the sharp letters too.
    #[test]
    fn sharp_letters_follow_the_window_s_fonts() {
        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        frames(&ctx, true);
        let plex = drawn(&ctx, "Sketch");
        ctx.set_fonts(FontDefinitions::default());
        frames(&ctx, true);
        let other = drawn(&ctx, "Sketch");
        assert!(plex.0 != other.0 && other.1 == 0, "{plex:?} {other:?}");
    }
}

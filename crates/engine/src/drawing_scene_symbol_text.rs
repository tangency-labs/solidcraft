//! The lettering of a symbol on a sheet that is laid out round its own texts (a weld symbol, an
//! edge indication): each text set once in the drawing's font, measured for the layout and then
//! placed where the layout puts it.

use std::collections::BTreeMap;

use solidcraft_doc::drawing::Drawing;
use solidcraft_geom::paper::Item;
use solidcraft_geom::paper::text::{Font, TextRun};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_sketch::{Outcome, PaperFonts, TextStyle};

/// The lettering height a symbol is drawn at, in paper millimetres: the drawing's text height,
/// kept within the 1 to 20 mm range the symbols accept (a drawing allows up to 50 mm).
pub fn text_height_mm(drawing: &Drawing) -> f64 {
    drawing.text_height.clamp(1.0, 20.0)
}

/// Each measured text by itself and its height's bits, so what is placed never depends on the
/// order it was measured in: its runs from the origin, their fonts and its width.
#[derive(Debug, Default)]
pub(crate) struct SymbolText(BTreeMap<(String, u64), (Vec<TextRun>, Vec<Font>, f64)>);

/// Sets and measures a symbol's texts while it is laid out.
pub(crate) struct Measuring {
    fonts: PaperFonts,
    text: SymbolText,
    pending: bool,
    refused: Option<String>,
}

impl Measuring {
    /// In the drawing's font; `wait` for a font to fall back to rather than leaving that pending.
    pub(crate) fn new(drawing: &Drawing, wait: bool) -> Self {
        Measuring { fonts: PaperFonts::new(&drawing.font, &drawing.language, wait), text: SymbolText::default(), pending: false, refused: None }
    }

    /// The width of `text` set `height` high, in millimetres.
    pub(crate) fn width(&mut self, text: &str, height: f64) -> f64 {
        let key = (text.to_owned(), height.to_bits());
        if let Some((_, _, width)) = self.text.0.get(&key) {
            return *width;
        }
        // Positive and finite for the symbol's layout while a font is still being sought or refused,
        // and at most 1000 mm, as the symbols require of a text's width.
        let fallback = (text.chars().count().max(1) as f64 * height * 0.6).min(1000.0);
        let (runs, used, width) = match Outcome::from(self.fonts.text(text, Vec2::ZERO, height, 0.0, &TextStyle::default())) {
            Outcome::Set(Some((runs, used))) => {
                let end = runs.iter().map(|run| run.origin.x + run.reach()).fold(0.0_f64, f64::max);
                let width = if runs.is_empty() || !end.is_finite() || end <= 0.0 { fallback } else { end };
                (runs, used, width)
            }
            Outcome::Set(None) => (Vec::new(), Vec::new(), fallback),
            Outcome::Pending => {
                self.pending = true;
                (Vec::new(), Vec::new(), fallback)
            }
            Outcome::Refused(why) => {
                self.refused = Some(why);
                (Vec::new(), Vec::new(), fallback)
            }
        };
        self.text.0.insert(key, (runs, used, width));
        width
    }

    /// The texts measured, or `(why, pending)` when one is refused or still waits on a font.
    pub(crate) fn finish(self) -> Result<SymbolText, (String, bool)> {
        if self.pending {
            return Err((String::new(), true));
        }
        match self.refused {
            Some(why) => Err((why, false)),
            None => Ok(self.text),
        }
    }
}

impl SymbolText {
    /// Adds `text`, as it was measured at `height`, with its left baseline at `at`: its runs to
    /// `items` and its fonts to `used`, each font once with all its glyphs.
    pub(crate) fn place(&self, text: &str, height: f64, at: Vec2, items: &mut Vec<Item>, used: &mut Vec<Font>) {
        let Some((runs, fonts, _)) = self.0.get(&(text.to_owned(), height.to_bits())) else { return };
        items.extend(runs.iter().map(|run| Item::Text(TextRun { origin: run.origin + at, ..run.clone() })));
        for font in fonts {
            match used.binary_search_by_key(&font.id, |f| f.id) {
                Ok(i) => {
                    if let Some(have) = used.get_mut(i) {
                        have.glyphs.extend(font.glyphs.iter().map(|(k, v)| (*k, v.clone())));
                    }
                }
                Err(i) => used.insert(i, font.clone()),
            }
        }
    }
}

//! A surface texture symbol with its lettering (#36560), at its paper size: the strokes of
//! [`Indication::preview_geometry`] at the drawing's text height, its reference line as long as the
//! widest of its texts, and each text on the baseline that geometry gives it. The model draws it
//! beside the face it is on; nothing in it is about the model, so a sheet can draw the same one.

use cad_values::Vec2;
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_geom::surface_texture::{Indication, Invalid};
use solidcraft_sketch::{Outcome, PaperFonts, TextStyle};

use super::gdt::TEXT_HEIGHT_MM;
use super::{group_bounds, moved};
use crate::title_block_text::widest;

/// Where the symbol's tip, the point its leader starts at, is in its box, from the box's lower-left
/// corner. The same for every symbol: left of it is room for the short leg of either standard
/// (3.03 mm at this text height, and half its line), and under it for what hangs below the lowest
/// line of text.
pub const TIP_MM: Vec2 = Vec2 { x: 3.4, y: 0.6 };
/// The room between the symbol and its box on the other two sides: over half a line's width.
const ROOM_MM: f64 = 0.4;
/// The longest number the symbol takes, in bytes ([`Indication::formatted_parameter_texts`]).
const MAX_NUMBER_BYTES: usize = 128;
/// Stands for a text no font here can set, so the symbol never looks as if it had none.
const NO_FONT: &str = "…";

/// A surface texture symbol, ready to draw.
#[derive(Clone, Debug)]
pub struct Symbol {
    /// One group with its strokes and its text, and the fonts of that text. Its size is the symbol's
    /// box, lower-left corner at the origin, the tip at [`TIP_MM`].
    pub scene: Scene,
    /// Some text waits for the search for a font that has its letters: it isn't in `scene` yet.
    pub pending: bool,
    /// Why some text can't be set: `scene` has an ellipsis in its place.
    pub refused: Option<String>,
}

/// A number as the symbol writes it, with `unit` after it: as it is saved, never rounded, and in
/// powers of ten when it is longer than the symbol takes.
pub fn number(value: f64, unit: &str) -> Result<(String, f64), Invalid> {
    let plain = format!("{value}{unit}");
    Ok((if plain.len() > MAX_NUMBER_BYTES { format!("{value:e}{unit}") } else { plain }, value))
}

/// The symbol of `indication` with its text in `fonts`.
pub fn symbol(indication: &Indication, fonts: &PaperFonts) -> Result<Symbol, Invalid> {
    lettered(indication, &indication.formatted_parameter_texts(|n| number(n, ""))?, fonts)
}

/// The symbol of `indication` with `parameters` for the lines of its parameters, one text each: a
/// tool shows one whose limits are still being typed.
pub fn lettered(indication: &Indication, parameters: &[String], fonts: &PaperFonts) -> Result<Symbol, Invalid> {
    let (mut pending, mut refused) = (false, None);
    // A text measured in its font: none while the search for its font goes on.
    let mut measured = |text: &str| {
        let measure = |text: &str| Outcome::from(fonts.lines(text, TEXT_HEIGHT_MM, None, &TextStyle::default()));
        let outcome = match measure(text) {
            Outcome::Refused(why) => {
                refused.get_or_insert(why);
                measure(NO_FONT)
            }
            outcome => outcome,
        };
        pending |= matches!(outcome, Outcome::Pending);
        if let Outcome::Set(lines) = outcome { Some(lines) } else { None }
    };
    let parameters: Vec<_> = parameters.iter().map(|text| measured(text)).collect();
    let process = indication.process.as_deref().map(&mut measured);
    let width = parameters.iter().chain(&process).flatten().map(widest).fold(TEXT_HEIGHT_MM, f64::max);
    let drawn = indication.preview_geometry(TEXT_HEIGHT_MM, width.min(1000.0), |n| number(n, ""))?;
    let mut scene = Scene::new(Vec2::ZERO, Vec::new());
    let mut items = drawn.strokes;
    items.extend(drawn.all_round_mark);
    for (slot, lines) in drawn.parameters.iter().zip(&parameters).chain(drawn.process.iter().zip(&process)) {
        if let Some(Ok(Some((runs, used)))) = lines.as_ref().map(|lines| lines.set(slot.baseline_mm, 0.0)) {
            scene.add_fonts(used);
            items.extend(runs.into_iter().map(Item::Text));
        }
    }
    // Only this group is in the scene, which is never written to a file: the kind is no one's layer.
    let group = moved(&Group { object: 0, kind: ObjectKind::FeatureFrame, items }, TIP_MM);
    scene.size_mm = group_bounds(&group, &scene.fonts).inflated(ROOM_MM).max;
    scene.groups.push(group);
    Ok(Symbol { scene, pending, refused })
}

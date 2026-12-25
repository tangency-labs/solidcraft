//! A surface texture symbol with its lettering (#36560), at its paper size: the strokes of
//! [`Indication::preview_geometry`] at the drawing's text height, its reference line as long as the
//! widest of its texts, and each text on the baseline that geometry gives it. The model draws it
//! beside the face it is on; nothing in it is about the model, so a sheet can draw the same one.

use cad_values::Vec2;
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_geom::surface_texture::{Indication, Invalid, TextSlot};
use solidcraft_sketch::{Outcome, PaperFonts, TextStyle};

use super::gdt::TEXT_HEIGHT_MM;
use super::{group_bounds, moved};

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

/// A number as the symbol writes it: as it is saved, never rounded.
fn number(value: f64) -> Result<(String, f64), Invalid> {
    let plain = value.to_string();
    Ok((if plain.len() > MAX_NUMBER_BYTES { format!("{value:e}") } else { plain }, value))
}

/// The symbol of `indication` with its text in `fonts`.
pub fn symbol(indication: &Indication, fonts: &PaperFonts) -> Result<Symbol, Invalid> {
    lettered(indication, &indication.formatted_parameter_texts(number)?, fonts)
}

/// The symbol of `indication` with `parameters` for the lines of its parameters, one text each: a
/// tool shows one whose limits are still being typed.
pub fn lettered(indication: &Indication, parameters: &[String], fonts: &PaperFonts) -> Result<Symbol, Invalid> {
    let (mut pending, mut refused) = (false, None);
    let mut scene = Scene::new(Vec2::ZERO, Vec::new());
    // A text's runs from its baseline's start, and how far they reach.
    let mut set = |text: &str| {
        let place = |text: &str| Outcome::from(fonts.text(text, Vec2::ZERO, TEXT_HEIGHT_MM, 0.0, &TextStyle::default()));
        let outcome = match place(text) {
            Outcome::Refused(why) => {
                refused.get_or_insert(why);
                place(NO_FONT)
            }
            outcome => outcome,
        };
        let runs = match outcome {
            Outcome::Set(Some((runs, used))) => {
                scene.add_fonts(used);
                runs
            }
            Outcome::Pending => {
                pending = true;
                Vec::new()
            }
            Outcome::Set(None) | Outcome::Refused(_) => Vec::new(),
        };
        let reach = runs.iter().map(|run| run.origin.x + run.reach()).fold(0.0, f64::max);
        (runs, reach)
    };
    let parameters: Vec<_> = parameters.iter().map(|text| set(text)).collect();
    let process = indication.process.as_deref().map(&mut set);
    let widest = parameters.iter().chain(&process).map(|(_, reach)| *reach).fold(TEXT_HEIGHT_MM, f64::max);
    let drawn = indication.preview_geometry(TEXT_HEIGHT_MM, widest.min(1000.0), number)?;
    let mut items = drawn.strokes;
    items.extend(drawn.all_round_mark);
    let mut write = |slot: &TextSlot, runs: Vec<_>| {
        items.extend(runs.into_iter().map(|mut run: solidcraft_geom::paper::text::TextRun| {
            run.origin = run.origin + slot.baseline_mm;
            Item::Text(run)
        }));
    };
    drawn.parameters.iter().zip(parameters).for_each(|(slot, (runs, _))| write(slot, runs));
    drawn.process.iter().zip(process).for_each(|(slot, (runs, _))| write(slot, runs));
    // Only this group is in the scene, which is never written to a file: the kind is no one's layer.
    let group = moved(&Group { object: 0, kind: ObjectKind::FeatureFrame, items }, TIP_MM);
    scene.size_mm = group_bounds(&group, &scene.fonts).max + Vec2::new(ROOM_MM, ROOM_MM);
    scene.groups.push(group);
    Ok(Symbol { scene, pending, refused })
}

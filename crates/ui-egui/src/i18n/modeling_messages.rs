//! What the modeling commands refuse or warn of, in the interface language (#22114): an extrude
//! that finds no profile, a fillet too large for its faces, a cut that removes nothing. The engine
//! words these in English, which scripts and logs keep. As with the mesh messages, the English
//! catalog text of each message is the engine's own wording with placeholders, so the catalog is
//! also what finds the message.
//!
//! A message is translated only as a whole, from its first word to its last. A text with a part the
//! catalog does not have keeps the engine's words, so no sentence is half translated.
//!
//! `model_open_end`, `model_open_ends` and `model_tangent_chain` name commands and parameters for
//! scripts in English. The translations leave those out, for they are read in the interface.

use solidcraft_ui_text::Locale;

use super::LocaleNames;
use super::mesh_messages::{is_count, own_words};

/// Messages that are a text of their own.
const MESSAGES: &[&str] = &[
    "diagnostic.model_extrude_zero",
    "diagnostic.model_no_profile",
    "diagnostic.model_no_closed_profile",
    "diagnostic.model_open_end",
    "diagnostic.model_open_ends",
    "diagnostic.model_nothing_to_cut",
    "diagnostic.model_to_next_no_body",
    "diagnostic.model_through_all_no_body",
    "diagnostic.model_intersect_empty_profile",
    "diagnostic.model_intersect_empty_tools",
    "diagnostic.model_cut_nothing_profile",
    "diagnostic.model_cut_nothing_tools",
    "diagnostic.model_cut_all",
    "diagnostic.model_taper_closes",
    "diagnostic.model_hole_nothing",
    "diagnostic.model_blend_size",
    "diagnostic.model_no_edges",
    "diagnostic.model_edges_gone",
    "diagnostic.model_shell_thickness",
    "diagnostic.model_no_faces",
    "diagnostic.model_shell_no_room",
    "diagnostic.model_shell_all_faces",
    "diagnostic.model_shell_tangent_all",
    "diagnostic.model_shell_face_gone",
    "diagnostic.model_draft_angle",
    "diagnostic.model_draft_square",
    "diagnostic.model_offset_no_room",
    "diagnostic.model_hole_depth",
    "diagnostic.model_counterbore_width",
    "diagnostic.model_counterbore_depth",
    "diagnostic.model_countersink_width",
    "diagnostic.model_countersink_angle",
    "diagnostic.model_combine_itself",
    "diagnostic.model_combine_pieces",
    "diagnostic.model_split_misses",
    "diagnostic.model_split_nothing",
    "diagnostic.model_join_surface",
    "diagnostic.model_cut_open",
    "diagnostic.model_intersect_open",
    "diagnostic.model_cut_surface",
    "diagnostic.model_intersect_surface",
    "diagnostic.model_closed_surface",
    "diagnostic.model_revolve_angle",
    "diagnostic.model_revolve_crosses",
    "diagnostic.model_pattern_count",
    "diagnostic.model_pattern_direction_count",
    "diagnostic.model_pattern_sketch",
    "diagnostic.model_no_features",
    "diagnostic.model_loft_profile",
    "diagnostic.model_pipe_wall",
    "diagnostic.model_no_body",
    "diagnostic.model_distance_zero",
];

/// A blend larger than its faces allow, the first part of that refusal ([`too_large`]).
const TOO_LARGE: [&str; 2] = ["diagnostic.model_fillet_too_large", "diagnostic.model_chamfer_too_large"];
/// Its second part, the edge it stops at and the face that limits it.
const BLEND_PLACES: [&str; 2] = ["diagnostic.model_blend_edge", "diagnostic.model_blend_face"];
/// Its third part, the reason (`RoomReason::words_for`).
const REASONS: &[&str] = &[
    "diagnostic.model_fillet_ball",
    "diagnostic.model_fillet_contact",
    "diagnostic.model_fillet_face",
    "diagnostic.model_chamfer_offset",
    "diagnostic.model_chamfer_contact",
    "diagnostic.model_chamfer_face",
    "diagnostic.model_blend_overlap",
    "diagnostic.model_blend_breaks_through",
];
/// Its fourth part, a size that does fit.
const FITS: &[&str] =
    &["diagnostic.model_fits_radius", "diagnostic.model_fits_distance", "diagnostic.model_builds_radius", "diagnostic.model_builds_distance"];
/// Its last part, the edges Tangent Chain added to the picked ones.
const TANGENT_CHAIN: &str = "diagnostic.model_tangent_chain";

/// The engine's words before some of these messages. The translations read without them. None stands
/// before a message that begins with a name, so there such words are part of the name.
const LEAD_INS: &[&str] =
    &["invalid input: ", "the operation failed: ", "not supported yet: ", "fillet: ", "chamfer: ", "shell: ", "offset faces: ", "draft: "];

/// `text` in the interface language, where it is one of these messages and this language has it.
pub(super) fn translate(locale: Locale, text: &str) -> Option<String> {
    let mut message = text;
    while let Some(rest) = LEAD_INS.iter().find_map(|words| message.strip_prefix(words)) {
        message = rest;
    }
    let begins_with_name = |id: &'static str| own_words(locale, id).is_some_and(|words| words.starts_with('{'));
    MESSAGES.iter().find_map(|&id| any_of(locale, &[id], if begins_with_name(id) { text } else { message })).or_else(|| too_large(locale, message))
}

/// A fillet or chamfer larger than the faces beside its edges allow. The engine writes one sentence
/// of several parts, and each part is a sentence of its own in the catalog.
fn too_large(locale: Locale, text: &str) -> Option<String> {
    let (id, mut rest) = TOO_LARGE.iter().find_map(|&id| Some((id, text.strip_prefix(own_words(locale, id)?)?)))?;
    // Read from the last part to the first.
    let mut sentences = Vec::new();
    if let Some(before) = rest.strip_suffix(')').and_then(|rest| rest.strip_suffix(own_words(locale, TANGENT_CHAIN)?)?.strip_suffix(" (")) {
        sentences.push(locale.text(TANGENT_CHAIN).to_string());
        rest = before;
    }
    if let Some((before, fits)) = rest.rsplit_once("; ") {
        sentences.push(any_of(locale, FITS, fits)?);
        rest = before;
    }
    if let Some((before, reason)) = rest.split_once(": ") {
        sentences.push(any_of(locale, REASONS, reason)?);
        rest = before;
    }
    for id in BLEND_PLACES.into_iter().rev() {
        let (words, _) = own_words(locale, id)?.split_once('{')?;
        if let Some(start) = rest.rfind(words) {
            sentences.push(any_of(locale, &[id], &rest[start..])?);
            rest = rest[..start].strip_suffix(", ")?;
        }
    }
    sentences.push(locale.text(id).to_string());
    // Right-to-left text comes in the order egui draws, where the first sentence stands last.
    if !solidcraft_ui_text::bidi::has_rtl(&sentences[0]) {
        sentences.reverse();
    }
    // An ideographic full stop brings its own space.
    rest.is_empty().then(|| sentences.join(" ").replace("。 ", "。"))
}

/// `text` in the interface language, where it is one of the messages `ids`.
fn any_of(locale: Locale, ids: &[&'static str], text: &str) -> Option<String> {
    ids.iter().find_map(|&id| {
        let mut values = Vec::new();
        for (name, value) in filled_in(own_words(locale, id)?, text)? {
            values.push((name, shown(locale, name, value)?));
        }
        let values: Vec<_> = values.iter().map(|(name, shown)| (*name, shown.as_str())).collect();
        Some(locale.format(id, &values))
    })
}

/// What stands in `text` for each placeholder of `template`, where `text` is that message and
/// nothing else. A name can hold any words, the message's own too, so it runs to the last place
/// the template goes on.
fn filled_in<'a>(template: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let mut pieces = template.split('{');
    let mut after = text.strip_prefix(pieces.next()?)?;
    let mut pieces = pieces.peekable();
    let mut values = Vec::new();
    while let Some(piece) = pieces.next() {
        let (name, words) = piece.split_once('}')?;
        let (value, rest) = if pieces.peek().is_none() {
            (after.strip_suffix(words)?, "")
        } else if is_name(name) {
            after.rsplit_once(words)?
        } else {
            after.split_once(words)?
        };
        values.push((name, value));
        after = rest;
    }
    after.is_empty().then_some(values)
}

fn is_name(placeholder: &str) -> bool {
    matches!(placeholder, "body" | "sketch")
}

/// The value of a placeholder as the interface shows it; `None` when it is not one the engine
/// writes there, so the text only looks like the message.
fn shown(locale: Locale, placeholder: &str, value: &str) -> Option<String> {
    let known = match placeholder {
        // Another message before this one would read as part of the name.
        _ if is_name(placeholder) => return (!value.is_empty() && !value.contains(": ") && !value.contains("; ")).then(|| locale.given_name(value)),
        "points" => return points(value),
        "at" => is_point(value),
        "count" | "direction" => is_count(value),
        "length" => {
            value.split_once(' ').is_some_and(|(number, unit)| is_number(number) && !unit.is_empty() && unit.chars().all(char::is_alphabetic))
        }
        _ => is_number(value),
    };
    known.then(|| value.to_string())
}

/// The engine's list of points, `(0, 0), (4, 0) and (4, 5)` or `(0, 0), (4, 0) and 3 more`, without
/// its English words.
fn points(list: &str) -> Option<String> {
    let (first, last) = list.rsplit_once(" and ")?;
    let shown = if last.strip_suffix(" more").is_some_and(is_count) { format!("{first}, …") } else { format!("{first}, {last}") };
    let mut points = shown.trim_end_matches(", …").split_inclusive(')').map(|point| point.trim_start_matches(", "));
    points.all(is_point).then_some(shown)
}

/// A point in the plane or in space: `(x, y)`, `(x, y, z)` or `[x, y, z]`.
fn is_point(text: &str) -> bool {
    let inside = |open, close| text.strip_prefix(open)?.strip_suffix(close);
    inside('(', ')').or_else(|| inside('[', ']')).is_some_and(|numbers| {
        let numbers: Vec<_> = numbers.split(", ").collect();
        matches!(numbers.len(), 2 | 3) && numbers.into_iter().all(is_number)
    })
}

fn is_number(text: &str) -> bool {
    text.ends_with(|c: char| c.is_ascii_digit()) && text.parse::<f64>().is_ok_and(f64::is_finite)
}

#[cfg(test)]
#[path = "modeling_messages_tests.rs"]
mod tests;

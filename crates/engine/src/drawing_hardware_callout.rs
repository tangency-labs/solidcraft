//! What a hardware callout (#20112, [`solidcraft_doc::drawing::hardware_callout`]) says and points at
//! now, for the sheet and for `drawing.note.inspect`: its text read from the hardware record in the
//! drawing's unit and language, and, on a flat pattern view, where its hole is in the flat. Both are
//! none when the hole is lost, so the note keeps its saved text and draws no leader there.

use solidcraft_doc::display_units::DecimalMarker;
use solidcraft_doc::drawing::hardware_callout::{self, HardwareRef};
use solidcraft_doc::drawing::hole_callout::{CountPlace, DEFAULT_DECIMALS, TextStyle};
use solidcraft_doc::drawing::note::Note;
use solidcraft_doc::drawing::{Drawing, Units};
use solidcraft_doc::hardware_catalog::HardwareKind;
use solidcraft_doc::tolerance::Repeat;
use solidcraft_doc::{Document, ModelState, expr};
use solidcraft_kernel::api::record::Vec2;
use std::sync::{Arc, Weak};

use crate::Session;

/// How a callout's numbers and words are written: in the drawing's fixed unit (else the design's), as a
/// hole callout's are, and its language.
pub(crate) fn style(s: &Session, d: &Drawing) -> TextStyle {
    let units = match &d.units {
        Units::Fixed { unit } => unit.clone(),
        _ => expr::length_unit_or_mm(&s.doc.units).to_string(),
    };
    text_style(units, DEFAULT_DECIMALS, d.language.clone(), Default::default(), (d.decimal_marker(), d.repeat()), d.prints_as_saved)
}

/// A callout's style: its numbers with the decimal mark of `signs` and its count with the sign after it
/// (the drawing's), and a through hole's word the drawing message [`THROUGH`] in `language` (#22084), or,
/// `as_saved`, the word an older drawing's callouts had.
pub(crate) fn text_style(
    units: String,
    decimals: u8,
    language: String,
    count: CountPlace,
    signs: (DecimalMarker, Repeat),
    as_saved: bool,
) -> TextStyle {
    let (marker, repeat) = signs;
    let through = if as_saved { saved_through(&language) } else { through(&language) }.to_string();
    TextStyle { units, decimals, language, count, marker, repeat, through }
}

/// What drawing `d` calls hardware of `kind` in a callout, in capitals: the message of its kind in the
/// drawing's language, or the name before it was one in an older drawing
/// ([`Drawing::prints_as_saved`]) and where no catalog has the message.
pub(crate) fn kind_name(d: &Drawing, kind: HardwareKind) -> &'static str {
    let message = match kind {
        HardwareKind::Nut => "drawing.paper.callout.nut",
        HardwareKind::FlushNut => "drawing.paper.callout.flush_nut",
        HardwareKind::Stud => "drawing.paper.callout.stud",
        HardwareKind::Standoff => "drawing.paper.callout.standoff",
    };
    let now = if d.prints_as_saved { None } else { crate::paper_words::translated(&d.language, message) };
    now.unwrap_or_else(|| hardware_callout::saved_name(kind, &d.language))
}

/// A through hole's word in `language`: its catalog's, else, where the host installs no catalogs
/// (the command line), German's DURCH, which callouts printed before the word was a message, else
/// the English.
fn through(language: &str) -> &'static str {
    crate::paper_words::translated(language, THROUGH).unwrap_or_else(|| saved_through(language))
}

/// A through hole's word before it was a drawing message: German's, and English for any other language.
fn saved_through(language: &str) -> &'static str {
    let german = language.split(['-', '_']).next().is_some_and(|base| base.eq_ignore_ascii_case("de"));
    if german { "DURCH" } else { "THRU" }
}

/// The drawing message a through hole's callout line ends with.
pub(crate) const THROUGH: &str = "drawing.paper.callout.through";

/// What `note` says now when it reads a hardware hole that is still there, in the drawing's fixed unit
/// (else the design's) and its language.
pub(crate) fn text(s: &Session, d: &Drawing, note: &Note) -> Option<String> {
    let hole = note.hardware.as_ref()?;
    let state = s.model.state();
    let read = hardware_callout::read(&state.surface_sheets, hole).ok()?;
    hardware_callout::text(&read, kind_name(d, read.kind), &style(s, d)).ok().map(|lines| lines.join("\n"))
}

/// Where the hole `note` reads is on its flat pattern view's plane, turned as the view turns its flat:
/// none for a note on any other view, or when the flat has no such hole.
pub(crate) fn flat_tip(s: &Session, d: &Drawing, note: &Note, cmd: &str) -> Option<Vec2> {
    let HardwareRef { feature, copy } = note.hardware?;
    let view = d.resolve_view(note.anchor.view()?).ok()?;
    let of = view.flat?;
    crate::drawing_view::flat(s, &of, view.rotation, cmd).ok()?.hardware_at(feature, copy)
}

/// The press-in hardware holes of view `view` of `d` that a callout can name, each as its feature, its copy
/// number and the text a callout of it would say now. On a flat pattern view they are its body's, in the order
/// the flat pattern lists them; on a view of the model, every hole whose circular edge is on a flat panel of
/// the folded sheet, where a callout's leader can end. None for a view that can't be read.
///
/// A view's edit panel asks on every frame, and a view of the model lays out each sheet that has hardware to
/// find its holes' edges: the list of a drawing of the design is kept ([`HolesAnswer`]) until the design, its
/// model or the view asked about changes.
pub fn holes(s: &Session, d: &Drawing, view: u64) -> Vec<(u64, u32, String)> {
    let state = s.model.state();
    // Only a drawing the design holds is the one the design's address stands for.
    if s.doc.drawing(d.id).is_none_or(|own| !std::ptr::eq(Arc::as_ptr(own), d)) {
        return holes_now(s, d, &state, view);
    }
    let Ok(mut answer) = s.hardware_holes_cache.lock() else { return holes_now(s, d, &state, view) };
    if let Some(kept) = answer.as_ref().filter(|a| a.view == view && a.doc.as_ptr() == Arc::as_ptr(&s.doc) && a.state.as_ptr() == Arc::as_ptr(&state))
    {
        return kept.holes.clone();
    }
    let holes = holes_now(s, d, &state, view);
    *answer = Some(HolesAnswer { doc: Arc::downgrade(&s.doc), state: Arc::downgrade(&state), view, holes: holes.clone() });
    holes
}

/// The last list [`holes`] worked out for a drawing of the design: the design and the model state it was read
/// from, and the view. Both are held weakly: their allocations are not handed to another value while the
/// answer lives, and an edit in place (`Arc::make_mut`) moves a weakly held value to an allocation of its own,
/// so an answer is never given for a design or a model it was not read from. The session lets it go before it
/// edits its design in place, so that edit stays in place.
pub(crate) struct HolesAnswer {
    doc: Weak<Document>,
    state: Weak<ModelState>,
    view: u64,
    holes: Vec<(u64, u32, String)>,
}

/// [`holes`] worked out now, from the model state `state`.
fn holes_now(s: &Session, d: &Drawing, state: &ModelState, view: u64) -> Vec<(u64, u32, String)> {
    #[cfg(test)]
    crate::tests::hardware_holes_read::record();
    let Ok(resolved) = d.resolve_view(view) else { return Vec::new() };
    let style = style(s, d);
    let mut seen: Vec<(u64, u32)> = Vec::new();
    match resolved.flat {
        Some(of) => {
            // The holes the flat pattern lists, read without working out the whole flat on every frame.
            let Ok(hardware) = crate::cmd::flat_hardware(s, Some(&of.body), "drawing.hardware_callout.add") else { return Vec::new() };
            seen = hardware;
        }
        None => {
            // A feature's holes are numbered in the sheet that has them first, as `hardware_callout::read` does.
            let mut done: Vec<u64> = Vec::new();
            for sheet in &state.surface_sheets {
                let own: Vec<(u64, u32)> = sheet.hardware_copies().into_iter().map(|(h, copy)| (h.feature, copy)).collect();
                let edges = sheet.hardware_edge_points();
                let fresh: Vec<u64> = own.iter().map(|(f, _)| *f).filter(|f| !done.contains(f)).collect();
                seen.extend(own.iter().zip(&edges).filter(|((f, _), e)| e.is_some() && fresh.contains(f)).map(|(h, _)| *h));
                done.extend(fresh);
            }
        }
    }
    seen.into_iter()
        .filter_map(|(feature, copy)| {
            let read = hardware_callout::read(&state.surface_sheets, &HardwareRef { feature, copy }).ok()?;
            Some((feature, copy, hardware_callout::text(&read, kind_name(d, read.kind), &style).ok()?.join(" ")))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A through hole's word follows the drawing's language (#22084): a catalog's word, a regional
    /// tag its base language's, German DURCH where its catalog lacks the word, and the English for a
    /// language no catalog has.
    #[test]
    fn a_through_holes_word_follows_the_language() {
        crate::paper_words::install_test_catalogs();
        let word =
            |language: &str| text_style("mm".into(), 2, language.into(), CountPlace::default(), (DecimalMarker::Point, Repeat::Times), false).through;
        for (language, expected) in
            [("fr", "DÉBOUCHANT"), ("fr-CA", "DÉBOUCHANT"), ("zh", "通孔"), ("de-AT", "DURCH"), ("en-GB", "THRU"), ("sw", "THRU")]
        {
            assert_eq!(word(language), expected, "{language}");
        }
    }
}

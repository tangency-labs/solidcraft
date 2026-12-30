//! `document.standards` with a `standard` (#40777): the switch of the whole design to one standard.
//!
//! The switch is worked out on a copy of the design and compared with the design as it is. A preview
//! (`dry_run`) returns that comparison and the switch then takes the copy, so both name the same
//! things. Nothing is converted but the welds' symbols, by the rules of `weld.standard`: a design
//! whose welds can't follow keeps them as they are, says which one is in the way, and switches the rest.
//!
//! No drawing is written to. Each reads the design's choice through
//! [`Document::share_design_standard`], so undoing the switch leaves the drawings' own steps alone.

use solidcraft_doc::design_standard::{AUTOMATIC, Areas, DesignStandard, Saved, WeldSymbols};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::gdt::Attention;
use solidcraft_doc::weld::SYMBOL_STANDARDS;
use solidcraft_doc::weld_tolerance::Family;
use solidcraft_doc::{Document, ids};
use solidcraft_geom::gdt::Standard;

use super::standards::{symbols_edition, tolerances_edition};
use crate::Session;
use crate::schema::standards::{
    AreaOutcome, DesignArea, DesignStandardInUse, DesignStandardName, StandardAttention, StandardChange, StandardRefusal,
};

/// The standard the whole design follows, with what of it can't be read.
pub(super) fn in_use(doc: &Document) -> DesignStandardInUse {
    let Some(chosen) = &doc.design_standard else { return DesignStandardInUse { id: AUTOMATIC.into(), known: true, unreadable: Vec::new() } };
    let Areas { model_tolerances, drawing_tolerances, drawing_numbers, weld_symbols, first_choice, newer } = &chosen.areas;
    let unread = [
        ("model_tolerances", model_tolerances.as_ref().and_then(Saved::newer_name)),
        ("drawing_tolerances", drawing_tolerances.as_ref().and_then(Saved::newer_name)),
        ("drawing_numbers", drawing_numbers.as_ref().and_then(Saved::newer_name)),
        ("weld_symbols", weld_symbols.as_ref().and_then(Saved::newer_name)),
        ("first_choice", first_choice.as_ref().and_then(Saved::newer_name)),
    ];
    let unread = unread.into_iter().filter(|(_, name)| name.is_some()).map(|(area, _)| area);
    DesignStandardInUse {
        id: chosen.id.clone(),
        known: chosen.id == AUTOMATIC || DesignStandard::built_in(&chosen.id).is_some(),
        unreadable: unread.chain(newer.keys().map(String::as_str)).map(str::to_owned).collect(),
    }
}

/// The design of `s` with `standard` in every area but those in `keep`, and why its welds stay
/// behind when they do.
pub(super) fn switched(s: &Session, standard: DesignStandardName, keep: &[DesignArea]) -> (Document, Option<StandardRefusal>) {
    let mut doc = (*s.doc).clone();
    let kept = |area| keep.contains(&area);
    let before = s.doc.standard_areas().cloned().unwrap_or_default();
    let mut refused = None;
    let mut chosen = match DesignStandard::built_in(standard.id()) {
        Some(mut chosen) => {
            let areas = &mut chosen.areas;
            // An area by the units stays what it is now, whatever units come later. A drawing goes on
            // by its first sheet, as each can have another.
            if kept(DesignArea::ModelTolerances) {
                areas.model_tolerances = before.model_tolerances.clone().or_else(|| Some(Saved::Known(s.doc.model_standard())));
            }
            if kept(DesignArea::FirstChoice) {
                areas.first_choice = before.first_choice.clone().or_else(|| Some(Saved::Known(s.doc.first_choice())));
            }
            chosen
        }
        // Automatic: an area that was given a standard before and stays keeps it.
        None => DesignStandard {
            id: AUTOMATIC.into(),
            revision: 1,
            areas: Areas {
                model_tolerances: before.model_tolerances.clone().filter(|_| kept(DesignArea::ModelTolerances)),
                first_choice: before.first_choice.clone().filter(|_| kept(DesignArea::FirstChoice)),
                ..Areas::default()
            },
            newer: Default::default(),
        },
    };
    if kept(DesignArea::Drawings) {
        chosen.areas.drawing_tolerances = before.drawing_tolerances.clone();
        chosen.areas.drawing_numbers = before.drawing_numbers.clone();
    }
    if kept(DesignArea::WeldSymbols) {
        chosen.areas.weld_symbols = before.weld_symbols.clone();
    } else {
        match weld_symbols(s, standard) {
            Ok(Welds::Stay) => {}
            Ok(Welds::New(word)) => chosen.areas.weld_symbols = Some(Saved::Known(WeldSymbols(word))),
            Ok(Welds::Converted(word, welds)) => {
                doc.welds = welds;
                doc.weld_standard = Some(word.into());
            }
            Err((weld, why)) => {
                chosen.areas.weld_symbols = before.weld_symbols.clone();
                refused = Some(StandardRefusal { weld, why });
            }
        }
    }
    doc.design_standard = (chosen.id != AUTOMATIC || chosen.areas != Areas::default()).then_some(chosen);
    doc.share_design_standard();
    (doc, refused)
}

/// What the welds do in a switch.
enum Welds {
    /// They have the standard asked for, or none is asked for.
    Stay,
    /// None has to change: only new ones have to take these symbols.
    New(&'static str),
    /// They change to these symbols, and the design's own weld standard with them.
    Converted(&'static str, Vec<solidcraft_doc::weld::WeldRecord>),
}

/// The welds under `standard`, or the one that can't follow and why. Welds drawn to either system of
/// ISO 2553 are ISO welds and stay with it.
fn weld_symbols(s: &Session, standard: DesignStandardName) -> Result<Welds, (u64, String)> {
    let (family, word) = match standard {
        DesignStandardName::Automatic => return Ok(Welds::Stay),
        DesignStandardName::Iso => (Family::Iso, "iso2553_2019_a"),
        DesignStandardName::Asme => (Family::Aws, "aws_a2_4_2020"),
    };
    let doc = &*s.doc;
    let follow = doc.welds.iter().all(|weld| Family::of(&weld.settings.symbol_standard) == family);
    match &doc.weld_standard {
        Some(own) if follow && Family::of(own) == family => Ok(Welds::Stay),
        Some(_) if doc.welds.is_empty() => Ok(Welds::New(word)),
        None if follow => {
            let used = doc.welds.first().and_then(|weld| SYMBOL_STANDARDS.iter().copied().find(|word| *word == weld.settings.symbol_standard));
            Ok(Welds::New(used.unwrap_or(word)))
        }
        _ => super::weld::in_standard(s, word).map(|welds| Welds::Converted(word, welds)),
    }
}

/// What differs between the design as it is and as [`switched`] makes it, area by area.
pub(super) fn changes(before: &Document, after: &Document, keep: &[DesignArea], refused: Option<StandardRefusal>) -> Vec<StandardChange> {
    let mut out = vec![model_tolerances(before, after), drawings(before, after), welds(before, after), first_choice(before, after)];
    for change in &mut out {
        if keep.contains(&change.area) {
            change.outcome = AreaOutcome::Kept;
        }
    }
    if let (Some(refused), Some(change)) = (refused, out.iter_mut().find(|change| change.area == DesignArea::WeldSymbols)) {
        change.outcome = AreaOutcome::Refused;
        change.refused = Some(refused);
    }
    out
}

fn change(area: DesignArea, changed: bool, before: Option<String>, after: Option<String>) -> StandardChange {
    let outcome = if changed { AreaOutcome::Changed } else { AreaOutcome::Unchanged };
    StandardChange {
        area,
        outcome,
        before,
        after,
        tolerances: 0,
        drawings: Vec::new(),
        welds: Vec::new(),
        needs_attention: Vec::new(),
        refused: None,
    }
}

fn model_tolerances(before: &Document, after: &Document) -> StandardChange {
    let edition = |doc: &Document| Some(tolerances_edition(doc.model_standard()).to_owned());
    // Every component can have chosen its own.
    let follows = std::iter::once(0).chain(before.components.iter().map(|c| c.id)).any(|c| !before.annotations.standards.contains_key(&c));
    let changed = follows && before.model_standard() != after.model_standard();
    let mut out = change(DesignArea::ModelTolerances, changed, edition(before), edition(after));
    let read = before.annotations.planes.iter().filter(|p| before.annotation_standard(p.component) != after.annotation_standard(p.component));
    out.tolerances = read.map(|p| p.frames.len() + p.datums.len()).sum();
    let refused = |doc: &Document| -> Vec<(u64, String)> {
        let findings = doc.annotations.findings(doc.model_standard()).into_iter();
        findings
            .filter_map(|finding| match finding {
                Attention::InvalidFrame { frame, why } => Some((frame, why)),
                _ => None,
            })
            .collect()
    };
    let was = refused(before);
    let new = refused(after).into_iter().filter(|(frame, _)| !was.iter().any(|(f, _)| f == frame));
    out.needs_attention = new.map(|(frame, why)| StandardAttention { frame: Some(frame), drawing: None, drawing_frame: None, why }).collect();
    out
}

fn drawings(before: &Document, after: &Document) -> StandardChange {
    // One standard for all of them, when it is one.
    let edition = |doc: &Document| {
        let mut all = doc.drawings.iter().map(|d| d.gdt_standard_in_use());
        let first: Standard = all.next()?;
        all.all(|standard| standard == first).then(|| tolerances_edition(first).to_owned())
    };
    let mut out = change(DesignArea::Drawings, false, edition(before), edition(after));
    for (was, now) in before.drawings.iter().filter_map(|was| Some((was, after.drawing(was.id)?))) {
        let reads = was.gdt_standard_in_use() != now.gdt_standard_in_use();
        if !reads && was.drafting_profile() == now.drafting_profile() {
            continue;
        }
        let id = ids::encode(was.id);
        if reads {
            out.tolerances += was.feature_frames.iter().count() + was.datum_features.iter().count();
        }
        out.needs_attention.extend(newly_refused(was, now, &id));
        out.drawings.push(id);
    }
    if !out.drawings.is_empty() {
        out.outcome = AreaOutcome::Changed;
    }
    // A design with no drawing yet follows it with the next one.
    let areas = |doc: &Document| doc.standard_areas().map(|a| (a.drawing_tolerances.clone(), a.drawing_numbers.clone()));
    if before.drawings.is_empty() && areas(before) != areas(after) {
        out.outcome = AreaOutcome::Changed;
        out.after = after.standard_areas().and_then(|a| a.drawing_tolerances.as_ref()?.known()).map(|s| tolerances_edition(*s).to_owned());
    }
    out
}

/// The frames of the drawing `id` that it refuses `now` and `was` not refusing.
fn newly_refused(was: &Drawing, now: &Drawing, id: &str) -> Vec<StandardAttention> {
    let refused = |frame| Some((was.check_frame(frame).is_ok(), now.check_frame(frame).err()?));
    let frames = now.feature_frames.iter().filter_map(|frame| match refused(frame)? {
        (true, why) => Some((frame.id, why)),
        (false, _) => None,
    });
    let item = |(frame, why)| StandardAttention { frame: None, drawing: Some(id.to_owned()), drawing_frame: Some(ids::encode(frame)), why };
    frames.map(item).collect()
}

fn welds(before: &Document, after: &Document) -> StandardChange {
    // The design's, or the one of all its welds, when it is one.
    let edition = |doc: &Document| {
        let of_welds = || {
            let mut all = doc.welds.iter().map(|w| symbols_edition(&w.settings.symbol_standard));
            let first = all.next()?;
            all.all(|edition| edition == first).then_some(first)
        };
        doc.weld_standard_in_use().map(symbols_edition).or_else(of_welds).map(str::to_owned)
    };
    let symbols = |doc: &Document| -> Vec<(u64, String)> { doc.welds.iter().map(|w| (w.id, w.settings.symbol_standard.clone())).collect() };
    let was = symbols(before);
    let new = symbols(after).into_iter().filter(|weld| !was.contains(weld)).map(|(id, _)| id);
    let changed = before.weld_standard_in_use() != after.weld_standard_in_use();
    let mut out = change(DesignArea::WeldSymbols, changed, edition(before), edition(after));
    out.welds = new.collect();
    if !out.welds.is_empty() {
        out.outcome = AreaOutcome::Changed;
    }
    out
}

fn first_choice(before: &Document, after: &Document) -> StandardChange {
    let word = |doc: &Document| doc.first_choice().word().to_owned();
    let (was, now) = (word(before), word(after));
    change(DesignArea::FirstChoice, was != now, Some(was), Some(now))
}

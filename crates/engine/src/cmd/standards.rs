//! `document.standards` (#40774): which standard each part of the design reads by, where that comes
//! from, and what doesn't match. Each answer is the rule's own that uses it: the model's tolerances
//! as [`Annotations::standard_in_use`] reads them, a drawing's as [`Drawing::gdt_standard_in_use`]
//! and [`Drawing::drafting_profile`] do, the welds' as each weld keeps them. Nothing is changed.
//!
//! [`Annotations::standard_in_use`]: solidcraft_doc::annotations::Annotations::standard_in_use
//! [`Drawing::gdt_standard_in_use`]: solidcraft_doc::drawing::Drawing::gdt_standard_in_use
//! [`Drawing::drafting_profile`]: solidcraft_doc::drawing::Drawing::drafting_profile

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::annotations::AnnotationPlane;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::weld::drawn_convention;
use solidcraft_doc::weld_tolerance::Family;
use solidcraft_doc::{Document, ids};
use solidcraft_geom::drawing_view::Projection;
use solidcraft_geom::gdt::Standard;

use super::CommandSpec;
use super::drawing_manual_weld::standard_word as convention_word;
use crate::schema::drawing_gdt::standard_word;
use crate::schema::standards::{
    StandardArea, StandardFinding, StandardFindingKind, StandardInUse, StandardSource, StandardsParams, StandardsResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const STANDARDS: &str = "document.standards";
const CONTRACT: TypedContract<StandardsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(STANDARDS, "Standards", crate::checked!("document.standards", standards))
    .any_part()
    .icon("settings")
    .noundo()
    .read_only()
    .doc_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<StandardsResult>)
    .params("→ {standards: [{area, value, edition, source, component?, drawing?, welds?}], findings: [{kind, drawing, value, against, components?, why, fix}]}: which standard each part of the design reads by. area is one of model_tolerances, weld_symbols, weld_limits, then for each drawing drawing_tolerances, drawing_numbers, drawing_projection and, when it has any, drawing_weld_symbols. source says where the value comes from: chosen (saved with the design, the weld or the drawing), units (the design's units), paper (the size of the drawing's first sheet), tolerances (the drawing's tolerances), numbers (the drawing's numbers), symbols (the welds' symbols) or preference (the design has none, value is null: a new weld takes the person's preference). A model_tolerances row with no component applies to every component that has no row of its own. findings lists what doesn't match: drawing_differs_from_model (the model has tolerances or dimensions that read by another standard than the drawing that draws them), numbers_differ_from_tolerances (a drawing writes its numbers by one standard and its tolerances by another) and weld_symbols_differ_from_model (a drawing draws weld symbols to another standard than the design's welds). To change one: annotation.standard, weld.standard, drawing.gdt.standard, drawing.set. Read-only: the same design always gives the same answer.")];

fn standards(s: &mut Session, p: &Value) -> Result<Value> {
    let StandardsParams {} = crate::schema::read(STANDARDS, p)?;
    serde_json::to_value(read(&s.doc)).map_err(EngineError::from)
}

fn read(doc: &Document) -> StandardsResult {
    let mut standards = model_tolerances(doc);
    standards.extend(welds(doc));
    let mut findings = Vec::new();
    for d in &doc.drawings {
        standards.extend(drawing(d));
        findings.extend(differs_from_model(doc, d));
        findings.extend(numbers_differ(d));
        findings.extend(weld_symbols_differ(doc, d));
    }
    StandardsResult { standards, findings, param_warnings: Vec::new() }
}

fn row(area: StandardArea, value: Option<&str>, edition: Option<&str>, source: StandardSource) -> StandardInUse {
    let text = |t: Option<&str>| t.filter(|t| !t.is_empty()).map(str::to_owned);
    StandardInUse { area, value: text(value), edition: text(edition), source, component: None, drawing: None, welds: Vec::new() }
}

fn tolerances_edition(standard: Standard) -> &'static str {
    match standard {
        Standard::Iso1101_2017Iso5459_2024 => "ISO 1101:2017, ISO 5459:2024",
        Standard::AsmeY14_5_2018 => "ASME Y14.5-2018",
    }
}

/// The edition of a weld symbol standard, by the word a weld keeps for it.
fn symbols_edition(word: &str) -> &'static str {
    if Family::of(word) == Family::Aws { "AWS A2.4:2020" } else { "ISO 2553:2019" }
}

/// The word and the edition of the limits a weld of `family` is built by: the standard most of
/// [`solidcraft_doc::weld_tolerance`]'s rows for it come from.
fn limits(family: Family) -> (&'static str, &'static str) {
    match family {
        Family::Iso => ("iso5817", "ISO 5817:2023"),
        Family::IsoAluminium => ("iso10042", "ISO 10042:2018"),
        Family::Aws => ("aws_d1_1", "AWS D1.1:2025"),
    }
}

/// The standard by the design's units, unless every component has chosen one, then each choice.
fn model_tolerances(doc: &Document) -> Vec<StandardInUse> {
    let area = StandardArea::ModelTolerances;
    let components = || std::iter::once(0).chain(doc.components.iter().map(|c| c.id));
    let mut out = Vec::new();
    if let Some(free) = components().find(|c| !doc.annotations.standards.contains_key(c)) {
        let standard = doc.annotations.standard_in_use(free, &doc.units);
        out.push(row(area, Some(standard_word(standard)), Some(tolerances_edition(standard)), StandardSource::Units));
    }
    for component in components() {
        if let Some(&standard) = doc.annotations.standards.get(&component) {
            let chosen = row(area, Some(standard_word(standard)), Some(tolerances_edition(standard)), StandardSource::Chosen);
            out.push(StandardInUse { component: Some(component), ..chosen });
        }
    }
    out
}

/// The welds' symbols and limits. A design with a standard of its own has one row for each; one
/// from before it had that choice may hold welds of several standards, and lists each.
fn welds(doc: &Document) -> Vec<StandardInUse> {
    let mut symbols: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    let mut families: BTreeMap<&str, (&str, StandardSource, Vec<u64>)> = BTreeMap::new();
    if let Some(standard) = &doc.weld_standard {
        symbols.insert(standard, Vec::new());
    }
    for weld in &doc.welds {
        let settings = &weld.settings;
        symbols.entry(&settings.symbol_standard).or_default().push(weld.id);
        let family = Family::of_weld(&settings.symbol_standard, settings.quality.as_deref());
        let (word, edition) = limits(family);
        // A weld whose quality names ISO 10042 chose those limits; the others follow its symbol.
        let source = if family == Family::IsoAluminium { StandardSource::Chosen } else { StandardSource::Symbols };
        families.entry(word).or_insert((edition, source, Vec::new())).2.push(weld.id);
    }
    if let (Some(standard), true) = (&doc.weld_standard, families.is_empty()) {
        let (word, edition) = limits(Family::of(standard));
        families.insert(word, (edition, StandardSource::Symbols, Vec::new()));
    }
    let area = StandardArea::WeldSymbols;
    let mut out = Vec::new();
    if symbols.is_empty() {
        out.push(row(area, None, None, StandardSource::Preference));
    }
    let several = symbols.len() > 1;
    for (word, ids) in symbols {
        let chosen = row(area, Some(word), Some(symbols_edition(word)), StandardSource::Chosen);
        out.push(StandardInUse { welds: if several { ids } else { Vec::new() }, ..chosen });
    }
    let several = families.len() > 1;
    for (word, (edition, source, ids)) in families {
        let limits = row(StandardArea::WeldLimits, Some(word), Some(edition), source);
        out.push(StandardInUse { welds: if several { ids } else { Vec::new() }, ..limits });
    }
    out
}

fn drawing(d: &Drawing) -> Vec<StandardInUse> {
    use StandardSource::{Chosen, Numbers, Paper, Tolerances};
    let tolerances = d.gdt_standard_in_use();
    let mut out = vec![row(
        StandardArea::DrawingTolerances,
        Some(standard_word(tolerances)),
        Some(tolerances_edition(tolerances)),
        if d.gdt_standard.is_some() { Chosen } else { Paper },
    )];
    out.push(match d.readable_drafting_profile() {
        Ok(profile) => {
            let source = match (&d.drafting_profile, d.gdt_standard) {
                (Some(_), _) => Chosen,
                (None, Some(_)) => Tolerances,
                (None, None) => Paper,
            };
            row(StandardArea::DrawingNumbers, Some(&profile.id), Some(&profile.edition), source)
        }
        // A newer SolidCraft saved one that this one can't read.
        Err(_) => row(StandardArea::DrawingNumbers, None, None, Chosen),
    });
    let projection = match d.projection {
        Projection::First => "first",
        Projection::Third => "third",
    };
    out.push(row(StandardArea::DrawingProjection, Some(projection), None, Chosen));
    out.extend(drawn_weld_symbols(d).into_iter().map(|word| row(StandardArea::DrawingWeldSymbols, Some(word), Some(symbols_edition(word)), Numbers)));
    let id = ids::encode(d.id);
    out.into_iter().map(|row| StandardInUse { drawing: Some(id.clone()), ..row }).collect()
}

/// The standards `d` draws its weld symbols to, each once.
fn drawn_weld_symbols(d: &Drawing) -> BTreeSet<&'static str> {
    d.weld_annotations.iter().map(|w| convention_word(drawn_convention(d.drafting_profile(), w.system_b))).collect()
}

/// The components of this design `d` draws, with those placed in them; `None`: every one. A
/// drawing with no view yet, or a view that names no parts, draws every one.
fn drawn_components(doc: &Document, d: &Drawing) -> Option<BTreeSet<u64>> {
    let own = d.own_source();
    let views: Vec<_> = d.views.iter().filter_map(|view| d.resolve_view(view.id).ok()).collect();
    if views.is_empty() {
        return None;
    }
    let mut drawn = BTreeSet::new();
    for view in views.iter().filter(|view| Some(view.source) == own) {
        for path in view.occurrences.value.as_ref()?.iter() {
            let Some(placed) = path.last() else {
                // The design's own bodies, without its parts.
                drawn.insert(0);
                continue;
            };
            let mut open: Vec<u64> = doc.occurrences.iter().filter(|o| o.id == *placed).map(|o| o.component).collect();
            while let Some(component) = open.pop() {
                if drawn.insert(component) {
                    open.extend(doc.occurrences.iter().filter(|o| o.parent == component).map(|o| o.component));
                }
            }
        }
    }
    Some(drawn)
}

/// The model has annotations that read by another standard than the drawing that draws them.
fn differs_from_model(doc: &Document, d: &Drawing) -> Option<StandardFinding> {
    d.own_source()?;
    let standard = d.gdt_standard_in_use();
    let mut components: BTreeSet<u64> = doc.annotations.planes.iter().filter(|p| AnnotationPlane::has_pmi(p)).map(|p| p.component).collect();
    components.retain(|&c| doc.annotations.standard_in_use(c, &doc.units) != standard);
    if components.is_empty() {
        return None;
    }
    if let Some(drawn) = drawn_components(doc, d) {
        components.retain(|c| drawn.contains(c));
    }
    let model = doc.annotations.standard_in_use(*components.first()?, &doc.units);
    let (value, against) = (standard_word(standard), standard_word(model));
    Some(StandardFinding {
        kind: StandardFindingKind::DrawingDiffersFromModel,
        drawing: ids::encode(d.id),
        value: value.into(),
        against: against.into(),
        components: components.into_iter().collect(),
        why: format!("the drawing's tolerances read by {}, the model's by {}", tolerances_edition(standard), tolerances_edition(model)),
        fix: format!(
            "read both by one standard: open the drawing and run drawing.gdt.standard {{standard: {against}}}, or run annotation.standard {{component, standard: {value}}} for each component listed"
        ),
    })
}

/// The family a drafting profile's numbers follow, by the edition it names; none for a profile that
/// names neither.
fn numbers_family(edition: &str) -> Option<Standard> {
    if edition.starts_with("ASME") {
        Some(Standard::AsmeY14_5_2018)
    } else if edition.starts_with("ISO") {
        Some(Standard::Iso1101_2017Iso5459_2024)
    } else {
        None
    }
}

fn numbers_differ(d: &Drawing) -> Option<StandardFinding> {
    let profile = d.readable_drafting_profile().ok()?;
    let standard = d.gdt_standard_in_use();
    if numbers_family(&profile.edition)? == standard {
        return None;
    }
    Some(StandardFinding {
        kind: StandardFindingKind::NumbersDifferFromTolerances,
        drawing: ids::encode(d.id),
        value: profile.id.clone(),
        against: standard_word(standard).into(),
        components: Vec::new(),
        why: format!("the drawing's numbers are written by {}, its tolerances read by {}", profile.edition, tolerances_edition(standard)),
        fix: "open the drawing and change its numbers with drawing.set {profile}, or its tolerances with drawing.gdt.standard {standard}".into(),
    })
}

fn weld_symbols_differ(doc: &Document, d: &Drawing) -> Vec<StandardFinding> {
    let used: BTreeSet<&str> = doc.weld_standard.iter().chain(doc.welds.iter().map(|w| &w.settings.symbol_standard)).map(String::as_str).collect();
    let mut used = used.into_iter();
    // With several standards in the design there is no one to compare with.
    let (Some(design), None, Some(_)) = (used.next(), used.next(), d.own_source()) else { return Vec::new() };
    drawn_weld_symbols(d)
        .into_iter()
        .filter(|word| *word != design)
        .map(|word| StandardFinding {
            kind: StandardFindingKind::WeldSymbolsDifferFromModel,
            drawing: ids::encode(d.id),
            value: word.into(),
            against: design.into(),
            components: Vec::new(),
            why: format!("the drawing draws weld symbols as {word}, the design's welds are {design}"),
            fix: "the drawing's profile decides between AWS and ISO: change it with drawing.set {profile}, system A or B with drawing.manual_weld.edit {system_b}, or the design's welds with weld.standard".into(),
        })
        .collect()
}

#[cfg(test)]
#[path = "standards_tests.rs"]
mod tests;

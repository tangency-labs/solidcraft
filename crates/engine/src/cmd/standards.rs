//! `document.standards` (#40774): which standard each part of the design reads by, where that comes
//! from, and what doesn't match. Each answer is the rule's own that uses it: the model's tolerances
//! as [`Annotations::standard_in_use`] reads them, a drawing's as [`Drawing::gdt_standard_in_use`]
//! and [`Drawing::drafting_profile`] do, the welds' as each weld keeps them. Nothing is changed.
//!
//! [`Annotations::standard_in_use`]: solidcraft_doc::annotations::Annotations::standard_in_use
//! [`Drawing::gdt_standard_in_use`]: solidcraft_doc::drawing::Drawing::gdt_standard_in_use
//! [`Drawing::drafting_profile`]: solidcraft_doc::drawing::Drawing::drafting_profile

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::annotations::AnnotationPlane;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::weld::{AWS_PROFILE, drawn_convention};
use solidcraft_doc::weld_tolerance::Family;
use solidcraft_doc::{Document, ids};
use solidcraft_geom::cell::Projection;
use solidcraft_geom::gdt::Standard;

use super::CommandSpec;
use super::drawing_manual_weld::standard_word as convention_word;
use crate::drawing_view::{DrawnView, Filter};
use crate::schema::drawing_gdt::standard_word;
use crate::schema::standards::{StandardArea, StandardFinding, StandardFindingKind, StandardInUse, StandardSource, StandardsParams, StandardsResult};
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
    .params("→ {standards: [{area, value, edition, source, component?, drawing?, welds?}], findings: [{kind, drawing, value, against, components?, weld_symbols?, why, fix}]}: which standard each part of the design reads by. area is one of model_tolerances, weld_symbols, weld_limits, then for each drawing drawing_tolerances, drawing_numbers, drawing_projection and, when it has any, drawing_weld_symbols. source says where the value comes from: chosen (saved with the design, the weld or the drawing), units (the design's units), paper (the size of the drawing's first sheet), tolerances (the drawing's tolerances), numbers (the drawing's numbers), symbols (the welds' symbols) or preference (the design has none, value is null: a new weld takes the person's preference). A model_tolerances row with no component applies to every component that has no row of its own. findings lists what doesn't match: drawing_differs_from_model (the model has tolerances or dimensions that read by another standard than the drawing that draws them; a component that the drawing's views leave out isn't compared, and a drawing with no view yet is compared with every one), numbers_differ_from_tolerances (a drawing writes its numbers by one standard and its tolerances by another) and weld_symbols_differ_from_model (a drawing draws weld symbols, listed in weld_symbols, to another standard than the design's welds). To change one: annotation.standard, weld.standard, drawing.gdt.standard, drawing.set. Read-only.")];

fn standards(s: &mut Session, p: &Value) -> Result<Value> {
    let StandardsParams {} = crate::schema::read(STANDARDS, p)?;
    serde_json::to_value(read(s)).map_err(EngineError::from)
}

fn read(s: &Session) -> StandardsResult {
    let doc = &*s.doc;
    // The components whose annotations a drawing can be compared with, and their bodies where the
    // design places them: one walk however many drawings and views there are, and none before a
    // drawing reads by another standard.
    let annotated: BTreeSet<u64> = doc.annotations.planes.iter().filter(|p| AnnotationPlane::has_pmi(p)).map(|p| p.component).collect();
    let bodies = OnceCell::new();
    let bodies = || bodies.get_or_init(|| placed_bodies(s, &annotated)).as_slice();
    let mut standards = model_tolerances(doc);
    standards.extend(welds(doc));
    let mut findings = Vec::new();
    for d in &doc.drawings {
        standards.extend(drawing(d));
        findings.extend(differs_from_model(s, d, &annotated, bodies));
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
    out.extend(drawn_weld_symbols(d).into_keys().map(|word| row(StandardArea::DrawingWeldSymbols, Some(word), Some(symbols_edition(word)), Numbers)));
    let id = ids::encode(d.id);
    out.into_iter().map(|row| StandardInUse { drawing: Some(id.clone()), ..row }).collect()
}

/// The standards `d` draws its weld symbols to, each with the symbols drawn to it.
fn drawn_weld_symbols(d: &Drawing) -> BTreeMap<&'static str, Vec<String>> {
    let mut drawn: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for w in d.weld_annotations.iter() {
        drawn.entry(convention_word(drawn_convention(d.drafting_profile(), w.system_b))).or_default().push(ids::encode(w.id));
    }
    drawn
}

/// A body where the design places it: its component, the occurrences that place it and its
/// definition's name, the pair a view's [`Filter`] asks about.
struct Placed {
    component: u64,
    path: Vec<u64>,
    body: String,
}

/// The bodies of `components` where the design places them, as last evaluated.
fn placed_bodies(s: &Session, components: &BTreeSet<u64>) -> Vec<Placed> {
    let placed = s.doc.body_frames_with_source(&s.model.state()).into_iter();
    placed
        .filter(|(_, _, component, _, _)| components.contains(component))
        .map(|(_, body, component, path, _)| Placed { component, path, body })
        .collect()
}

/// Which of `components` the views of `d` draw, by the [`Filter`] each view is drawn with: one with
/// a body that a view keeps. A drawing with no view yet will draw every one.
fn drawn_components(s: &Session, d: &Drawing, components: BTreeSet<u64>, bodies: &[Placed]) -> BTreeSet<u64> {
    if d.views.is_empty() {
        return components;
    }
    let own = d.own_source();
    let mut drawn = BTreeSet::new();
    for view in d.views.iter().filter_map(|view| d.resolve_view(view.id).ok()).filter(|view| Some(view.source) == own) {
        if let Some(flat) = &view.flat {
            // It draws one body's flat pattern, whatever its settings leave out.
            let state = s.model.state();
            drawn.extend(state.bodies.iter().find(|b| b.name == flat.body).map(|b| s.doc.model_body_component(b)).filter(|c| components.contains(c)));
            continue;
        }
        let view = DrawnView::new(s, view);
        let filter = Filter::of_view(&view);
        for b in bodies {
            if components.contains(&b.component) && !drawn.contains(&b.component) && filter.keeps(&b.path, &b.body) {
                drawn.insert(b.component);
            }
        }
        if drawn.len() == components.len() {
            break;
        }
    }
    drawn
}

/// The model has annotations that read by another standard than the drawing that draws them.
/// `annotated` are the components that have any, `bodies` gives theirs.
fn differs_from_model<'a>(s: &Session, d: &Drawing, annotated: &BTreeSet<u64>, bodies: impl Fn() -> &'a [Placed]) -> Option<StandardFinding> {
    d.own_source()?;
    let doc = &*s.doc;
    let standard = d.gdt_standard_in_use();
    let mut components = annotated.clone();
    components.retain(|&c| doc.annotations.standard_in_use(c, &doc.units) != standard);
    if components.is_empty() {
        return None;
    }
    let components = drawn_components(s, d, components, bodies());
    let model = doc.annotations.standard_in_use(*components.first()?, &doc.units);
    let (value, against) = (standard_word(standard), standard_word(model));
    Some(StandardFinding {
        kind: StandardFindingKind::DrawingDiffersFromModel,
        drawing: ids::encode(d.id),
        value: value.into(),
        against: against.into(),
        components: components.into_iter().collect(),
        weld_symbols: Vec::new(),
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
        weld_symbols: Vec::new(),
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
        .filter(|(word, _)| *word != design)
        .map(|(word, symbols)| StandardFinding {
            kind: StandardFindingKind::WeldSymbolsDifferFromModel,
            drawing: ids::encode(d.id),
            value: word.into(),
            against: design.into(),
            components: Vec::new(),
            weld_symbols: symbols,
            why: format!("the drawing draws weld symbols as {word}, the design's welds are {design}"),
            fix: format!("open the drawing and {}, or run weld.standard {{standard: {word}}}", draw_weld_symbols_as(word, design)),
        })
        .collect()
}

/// What makes a drawing draw as `design` the weld symbols it draws as `drawn`. Its profile decides
/// between AWS and ISO, each symbol between the two systems of ISO 2553 ([`drawn_convention`]).
fn draw_weld_symbols_as(drawn: &str, design: &str) -> String {
    let system = format!("run drawing.manual_weld.edit {{weld, set: {{system_b: {}}}}} for each of weld_symbols", design == "iso2553_2019_b");
    match (Family::of(drawn), Family::of(design)) {
        (_, Family::Aws) => format!("run drawing.set {{profile: {AWS_PROFILE}}}"),
        (Family::Aws, _) => format!("run drawing.set {{profile}} with an ISO profile, such as iso_decimal_point, then {system}"),
        _ => system,
    }
}

#[cfg(test)]
#[path = "standards_tests.rs"]
mod tests;

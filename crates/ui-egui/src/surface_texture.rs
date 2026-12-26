//! A surface texture's fields and its symbol on screen (#36560). The model's Surface Texture tool
//! ([`crate::model_gdt`]) shows them, and nothing in them is about the model, so a sheet's tool can
//! show the same ones.
//!
//! - The fields are the record's ([`Indication`]) and no more: what it can't hold has no field.
//! - Each standard keeps its own parameters while the panel is open. Another standard starts with its
//!   own empty ones, so no value is ever read by the rules of a standard it wasn't given for.
//! - A limit is a number with its unit beside it: micrometres, or microinches for ASME. It is never
//!   converted, whatever unit the design has.
//! - The record saves an acceptance rule with each ISO limit and has no default for it. Until one is
//!   chosen, the panel asks for it and OK waits.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use cad_values::Vec2;
use egui::{Pos2, Rect, vec2};
use solidcraft_engine::drawing_scene::texture as layout;
use solidcraft_engine::geom::gdt::Standard;
use solidcraft_engine::geom::surface_texture::{
    AcceptanceRule, AmplitudeUnit, AsmeParameter, AsmeParameterLine, Indication, IsoParameter, IsoParameterLine, Lay, MAX_PARAMETER_LINES,
    MAX_PROCESS_BYTES, Specification, SymbolKind, ToleranceType,
};
use solidcraft_engine::sketch::PaperFonts;
use solidcraft_ui_intent::form::{Accessory, CardDelete};

use crate::dialogs::tool_body::ToolBody;
use crate::drawing_sheet_page::{Marks, OnScreen};
use crate::tool_form::Field;

/// How finely the symbol's strokes and letters are flattened, on paper.
const TOLERANCE_MM: f64 = 0.01;

const STANDARDS: [&str; 2] = ["ISO 21920-1:2021", "ASME Y14.36-2018"];
const ISO_PARAMETERS: [IsoParameter; 8] = [
    IsoParameter::Ra,
    IsoParameter::Rz,
    IsoParameter::Rp,
    IsoParameter::Rv,
    IsoParameter::Rq,
    IsoParameter::Rmax,
    IsoParameter::Rt,
    IsoParameter::Pt,
];
const ASME_PARAMETERS: [AsmeParameter; 6] =
    [AsmeParameter::Ra, AsmeParameter::Rq, AsmeParameter::Rz, AsmeParameter::Rt, AsmeParameter::Rp, AsmeParameter::Rv];
const LIMITS: [(ToleranceType, &str); 2] = [(ToleranceType::Upper, "ui.surface_texture.upper"), (ToleranceType::Lower, "ui.surface_texture.lower")];
const RULES: [(AcceptanceRule, &str); 3] = [
    (AcceptanceRule::Maximum, "ui.surface_texture.rule_maximum"),
    (AcceptanceRule::SixteenPercent, "ui.surface_texture.rule_sixteen_percent"),
    (AcceptanceRule::Median, "ui.surface_texture.rule_median"),
];
const UNITS: [(AmplitudeUnit, &str); 2] = [(AmplitudeUnit::Micrometre, "µm"), (AmplitudeUnit::Microinch, "µin")];
const KINDS: [(SymbolKind, &str); 3] = [
    (SymbolKind::AnyProcess, "ui.surface_texture.any_process"),
    (SymbolKind::RemovalRequired, "ui.surface_texture.removal_required"),
    (SymbolKind::RemovalProhibited, "ui.surface_texture.removal_prohibited"),
];
const LAYS: [(Option<Lay>, &str); 8] = [
    (None, "None"),
    (Some(Lay::Parallel), "ui.surface_texture.lay_parallel"),
    (Some(Lay::Perpendicular), "ui.surface_texture.lay_perpendicular"),
    (Some(Lay::Crossed), "ui.surface_texture.lay_crossed"),
    (Some(Lay::Multidirectional), "ui.surface_texture.lay_multidirectional"),
    (Some(Lay::Circular), "ui.surface_texture.lay_circular"),
    (Some(Lay::Radial), "ui.surface_texture.lay_radial"),
    (Some(Lay::Particulate), "ui.surface_texture.lay_particulate"),
];

/// Where `value` is in `table`: its first row when it isn't there.
fn at<T: Copy + PartialEq>(table: &[(T, &'static str)], value: T) -> usize {
    table.iter().position(|(v, _)| *v == value).unwrap_or(0)
}

fn names<T>(table: &[(T, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|(_, name)| *name).collect()
}

fn unit_name(unit: AmplitudeUnit) -> &'static str {
    UNITS.iter().find(|(u, _)| *u == unit).map_or("", |(_, name)| *name)
}

/// One ISO limit being filled in.
#[derive(Clone, Debug)]
struct IsoLine {
    parameter: IsoParameter,
    tolerance: ToleranceType,
    limit: String,
    acceptance: Option<AcceptanceRule>,
}

/// One ASME parameter being filled in, with its maximum and, when it has one, its minimum.
#[derive(Clone, Debug)]
struct AsmeLine {
    parameter: AsmeParameter,
    maximum: String,
    minimum: String,
}

/// Why the fields make no surface texture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Problem {
    pub(crate) text: String,
    /// Something is still to be filled in or chosen, and nothing is wrong yet.
    pub(crate) missing: bool,
}

/// A surface texture being filled in.
#[derive(Clone, Debug)]
pub struct Draft {
    asme: bool,
    iso: Vec<IsoLine>,
    unit: AmplitudeUnit,
    asme_lines: Vec<AsmeLine>,
    kind: SymbolKind,
    lay: Option<Lay>,
    process: String,
    all_round: bool,
}

impl Draft {
    /// A new one, in the standard that goes with `standard`, the GD&T standard beside it. ASME's unit
    /// starts at the microinch for a design in inches or feet (`units`), else at the micrometre.
    pub(crate) fn new(standard: Standard, units: &str) -> Draft {
        Draft {
            asme: standard == Standard::AsmeY14_5_2018,
            iso: vec![IsoLine { parameter: IsoParameter::Ra, tolerance: ToleranceType::Upper, limit: String::new(), acceptance: None }],
            unit: if matches!(units, "in" | "ft") { AmplitudeUnit::Microinch } else { AmplitudeUnit::Micrometre },
            asme_lines: vec![AsmeLine { parameter: AsmeParameter::Ra, maximum: String::new(), minimum: String::new() }],
            kind: SymbolKind::AnyProcess,
            lay: None,
            process: String::new(),
            all_round: false,
        }
    }

    /// The fields of a placed one.
    pub(crate) fn of(indication: &Indication, units: &str) -> Draft {
        let mut draft = Draft::new(Standard::Iso1101_2017Iso5459_2024, units);
        match &indication.specification {
            Specification::Iso21920_1_2021 { lines } => {
                let line = |l: &IsoParameterLine| IsoLine {
                    parameter: l.parameter,
                    tolerance: l.tolerance,
                    limit: l.limit_um.to_string(),
                    acceptance: Some(l.acceptance),
                };
                draft.iso = lines.iter().map(line).collect();
            }
            Specification::AsmeY14_36_2018 { unit, lines } => {
                let line = |l: &AsmeParameterLine| AsmeLine {
                    parameter: l.parameter,
                    maximum: l.maximum.to_string(),
                    minimum: l.minimum.map(|m| m.to_string()).unwrap_or_default(),
                };
                draft.asme = true;
                draft.unit = *unit;
                draft.asme_lines = lines.iter().map(line).collect();
            }
        }
        draft.kind = indication.kind;
        draft.lay = indication.lay;
        draft.process = indication.process.clone().unwrap_or_default();
        draft.all_round = indication.all_round;
        draft
    }

    /// The surface texture the fields make, or why they make none yet.
    pub(crate) fn indication(&self) -> Result<Indication, Problem> {
        let process = Some(self.process.trim()).filter(|p| !p.is_empty()).map(str::to_owned);
        self.checked(self.specification(0..self.lines())?, process)
    }

    /// Parameters `lines` as the record has them, not checked against each other.
    fn specification(&self, lines: Range<usize>) -> Result<Specification, Problem> {
        let missing = |text: String| Problem { text, missing: true };
        let limit = |text: &str, parameter: &str| match text.trim() {
            "" => Err(missing(tr!("ui.surface_texture.missing_limit", parameter = parameter))),
            text => crate::ui_kit::parse_number(text).ok_or_else(|| Problem { text: tr!("ui.surface_texture.bad_limit").to_owned(), missing: false }),
        };
        if self.asme {
            let line = |l: &AsmeLine| {
                let maximum = limit(&l.maximum, l.parameter.name())?;
                let minimum = if l.minimum.trim().is_empty() { None } else { Some(limit(&l.minimum, l.parameter.name())?) };
                Ok(AsmeParameterLine { parameter: l.parameter, maximum, minimum })
            };
            let lines = self.asme_lines.get(lines).unwrap_or_default().iter().map(line).collect::<Result<_, Problem>>()?;
            return Ok(Specification::AsmeY14_36_2018 { unit: self.unit, lines });
        }
        let line = |l: &IsoLine| {
            let limit_um = limit(&l.limit, l.parameter.name())?;
            let acceptance = l.acceptance.ok_or_else(|| missing(tr!("ui.surface_texture.missing_rule", parameter = l.parameter.name())))?;
            Ok(IsoParameterLine { parameter: l.parameter, tolerance: l.tolerance, limit_um, acceptance })
        };
        let lines = self.iso.get(lines).unwrap_or_default().iter().map(line).collect::<Result<_, Problem>>()?;
        Ok(Specification::Iso21920_1_2021 { lines })
    }

    /// The record with `specification` and `process`, when it is a valid one.
    fn checked(&self, specification: Specification, process: Option<String>) -> Result<Indication, Problem> {
        let indication = Indication { specification, kind: self.kind, lay: self.lay, process, all_round: self.all_round };
        indication.validate().map_err(|e| Problem { text: reason(e.0), missing: false })?;
        Ok(indication)
    }

    /// The symbol as it will stand. While the fields make no surface texture yet, a parameter without
    /// its limit or its rule reads "?", so the symbol can be placed first and never looks finished.
    pub(crate) fn symbol(&self, language: &'static str) -> Option<Symbol> {
        if let Ok(indication) = self.indication() {
            return preview(indication, None, language);
        }
        let text = |i: usize| {
            let alone = self.specification(i..i + 1).and_then(|s| self.checked(s, None)).ok();
            let name = || if self.asme { self.asme_lines.get(i).map(|l| l.parameter.name()) } else { self.iso.get(i).map(|l| l.parameter.name()) };
            alone
                .and_then(|a| a.formatted_parameter_texts(|n| layout::number(n, "")).ok()?.pop())
                .unwrap_or_else(|| format!("{} ?", name().unwrap_or_default()))
        };
        // The symbol's lines without their limits: as many parameters, whose texts stand in their place.
        let specification = if self.asme {
            let line = |parameter| AsmeParameterLine { parameter, maximum: 1.0, minimum: None };
            Specification::AsmeY14_36_2018 { unit: self.unit, lines: ASME_PARAMETERS.into_iter().map(line).take(self.lines()).collect() }
        } else {
            let line = |(parameter, tolerance)| IsoParameterLine { parameter, tolerance, limit_um: 1.0, acceptance: AcceptanceRule::Maximum };
            Specification::Iso21920_1_2021 { lines: iso_limits().map(line).take(self.lines()).collect() }
        };
        let process = Some(self.process.trim()).filter(|p| !p.is_empty()).map(str::to_owned);
        let blank = self.checked(specification.clone(), process).or_else(|_| self.checked(specification, None)).ok()?;
        preview(blank, Some((0..self.lines()).map(text).collect()), language)
    }

    fn lines(&self) -> usize {
        if self.asme { self.asme_lines.len() } else { self.iso.len() }
    }

    /// One more parameter: the first the others leave free, an ISO one with its upper limit. Its
    /// limit and its rule are asked for as the first one's are.
    fn add_line(&mut self) {
        if self.asme {
            let free = ASME_PARAMETERS.into_iter().find(|p| self.asme_lines.iter().all(|l| l.parameter != *p));
            if let Some(parameter) = free {
                self.asme_lines.push(AsmeLine { parameter, maximum: String::new(), minimum: String::new() });
            }
        } else {
            let taken = |p: IsoParameter, t: ToleranceType| self.iso.iter().any(|l| l.parameter == p && l.tolerance == t);
            if let Some((parameter, tolerance)) = iso_limits().find(|(p, t)| !taken(*p, *t)) {
                self.iso.push(IsoLine { parameter, tolerance, limit: String::new(), acceptance: None });
            }
        }
    }

    /// Whether another parameter fits: the record's own bound, and one line for each of ASME's.
    fn takes_more(&self) -> bool {
        self.lines() < if self.asme { ASME_PARAMETERS.len() } else { MAX_PARAMETER_LINES }
    }

    fn remove_line(&mut self, i: usize) {
        if self.asme && i < self.asme_lines.len() {
            self.asme_lines.remove(i);
        } else if !self.asme && i < self.iso.len() {
            self.iso.remove(i);
        }
    }
}

/// Every ISO parameter with its upper limit, then every one with its lower.
fn iso_limits() -> impl Iterator<Item = (IsoParameter, ToleranceType)> {
    LIMITS.into_iter().flat_map(|(tolerance, _)| ISO_PARAMETERS.into_iter().map(move |parameter| (parameter, tolerance)))
}

/// Why the record refuses the fields, in the user's words; else its own through the diagnostics
/// catalogue.
fn reason(why: &str) -> String {
    let key = match why {
        "ISO limit must be finite, above zero and at most 1e6 micrometres" | "ASME maximum must be finite, above zero and at most 1e6" => {
            "ui.surface_texture.bad_limit"
        }
        "ISO lower limit exceeds upper limit" | "ASME minimum must be positive, finite and no greater than maximum" => {
            "ui.surface_texture.limits_crossed"
        }
        "duplicate ISO parameter and tolerance type" | "duplicate ASME parameter" => "ui.surface_texture.parameter_twice",
        "paired ISO limits must use the same acceptance rule" => "ui.surface_texture.one_rule",
        "process must contain one to 256 UTF-8 bytes" => return tr!("ui.surface_texture.process_long", bytes = &MAX_PROCESS_BYTES.to_string()),
        "process must be plain single-line text without controls or surrounding whitespace" => "ui.surface_texture.process_plain",
        _ => return crate::i18n::tr_diagnostic(why),
    };
    solidcraft_ui_text::tr_by_id(key).to_owned()
}

/// The fields: the standard, its parameters with their limits, then what the rest of the symbol
/// says, and what is wrong, if anything. True when Enter was pressed in one.
pub(crate) fn fields(host: &mut impl ToolBody, draft: &mut Draft, language: &'static str) -> bool {
    let mut standard = usize::from(draft.asme);
    let mut enter = host.show([Field::choice("texture_standard", "ui.drawing_gdt.standard", &mut standard, &STANDARDS).target("texture:standard")]);
    draft.asme = standard == 1;
    if draft.asme {
        let mut unit = at(&UNITS, draft.unit);
        enter |= host.show([Field::choice("texture_unit", "Unit", &mut unit, &names(&UNITS)).target("texture:unit")]);
        draft.unit = UNITS.get(unit).map_or(draft.unit, |(u, _)| *u);
    }
    let several = draft.lines() > 1;
    let mut removed = None;
    for i in 0..draft.lines() {
        let mut remove = false;
        enter |= line_fields(host, draft, i, several.then_some(&mut remove));
        if remove {
            removed = Some(i);
        }
    }
    let mut more = false;
    let takes_more = draft.takes_more();
    enter |= host.show([Field::action("texture_more", "ui.surface_texture.add_parameter", takes_more, &mut more).target("texture:add_parameter")]);
    if let Some(i) = removed {
        draft.remove_line(i);
    } else if more {
        draft.add_line();
    }

    let (mut kind, mut lay) = (at(&KINDS, draft.kind), at(&LAYS, draft.lay));
    enter |= host.show([
        Field::choice("texture_removal", "ui.surface_texture.removal", &mut kind, &names(&KINDS)).target("texture:removal"),
        Field::choice("texture_lay", "ui.surface_texture.lay", &mut lay, &names(&LAYS))
            .with_help(tr!("ui.surface_texture.lay_help"))
            .target("texture:lay"),
        Field::text("texture_process", "ui.surface_texture.process", &mut draft.process, "")
            .with_help(tr!("ui.surface_texture.process_help"))
            .target("texture:process"),
        Field::toggle("texture_all_round", "ui.weld.all_around", &mut draft.all_round)
            .with_help(tr!("ui.surface_texture.all_round_help"))
            .target("texture:all_round"),
    ]);
    draft.kind = KINDS.get(kind).map_or(draft.kind, |(k, _)| *k);
    draft.lay = LAYS.get(lay).map_or(draft.lay, |(l, _)| *l);

    match draft.indication() {
        // What is missing is said under its own field ([`line_fields`]).
        Err(problem) if problem.missing => {}
        Err(problem) => {
            host.show([Field::error_status("texture_problem", &problem.text)]);
        }
        Ok(_) => {
            // The process may be written in letters no font here has: said, as the symbol can't show it.
            if let Some(why) = draft.symbol(language).and_then(|symbol| symbol.refused) {
                host.show([Field::warning("texture_font", &crate::i18n::tr_diagnostic(&why))]);
            }
        }
    }
    enter
}

/// Parameter `i`'s fields, under a heading with its delete button when there are several (`remove`).
fn line_fields(host: &mut impl ToolBody, draft: &mut Draft, i: usize, remove: Option<&mut bool>) -> bool {
    let id = |field: &str| format!("texture_{field}_{i}");
    let handle = |field: &str| format!("texture:{field}:{i}");
    let heading = tr!("ui.surface_texture.parameter_number", number = &(i + 1).to_string());
    let (group, delete) = (id("line"), handle("delete"));
    let (parameter_id, parameter_at) = (id("parameter"), handle("parameter"));
    let (limit_id, limit_at) = (id("limit"), handle("limit"));
    let show = |children: Vec<Field<'_>>| match remove {
        Some(clicked) => host.show([Field::removable_group(
            &group,
            &heading,
            children,
            CardDelete { tooltip: tr!("ui.surface_texture.remove_parameter"), target: &delete, clicked },
        )]),
        None => host.show(children),
    };
    // What this parameter still needs, said under the field that takes it.
    let asked = draft.specification(i..i + 1).err().filter(|problem| problem.missing).map(|problem| problem.text);
    let missing_id = id("missing");
    let missing = asked.as_deref().map(|text| Field::hint(&missing_id, text));
    let number = |label: &'static str, value, unit| Accessory::Dimension { label: Some(label), value, placeholder: "", unit, focus: false };
    if draft.asme {
        let unit = unit_name(draft.unit);
        let (minimum_id, minimum_at) = (id("minimum"), handle("minimum"));
        let Some(line) = draft.asme_lines.get_mut(i) else { return false };
        let parameters = ASME_PARAMETERS.map(AsmeParameter::name);
        let mut parameter = ASME_PARAMETERS.iter().position(|p| *p == line.parameter).unwrap_or(0);
        let mut rows = vec![
            Field::choice(&parameter_id, "Parameter", &mut parameter, &parameters).target(&parameter_at),
            Field::accessory(&limit_id, number("Maximum", &mut line.maximum, unit)).target(&limit_at),
        ];
        rows.extend(missing);
        rows.push(
            Field::accessory(&minimum_id, number("Minimum", &mut line.minimum, unit))
                .with_help(tr!("ui.surface_texture.minimum_help"))
                .target(&minimum_at),
        );
        let enter = show(rows);
        line.parameter = ASME_PARAMETERS.get(parameter).copied().unwrap_or(line.parameter);
        return enter;
    }
    let (sense_id, sense_at) = (id("sense"), handle("sense"));
    let (rule_id, rule_at) = (id("rule"), handle("rule"));
    let Some(line) = draft.iso.get_mut(i) else { return false };
    let (parameters, senses) = (ISO_PARAMETERS.map(IsoParameter::name), names(&LIMITS));
    let mut parameter = ISO_PARAMETERS.iter().position(|p| *p == line.parameter).unwrap_or(0);
    let mut sense = at(&LIMITS, line.tolerance);
    // Until a rule is chosen, the list starts with what asks for it, and that is what the field shows.
    let mut rules = names(&RULES);
    let asks = line.acceptance.is_none();
    if asks {
        rules.insert(0, "ui.surface_texture.rule_choose");
    }
    let mut rule = line.acceptance.map_or(0, |r| at(&RULES, r));
    let (no_limit, no_rule) = if line.limit.trim().is_empty() { (missing, None) } else { (None, missing) };
    let mut rows = vec![
        Field::choice(&parameter_id, "Parameter", &mut parameter, &parameters).target(&parameter_at),
        Field::choice(&sense_id, "ui.surface_texture.sense", &mut sense, &senses).target(&sense_at),
        Field::accessory(&limit_id, number("Value", &mut line.limit, unit_name(AmplitudeUnit::Micrometre))).target(&limit_at),
    ];
    rows.extend(no_limit);
    rows.push(Field::choice(&rule_id, "ui.surface_texture.rule", &mut rule, &rules).with_help(tr!("ui.surface_texture.rule_help")).target(&rule_at));
    rows.extend(no_rule);
    let enter = show(rows);
    line.parameter = ISO_PARAMETERS.get(parameter).copied().unwrap_or(line.parameter);
    line.tolerance = LIMITS.get(sense).map_or(line.tolerance, |(t, _)| *t);
    let chosen = if asks { rule.checked_sub(1) } else { Some(rule) };
    line.acceptance = chosen.and_then(|r| RULES.get(r)).map(|(r, _)| *r);
    enter
}

/// An indication as a row of the Browser says it: its parameters as its symbol writes them, with the
/// unit the symbol leaves out, then its process.
pub(crate) fn label(indication: &Indication) -> String {
    let lines = |unit: &str| indication.formatted_parameter_texts(|n| layout::number(n, unit)).unwrap_or_default().join(" / ");
    let lines = match &indication.specification {
        Specification::Iso21920_1_2021 { .. } => lines(&format!(" {}", unit_name(AmplitudeUnit::Micrometre))),
        Specification::AsmeY14_36_2018 { unit, .. } => format!("{} {}", lines(""), unit_name(*unit)),
    };
    match &indication.process {
        Some(process) => format!("{lines}, {process}"),
        None => lines,
    }
}

/// The language whose forms the Chinese characters of a symbol take: the app's, and the system's when
/// the app follows it.
pub(crate) fn language(app: &crate::SolveApp) -> &'static str {
    solidcraft_ui_text::effective_language(&app.preferences.language)
}

/// A surface texture symbol as the view draws it.
#[derive(Clone)]
pub(crate) struct Symbol {
    pub(crate) size_mm: Vec2,
    /// Shared by every copy; a mutex, as the marks keep what they paint.
    marks: Arc<Mutex<Marks>>,
    /// Some of its text waits for the search for its font.
    pub(crate) pending: bool,
    /// Why some of its text can't be set.
    refused: Option<String>,
}

impl Symbol {
    /// `indication`'s symbol in the built-in font, with the fonts installed here for letters it
    /// doesn't have; `language` is [`language`]'s.
    pub(crate) fn of(indication: &Indication, language: &str) -> Option<Symbol> {
        Symbol::drawn(indication, None, language)
    }

    /// [`Symbol::of`], with `texts` for the lines of its parameters when they aren't its own.
    fn drawn(indication: &Indication, texts: Option<&[String]>, language: &str) -> Option<Symbol> {
        let fonts = PaperFonts::new("", language, false);
        let drawn = match texts {
            Some(texts) => layout::lettered(indication, texts, &fonts),
            None => layout::symbol(indication, &fonts),
        }
        .ok()?;
        Some(Symbol {
            size_mm: drawn.scene.size_mm,
            marks: Arc::new(Mutex::new(Marks::of(&drawn.scene, 0, TOLERANCE_MM))),
            pending: drawn.pending,
            refused: drawn.refused,
        })
    }

    /// Draws it in `rect` on screen, its box there, in `ink`.
    pub(crate) fn paint(&self, painter: &egui::Painter, rect: Rect, ink: egui::Color32) {
        let scale = f64::from(rect.width()) / self.size_mm.x;
        if let Ok(marks) = self.marks.lock() {
            OnScreen::at(rect.left_bottom(), scale).paint_preview(painter, &marks, Vec2::ZERO, ink);
        }
    }
}

thread_local! {
    /// The symbol the open tool showed last, by what it shows: asked for by its panel and its
    /// preview each frame.
    static PREVIEW: RefCell<Option<((Indication, Option<Vec<String>>, &'static str), Symbol)>> = const { RefCell::new(None) };
}

/// The symbol the open tool's fields make ([`Symbol::drawn`]), set again only when they change (or
/// while it waits for a font).
fn preview(indication: Indication, texts: Option<Vec<String>>, language: &'static str) -> Option<Symbol> {
    let shown = (indication, texts, language);
    let kept = PREVIEW.with(|p| p.borrow().as_ref().filter(|(s, symbol)| *s == shown && !symbol.pending).map(|(_, symbol)| symbol.clone()));
    if kept.is_some() {
        return kept;
    }
    let symbol = Symbol::drawn(&shown.0, shown.1.as_deref(), language)?;
    PREVIEW.with(|p| *p.borrow_mut() = Some((shown, symbol.clone())));
    Some(symbol)
}

/// Has the next frame ask for a symbol again that waits for its font ([`Symbol::pending`]).
pub(crate) fn ask_again(ctx: &egui::Context) {
    ctx.request_repaint_after(std::time::Duration::from_millis(16));
}

/// Where the tip of the symbol whose box is `rect` is on screen, at `scale` points per paper mm.
pub(crate) fn tip(rect: Rect, scale: f32) -> Pos2 {
    rect.left_bottom() + vec2(layout::TIP_MM.x as f32, -layout::TIP_MM.y as f32) * scale
}

/// The lower-left corner of the box whose symbol has its tip at `tip` ([`tip`] the other way round).
pub(crate) fn corner(tip: Pos2, scale: f32) -> Pos2 {
    tip - vec2(layout::TIP_MM.x as f32, -layout::TIP_MM.y as f32) * scale
}

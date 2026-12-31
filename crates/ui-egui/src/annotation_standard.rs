//! The standard a component's PMI reads in, as Annotate's tools show it: which one, its editions,
//! whether it was chosen or goes with the design's units, and what the file named that annotations
//! came in from. Picking another asks first when it refuses tolerances the present one takes: they
//! are listed, and nothing changes until Switch.
//!
//! The choice is the component's (`annotation.standard`), one undo step. A standard that can't be
//! chosen yet is listed greyed out with why, and never sets another ([`Choice::of_word`]).
//!
//! The question also lists the toleranced sizes whose limits mean something else in the standard
//! picked, with the same numbers: ASME's Rule #1 holds the form too, ISO doesn't. A dimension's own
//! menu says it for that size alone ([`form_item`]).

use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value, json};
use solidcraft_engine::doc::annotations::{Annotations, size_form_by};
use solidcraft_engine::geom::gdt::Standard;
use solidcraft_engine::schema::annotation_form::{FormChange, SizeFormWord};
use solidcraft_engine::schema::annotation_standard::StandardInUse;
use solidcraft_engine::sketch::SizeForm;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::ui_kit;

const COMMAND: &str = "annotation.standard";
/// The command that says whether one size limits the form.
pub(crate) const FORM: &str = "sketch.dimension_tolerance";
/// How many tolerances a list names; the rest are counted.
const LISTED: usize = 5;

/// What the Standard list offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Automatic,
    Iso,
    Asme,
}

impl Choice {
    /// Its word in `annotation.standard`, which the list's row has too.
    fn word(self) -> &'static str {
        match self {
            Choice::Automatic => "automatic",
            Choice::Iso => "iso",
            Choice::Asme => "asme",
        }
    }

    /// The choice the row `word` is; none for a row that is not one, so that a row added to the
    /// list never sets a standard it isn't.
    fn of_word(word: &str) -> Option<Choice> {
        [Choice::Automatic, Choice::Iso, Choice::Asme].into_iter().find(|c| c.word() == word)
    }

    fn standard(self) -> Option<Standard> {
        match self {
            Choice::Automatic => None,
            Choice::Iso => Some(Standard::Iso1101_2017Iso5459_2024),
            Choice::Asme => Some(Standard::AsmeY14_5_2018),
        }
    }

    /// What component `component` has now.
    fn now(annotations: &Annotations, component: u64) -> Choice {
        match annotations.standards.get(&component) {
            None => Choice::Automatic,
            Some(Standard::Iso1101_2017Iso5459_2024) => Choice::Iso,
            Some(Standard::AsmeY14_5_2018) => Choice::Asme,
        }
    }

    /// `annotations` with this chosen for `component`.
    fn applied(self, annotations: &Annotations, component: u64) -> Annotations {
        let mut after = annotations.clone();
        match self.standard() {
            Some(standard) => after.standards.insert(component, standard),
            None => after.standards.remove(&component),
        };
        after
    }
}

/// A choice waiting for Switch or Keep, for the component it was picked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) component: u64,
    pub(crate) choice: Choice,
    /// The sizes that mean something else then, worked out for the design's `revision`.
    forms: Rc<[FormChange]>,
    /// [`solidcraft_engine::Session::revision`] when they were.
    revision: u64,
}

impl Pending {
    /// `choice` for `component` as the design is now. `None` where it refuses no tolerance and
    /// changes what no size means, so there is nothing to ask.
    fn of(app: &SolveApp, component: u64, choice: Choice) -> Option<Self> {
        let (annotations, units) = (&app.session.doc.annotations, app.session.doc.units.as_str());
        let after = choice.applied(annotations, component);
        let forms = solidcraft_engine::annotation_form_changes(&app.session, annotations, units, &after, units);
        let asks = !forms.is_empty() || !annotations.newly_refused(units, &after, units).is_empty();
        asks.then(|| Pending { component, choice, forms: forms.into(), revision: app.session.revision })
    }
}

/// What the rows show.
pub struct Shown {
    now: Choice,
    /// The editions in use, "ISO 1101:2017, ISO 5459:2024".
    applies: String,
    /// The standard the plane's file names, or that it names none; none for a plane made here.
    file: Option<String>,
    asks: Option<Asks>,
}

/// What another standard changes, before it is set.
struct Asks {
    /// The tolerances it refuses.
    refused: Option<(String, Vec<String>)>,
    /// The sizes that mean something else in it.
    forms: Option<(String, Vec<String>)>,
}

/// What was done in the rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pick(Choice),
    Switch,
    Keep,
}

/// A standard's name in the list, short as the standards themselves are cited.
fn name(standard: Standard) -> &'static str {
    match standard {
        Standard::Iso1101_2017Iso5459_2024 => tr!("ui.annotation_standard.iso"),
        Standard::AsmeY14_5_2018 => tr!("ui.annotation_standard.asme"),
    }
}

/// Each of `frames` as the Browser names it, at most [`LISTED`], then how many more.
fn named(annotations: &Annotations, frames: &[u64], standard: Standard) -> Vec<String> {
    let mut out: Vec<String> = frames
        .iter()
        .take(LISTED)
        .filter_map(|id| annotations.frame(*id))
        .map(|(_, frame)| crate::model_annotations::frame_label(frame, standard))
        .collect();
    and_more(&mut out, frames.len());
    out
}

/// How many of `count` a list leaves out, as its last line.
fn and_more(out: &mut Vec<String>, count: usize) {
    if count > LISTED {
        out.push(tr!("ui.annotation_standard.more", count = &(count - LISTED).to_string()));
    }
}

/// Each of `forms` as the view shows it, at most [`LISTED`], then how many more. One whose feature
/// the rule isn't checked for says so.
fn sizes(forms: &[FormChange]) -> Vec<String> {
    let mut out: Vec<String> = forms
        .iter()
        .take(LISTED)
        .map(|f| {
            let size = f.text.as_deref().unwrap_or(&f.dimension);
            if f.unchecked.is_some() { tr!("ui.annotation_standard.unchecked", size = size) } else { size.to_owned() }
        })
        .collect();
    and_more(&mut out, forms.len());
    out
}

/// What the rows say for `component`, whose annotations go on plane `plane` when that is placed.
fn shown(app: &SolveApp, component: u64, plane: Option<u64>, pending: Option<&Pending>) -> Shown {
    let (annotations, units) = (&app.session.doc.annotations, app.session.doc.units.as_str());
    let stated = plane.and_then(|id| annotations.plane(id)?.source_standards.as_ref());
    let asks = pending.map(|waiting| {
        let after = waiting.choice.applied(annotations, component);
        let refused = annotations.newly_refused(units, &after, units);
        let standard = after.standard_in_use(component, units);
        let (standard_name, count) = (name(standard), waiting.forms.len().to_string());
        Asks {
            refused: (!refused.is_empty()).then(|| {
                let heading = tr!("ui.annotation_standard.attention", standard = standard_name, count = &refused.len().to_string());
                (heading, named(annotations, &refused, standard))
            }),
            forms: waiting.forms.first().map(|first| {
                let heading = match first.form {
                    SizeFormWord::Envelope => tr!("ui.annotation_standard.limits_form", standard = standard_name, count = &count),
                    SizeFormWord::Independent => tr!("ui.annotation_standard.leaves_form", standard = standard_name, count = &count),
                };
                (heading, sizes(&waiting.forms))
            }),
        }
    });
    Shown {
        now: Choice::now(annotations, component),
        applies: StandardInUse::of(annotations, component, units).editions.join(", "),
        file: stated.map(|names| if names.is_empty() { tr!("ui.annotation_standard.not_stated").to_owned() } else { names.join(", ") }),
        asks,
    }
}

/// The rows in a tool's panel, and what they do: `pending` is the tool's, kept from frame to frame.
pub(crate) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, component: u64, plane: Option<u64>, pending: &mut Option<Pending>) {
    // A pick on another component's face is about that one: the question was not.
    if pending.as_ref().is_some_and(|p| p.component != component) {
        *pending = None;
    }
    // Other units, or any other edit, can change what the choice does: asked again as the design is
    // now, and no more where it changes nothing.
    if let Some(old) = pending.take_if(|p| p.revision != app.session.revision) {
        *pending = Pending::of(app, component, old.choice);
    }
    let act = host.annotation_standard(&shown(app, component, plane, pending.as_ref()));
    if let Some(act) = act {
        done(app, component, pending, act);
    }
}

/// `act` in component `component`'s rows: a pick that refuses no tolerance and changes what no size
/// means is set at once, any other waits in `pending`.
pub(crate) fn done(app: &mut SolveApp, component: u64, pending: &mut Option<Pending>, act: Act) {
    let choice = match act {
        Act::Keep => {
            *pending = None;
            return;
        }
        Act::Switch => match pending.take() {
            Some(waiting) => waiting.choice,
            None => return,
        },
        Act::Pick(choice) => {
            *pending = None;
            if choice == Choice::now(&app.session.doc.annotations, component) {
                return;
            }
            *pending = Pending::of(app, component, choice);
            if pending.is_some() {
                return;
            }
            choice
        }
    };
    if let Err(error) = app.run(COMMAND, json!({"component": component, "standard": choice.word()})) {
        app.set_status(error, true);
    }
}

/// The rows as the desktop draws them.
pub(crate) fn fields(ui: &mut egui::Ui, shown: &Shown) -> Option<Act> {
    ui.separator();
    let label = |choice: Choice| choice.standard().map_or(tr!("ui.annotation_standard.automatic"), name);
    let rows = [
        ui_kit::SearchChoice {
            value: Choice::Automatic.word(),
            label: label(Choice::Automatic),
            tip: tr!("ui.annotation_standard.automatic_tip"),
            ..Default::default()
        },
        ui_kit::SearchChoice { value: Choice::Iso.word(), label: label(Choice::Iso), aliases: &["1101", "5459", "en", "din"], ..Default::default() },
        ui_kit::SearchChoice { value: Choice::Asme.word(), label: label(Choice::Asme), aliases: &["ansi", "y14.5", "us"], ..Default::default() },
        ui_kit::SearchChoice {
            value: "jis",
            label: tr!("ui.annotation_standard.jis"),
            disabled: Some(tr!("ui.annotation_standard.jis_why")),
            ..Default::default()
        },
    ];
    let picked = ui_kit::row(ui, tr!("ui.drawing_gdt.standard"), |ui| {
        ui_kit::search_picker(
            ui,
            ui_kit::SearchPicker {
                id: "annotation_standard",
                handles: "annotation:standard",
                current: label(shown.now),
                current_value: shown.now.word(),
                hint: tr!("ui.drawing_gdt.search_standard"),
                choices: &rows,
                heading: Some(tr!("ui.drawing_gdt.standards")),
                ..Default::default()
            },
        )
        .inner
    });
    let mut act = match picked {
        Some(ui_kit::Picked::Listed(word)) => Choice::of_word(&word).map(Act::Pick),
        _ => None,
    };
    ui_kit::value_row(ui, tr!("ui.annotation_standard.applies"), &shown.applies);
    if let Some(file) = &shown.file {
        ui_kit::value_row(ui, tr!("ui.annotation_standard.file"), file);
    }
    if let Some(asks) = &shown.asks {
        let block = ui.scope(|ui| question(ui, asks));
        // Under the fold in a short window: brought into view as it appears.
        crate::dialogs::tool_body::reveal_new_note(ui, block.response.rect);
        act = block.inner.or(act);
    }
    act
}

/// The tolerances the standard picked refuses, the sizes it reads another way, and Switch or Keep.
fn question(ui: &mut egui::Ui, asks: &Asks) -> Option<Act> {
    let listed = [
        (&asks.refused, tr!("ui.annotation_standard.kept"), "annotation_standard_kept"),
        (&asks.forms, tr!("ui.annotation_standard.form_kept"), "annotation_standard_form"),
    ];
    for (list, note, id) in listed {
        let Some((heading, items)) = list else { continue };
        ui_kit::status_line(ui, heading, ui_kit::StatusTone::Warning);
        for item in items {
            ui_kit::text(ui, item, ui_kit::Text::Inline);
        }
        ui_kit::text(ui, note, ui_kit::Text::Note(id));
    }
    ui.horizontal(|ui| {
        let switch = ui_kit::button(ui, tr!("ui.annotation_standard.switch"), ui_kit::Button::Normal);
        let keep = ui_kit::button(ui, tr!("ui.annotation_standard.keep"), ui_kit::Button::Normal);
        crate::scenario::publish_target("annotation:standard:switch", switch.rect);
        crate::scenario::publish_target("annotation:standard:keep", keep.rect);
        if switch.clicked() {
            Some(Act::Switch)
        } else if keep.clicked() {
            Some(Act::Keep)
        } else {
            None
        }
    })
    .inner
}

/// After the design's units changed: the tolerances a standard that goes with the units now refuses,
/// and the sizes it reads another way, from `document.units`' reply, on the status line, which offers
/// Undo.
pub(crate) fn say_units_attention(app: &mut SolveApp, reply: &Value) {
    let annotations = &app.session.doc.annotations;
    let read = |plane: u64| annotations.plane(plane).map(|p| annotations.standard_in_use(p.component, &app.session.doc.units));
    let mut lines = Vec::new();
    let frames: Vec<u64> = reply.get("needs_attention").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|id| id.as_u64()).collect();
    if let Some(standard) = frames.first().and_then(|id| read(annotations.frame(*id)?.0.id)) {
        lines.push(tr!(
            "ui.annotation_standard.units_attention",
            standard = name(standard),
            count = &frames.len().to_string(),
            items = &named(annotations, &frames, standard).join("; ")
        ));
    }
    let forms = reply.get("form_changes").and_then(|v| Vec::<FormChange>::deserialize(v).ok()).unwrap_or_default();
    if let Some((first, standard)) = forms.first().and_then(|f| Some((f, read(f.plane)?))) {
        let (standard, count, items) = (name(standard), forms.len().to_string(), sizes(&forms).join("; "));
        lines.push(match first.form {
            SizeFormWord::Envelope => tr!("ui.annotation_standard.units_limits_form", standard = standard, count = &count, items = &items),
            SizeFormWord::Independent => tr!("ui.annotation_standard.units_leaves_form", standard = standard, count = &count, items = &items),
        });
    }
    if lines.is_empty() {
        return;
    }
    app.set_status(lines.join(" "), false);
    app.status_undo = true;
}

/// Form ▸ in the menu of dimension `id` of annotation plane `plane`: whether the size limits the form
/// of its feature too, by the standard or said on the dimension. None for one that limits no form: an
/// angle, an auxiliary or an exact dimension.
pub(crate) fn form_item(app: &SolveApp, plane: u64, id: &str) -> Option<ui_kit::Item> {
    let doc = &app.session.doc;
    let on = doc.annotations.plane(plane)?;
    let c = on.sketch.constraints.iter().find(|c| c.id == id).filter(|c| !c.kind.is_angle() && c.role.is_normal())?;
    let by = match size_form_by(doc.annotations.standard_in_use(on.component, &doc.units)) {
        SizeForm::Envelope => tr!("ui.size_form.by_standard_envelope"),
        SizeForm::Independent => tr!("ui.size_form.by_standard_independent"),
    };
    let rows = [
        (by, None, Value::Null),
        (tr!("ui.size_form.envelope"), Some(SizeForm::Envelope), json!("envelope")),
        (tr!("ui.size_form.independent"), Some(SizeForm::Independent), json!("independent")),
    ];
    let mut menu = crate::context_menu::act("ui.sizeForm", tr!("ui.size_form.title"), "");
    menu.children = rows
        .into_iter()
        .map(|(label, form, word)| {
            let mut item = crate::context_menu::cmd(app, FORM, label)
                .key("")
                .with(json!({ "sketch": plane, "dimension": id, "form": word }))
                .checked(c.size_form == form);
            item.radio = true;
            item.icon = Default::default();
            item
        })
        .collect();
    Some(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #36548: a row that is no standard yet sets none, in the model's list and in a drawing's.
    #[test]
    fn only_a_standards_own_row_sets_it() {
        for choice in [Choice::Automatic, Choice::Iso, Choice::Asme] {
            assert_eq!(Choice::of_word(choice.word()), Some(choice));
        }
        for word in ["jis", "gb", "", "ISO"] {
            assert_eq!(Choice::of_word(word), None, "{word}");
            assert_eq!(crate::drawing_workspace::gdt::standard_word(word), None, "{word}");
        }
        assert_eq!(["iso", "asme"].map(crate::drawing_workspace::gdt::standard_word), [Some("iso"), Some("asme")]);
    }
}

//! The standard a component's PMI reads in, as Annotate's tools show it: which one, its editions,
//! whether it was chosen or goes with the design's units, and what the file named that annotations
//! came in from. Picking another asks first when it refuses tolerances the present one takes: they
//! are listed, and nothing changes until Switch.
//!
//! The choice is the component's (`annotation.standard`), one undo step. A standard that can't be
//! chosen yet is listed greyed out with why, and never sets another ([`Choice::of_word`]).

use serde_json::json;
use solidcraft_engine::doc::annotations::Annotations;
use solidcraft_engine::geom::gdt::Standard;
use solidcraft_engine::schema::annotation_standard::StandardInUse;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::ui_kit;

const COMMAND: &str = "annotation.standard";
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) component: u64,
    pub(crate) choice: Choice,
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

/// The tolerances another standard refuses, before it is set.
struct Asks {
    heading: String,
    items: Vec<String>,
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
    if frames.len() > LISTED {
        out.push(tr!("ui.annotation_standard.more", count = &(frames.len() - LISTED).to_string()));
    }
    out
}

/// What the rows say for `component`, whose annotations go on plane `plane` when that is placed.
fn shown(app: &SolveApp, component: u64, plane: Option<u64>, pending: Option<Choice>) -> Shown {
    let (annotations, units) = (&app.session.doc.annotations, app.session.doc.units.as_str());
    let stated = plane.and_then(|id| annotations.plane(id)?.source_standards.as_ref());
    let asks = pending.map(|choice| {
        let after = choice.applied(annotations, component);
        let refused = annotations.newly_refused(units, &after, units);
        let standard = after.standard_in_use(component, units);
        Asks {
            heading: tr!("ui.annotation_standard.attention", standard = name(standard), count = &refused.len().to_string()),
            items: named(annotations, &refused, standard),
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
    *pending = pending.filter(|p| p.component == component);
    let act = host.annotation_standard(&shown(app, component, plane, pending.map(|p| p.choice)));
    if let Some(act) = act {
        done(app, component, pending, act);
    }
}

/// `act` in component `component`'s rows: a pick that refuses no tolerance is set at once, any
/// other waits in `pending`.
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
            let (annotations, units) = (&app.session.doc.annotations, app.session.doc.units.as_str());
            if choice == Choice::now(annotations, component) {
                return;
            }
            if !annotations.newly_refused(units, &choice.applied(annotations, component), units).is_empty() {
                *pending = Some(Pending { component, choice });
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

/// The tolerances the standard picked refuses, and Switch or Keep.
fn question(ui: &mut egui::Ui, asks: &Asks) -> Option<Act> {
    ui_kit::status_line(ui, &asks.heading, ui_kit::StatusTone::Warning);
    for item in &asks.items {
        ui_kit::text(ui, item, ui_kit::Text::Inline);
    }
    ui_kit::text(ui, tr!("ui.annotation_standard.kept"), ui_kit::Text::Note("annotation_standard_kept"));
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
/// from `document.units`' reply, on the status line, which offers Undo.
pub(crate) fn say_units_attention(app: &mut SolveApp, reply: &serde_json::Value) {
    let annotations = &app.session.doc.annotations;
    let frames: Vec<u64> = reply.get("needs_attention").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|id| id.as_u64()).collect();
    let Some((plane, _)) = frames.first().and_then(|id| annotations.frame(*id)) else { return };
    let standard = annotations.standard_in_use(plane.component, &app.session.doc.units);
    let line = tr!(
        "ui.annotation_standard.units_attention",
        standard = name(standard),
        count = &frames.len().to_string(),
        items = &named(annotations, &frames, standard).join("; ")
    );
    app.set_status(line, false);
    app.status_undo = true;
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

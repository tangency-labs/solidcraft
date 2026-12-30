//! The Detail View tool's card and a detail view's card (#25423), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool and the region it edits live in
//! `drawing_workspace::detail`; this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::tool_form::host::{SecondaryAction, ToolActions};
use crate::tool_form::{Control, Field};
use crate::ui_kit::Action;

/// The card's key: its window, its remembered drag and its scenario handles.
const CARD: &str = "drawing:detail";
/// The shape icons, in the order of [`shape_field`]'s choices: Circle, Rectangle.
const SHAPE_ICONS: [&str; 2] = ["drawing_detail_circle", "drawing_detail_rect"];

fn tr(id: &'static str) -> &'static str {
    solidcraft_ui_text::tr_by_id(id)
}

/// The region's shape as icons: Circle, then Rectangle.
fn shape_field(selected: &mut usize) -> Field<'_> {
    const LABELS: [&str; 2] = ["ui.drawing_detail.circle", "ui.drawing_detail.rectangle"];
    static NAMES: std::sync::LazyLock<[&'static str; 2]> = std::sync::LazyLock::new(|| LABELS.map(tr));
    Field::control(
        "drawing:detail:shape",
        Control::Icons { leading: None, label: tr!("ui.drawing_detail.shape"), selected, labels: &*NAMES, icons: &SHAPE_ICONS, off: None },
    )
}

/// The tool's card while it is in hand: the shape (0 Circle, 1 Rectangle) and what the next click
/// does (`step`, a message id). It ends with Finish, which, like Cancel, puts the tool away.
pub(crate) fn placing(app: &mut SolveApp, ctx: &egui::Context, shape: &mut usize, step: &'static str) -> Option<Action> {
    let title = tr!("ui.drawing_detail.title");
    drawing_tool_panel::placing(app, ctx, CARD, "drawing.view.detail", title, None, |_, body| {
        body.fields(vec![shape_field(shape), Field::hint(step, tr(step))])
    })
}

/// A detail view's rows as its card edits them, borrowed from the region being edited.
pub(crate) struct Rows<'a> {
    /// 0 Circle, 1 Rectangle.
    pub(crate) shape: &'a mut usize,
    /// The region shown is a circle: one size row (Radius), else two (Width, Height).
    pub(crate) circle: bool,
    pub(crate) centre: [&'a mut String; 2],
    pub(crate) size: [&'a mut String; 2],
    pub(crate) border: &'a mut bool,
    pub(crate) show_location: &'a mut bool,
    /// Set when View settings… is pressed.
    pub(crate) settings: &'a mut bool,
}

/// A detail view's card: shape, centre, size, border, location references and View settings…, with Cancel, Apply and OK
/// (D08). `valid`: OK and Apply can be pressed (the rows read as a region).
pub(crate) fn editing(app: &mut SolveApp, ctx: &egui::Context, valid: bool, rows: Rows<'_>) -> Option<Action> {
    // Labels are keys or English labels: the card's footer translates them, as a feature form's.
    let actions = ToolActions { secondary: Some(SecondaryAction::ApplyAndContinue("Apply")), ..ToolActions::confirm(valid) };
    let card = Card { key: CARD, command: "drawing.view.detail", title: tr!("ui.drawing_detail.edit_title"), actions };
    let Rows { shape, circle, centre: [x, y], size: [a, b], border, show_location, settings } = rows;
    drawing_tool_panel::show(app, ctx, card, |_, body| {
        let centre = Control::Pair { label: tr!("ui.center"), values: [x, y], axes: ["X", "Y"], names: None };
        let mut fields = vec![shape_field(shape), Field::control("drawing:detail:centre", centre)];
        if circle {
            fields.push(Field::expr("drawing:detail:radius", tr!("ui.radius"), a, "10"));
        } else {
            fields.push(Field::expr("drawing:detail:width", tr!("ui.width"), a, "20"));
            fields.push(Field::expr("drawing:detail:height", tr!("ui.height"), b, "20"));
        }
        fields.push(Field::toggle("drawing:detail:border", tr!("ui.drawing_panel.border"), border));
        fields.push(Field::toggle("drawing:detail:location", tr!("ui.drawing_detail.locations"), show_location));
        fields.push(Field::action("drawing:detail:view_settings", tr!("ui.drawing_detail.view_settings"), true, settings));
        body.fields(fields);
    })
}

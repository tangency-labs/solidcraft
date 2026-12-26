//! The Edge Indication tool's card and a placed one's card (#37705), on the shared drawing tool card
//! ([`crate::drawing_tool_panel`]). The tool and the indication it edits live in
//! `drawing_workspace::edge_indication`; this builds only the cards' fields and actions.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::drawing_tool_panel::{self, Card};
use crate::drawing_workspace::edge_indication::{Fields, TWO};
use crate::tool_form::host::{SecondaryAction, ToolActions};
use crate::tool_form::{Control, Field};
use crate::ui_kit::Action;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};

const CARD: &str = "drawing:edge_indication";
const COMMAND: &str = "drawing.edge_indication";

/// The card's rows, borrowed from the tool's draft.
pub(crate) struct Rows<'a> {
    /// The body whose edge it points at, if one is picked.
    pub(crate) edge: Option<&'a str>,
    /// The next click on the sheet picks an edge.
    pub(crate) picking: bool,
    /// Why a placed one's edge isn't found.
    pub(crate) lost: Option<&'a str>,
    pub(crate) fields: &'a mut Fields,
    /// Why the fields make no symbol: OK waits, and the card says why.
    pub(crate) refused: Option<&'a str>,
    /// What the next click does, a message id.
    pub(crate) step: Option<&'static str>,
}

/// What was pressed: the edge selector or its clear, to pick another edge, and the card's button.
pub(crate) struct Answer {
    pub(crate) pick: bool,
    pub(crate) action: Option<Action>,
}

/// Hands `then` the card's fields: the card shows them, [`registration`] accounts for each.
fn with_fields<R>(rows: Rows<'_>, pick: &mut bool, clear: &mut bool, then: impl FnOnce(Vec<Field<'_>>) -> R) -> R {
    let Rows { edge, picking, lost, fields, refused, step } = rows;
    let mut out = vec![Field::control(
        "drawing:edge_indication:edge",
        Control::Pick {
            label: "Edge",
            text: edge.unwrap_or(tr!("dialog.select")),
            active: picking,
            filled: edge.is_some(),
            tip: tr!("ui.drawing_edge_indication.pick"),
            clear_tip: "",
            handles: ["drawing:edge_indication:edge", ""],
            pick,
            clear,
        },
    )];
    if let Some(lost) = lost {
        out.push(Field::warning("lost", lost));
    }
    let allowances = [
        tr!("ui.drawing_edge_indication.plus"),
        tr!("ui.drawing_edge_indication.minus"),
        tr!("ui.drawing_edge_indication.either"),
        tr!("ui.drawing_edge_indication.two"),
    ];
    let directions =
        [tr!("ui.drawing_edge_indication.any_direction"), tr!("ui.drawing_edge_indication.horizontal"), tr!("ui.drawing_edge_indication.vertical")];
    let Fields { allowance, size, upper, lower, direction, all_round } = fields;
    let two = *allowance == TWO;
    out.push(
        Field::choice("drawing:edge_indication:allowance", tr!("ui.drawing_edge_indication.allowance"), allowance, &allowances)
            .target("drawing:edge_indication:allowance"),
    );
    let mut limit = |id, label, value| out.push(Field::text(id, label, value, "mm").target(id));
    if two {
        limit("drawing:edge_indication:upper", tr!("ui.drawing_edge_indication.upper"), upper);
        limit("drawing:edge_indication:lower", tr!("ui.drawing_edge_indication.lower"), lower);
    } else {
        limit("drawing:edge_indication:size", tr!("ui.drawing_edge_indication.size"), size);
    }
    out.push(
        Field::choice("drawing:edge_indication:direction", tr!("ui.drawing_edge_indication.direction"), direction, &directions)
            .target("drawing:edge_indication:direction"),
    );
    out.push(
        Field::toggle("drawing:edge_indication:all_round", tr!("ui.drawing_edge_indication.all_round"), all_round)
            .target("drawing:edge_indication:all_round"),
    );
    if let Some(why) = refused {
        out.push(Field::error_status("refused", why));
    }
    if let Some(step) = step {
        out.push(Field::hint(step, solidcraft_ui_text::tr_by_id(step)));
    }
    then(out)
}

/// The tool's card while placing (Finish only, D08), else a placed one's with Cancel, Apply and OK.
pub(crate) fn card(app: &mut SolveApp, ctx: &egui::Context, placing: bool, rows: Rows<'_>) -> Answer {
    let title = tr!("cmd.drawing.edge_indication");
    let valid = rows.refused.is_none();
    let (mut pick, mut clear) = (false, false);
    let body = |_: &mut SolveApp, body: &mut crate::dialogs::tool_body::DesktopToolBody<'_>| {
        with_fields(rows, &mut pick, &mut clear, |fields| body.fields(fields));
    };
    let action = if placing {
        drawing_tool_panel::placing(app, ctx, CARD, COMMAND, title, None, body)
    } else {
        let actions = ToolActions { secondary: Some(SecondaryAction::ApplyAndContinue("Apply")), ..ToolActions::confirm(valid) };
        drawing_tool_panel::show(app, ctx, Card { key: CARD, command: COMMAND, title, actions }, body)
    };
    Answer { pick: pick || clear, action }
}

/// What `drawing.edge_indication.add` takes, which the tool runs: the ribbon's command has no inputs
/// of its own.
const INPUTS: &[&str] = &[
    "view",
    "edge",
    "along",
    "at",
    "indication.limits.one.sign",
    "indication.limits.one.size_mm",
    "indication.limits.two.upper_mm",
    "indication.limits.two.lower_mm",
    "indication.direction",
    "indication.all_round",
    "dry_run",
];

/// The tool for the command registry's check: its card with one limit and with two.
pub(crate) fn registration() -> Result<Registration, String> {
    let boundary = NodeId::new(CARD).map_err(|e| e.to_string())?;
    let modes = vec![mode(&boundary, "one_limit", 0)?, mode(&boundary, "two_limits", TWO)?];
    Ok(Registration::Interactive { command: COMMAND, boundary, modes, inventory: Some(INPUTS) })
}

/// Where each input comes from while Allowance is at row `allowance`.
fn mode(boundary: &NodeId, key: &str, allowance: usize) -> Result<Mode, String> {
    let field = |name: &str| boundary.child(&format!("{CARD}:{name}")).map_err(|e| e.to_string());
    let panel = |parameter, name: &str| Ok::<_, String>(Input { parameter, route: Route::Panel(field(name)?) });
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let edge = Route::PickGroup { field: field("edge")?, role: field("edge")?, parameters: &["view", "edge"] };
    let mut inputs = vec![
        Input { parameter: None, route: edge },
        system("along", "the leader ends at the point of the edge nearest the symbol"),
        system("at", "the click that places the symbol"),
        system("dry_run", "the sheet previews the symbol instead"),
        panel(Some("indication.direction"), "direction")?,
        panel(Some("indication.all_round"), "all_round")?,
    ];
    if allowance == TWO {
        inputs.extend([
            panel(None, "allowance")?,
            system("indication.limits.one.sign", "each of two limits has its own sign"),
            system("indication.limits.one.size_mm", "two limits are asked for"),
            panel(Some("indication.limits.two.upper_mm"), "upper")?,
            panel(Some("indication.limits.two.lower_mm"), "lower")?,
        ]);
    } else {
        inputs.extend([
            panel(Some("indication.limits.one.sign"), "allowance")?,
            panel(Some("indication.limits.one.size_mm"), "size")?,
            system("indication.limits.two.upper_mm", "one limit is asked for"),
            system("indication.limits.two.lower_mm", "one limit is asked for"),
        ]);
    }
    let mut fields = Fields { allowance, ..Fields::default() };
    let rows = Rows { edge: None, picking: true, lost: None, fields: &mut fields, refused: None, step: None };
    let key = NodeId::new(key).map_err(|e| e.to_string())?;
    with_fields(rows, &mut false, &mut false, |fields| Mode::bind(key, boundary, &fields, &inputs, None))
}

//! Register the borrowed Parting Draft rows for every distinct form shape.
use crate::SolveApp;
use crate::dialogs::tool_body::{Picks, ToolBody, describe};
use crate::dialogs::{Dialog, Kind};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Field, GeometryPick, PickOutcome};

const COMMAND: &str = "solid.parting_draft";

// A saved plane can be explicit, and a face reference can use a name or
// point. The different wire representations still address one pick each.
const PLANE: &[&str] = &[
    "plane",
    "plane.origin[]",
    "plane.origin.x",
    "plane.origin.y",
    "plane.origin.z",
    "plane.normal[]",
    "plane.normal.x",
    "plane.normal.y",
    "plane.normal.z",
    "plane.x_dir[]",
    "plane.x_dir.x",
    "plane.x_dir.y",
    "plane.x_dir.z",
    "plane.y_dir[]",
    "plane.y_dir.x",
    "plane.y_dir.y",
    "plane.y_dir.z",
];
const EXCLUDE: &[&str] = &[
    "exclude[]",
    "exclude[][]",
    "exclude[].x",
    "exclude[].y",
    "exclude[].z",
    "exclude[].point[]",
    "exclude[].point.x",
    "exclude[].point.y",
    "exclude[].point.z",
];

struct Rows(Result<Visit, String>);

impl ToolBody for Rows {
    fn picks(&mut self, picks: Picks<'_>) {
        // Use the same ordinal IDs as the dialog's grouped pick boxes.
        for (role, input) in picks.roles().zip(picks.inputs()) {
            let id = format!("pick_{role}");
            let pick = GeometryPick {
                label: input.label,
                prompt: "",
                help: "",
                active: false,
                filled: !input.items.is_empty(),
                available: true,
                clearable: false,
                expanded: input.multi.then_some(false),
                chain: input.chain,
                listed: None,
            };
            let mut outcome = PickOutcome::default();
            self.fields(vec![Field::accessory(&id, Accessory::GeometryPick(&pick, &mut outcome))]);
        }
    }

    fn fields(&mut self, fields: Vec<Field<'_>>) {
        let visit = std::mem::replace(&mut self.0, Err(String::new()));
        self.0 = visit.and_then(|v| v.batch(&fields));
    }
}

fn id(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| e.to_string())
}

fn mode(app: &mut SolveApp, boundary: &NodeId, key: &str, edit: bool, split: bool) -> Result<Mode, String> {
    let mut dialog = Dialog::for_command(app, COMMAND).ok_or("missing Parting Draft dialog")?;
    let Kind::PartingDraft { split: enabled, .. } = &mut dialog.kind else {
        return Err("unexpected Parting Draft dialog".into());
    };
    *enabled = split;
    if edit {
        dialog.editing = Some((1, None));
        dialog.extra.insert("feature_edit_name".into(), "Draft".into());
    }
    let mut rows = Rows(Ok(Visit::new(boundary.clone())));
    describe(app, &mut dialog, &mut rows);

    let mut inputs = Vec::new();
    for (field, role, parameters) in [("tool/pick_0", "plane", PLANE), ("tool/pick_1", "body", &["body"][..]), ("tool/pick_2", "exclude", EXCLUDE)] {
        inputs.push(Input { parameter: None, route: Route::PickGroup { field: id(field)?, role: id(role)?, parameters } });
    }
    inputs.push(Input {
        parameter: Some("angle"),
        route: Route::PanelOnly {
            field: id("tool/pd_angle")?,
            reason: "The plane identifies no specific drafted wall or reference edge. Revisit when a stable wall and angle datum are available.",
            reviewer: "#34985 (maintainer review pending)",
        },
    });
    inputs.push(Input { parameter: Some("method"), route: Route::Panel(id("tool/pd_method")?) });
    inputs.push(Input { parameter: Some("split"), route: Route::Panel(id("tool/pd_split")?) });
    inputs.push(Input {
        parameter: Some("name"),
        route: if edit { Route::Panel(id("tool/name")?) } else { Route::System { reason: "The timeline assigns the initial feature name." } },
    });
    if split {
        // The two text fields contribute consecutive elements of one array.
        inputs.push(Input { parameter: Some("body_names[]"), route: Route::Panel(id("tool/pd_pos_name")?) });
        inputs.push(Input { parameter: None, route: Route::Panel(id("tool/pd_neg_name")?) });
    } else {
        inputs.push(Input { parameter: Some("body_names[]"), route: Route::System { reason: "Only a split creates two named bodies." } });
    }
    for (parameter, reason) in [
        ("body_name", "The draft modifies the target body. Split results use body_names."),
        ("body_names", "The single-name shorthand is API-only. The form emits an ordered pair."),
        ("participants", "The Body pick identifies the sole draft target."),
        ("participants[]", "A parting draft cannot take multiple target bodies."),
    ] {
        inputs.push(Input { parameter: Some(parameter), route: Route::System { reason } });
    }
    rows.0?.finish(id(key)?, &inputs, None)
}

pub(super) fn registration() -> Result<Registration, String> {
    let mut app = SolveApp::new(solidcraft_engine_app::session(), Default::default());
    let boundary = id("tool")?;
    // Enlarge and Shrink share their fields. A flat back disables the
    // split toggle and presents the same fields as an unsplit body.
    let modes = vec![
        mode(&mut app, &boundary, "create", false, false)?,
        mode(&mut app, &boundary, "create_split", false, true)?,
        mode(&mut app, &boundary, "edit", true, false)?,
        mode(&mut app, &boundary, "edit_split", true, true)?,
    ];
    Ok(Registration::Interactive { command: COMMAND, boundary, modes, inventory: None })
}

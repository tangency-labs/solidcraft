//! Move Edge: one straight edge between two flat faces and how far it goes along X, Y and Z. The
//! command tilts the faces and says why an edge can't be moved.
use crate::dialogs::tool_body::ToolBody;
use crate::{
    SolveApp,
    dialogs::{Kind, length_default, shown_expr},
    selection::{EDGES, SelInput},
    tool_form::Field,
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{Feature, FeatureKind, expr::Kind as ValueKind},
};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};

#[derive(Clone, Debug)]
pub struct MoveEdge {
    /// How far the edge goes along world X, Y and Z.
    pub translate: [String; 3],
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "solid.move_edge").then(|| {
        let zero = || length_default(&app.session, "0");
        (Kind::MoveEdge(MoveEdge { translate: [zero(), zero(), zero()] }), vec![SelInput::new("Edge", EDGES, false)])
    })
}

fn fields(c: &mut MoveEdge) -> [Field<'_>; 3] {
    let [x, y, z] = &mut c.translate;
    [Field::expr("dx", "X Distance", x, ""), Field::expr("dy", "Y Distance", y, ""), Field::expr("dz", "Z Distance", z, "")]
}

pub fn rows(host: &mut impl ToolBody, c: &mut MoveEdge) -> bool {
    host.show(fields(c))
}

/// What the command takes and where the window gets it from.
pub fn registration() -> Result<Registration, String> {
    let id = |name: &str| NodeId::new(name).map_err(|e| e.to_string());
    let window = id("move_edge")?;
    let field = |name: &str| window.child(name).map_err(|e| e.to_string());
    let distance = |parameter, field| Input {
        parameter: Some(parameter),
        route: Route::PanelOnly {
            field,
            reason: "typed for now, arrows to drag the edge by are left for a later change",
            reviewer: "not reviewed yet, asked for in the pull request (#15551)",
        },
    };
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    const EDGE: &str = "the edge picked in the view, by a point on it";
    const SCRIPT: &str = "a script's way to say it, the window has no field for it";
    let inputs = [
        distance("translate.x", field("dx")?),
        distance("translate.y", field("dy")?),
        distance("translate.z", field("dz")?),
        system("translate[]", "the three distances as one list"),
        system("edges[][]", EDGE),
        system("edges[].x", EDGE),
        system("edges[].y", EDGE),
        system("edges[].z", EDGE),
        system("edges[].point[]", EDGE),
        system("edges[].point.x", EDGE),
        system("edges[].point.y", EDGE),
        system("edges[].point.z", EDGE),
        system("edges[].body", SCRIPT),
        system("edges[].index", SCRIPT),
        system("body", "the body the picked edge is on"),
        system("name", SCRIPT),
        system("body_name", SCRIPT),
        system("body_names", SCRIPT),
        system("body_names[]", SCRIPT),
        system("participants", SCRIPT),
        system("participants[]", SCRIPT),
    ];
    let mut draft = MoveEdge { translate: Default::default() };
    let mode = Mode::bind(id("move")?, &window, &fields(&mut draft), &inputs, None)?;
    Ok(Registration::Interactive { command: "solid.move_edge", boundary: window, modes: vec![mode], inventory: None })
}

pub fn commands(app: &SolveApp, c: &MoveEdge, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let Some(Sel::Edge { body, point, .. }) = crate::selection::items(inputs, 0).first() else {
        return Err(tr!(app, "error.move_edge_pick").into());
    };
    // A new window starts at zero: OK waits for a distance, and there is no failure to report yet.
    if c.translate.iter().all(|t| crate::dialogs::literal_zero(t)) {
        return Err(tr!(app, "error.move_edge_distance").into());
    }
    let mut args = json!({"edges": [[point.x, point.y, point.z]], "translate": c.translate, "body": body});
    if let Value::Object(args) = &mut args {
        for (k, v) in extra {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("solid.move_edge".into(), args)])
}

pub fn for_feature(app: &SolveApp, f: &Feature) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::MoveEdge { edges, translate, body } = &f.kind else { return None };
    let (_, mut inputs) = start(app, "solid.move_edge")?;
    let only = body.as_deref();
    // By its stored name first, so an edge an earlier change moved comes back; else where it was.
    let items = edges.iter().enumerate().filter_map(|(i, e)| {
        f.edge_names
            .get(i)
            .and_then(|name| crate::dialogs::named_refill(&app.session, only, name, e.0, true))
            .or_else(|| crate::dialogs::edge_sel_on(&app.session, only, e.0))
    });
    if let Some(input) = inputs.first_mut() {
        input.items = items.collect();
    }
    let translate = translate.each_ref().map(|e| shown_expr(e, ValueKind::Length));
    Some((Kind::MoveEdge(MoveEdge { translate }), inputs, Map::new()))
}

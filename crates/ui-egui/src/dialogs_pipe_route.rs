//! Pipe Route: the tool panel of the `pipe_route.*` commands (`cmd/route.rs` in the engine).
//! Its draft is a new route: a name, the pipe spec (size, schedule, elbow) and the centreline
//! points, one `x, y, z` per line; Done and Apply build it with `pipe_route.create`. Below the
//! draft are the design's routes: picking one shows its cut list in a card that moves one of its
//! points (`pipe_route.move_point`), gives it the spec above (`pipe_route.edit`) or deletes it.
//! Starting any `pipe_route.*` command from the ribbon or the command search opens it.

use serde_json::{Value, json};
use solidcraft_panel_layout::form::CardDelete;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelInput;
use crate::tool_form::{Accessory, CatalogItem, Content, Control, Field, Report};

/// The command the panel's draft runs, and whose name and icon its header shows.
pub(crate) const CREATE: &str = "pipe_route.create";

/// The sizes, schedules and elbows the panel offers (`pipe_route.fittings` has them all).
const SIZES: &[&str] = &["1/2 in", "3/4 in", "1 in", "1 1/4 in", "1 1/2 in", "2 in", "2 1/2 in", "3 in", "4 in"];
const NPS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0];
const SCHEDULES: &[&str] = &["Sch 10S", "Sch 40", "Sch 80"];
const SCHEDULE_IDS: &[&str] = &["10S", "40", "80"];
const ELBOWS: &[&str] = &["Long radius", "Short radius"];
const ELBOW_IDS: &[&str] = &["long_radius", "short_radius"];

/// The panel's draft and the route it has picked; the routes come from the engine.
#[derive(Clone, Debug)]
pub struct PipeRoute {
    pub name: String,
    pub size: usize,
    pub schedule: usize,
    pub elbow: usize,
    /// The centreline, one `x, y, z` per line (mm).
    pub points: String,
    /// The picked route's name, its point to move, and the move.
    pub picked: Option<String>,
    pub point: usize,
    pub delta: [String; 3],
    pub carry: bool,
    /// The routes for a design tab and revision, and the picked route's details.
    cache: Option<((u64, u64), Value, Value)>,
    /// What the last action on a picked route did, or why it was refused.
    pub status: Option<(String, bool)>,
}

impl Default for PipeRoute {
    fn default() -> Self {
        PipeRoute {
            name: "Route1".into(),
            size: 2,
            schedule: 1, // Sch 40, the default before Sch 10S was offered
            elbow: 0,
            points: "0, 0, 0\n1000, 0, 0\n1000, 800, 0".into(),
            picked: None,
            point: 0,
            delta: ["100".into(), "0".into(), "0".into()],
            carry: true,
            cache: None,
            status: None,
        }
    }
}

/// The panel for `pipe_route.create`, its draft named after the routes already in the design.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == CREATE).then(|| {
        let route = PipeRoute { name: next_name(app), ..PipeRoute::default() };
        (Kind::PipeRoute(Box::new(route)), Vec::new())
    })
}

/// Open the panel (any `pipe_route.*` command from the ribbon or the command search). An open
/// one stays as it is.
pub fn open(app: &mut SolveApp) {
    if app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::PipeRoute(_))) {
        return;
    }
    if let Some(d) = Dialog::for_command(app, CREATE) {
        app.view_windows.start_tool_panel(app.docs.current_tab());
        app.dialog = Some(d);
    }
}

/// The first `RouteN` no component of the design is called: a route is a component of its name.
fn next_name(app: &SolveApp) -> String {
    (1..=10_000).map(|n| format!("Route{n}")).find(|name| app.session.doc.find_component(name).is_none()).unwrap_or_else(|| "Route1".into())
}

/// The centreline points in `text`: one `x, y, z` per line (commas or spaces), blank lines skipped.
pub fn parse_points(text: &str) -> Result<Vec<[f64; 3]>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut v = Vec::new();
        for token in line.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()) {
            match token.parse::<f64>() {
                Ok(x) if x.is_finite() => v.push(x),
                // A token that is not a number is a point the user did not give: refuse it
                // rather than dropping it and reading the rest as millimetres.
                _ => return Err(tr!("ui.route_bad_point", line = &(i + 1).to_string())),
            }
        }
        match v.as_slice() {
            [x, y, z] => out.push([*x, *y, *z]),
            _ => return Err(tr!("ui.route_bad_point", line = &(i + 1).to_string())),
        }
    }
    Ok(out)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| format!("{}", (x * 10.0).round() / 10.0)),
        v => v.to_string(),
    }
}

/// `p` with the draft's spec: its size, schedule and elbow.
fn with_spec(d: &PipeRoute, mut p: Value) -> Value {
    p["nps"] = json!(NPS.get(d.size).copied().unwrap_or(1.0));
    p["schedule"] = json!(SCHEDULE_IDS.get(d.schedule).copied().unwrap_or("40"));
    p["elbow"] = json!(ELBOW_IDS.get(d.elbow).copied().unwrap_or("long_radius"));
    p
}

/// What Done and Apply run: the draft's route.
pub(crate) fn commands(d: &PipeRoute) -> Result<Vec<(String, Value)>, String> {
    let points = parse_points(&d.points)?;
    Ok(vec![(CREATE.into(), with_spec(d, json!({"name": d.name.trim(), "points": points})))])
}

/// Apply built the draft's route: pick it, so its card shows its cut list, and name the next one.
pub(crate) fn applied_again(app: &SolveApp, d: &mut PipeRoute) {
    d.picked = Some(d.name.trim().to_string());
    d.point = 0;
    d.cache = None;
    d.status = None;
    d.name = next_name(app);
}

impl PipeRoute {
    /// The routes and the picked one's details, for the design as it is now.
    fn data(&mut self, app: &mut SolveApp) -> (Value, Value) {
        // Two open designs can share a revision: the tab is part of the key, or the panel shows
        // the last design's routes and acts on a same-named route in this one.
        let revision = (app.docs.active_tab(), app.session.revision);
        if let Some((key, list, got)) = &self.cache
            && *key == revision
        {
            return (list.clone(), got.clone());
        }
        let list = app.session.execute("pipe_route.list", &json!({})).unwrap_or_else(|_| json!({"routes": []}));
        let known = |n: &str| list["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["name"] == n));
        if self.picked.as_deref().is_some_and(|n| !known(n)) {
            self.picked = None;
            self.status = None;
        }
        let got = match &self.picked {
            Some(n) => app.session.execute("pipe_route.get", &json!({"route": n})).unwrap_or(Value::Null),
            None => Value::Null,
        };
        self.cache = Some((revision, list.clone(), got.clone()));
        (list, got)
    }

    fn done(&mut self, r: Result<Value, String>, what: &str) {
        self.cache = None;
        self.status = Some(match r {
            Ok(v) => {
                let pieces = v["pieces"].as_array().map_or(0, Vec::len).to_string();
                let pipes = v["cut_list"].as_array().map_or(0, Vec::len).to_string();
                let welds = text(&v["welds"]);
                let line = if v["free_dof"].as_array().is_some_and(|f| !f.is_empty()) {
                    tr!("ui.route_done_free", what = what, pieces = &pieces, pipes = &pipes, welds = &welds)
                } else {
                    tr!("ui.route_done", what = what, pieces = &pieces, pipes = &pipes, welds = &welds)
                };
                (line, false)
            }
            Err(e) => (e, true),
        });
    }
}

/// Whether a feature editor or another dialog holds the design. A route change made now is not in
/// the editor's snapshot, so cancelling the editor would drop the route. (This panel's own dialog
/// is out of `app.dialog` while it draws.)
fn editor_open(app: &SolveApp) -> bool {
    app.pending_feature_edit.is_some() || app.editing_state.is_some() || app.dialog.is_some()
}

fn move_point(app: &mut SolveApp, d: &mut PipeRoute, route: &str, at: &Value) {
    if editor_open(app) {
        d.status = Some((tr!("ui.route_editor_open").to_string(), true));
        return;
    }
    let delta: Option<Vec<f64>> = d.delta.iter().map(|s| s.trim().parse::<f64>().ok().filter(|v| v.is_finite())).collect();
    let Some(delta) = delta else {
        d.status = Some((tr!("ui.route_bad_move").to_string(), true));
        return;
    };
    let r = app.run("pipe_route.move_point", json!({"route": route, "at": at, "delta": delta, "carry": d.carry}));
    d.done(r, tr!("ui.route_moved"));
}

/// The panel's body: the new route's draft, then the design's routes and the picked one's card.
/// A card's actions run at once; Done and Apply build the draft ([`commands`]).
pub(crate) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, d: &mut PipeRoute) -> bool {
    let mut points_changed = false;
    let enter = host.show([
        Field::content("route_new", Content::Heading(tr!("ui.route_new"))),
        Field::text("route_name", "Name", &mut d.name, "Route1"),
        Field::choice("route_size", "Size", &mut d.size, SIZES),
        Field::choice("route_schedule", tr!("ui.route_schedule"), &mut d.schedule, SCHEDULES),
        Field::choice("route_elbow", tr!("ui.route_elbows"), &mut d.elbow, ELBOWS),
        Field::content(
            "route_points",
            Content::Multiline { label: tr!("ui.route_points"), value: &mut d.points, rows: 6, limit: 20_000, changed: &mut points_changed },
        ),
    ]);
    // Done and Apply wait for points they can build: say which line holds them up.
    if let Err(why) = parse_points(&d.points) {
        host.show([Field::error_status("route_points_error", &why)]);
    }
    let (list, _) = d.data(app);
    let routes = list["routes"].as_array().cloned().unwrap_or_default();
    host.show([Field::content("route_routes", Content::Heading(tr!("ui.route_routes")))]);
    if routes.is_empty() {
        host.show([Field::hint("route_none", tr!("ui.route_none"))]);
    } else {
        let items = routes
            .iter()
            .map(|r| {
                let name = text(&r["name"]);
                let line = tr!(
                    "ui.route_line",
                    name = &name,
                    nps = &text(&r["nps"]),
                    schedule = &text(&r["schedule"]),
                    elbow = &text(&r["elbow"]).replace('_', " "),
                    pieces = &text(&r["pieces"]),
                    pipes = &text(&r["pipes"]),
                    length = &text(&r["pipe_length"])
                );
                CatalogItem { target: format!("route:{name}"), key: name, tip: line.clone(), label: line, image: None, color: None, removable: false }
            })
            .collect();
        let mut chosen = None;
        host.show([Field::accessory("route_list", Accessory::List { items, selected: d.picked.as_deref(), chosen: &mut chosen, visible_rows: 5 })]);
        if let Some(name) = chosen {
            d.picked = if d.picked.as_deref() == Some(name.as_str()) { None } else { Some(name) };
            d.point = 0;
            d.cache = None;
        }
    }
    let (_, got) = d.data(app);
    if let Some(name) = d.picked.clone()
        && !got.is_null()
    {
        route_card(app, host, d, &name, &got);
    }
    if let Some((message, error)) = &d.status {
        host.show([if *error { Field::error_status("route_status", message) } else { Field::status("route_status", message) }]);
    }
    enter
}

/// The picked route's card: its cut list, the point to move and the move, the spec change and
/// its bin. What it asks for runs at once.
fn route_card(app: &mut SolveApp, host: &mut impl ToolBody, d: &mut PipeRoute, name: &str, got: &Value) {
    let heading = [tr!("ui.pipe"), solidcraft_ui_text::tr_label("Size"), tr!("ui.route_cut_length")].join("   ");
    let mut cut = vec![Report::line("route_cut_heading", heading)];
    for (i, c) in got["cut_list"].as_array().into_iter().flatten().enumerate() {
        let size = tr!("ui.route_size_schedule", nps = &text(&c["nps"]), schedule = &text(&c["schedule"]));
        let length = format!("{:.1}", c["length"].as_f64().unwrap_or(0.0));
        cut.push(Report::line(&format!("route_cut_{i}"), [text(&c["piece"]), size, length].join("   ")));
    }
    let cut = [Report::Section { id: "route_cut_list".into(), label: tr!("ui.route_cut_list", route = name), expanded: true, rows: cut }];
    let points: Vec<String> = got["points"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, p)| tr!("ui.route_point_line", index = &(i + 1).to_string(), x = &text(&p[0]), y = &text(&p[1]), z = &text(&p[2])))
        .collect();
    let names: Vec<&str> = points.iter().map(String::as_str).collect();
    d.point = d.point.min(names.len().saturating_sub(1));
    let (mut do_move, mut do_edit, mut do_delete) = (false, false, false);
    let card = format!("route:{name}");
    let bin = format!("route:{name}:delete");
    let [dx, dy, dz] = &mut d.delta;
    let children = vec![
        Field::content("route_cut", Content::Report(&cut)),
        Field::choice("route_point", "Point", &mut d.point, &names),
        Field::content("route_move_by", Content::Caption(tr!("ui.route_move_by"))),
        Field::text("route_dx", "X", dx, "0"),
        Field::text("route_dy", "Y", dy, "0"),
        Field::text("route_dz", "Z", dz, "0"),
        Field::toggle("route_carry", tr!("ui.route_carry"), &mut d.carry),
        Field::control(
            "route_actions",
            Control::Actions {
                buttons: vec![
                    ("route:move_point", tr!("ui.route_move_point"), true, &mut do_move),
                    ("route:apply_spec", tr!("ui.route_apply_spec"), true, &mut do_edit),
                ],
            },
        ),
    ];
    host.show([Field::reference_card(&card, name, "pipe", true, children).with_card_delete(CardDelete {
        tooltip: tr!("ui.route_delete"),
        target: &bin,
        clicked: &mut do_delete,
    })]);
    if !(do_move || do_edit || do_delete) {
        return;
    }
    if editor_open(app) {
        d.status = Some((tr!("ui.route_editor_open").to_string(), true));
        return;
    }
    if do_move {
        let at = got["points"].get(d.point).cloned().unwrap_or(Value::Null);
        move_point(app, d, name, &at);
    }
    if do_edit {
        let r = app.run("pipe_route.edit", with_spec(d, json!({"route": name})));
        d.done(r, tr!("ui.route_rebuilt"));
    }
    if do_delete {
        let r = app.run("pipe_route.delete", json!({"route": name}));
        d.cache = None;
        d.status = Some(match r {
            Ok(_) => (tr!("ui.route_deleted", route = name), false),
            Err(e) => (e, true),
        });
        d.picked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn panel(h: &Harness) -> Option<&PipeRoute> {
        match &h.app.dialog.as_ref()?.kind {
            Kind::PipeRoute(d) => Some(d),
            _ => None,
        }
    }

    #[test]
    fn points_are_read_one_per_line_and_a_bad_line_is_named() {
        crate::i18n::install();
        assert_eq!(parse_points("0, 0, 0\n\n 1000 0 0\n1000,800,0").unwrap(), vec![[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [1000.0, 800.0, 0.0]]);
        assert_eq!(parse_points("0, 0, 0\n1, 2").unwrap_err(), "Line 2: give x, y, z in mm.");
        // A token that is not a number is refused, not dropped.
        assert_eq!(parse_points("100 cm, 0, 0").unwrap_err(), "Line 1: give x, y, z in mm.");
        assert_eq!(parse_points("0, bad, 100, 0").unwrap_err(), "Line 1: give x, y, z in mm.");
    }

    #[test]
    fn a_route_change_is_refused_while_a_feature_editor_is_open() {
        let mut h = Harness::new();
        h.app.run(CREATE, json!({"name": "Route1", "nps": 1.0, "points": [[0, 0, 0], [1000, 0, 0], [1000, 800, 0]]})).unwrap();
        h.app.start("solid.box");
        h.frames(4);
        assert!(h.app.dialog.is_some(), "the box's editor is open");
        let mut d = PipeRoute { picked: Some("Route1".into()), ..PipeRoute::default() };
        move_point(&mut h.app, &mut d, "Route1", &json!([0.0, 0.0, 0.0]));
        assert!(d.status.as_ref().is_some_and(|(_, error)| *error), "{:?}", d.status);
        let got = h.app.run("pipe_route.get", json!({"route": "Route1"})).unwrap();
        assert_eq!(got["points"][0], json!([0.0, 0.0, 0.0]), "nothing moved");
    }

    #[test]
    fn pipe_route_commands_open_the_tool_panel_whose_apply_builds_the_route() {
        let mut h = Harness::new();
        h.app.start("pipe_route.list");
        h.frames(3);
        assert!(panel(&h).is_some(), "every pipe_route command opens the Pipe Route tool panel");
        assert!(crate::scenario::rect_of("dialog:outer").is_some(), "the panel is the tool panel on the right");
        assert!(h.widget("Points (x, y, z in mm, one per line)").is_some());
        assert_eq!(panel(&h).map(|d| d.name.as_str()), Some("Route1"));
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(3);
        let list = h.app.run("pipe_route.list", json!({})).unwrap();
        assert_eq!(list["routes"][0]["name"], "Route1");
        let d = panel(&h).expect("Apply keeps the panel open");
        assert_eq!(d.picked.as_deref(), Some("Route1"), "the route just built is picked");
        assert_eq!(d.name, "Route2", "the next route gets a name of its own");
        h.step(&json!({"widget":"Move Point"})).unwrap();
        h.frames(3);
        let got = h.app.run("pipe_route.get", json!({"route": "Route1"})).unwrap();
        assert_eq!(got["points"][0], json!([100.0, 0.0, 0.0]), "the first point moved 100 mm along X");
        h.app.run("file.new", json!({})).unwrap();
        h.frames(3);
        assert!(panel(&h).is_none_or(|d| d.picked.is_none() && d.status.is_none()), "a new design shows nothing of the last one");
    }
}

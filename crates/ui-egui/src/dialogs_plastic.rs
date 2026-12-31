//! Plastic dialogs: Boss, Lip / Groove, Snap Fit and Rest (placed by a pick on a face), Manage
//! Plastic Rules and Assign Plastic Rule. Values left empty take the body's plastic rule.

use crate::dialogs::put;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::Field;
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::plastic::PlasticRule;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, saved_face_sel, shown_expr};
use crate::selection::{FACES, PLANAR_FACES, POINTS, SelInput, point_value as pt};

crate::dialog_descriptor::dialog_descriptors! {
    #[derive(Clone, Debug)]
    pub enum Pl {
        Boss("plastic.boss", "BOSS", [("Position", PLANAR_FACES, false)],
            FeatureKind::Boss { positions, points, diameter, height, hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset, .. }) {
            placement: Placement = Placement::Single => Placement::of(positions, points),
            // The picks of the other kind of placement (faces or sketch points), for a switch back.
            other_picks: Vec<Sel> = Vec::new() => Vec::new(),
            diameter: String = "6 mm".into() => shown_expr(diameter, ValueKind::Length),
            height: String = "10 mm".into() => shown_expr(height, ValueKind::Length),
            hole_diameter: String = "3 mm".into() => shown_expr(&s(hole_diameter), ValueKind::Length),
            hole_depth: String = String::new() => shown_expr(&s(hole_depth), ValueKind::Length),
            draft: String = String::new() => shown_expr(&s(draft), ValueKind::Angle),
            fillet: String = String::new() => shown_expr(&s(fillet), ValueKind::Length),
            ribs: String = "0".into() => ribs.as_deref().map(str::to_string).unwrap_or_else(|| "0".into()),
            rib_thickness: String = "1 mm".into() => rib_size(rib_thickness, ribs, "1 mm"),
            rib_length: String = "3 mm".into() => rib_size(rib_length, ribs, "3 mm"),
            rib_offset: String = "1 mm".into() => rib_size(rib_offset, ribs, "1 mm"),
        } => json!({"diameter": diameter, "height": height});
        Lip("plastic.lip", "LIP", [("Rim face", FACES, false)],
            FeatureKind::Lip { groove, width, height, gap, outside, .. }) {
            groove: bool = false => *groove,
            width: String = "1.5 mm".into() => shown_expr(width, ValueKind::Length),
            height: String = "2 mm".into() => shown_expr(height, ValueKind::Length),
            gap: String = String::new() => shown_expr(&s(gap), ValueKind::Length),
            outside: bool = false => *outside,
        } => json!({"width": width, "height": height, "type": if *groove { "groove" } else { "lip" }, "side": if *outside { "outside" } else { "inside" }});
        Rest("plastic.rest", "REST", [("Position", PLANAR_FACES, false)],
            FeatureKind::Rest { width, length, height, draft, thickness, .. }) {
            round: bool = true => length.is_none(),
            diameter: String = "10 mm".into() => if length.is_none() { shown_expr(width, ValueKind::Length) } else { "10 mm".into() },
            width: String = "10 mm".into() => if length.is_some() { shown_expr(width, ValueKind::Length) } else { "10 mm".into() },
            length: String = "15 mm".into() => length.as_deref().map(|l| shown_expr(l, ValueKind::Length)).unwrap_or_else(|| "15 mm".into()),
            height: String = "2 mm".into() => shown_expr(height, ValueKind::Length),
            draft: String = String::new() => shown_expr(&s(draft), ValueKind::Angle),
            thickness: String = String::new() => shown_expr(&s(thickness), ValueKind::Length),
        } => json!({"width": if *round { diameter } else { width }, "height": height});
        ; custom {
            SnapFit {
                hook: usize,
                length: String,
                thickness: String,
                width: String,
                catch_depth: String,
                catch_length: String,
                base_height: String,
                new_body: bool,
            },
            /// The rule manager: the rule shown (index into the rules, past the end for a new one).
            Rules {
                pick: usize,
                name: String,
                values: Vec<String>,
                active: bool,
                loaded: Option<usize>,
            },
            Assign {
                rule: usize,
            },
        }
    }
}

/// How a Boss dialog places its bosses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    /// One place on a face; another click moves it there.
    #[default]
    Single,
    /// A boss at each place clicked, all on faces that look the same way.
    Several,
    /// A boss at each picked point of a sketch, which it follows.
    SketchPoints,
}

impl Placement {
    const ALL: [Placement; 3] = [Placement::Single, Placement::Several, Placement::SketchPoints];
    const LABELS: [&'static str; 3] = ["ui.single", "ui.boss_several_places", "ui.boss_sketch_points"];

    fn of(positions: &[solidcraft_engine::doc::FacePick], points: &Option<solidcraft_engine::doc::SketchPoints>) -> Placement {
        match (points, positions) {
            (Some(_), _) => Placement::SketchPoints,
            (None, []) => Placement::Single,
            (None, _) => Placement::Several,
        }
    }

    /// The inputs of a Boss dialog placed this way, empty.
    fn inputs(self, app: &SolveApp) -> Vec<SelInput> {
        self.inputs_with(crate::place_gizmo::snaps_to_points(app, "plastic.boss"))
    }

    /// The same, the places on faces snapping to sketch points when `snaps`.
    fn inputs_with(self, snaps: bool) -> Vec<SelInput> {
        let faces = if snaps { PLANAR_FACES | POINTS } else { PLANAR_FACES };
        match self {
            Placement::Single => vec![SelInput::new("Position", faces, false)],
            Placement::Several => vec![SelInput::new("Position", faces, true).places()],
            Placement::SketchPoints => {
                vec![SelInput::new("Points", POINTS, true), SelInput::new("Face", PLANAR_FACES, false).tip("ui.boss_face_tip")]
            }
        }
    }
}

/// The Boss dialog's Placement row, above its selections.
pub(crate) fn placement_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    let Kind::Plastic(Pl::Boss { placement, .. }) = &d.kind else { return };
    let was = Placement::ALL.iter().position(|p| p == placement).unwrap_or_default();
    let mut now = was;
    render(host, [Field::choice("boss_place", "Placement", &mut now, &Placement::LABELS)]);
    if now != was
        && let Some(to) = Placement::ALL.get(now)
    {
        set_placement(d, *to, crate::place_gizmo::snaps_to_points(app, "plastic.boss"));
    }
}

/// Switch a Boss dialog to placement `to`: places on faces are kept between Single (the first
/// one) and Several, and either's come back after a look at Sketch Points, as its points do.
pub(crate) fn set_placement(d: &mut Dialog, to: Placement, snaps: bool) {
    let Kind::Plastic(Pl::Boss { placement, other_picks, .. }) = &mut d.kind else { return };
    if *placement == to {
        return;
    }
    let held = d.inputs.first_mut().map(|i| std::mem::take(&mut i.items)).unwrap_or_default();
    let mut items =
        if (*placement == Placement::SketchPoints) == (to == Placement::SketchPoints) { held } else { std::mem::replace(other_picks, held) };
    if to == Placement::Single {
        items.truncate(1);
    }
    *placement = to;
    d.inputs = to.inputs_with(snaps);
    if let Some(first) = d.inputs.first_mut() {
        first.items = items;
    }
    d.active = 0;
    d.listed = None;
    d.list_hover = None;
    d.error = None;
}

/// Does a click on a sketch point with no face under it switch a new Boss to Sketch Points, as it
/// does a new Hole? Only while it has no place yet.
pub(crate) fn takes_free_points(d: &Dialog) -> bool {
    d.active == 0
        && d.editing.is_none()
        && matches!(&d.kind, Kind::Plastic(Pl::Boss { placement: Placement::Single, .. }))
        && d.inputs.first().is_some_and(|i| i.items.is_empty())
}

/// The sketch the points of a Boss dialog are in and their ids; an error where there are none, or
/// where they are in several sketches.
fn sketch_points(inputs: &[SelInput]) -> Result<(u64, Vec<String>), String> {
    let mut found: Option<(u64, Vec<String>)> = None;
    for item in crate::selection::items(inputs, 0) {
        let Sel::SketchPoint { id } = item else { continue };
        let Some((sketch, point)) = id.split_once(':').and_then(|(sketch, point)| Some((sketch.parse::<u64>().ok()?, point))) else { continue };
        let (first, ids) = found.get_or_insert_with(|| (sketch, Vec::new()));
        if *first != sketch {
            return Err(solidcraft_ui_text::tr_label("ui.boss_one_sketch").to_string());
        }
        ids.push(point.to_string());
    }
    found.ok_or_else(|| "select sketch points first".to_string())
}

impl Pl {
    pub fn title(&self) -> &'static str {
        match self {
            Pl::Lip { groove: true, .. } => "GROOVE",
            Pl::SnapFit { .. } => "SNAP FIT",
            Pl::Rules { .. } => "MANAGE PLASTIC RULES",
            Pl::Assign { .. } => "ASSIGN PLASTIC RULE",
            _ => self.simple_metadata().map_or("", |(_, title)| title),
        }
    }

    pub fn previews(&self) -> bool {
        !matches!(self, Pl::Rules { .. } | Pl::Assign { .. })
    }

    pub fn primary(&mut self) -> Option<(&'static str, ValueKind, &mut String)> {
        Some(match self {
            Pl::Boss { height, .. } | Pl::Lip { height, .. } | Pl::Rest { height, .. } => ("Height", ValueKind::Length, height),
            Pl::SnapFit { length, .. } => ("Length", ValueKind::Length, length),
            _ => return None,
        })
    }
}

fn snap_fit(app: &SolveApp) -> Pl {
    Pl::SnapFit {
        hook: 0,
        length: crate::dialogs::length_default(&app.session, "10"),
        thickness: crate::dialogs::length_default(&app.session, "1.5"),
        width: crate::dialogs::length_default(&app.session, "5"),
        catch_depth: crate::dialogs::length_default(&app.session, "1"),
        catch_length: crate::dialogs::length_default(&app.session, "2"),
        base_height: String::new(),
        new_body: false,
    }
}

/// The dialog for a plastic command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let (pl, inputs) = match id {
        "plastic.snap_fit" => (snap_fit(app), vec![SelInput::new("Position", PLANAR_FACES, false)]),
        "plastic.manage_rules" => {
            let rules = app.session.doc.plastic_rules();
            let pick = app.session.doc.plastic.active.as_ref().and_then(|a| rules.iter().position(|r| &r.name == a)).unwrap_or(0);
            (Pl::Rules { pick, name: String::new(), values: Vec::new(), active: false, loaded: None }, vec![])
        }
        "plastic.assign_rule" => (Pl::Assign { rule: 1 }, vec![SelInput::new("Bodies", crate::selection::BODY_OR_FEATURE, true)]),
        _ => Pl::simple_start(id)?,
    };
    let mut inputs = inputs;
    // A tool with placement handles snaps its place to sketch points on the face as a Single
    // hole's does, so the marker can be dragged onto one; a bare sketch point is refused by OK as
    // before.
    if crate::place_gizmo::snaps_to_points(app, id)
        && let Some(position) = inputs.first_mut()
    {
        position.accept |= crate::selection::POINTS;
    }
    Some((crate::length_input::defaults(&app.session.doc, Kind::Plastic(pl)), inputs))
}

/// Directions across a face (with normal `n`) a snap fit's catch can point: two axes and their
/// opposites, named after the world axis they run along.
pub fn hook_dirs(n: Vec3) -> Vec<(String, Vec3)> {
    let u = [Vec3::X, Vec3::Y, Vec3::Z].into_iter().filter_map(|a| (a - n * a.dot(n)).normalized()).next().unwrap_or_else(|| n.any_perp());
    let v = n.cross(u);
    let name = |d: Vec3| -> String {
        let (axis, c) = [("X", d.x), ("Y", d.y), ("Z", d.z)].into_iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap_or(("X", 0.0));
        format!("{}{axis}", if c < 0.0 { "−" } else { "+" })
    };
    [u, -u, v, -v].into_iter().map(|d| (name(d), d)).collect()
}

fn face_normal(app: &SolveApp, inputs: &[SelInput]) -> Option<Vec3> {
    match inputs.first()?.items.first()? {
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(&app.session, body, *index).map(|(_, n)| n),
        _ => None,
    }
}

/// The dialog's own rows (after the selection inputs); true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Pl, inputs: &[SelInput]) -> bool {
    let mut enter = false;
    let unit = crate::length_input::unit(&app.session.doc);
    let inherited = |unit: &str, fallback: &str| format!("{unit}, {}", solidcraft_ui_text::tr_label(fallback));
    match k {
        Pl::Boss { diameter, height, hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset, .. } => {
            let hole_hint = inherited(unit, "no hole");
            let depth_hint = inherited(unit, "to the face");
            let draft_hint = inherited("deg", "from the rule");
            let fillet_hint = inherited(unit, "none");
            let has_ribs = app.session.doc.eval(ribs, ValueKind::Unitless).is_ok_and(|n| n >= 1.0);
            let mut advanced = vec![
                Field::expr("draft", "Draft Angle", draft, &draft_hint),
                Field::expr("fillet", "Root Fillet", fillet, &fillet_hint),
                Field::expr("ribs", "Ribs", ribs, ""),
            ];
            if has_ribs {
                advanced.extend([
                    Field::expr("rib_thickness", "Rib Thickness", rib_thickness, unit),
                    Field::expr("rib_length", "Rib Length", rib_length, unit),
                    Field::expr("rib_offset", "Rib Offset", rib_offset, unit),
                ]);
            }
            enter |= render(
                host,
                [
                    Field::expr("diameter", "Diameter", diameter, unit),
                    Field::expr("height", "Height", height, unit),
                    Field::section(
                        "boss_options",
                        "Options",
                        true,
                        vec![
                            Field::expr("hole_diameter", "Hole Diameter", hole_diameter, &hole_hint),
                            Field::expr("hole_depth", "Hole Depth", hole_depth, &depth_hint),
                        ],
                    ),
                    Field::section("boss_advanced", "Advanced", false, advanced),
                ],
            );
        }
        Pl::Lip { groove, width, height, gap, outside } => {
            let mut kind = usize::from(*groove);
            let mut side = usize::from(*outside);
            enter |= render(
                host,
                [
                    Field::choice("pl_lip", "Type", &mut kind, &["Lip", "Groove"]),
                    Field::choice("pl_side", "Rim Edge", &mut side, &["Inside", "Outside"]),
                    Field::expr("width", "Width", width, unit),
                    Field::expr("height", "Height", height, unit),
                ],
            );
            *groove = kind == 1;
            *outside = side == 1;
            if *groove {
                enter |= render(host, [Field::expr("gap", "Clearance", gap, &inherited(unit, "from the rule"))]);
            }
        }
        Pl::SnapFit { hook, length, thickness, width, catch_depth, catch_length, base_height, new_body } => {
            let dirs = face_normal(app, inputs).map(hook_dirs).unwrap_or_default();
            let names: Vec<_> = dirs.iter().map(|(name, _)| name.as_str()).collect();
            let mut fields = Vec::new();
            if !names.is_empty() {
                fields.push(Field::choice("pl_hook", "Catch Direction", hook, &names));
            }
            let mut op = usize::from(*new_body);
            let base_hint = inherited(unit, "at the face");
            fields.extend([
                Field::expr("length", "Length", length, unit),
                Field::expr("thickness", "Thickness", thickness, unit),
                Field::expr("width", "Width", width, unit),
                Field::expr("catch_depth", "Catch Depth", catch_depth, unit),
                Field::expr("catch_length", "Catch Length", catch_length, unit),
                Field::expr("base_height", "Base Height", base_height, &base_hint),
                Field::choice("pl_snap_body", "Body", &mut op, &["Join", "New Body"]),
            ]);
            enter |= render(host, fields);
            *new_body = op == 1;
        }
        Pl::Rest { round, diameter, width, length, height, draft, thickness } => {
            let mut shape = usize::from(!*round);
            enter |= render(host, [Field::choice("pl_rest", "Shape", &mut shape, &["Round", "Rectangular"])]);
            *round = shape == 0;
            let mut fields = if *round {
                vec![Field::expr("diameter", "Diameter", diameter, unit)]
            } else {
                vec![Field::expr("width", "Width", width, unit), Field::expr("length", "Length", length, unit)]
            };
            let draft_hint = inherited("deg", "from the rule");
            let wall_hint = inherited(unit, "solid");
            fields.extend([
                Field::expr("height", "Height", height, unit),
                Field::section(
                    "rest_advanced",
                    "Advanced",
                    false,
                    vec![Field::expr("draft", "Draft Angle", draft, &draft_hint), Field::expr("thickness", "Wall Thickness", thickness, &wall_hint)],
                ),
            ]);
            enter |= render(host, fields);
        }
        Pl::Rules { pick, name, values, active, loaded } => {
            let rules = app.session.doc.plastic_rules();
            crate::rule_editor::rule_editor! {
                host, "pl_rules", rules, pick, name, active, loaded;
                new_name: format!("Plastic Rule{}", app.session.doc.plastic.rules.len() + 1),
                load: {
                    let base = rules.get(*pick).or(rules.first()).cloned();
                    if let Some(b) = base {
                        *values = std::iter::once(b.material.clone())
                            .chain(b.fields().iter().map(|(_, e, kind)| {
                                if *kind == ValueKind::Length {
                                    rule_length_display(&app.session.doc, e)
                                } else {
                                    crate::dialogs::shown_expr(e, *kind)
                                }
                            }))
                            .collect();
                        *active = app.session.doc.plastic.active.as_deref() == Some(b.name.as_str()) && *pick < rules.len();
                    }
                },
                fields: {
                    let keys = rule_keys();
                    for (i, v) in values.iter_mut().enumerate() {
                        let label = if i == 0 { "Material".to_string() } else { keys.get(i - 1).map(|k| label_of(k)).unwrap_or_default() };
                        if i == 0 {
                            enter |= render(host, [Field::text("material", &label, v, "")]);
                        } else if let Some(key) = keys.get(i - 1) {
                            enter |= render(host, [Field::expr(key, &label, v, "")]);
                        }
                    }
                }
            }
        }
        Pl::Assign { rule } => {
            let mut names: Vec<String> = vec!["(no rule)".into()];
            names.extend(app.session.doc.plastic_rules().into_iter().map(|r| r.name));
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            enter |= render(host, [Field::choice("pl_assign", "Rule", rule, &refs)]);
        }
    }
    enter
}

/// A rule's literal length is in model units even if its authored text names another unit.
fn rule_length_display(doc: &solidcraft_engine::doc::Document, expr: &str) -> String {
    if solidcraft_engine::doc::expr::is_literal(expr)
        && let Ok(mm) = doc.eval(expr, ValueKind::Length)
        && mm.is_finite()
    {
        let shown = crate::length_input::model(doc, mm);
        if doc.eval(&shown, ValueKind::Length).is_ok_and(|value| value == mm) {
            return shown;
        }
        // A rounded display can change the saved rule if the user edits its text.
        // Prefer full precision, and retain the authored value if the conversion
        // cannot represent the original model-space length exactly.
        let unit = crate::length_input::unit(doc);
        let scale = solidcraft_engine::doc::expr::unit_info(unit).map(|(_, scale)| scale).unwrap_or(1.0);
        let exact = format!("{} {unit}", mm / scale);
        if doc.eval(&exact, ValueKind::Length).is_ok_and(|value| value == mm) {
            return exact;
        }
    }
    crate::length_input::stored(doc, expr)
}

/// The rule's value fields, in the order `PlasticRule::fields` gives them.
fn rule_keys() -> Vec<&'static str> {
    PlasticRule::library().first().map(|r| r.fields().iter().map(|(k, _, _)| *k).collect()).unwrap_or_default()
}

fn label_of(key: &str) -> String {
    key.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The commands the dialog's OK runs (`extra`: parameters kept from the feature being edited).
pub fn commands(app: &SolveApp, k: &Pl, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let face = inputs
        .first()
        .and_then(|i| i.items.first())
        .and_then(|x| if let Sel::Face { body, point, .. } = x { Some((body.clone(), *point)) } else { None });
    let placed = |what: &str| -> Result<Value, String> {
        let (body, at) = face.clone().ok_or_else(|| format!("select {what} first"))?;
        Ok(json!({"position": pt(at), "body": body}))
    };
    let (cmd, mut p): (&str, Value) = match k {
        Pl::Boss { placement, hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset, .. } => {
            let mut p = match placement {
                Placement::Single => placed("a point on a face")?,
                Placement::Several => {
                    let mut p = placed("points on a face")?;
                    let body = p["body"].clone();
                    let first = face_normal(app, inputs);
                    let mut more = Vec::new();
                    for item in crate::selection::items(inputs, 0).iter().skip(1) {
                        let Sel::Face { body: on, index, point } = item else { continue };
                        let turned = first
                            .zip(crate::dialogs::planar_face(&app.session, on, *index))
                            .is_some_and(|(first, (_, normal))| normal.dist(first) > 1e-6);
                        if body != on.as_str() || turned {
                            return Err(solidcraft_ui_text::tr_label("ui.boss_same_way").to_string());
                        }
                        more.push(pt(*point));
                    }
                    if !more.is_empty() {
                        p["positions"] = json!(more);
                    }
                    p
                }
                Placement::SketchPoints => {
                    let (sketch, ids) = sketch_points(inputs)?;
                    let mut p = match crate::selection::items(inputs, 1).first() {
                        Some(Sel::Face { body, point, .. }) => json!({"position": pt(*point), "body": body}),
                        _ => json!({}),
                    };
                    p["sketch"] = json!(sketch);
                    p["points"] = json!(ids);
                    p
                }
            };
            put(&mut p, &[("hole_diameter", hole_diameter), ("hole_depth", hole_depth), ("draft", draft), ("fillet", fillet)]);
            if app.session.doc.eval(ribs, ValueKind::Unitless).is_ok_and(|n| n >= 1.0) {
                put(&mut p, &[("ribs", ribs), ("rib_thickness", rib_thickness), ("rib_length", rib_length), ("rib_offset", rib_offset)]);
            }
            ("plastic.boss", p)
        }
        Pl::Lip { groove, gap, .. } => {
            let (body, at) = face.clone().ok_or("select the rim face first")?;
            let mut p = json!({"face": pt(at), "body": body});
            if *groove {
                put(&mut p, &[("gap", gap)]);
            }
            ("plastic.lip", p)
        }
        Pl::SnapFit { hook, length, thickness, width, catch_depth, catch_length, base_height, new_body } => {
            let mut p = placed("a point on a face")?;
            let n = extra
                .get("direction")
                .and_then(|v| Some(Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?)))
                .or(face_normal(app, inputs));
            match n.map(hook_dirs).and_then(|d| d.get(*hook).map(|x| x.1)) {
                Some(dir) => p["hook"] = pt(dir),
                // Edit Feature on a catch pointing none of the four ways listed: it keeps its own.
                None if extra.contains_key("hook") => {}
                None => return Err("pick a planar face".into()),
            }
            for (key, v) in
                [("length", length), ("thickness", thickness), ("width", width), ("catch_depth", catch_depth), ("catch_length", catch_length)]
            {
                p[key] = json!(v);
            }
            put(&mut p, &[("base_height", base_height)]);
            if *new_body {
                p["new_body"] = json!(true);
            }
            ("plastic.snap_fit", p)
        }
        Pl::Rest { round, length, draft, thickness, .. } => {
            let mut p = placed("a point on a face")?;
            if !*round {
                p["length"] = json!(length);
            }
            put(&mut p, &[("draft", draft), ("thickness", thickness)]);
            ("plastic.rest", p)
        }
        Pl::Rules { pick, name, values, active, .. } => {
            let rules = app.session.doc.plastic_rules();
            // Preserve exact authored expressions for fields that the user did not change.
            // This also keeps built-in presets from turning into overrides just by opening OK.
            let mut authored = values.clone();
            if let Some(base) = rules.get(*pick).or(rules.first()) {
                for (index, (_, original, kind)) in base.fields().iter().enumerate() {
                    if *kind == ValueKind::Length
                        && let Some(value) = authored.get_mut(index + 1)
                        && *value == rule_length_display(&app.session.doc, original)
                    {
                        // Legacy bare lengths are stored in millimetres. Keep
                        // the explicit unit at the command boundary in an inch document.
                        *value = crate::length_input::stored(&app.session.doc, original);
                    }
                }
            }
            let fields = std::iter::once("material").chain(rule_keys()).zip(&authored);
            let p = crate::rule_editor::params(rules.get(*pick).map(|r| r.name.as_str()), name, *active, fields)?;
            ("plastic.manage_rules", p)
        }
        Pl::Assign { rule } => {
            let bodies = crate::dialogs::resolve_sel_body_names(&app.session.doc, &app.session.model.state(), crate::selection::items(inputs, 0));
            if bodies.is_empty() {
                return Err("select bodies first".into());
            }
            let name = rule.checked_sub(1).and_then(|i| app.session.doc.plastic_rules().get(i).map(|r| r.name.clone())).unwrap_or_default();
            ("plastic.assign_rule", json!({"bodies": bodies, "rule": name}))
        }
    };
    k.fill_simple_params(&mut p);
    // Bosses at sketch points with no face chosen: the command finds the face, its body and the
    // way out of it, so none of the edited boss's are kept.
    let finds_face = p.get("sketch").is_some() && p.get("position").is_none();
    if let Value::Object(m) = &mut p {
        for (key, v) in extra.iter().filter(|(key, _)| !(finds_face && matches!(key.as_str(), "direction" | "body"))) {
            m.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![(cmd.to_string(), p)])
}

/// A boss's rib size as Edit Feature shows it. A size its ribs were given none of (a count of ribs
/// and no size, as a command or a script may leave it) stays empty, so OK keeps the size the boss
/// takes itself; the dialog's `default` is only for a boss that had no ribs yet (none, or a count
/// below one, which makes none).
fn rib_size(size: &Option<solidcraft_engine::doc::Expr>, ribs: &Option<solidcraft_engine::doc::Expr>, default: &str) -> String {
    let has_ribs = ribs.as_deref().is_some_and(|r| r.trim().parse::<f64>().map_or(true, |n| n >= 1.0));
    match size {
        Some(v) => shown_expr(v, ValueKind::Length),
        None if has_ribs => String::new(),
        None => default.into(),
    }
}

fn s(o: &Option<solidcraft_engine::doc::Expr>) -> String {
    o.as_deref().map(str::to_string).unwrap_or_default()
}

/// The dialog editing a plastic feature, filled from it.
pub fn for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let ss = &app.session;
    let mut extra = Map::new();
    let (pl, id, at): (Pl, &str, Vec3) = match kind {
        FeatureKind::Boss { position, direction, body, .. } => {
            extra.insert("direction".into(), pt(direction.0));
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            (Pl::simple_restore(kind)?, "plastic.boss", position.0)
        }
        FeatureKind::Lip { face, body, .. } => {
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            (Pl::simple_restore(kind)?, "plastic.lip", face.0)
        }
        FeatureKind::SnapFit { position, direction, hook, length, thickness, width, catch_depth, catch_length, base_height, new_body, body } => {
            extra.insert("direction".into(), pt(direction.0));
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            let dirs = hook_dirs(direction.0);
            let h = dirs.iter().position(|(_, d)| d.dist(hook.0) < 1e-6);
            if h.is_none() {
                extra.insert("hook".into(), pt(hook.0));
            }
            let f = Pl::SnapFit {
                // None of the four listed (past their end): OK keeps the feature's own catch.
                hook: h.unwrap_or(dirs.len()),
                length: shown_expr(length, ValueKind::Length),
                thickness: shown_expr(thickness, ValueKind::Length),
                width: shown_expr(width, ValueKind::Length),
                catch_depth: shown_expr(catch_depth, ValueKind::Length),
                catch_length: shown_expr(catch_length, ValueKind::Length),
                base_height: base_height.as_deref().map(|v| shown_expr(v, ValueKind::Length)).unwrap_or_default(),
                new_body: *new_body,
            };
            (f, "plastic.snap_fit", position.0)
        }
        FeatureKind::Rest { position, direction, along, body, .. } => {
            extra.insert("direction".into(), pt(direction.0));
            if let Some(a) = along {
                extra.insert("along".into(), pt(a.0));
            }
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            let r = Pl::simple_restore(kind)?;
            (r, "plastic.rest", position.0)
        }
        _ => return None,
    };
    let (_, mut inputs) = start(app, id)?;
    if let (Pl::Boss { placement, .. }, FeatureKind::Boss { positions, points, .. }) = (&pl, kind)
        && *placement != Placement::Single
    {
        inputs = placement.inputs(app);
        let body = extra.get("body").and_then(Value::as_str);
        let face =
            |at: Vec3| saved_face_sel(ss, body, at).unwrap_or_else(|| Sel::Face { body: body.unwrap_or_default().to_string(), index: 0, point: at });
        let picks: [Vec<Sel>; 2] = match points {
            Some(sp) => {
                // Points gone from the sketch are left out, so OK drops them.
                let st = crate::open_meshing::session_world(ss);
                let kept = |id: &&String| st.sketch(sp.sketch.0).is_none_or(|sketch| sketch.sketch.point_by_ref(id).is_some());
                [sp.ids.iter().filter(kept).map(|id| Sel::SketchPoint { id: format!("{}:{id}", sp.sketch) }).collect(), vec![face(at)]]
            }
            None => [std::iter::once(at).chain(positions.iter().map(|p| p.0)).map(face).collect(), Vec::new()],
        };
        for (input, items) in inputs.iter_mut().zip(picks) {
            input.items = items;
        }
        return Some((Kind::Plastic(pl), inputs, extra));
    }
    if let Some(i) = inputs.first_mut() {
        // On the feature's own body: OK saves the body of this pick.
        i.items = saved_face_sel(ss, extra.get("body").and_then(Value::as_str), at).into_iter().collect();
    }
    // A pick that no longer finds its face keeps the stored point.
    if let Some(i) = inputs.first_mut().filter(|i| i.items.is_empty()) {
        i.items = vec![Sel::Face { body: extra.get("body").and_then(Value::as_str).unwrap_or_default().to_string(), index: 0, point: at }];
    }
    Some((Kind::Plastic(pl), inputs, extra))
}

#[cfg(test)]
#[path = "dialogs_plastic_tests.rs"]
mod tests;

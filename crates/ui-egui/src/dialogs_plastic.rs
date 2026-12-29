//! Plastic dialogs: Boss, Lip / Groove, Snap Fit and Rest (placed by a pick on a face), Core and
//! Cavity (a part and a parting plane), Manage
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
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::{Kind, saved_face_sel, shown_expr};
use crate::selection::{BODIES, FACES, PLANAR_FACES, PLANES, SelInput, point_value as pt};

crate::dialog_descriptor::dialog_descriptors! {
    #[derive(Clone, Debug)]
    pub enum Pl {
        Boss("plastic.boss", "BOSS", [("Position", PLANAR_FACES, false)],
            FeatureKind::Boss { diameter, height, hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset, .. }) {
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
        CoreCavity("plastic.core_cavity", "CORE AND CAVITY", [
            (SelInput::new("Body", BODIES, false).tip("ui.core_cavity.body_tip")),
            (SelInput::new("Parting plane", PLANES | PLANAR_FACES, false).tip("ui.core_cavity.plane_tip")),
        ], FeatureKind::CoreCavity { margin, shrinkage, flip, .. }) {
            margin: String = "10 mm".into() => shown_expr(margin, ValueKind::Length),
            shrinkage: String = String::new() => s(shrinkage),
            flip: bool = false => *flip,
        } => json!({});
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

/// An edited mold's stock when it is not one margin all round, as `dialogs::for_feature` keeps it:
/// `corners` or `margins`, with the Margin field's text it goes with.
pub(crate) const KEPT_STOCK: &str = "kept_stock";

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
            Pl::CoreCavity { margin, .. } => ("Margin", ValueKind::Length, margin),
            _ => return None,
        })
    }
}

/// Core and Cavity's rows under its picks; `hints` are the Margin's and the Shrinkage's.
fn core_cavity_fields<'a>(margin: &'a mut String, shrinkage: &'a mut String, flip: &'a mut bool, hints: [&'a str; 2]) -> [Field<'a>; 3] {
    let [unit, none] = hints;
    [
        Field::expr("margin", "Margin", margin, unit),
        Field::expr("shrinkage", "Shrinkage", shrinkage, none),
        Field::toggle("flip", "ui.core_cavity.flip", flip),
    ]
}

/// Core and Cavity's definition for `tools::REGISTRATIONS`: every input of the command, and the
/// row or the reason it has.
pub(crate) fn core_cavity_registration() -> Result<Registration, String> {
    let boundary = NodeId::new("core_cavity").map_err(|e| e.to_string())?;
    let at = |field: &str| boundary.child(field).map_err(|e| e.to_string());
    let (mut margin, mut shrinkage, mut flip) = (String::new(), String::new(), false);
    let pick = |label| GeometryPick {
        label,
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    // The picks have the ids the dialog frame gives its boxes, in the order of `Pl`'s inputs.
    let (body, plane) = (pick("Body"), pick("Parting plane"));
    let (mut body_out, mut plane_out) = (PickOutcome::default(), PickOutcome::default());
    let mut fields = vec![
        Field::accessory("pick_0", Accessory::GeometryPick(&body, &mut body_out)),
        Field::accessory("pick_1", Accessory::GeometryPick(&plane, &mut plane_out)),
    ];
    fields.extend(core_cavity_fields(&mut margin, &mut shrinkage, &mut flip, ["", ""]));

    let mut inputs = vec![
        Input { parameter: Some("body"), route: Route::Pick(at("pick_0")?) },
        Input { parameter: None, route: Route::PickGroup { field: at("pick_1")?, role: at("parting_plane")?, parameters: PLANE_INPUTS } },
        Input {
            parameter: Some("margin"),
            route: Route::PanelOnly {
                field: at("margin")?,
                reason: "one margin moves all six sides of the stock, so no side's handle stands for it",
                reviewer: "the maintainer who reviews #34016",
            },
        },
        Input { parameter: Some("shrinkage"), route: Route::NonSpatial { field: at("shrinkage")?, reason: "a percentage" } },
        Input { parameter: Some("flip"), route: Route::Panel(at("flip")?) },
    ];
    let system = |names: &'static [&'static str], reason: &'static str| {
        names.iter().map(move |&name| Input { parameter: Some(name), route: Route::System { reason } })
    };
    inputs.extend(system(&["pull.x", "pull.y", "pull.z", "pull[]"], "the dialog pulls square to the plane; an edited feature keeps the pull it has"));
    inputs.extend(system(
        &["margins[]", "corners[].x", "corners[].y", "corners[].z", "corners[][]"],
        "the dialog has one margin; an edited feature keeps the stock it has until that is changed",
    ));
    inputs.extend(system(
        &["name", "body_name", "body_names", "body_names[]", "participants", "participants[]"],
        "every feature command takes it; the Browser names features and bodies",
    ));
    let mode = Mode::bind(at("stock")?, &boundary, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command: "plastic.core_cavity", boundary, modes: vec![mode], inventory: None })
}

/// The inputs a picked plane fills: a named plane, or a frame.
const PLANE_INPUTS: &[&str] = &[
    "plane",
    "plane.origin.x",
    "plane.origin.y",
    "plane.origin.z",
    "plane.origin[]",
    "plane.normal.x",
    "plane.normal.y",
    "plane.normal.z",
    "plane.normal[]",
    "plane.x_dir.x",
    "plane.x_dir.y",
    "plane.x_dir.z",
    "plane.x_dir[]",
    "plane.y_dir.x",
    "plane.y_dir.y",
    "plane.y_dir.z",
    "plane.y_dir[]",
];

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
    // The mold is made of the only body when none is named: show it.
    if id == "plastic.core_cavity"
        && let [only] = app.session.model.state().bodies.as_slice()
        && let Some(part) = inputs.first_mut()
    {
        part.items = vec![Sel::Body { name: only.name.clone() }];
    }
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
        Pl::Boss { diameter, height, hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset } => {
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
        Pl::CoreCavity { margin, shrinkage, flip } => {
            let none = inherited("%", "none");
            enter |= render(host, core_cavity_fields(margin, shrinkage, flip, [unit, &none]));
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
        Pl::Boss { hole_diameter, hole_depth, draft, fillet, ribs, rib_thickness, rib_length, rib_offset, .. } => {
            let mut p = placed("a point on a face")?;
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
        Pl::CoreCavity { margin, shrinkage, flip } => {
            // `plane` is in `extra`: picked, or kept from the feature being edited.
            let body = crate::selection::items(inputs, 0).first().and_then(|x| if let Sel::Body { name } = x { Some(name.clone()) } else { None });
            let mut p = json!({"body": body.ok_or("select the part first")?});
            // A stock given by its corners, or by a margin for each side, goes until the Margin
            // field is changed.
            let kept = extra.get(KEPT_STOCK).filter(|kept| kept.get("margin").and_then(Value::as_str) == Some(margin.as_str()));
            match kept.and_then(|kept| ["corners", "margins"].into_iter().find_map(|key| Some((key, kept.get(key)?.clone())))) {
                Some((key, value)) => p[key] = value,
                None => p["margin"] = json!(margin),
            }
            put(&mut p, &[("shrinkage", shrinkage)]);
            if *flip {
                p["flip"] = json!(true);
            }
            ("plastic.core_cavity", p)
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
    if let Value::Object(m) = &mut p {
        for (key, v) in extra.iter().filter(|(key, _)| *key != KEPT_STOCK) {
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

//! Tab and Slot (`solid.tab_slot`): tabs on the edge of one plate through slots in the plate it
//! meets at a right angle. Two plate picks and one field per row; an empty field is auto (the
//! command's default). The command checks the values.
use crate::dialogs::tool_body::{ToolBody, render};
use crate::{
    SolveApp,
    dialogs::Kind,
    selection::{SelInput, SelectionExt as _},
    tool_form::{Content, Field, Report},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{Sel, doc::FeatureKind};

const CMD: &str = "solid.tab_slot";

#[derive(Clone, Debug, Default)]
pub struct TabSlot {
    /// 0: by count, 1: by spacing.
    pub layout: usize,
    pub count: String,
    pub spacing: String,
    pub tab_width: String,
    pub end_distance: String,
    pub clearance: String,
    /// Thickness Clearance: the room across the tab plate's thickness; empty follows the clearance.
    pub thickness_clearance: String,
    pub protrusion: String,
    /// Width Jitter: tabs vary by up to this much either way; empty is off.
    pub width_jitter: String,
    /// Seed of the width variation; empty is the default (1000).
    pub seed: String,
    /// Tip Chamfer: the free end's two outer corners; empty is off.
    pub tip_chamfer: String,
    /// Router reliefs at the joint's inside corners, an index into [`RELIEFS`]: 0 none (a laser
    /// joint), 1 dogbone, 2 T-bone.
    pub relief: usize,
    /// The router bit's diameter; only sent with a relief.
    pub bit_diameter: String,
    /// T-bone reliefs: 0 the longer wall, 1 the shorter (Dogbone's side); only sent with T-bone.
    pub relief_side: usize,
    /// Also relieve each tab's two roots on the tab plate; only sent with a relief.
    pub relief_tab_roots: bool,
}

/// The relief ids the command takes, in the dialog's order (index 0 is none, sent as no key).
const RELIEFS: [&str; 3] = ["none", "dogbone", "tbone"];
/// A new relief's bit, as Dogbone's dialog starts (an eighth of an inch).
const DEFAULT_BIT: &str = "3.175 mm";

/// A new dialog's values: every field auto but the clearance, 0.1 mm in the design's unit.
fn new_tab_slot(doc: &solidcraft_engine::doc::Document) -> TabSlot {
    TabSlot { clearance: crate::length_input::shown(doc, 0.1), relief_tab_roots: true, ..TabSlot::default() }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == CMD).then(|| {
        (
            Kind::TabSlot(new_tab_slot(&app.session.doc)),
            vec![
                SelInput::new("ui.tab_slot.tab_plates", crate::selection::BODY_OR_FEATURE, true).tip("ui.tab_slot.tab_plates_tip"),
                SelInput::new("ui.tab_slot.slot_plates", crate::selection::BODY_OR_FEATURE, true).tip("ui.tab_slot.slot_plates_tip"),
            ],
        )
    })
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, t: &mut TabSlot, _inputs: &mut [SelInput]) -> bool {
    let by_count = t.layout == 0;
    let mut clicked = false;
    let mut fields = vec![Field::choice("tab_slot_layout", "ui.tab_slot.layout", &mut t.layout, &["ui.tab_slot.by_count", "ui.tab_slot.by_spacing"])];
    if by_count {
        fields.push(Field::expr("count", "ui.tab_slot.count", &mut t.count, "").with_help(tr!("ui.tab_slot.count_tip")));
    } else {
        fields.push(Field::expr("spacing", "ui.tab_slot.spacing", &mut t.spacing, "").with_help(tr!("ui.tab_slot.spacing_tip")));
    }
    fields.extend([
        Field::expr("tab_width", "ui.tab_slot.tab_width", &mut t.tab_width, "").with_help(tr!("ui.tab_slot.tab_width_tip")),
        Field::expr("end_distance", "ui.tab_slot.end_distance", &mut t.end_distance, "").with_help(tr!("ui.tab_slot.end_distance_tip")),
        Field::expr("clearance", "ui.tab_slot.clearance", &mut t.clearance, "").with_help(tr!("ui.tab_slot.clearance_tip")),
        Field::expr("thickness_clearance", "ui.tab_slot.thickness_clearance", &mut t.thickness_clearance, "")
            .with_help(tr!("ui.tab_slot.thickness_clearance_tip")),
        Field::expr("protrusion", "ui.tab_slot.protrusion", &mut t.protrusion, "").with_help(tr!("ui.tab_slot.protrusion_tip")),
        Field::expr("tip_chamfer", "ui.tab_slot.tip_chamfer", &mut t.tip_chamfer, "").with_help(tr!("ui.tab_slot.tip_chamfer_tip")),
        Field::expr("width_jitter", "ui.tab_slot.width_jitter", &mut t.width_jitter, "").with_help(tr!("ui.tab_slot.width_jitter_tip")),
        Field::expr("seed", "ui.tab_slot.seed", &mut t.seed, "").with_help(tr!("ui.tab_slot.seed_tip")),
        Field::action("tab_slot_new_seed", "ui.tab_slot.new_seed", true, &mut clicked).with_help(tr!("ui.tab_slot.new_seed_tip")),
    ]);
    let mut enter = render(host, fields);
    if clicked {
        t.seed = fresh_seed(&t.seed).to_string();
    }
    enter |= relief_rows(app, host, t);
    if let Some(reply) = &app.preview.report {
        let locale = solidcraft_ui_text::locale();
        let lines: Vec<_> = summary_args(reply)
            .into_iter()
            .chain(relief_summary(t))
            .map(|(id, args)| Report::line(id, locale.format(id, &args.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>())))
            .collect();
        render(host, [Field::content("summary", Content::Report(&lines))]);
    }
    enter
}

/// The router relief rows: the style; with a relief, the bit's diameter, the T-bone side (T-bone
/// only) and the tab roots. A relief picked with no bit typed starts from Dogbone's bit.
fn relief_rows(app: &SolveApp, host: &mut impl ToolBody, t: &mut TabSlot) -> bool {
    let before = t.relief;
    render(
        host,
        [Field::choice(
            "tab_slot_relief",
            "ui.tab_slot.relief",
            &mut t.relief,
            &["ui.tab_slot.relief_none", "ui.tab_slot.relief_dogbone", "ui.dogbone.t_bone"],
        )
        .with_help(tr!(app, "ui.tab_slot.relief_tip"))],
    );
    if t.relief == 0 {
        return false;
    }
    if before != t.relief && t.bit_diameter.trim().is_empty() {
        t.bit_diameter = DEFAULT_BIT.into();
    }
    let mut fields =
        vec![Field::expr("tab_slot_bit", "ui.tab_slot.bit_diameter", &mut t.bit_diameter, "").with_help(tr!(app, "ui.tab_slot.bit_diameter_tip"))];
    if t.relief == 2 {
        fields.push(
            Field::choice("tab_slot_relief_side", "ui.tab_slot.relief_side", &mut t.relief_side, &["ui.dogbone.longer", "ui.dogbone.shorter"])
                .with_help(tr!(app, "ui.tab_slot.relief_side_tip")),
        );
    }
    fields.push(
        Field::toggle("tab_slot_relief_tab_roots", "ui.tab_slot.relief_tab_roots", &mut t.relief_tab_roots)
            .with_help(tr!(app, "ui.tab_slot.relief_tab_roots_tip")),
    );
    render(host, fields)
}

/// The router relief keys as the command takes them: none at all without a relief (so the
/// command's refusals of a lone diameter, side or roots flag never come from the dialog); with
/// one, its id, the bit when typed, the side for T-bone only, and the roots flag.
fn relief_args(t: &TabSlot, args: &mut Map<String, Value>) {
    let Some(&relief) = RELIEFS.get(t.relief).filter(|r| **r != "none") else { return };
    args.insert("relief".into(), json!(relief));
    if !t.bit_diameter.trim().is_empty() {
        args.insert("bit_diameter".into(), json!(t.bit_diameter.trim()));
    }
    if relief == "tbone" {
        args.insert("relief_side".into(), json!(if t.relief_side == 1 { "shorter" } else { "longer" }));
    }
    args.insert("relief_tab_roots".into(), json!(t.relief_tab_roots));
}

/// A new seed for the width variation: a whole number from the clock, mixed with the old one so
/// two clicks in one tick still differ, and never the old value. The clock is `web_time`:
/// `std::time::SystemTime::now` panics on wasm.
fn fresh_seed(old: &str) -> u64 {
    let nanos = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos ^ old.trim().bytes().fold(0x9E37_79B9_7F4A_7C15u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    let n = (x ^ (x >> 31)) % 1_000_000;
    if n.to_string() == old.trim() { (n + 1) % 1_000_000 } else { n }
}

/// The summary under the fields (design v2 12.4), from a preview's reply, as (message id,
/// arguments): the plate joints and tabs made, then the skipped pairs with the reason for each.
fn summary_args(reply: &Value) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    let joints = reply["plate_joints"].as_array().map_or(0, Vec::len);
    let tabs = reply["tabs"].as_u64().unwrap_or(0);
    let count = |n: u64, one: &str, many: &str| solidcraft_ui_text::format(if n == 1 { one } else { many }, &[("count", &n.to_string())]);
    let joints = count(joints as u64, "ui.tab_slot.plate_joints_one", "ui.tab_slot.plate_joints");
    let tabs = count(tabs, "ui.tab_slot.tabs_one", "ui.tab_slot.tabs");
    let mut lines = vec![("ui.tab_slot.summary", vec![("plate_joints", joints), ("tabs", tabs)])];
    let skipped: Vec<String> = reply["skipped"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let text = |k: &str| s[k].as_str().unwrap_or("").to_string();
            format!("{} → {} {}", text("tab_plate"), text("slot_plate"), text("detail")).trim_end().to_string()
        })
        .collect();
    if !skipped.is_empty() {
        lines.push(("ui.tab_slot.summary_skipped", vec![("count", skipped.len().to_string()), ("list", skipped.join(", "))]));
    }
    lines
}

/// The summary's relief line, as (message id, arguments): the relief's style and the bit, when
/// the dialog cuts one; none for a laser joint.
fn relief_summary(t: &TabSlot) -> Option<(&'static str, Vec<(&'static str, String)>)> {
    let style = ["ui.tab_slot.relief_dogbone", "ui.dogbone.t_bone"].get(t.relief.checked_sub(1)?)?;
    let args = vec![("relief", solidcraft_ui_text::tr_by_id(style).to_string()), ("diameter", t.bit_diameter.trim().to_string())];
    Some(("ui.tab_slot.summary_relief", args))
}

pub fn commands(app: &SolveApp, t: &TabSlot, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let tab_items = crate::selection::items(inputs, 0);
    let slot_items = crate::selection::items(inputs, 1);
    let tabs = tab_items.body_names();
    let slots = slot_items.body_names();
    let tab_features = crate::dialogs::sel_feature_ids(tab_items);
    let slot_features = crate::dialogs::sel_feature_ids(slot_items);
    if (tabs.is_empty() && tab_features.is_empty()) || (slots.is_empty() && slot_features.is_empty()) {
        return Err(tr!(app, "error.tab_slot_plates").into());
    }
    // Edit Feature keeps each stored pick (its key and near point) in `extra`: a plate still
    // picked is sent back as it was, so its tools keep their names; a new one is a plain name.
    // The selection holds world names, the picks source names: a plate inside a placed
    // instance is matched through its world body's source name.
    let world = crate::open_meshing::session_world(&app.session);
    let source = |name: &str| world.bodies.iter().find(|b| b.name == name).and_then(|b| b.source_name.clone());
    let picks = |list: &str, names: Vec<String>| -> Value {
        let stored = extra.get(list).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        stored_picks(
            stored,
            names.into_iter().map(|name| {
                let src = source(&name);
                (name, src)
            }),
        )
    };
    let mut args = Map::new();
    args.insert("tab_plates".into(), picks("tab_plates", tabs));
    if !tab_features.is_empty() {
        args.insert("tab_plate_features".into(), json!(tab_features));
    }
    args.insert("slot_plates".into(), picks("slot_plates", slots));
    if !slot_features.is_empty() {
        args.insert("slot_plate_features".into(), json!(slot_features));
    }
    let (count, spacing) = if t.layout == 0 { (t.count.as_str(), "") } else { ("", t.spacing.as_str()) };
    for (k, v) in [
        ("count", count),
        ("spacing", spacing),
        ("tab_width", t.tab_width.as_str()),
        ("end_distance", t.end_distance.as_str()),
        ("clearance", t.clearance.as_str()),
        ("thickness_clearance", t.thickness_clearance.as_str()),
        ("protrusion", t.protrusion.as_str()),
        ("tip_chamfer", t.tip_chamfer.as_str()),
        ("width_jitter", t.width_jitter.as_str()),
        ("seed", t.seed.as_str()),
    ] {
        if !v.trim().is_empty() {
            args.insert(k.into(), json!(v.trim()));
        }
    }
    relief_args(t, &mut args);
    for (k, v) in extra {
        args.entry(k.clone()).or_insert_with(|| v.clone());
    }
    Ok(vec![(CMD.into(), Value::Object(args))])
}

/// The plates as sent: each picked plate (its world name, and its source name when it sits in
/// a placed instance) takes the stored pick of the same body, by world name first and then by
/// source name, each stored pick used once; a plate with none is a plain name.
fn stored_picks(stored: &[Value], plates: impl IntoIterator<Item = (String, Option<String>)>) -> Value {
    let mut used = vec![false; stored.len()];
    let mut take = |body: &str| {
        let i = stored.iter().enumerate().position(|(i, p)| !used[i] && p["body"].as_str() == Some(body))?;
        used[i] = true;
        Some(stored[i].clone())
    };
    plates.into_iter().map(|(name, source)| take(&name).or_else(|| source.as_deref().and_then(&mut take)).unwrap_or_else(|| json!(name))).collect()
}

/// The world names to select for stored picks of source bodies: a body of that very name, else
/// the first world body (each used once) whose source it is, else the stored name. The inverse
/// of the matching in [`stored_picks`], so each prefilled plate keeps its stored pick.
fn world_names(stored: &[&str], bodies: &[(String, Option<String>)]) -> Vec<String> {
    let mut used = vec![false; bodies.len()];
    stored
        .iter()
        .map(|&body| {
            let i = bodies
                .iter()
                .enumerate()
                .position(|(i, (name, _))| !used[i] && name == body)
                .or_else(|| bodies.iter().enumerate().position(|(i, (_, src))| !used[i] && src.as_deref() == Some(body)));
            i.map_or_else(
                || body.to_string(),
                |i| {
                    used[i] = true;
                    bodies[i].0.clone()
                },
            )
        })
        .collect()
}

/// Edit Feature: the dialog of a stored Tab and Slot, its plates picked and its rows as typed.
/// The stored picks and `next_plate_key` ride in `extra`, so OK sends the keys back.
pub fn for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::TabSlot {
        tab_plates,
        tab_plate_features,
        slot_plates,
        slot_plate_features,
        next_plate_key,
        count,
        spacing,
        tab_width,
        end_distance,
        clearance,
        thickness_clearance,
        protrusion,
        seed,
        width_jitter,
        tip_chamfer,
        relief,
        bit_diameter,
        relief_side,
        relief_tab_roots,
        ..
    } = kind
    else {
        return None;
    };
    let (_, mut inputs) = start(app, CMD)?;
    let text = |e: &Option<solidcraft_engine::doc::Expr>| e.as_ref().map_or_else(String::new, |e| e.as_str().to_string());
    let t = TabSlot {
        layout: usize::from(count.is_none() && spacing.is_some()),
        count: text(count),
        spacing: text(spacing),
        tab_width: text(tab_width),
        end_distance: text(end_distance),
        clearance: clearance.as_str().to_string(),
        thickness_clearance: text(thickness_clearance),
        protrusion: text(protrusion),
        width_jitter: text(width_jitter),
        tip_chamfer: text(tip_chamfer),
        seed: text(seed),
        relief: relief.map_or(0, |r| RELIEFS.iter().position(|id| *id == r.id()).unwrap_or(0)),
        bit_diameter: text(bit_diameter),
        relief_side: usize::from(*relief_side == Some(solidcraft_engine::doc::dogbone::DogboneSide::Shorter)),
        relief_tab_roots: relief_tab_roots.unwrap_or(true),
    };
    // The picks hold source names, the selection world names: prefill each plate with the
    // world body it shows as (the first placed instance of it when it sits in one).
    let world = crate::open_meshing::session_world(&app.session);
    let bodies: Vec<(String, Option<String>)> = world.bodies.iter().map(|b| (b.name.clone(), b.source_name.clone())).collect();
    let mut extra = Map::new();
    for (i, (list, picks, feats)) in
        [("tab_plates", tab_plates, tab_plate_features), ("slot_plates", slot_plates, slot_plate_features)].into_iter().enumerate()
    {
        if let Some(input) = inputs.get_mut(i) {
            let stored: Vec<&str> = picks.iter().map(|p| p.body.0.as_str()).collect();
            input.items = world_names(&stored, &bodies)
                .into_iter()
                .map(|name| Sel::Body { name })
                .chain(feats.iter().map(|id| Sel::Feature { id: id.0 }))
                .collect();
        }
        extra.insert(list.into(), serde_json::to_value(picks).unwrap_or_default());
    }
    extra.insert("next_plate_key".into(), json!(next_plate_key));
    Some((Kind::TabSlot(t), inputs, extra))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use solidcraft_engine::Session;

    /// The plate picks and the filled rows become the command's arguments; empty rows are left
    /// out (auto), and only the layout's own row is sent.
    #[test]
    fn tab_slot_dialog_builds_the_command_args() {
        let app = SolveApp::new(Session::default(), Services::default());
        let (Kind::TabSlot(mut t), mut inputs) = start(&app, CMD).unwrap() else { panic!("not a tab and slot") };
        assert_eq!(t.clearance, "0.1 mm");
        assert!(commands(&app, &t, &inputs, &Map::new()).is_err(), "no plates picked");
        inputs[0].items = vec![Sel::Body { name: "Back".into() }];
        inputs[1].items = vec![Sel::Body { name: "Bottom".into() }, Sel::Body { name: "Side".into() }];
        (t.count, t.spacing, t.tab_width) = ("2".into(), "30 mm".into(), "12 mm".into());
        let cmds = commands(&app, &t, &inputs, &Map::new()).unwrap();
        assert_eq!(cmds[0].0, CMD);
        assert_eq!(
            cmds[0].1,
            json!({"tab_plates": ["Back"], "slot_plates": ["Bottom", "Side"], "count": "2", "tab_width": "12 mm", "clearance": "0.1 mm"})
        );
        (t.width_jitter, t.seed) = ("1.5 mm".into(), "42".into());
        let args = &commands(&app, &t, &inputs, &Map::new()).unwrap()[0].1;
        assert_eq!((args["width_jitter"].as_str(), args["seed"].as_str()), (Some("1.5 mm"), Some("42")), "{args}");
        t.tip_chamfer = "1 mm".into();
        let args = &commands(&app, &t, &inputs, &Map::new()).unwrap()[0].1;
        assert_eq!(args["tip_chamfer"].as_str(), Some("1 mm"), "{args}");
        assert!(args.get("thickness_clearance").is_none(), "{args}");
        t.thickness_clearance = "0.3 mm".into();
        let args = &commands(&app, &t, &inputs, &Map::new()).unwrap()[0].1;
        assert_eq!(args["thickness_clearance"].as_str(), Some("0.3 mm"), "{args}");
        t.layout = 1;
        let args = &commands(&app, &t, &inputs, &Map::new()).unwrap()[0].1;
        assert_eq!((args.get("count"), args["spacing"].as_str()), (None, Some("30 mm")), "{args}");
    }

    /// The relief keys follow the relief: none of the four without one (a typed bit, side or
    /// roots flag stays in the dialog); a dogbone sends its bit and roots but no side; a T-bone
    /// also its side.
    #[test]
    fn tab_slot_dialog_sends_only_the_relief_keys_that_apply() {
        let app = SolveApp::new(Session::default(), Services::default());
        let (Kind::TabSlot(mut t), mut inputs) = start(&app, CMD).unwrap() else { panic!("not a tab and slot") };
        assert_eq!((t.relief, t.relief_tab_roots), (0, true), "a new dialog cuts a laser joint, roots on once relieved");
        inputs[0].items = vec![Sel::Body { name: "Back".into() }];
        inputs[1].items = vec![Sel::Body { name: "Bottom".into() }];
        let relief_keys = |t: &TabSlot| {
            let args = commands(&app, t, &inputs, &Map::new()).unwrap().remove(0).1;
            ["relief", "bit_diameter", "relief_side", "relief_tab_roots"].map(|k| args.get(k).cloned())
        };
        (t.bit_diameter, t.relief_side, t.relief_tab_roots) = ("3 mm".into(), 1, false);
        assert_eq!(relief_keys(&t), [None, None, None, None], "no relief");
        t.relief = 1;
        assert_eq!(relief_keys(&t), [Some(json!("dogbone")), Some(json!("3 mm")), None, Some(json!(false))]);
        t.relief = 2;
        assert_eq!(relief_keys(&t), [Some(json!("tbone")), Some(json!("3 mm")), Some(json!("shorter")), Some(json!(false))]);
        (t.relief_side, t.relief_tab_roots) = (0, true);
        assert_eq!(relief_keys(&t), [Some(json!("tbone")), Some(json!("3 mm")), Some(json!("longer")), Some(json!(true))]);
        t.bit_diameter = " ".into();
        assert_eq!(relief_keys(&t)[1], None, "an empty bit is left to the command, which asks for it");
    }
}

#[cfg(test)]
mod pick_tests {
    use super::stored_picks;
    use serde_json::json;

    /// A plate reselected in a placed instance (world name differs from its source name) keeps
    /// its stored pick and key; an unknown plate is a plain name; a pick is used once.
    #[test]
    fn tab_slot_placed_plate_keeps_its_stored_pick() {
        let stored = [json!({"body": "Plate", "key": 3, "near": [1.0, 2.0, 3.0]}), json!({"body": "Side", "key": 5})];
        let sent = stored_picks(
            &stored,
            [
                ("Frame:1/Plate".to_string(), Some("Plate".to_string())),
                ("Side".to_string(), None),
                ("Frame:2/Plate".to_string(), Some("Plate".to_string())),
                ("New".to_string(), None),
            ],
        );
        assert_eq!(sent, json!([stored[0], stored[1], "Frame:2/Plate", "New"]));
    }

    /// Edit Feature prefills a stored pick of a placed plate with the world name of its first
    /// instance, a plain body with its own name, a missing body with the stored name; and the
    /// prefilled names send each stored pick back.
    #[test]
    fn tab_slot_edit_prefills_world_names() {
        use super::world_names;
        let bodies = [
            ("Side".to_string(), None),
            ("Frame:1/Plate".to_string(), Some("Plate".to_string())),
            ("Frame:2/Plate".to_string(), Some("Plate".to_string())),
        ];
        let names = world_names(&["Plate", "Side", "Gone", "Plate"], &bodies);
        assert_eq!(names, ["Frame:1/Plate", "Side", "Gone", "Frame:2/Plate"]);
        let stored = [json!({"body": "Plate", "key": 3}), json!({"body": "Side", "key": 5})];
        let plates = names.iter().map(|n| (n.clone(), bodies.iter().find(|b| &b.0 == n).and_then(|b| b.1.clone())));
        assert_eq!(stored_picks(&stored, plates), json!([stored[0], stored[1], "Gone", "Frame:2/Plate"]));
    }
}

#[cfg(test)]
mod seed_tests {
    use super::fresh_seed;

    /// A new seed is a whole number in range and never the one it replaces.
    #[test]
    fn a_new_seed_differs_from_the_old_one() {
        let mut seed = String::new();
        for _ in 0..200 {
            let next = fresh_seed(&seed);
            assert!(next < 1_000_000 && next.to_string() != seed, "{seed} -> {next}");
            seed = next.to_string();
        }
    }
}

#[cfg(test)]
mod edit_tests {
    use super::*;
    use crate::Services;

    #[test]
    fn feature_body_selection_tab_slot_dialog() {
        let mut s = solidcraft_engine_app::session();
        let bottom = s
            .execute("solid.box", &json!({"corner":[0,0,0],"length":160,"width":100,"height":6,"body_name":"Bottom","operation":"new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let wall = s
            .execute("solid.box", &json!({"corner":[20,30,6],"length":120,"width":6,"height":60,"body_name":"Wall","operation":"new"}))
            .unwrap()["feature"]
            .as_u64()
            .unwrap();
        let app = SolveApp::new(s, Services::default());
        let (Kind::TabSlot(t), mut inputs) = start(&app, CMD).unwrap() else { panic!("TabSlot") };
        assert_eq!(inputs[0].accept, crate::selection::BODY_OR_FEATURE);
        assert_eq!(inputs[1].accept, crate::selection::BODY_OR_FEATURE);
        inputs[0].items = vec![Sel::Feature { id: wall }];
        inputs[1].items = vec![Sel::Feature { id: bottom }];
        let cmds = commands(&app, &t, &inputs, &Map::new()).unwrap();
        assert_eq!(cmds[0].0, CMD);
        assert_eq!(cmds[0].1["tab_plate_features"], json!([wall]));
        assert_eq!(cmds[0].1["slot_plate_features"], json!([bottom]));

        let mut app = app;
        let id = app.session.execute(CMD, &json!({"tab_plate_features":[wall],"slot_plate_features":[bottom]})).unwrap()["feature"].as_u64().unwrap();
        let kind = app.session.doc.feature(id).unwrap().kind.clone();
        let (_, edit_inputs, _) = for_feature(&app, &kind).unwrap();
        assert_eq!(edit_inputs[0].items, vec![Sel::Feature { id: wall }]);
        assert_eq!(edit_inputs[1].items, vec![Sel::Feature { id: bottom }]);
    }

    /// Edit Feature refills the picks and rows; OK sends each kept plate back with its stored
    /// key and near point, a new plate as a plain name, and `next_plate_key`.
    #[test]
    fn tab_slot_for_feature_sends_the_stored_keys_back() {
        let mut s = solidcraft_engine_app::session();
        for (corner, size, name) in [([0, 0, 0], [160, 100, 6], "Bottom"), ([20, 30, 6], [120, 6, 60], "Wall")] {
            let p = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name, "operation": "new"});
            s.execute("solid.box", &p).unwrap();
        }
        let p = json!({"tab_plates": [{"body": "Wall", "near": [80, 33, 6]}], "slot_plates": ["Bottom"], "spacing": "40 mm", "tab_width": "12 mm",
            "width_jitter": "2 mm", "seed": "7", "tip_chamfer": "1 mm", "thickness_clearance": "0.3 mm"});
        s.execute("solid.tab_slot", &p).unwrap();
        let app = SolveApp::new(s, Services::default());
        let kind = app.session.doc.features.last().unwrap().kind.clone();
        let (Kind::TabSlot(t), mut inputs, extra) = for_feature(&app, &kind).unwrap() else { panic!("not a tab and slot") };
        assert_eq!((t.layout, t.spacing.as_str(), t.tab_width.as_str(), t.count.as_str()), (1, "40 mm", "12 mm", ""));
        assert_eq!((t.width_jitter.as_str(), t.seed.as_str()), ("2 mm", "7"));
        assert_eq!(t.tip_chamfer, "1 mm");
        assert_eq!(t.thickness_clearance, "0.3 mm");
        assert_eq!(inputs[0].items, vec![Sel::Body { name: "Wall".into() }]);
        let args = &commands(&app, &t, &inputs, &extra).unwrap()[0].1;
        assert_eq!(args["tab_plates"], json!([{"key": 1, "body": "Wall", "near": [80.0, 33.0, 6.0]}]), "{args}");
        assert_eq!((&args["slot_plates"], &args["next_plate_key"]), (&json!([{"key": 2, "body": "Bottom"}]), &json!(3)), "{args}");
        inputs[1].items.push(Sel::Body { name: "Side".into() });
        let args = &commands(&app, &t, &inputs, &extra).unwrap()[0].1;
        assert_eq!(args["slot_plates"][1], json!("Side"), "{args}");
    }

    /// The summary lines read the command's reply: one plate joint cut with its tabs; a skipped
    /// pair is named with its reason.
    #[test]
    fn tab_slot_summary_from_the_reply() {
        // The counts are formatted from the catalogs, which the host installs (English in tests).
        crate::i18n::install();
        let mut s = solidcraft_engine_app::session();
        for (corner, size, name) in [([0, 0, 0], [160, 100, 6], "Bottom"), ([20, 30, 6], [120, 6, 60], "Wall")] {
            let p = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name, "operation": "new"});
            s.execute("solid.box", &p).unwrap();
        }
        let p = json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": "2", "tab_width": "12 mm"});
        let reply = s.execute("solid.tab_slot", &p).unwrap();
        let lines = summary_args(&reply);
        assert_eq!(lines, [("ui.tab_slot.summary", vec![("plate_joints", "1 plate joint".to_string()), ("tabs", "2 tabs".to_string())])], "{reply}");
        let reply = json!({"plate_joints": [], "tabs": 0, "skipped": [
            {"tab_plate": "Back", "slot_plate": "Bottom", "reason": "swapped", "detail": "is the other way round"},
            {"tab_plate": "Side", "slot_plate": "Bottom", "reason": "sheet_metal", "detail": ""}]});
        let lines = summary_args(&reply);
        assert_eq!(lines[1].0, "ui.tab_slot.summary_skipped");
        assert_eq!(lines[1].1, [("count", "2".to_string()), ("list", "Back → Bottom is the other way round, Side → Bottom".to_string())]);
        assert_eq!(lines[0].1, [("plate_joints", "0 plate joints".to_string()), ("tabs", "0 tabs".to_string())]);
        assert_eq!(summary_args(&json!({})).len(), 1, "an empty reply still has the counts line");
    }

    /// Edit Feature refills the relief rows from the record, and OK sends the same relief keys
    /// back; a design without a relief refills none and sends none.
    #[test]
    fn tab_slot_for_feature_refills_the_relief() {
        crate::i18n::install();
        for (relief, keys) in [
            (json!({"relief": "tbone", "bit_diameter": "2 mm", "relief_side": "shorter", "relief_tab_roots": false}), (2, "2 mm", 1, false)),
            (json!({"relief": "dogbone", "bit_diameter": "3 mm"}), (1, "3 mm", 0, true)),
            (json!({}), (0, "", 0, true)),
        ] {
            let mut s = solidcraft_engine_app::session();
            for (corner, size, name) in [([0, 0, 0], [160, 100, 6], "Bottom"), ([20, 30, 6], [120, 6, 60], "Wall")] {
                let p = json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": name, "operation": "new"});
                s.execute("solid.box", &p).unwrap();
            }
            let mut p = json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": "2", "tab_width": "12 mm"});
            p.as_object_mut().unwrap().extend(relief.as_object().unwrap().clone());
            s.execute("solid.tab_slot", &p).unwrap();
            let app = SolveApp::new(s, Services::default());
            let kind = app.session.doc.features.last().unwrap().kind.clone();
            let (Kind::TabSlot(t), inputs, extra) = for_feature(&app, &kind).unwrap() else { panic!("not a tab and slot") };
            assert_eq!((t.relief, t.bit_diameter.as_str(), t.relief_side, t.relief_tab_roots), keys, "{relief}");
            let args = commands(&app, &t, &inputs, &extra).unwrap().remove(0).1;
            let sent: Map<String, Value> = ["relief", "bit_diameter", "relief_side", "relief_tab_roots"]
                .into_iter()
                .filter_map(|k| Some((k.to_string(), args.get(k)?.clone())))
                .collect();
            // A dogbone's roots default to on, which the dialog sends as it shows them.
            let mut want = relief.as_object().unwrap().clone();
            if want.contains_key("relief") {
                want.entry("relief_tab_roots").or_insert(json!(true));
            }
            assert_eq!(sent, want, "{args}");
            let line = relief_summary(&t);
            assert_eq!(line.is_some(), t.relief != 0, "{relief}");
            if let Some((id, args)) = line {
                let text = solidcraft_ui_text::locale().format(id, &args.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>());
                assert!(text.contains(keys.1), "{text}");
            }
        }
    }
}

//! Tests for `inspect.hole_access` (#44143): bodies built with real commands, the depths, radii
//! and volumes derived by hand from each fixture's sizes.

use cad_geom::det::DetMath;
use serde_json::{Value, json};

use crate::Session;

const CMD: &str = "inspect.hole_access";

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute(CMD, &p) {
        Ok(v) => panic!("{p} should be refused: {v}"),
        Err(e) => e.to_string(),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn near(what: &str, v: &Value, want: f64, within: f64) {
    assert!((f(v) - want).abs() <= within, "{what}: {v}, wanted {want}");
}

/// `with`'s keys put into `p`.
fn and(mut p: Value, with: Value) -> Value {
    if let (Some(p), Value::Object(with)) = (p.as_object_mut(), with) {
        p.extend(with);
    }
    p
}

/// A body made by `id` in a component of its own.
fn in_component(s: &mut Session, component: &str, id: &str, p: Value) {
    run(s, "component.create", json!({"name": component, "grounded": true}));
    run(s, id, p);
    run(s, "component.activate", json!({"component": "root"}));
}

/// The issue's example: a disc of radius 4 from z = 0 to 4 on the Z axis, with a 4 mm hole
/// through it. The clamp's rib, 3 x 10 x 5 from (7, -5, 14), is 7 mm from the axis and ends 15 mm
/// above the disc.
fn disc() -> Session {
    let mut s = crate::session();
    in_component(&mut s, "Part", "solid.cylinder", json!({"radius": 4, "height": 4, "body_name": "Disc"}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 4], "diameter": 4, "name": "Bore"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

fn add_rib(s: &mut Session) {
    in_component(s, "Clamp", "solid.box", json!({"corner": [7, -5, 14], "length": 3, "width": 10, "height": 5, "body_name": "Rib"}));
}

fn clamped() -> Session {
    let mut s = disc();
    add_rib(&mut s);
    s
}

/// A 4 mm cutter 6 mm long on a 12 mm shank, `stickout` mm out of an 18 mm holder 40 mm long.
/// At its deepest the tip is level with the disc's underside, 4 mm down, so the holder's nose is
/// `stickout` - 4 mm above the disc.
fn tool(stickout: f64) -> Value {
    json!({"cutter": {"length": 6}, "shank_diameter": 12, "stickout": stickout, "holder": [{"diameter": 18, "length": 40}]})
}

fn names(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// The part of a circle of `radius` past the line `off` from its centre, between `half` either
/// side of the middle: 2∫₀ʰ (√(r² - y²) - off) dy.
fn slice(radius: f64, off: f64, half: f64) -> f64 {
    let root = (radius * radius - half * half).sqrt();
    half * root + radius * radius * (half / radius).det_asin() - 2.0 * off * half
}

/// Acceptance 1: with the holder's nose 8 mm above the part the holder meets the rib, with 16 mm
/// it doesn't. The nose is 12 mm above the tip and the rib's top 15 mm above the part, so they
/// meet with the tip still 3 mm above the hole.
#[test]
fn a_holder_8_mm_above_the_part_hits_the_clamps_rib_and_one_16_mm_above_is_clear() {
    let mut s = clamped();
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0)}));
    assert_eq!(r["clear"], false, "{r}");
    assert_eq!((&r["hole"]["targets"], &r["hole"]["through"]), (&json!(["Disc"]), &json!(true)), "{r}");
    assert_eq!((&r["hole"]["start"], &r["hole"]["towards_spindle"]), (&json!([0.0, 0.0, 4.0]), &json!([0.0, 0.0, 1.0])), "{r}");
    near("the hole's depth", &r["hole"]["depth_mm"], 4.0, 1e-9);
    near("the tip's depth", &r["tip_depth_mm"], 4.0, 1e-9);
    let hits = r["collisions"].as_array().cloned().unwrap_or_default();
    assert_eq!(hits.len(), 1, "{r}");
    let hit = &hits[0];
    assert_eq!((&hit["body"], &hit["section"], &hit["section_index"]), (&json!("Rib"), &json!("holder"), &json!(0)), "{r}");
    assert!(hit["occurrence"].as_str().is_some_and(|o| o.starts_with("Clamp")), "{r}");
    assert_eq!((&hit["phase"], &hit["phases"]), (&json!("approach"), &json!(["approach", "feed", "retract"])), "{r}");
    assert_eq!((&hit["target"], &hit["hidden"], &hit["at_full_depth"]), (&json!(false), &json!(false), &json!(true)), "{r}");
    near("the tip's depth at the hit", &hit["depth_mm"], -3.0, 1e-6);
    near("the rib's part in the holder's way", &hit["volume_mm3"], 5.0 * slice(9.0, 7.0, 5.0), 1e-3);

    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0)}));
    assert_eq!((&r["clear"], &r["collisions"], &r["unchecked"]), (&json!(true), &json!([]), &json!([])), "{r}");
    // Level with the rib's top (19 mm out) it touches; a tenth of a millimetre more is free.
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(19.0)}));
    assert_eq!((&r["clear"], &r["collisions"][0]["touching"]), (&json!(false), &json!(true)), "{r}");
    assert_eq!(run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(19.1)}))["clear"], true);
}

/// Acceptance 1: an answer rests on the stickout and on what is installed. Its `basis` holds for
/// the same question and not after either changed; a body only hidden changes nothing.
#[test]
fn a_shorter_stickout_or_a_new_fixture_ends_an_earlier_answer() {
    let mut s = clamped();
    let ask = |s: &mut Session, stickout: f64, basis: &Value| run(s, CMD, json!({"feature": "Bore", "tool": tool(stickout), "basis": basis}));
    let first = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0)}));
    assert!(first.get("basis_current").is_none(), "{first}");
    let basis = first["basis"].clone();
    assert_eq!(ask(&mut s, 20.0, &basis)["basis_current"], true);
    let shorter = ask(&mut s, 12.0, &basis);
    assert_eq!((&shorter["basis_current"], &shorter["clear"]), (&json!(false), &json!(false)), "{shorter}");
    run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Rib"]}));
    assert_eq!(ask(&mut s, 20.0, &basis)["basis_current"], true, "hidden is still in place");
    // A clamp over the holder: 30 mm above the disc, on the axis.
    in_component(&mut s, "Bridge", "solid.box", json!({"corner": [-5, -5, 34], "length": 10, "width": 10, "height": 5, "body_name": "Yoke"}));
    let r = ask(&mut s, 20.0, &basis);
    assert_eq!((&r["basis_current"], &r["clear"]), (&json!(false), &json!(false)), "{r}");
    // Not in place at this step, it changes nothing.
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0), "not_installed": ["Yoke"], "basis": basis}));
    assert_eq!((&r["basis_current"], &r["clear"]), (&json!(true), &json!(true)), "{r}");
    // Moved, the rib is another fixture.
    run(&mut s, "occurrence.move", json!({"occurrence": "Clamp", "translate": [1, 0, 0], "move_grounded": true}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0), "not_installed": ["Yoke"], "basis": basis}));
    assert_eq!((&r["basis_current"], &r["clear"]), (&json!(false), &json!(true)), "{r}");
}

/// The answer after each step rests on the order the parts go in, so `basis` does too.
#[test]
fn another_order_of_installation_ends_an_earlier_answer() {
    let mut s = clamped();
    in_component(&mut s, "Cover", "solid.box", json!({"corner": [30, -5, 0], "length": 3, "width": 10, "height": 5, "body_name": "Side"}));
    let ask = |s: &mut Session, sequence: Value, basis: Value| {
        let mut p = json!({"feature": "Bore", "tool": tool(12.0), "sequence": sequence});
        if !basis.is_null() {
            p["basis"] = basis;
        }
        run(s, CMD, p)
    };
    let basis = ask(&mut s, json!(["Clamp", "Cover"]), Value::Null)["basis"].clone();
    for (sequence, holds) in [
        (json!(["Clamp", "Cover"]), true),
        (json!(["Rib", ["Side"]]), true),
        (json!(["Cover", "Clamp"]), false),
        (json!([["Clamp", "Cover"]]), false),
        (json!(["Clamp"]), false),
        (json!([]), false),
    ] {
        let r = ask(&mut s, sequence.clone(), basis.clone());
        assert_eq!(r["basis_current"], holds, "{sequence}: {r}");
    }
}

/// Acceptance 2: hidden is not the same as not installed yet.
#[test]
fn a_hidden_clamp_is_still_in_the_way_and_one_not_installed_is_not() {
    let mut s = clamped();
    run(&mut s, "browser.visibility", json!({"visible": false, "items": ["Rib"]}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0)}));
    assert_eq!((&r["clear"], &r["hidden"], &r["not_installed"]), (&json!(false), &json!(["Rib"]), &json!([])), "{r}");
    assert_eq!((&r["collisions"][0]["body"], &r["collisions"][0]["hidden"]), (&json!("Rib"), &json!(true)), "{r}");
    // By its occurrence, by its body, and by naming what is in place instead.
    for p in [json!({"not_installed": ["Clamp"]}), json!({"not_installed": "Rib"}), json!({"installed": ["Part"]}), json!({"installed": []})] {
        let r = run(&mut s, CMD, and(json!({"feature": "Bore", "tool": tool(12.0)}), p.clone()));
        assert_eq!((&r["clear"], &r["hidden"], &r["not_installed"]), (&json!(true), &json!([]), &json!(["Rib"])), "{p}: {r}");
    }
}

/// A part named twice, or by its body and by the occurrence it is in, is in place once. Only an
/// occurrence without a body is refused.
#[test]
fn a_part_named_twice_is_the_same_part() {
    let mut s = clamped();
    run(&mut s, "component.create", json!({"name": "Empty", "grounded": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for names in [json!(["Rib", "Clamp"]), json!(["Clamp", "Clamp"]), json!(["Clamp", "Rib"])] {
        let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0), "installed": names}));
        assert_eq!((&r["clear"], &r["collisions"][0]["body"]), (&json!(false), &json!("Rib")), "{names}: {r}");
        let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0), "not_installed": names}));
        assert_eq!((&r["clear"], &r["not_installed"]), (&json!(true), &json!(["Rib"])), "{names}: {r}");
    }
    let none = refused(&mut s, json!({"feature": "Bore", "installed": ["Rib", "Empty"]}));
    assert!(none.contains("`Empty` holds no body"), "{none}");
}

/// Acceptance 2: the order of installation. Before the clamp goes in the hole can be drilled,
/// after it no more; a cover beside it in a later step makes no difference of its own.
#[test]
fn the_hole_can_be_drilled_before_the_rib_goes_in_and_not_after() {
    let mut s = clamped();
    in_component(&mut s, "Cover", "solid.box", json!({"corner": [30, -5, 0], "length": 3, "width": 10, "height": 5, "body_name": "Side"}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0), "sequence": ["Clamp", ["Cover"]]}));
    let steps = r["sequence"].as_array().cloned().unwrap_or_default();
    let told: Vec<_> = steps.iter().map(|x| (x["step"].as_u64(), names(&x["installs"]), x["clear"].as_bool(), names(&x["blocked_by"]))).collect();
    assert_eq!(
        told,
        [(Some(0), vec![], Some(true), vec![]), (Some(1), vec!["Rib"], Some(false), vec!["Rib"]), (Some(2), vec!["Side"], Some(false), vec!["Rib"])],
        "{r}"
    );
    // The other way round, the cover does not close it.
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0), "sequence": ["Cover", "Clamp"]}));
    let clear: Vec<_> = r["sequence"].as_array().into_iter().flatten().filter_map(|x| x["clear"].as_bool()).collect();
    assert_eq!(clear, [true, true, false], "{r}");
}

/// Which part of the tool meets what first: a 16 mm shank reaches the rib before the holder does.
/// It starts 6 mm above the tip, so its end is level with the rib's top 9 mm above the hole.
#[test]
fn what_limits_the_tool_is_the_first_part_to_meet_something() {
    let mut s = clamped();
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": and(tool(12.0), json!({"shank_diameter": 16}))}));
    let told: Vec<_> = r["collisions"].as_array().into_iter().flatten().map(|c| (c["section"].as_str(), c["phase"].as_str())).collect();
    assert_eq!(told, [(Some("shank"), Some("approach")), (Some("holder"), Some("approach"))], "{r}");
    near("the shank", &r["collisions"][0]["depth_mm"], -9.0, 1e-6);
    near("the holder", &r["collisions"][1]["depth_mm"], -3.0, 1e-6);
    // The holder's second section, wider and 5 mm further up: 17 mm above the tip.
    let stepped = json!({"cutter": {"length": 6}, "shank_diameter": 12, "stickout": 12, "holder": [{"diameter": 13, "length": 5}, {"diameter": 18, "length": 40}]});
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": stepped}));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!((&r["collisions"][0]["section_index"], &r["collisions"][0]["phase"]), (&json!(1), &json!("feed")), "{r}");
    near("the second section", &r["collisions"][0]["depth_mm"], 2.0, 1e-6);
}

/// The cutter may take the target's hole and nothing else. Through the disc with a 118° point the
/// tip comes 2 / tan 59° out below, into a base 0.5 mm under it: the tip meets that 4.5 mm down.
#[test]
fn a_cutter_that_comes_out_into_a_neighbour_hits_it() {
    let mut s = disc();
    in_component(&mut s, "Base", "solid.box", json!({"corner": [-10, -10, -5], "length": 20, "width": 20, "height": 4.5, "body_name": "Table"}));
    let point = 2.0 / 59.0_f64.to_radians().det_tan();
    let pointed = and(tool(20.0), json!({"cutter": {"length": 8, "point_angle_deg": 118}}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": pointed}));
    near("until the full diameter is out", &r["tip_depth_mm"], 4.0 + point, 1e-9);
    let hits = r["collisions"].as_array().cloned().unwrap_or_default();
    assert_eq!(hits.len(), 1, "{r}");
    assert_eq!((&hits[0]["body"], &hits[0]["section"], &hits[0]["phases"]), (&json!("Table"), &json!("cutter"), &json!(["feed", "retract"])), "{r}");
    near("the tip at the table", &hits[0]["depth_mm"], 4.5, 2e-3);
    // The cone of the point below the table's top: a third of its height times its base.
    let high = point - 0.5;
    let wide = high * 59.0_f64.to_radians().det_tan();
    near("the volume it takes", &hits[0]["volume_mm3"], std::f64::consts::PI * wide * wide * high / 3.0, 1e-4);
    // Stopped short of the table, or with a flat end level with the underside, it is clear.
    assert_eq!(run(&mut s, CMD, json!({"feature": "Bore", "tool": pointed, "depth": 4.4}))["clear"], true);
    assert_eq!(run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0)}))["clear"], true);
}

/// Only the planned hole may be cut: a wider cutter takes the target's own wall, from the first
/// contact on, and a deeper one the floor of a blind hole.
#[test]
fn a_cutter_that_takes_more_of_the_target_than_its_hole_is_a_collision() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 6, "depth": 12, "name": "Blind"}));
    let ask = |s: &mut Session, extra: Value| {
        let base = json!({"feature": "Blind", "tool": {"cutter": {"length": 15}, "stickout": 30}});
        run(s, CMD, and(base, extra))
    };
    let r = ask(&mut s, json!({}));
    assert_eq!((&r["clear"], &r["hole"]["through"]), (&json!(true), &json!(false)), "{r}");
    near("the floor", &r["tip_depth_mm"], 12.0, 1e-9);
    let r = ask(&mut s, json!({"tool": {"cutter": {"diameter": 6.5, "length": 15}, "stickout": 30}}));
    let hit = &r["collisions"][0];
    assert_eq!(
        (&hit["body"], &hit["target"], &hit["section"], &hit["phases"]),
        (&json!("Block"), &json!(true), &json!("cutter"), &json!(["feed"])),
        "{r}"
    );
    near("from the face on", &hit["depth_mm"], 0.0, 1e-6);
    let r = ask(&mut s, json!({"depth": 13}));
    near("the floor met", &r["collisions"][0]["depth_mm"], 12.0, 2e-3);
    // With the drill's point in the hole's floor, the tip goes down to it: 3 / tan 59° more.
    run(
        &mut s,
        "solid.hole",
        json!({"position": [12, 0, 20], "diameter": 6, "depth": 12, "type": "drilled", "tip_angle": "118 deg", "name": "Pointed"}),
    );
    let drill = json!({"cutter": {"length": 15, "point_angle_deg": 118}, "stickout": 30});
    let r = run(&mut s, CMD, json!({"feature": "Pointed", "tool": drill}));
    near("the cone's tip", &r["hole"]["depth_mm"], 12.0 + 3.0 / 59.0_f64.to_radians().det_tan(), 1e-4);
    assert_eq!((&r["clear"], &r["collisions"]), (&json!(true), &json!([])), "{r}");
}

/// Without a point angle the cutter has the point the hole's floor has, so the tool that made the
/// hole doesn't hit the part it made it in: 6 mm, 12 deep and 118° end 3 / tan 59° = 1.803 mm
/// below the walls. A narrower cutter has as much shorter a point of the same angle. A flat floor
/// and a through hole take a flat end, and an angle given is the one checked.
#[test]
fn a_cutter_without_a_point_angle_has_the_point_of_the_blind_hole() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Block"}));
    for (name, x, extra) in [
        ("Pointed", 12, json!({"depth": 12, "type": "drilled", "tip_angle": "118 deg"})),
        ("Flat", 0, json!({"depth": 12})),
        ("Through", -12, json!({})),
    ] {
        run(&mut s, "solid.hole", and(json!({"position": [x, 0, 20], "diameter": 6, "name": name}), extra));
    }
    let cone = 3.0 / 59.0_f64.to_radians().det_tan();
    for (hole, cutter, tip, point) in [
        ("Pointed", json!({"length": 15}), 12.0 + cone, Some(cone)),
        ("Pointed", json!({"length": 15, "diameter": 4}), 12.0 + cone, Some(cone * 4.0 / 6.0)),
        ("Flat", json!({"length": 15}), 12.0, None),
        ("Through", json!({"length": 25}), 20.0, None),
    ] {
        let r = run(&mut s, CMD, json!({"feature": hole, "tool": {"cutter": cutter, "stickout": 30}}));
        assert_eq!((&r["clear"], &r["collisions"]), (&json!(true), &json!([])), "{hole} {cutter}: {r}");
        near("the tip", &r["tip_depth_mm"], tip, 1e-4);
        match point {
            Some(point) => near("its point", &r["tool"][0]["point_mm"], point, 1e-4),
            None => assert_eq!(r["tool"][0]["point_mm"], Value::Null, "{r}"),
        }
    }
    // A blunter point than the floor's cuts the cone's wall.
    let r = run(&mut s, CMD, json!({"feature": "Pointed", "tool": {"cutter": {"length": 15, "point_angle_deg": 150}, "stickout": 30}}));
    assert_eq!((&r["clear"], &r["collisions"][0]["body"]), (&json!(false), &json!("Block")), "{r}");
}

/// The reply lists the tool as it was checked, the sizes left out filled in: the cutter as wide as
/// the hole, the holder's sections one on the other.
#[test]
fn the_reply_lists_the_tool_as_it_was_checked() {
    let mut s = disc();
    let holder = json!([{"diameter": 18, "length": 40}, {"diameter": 30, "length": 5}]);
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": {"cutter": {"length": 6}, "stickout": 12, "holder": holder}}));
    let part = |section: &str, from: f64, to: f64, diameter: f64| json!({"section": section, "from_mm": from, "to_mm": to, "diameter_mm": diameter});
    let holds = |index: u64, from: f64, to: f64, diameter: f64| and(part("holder", from, to, diameter), json!({"section_index": index}));
    let want = json!([part("cutter", 0.0, 6.0, 4.0), part("shank", 6.0, 12.0, 4.0), holds(0, 12.0, 52.0, 18.0), holds(1, 52.0, 57.0, 30.0)]);
    assert_eq!(r["tool"], want, "{r}");
    assert!(run(&mut s, CMD, json!({"feature": "Bore"})).get("tool").is_none(), "no tool was checked");
}

/// A shank or holder that touches the target counts. The holder's nose comes down on the disc
/// itself with 4 mm of stickout, and 1 mm into it with 1 mm more depth.
#[test]
fn a_holder_that_touches_the_part_is_a_collision() {
    let mut s = disc();
    let short = json!({"cutter": {"length": 3}, "stickout": 4, "holder": [{"diameter": 18, "length": 40}]});
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": short}));
    let hit = &r["collisions"][0];
    assert_eq!(
        (&r["clear"], &hit["body"], &hit["section"], &hit["touching"]),
        (&json!(false), &json!("Disc"), &json!("holder"), &json!(true)),
        "{r}"
    );
    near("at the end of the feed", &hit["depth_mm"], 4.0, 1e-9);
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": short, "depth": 5}));
    let hit = &r["collisions"][0];
    assert_eq!((&hit["touching"], &hit["target"], &hit["phase"]), (&Value::Null, &json!(true), &json!("feed")), "{r}");
    near("the nose on the disc", &hit["depth_mm"], 4.0, 1e-6);
    // The disc's ring about its hole, 1 mm of π(4² - 2²). Against a body it drills the tool is
    // taken 1 µm shorter and slimmer.
    near("the disc's ring", &hit["volume_mm3"], std::f64::consts::PI * 12.0 * 0.999, 1e-6);
}

/// A shank wider than its cutter in a counterbore: the counterbore belongs to the hole, but this
/// cutter leaves it standing. 18 mm of cutter in a 20 mm plate put the 12 mm shank 2 mm into the
/// 14 mm counterbore, 3 mm deep.
#[test]
fn a_shank_in_a_counterbore_its_cutter_does_not_clear_is_a_collision() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
    let hole = json!({"position": [0, 0, 20], "diameter": 6, "type": "counterbore", "cb_diameter": 14, "cb_depth": 3, "name": "Screw"});
    run(&mut s, "solid.hole", hole);
    let ask = |s: &mut Session, length: f64, shank: f64| {
        run(s, CMD, json!({"feature": "Screw", "tool": {"cutter": {"length": length}, "shank_diameter": shank, "stickout": 60}}))
    };
    let r = ask(&mut s, 18.0, 12.0);
    let hit = &r["collisions"][0];
    assert_eq!((&hit["body"], &hit["section"], &hit["uncut"], &hit["target"]), (&json!("Plate"), &json!("shank"), &json!(true), &json!(true)), "{r}");
    near("the shank at the face", &hit["depth_mm"], 18.0, 1e-3);
    near("the ring it runs into", &hit["volume_mm3"], std::f64::consts::PI * (5.999 * 5.999 - 9.0) * 1.999, 1e-6);
    for (length, shank) in [(20.5, 12.0), (18.0, 6.0)] {
        let r = ask(&mut s, length, shank);
        assert_eq!(r["clear"], true, "{length} {shank}: {r}");
    }
}

/// Without a tool the reply measures the free space and does not say that a tool fits.
#[test]
fn the_free_space_without_a_tool_is_a_radius_for_each_depth_and_no_verdict() {
    let mut s = clamped();
    let r = run(&mut s, CMD, json!({"feature": "Bore"}));
    assert!(r.get("clear").is_none() && r.get("collisions").is_none(), "{r}");
    let free = &r["free"];
    // Nothing is in the 4 mm column: free from the disc to 1 mm above the rib, where it ends.
    near("the free length", &free["clear_length_mm"], 16.0, 1e-9);
    assert!(free.get("blocked_by").is_none(), "{r}");
    let bands: Vec<_> = free["bands"].as_array().into_iter().flatten().collect();
    let want = [(4.0, 0.0, 2.0, Some("Disc")), (0.0, -10.0, 50.0, None), (-10.0, -15.0, 7.0, Some("Rib")), (-15.0, -16.0, 50.0, None)];
    assert_eq!(bands.len(), want.len(), "{r}");
    for (band, (from, to, radius, body)) in bands.iter().zip(want) {
        // As numbers and as text: no `-0.0` and no 1.9999999999999964.
        assert_eq!((band["from_mm"].to_string(), band["to_mm"].to_string()), (format!("{from:?}"), format!("{to:?}")), "{r}");
        assert_eq!(band["radius_mm"].to_string(), format!("{radius:?}"), "{r}");
        assert_eq!(band["body"].as_str(), body, "{r}");
    }
    // A lid across the axis 6 mm above the disc ends the column there, whatever is above it.
    in_component(&mut s, "Lid", "solid.box", json!({"corner": [-5, -5, 10], "length": 10, "width": 10, "height": 1, "body_name": "Cap"}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "sequence": ["Clamp", "Lid"]}));
    near("under the lid", &r["free"]["clear_length_mm"], 6.0, 1e-6);
    assert_eq!(r["free"]["blocked_by"], "Cap", "{r}");
    let steps: Vec<_> = r["sequence"].as_array().into_iter().flatten().map(|x| (f(&x["clear_length_mm"]), names(&x["blocked_by"]))).collect();
    assert!(steps.len() == 3 && (steps[1].0 - 16.0).abs() < 1e-6 && (steps[2].0 - 6.0).abs() < 1e-6, "{r}");
    assert_eq!(steps[2].1, ["Cap"], "{r}");
    let over = r["free"]["bands"].as_array().into_iter().flatten().find(|b| b["body"] == "Cap").cloned().unwrap_or_default();
    near("on the axis", &over["radius_mm"], 0.0, 1e-9);
}

/// `max_radius` says how far out the bands are measured, not how wide the hole's own column is: a
/// block 1.5 mm off the axis, 6 mm above the disc, ends the 4 mm column although it is outside a
/// `max_radius` of 1 mm. A surface there is named as unchecked.
#[test]
fn a_small_max_radius_does_not_hide_what_stands_in_the_holes_column() {
    let mut s = disc();
    in_component(&mut s, "Stop", "solid.box", json!({"corner": [1.5, -5, 10], "length": 3, "width": 10, "height": 5, "body_name": "Block"}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "max_radius": 1}));
    near("up to the block", &r["free"]["clear_length_mm"], 6.0, 1e-6);
    assert_eq!((&r["free"]["blocked_by"], &r["free"]["max_radius_mm"]), (&json!("Block"), &json!(1.0)), "{r}");
    assert!(r["free"]["bands"].as_array().is_some_and(|b| b.iter().all(|b| b["body"].is_null() && b["radius_mm"] == 1.0)), "{r}");

    let mut s = disc();
    run(&mut s, "sketch.create", json!({"plane": {"origin": [1.5, -5, 10], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Line"}));
    let curves = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["created"]["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": curves, "distance": 5}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "max_radius": 1, "approach": 20}));
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(1), "{r}");
}

/// The same answer however the assembly stands: the whole example turned about two axes.
#[test]
fn a_turned_assembly_has_the_same_answer() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 4, "body_name": "Disc"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 4], "diameter": 4, "name": "Bore"}));
    run(&mut s, "solid.box", json!({"corner": [7, -5, 14], "length": 3, "width": 10, "height": 5, "operation": "new", "body_name": "Rib"}));
    for (axis, angle) in [([0, 1, 0], 40), ([1, 0, 0], 25)] {
        run(&mut s, "solid.move", json!({"bodies": ["Disc", "Rib"], "axis": axis, "origin": [0, 0, 0], "angle": format!("{angle} deg")}));
    }
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0)}));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(1), "{r}");
    near("the hit", &r["collisions"][0]["depth_mm"], -3.0, 1e-5);
    near("its volume", &r["collisions"][0]["volume_mm3"], 5.0 * slice(9.0, 7.0, 5.0), 1e-3);
    assert_eq!(run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(20.0)}))["clear"], true);
    let r = run(&mut s, CMD, json!({"feature": "Bore"}));
    let rib = r["free"]["bands"].as_array().into_iter().flatten().find(|b| b["body"] == "Rib").cloned().unwrap_or_default();
    near("the rib from the axis", &rib["radius_mm"], 7.0, 1e-5);
}

/// The tool as bodies placed at its deepest: the same numbers as by its sizes. The holder is a
/// block, 9 mm to its side, so what it takes of the rib is a box of 2 x 10 x 5.
#[test]
fn a_tool_of_bodies_is_checked_along_its_way_and_not_against_itself() {
    for (nose, clear) in [(12, false), (20, true)] {
        let mut s = clamped();
        for (id, p) in [
            ("solid.cylinder", json!({"radius": 2, "height": 6, "body_name": "Drill"})),
            ("solid.cylinder", json!({"base": [0, 0, 6], "radius": 6, "height": nose - 6, "body_name": "Neck"})),
            ("solid.box", json!({"corner": [-9, -9, nose], "length": 18, "width": 18, "height": 40, "body_name": "Chuck"})),
        ] {
            run(&mut s, id, and(p, json!({"operation": "new"})));
        }
        let bodies = json!({"cutter": "Drill", "shank": ["Neck"], "holder": ["Chuck"]});
        let r = run(&mut s, CMD, json!({"feature": "Bore", "tool_bodies": bodies}));
        near("the tip", &r["tip_depth_mm"], 4.0, 1e-9);
        assert_eq!(r["clear"], clear, "{nose}: {r}");
        if !clear {
            let hit = &r["collisions"][0];
            assert_eq!(
                (&hit["body"], &hit["tool_body"], &hit["section"], &hit["phase"]),
                (&json!("Rib"), &json!("Chuck"), &json!("holder"), &json!("approach")),
                "{r}"
            );
            near("the hit", &hit["depth_mm"], -3.0, 1e-3);
            near("the volume", &hit["volume_mm3"], 100.0, 1e-6);
        }
    }
}

/// Two parts drilled through together, and one of them alone: the other then stands in the way
/// undrilled, although the finished design has the hole in it.
#[test]
fn a_body_the_feature_drills_too_is_in_the_way_when_it_is_no_target() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 10], "length": 20, "width": 20, "height": 5, "body_name": "Upper"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 5, "operation": "new", "body_name": "Lower"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 15], "diameter": 6, "targets": ["Upper", "Lower"], "name": "Both"}));
    let drill = json!({"cutter": {"length": 30}, "stickout": 30});
    let r = run(&mut s, CMD, json!({"feature": "Both", "tool": drill}));
    assert_eq!((&r["clear"], &r["hole"]["targets"]), (&json!(true), &json!(["Lower", "Upper"])), "{r}");
    near("through both", &r["tip_depth_mm"], 15.0, 1e-9);
    // The upper one alone, 5 mm down: clear. The lower one alone: the upper is met on the way.
    let r = run(&mut s, CMD, json!({"feature": "Both", "targets": ["Upper"], "tool": drill}));
    assert_eq!(r["clear"], true, "{r}");
    near("through the upper", &r["tip_depth_mm"], 5.0, 1e-9);
    let r = run(&mut s, CMD, json!({"feature": "Both", "targets": ["Lower"], "tool": drill}));
    let hit = &r["collisions"][0];
    assert_eq!((&hit["body"], &hit["target"], &hit["phase"]), (&json!("Upper"), &json!(false), &json!("approach")), "{r}");
    near("at the upper's face", &hit["depth_mm"], -10.0, 1e-6);
    near("its undrilled hole", &hit["volume_mm3"], std::f64::consts::PI * 9.0 * 5.0, 1e-3);
}

/// Whether the hole is open below is asked of the bodies to drill, not of every body the feature
/// drills: the upper plate is drilled through and the lower one 2 mm deep, so the upper one alone
/// can be drilled from below, before the lower one is in.
#[test]
fn a_hole_through_the_bodies_to_drill_can_be_drilled_from_below() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 10], "length": 20, "width": 20, "height": 5, "body_name": "Upper"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 5, "operation": "new", "body_name": "Lower"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 15], "diameter": 6, "depth": 12, "targets": ["Upper", "Lower"], "name": "Both"}));
    let from_below = json!({"feature": "Both", "setup": [0, 0, -1], "tool": {"cutter": {"length": 30}, "stickout": 30}});
    let closed = refused(&mut s, from_below.clone());
    assert!(closed.contains("closed"), "{closed}");
    let r = run(&mut s, CMD, and(from_below, json!({"targets": ["Upper"], "not_installed": ["Lower"]})));
    assert_eq!((&r["clear"], &r["hole"]["through"], &r["hole"]["start"]), (&json!(true), &json!(true), &json!([0.0, 0.0, 10.0])), "{r}");
}

/// Which way the tool comes from: a through hole from either side, a blind one only from its
/// open end, and no hole along any other axis.
#[test]
fn the_setup_says_which_side_the_tool_comes_from() {
    let mut s = clamped();
    let r = run(&mut s, CMD, json!({"feature": "Bore", "setup": [0, 0, -2], "tool": tool(12.0)}));
    assert_eq!((&r["clear"], &r["hole"]["start"]), (&json!(true), &json!([0.0, 0.0, 0.0])), "the rib is on the other side: {r}");
    let leaning = refused(&mut s, json!({"feature": "Bore", "setup": [0, 1, 1], "tool": tool(12.0)}));
    assert!(leaning.contains("45.00°"), "{leaning}");
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 6, "depth": 12, "name": "Blind"}));
    let closed = refused(&mut s, json!({"feature": "Blind", "setup": [0, 0, -1]}));
    assert!(closed.contains("closed"), "{closed}");
}

/// Several holes of one feature: the call lists where they are, and a point on one picks it.
#[test]
fn a_feature_of_several_holes_needs_a_point_on_one() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 6, "name": "First"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["First"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    let which = refused(&mut s, json!({"feature": "First"}));
    assert!(which.contains("3 holes") && which.contains("[10, 10, "), "{which}");
    // On the rim of the middle one, on its wall, and on its axis.
    for at in [[33, 10, 10], [30, 13, 5], [30, 10, 0]] {
        let r = run(&mut s, CMD, json!({"feature": "First", "at": at}));
        assert_eq!((f(&r["hole"]["start"][0]), f(&r["hole"]["start"][1])), (30.0, 10.0), "{r}");
    }
}

/// Acceptance 3: a hole of a linked part is found by a point on it, and neither the part's file
/// nor the design changes.
#[test]
fn a_linked_parts_hole_is_checked_and_nothing_is_changed() {
    let dir = std::env::temp_dir().join(format!("solidcraft-hole-access-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("disc.sc");
    let mut part = crate::session();
    run(&mut part, "solid.cylinder", json!({"radius": 4, "height": 4, "body_name": "Disc"}));
    run(&mut part, "solid.hole", json!({"position": [0, 0, 4], "diameter": 4, "name": "Bore"}));
    run(&mut part, "file.save", json!({"path": file}));
    let saved = std::fs::read(&file).unwrap();

    let mut s = crate::session();
    run(&mut s, "component.insert_design", json!({"path": file, "name": "Linked"}));
    add_rib(&mut s);
    let (doc, links) = (s.doc.clone(), run(&mut s, "component.links", json!({})));
    let r = run(&mut s, CMD, json!({"at": [2, 0, 4], "tool": tool(12.0)}));
    assert_eq!((&r["clear"], &r["collisions"][0]["body"]), (&json!(false), &json!("Rib")), "{r}");
    near("as in a design of its own", &r["collisions"][0]["depth_mm"], -3.0, 1e-6);
    assert_eq!(run(&mut s, CMD, json!({"at": [2, 0, 4], "tool": tool(20.0)}))["clear"], true);
    run(&mut s, CMD, json!({"at": [2, 0, 4], "sequence": ["Clamp"]}));
    assert!(std::sync::Arc::ptr_eq(&doc, &s.doc), "the design is the one it was");
    assert_eq!(links, run(&mut s, "component.links", json!({})));
    assert_eq!(saved, std::fs::read(&file).unwrap(), "the part's file is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A mesh or an open surface is only named when the tool can reach it, with the part of the tool
/// that can: 7 mm from the axis that is the holder. 60 mm away, or in the corner about the
/// holder's circle (7 and 7 mm out, 9.9 mm from the axis), it changes nothing.
#[test]
fn a_mesh_or_a_surface_counts_only_where_the_tool_can_reach_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-hole-access-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("part.stl");
    let ask = |s: &mut Session, corner: [i32; 3], clear: bool| {
        let r = run(s, CMD, json!({"feature": "Bore", "tool": tool(12.0)}));
        assert_eq!((&r["clear"], &r["collisions"]), (&json!(clear), &json!([])), "{corner:?}: {r}");
        let named: Vec<_> = r["unchecked"].as_array().into_iter().flatten().map(|u| (u["section"].as_str(), u["section_index"].as_u64())).collect();
        assert_eq!(named, if clear { vec![] } else { vec![(Some("holder"), Some(0))] }, "{corner:?}: {r}");
        r
    };
    for (corner, clear) in [([7, -5, 14], false), ([7, 7, 14], true), ([60, -5, 14], true)] {
        let mut part = crate::session();
        run(&mut part, "solid.box", json!({"corner": corner, "length": 3, "width": 10, "height": 5}));
        run(&mut part, "file.export", json!({"path": path}));
        let mut s = disc();
        run(&mut s, "file.insert_mesh", json!({"path": path}));
        ask(&mut s, corner, clear);

        let mut s = disc();
        let [x, y, z] = corner;
        run(&mut s, "sketch.create", json!({"plane": {"origin": [x, y, z], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Line"}));
        let curves = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["created"]["curves"].clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": curves, "distance": 5}));
        ask(&mut s, corner, clear);
    }
    // One that can't be checked does not end the answer for the others.
    let mut part = crate::session();
    run(&mut part, "solid.box", json!({"corner": [-10, -5, 14], "length": 3, "width": 10, "height": 5}));
    run(&mut part, "file.export", json!({"path": path}));
    let mut s = clamped();
    run(&mut s, "file.insert_mesh", json!({"path": path}));
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool": tool(12.0)}));
    assert_eq!((&r["collisions"][0]["body"], r["unchecked"].as_array().map(Vec::len)), (&json!("Rib"), Some(1)), "{r}");
    let r = run(&mut s, CMD, json!({"feature": "Bore"}));
    assert_eq!((&r["unchecked"][0]["section"], r["unchecked"].as_array().map(Vec::len)), (&Value::Null, Some(1)), "{r}");
    assert!(r["free"]["bands"].as_array().is_some_and(|b| b.iter().any(|b| b["body"] == "Rib")), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pair that can't be worked out is named with its reason, and the rest of the answer stands.
/// The kernel doesn't sweep a coil, so a coiled holder can't be checked against the rib; the 16 mm
/// shank under it, 6 mm above the tip, still meets the rib's top 9 mm above the hole.
#[test]
fn a_part_of_the_tool_that_cannot_be_swept_leaves_the_rest_of_the_answer() {
    let mut s = clamped();
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 6, "operation": "new", "body_name": "Drill"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 6], "radius": 8, "height": 6, "operation": "new", "body_name": "Neck"}));
    let coil =
        json!({"base": [0, 0, 12], "diameter": 16, "revolutions": 3, "height": 12, "section_size": 2, "operation": "new", "body_name": "Spring"});
    run(&mut s, "solid.coil", coil);
    let bodies = json!({"cutter": "Drill", "shank": "Neck", "holder": "Spring"});
    let r = run(&mut s, CMD, json!({"feature": "Bore", "tool_bodies": bodies, "sequence": ["Clamp"]}));
    assert_eq!((&r["clear"], r["collisions"].as_array().map(Vec::len)), (&json!(false), Some(1)), "{r}");
    assert_eq!((&r["collisions"][0]["body"], &r["collisions"][0]["tool_body"]), (&json!("Rib"), &json!("Neck")), "{r}");
    near("the shank", &r["collisions"][0]["depth_mm"], -9.0, 1e-3);
    let left: Vec<_> = r["unchecked"].as_array().into_iter().flatten().map(|u| (&u["body"], &u["section"], &u["tool_body"])).collect();
    assert_eq!(left, [(&json!("Rib"), &json!("holder"), &json!("Spring"))], "{r}");
    assert!(r["unchecked"][0]["reason"].as_str().is_some_and(|why| why.contains("could not be worked out")), "{r}");
    // Before the clamp goes in, the coil has nothing near it to be checked against.
    assert_eq!((&r["sequence"][0]["clear"], &r["sequence"][1]["clear"]), (&json!(true), &json!(false)), "{r}");
}

/// Only stopping the call ends it: then there is no answer at all, not one with gaps.
#[test]
fn a_stopped_call_gives_no_answer() {
    struct Stop;
    impl solidcraft_kernel::watch::Watch for Stop {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = clamped();
    for p in [json!({"feature": "Bore", "tool": tool(12.0)}), json!({"feature": "Bore"})] {
        let r = solidcraft_kernel::watch::watching(std::sync::Arc::new(Stop), || s.execute(CMD, &p));
        assert!(matches!(r, Err(crate::EngineError::Cancelled(_))), "{r:?}");
    }
}

#[test]
fn wrong_questions_are_refused_with_what_is_wrong() {
    let mut s = clamped();
    let bodies = json!({"cutter": "Rib"});
    for (p, why) in [
        (json!({}), "feature"),
        (json!({"feature": "Nope"}), "Nope"),
        (json!({"at": [3, 0, 2]}), "no round hole"),
        (json!({"feature": "Bore", "tool": tool(12.0), "tool_bodies": bodies}), "not both"),
        (json!({"feature": "Bore", "installed": ["Rib"], "not_installed": ["Rib"]}), "not both"),
        (json!({"feature": "Bore", "not_installed": ["Disc"]}), "drilled"),
        (json!({"feature": "Bore", "sequence": ["Disc"]}), "drilled"),
        (json!({"feature": "Bore", "targets": ["Rib"]}), "round hole"),
        (json!({"feature": "Bore", "tool_bodies": bodies}), "above the hole"),
        (json!({"feature": "Bore", "tool": tool(5.0)}), "stickout"),
        (json!({"feature": "Bore", "tool": {"cutter": {"length": 1, "point_angle_deg": 60}, "stickout": 20}}), "point"),
        (json!({"feature": "Bore", "tool": {"cutter": {"length": 0}, "stickout": 20}}), "above 0"),
        (json!({"feature": "Bore", "setup": [0, 0, 0]}), "zero"),
    ] {
        let said = refused(&mut s, p.clone());
        assert!(said.contains(why), "{p}: {said}");
    }
}

//! `inspect.installation_steps` (#44141): what holds the parts after each step, and what is in the
//! way of a part or its gripper. Every expected distance is worked out by hand from the boxes.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

const CMD: &str = "inspect.installation_steps";

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn check(s: &mut Session, p: Value) -> Value {
    run(s, CMD, p)
}

/// A component `name` that holds one box; its occurrence's id.
fn part(s: &mut Session, name: &str, size: [f64; 3], corner: [f64; 3]) -> u64 {
    run(s, "component.activate", json!({"component": "root"}));
    let made = run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name}));
    run(s, "component.activate", json!({"component": "root"}));
    made["occurrence"].as_u64().unwrap()
}

/// The box of the issue: 60 x 24 x 10 with its centre over the origin.
fn deck(s: &mut Session) {
    part(s, "Deck", [60.0, 24.0, 10.0], [-30.0, -12.0, 0.0]);
}

/// A foot 5 wide under the deck, y from -10 to 10.
fn foot(s: &mut Session, name: &str, x: f64) {
    part(s, name, [5.0, 20.0, 10.0], [x, -10.0, -10.0]);
}

/// A gate of two boxes with an opening 12 wide between them, and a bar 8 wide standing in it.
fn gate(s: &mut Session) {
    part(s, "Left", [24.0, 60.0, 4.0], [-30.0, -30.0, 0.0]);
    part(s, "Right", [24.0, 60.0, 4.0], [6.0, -30.0, 0.0]);
    part(s, "Bar", [8.0, 8.0, 40.0], [-4.0, -4.0, -20.0]);
}

/// Jaws 3 thick on both sides of the bar, from height `z` up 8.
fn jaws(z: f64) -> Value {
    json!([
        {"name": "left jaw", "min": [-7, -4, z], "max": [-4, 4, z + 8.0]},
        {"name": "right jaw", "min": [4, -4, z], "max": [7, 4, z + 8.0]}
    ])
}

fn close(v: &Value, expected: f64) -> bool {
    v.as_f64().is_some_and(|x| (x - expected).abs() < 1e-6)
}

/// The row of the group that holds the first occurrence of `part`.
fn group<'a>(step: &'a Value, part: &str) -> &'a Value {
    let name = json!(format!("{part}:1"));
    let found = step["groups"].as_array().and_then(|all| all.iter().find(|g| g["parts"].as_array().is_some_and(|p| p.contains(&name))));
    found.unwrap_or_else(|| panic!("{part} is not reported: {step}"))
}

fn stops(step: &Value) -> Vec<(String, String, String)> {
    let all = step["path"].as_array().unwrap().iter().flat_map(|p| p["stopped_by"].as_array().unwrap());
    let text = |v: &Value| v.as_str().unwrap().to_string();
    all.map(|b| (text(&b["moving"]), text(&b["body"]), text(&b["how"]))).collect()
}

/// The four contact points of the issue, given by hand: at x = -25 and 20 the deck stands with 10
/// mm to spare, at x = -25 and -5 it is 5 mm outside and falls.
#[test]
fn given_contacts_give_the_margins_of_the_issue_and_the_first_loose_step_counts() {
    let mut s = crate::session();
    deck(&mut s);
    let row = |x: f64| json!([[x, -10, 0], [x, 10, 0]]);
    let supports = json!([{"name": "back"}, {"name": "front"}, {"name": "near"}]);
    let contacts = json!([
        {"part": "Deck", "on": "back", "points": row(-25.0)},
        {"part": "Deck", "on": "front", "points": row(20.0)},
        {"part": "Deck", "on": "near", "points": row(-5.0)}
    ]);
    let held = check(
        &mut s,
        json!({"supports": supports, "contacts": contacts, "steps": [
            {"action": "place_support", "supports": ["back", "front"]},
            {"action": "install", "parts": ["Deck"]}
        ]}),
    );
    let on = group(&held["steps"][1], "Deck");
    assert_eq!((on["state"].as_str(), held["status"].as_str()), (Some("stands"), Some("ok")), "{held}");
    assert!(close(&on["margin_mm"], 10.0), "{on}");
    assert_eq!(on["rests_on"], json!(["back", "front"]));
    assert!(held["first_unsupported"].is_null() && held["first_blocked"].is_null());
    // By hand and without a way in, that is what stays unchecked.
    let left_out = held["steps"][1]["not_checked"].to_string();
    assert!(left_out.contains("no gripper is given") && left_out.contains("no `moves` are given"), "{left_out}");

    // The front support comes a step late. The end stands, and step 1 is still named.
    let late = check(
        &mut s,
        json!({"supports": supports, "contacts": contacts, "steps": [
            {"action": "place_support", "supports": ["back", "near"]},
            {"action": "install", "parts": ["Deck"]},
            {"action": "place_support", "supports": ["front"]}
        ]}),
    );
    let on = group(&late["steps"][1], "Deck");
    assert_eq!(on["state"], "falls", "{late}");
    assert!(close(&on["margin_mm"], -5.0), "{on}");
    assert_eq!(on["with_support"][0]["support"], "front");
    assert_eq!(on["with_support"][0]["state"], "stands");
    assert!(close(&on["with_support"][0]["margin_mm"], 10.0), "{on}");
    assert_eq!((&late["status"], &late["first_unsupported"]), (&json!("unsupported"), &json!(1)));
    assert_eq!(group(&late["steps"][2], "Deck")["state"], "stands");
    assert_eq!(late["steps"][2]["status"], "ok");
}

/// The same two margins read off the faces of feet under the deck.
#[test]
fn contacts_are_read_off_the_faces_that_lie_on_each_other() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Front", 15.0);
    foot(&mut s, "Near", -10.0);
    let all = json!([{"name": "back", "part": "Back"}, {"name": "front", "part": "Front"}, {"name": "near", "part": "Near"}]);
    for (other, state, margin) in [("front", "stands", 10.0), ("near", "falls", -5.0)] {
        let r = check(
            &mut s,
            json!({"supports": all, "steps": [
                {"action": "place_support", "supports": ["back", other]},
                {"action": "install", "parts": ["Deck"]}
            ]}),
        );
        let step = &r["steps"][1];
        let on = group(step, "Deck");
        assert_eq!(on["state"], state, "{r}");
        assert!(close(&on["margin_mm"], margin), "{on}");
        let gained = step["contacts_gained"].as_array().unwrap();
        assert_eq!(gained.len(), 2, "{step}");
        assert_eq!((&gained[0]["on"], &gained[0]["kind"]), (&json!("back"), &json!("flat")));
        assert_eq!((&gained[0]["min"], &gained[0]["max"]), (&json!([-25.0, -10.0, 0.0]), &json!([-20.0, 10.0, 0.0])));
        // The hand that put it there lets go.
        assert_eq!(step["contacts_lost"][0]["on"], "hand");
    }
}

/// A part that touches its neighbour's side keeps the margin its own feet give it.
#[test]
fn neighbours_side_by_side_have_their_own_margins() {
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "A", [10.0, 20.0, 10.0], [-10.0, 0.0, 0.0]);
    part(&mut s, "B", [16.0, 20.0, 10.0], [0.0, 0.0, 0.0]);
    let r = check(&mut s, json!({"fixed": ["Table"], "steps": [{"action": "install", "parts": ["A", "B"]}]}));
    assert_eq!(r["status"], "ok", "{r}");
    for (name, margin) in [("A", 5.0), ("B", 8.0)] {
        assert!(close(&group(&r["steps"][0], name)["margin_mm"], margin), "{r}");
    }
}

/// Letting go before the prop is there leaves the deck on one foot; after it, it stands.
#[test]
fn letting_go_too_early_is_told_apart_from_letting_go_on_the_support() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Front", 15.0);
    let ask = |s: &mut Session, prop_first: bool| {
        let mut steps = vec![json!({"action": "install", "parts": ["Deck"], "keep_hold": true})];
        let (prop, release) = (json!({"action": "place_support", "supports": ["prop"]}), json!({"action": "release", "parts": ["Deck"]}));
        steps.extend(if prop_first { [prop, release] } else { [release, prop] });
        check(s, json!({"fixed": ["Back"], "supports": [{"name": "prop", "part": "Front"}], "steps": steps}))
    };
    let early = ask(&mut s, false);
    // Held it is no loose part, whatever is under it.
    assert_eq!(early["steps"][0]["held"], json!([{"part": "Deck:1", "by": "hand"}]), "{early}");
    assert_eq!(early["steps"][0]["status"], "ok");
    let on = group(&early["steps"][1], "Deck");
    assert_eq!((&on["state"], &on["lost"], &on["rests_on"]), (&json!("falls"), &json!(["hand"]), &json!(["Back:1"])));
    assert!(close(&on["margin_mm"], -20.0), "{on}");
    assert_eq!(on["with_support"][0]["state"], "stands");
    assert_eq!(early["first_unsupported"], 1);
    let late = ask(&mut s, true);
    assert_eq!((&late["status"], &late["first_unsupported"]), (&json!("ok"), &Value::Null), "{late}");
    assert!(close(&group(&late["steps"][2], "Deck")["margin_mm"], 10.0));
}

/// Taking a foot away names it as what the deck lost.
#[test]
fn a_support_taken_away_is_named_as_lost() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Front", 15.0);
    part(&mut s, "Floor", [80.0, 40.0, 5.0], [-40.0, -20.0, -15.0]);
    let r = check(
        &mut s,
        json!({"fixed": ["Floor"], "steps": [
            {"action": "remove", "parts": ["Front"], "moves": [[60, 0, 0]]},
            {"action": "remove", "parts": ["Deck"], "moves": [[0, 0, 60]]}
        ]}),
    );
    assert_eq!(r["start"], json!([]), "{r}");
    let on = group(&r["steps"][0], "Deck");
    assert_eq!((&on["state"], &on["lost"]), (&json!("falls"), &json!(["Front:1"])));
    assert!(close(&on["margin_mm"], -20.0), "{on}");
    let lost: Vec<&Value> = r["steps"][0]["contacts_lost"].as_array().unwrap().iter().map(|c| &c["on"]).collect();
    assert!(lost.contains(&&json!("Floor:1")) && r["steps"][0]["contacts_lost"].to_string().contains("Deck"), "{r}");
    // Without the deck the foot that is left stands, and nothing was in the way.
    assert_eq!((&r["steps"][1]["status"], &r["first_blocked"]), (&json!("ok"), &Value::Null));
    assert_eq!(r["steps"][1]["installed"], json!(["Back:1"]));
}

/// The bar passes the opening and the jaws on it don't: they are named, the bar is not. Held
/// above the gate, the same jaws pass.
#[test]
fn jaws_that_do_not_pass_an_opening_are_named_and_not_the_bar() {
    let mut s = crate::session();
    gate(&mut s);
    let ask = |s: &mut Session, grip: Value| {
        check(
            s,
            json!({"fixed": ["Left", "Right"], "steps": [
                {"action": "install", "parts": ["Bar"], "moves": [[0, 0, -60]], "keep_hold": true, "grip": grip}
            ]}),
        )
    };
    let bare = ask(&mut s, Value::Null);
    assert_eq!((&bare["status"], &bare["first_blocked"]), (&json!("ok"), &Value::Null), "{bare}");

    let low = ask(&mut s, json!({"jaws": jaws(-18.0)}));
    assert_eq!((&low["status"], &low["first_blocked"]), (&json!("blocked"), &json!(0)), "{low}");
    let mut found = stops(&low["steps"][0]);
    found.sort();
    found.dedup();
    let hit = |jaw: &str, body: &str| (jaw.to_string(), body.to_string(), "overlaps".to_string());
    assert_eq!(found, [hit("left jaw", "Left"), hit("right jaw", "Right")], "{low}");
    let held = low["steps"][0]["held"].clone();
    assert_eq!(held, json!([{"part": "Bar:1", "by": "gripper"}]));

    let high = ask(&mut s, json!({"jaws": jaws(8.0)}));
    assert_eq!(high["status"], "ok", "{high}");
    let on: Vec<&Value> = high["steps"][0]["contacts_gained"].as_array().unwrap().iter().map(|c| &c["on"]).collect();
    assert_eq!(on, [&json!("left jaw"), &json!("right jaw")]);
}

/// A bar 8 wide passes the 12 mm opening, one 13 wide doesn't, by hand or by gripper.
#[test]
fn a_part_too_wide_for_the_opening_is_named_itself() {
    let mut s = crate::session();
    part(&mut s, "Left", [24.0, 60.0, 4.0], [-30.0, -30.0, 0.0]);
    part(&mut s, "Right", [24.0, 60.0, 4.0], [6.0, -30.0, 0.0]);
    part(&mut s, "Bar", [13.0, 8.0, 10.0], [-6.5, -4.0, -30.0]);
    let r = check(
        &mut s,
        json!({"fixed": ["Left", "Right"], "steps": [{"action": "install", "parts": ["Bar"], "moves": [[0, 0, -60]], "keep_hold": true}]}),
    );
    assert_eq!(r["steps"][0]["path"][0]["phase"], "carry", "{r}");
    let hit = |body: &str| ("Bar".to_string(), body.to_string(), "overlaps".to_string());
    assert_eq!(stops(&r["steps"][0]), [hit("Left"), hit("Right")]);
    assert_eq!(r["steps"][0]["path"][0]["stopped_by"][0]["gripper"], false);
}

/// The jaws may touch only the parts they hold, need room to open, and have to be clear of them
/// on the way back once they have opened.
#[test]
fn jaws_touch_only_what_they_hold_and_need_room_to_open() {
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "Block", [10.0, 10.0, 10.0], [-5.0, -5.0, 0.0]);
    part(&mut s, "Wall", [4.0, 40.0, 30.0], [10.0, -20.0, 0.0]);
    let ask = |s: &mut Session, thick: f64, open: f64, back: Value| {
        let side = |x: f64, open: f64, name: &str| json!({"name": name, "min": [x, -3, 4], "max": [x + thick, 3, 20], "open": [open, 0, 0]});
        let grip = json!({"jaws": [side(-5.0 - thick, -open, "west"), side(5.0, open, "east")], "approach": [[0, 0, -40]], "withdraw": [back]});
        check(s, json!({"fixed": ["Table", "Wall"], "steps": [{"action": "install", "parts": ["Block"], "moves": [[0, 0, -50]], "grip": grip}]}))
    };
    let up = json!([0, 0, 40]);
    // 3 thick and 1 to open: 1 mm short of the wall, and up it goes clear.
    let fits = ask(&mut s, 3.0, 1.0, up.clone());
    assert_eq!(fits["status"], "ok", "{fits}");
    let phases: Vec<&Value> = fits["steps"][0]["path"].as_array().unwrap().iter().map(|p| &p["phase"]).collect();
    assert_eq!(phases, ["approach", "grip", "carry", "release", "withdraw"].map(|p| json!(p)).iter().collect::<Vec<_>>());
    assert_eq!(fits["steps"][0]["not_checked"], json!([]));
    // 3 to open runs the east jaw into the wall as it lets go and as it leaves.
    let tight = ask(&mut s, 3.0, 3.0, up.clone());
    let hit = |how: &str| ("east".to_string(), "Wall".to_string(), how.to_string());
    let at = |r: &Value, phase: &str| -> Vec<(String, String, String)> {
        let path: Vec<Value> = r["steps"][0]["path"].as_array().unwrap().iter().filter(|p| p["phase"] == phase).cloned().collect();
        stops(&json!({"path": path}))
    };
    assert_eq!((at(&tight, "release"), at(&tight, "carry")), (vec![hit("overlaps")], Vec::new()), "{tight}");
    // 5 thick it lies on the wall while it carries: no contact there is allowed.
    let flush = ask(&mut s, 5.0, 0.5, up);
    assert_eq!(at(&flush, "carry"), [hit("touches")], "{flush}");
    // Going back through the block it runs into what it held.
    let through = ask(&mut s, 3.0, 1.0, json!([-30, 0, 0]));
    assert_eq!(at(&through, "withdraw"), [("east".to_string(), "Block".to_string(), "overlaps".to_string())], "{through}");
}

/// A gripper that doesn't touch the part holds nothing, and a jaw in the part is no grip.
#[test]
fn a_grip_beside_or_inside_the_part_is_no_grip() {
    let mut s = crate::session();
    gate(&mut s);
    let ask = |s: &mut Session, min: [f64; 3], max: [f64; 3]| {
        check(s, json!({"fixed": ["Left", "Right"], "steps": [{"action": "hold", "parts": ["Bar"], "grip": {"jaws": [{"min": min, "max": max}]}}]}))["steps"][0].clone()
    };
    let beside = ask(&mut s, [5.0, -4.0, 10.0], [8.0, 4.0, 18.0]);
    assert_eq!(beside["status"], "unresolved", "{beside}");
    assert!(beside["reasons"].to_string().contains("touches none of the parts"));
    let inside = ask(&mut s, [3.0, -4.0, 10.0], [8.0, 4.0, 18.0]);
    assert_eq!(stops(&inside), [("jaw 1".to_string(), "Bar".to_string(), "overlaps".to_string())], "{inside}");
}

/// Another grip or order gives the steps it changes another basis, and the ones it leaves alone
/// the same.
#[test]
fn another_grip_or_order_invalidates_the_checks_it_touches() {
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "A", [10.0, 10.0, 10.0], [-40.0, 0.0, 0.0]);
    part(&mut s, "B", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    part(&mut s, "C", [10.0, 10.0, 10.0], [30.0, 0.0, 0.0]);
    let step = |name: &str, x: f64, reach: f64| json!({"action": "install", "parts": [name], "moves": [[0, 0, -50]], "grip": {"jaws": [{"min": [x, 0, 10], "max": [x + 10.0, 10, 10.0 + reach]}]}});
    let (a, b, c) = (step("A", -40.0, 5.0), step("B", 0.0, 5.0), step("C", 30.0, 5.0));
    let bases = |r: &Value| -> Value { r["steps"].as_array().unwrap().iter().map(|x| x["basis"].clone()).collect() };
    let ask = |s: &mut Session, steps: [&Value; 3], previous: Value| check(s, json!({"fixed": ["Table"], "steps": steps, "previous": previous}));
    let first = ask(&mut s, [&a, &b, &c], Value::Null);
    assert_eq!(first["status"], "ok", "{first}");
    let known = bases(&first);
    assert!(known.as_array().unwrap().iter().all(Value::is_string), "{known}");
    // The same call again, and with a name only: every check holds.
    let mut named = a.clone();
    named["name"] = json!("The first one");
    assert_eq!(ask(&mut s, [&named, &b, &c], known.clone())["previous"], json!({"still_valid": [0, 1, 2], "invalidated": []}));
    // Another grip on B: B's own check, and none of the others, since it lets go of B.
    let other = step("B", 0.0, 6.0);
    assert_eq!(ask(&mut s, [&a, &other, &c], known.clone())["previous"], json!({"still_valid": [0, 2], "invalidated": [1]}));
    // B before A: both are done among other parts, C among the same ones.
    assert_eq!(ask(&mut s, [&b, &a, &c], known.clone())["previous"], json!({"still_valid": [2], "invalidated": [0, 1]}));
    // B moved in the design: what it is checked with has changed, from its own step on.
    run(&mut s, "occurrence.move", json!({"occurrence": "B", "translate": [0, 5, 0]}));
    assert_eq!(ask(&mut s, [&a, &b, &c], known)["previous"], json!({"still_valid": [0], "invalidated": [1, 2]}));
}

/// Parts put in one after the other are one piece only once they are fastened: a bracket on a
/// wall falls until then, and the reply names the wall it is to be joined to.
#[test]
fn a_rigid_joint_holds_only_from_the_step_that_fastens_it() {
    let mut s = crate::session();
    let wall = part(&mut s, "Wall", [10.0, 40.0, 60.0], [0.0, -20.0, 0.0]);
    let bracket = part(&mut s, "Bracket", [30.0, 20.0, 5.0], [10.0, -10.0, 30.0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": wall, "b": bracket, "name": "Bolted"}));
    let r = check(
        &mut s,
        json!({"fixed": ["Wall"], "steps": [
            {"action": "install", "parts": ["Bracket"]},
            {"action": "fasten", "parts": ["Wall", "Bracket"]},
            {"action": "unfasten", "parts": ["Bracket"]}
        ]}),
    );
    let on = group(&r["steps"][0], "Bracket");
    assert_eq!((&on["state"], &on["not_fastened_to"]), (&json!("falls"), &json!(["Wall:1"])), "{r}");
    // Bolted to a fixture it is no group of its own any more.
    assert_eq!((&r["steps"][1]["status"], &r["steps"][1]["groups"]), (&json!("ok"), &json!([])));
    assert_eq!(group(&r["steps"][2], "Bracket")["state"], "falls");
    assert_eq!(r["first_unsupported"], 0);
}

/// Joined parts at the start are one piece, and one taken out leaves the others.
#[test]
fn what_the_design_holds_together_stands_as_one_from_the_start() {
    let mut s = crate::session();
    part(&mut s, "Table", [40.0, 40.0, 5.0], [-20.0, -20.0, -5.0]);
    // An arm out past the table's edge, and a weight on its other end that keeps it down.
    let arm = part(&mut s, "Arm", [84.0, 10.0, 5.0], [-20.0, -5.0, 0.0]);
    let weight = part(&mut s, "Weight", [20.0, 20.0, 40.0], [-20.0, -10.0, 5.0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": arm, "b": weight, "name": "Bolted"}));
    let r = check(
        &mut s,
        json!({"fixed": ["Table"], "steps": [
            {"action": "unfasten", "parts": ["Weight"]},
            {"action": "remove", "parts": ["Weight"], "moves": [[0, 0, 50]]}
        ]}),
    );
    // Arm 4200 mm3 at x = 22, weight 16000 mm3 at x = -10: together at x = -3.3, over the 10 mm
    // wide strip the arm lies on.
    assert_eq!(r["start"], json!([]), "{r}");
    let loose = group(&r["steps"][0], "Arm");
    assert_eq!((&loose["state"], &loose["carries"]), (&json!("stands"), &json!(["Weight:1"])));
    assert!(close(&loose["margin_mm"], 5.0), "{loose}");
    // Alone the arm's centre is 2 mm past the table's edge.
    let alone = group(&r["steps"][1], "Arm");
    assert!(close(&alone["margin_mm"], -2.0), "{alone}");
    assert_eq!((&alone["state"], &alone["lost"]), (&json!("falls"), &json!(["Weight:1"])));
}

/// Loose parts are told from ones that tip, and a round bar on a table from both: what a line
/// contact bears isn't worked out, so it is undecided and never said to hold.
#[test]
fn free_parts_and_contacts_that_are_not_flat_are_told_apart() {
    let mut s = crate::session();
    part(&mut s, "Table", [40.0, 40.0, 5.0], [-20.0, -20.0, -5.0]);
    part(&mut s, "Cloud", [5.0, 5.0, 5.0], [0.0, 0.0, 50.0]);
    run(&mut s, "component.create", json!({"name": "Roller", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [-10, 0, 5], "axis": [1, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r =
        check(&mut s, json!({"fixed": ["Table"], "steps": [{"action": "install", "parts": ["Cloud"]}, {"action": "install", "parts": ["Roller"]}]}));
    assert_eq!(group(&r["steps"][0], "Cloud")["state"], "free", "{r}");
    assert_eq!(r["first_unsupported"], 0);
    let roller = group(&r["steps"][1], "Roller");
    assert_eq!(roller["state"], "unresolved", "{roller}");
    assert!(roller["why"].to_string().contains("not flat"), "{roller}");
    assert_eq!(r["first_unresolved"], 1);
    assert_eq!(r["steps"][1]["contacts_gained"][0]["kind"], "other");
}

/// A mesh far from the way changes nothing. In the way it is listed with the part or the jaw that
/// reaches it, the step is undecided, and the steps after it are still checked.
#[test]
fn a_mesh_counts_only_where_a_part_or_the_gripper_reaches_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-installation-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("lump.stl");
    let mut lump = crate::session();
    run(&mut lump, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 40]}));
    run(&mut lump, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "Far", [10.0, 10.0, 10.0], [-40.0, 0.0, 0.0]);
    part(&mut s, "Under", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    let lump = run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}))["occurrence"].clone();
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");
    let ask = |s: &mut Session, steps: Value| check(s, json!({"fixed": ["Table", lump], "steps": steps}));
    let down = json!([[0, 0, -80]]);
    let far = ask(&mut s, json!([{"action": "install", "parts": ["Far"], "moves": down}]));
    assert_eq!(far["steps"][0]["unchecked"], json!([]), "{far}");
    assert_eq!(far["steps"][0]["status"], "ok");
    let r = ask(&mut s, json!([{"action": "install", "parts": ["Under"], "moves": down}, {"action": "install", "parts": ["Far"], "moves": down}]));
    let row = &r["steps"][0]["unchecked"];
    assert_eq!(row.as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!((&row[0]["a"], &row[0]["b"], &row[0]["phase"]), (&json!("Under"), &json!(mesh), &json!("carry")));
    assert_eq!((&r["steps"][0]["status"], &r["steps"][1]["status"]), (&json!("unresolved"), &json!("ok")));
    assert_eq!(r["first_unresolved"], 0);
    // A jaw that reaches up beside the far part to the mesh.
    let jaw = json!({"name": "long jaw", "min": [-30, 0, 5], "max": [5, 5, 8]});
    let r = ask(&mut s, json!([{"action": "install", "parts": ["Far"], "moves": down, "grip": {"jaws": [jaw]}}]));
    assert!(r["steps"][0]["unchecked"].as_array().unwrap().iter().any(|u| u["a"] == "long jaw" && u["b"] == json!(mesh)), "{r}");
}

/// An open surface holds no volume to run into: listed where the way reaches it, not where it
/// doesn't.
#[test]
fn an_open_surface_counts_only_in_the_way() {
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "Far", [10.0, 10.0, 10.0], [-40.0, 0.0, 0.0]);
    part(&mut s, "Under", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["name"].clone();
    let line = run(&mut s, "sketch.line", json!({"points": [[-5, 5], [15, 5]]}))["created"]["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": sketch, "curves": line, "distance": 40, "body_name": "Curtain"}));
    let one = |s: &mut Session, name: &str| {
        let r = check(s, json!({"fixed": ["Table"], "steps": [{"action": "install", "parts": [name], "moves": [[0, 0, -80]]}]}));
        r["steps"][0]["unchecked"].clone()
    };
    assert_eq!(one(&mut s, "Far"), json!([]));
    let met = one(&mut s, "Under");
    assert_eq!((met[0]["a"].as_str(), met[0]["b"].as_str()), (Some("Under"), Some("Curtain")), "{met}");
    assert!(met[0]["why"].as_str().is_some_and(|w| w.contains("open")));
}

/// A part of one copy of a subassembly is checked there and not in the other copy.
#[test]
fn a_nested_copy_is_named_by_its_path() {
    let mut s = crate::session();
    part(&mut s, "Table", [200.0, 200.0, 5.0], [-100.0, -100.0, -5.0]);
    let unit = run(&mut s, "component.create", json!({"name": "Unit", "grounded": false}))["occurrence"].clone();
    let pin = run(&mut s, "component.create", json!({"name": "Pin", "grounded": false}))["occurrence"].clone();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": unit, "translate": [0, 50, 3]}))["occurrence"].clone();
    let twice = s.execute(CMD, &json!({"steps": [{"action": "hold", "parts": [pin]}]})).unwrap_err().to_string();
    assert!(twice.contains("placed more than once"), "{twice}");
    // The first copy's pin stands on the table, the other's is 3 mm above it.
    for (outer, state) in [(unit, None), (copy, Some("free"))] {
        let r = check(&mut s, json!({"fixed": ["Table"], "steps": [{"action": "install", "parts": [[outer, pin]]}]}));
        let on = r["steps"][0]["groups"].as_array().unwrap().iter().find(|g| g["parts"] == r["steps"][0]["parts"]).cloned();
        let on = on.unwrap_or_else(|| panic!("the pin is not reported: {r}"));
        assert_eq!(on["state"], state.unwrap_or("stands"), "{r}");
    }
}

/// A round bar on the deck: its weight goes into the deck, and how is not worked out, so the deck
/// is undecided as well. With the bar's contact given both are told.
#[test]
fn a_part_under_an_undecided_one_is_undecided_too() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Front", 15.0);
    run(&mut s, "component.create", json!({"name": "Roller", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [-10, 0, 15], "axis": [1, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let ask = |s: &mut Session, contacts: Value| {
        check(
            s,
            json!({"fixed": ["Back", "Front"], "contacts": contacts, "steps": [{"action": "install", "parts": ["Deck"]}, {"action": "install", "parts": ["Roller"]}]}),
        )
    };
    let r = ask(&mut s, json!([]));
    assert!(close(&group(&r["steps"][0], "Deck")["margin_mm"], 10.0), "{r}");
    let under = group(&r["steps"][1], "Deck");
    assert_eq!((&under["state"], &under["margin_mm"]), (&json!("unresolved"), &Value::Null), "{r}");
    assert!(under["why"].to_string().contains("Roller:1, which is undecided"), "{under}");
    assert_eq!((&r["status"], &r["first_unresolved"], &r["first_unsupported"]), (&json!("unresolved"), &json!(1), &Value::Null));
    // Resting on three points that keep it from rolling, 2 mm to each side.
    let points = json!([[-10, -2, 10], [-10, 2, 10], [10, 0, 10]]);
    let r = ask(&mut s, json!([{"part": "Roller", "on": "Deck", "points": points}]));
    assert_eq!((&r["status"], &group(&r["steps"][1], "Roller")["state"]), (&json!("ok"), &json!("stands")), "{r}");
    assert_eq!(group(&r["steps"][1], "Deck")["carries"], json!(["Roller:1"]));
}

/// A block on a slope would need friction, and a flap needs its hinge: neither is worked out, so
/// neither is said to hold or to fall.
#[test]
fn friction_and_moving_joints_are_undecided() {
    let mut s = crate::session();
    let slope = part(&mut s, "Slope", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    let block = part(&mut s, "Block", [20.0, 20.0, 5.0], [-10.0, -10.0, 0.0]);
    for id in [slope, block] {
        run(&mut s, "occurrence.move", json!({"occurrence": id, "axis": [0, 1, 0], "angle": "10 deg"}));
    }
    let r = check(&mut s, json!({"fixed": ["Slope"], "steps": [{"action": "install", "parts": ["Block"]}]}));
    let on = group(&r["steps"][0], "Block");
    assert_eq!((&on["state"], &r["steps"][0]["status"]), (&json!("unresolved"), &json!("unresolved")), "{r}");
    assert!(on["why"].to_string().contains("friction"), "{on}");

    let mut s = crate::session();
    let wall = part(&mut s, "Wall", [10.0, 40.0, 60.0], [0.0, -20.0, 0.0]);
    let flap = part(&mut s, "Flap", [30.0, 20.0, 5.0], [10.0, -10.0, 30.0]);
    let other = part(&mut s, "Other", [5.0, 5.0, 5.0], [100.0, 0.0, 0.0]);
    run(&mut s, "joint.as_built", json!({"type": "revolute", "a": wall, "b": flap, "name": "Hinge"}));
    let r = check(&mut s, json!({"fixed": [wall, other], "steps": [{"action": "hold", "parts": [flap]}, {"action": "release", "parts": [flap]}]}));
    let on = group(&r["steps"][1], "Flap");
    assert_eq!(on["state"], "unresolved", "{r}");
    assert!(on["why"].to_string().contains("`Hinge`"), "{on}");
}

/// A press fit overlaps where it sits: that is no collision on the way, and no clear way either.
#[test]
fn an_overlap_at_the_seat_is_left_open() {
    let mut s = crate::session();
    part(&mut s, "Left", [24.0, 60.0, 4.0], [-30.0, -30.0, 0.0]);
    part(&mut s, "Right", [24.0, 60.0, 4.0], [6.0, -30.0, 0.0]);
    part(&mut s, "Plug", [12.2, 8.0, 4.0], [-6.1, -4.0, 0.0]);
    let r = check(
        &mut s,
        json!({"fixed": ["Left", "Right"], "steps": [{"action": "install", "parts": ["Plug"], "moves": [[0, 0, -30]], "keep_hold": true}]}),
    );
    let step = &r["steps"][0];
    assert_eq!((stops(step), &step["status"]), (Vec::new(), &json!("unresolved")), "{r}");
    let open: Vec<&Value> = step["unchecked"].as_array().unwrap().iter().map(|u| &u["b"]).collect();
    assert_eq!(open, [&json!("Left"), &json!("Right")]);
    assert!(step["unchecked"][0]["why"].as_str().is_some_and(|w| w.contains("overlap where the part sits")));
}

/// A gripper made of a part of the design that holds on is in the way of the next part, and
/// letting go checks how it opens and leaves.
#[test]
fn a_gripper_that_holds_on_is_in_the_way_until_it_lets_go() {
    let mut s = crate::session();
    part(&mut s, "Table", [200.0, 200.0, 5.0], [-100.0, -100.0, -5.0]);
    part(&mut s, "Block", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    part(&mut s, "Next", [10.0, 10.0, 10.0], [15.0, 0.0, 0.0]);
    part(&mut s, "Tool", [8.0, 6.0, 30.0], [10.0, 2.0, 4.0]);
    let grip = json!({"jaws": [{"part": "Tool", "open": [1, 0, 0]}], "withdraw": [[0, 0, 60]]});
    let hold = json!({"action": "install", "parts": ["Block"], "keep_hold": true, "grip": grip});
    let next = json!({"action": "install", "parts": ["Next"], "moves": [[0, 0, -40]]});
    let release = json!({"action": "release", "parts": ["Block"]});
    let ask = |s: &mut Session, steps: [&Value; 3]| check(s, json!({"fixed": ["Table"], "steps": steps}));
    let hit = |a: &str, b: &str| (a.to_string(), b.to_string(), "overlaps".to_string());
    // Tool 10 to 18, the next part from 15.
    let r = ask(&mut s, [&hold, &next, &release]);
    assert_eq!(r["parts"][3]["at_start"], "gripper", "{r}");
    assert_eq!((stops(&r["steps"][1]), &r["first_blocked"]), (vec![hit("Next", "Tool")], &json!(1)), "{r}");
    // Letting go first clears it, and the tool's own way is checked at that step.
    let r = ask(&mut s, [&hold, &release, &next]);
    assert_eq!((&r["status"], &r["first_blocked"]), (&json!("ok"), &Value::Null), "{r}");
    let phases: Vec<&str> = r["steps"][1]["path"].as_array().unwrap().iter().map(|p| p["phase"].as_str().unwrap()).collect();
    assert_eq!(phases, ["release", "withdraw"]);
    assert_eq!(r["steps"][1]["contacts_lost"], json!([{"part": "Block:1", "on": "Tool", "kind": "hold"}]));
}

/// A gripper that holds the parts already carries them out: its jaws go with them, need the room
/// they need, and let go outside. What it held before and has left is not in its way.
#[test]
fn the_gripper_that_holds_a_part_takes_it_out() {
    let mut s = crate::session();
    gate(&mut s);
    let hold = |z: f64| json!({"action": "hold", "parts": ["Bar"], "grip": {"jaws": jaws(z), "withdraw": [[0, 0, 40]]}});
    let remove = json!({"action": "remove", "parts": ["Bar"], "moves": [[0, 0, 60]]});
    let ask = |s: &mut Session, steps: Value| check(s, json!({"fixed": ["Left", "Right"], "steps": steps}));
    // Held above the gate it comes out, jaws and all.
    let high = ask(&mut s, json!([hold(8.0), remove]));
    assert_eq!(high["status"], "ok", "{high}");
    let phases: Vec<&str> = high["steps"][1]["path"].as_array().unwrap().iter().map(|p| p["phase"].as_str().unwrap()).collect();
    assert_eq!(phases, ["carry", "withdraw"]);
    assert_eq!(high["steps"][1]["contacts_lost"].as_array().map(Vec::len), Some(2), "{high}");
    // Held below, the jaws don't pass.
    let low = ask(&mut s, json!([hold(-18.0), remove]));
    let mut found: Vec<String> = stops(&low["steps"][1]).into_iter().map(|(jaw, body, _)| format!("{jaw} {body}")).collect();
    found.sort();
    assert_eq!((found, &low["first_blocked"]), (vec!["left jaw Left".to_string(), "right jaw Right".to_string()], &json!(1)), "{low}");

    // Two blocks in one gripper: the first is taken by hand, then the gripper lets go of the
    // other and leaves through where the first one was.
    let mut s = crate::session();
    part(&mut s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    part(&mut s, "A", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]);
    part(&mut s, "B", [10.0, 10.0, 10.0], [13.0, 0.0, 0.0]);
    let pad = json!({"min": [10, 2, 3], "max": [13, 8, 9]});
    let steps = json!([
        {"action": "hold", "parts": ["A", "B"], "grip": {"jaws": [pad], "withdraw": [[-30, 0, 0]]}},
        {"action": "remove", "parts": ["A"], "moves": [[0, 0, 40]]},
        {"action": "release", "parts": ["B"]}
    ]);
    let r = check(&mut s, json!({"fixed": ["Table"], "steps": steps}));
    assert_eq!((&r["first_blocked"], &r["status"]), (&Value::Null, &json!("ok")), "{r}");
    let let_go = |step: usize, part: &str| {
        r["steps"][step]["contacts_lost"].as_array().unwrap().contains(&json!({"part": part, "on": "jaw 1", "kind": "hold"}))
    };
    assert_eq!([let_go(1, "A:1"), let_go(1, "B:1"), let_go(2, "B:1")], [true, false, true], "{r}");
}

/// The phases a step's path has, in order.
fn phases(step: &Value) -> Vec<&str> {
    step["path"].as_array().unwrap().iter().map(|p| p["phase"].as_str().unwrap()).collect()
}

/// Two blocks on a table, A from x = 0 and B from x = 13, both 10 wide.
fn two_blocks(s: &mut Session) -> [u64; 2] {
    part(s, "Table", [100.0, 100.0, 5.0], [-50.0, -50.0, -5.0]);
    [part(s, "A", [10.0, 10.0, 10.0], [0.0, 0.0, 0.0]), part(s, "B", [10.0, 10.0, 10.0], [13.0, 0.0, 0.0])]
}

/// A jaw on A alone holds B only once the two are joined.
#[test]
fn every_part_a_gripper_holds_has_to_touch_it() {
    let mut s = crate::session();
    let [a, b] = two_blocks(&mut s);
    let ask = |s: &mut Session, jaw: Value| {
        check(s, json!({"fixed": ["Table"], "steps": [{"action": "hold", "parts": ["A", "B"], "grip": {"jaws": [jaw]}}]}))
    };
    let on_a = json!({"min": [-3, 2, 3], "max": [0, 8, 9]});
    let r = ask(&mut s, on_a.clone());
    assert_eq!((&r["steps"][0]["status"], &r["first_unresolved"]), (&json!("unresolved"), &json!(0)), "{r}");
    assert!(r["steps"][0]["reasons"].to_string().contains("the gripper does not touch B:1"), "{r}");
    assert_eq!(ask(&mut s, json!({"min": [10, 2, 3], "max": [13, 8, 9]}))["status"], "ok");
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": a, "b": b, "name": "Bolted"}));
    assert_eq!(ask(&mut s, on_a)["status"], "ok");
}

/// A jaw that touches nothing it is to hold and runs into the table: blocked, and undecided too.
#[test]
fn a_blocked_step_can_be_the_first_undecided_one() {
    let mut s = crate::session();
    two_blocks(&mut s);
    let jaw = json!({"min": [-4, 2, -2], "max": [-1, 8, 9]});
    let r = check(&mut s, json!({"fixed": ["Table"], "steps": [{"action": "hold", "parts": ["A"], "grip": {"jaws": [jaw]}}]}));
    assert_eq!([&r["status"], &r["first_blocked"], &r["first_unresolved"]], [&json!("blocked"), &json!(0), &json!(0)], "{r}");
}

/// While one gripper comes or goes the others are in its way, until they have gone themselves.
#[test]
fn grippers_are_in_each_others_way() {
    let mut s = crate::session();
    two_blocks(&mut s);
    // One jaw west of A that reaches past it to y = -6, and one south of it that comes and goes
    // along x between y = -3 and 0.
    let hold = json!({"action": "hold", "parts": ["A"], "grip": {"jaws": [{"name": "west", "min": [-3, -6, 3], "max": [0, 8, 9]}], "withdraw": [[-30, 0, 0]]}});
    let south = |way: &str, by: Value| {
        let mut grip = json!({"jaws": [{"name": "south", "min": [2, -3, 3], "max": [8, 0, 9]}]});
        grip[way] = json!([by]);
        json!({"action": "remove", "parts": ["A"], "moves": [[0, 0, 50]], "grip": grip})
    };
    let hit = [("south".to_string(), "west".to_string(), "overlaps".to_string())];
    let mut ask = |steps: Value| check(&mut s, json!({"fixed": ["Table"], "steps": steps}));
    for (way, from_the_west, clear) in [("approach", [30, 0, 0], [0, 30, 0]), ("withdraw", [-30, 0, 0], [0, -30, 0])] {
        let r = ask(json!([hold, south(way, json!(from_the_west))]));
        assert_eq!(stops(&r["steps"][1]), hit, "{r}");
        let r = ask(json!([hold, south(way, json!(clear))]));
        assert_eq!((stops(&r["steps"][1]), &r["first_blocked"]), (Vec::new(), &Value::Null), "{r}");
    }
    // Let go in one step the first to have taken hold goes first. The one at B leaves through
    // where the one at A was.
    let grip = |name: &str, x: f64, way: Value| json!({"jaws": [{"name": name, "min": [x, 2, 3], "max": [x + 2.0, 8, 9]}], "withdraw": way});
    let at_a = json!({"action": "hold", "parts": ["A"], "grip": grip("at A", -2.0, json!([[0, 0, 40]]))});
    let at_b = json!({"action": "hold", "parts": ["B"], "grip": grip("at B", 23.0, json!([[0, 0, 12], [-26, 0, 0], [0, 0, -8]]))});
    let both = json!({"action": "release", "parts": ["A", "B"]});
    let r = ask(json!([at_a, at_b, both]));
    assert_eq!((stops(&r["steps"][2]), &r["status"]), (Vec::new(), &json!("ok")), "{r}");
    let r = ask(json!([at_b, at_a, both]));
    assert_eq!(stops(&r["steps"][2]), [("at B".to_string(), "at A".to_string(), "overlaps".to_string())], "{r}");
}

/// A gripper lets go when the last part it holds itself is let go of, whoever holds the others
/// by then.
#[test]
fn a_gripper_goes_with_the_last_part_it_holds_itself() {
    let mut s = crate::session();
    two_blocks(&mut s);
    let steps = json!([
        {"action": "hold", "parts": ["A", "B"], "grip": pad()},
        {"action": "release", "parts": ["A"]},
        {"action": "hold", "parts": ["A"]},
        {"action": "release", "parts": ["B"]}
    ]);
    let r = check(&mut s, json!({"fixed": ["Table"], "steps": steps}));
    assert_eq!((phases(&r["steps"][1]), phases(&r["steps"][3])), (Vec::new(), vec!["withdraw"]), "{r}");
    assert_eq!(r["steps"][3]["held"], json!([{"part": "A:1", "by": "hand"}]));
}

/// Letting go of only some of a gripper's parts opens it in a way the call doesn't say.
#[test]
fn letting_go_of_some_of_the_parts_is_named_as_not_checked() {
    let mut s = crate::session();
    two_blocks(&mut s);
    let hold = json!({"action": "hold", "parts": ["A", "B"], "grip": pad()});
    for action in ["release", "remove"] {
        let r = check(&mut s, json!({"fixed": ["Table"], "steps": [hold, {"action": action, "parts": ["A"]}]}));
        let open = r["steps"][1]["not_checked"].to_string();
        assert!(open.contains("letting go of A:1: it still holds B:1"), "{r}");
    }
}

/// A pad between the two blocks that touches both.
fn pad() -> Value {
    json!({"jaws": [{"min": [10, 2, 3], "max": [13, 8, 9]}], "withdraw": [[0, 0, 40]]})
}

/// A grain 1 mm wide runs into a post 1 mm thick however far it goes, and sliding all the way on
/// a table is no collision, level or tilted.
#[test]
fn a_long_way_hides_no_small_overlap() {
    for tilt in [0.0_f64, 10.0] {
        let mut s = crate::session();
        let table = part(&mut s, "Table", [2200.0, 20.0, 5.0], [-2100.0, -10.0, -5.0]);
        let post = part(&mut s, "Post", [1.0, 4.0, 4.0], [-1000.0, -2.0, 0.0]);
        let grain = part(&mut s, "Grain", [1.0, 1.0, 1.0], [0.0, 0.0, 0.0]);
        if tilt > 0.0 {
            for id in [table, post, grain] {
                run(&mut s, "occurrence.move", json!({"occurrence": id, "axis": [0, 1, 0], "angle": format!("{tilt} deg")}));
            }
        }
        let (sin, cos) = cad_geom::det::sin_cos(tilt.to_radians());
        let mut way = |far: f64| {
            let step = json!({"action": "install", "parts": ["Grain"], "moves": [[far * cos, 0, -far * sin]], "keep_hold": true});
            check(&mut s, json!({"fixed": ["Table", "Post"], "steps": [step]}))["steps"][0].clone()
        };
        let far = way(2000.0);
        assert_eq!(stops(&far), [("Grain".to_string(), "Post".to_string(), "overlaps".to_string())], "{far}");
        let near = way(900.0);
        assert_eq!((stops(&near), &near["unchecked"]), (Vec::new(), &json!([])), "{near}");
    }
}

/// A part of unknown mass in a group leaves it undecided; one left out of the mass weighs nothing.
#[test]
fn a_group_with_a_part_of_unknown_mass_is_undecided() {
    let mut s = crate::session();
    let [a, b] = two_blocks(&mut s);
    let sheet = run(&mut s, "component.create", json!({"name": "Sheet", "grounded": false}))["occurrence"].clone();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["name"].clone();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 20], [40, 20]]}))["created"]["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": sketch, "curves": line, "distance": 40, "body_name": "Cover"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": a, "b": sheet, "name": "Glued"}));
    let ask = |s: &mut Session, name: &str| {
        let r = check(s, json!({"fixed": ["Table"], "steps": [{"action": "hold", "parts": [name]}, {"action": "release", "parts": [name]}]}));
        group(&r["steps"][1], name).clone()
    };
    let on = ask(&mut s, "A");
    assert_eq!((&on["state"], &on["mass_kg"], &on["margin_mm"]), (&json!("unresolved"), &Value::Null, &Value::Null), "{on}");
    assert!(on["why"].to_string().contains("the mass of Sheet:1 is not known"), "{on}");
    // B's own mass is known; a heavy cap joined to it out past the edge would tip it.
    let cap = part(&mut s, "Cap", [60.0, 10.0, 10.0], [13.0, 0.0, 10.0]);
    run(&mut s, "joint.as_built", json!({"type": "rigid", "a": b, "b": cap, "name": "Bolted"}));
    assert_eq!(ask(&mut s, "B")["state"], "falls");
    run(&mut s, "body.mass", json!({"bodies": ["Cap"], "include": false}));
    let on = ask(&mut s, "B");
    assert_eq!(on["state"], "stands", "{on}");
    assert!(close(&on["margin_mm"], 5.0), "{on}");
}

/// The support a loose part is tried with counts in its check: with another one, the check is
/// done again, and one that didn't ask for it still holds.
#[test]
fn a_support_that_is_only_tried_is_part_of_the_check() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Jack", 15.0);
    part(&mut s, "Stone", [4.0, 4.0, 4.0], [-24.0, 13.0, 0.0]);
    part(&mut s, "Shelf", [10.0, 10.0, 4.0], [-27.0, 13.0, -4.0]);
    let ask = |s: &mut Session, previous: Value| {
        check(
            s,
            json!({"fixed": ["Back", "Shelf"], "supports": [{"name": "jack", "part": "Jack"}], "previous": previous,
                "steps": [{"action": "install", "parts": ["Stone"]}, {"action": "install", "parts": ["Deck"]}]}),
        )
    };
    let r = ask(&mut s, Value::Null);
    let tried = |r: &Value| group(&r["steps"][1], "Deck")["with_support"][0]["state"].clone();
    assert_eq!(tried(&r), "stands", "{r}");
    let known: Value = r["steps"].as_array().unwrap().iter().map(|x| x["basis"].clone()).collect();
    assert_eq!(ask(&mut s, known.clone())["previous"]["invalidated"], json!([]));
    run(&mut s, "occurrence.move", json!({"occurrence": "Jack", "translate": [0, 0, -3]}));
    let r = ask(&mut s, known);
    assert_eq!(tried(&r), "falls", "{r}");
    assert_eq!(r["previous"], json!({"still_valid": [0], "invalidated": [1]}), "{r}");
}

/// A contact on a support's body is one on the support, by the body's name or its occurrence.
#[test]
fn a_contact_on_a_supports_own_body_is_on_the_support() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Jack", 15.0);
    let id = s.doc.occurrences.iter().find(|o| o.name.starts_with("Jack")).unwrap().id;
    for on in [json!("jack"), json!("Jack:1"), json!(id), json!([id])] {
        let r = check(
            &mut s,
            json!({"fixed": ["Back"], "supports": [{"name": "jack", "part": id}],
                "contacts": [{"part": "Deck", "on": on, "points": [[10, -6, 0], [10, 6, 0]]}],
                "steps": [{"action": "place_support", "supports": ["jack"]}, {"action": "install", "parts": ["Deck"]}]}),
        );
        let deck = group(&r["steps"][1], "Deck");
        // Back carries it from x = -25 to -20, the two points at 10: 6 mm to the line from
        // (10, -6) to (10, 6) and beyond, 6 to 10 to the slanted sides.
        assert_eq!(deck["state"], "stands", "{on}: {r}");
        assert!(deck["rests_on"].as_array().unwrap().contains(&json!("jack")), "{on}: {deck}");
    }
}

/// What a drag shows is checked where it is shown: the parts, their contacts and their centres.
#[test]
fn a_drag_moves_the_centre_of_mass_with_the_part() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    foot(&mut s, "Front", 15.0);
    let steps = json!({"fixed": ["Back", "Front"], "steps": [{"action": "install", "parts": ["Deck"]}]});
    let at_rest = group(&check(&mut s, steps.clone())["steps"][0], "Deck").clone();
    assert!(close(&at_rest["margin_mm"], 10.0), "{at_rest}");
    let mut moved = crate::doc::IDENTITY;
    moved[3] = [100.0, 0.0, 0.0, 1.0];
    let moves = s.doc.occurrences.iter().map(|o| (o.id, moved)).collect();
    s.drag_preview = Some(crate::DragPreview { design: s.doc.clone(), moves });
    let dragged = group(&check(&mut s, steps)["steps"][0], "Deck").clone();
    assert!(close(&dragged["center_of_mass_mm"][0], 100.0), "{dragged}");
    assert_eq!(dragged["margin_mm"], at_rest["margin_mm"], "{dragged}");
}

/// A joint to the design itself holds, or may hold, a part even when the design has no body of
/// its own; the design is no part of the reply then.
#[test]
fn a_joint_to_a_design_without_a_body_is_kept() {
    for (kind, state) in [("rigid", None), ("revolute", Some("unresolved"))] {
        let mut s = crate::session();
        let flap = part(&mut s, "Flap", [30.0, 20.0, 5.0], [10.0, -10.0, 30.0]);
        run(&mut s, "joint.as_built", json!({"type": kind, "a": "root", "b": flap, "name": "Hinge"}));
        let r = check(&mut s, json!({"steps": [{"action": "hold", "parts": [flap]}, {"action": "release", "parts": [flap]}]}));
        assert_eq!(r["parts"].as_array().map(Vec::len), Some(1), "{r}");
        match state {
            None => assert_eq!((&r["status"], &r["steps"][1]["groups"]), (&json!("ok"), &json!([])), "{r}"),
            Some(state) => {
                let on = group(&r["steps"][1], "Flap");
                assert_eq!(on["state"], state, "{r}");
                assert!(on["why"].to_string().contains("the joint `Hinge` with the ground"), "{on}");
            }
        }
    }
}

/// Nothing in the design changes, and what makes no sense is refused with where it is.
#[test]
fn it_reads_only_and_refuses_what_makes_no_sense() {
    let mut s = crate::session();
    deck(&mut s);
    foot(&mut s, "Back", -25.0);
    let before = (s.doc.to_json(), s.undo.len());
    check(&mut s, json!({"steps": [{"action": "install", "parts": ["Deck"], "moves": [[0, 0, -20]]}]}));
    assert_eq!((s.doc.to_json(), s.undo.len()), before);
    let install = |more: Value| {
        let mut step = json!({"action": "install", "parts": ["Deck"]});
        step.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({"steps": [step]})
    };
    let cases = [
        (json!({"steps": []}), "1 to 64 steps"),
        (json!({"steps": [{"action": "install"}]}), "needs `parts`"),
        (json!({"steps": [{"action": "install", "parts": ["Nobody"]}]}), "Nobody"),
        (json!({"steps": [{"action": "install", "parts": ["Deck", "Deck"]}]}), "listed twice"),
        (json!({"steps": [{"action": "release", "parts": ["Deck"]}]}), "is not held"),
        (json!({"steps": [{"action": "hold", "parts": ["Deck"]}, {"action": "install", "parts": ["Deck"]}]}), "in place already"),
        (json!({"steps": [{"action": "fasten", "parts": ["Deck"]}]}), "two parts or more"),
        (json!({"steps": [{"action": "place_support", "supports": ["jack"]}]}), "no support `jack`"),
        (json!({"steps": [{"action": "hold", "parts": ["Deck"]}], "fixed": ["Deck"]}), "can't be a step's part and a fixture"),
        (json!({"steps": [{"action": "hold", "parts": ["Deck"]}], "tolerance": 0}), "`tolerance`"),
        (
            json!({"steps": [{"action": "hold", "parts": ["Deck"]}], "contacts": [{"part": "Deck", "on": "Deck", "points": [[0, 0, 0]]}]}),
            "rest on itself",
        ),
        (install(json!({"moves": [[0, 0, 0]]})), "length above 0"),
        (install(json!({"moves": [[0, 0, 1e9]]})), "at most"),
        (install(json!({"grip": {"jaws": []}})), "1 to 16 pieces"),
        (install(json!({"grip": {"jaws": [{"min": [0, 0, 0]}]}})), "either `min` and `max`"),
        (install(json!({"grip": {"jaws": [{"min": [0, 0, 0], "max": [1, 0, 1]}]}})), "above `min`"),
        (install(json!({"grip": {"jaws": [{"part": "Back"}], "on": ["Back"]}})), "step's own parts"),
    ];
    for (p, expected) in cases {
        let e = s.execute(CMD, &p).unwrap_err().to_string();
        assert!(e.contains(expected), "{p}: {e}");
    }
}

/// The stack of #44187, 6 deep on a base that ends at 12. With P5 the whole has its centre at
/// 12.5, without it at 12, on the edge. P2 and P3 have only P0 under them, which tips.
#[test]
fn what_stands_on_a_part_that_tips_falls_with_it() {
    let mut s = crate::session();
    part(&mut s, "Base", [12.0, 6.0, 4.0], [0.0, 0.0, -4.0]);
    for (name, x, width, z) in
        [("P0", 0.0, 16.0, 0.0), ("P2", 8.0, 8.0, 4.0), ("P3", 4.0, 16.0, 8.0), ("P4", 8.0, 16.0, 12.0), ("P5", 12.0, 8.0, 16.0)]
    {
        part(&mut s, name, [width, 6.0, 4.0], [x, 0.0, z]);
    }
    let out = check(&mut s, json!({"fixed": ["Base"], "steps": [{"action": "install", "parts": ["P5"], "moves": [[0, 0, -60]]}]}));
    assert_eq!((&out["start"], &out["first_unsupported"]), (&json!([]), &json!(0)), "{out}");
    let step = &out["steps"][0];
    for name in ["P0", "P2", "P3", "P4", "P5"] {
        assert_eq!(group(step, name)["state"], "falls", "{name}: {step}");
    }
    assert!(close(&group(step, "P0")["margin_mm"], -0.5), "{step}");
}

/// Only cancelling ends the whole check.
#[test]
fn cancelling_ends_it() {
    struct Stop;
    impl solidcraft_kernel::watch::Watch for Stop {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = crate::session();
    gate(&mut s);
    let p = json!({"steps": [{"action": "install", "parts": ["Bar"], "moves": [[0, 0, -60]]}]});
    let r = solidcraft_kernel::watch::watching(Arc::new(Stop), || s.execute(CMD, &p));
    assert!(matches!(r, Err(crate::EngineError::Cancelled(_))), "{r:?}");
}

/// Twelve loose blocks on each other: the contacts of 13 parts are read in 78 pairs, and of the 77
/// that are left once two are fastened. What is asked beyond that is asked while they are weighed
/// up, and cancelling there ends the check too.
#[test]
fn cancelling_ends_the_weighing_up() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct After {
        asked: AtomicUsize,
        most: usize,
    }
    impl solidcraft_kernel::watch::Watch for After {
        fn cancelled(&self) -> bool {
            self.asked.fetch_add(1, Ordering::Relaxed) >= self.most
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = crate::session();
    part(&mut s, "Base", [10.0, 10.0, 5.0], [0.0, 0.0, -5.0]);
    for i in 0..12 {
        part(&mut s, &format!("B{i}"), [10.0, 10.0, 5.0], [0.0, 0.0, 5.0 * f64::from(i)]);
    }
    let p = json!({"fixed": ["Base"], "steps": [{"action": "fasten", "parts": ["B0", "B1"]}]});
    let mut ask = |most: usize| {
        let watch = Arc::new(After { asked: AtomicUsize::new(0), most });
        let r = solidcraft_kernel::watch::watching(watch.clone(), || s.execute(CMD, &p));
        (r, watch.asked.load(Ordering::Relaxed))
    };
    let (whole, asked) = ask(usize::MAX);
    assert_eq!(whole.unwrap()["status"], "ok");
    assert!(asked > 78 + 77 + 100, "{asked}");
    let (r, _) = ask(78 + 10);
    assert!(matches!(r, Err(crate::EngineError::Cancelled(_))), "{r:?}");
}

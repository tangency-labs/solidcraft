//! Gears, racks and screws: motion links whose ratio comes from radii or a pitch. Expected values
//! are analytic: a gear train turns by the ratio of its radii, a rack travels r·θ, a screw
//! advances its pitch per turn.

use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use solidcraft_doc::joints::{Coupling, Size};

/// A joint's value as `joint.list` gives it (degrees or mm).
fn shown(s: &mut Session, joint: &str) -> f64 {
    let l = run(s, "joint.list", json!({"quiet": true}));
    let j = l["joints"].as_array().into_iter().flatten().find(|j| j["name"] == joint).cloned().unwrap_or_default();
    j["values"][0]["value"].as_f64().unwrap_or(f64::NAN)
}

fn close_to(got: f64, want: f64) -> bool {
    (got - want).abs() < 1e-6
}

/// A round disc (a gear's pitch circle) of radius `r` about a vertical axis through (x, 0), 5 mm
/// thick, in a component of its own, on a revolute joint to the grounded base.
fn disc(s: &mut Session, name: &str, x: f64, r: &str) {
    loose_disc(s, name, x, r);
    pin(s, "revolute", name, "Base", name, Vec3::new(x, 0.0, 0.0), Vec3::Z);
}

/// The disc alone, on no joint.
fn loose_disc(s: &mut Session, name: &str, x: f64, r: &str) {
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": name, "grounded": false}));
    run(s, "solid.cylinder", json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 5}));
}

fn base(s: &mut Session) {
    part(s, "Base", [-60.0, -60.0, -20.0]);
    let g = occ(s, "Base");
    run(s, "occurrence.ground", json!({"occurrence": g, "grounded": true}));
}

/// Gears of pitch radii r1 (a parameter), 20 and 15 in a row: G1 meshes G2 (radii picked on their
/// discs), G2 meshes G3 (radii typed).
fn gear_train() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "r1", "expression": "10 mm"}));
    base(&mut s);
    disc(&mut s, "G1", 0.0, "r1");
    disc(&mut s, "G2", 30.0, "20 mm");
    disc(&mut s, "G3", 65.0, "15 mm");
    let r = run(
        &mut s,
        "joint.gear",
        json!({"a": "G1", "b": "G2", "ra": {"occurrence": "G1", "circle": [10, 0, 2.5]}, "rb": {"occurrence": "G2", "circle": [50, 0, 2.5]}}),
    );
    assert_eq!((r["link"].clone(), r["ratio"].as_f64().map(|x| close_to(x, -0.5))), (json!(0), Some(true)), "{r}");
    run(&mut s, "joint.gear", json!({"a": "G2", "b": "G3", "ra": 20, "rb": "15 mm"}));
    s
}

/// A point on a disc's rim, where the disc is placed.
fn rim(s: &Session, name: &str, x: f64, r: f64) -> Vec3 {
    place(s, name, Vec3::new(x + r, 0.0, 2.5))
}

fn turned(x: f64, r: f64, deg: f64) -> Vec3 {
    let a = deg.to_radians();
    Vec3::new(x + r * a.det_cos(), r * a.det_sin(), 2.5)
}

#[test]
fn a_gear_train_of_three_turns_by_its_radii() {
    let mut s = gear_train();
    let r = run(&mut s, "joint.drive", json!({"joint": "G1", "value": 90}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    // ω2 = −ω1·r1/r2, ω3 = −ω2·r2/r3 = ω1·r1/r3: external gears turn the other way.
    assert!(close_to(shown(&mut s, "G2"), -45.0) && close_to(shown(&mut s, "G3"), 60.0), "{}", run(&mut s, "joint.list", json!({})));
    for (name, x, r, deg) in [("G1", 0.0, 10.0, 90.0), ("G2", 30.0, 20.0, -45.0), ("G3", 65.0, 15.0, 60.0)] {
        assert!(near(rim(&s, name, x, r), turned(x, r, deg)), "{name}: {:?}", rim(&s, name, x, r));
    }
    // The picked radius follows the design: G1 grows to 12, so G2 turns 90·12/20.
    run(&mut s, "parameters.change", json!({"name": "r1", "expression": "12 mm"}));
    assert!(close_to(shown(&mut s, "G2"), -54.0) && close_to(shown(&mut s, "G3"), 72.0), "{}", run(&mut s, "joint.list", json!({})));
    let l = run(&mut s, "joint.list", json!({}));
    assert!(close_to(l["links"][0]["ratio"].as_f64().unwrap_or(f64::NAN), -0.6), "{l}");
    assert_eq!(l["links"][0]["coupling"]["type"], "gear", "{l}");
    // A motion study playing G1 turns the train the same way.
    run(&mut s, "motion.study", json!({"name": "Spin", "steps": 10, "keys": [{"joint": "G1", "points": [[0, 0], [10, 30]]}]}));
    run(&mut s, "motion.play", json!({"study": "Spin", "step": 10}));
    assert!(close_to(shown(&mut s, "G3"), 24.0), "{}", shown(&mut s, "G3"));
    // An internal (ring) gear turns its mate the same way; the redefined link leaves G3 where it
    // is (G2 at -18°), and G1 turning on 30° more turns G2 on -18° and G3 on -24°.
    let r = run(&mut s, "joint.gear", json!({"a": "G2", "b": "G3", "ra": 20, "rb": 15, "internal": true, "link": 1}));
    assert_eq!(r["link"], 1, "{r}");
    assert!(close_to(shown(&mut s, "G3"), 24.0), "{}", run(&mut s, "joint.list", json!({})));
    run(&mut s, "joint.drive", json!({"joint": "G1", "value": 60}));
    assert!(close_to(shown(&mut s, "G2"), -36.0) && close_to(shown(&mut s, "G3"), 0.0), "{}", run(&mut s, "joint.list", json!({})));
    // Undo takes the redefinition back.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.assembly.links.get(1).and_then(|l| l.coupling.clone()).map(|c| matches!(c, Coupling::Gear { internal: false, .. })), Some(true));
}

#[test]
fn gears_save_and_open_with_their_definition() {
    let mut s = gear_train();
    run(&mut s, "joint.drive", json!({"joint": "G1", "value": 30}));
    let text = s.doc.to_json();
    let back = solidcraft_doc::format::read(&text).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back.assembly.links, s.doc.assembly.links);
    assert!(matches!(back.assembly.links.first().and_then(|l| l.coupling.as_ref()), Some(Coupling::Gear { ra: Size::Circle(_), .. })));
    // A link saved before couplings (no `coupling`) opens as a plain link.
    let mut v: Value = serde_json::from_str(&text).unwrap_or_default();
    for l in v["assembly"]["links"].as_array_mut().into_iter().flatten() {
        l.as_object_mut().map(|o| o.remove("coupling"));
    }
    let old = solidcraft_doc::format::read(&v.to_string()).unwrap_or_else(|e| panic!("{e}"));
    assert!(old.assembly.links.iter().all(|l| l.coupling.is_none()) && old.assembly.links.len() == 2);
}

/// A coupling command put in place of a motion link takes the sizes the call leaves out from the
/// coupling it replaces: an edit dialog can't re-offer a picked round face, so an edited gear
/// keeps the radii picked on its discs, a rack and a screw their radius and pitch.
#[test]
fn an_edited_coupling_keeps_the_sizes_it_is_not_given() {
    let mut s = gear_train();
    run(&mut s, "joint.drive", json!({"joint": "G1", "value": 60})); // G2 at -30°
    let l = run(&mut s, "joint.list", json!({}));
    let (ra, rb) = (l["links"][0]["coupling"]["ra"].clone(), l["links"][0]["coupling"]["rb"].clone());
    assert!(ra.is_object() && rb.is_object(), "{l}"); // the round faces picked on the discs
    let r = run(&mut s, "joint.gear", json!({"a": "G1", "b": "G2", "link": 0}));
    assert_eq!(r["link"], 0, "{r}");
    let l = run(&mut s, "joint.list", json!({}));
    assert_eq!((l["links"][0]["coupling"]["ra"].clone(), l["links"][0]["coupling"]["rb"].clone()), (ra, rb), "{l}");
    // The kept radii drive as before: G1 at 90° puts G2 at -45° (r1/r2 = 10/20).
    run(&mut s, "joint.drive", json!({"joint": "G1", "value": 90}));
    assert!(close_to(shown(&mut s, "G2"), -45.0), "{}", shown(&mut s, "G2"));
    // A rack redefined without a radius keeps the radius picked on the pinion's round face, and
    // the rack stays put: 8 mm turns it 8·π/4 per quarter turn, before and after.
    let mut s = rack();
    run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Rail", "radius": {"occurrence": "Pinion", "circle": [8, 0, 2]}}));
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 45}));
    let before = run(&mut s, "joint.list", json!({}));
    let radius = before["links"][0]["coupling"]["radius"].clone();
    assert!(radius.is_object(), "{before}");
    let r = run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Rail", "link": 0}));
    assert_eq!(r["link"], 0, "{r}");
    assert_eq!(run(&mut s, "joint.list", json!({}))["links"][0]["coupling"]["radius"], radius);
    assert!(close_to(shown(&mut s, "Rail"), 8.0 * std::f64::consts::FRAC_PI_4), "{}", shown(&mut s, "Rail"));
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 90}));
    assert!(close_to(shown(&mut s, "Rail"), 8.0 * std::f64::consts::FRAC_PI_2), "{}", shown(&mut s, "Rail"));
    // A screw redefined without a pitch keeps the pitch it was given.
    let mut s = Session::default();
    base(&mut s);
    part(&mut s, "Nut", [-1.0, -1.0, 0.0]);
    pin(&mut s, "cylindrical", "Thread", "Base", "Nut", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": "2 mm"}));
    let r = run(&mut s, "joint.screw", json!({"joint": "Thread", "link": 0, "reverse": true}));
    assert_eq!(r["link"], 0, "{r}");
    assert_eq!(s.doc.assembly.links[0].coupling, Some(Coupling::Screw { pitch: Size::Expr("2 mm".into()), reverse: true }));
}

/// A pinion of radius 8 about +Z at the origin, a rack under it sliding along +X, and a stop the
/// rack runs into after 10 mm.
fn rack() -> Session {
    let mut s = Session::default();
    base(&mut s);
    disc(&mut s, "Pinion", 0.0, "8 mm");
    for (name, corner, length) in [("Rack", [-20.0, -14.0, 0.0], 40.0), ("Stop", [30.0, -14.0, 0.0], 4.0)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": length, "width": 4, "height": 4, "corner": corner}));
    }
    pin(&mut s, "slider", "Rail", "Base", "Rack", Vec3::new(0.0, -10.0, 0.0), Vec3::X);
    pin(&mut s, "rigid", "Stop", "Base", "Stop", Vec3::new(30.0, -10.0, 0.0), Vec3::Z);
    s
}

#[test]
fn a_rack_travels_r_times_theta() {
    let mut s = rack();
    let r = run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Rail", "radius": {"occurrence": "Pinion", "circle": [8, 0, 2]}}));
    // Per degree in the answer, as joint.list gives a link between an angle and a distance.
    assert!(close_to(r["ratio"].as_f64().unwrap_or(f64::NAN), 8f64.to_radians()), "{r}");
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 45}));
    let travel = 8.0 * std::f64::consts::FRAC_PI_4;
    assert!(close_to(shown(&mut s, "Rail"), travel), "{}", shown(&mut s, "Rail"));
    // The pinion turns counter-clockwise about +Z; its bottom, where the rack is, moves along +X.
    assert!(near(place(&s, "Rack", Vec3::new(-20.0, -14.0, 0.0)), Vec3::new(-20.0 + travel, -14.0, 0.0)));
    // Contact sets hold the rack at the stop, and the pinion with it: 10 mm is 10/8 rad.
    run(&mut s, "contact.create", json!({"occurrences": ["Rack", "Stop"]}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 180}));
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    let (angle, travel) = (shown(&mut s, "Pinion"), shown(&mut s, "Rail"));
    assert!((angle.to_radians() - 1.25).abs() < 0.01, "{angle}");
    assert!(close_to(travel, 8.0 * angle.to_radians()), "{travel} at {angle}°");
    // Either may drive: the rack turning the pinion, reversed.
    let mut s = rack();
    let r = run(&mut s, "joint.rack_pinion", json!({"a": "Rail", "b": "Pinion", "radius": "8 mm", "reverse": true}));
    assert!(close_to(r["ratio"].as_f64().unwrap_or(f64::NAN), -1.0 / 8f64.to_radians()), "{r}");
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 5}));
    assert!(close_to(shown(&mut s, "Pinion"), -(5.0f64 / 8.0).to_degrees()), "{}", shown(&mut s, "Pinion"));
}

#[test]
fn a_screw_advances_its_pitch_per_turn() {
    let mut s = Session::default();
    base(&mut s);
    part(&mut s, "Nut", [-1.0, -1.0, 0.0]);
    pin(&mut s, "cylindrical", "Thread", "Base", "Nut", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": 1.5}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Thread", "values": [720]}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    let travel = r["values"][1]["value"].as_f64().unwrap_or(f64::NAN);
    assert!(close_to(travel, 3.0), "{r}");
    assert!(near(place(&s, "Nut", Vec3::new(-1.0, -1.0, 0.0)), Vec3::new(-1.0, -1.0, 3.0)));
    // A left-hand thread goes the other way, from where the nut is.
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": 1.5, "reverse": true, "link": 0}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Thread", "values": [1080]}));
    assert!(close_to(r["values"][1]["value"].as_f64().unwrap_or(f64::NAN), 1.5), "{r}");
    // A revolute joint and a slider, the pitch a parameter: changing it changes the lead.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "lead", "expression": "2 mm"}));
    base(&mut s);
    part(&mut s, "Shaft", [-1.0, -1.0, 0.0]);
    part(&mut s, "Carriage", [10.0, -1.0, 0.0]);
    pin(&mut s, "revolute", "Spin", "Base", "Shaft", Vec3::ZERO, Vec3::Z);
    pin(&mut s, "slider", "Lift", "Base", "Carriage", Vec3::new(11.0, 0.0, 0.0), Vec3::Z);
    run(&mut s, "joint.screw", json!({"a": "Spin", "b": "Lift", "pitch": "lead"}));
    run(&mut s, "joint.drive", json!({"joint": "Spin", "value": 900}));
    assert!(close_to(shown(&mut s, "Lift"), 5.0), "{}", shown(&mut s, "Lift"));
    run(&mut s, "parameters.change", json!({"name": "lead", "expression": "4 mm"}));
    assert!(close_to(shown(&mut s, "Lift"), 10.0), "{}", shown(&mut s, "Lift"));
}

/// A coupling's length reads a bare number as millimetres in any design, so a parameter defined
/// in it (`lead = 1.5`) keeps that millimetre, while `parameters.add` without a unit takes the
/// design's units (#8865): the screw advances 1.5 mm a turn in an inch design too.
#[test]
fn a_pitch_defined_in_an_inch_design_reads_as_the_screw_does() {
    let mut s = Session::default();
    run(&mut s, "document.units", json!({"units": "in"}));
    base(&mut s);
    part(&mut s, "Nut", [-1.0, -1.0, 0.0]);
    pin(&mut s, "cylindrical", "Thread", "Base", "Nut", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": "lead = 1.5"}));
    assert_eq!(s.doc.param("lead").map(|p| (p.expr.as_str(), p.unit.as_str())), Some(("1.5", "mm")));
    let r = run(&mut s, "joint.drive", json!({"joint": "Thread", "values": [720]}));
    assert!(close_to(r["values"][1]["value"].as_f64().unwrap_or(f64::NAN), 3.0), "{r}");
}

/// A motor gear turns the four-bar's crank: half as fast, the other way round, and the loop
/// follows.
#[test]
fn a_gear_drives_a_closed_loop() {
    let (mut s, _, q0) = four_bar();
    part(&mut s, "Motor", [80.0, -1.0, -5.0]);
    pin(&mut s, "revolute", "Motor", "Ground", "Motor", Vec3::new(80.0, 0.0, 0.0), Vec3::Z);
    run(&mut s, "joint.gear", json!({"a": "Motor", "b": "Crank", "ra": 10, "rb": 20}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Motor", "value": -120}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(r["stopped_by_loop"].is_null(), "{r}");
    assert!(close_to(shown(&mut s, "Crank"), 60.0), "{}", shown(&mut s, "Crank"));
    assert!(near(place(&s, "Rocker", q0), rocker_pin(0.0, 60.0, q0)), "{:?}", place(&s, "Rocker", q0));
}

/// A pinion moves the piston of a slider-crank: the piston travels r·θ along its bore and the
/// crank follows, the rod keeping its length.
#[test]
fn a_rack_drives_a_slider_crank_from_its_piston() {
    let (mut s, p0, s0) = slider_crank();
    part(&mut s, "Pinion", [0.0, -30.0, -5.0]);
    pin(&mut s, "revolute", "Pinion", "Ground", "Pinion", Vec3::new(0.0, -30.0, 0.0), Vec3::Z);
    run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Bore", "radius": 5}));
    let r = run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 60}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(r["stopped_by_loop"].is_null(), "{r}");
    let travel = 5.0 * 60f64.to_radians();
    assert!(close_to(shown(&mut s, "Bore"), travel), "{}", shown(&mut s, "Bore"));
    let wrist = place(&s, "Piston", s0);
    assert!(near(wrist, s0 + Vec3::X * travel), "{wrist:?}");
    let pin_at = place(&s, "Rod", p0);
    assert!((pin_at.dist(wrist) - 40.0).abs() < 1e-6 && (pin_at.len() - 15.0).abs() < 1e-6, "{pin_at:?}");
}

#[test]
fn couplings_refuse_what_they_cannot_couple() {
    let mut s = gear_train();
    let refused = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
    // G3 already follows G2; a second writer, or a cycle back to G1, is refused.
    assert!(refused(&mut s, "joint.gear", json!({"a": "G1", "b": "G3", "ra": 1, "rb": 1})).contains("already follows"));
    assert!(refused(&mut s, "joint.gear", json!({"a": "G3", "b": "G1", "ra": 1, "rb": 1})).contains("already drives"));
    assert!(refused(&mut s, "joint.gear", json!({"a": "G1", "b": "G1", "ra": 1, "rb": 1})).contains("two different"));
    // A gear needs turns, a rack a turn and a travel.
    assert!(refused(&mut s, "joint.rack_pinion", json!({"a": "G1", "b": "G3", "radius": 5})).contains("slides"));
    // Hostile sizes and indices never panic and change nothing.
    let before = s.doc.assembly.clone();
    for bad in [
        json!(-3),
        json!(0),
        json!(1e300),
        json!("nope"),
        json!("1/0"),
        json!({"circle": [1e308, 0, 0]}),
        json!({"circle": "x"}),
        json!([1]),
        Value::Null,
    ] {
        for (id, p) in [
            ("joint.gear", json!({"a": "G3", "b": "G1", "ra": bad, "rb": 1})),
            ("joint.gear", json!({"a": "G1", "b": "G2", "ra": 1, "rb": bad, "link": 0})),
            ("joint.rack_pinion", json!({"a": "G1", "b": "G2", "radius": bad})),
            ("joint.screw", json!({"joint": "G1", "pitch": bad})),
        ] {
            assert!(s.execute(id, &p).is_err(), "{id} {p}");
        }
    }
    for bad in [json!(-1), json!(2), json!(1.5), json!(1e300), json!("0"), json!([0]), Value::Null] {
        let p = json!({"a": "G1", "b": "G2", "ra": 1, "rb": 1, "link": bad});
        assert!(s.execute("joint.gear", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc.assembly, before);
}

/// `ib: 0.7` was cut to value 0, and `joint.delete` with `link: 0.7` deleted motion link 0.
#[test]
fn a_fraction_is_not_the_index_of_a_value_or_a_link() {
    let mut s = gear_train();
    let before = s.doc.assembly.clone();
    for (id, p, key) in [
        ("joint.motion_link", json!({"a": "G1", "b": "G2", "ratio": 1, "link": 0, "ia": 0.5}), "ia"),
        ("joint.motion_link", json!({"a": "G1", "b": "G2", "ratio": 1, "link": 0, "ib": 0.7}), "ib"),
        ("joint.limits", json!({"joint": "G1", "index": 0.7, "min": 0, "max": 10}), "index"),
        ("joint.delete", json!({"link": 0.7}), "link"),
    ] {
        let e = s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(&format!("`{key}` must be a whole number")), "{id} {p}: {e}");
    }
    assert_eq!(s.doc.assembly, before);
    // A whole number written with a point is the same index.
    run(&mut s, "joint.limits", json!({"joint": "G1", "index": 0.0, "min": 0, "max": 10}));
    run(&mut s, "joint.delete", json!({"link": 1.0}));
    assert_eq!(s.doc.assembly.links.len(), 1);
}

/// Gears of radii 10 and 20 on the grounded base, turned to 30° and 40° before they are coupled.
fn meshed_at_30_and_40() -> Session {
    let mut s = Session::default();
    base(&mut s);
    disc(&mut s, "GA", 0.0, "10 mm");
    disc(&mut s, "GB", 30.0, "20 mm");
    run(&mut s, "joint.drive", json!({"joint": "GA", "value": 30}));
    run(&mut s, "joint.drive", json!({"joint": "GB", "value": 40}));
    let r = run(&mut s, "joint.gear", json!({"a": "GA", "b": "GB", "ra": 10, "rb": 20}));
    assert!(close_to(r["ratio"].as_f64().unwrap_or(f64::NAN), -0.5), "{r}");
    s
}

/// The first motion link's offset in degrees, and whether its gear is reversed.
fn gear_link(s: &Session) -> (f64, Option<bool>) {
    let l = s.doc.assembly.links.first();
    let reverse = l.and_then(|l| match &l.coupling {
        Some(Coupling::Gear { reverse, .. }) => Some(*reverse),
        _ => None,
    });
    (l.map(|l| l.offset.to_degrees()).unwrap_or(f64::NAN), reverse)
}

/// A gear link redefined in place (turned the other way with `reverse`) leaves the driven gear
/// where it is, as a new link does, so the gears stay in mesh at the pose they are in: GB stays
/// at 40° rather than jumping to 70° (the old offset kept, the flip pivoting about GA at 0°).
/// Undo, redo and saving keep each definition with its pose.
#[test]
fn a_redefined_gear_stays_in_mesh_where_it_is() {
    let mut s = meshed_at_30_and_40();
    // b = -0.5·a + 55: GB keeps its 40° at GA's 30°.
    let (offset, reverse) = gear_link(&s);
    assert!(close_to(offset, 55.0) && reverse == Some(false), "{offset} {reverse:?}");
    assert!(close_to(shown(&mut s, "GB"), 40.0), "{}", shown(&mut s, "GB"));
    let r = run(&mut s, "joint.gear", json!({"a": "GA", "b": "GB", "ra": 10, "rb": 20, "reverse": true, "link": 0}));
    assert!(r["link"] == 0 && close_to(r["ratio"].as_f64().unwrap_or(f64::NAN), 0.5), "{r}");
    // b = 0.5·a + 25.
    let (offset, reverse) = gear_link(&s);
    assert!(close_to(offset, 25.0) && reverse == Some(true), "{offset} {reverse:?}");
    assert!(close_to(shown(&mut s, "GA"), 30.0) && close_to(shown(&mut s, "GB"), 40.0), "{}", run(&mut s, "joint.list", json!({})));
    assert!(near(rim(&s, "GB", 30.0, 20.0), turned(30.0, 20.0, 40.0)), "{:?}", rim(&s, "GB", 30.0, 20.0));
    // It turns from there, now the same way as GA.
    run(&mut s, "joint.drive", json!({"joint": "GA", "value": 0}));
    assert!(close_to(shown(&mut s, "GB"), 25.0), "{}", shown(&mut s, "GB"));
    assert!(near(rim(&s, "GB", 30.0, 20.0), turned(30.0, 20.0, 25.0)), "{:?}", rim(&s, "GB", 30.0, 20.0));
    // Undo goes back through the drive and the redefinition, redo forward again.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    let (offset, reverse) = gear_link(&s);
    assert!(close_to(offset, 55.0) && reverse == Some(false), "{offset} {reverse:?}");
    assert!(close_to(shown(&mut s, "GA"), 30.0) && close_to(shown(&mut s, "GB"), 40.0), "{}", run(&mut s, "joint.list", json!({})));
    run(&mut s, "edit.redo", json!({}));
    let (offset, reverse) = gear_link(&s);
    assert!(close_to(offset, 25.0) && reverse == Some(true), "{offset} {reverse:?}");
    assert!(close_to(shown(&mut s, "GB"), 40.0), "{}", shown(&mut s, "GB"));
    run(&mut s, "edit.redo", json!({}));
    assert!(close_to(shown(&mut s, "GA"), 0.0) && close_to(shown(&mut s, "GB"), 25.0), "{}", run(&mut s, "joint.list", json!({})));
    // Saved and opened again: the same link, the same pose.
    let back = solidcraft_doc::format::read(&s.doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back.assembly.links, s.doc.assembly.links);
    let vals = solidcraft_doc::joints::joint_values(&back.assembly);
    let gb = back.assembly.joints.iter().find(|j| j.name == "GB").map(|j| j.id).unwrap_or(0);
    assert!(vals.get(&gb).and_then(|q| q.first()).is_some_and(|v| close_to(v.to_degrees(), 25.0)), "{vals:?}");
}

/// The other couplings redefined in place keep their driven joint where it is too.
#[test]
fn a_redefined_rack_keeps_the_rack_where_it_is() {
    let mut s = rack();
    run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Rail", "radius": 8}));
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 45}));
    let travel = 8.0 * std::f64::consts::FRAC_PI_4;
    run(&mut s, "joint.rack_pinion", json!({"a": "Pinion", "b": "Rail", "radius": 4, "reverse": true, "link": 0}));
    assert!(close_to(shown(&mut s, "Rail"), travel), "{}", shown(&mut s, "Rail"));
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 0}));
    assert!(close_to(shown(&mut s, "Rail"), travel + 4.0 * std::f64::consts::FRAC_PI_4), "{}", shown(&mut s, "Rail"));
}

/// A joint a motion link drives adds no freedom of its own: gears on a grounded base have one
/// between them, each turning (and draggable) with it; a part hinged on the driven gear has one
/// more; a cylindrical joint whose turn drives its travel (a screw) has one, not two.
#[test]
fn a_motion_link_takes_its_driven_joints_freedom_on_a_grounded_base() {
    let mut s = Session::default();
    base(&mut s);
    disc(&mut s, "GA", 0.0, "10 mm");
    disc(&mut s, "GB", 30.0, "20 mm");
    run(&mut s, "joint.gear", json!({"a": "GA", "b": "GB", "ra": 10, "rb": 20}));
    for (part, want) in [("Base", 0), ("GA", 1), ("GB", 1)] {
        assert_eq!(dof_of(&mut s, part), want, "{part}");
    }
    part(&mut s, "Arm", [45.0, -1.0, 5.0]);
    pin(&mut s, "revolute", "Arm", "GB", "Arm", Vec3::new(46.0, 0.0, 5.0), Vec3::Z);
    assert_eq!(dof_of(&mut s, "Arm"), 2);
    // The arm's hinge driven by GA too: still the one value.
    run(&mut s, "joint.motion_link", json!({"a": "GA", "b": "Arm", "ratio": 2}));
    assert_eq!(dof_of(&mut s, "Arm"), 1);
    let mut s = Session::default();
    base(&mut s);
    part(&mut s, "Nut", [-1.0, -1.0, 0.0]);
    pin(&mut s, "cylindrical", "Thread", "Base", "Nut", Vec3::ZERO, Vec3::Z);
    assert_eq!(dof_of(&mut s, "Nut"), 2);
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": 1.5}));
    assert_eq!(dof_of(&mut s, "Nut"), 1);
}

/// With nothing grounded, the first joint's A side stays put. A gear there (its joint to the
/// housing made from the gear) leaves the housing one turn about it, and the driven gear on the
/// housing turns with that same value once the gears are coupled: one, not two. With the
/// housing first, each gear has one.
#[test]
fn a_motion_link_takes_its_driven_joints_freedom_with_nothing_grounded() {
    for gear_first in [true, false] {
        let mut s = Session::default();
        part(&mut s, "Housing", [-10.0, -10.0, -20.0]);
        loose_disc(&mut s, "GA", 0.0, "10 mm");
        loose_disc(&mut s, "GB", 30.0, "20 mm");
        let (a, b) = if gear_first { ("GA", "Housing") } else { ("Housing", "GA") };
        pin(&mut s, "revolute", "JA", a, b, Vec3::ZERO, Vec3::Z);
        pin(&mut s, "revolute", "JB", "Housing", "GB", Vec3::new(30.0, 0.0, 0.0), Vec3::Z);
        let (fixed, free) = if gear_first { ("GA", "Housing") } else { ("Housing", "GA") };
        assert_eq!(dof_of(&mut s, fixed), 0, "gear first: {gear_first}");
        assert_eq!(dof_of(&mut s, free), 1, "gear first: {gear_first}");
        // Before the link GB turns on JB, and with the housing about GA when GA stays put.
        assert_eq!(dof_of(&mut s, "GB"), if gear_first { 2 } else { 1 }, "gear first: {gear_first}");
        run(&mut s, "joint.gear", json!({"a": "JA", "b": "JB", "ra": 10, "rb": 20}));
        for (part, want) in [(fixed, 0), (free, 1), ("GB", 1)] {
            assert_eq!(dof_of(&mut s, part), want, "{part}, gear first: {gear_first}");
        }
    }
}

/// Rolling the marker back works a gear's ratio out from the faces as they were then, so the
/// editor's pinned model and its source differ in the link's ratio, and the edit still goes
/// through.
#[test]
fn an_editor_accepts_the_ratios_rolling_the_marker_works_out() {
    let mut s = gear_train();
    let before = s.doc.features.len();
    // G1's wall moves out to a radius of 12, so the link's ratio goes from -0.5 to -0.6.
    run(&mut s, "solid.offset_face", json!({"faces": [[10, 0, 2.5]], "distance": 2}));
    let ratio = |s: &Session| s.doc.assembly.links.first().map(|l| l.ratio).unwrap_or(f64::NAN);
    assert!(close_to(ratio(&s), -0.6), "{}", ratio(&s));
    let original = s.scratch();
    run(&mut s, "timeline.roll_to", json!({"position": before}));
    let source = s.scratch();
    assert!(close_to(ratio(&source), -0.5), "before the offset, the pitch radius is 10: {}", ratio(&source));
    let prepared = s.scratch().compute_editor_commands(&[], &source, original).unwrap();
    s.accept_commands(prepared).unwrap();
    assert_eq!(s.doc.marker, None);
    assert!(close_to(ratio(&s), -0.6), "{}", ratio(&s));
}

/// Opening a design saved rolled back before body names were pinned works the later bodies'
/// names out from the whole timeline (#14008), and keeps nothing else that evaluation reads: a
/// gear picked on a face after the marker keeps the ratio the file has, and the parts stay
/// where the file has them.
#[test]
fn pinning_the_names_after_the_marker_leaves_a_gear_on_a_later_face_alone() {
    let s = gear_train();
    let g1 = s.doc.components.iter().find(|c| c.name == "G1").map(|c| c.id).unwrap_or_else(|| panic!("no G1"));
    let disc = s.model.state().bodies.iter().find(|b| b.component == g1).map(|b| b.feature).unwrap_or_else(|| panic!("no G1 disc"));
    let at = s.doc.features.iter().position(|f| f.id == disc).unwrap_or_else(|| panic!("no G1 disc feature"));
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        f.body_names.clear();
    }
    doc.reserved_body_names.clear();
    // Rolled back before G1's disc, so its face is not there, with the ratio the file was saved
    // with (the whole timeline makes it -0.5).
    doc.marker = Some(at);
    if let Some(l) = doc.assembly.links.first_mut() {
        l.ratio = 0.25;
    }
    let text = doc.to_json();
    let plain = Session::opened(solidcraft_doc::Document::from_json(&text).unwrap(), None);
    let opened = Session::opened_at(solidcraft_doc::Document::from_json(&text).unwrap(), None, None);
    assert!(opened.doc.feature(disc).is_some_and(|f| !f.body_names.is_empty()), "the disc after the marker has its name");
    assert_eq!(opened.doc.marker, Some(at));
    assert_eq!(opened.doc.assembly.links.first().map(|l| l.ratio), Some(0.25));
    assert_eq!(opened.doc.assembly, plain.doc.assembly);
    assert_eq!(opened.doc.occurrences, plain.doc.occurrences);
}

/// A joint in a motion link changes type only while the link keeps its meaning. A turn a gear
/// ties can't become a slide, and a screw's travel can't go: the link would drive on in the new
/// units (a gear moving a slider, a link of 0.5 mm per degree turning its follower 28.6 degrees
/// per degree). The refusal names the link to delete; a type that keeps the turn is taken.
#[test]
fn a_joint_in_a_motion_link_keeps_the_values_the_link_ties() {
    let refused = |s: &mut Session, joint: &str, kind: &str| {
        s.execute("joint.edit", &json!({"joint": joint, "type": kind})).err().map(|e| e.to_string()).unwrap_or_default()
    };
    let mut s = Session::default();
    base(&mut s);
    disc(&mut s, "GA", 0.0, "10 mm");
    disc(&mut s, "GB", 30.0, "20 mm");
    run(&mut s, "joint.gear", json!({"a": "GA", "b": "GB", "ra": 10, "rb": 20}));
    let before = s.doc.assembly.clone();
    for (joint, kind, why) in [
        ("GB", "slider", "which would become a distance"),
        ("GA", "slider", "which would become a distance"),
        ("GB", "rigid", "a rigid joint has no angle"),
    ] {
        let e = refused(&mut s, joint, kind);
        assert!(e.contains("motion link 0 (gears)") && e.contains(why) && e.contains("joint.delete"), "{joint} {kind}: {e}");
    }
    assert_eq!(s.doc.assembly, before);
    // The Edit Joint dialog sends the type it has; a type that keeps the turn is taken, and the
    // gear turns GB half as far as GA, the other way.
    run(&mut s, "joint.edit", json!({"joint": "GA", "type": "revolute"}));
    run(&mut s, "joint.edit", json!({"joint": "GB", "type": "cylindrical"}));
    run(&mut s, "joint.drive", json!({"joint": "GA", "value": 90}));
    assert!(close_to(shown(&mut s, "GB"), -45.0), "{}", shown(&mut s, "GB"));
    // A plain link from a turn to a slide: the slide stays a slide.
    let mut s = rack();
    run(&mut s, "joint.motion_link", json!({"a": "Pinion", "b": "Rail", "ratio": 0.5}));
    assert!(refused(&mut s, "Rail", "revolute").contains("ties its distance to Pinion, which would become an angle"));
    run(&mut s, "joint.drive", json!({"joint": "Pinion", "value": 20}));
    assert!(close_to(shown(&mut s, "Rail"), 10.0), "{}", shown(&mut s, "Rail"));
    // A screw on one cylindrical joint: its travel is the joint's own.
    let mut s = Session::default();
    base(&mut s);
    part(&mut s, "Nut", [-1.0, -1.0, 0.0]);
    pin(&mut s, "cylindrical", "Thread", "Base", "Nut", Vec3::ZERO, Vec3::Z);
    run(&mut s, "joint.screw", json!({"joint": "Thread", "pitch": 2}));
    let e = refused(&mut s, "Thread", "revolute");
    assert!(e.contains("motion link 0 (screw) ties its distance to its other value, and a revolute joint has no distance"), "{e}");
}

/// G2 follows G1 through a gear: tracing or playing G2's own value moves nothing, and the reply
/// said nothing about why.
#[test]
fn a_trace_or_study_of_a_linked_value_says_a_motion_link_sets_it() {
    let mut s = gear_train();
    let why = "G2's angle follows G1's angle through a motion link (gears)";
    let r = run(&mut s, "motion.trace", json!({"occurrence": "G2", "point": [50, 0, 2.5], "joint": "G2", "from": 0, "to": 90, "samples": 3}));
    assert_eq!(r["unmoved"][0]["reason"], why, "{r}");
    run(&mut s, "motion.study", json!({"name": "Follower", "steps": 10, "keys": [{"joint": "G2", "points": [[0, 0], [10, 30]]}]}));
    for p in [json!({"study": "Follower", "step": 10}), json!({"study": "Follower", "step": 10, "preview": true})] {
        let r = run(&mut s, "motion.play", p);
        assert_eq!((&r["moved"], &r["unmoved"][0]["reason"]), (&json!(false), &json!(why)), "{r}");
    }
    let r = run(&mut s, "motion.export", json!({"study": "Follower", "samples": 2}));
    assert_eq!(r["unmoved"][0]["reason"], why, "{r}");
    let e = s.execute("motion.trace.keep", &json!({"occurrence": "G2", "point": [50, 0, 2.5], "study": "Follower"})).unwrap_err().to_string();
    assert!(e.contains(why), "{e}");
    // A study that keys the driver too moves the follower: nothing is unmoved.
    run(
        &mut s,
        "motion.study",
        json!({"name": "Both", "steps": 10, "keys": [{"joint": "G1", "points": [[0, 0], [10, 30]]}, {"joint": "G2", "points": [[0, 0], [10, 30]]}]}),
    );
    let r = run(&mut s, "motion.play", json!({"study": "Both", "step": 10}));
    assert_eq!(r["moved"], true, "{r}");
    assert!(r["unmoved"].as_array().is_none_or(Vec::is_empty), "{r}");
}

/// G1 turns G3 through G2: keying the two ends moves G3, though G2's angle is not keyed. Keying
/// G2 and G3 without G1 moves neither, and both are said to stand still.
#[test]
fn a_study_keying_the_ends_of_a_gear_chain_moves_the_far_gear() {
    let mut s = gear_train();
    let keys =
        |joints: &[&str]| json!({"steps": 10, "keys": joints.iter().map(|j| json!({"joint": j, "points": [[0, 0], [10, 30]]})).collect::<Vec<_>>()});
    let mut study = |name: &str, joints: &[&str]| {
        let mut k = keys(joints);
        k["name"] = json!(name);
        run(&mut s, "motion.study", k);
    };
    study("Ends", &["G1", "G3"]);
    study("Followers", &["G2", "G3"]);
    // Played for real the discs turn; the preview after it starts from that pose, so it shows no
    // further move.
    for (preview, turns) in [(false, true), (true, false)] {
        let r = run(&mut s, "motion.play", json!({"study": "Ends", "step": 10, "preview": preview}));
        assert_eq!(r["moved"], turns, "{r}");
        assert!(r["unmoved"].as_array().is_none_or(Vec::is_empty), "{r}");
    }
    let r = run(&mut s, "motion.export", json!({"study": "Ends", "samples": 2}));
    assert!(r["unmoved"].as_array().is_none_or(Vec::is_empty), "{r}");
    let r = run(&mut s, "motion.play", json!({"study": "Followers", "step": 10}));
    assert_eq!(r["moved"], false, "{r}");
    let named: Vec<&str> = r["unmoved"].as_array().into_iter().flatten().filter_map(|u| u["name"].as_str()).collect();
    assert_eq!(named, ["G2", "G3"], "{r}");
}

/// Two sliders on a grounded base, the follower tied 1:1 to the driver with the offset `Phase`
/// (10 mm), the driver at 5 mm (#34095).
fn phased_sliders() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Phase", "expression": "10 mm"}));
    run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for (part, joint) in [("Driver", "DriverSlide"), ("Follower", "FollowerSlide")] {
        run(&mut s, "component.create", json!({"name": part, "grounded": false}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "joint.as_built",
            json!({"type": "slider", "name": joint, "a": "Base", "b": part, "at": {"occurrence": "Base", "point": [0, 0, 0], "z": [1, 0, 0]}}),
        );
    }
    run(&mut s, "joint.motion_link", json!({"a": "DriverSlide", "b": "FollowerSlide", "ratio": 1, "offset": "Phase"}));
    run(&mut s, "joint.drive", json!({"joint": "DriverSlide", "value": 5}));
    s
}

/// The listed link's offset and the expression it follows.
fn listed_offset(s: &mut Session) -> (f64, Value) {
    let l = run(s, "joint.list", json!({}));
    (l["links"][0]["offset"].as_f64().unwrap_or(f64::NAN), l["links"][0]["offset_expr"].clone())
}

/// A motion link's offset typed as an expression follows the parameter: Phase 10 → 20 mm moves
/// the follower 10 mm further on, `joint.list` shows the new offset and its expression, undo
/// takes it back, and a saved design keeps the expression (#34095). A link saved before it had
/// one keeps its number.
#[test]
fn a_motion_link_offset_follows_its_parameter() {
    let mut s = phased_sliders();
    assert!(close_to(shown(&mut s, "FollowerSlide"), 15.0), "{}", run(&mut s, "joint.list", json!({})));
    assert_eq!(listed_offset(&mut s).0, 10.0);
    run(&mut s, "parameters.change", json!({"changes": {"Phase": "20 mm"}}));
    run(&mut s, "joint.drive", json!({"joint": "DriverSlide", "value": 6}));
    assert!(close_to(shown(&mut s, "FollowerSlide"), 26.0), "{}", run(&mut s, "joint.list", json!({})));
    assert_eq!(listed_offset(&mut s), (20.0, json!("Phase")));
    // Saved and opened again, the link still follows Phase.
    let text = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&text).unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(reopened.doc.assembly.links, s.doc.assembly.links);
    run(&mut reopened, "parameters.change", json!({"changes": {"Phase": "30 mm"}}));
    run(&mut reopened, "joint.drive", json!({"joint": "DriverSlide", "value": 6}));
    assert!(close_to(shown(&mut reopened, "FollowerSlide"), 36.0), "{}", run(&mut reopened, "joint.list", json!({})));
    // Undo of the change (the drive, then the parameter) puts the offset back at 10.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(listed_offset(&mut s), (10.0, json!("Phase")));
    // A design saved without the expression keeps its offset as a number.
    let mut file: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
    let links = file.pointer_mut("/assembly/links").and_then(Value::as_array_mut).unwrap_or_else(|| panic!("no links in {text}"));
    for l in links.iter_mut() {
        l.as_object_mut().map(|o| o.remove("offset_expr"));
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&file.to_string()).unwrap_or_else(|e| panic!("{e}")));
    run(&mut old, "parameters.change", json!({"changes": {"Phase": "30 mm"}}));
    assert_eq!(listed_offset(&mut old), (20.0, Value::Null));
}

/// Renaming the parameter a motion link's offset follows carries into the link, which then
/// follows the new name, and deleting it is refused as in use (#34095).
#[test]
fn a_motion_link_offset_follows_a_renamed_parameter() {
    let mut s = phased_sliders();
    run(&mut s, "parameters.rename", json!({"name": "Phase", "new_name": "Lead"}));
    assert_eq!(listed_offset(&mut s), (10.0, json!("Lead")));
    run(&mut s, "parameters.change", json!({"changes": {"Lead": "20 mm"}}));
    run(&mut s, "joint.drive", json!({"joint": "DriverSlide", "value": 6}));
    assert!(close_to(shown(&mut s, "FollowerSlide"), 26.0), "{}", run(&mut s, "joint.list", json!({})));
    assert_eq!(listed_offset(&mut s), (20.0, json!("Lead")));
    let err = s.execute("parameters.delete", &json!({"name": "Lead"})).unwrap_err().to_string();
    assert!(err.contains("joint FollowerSlide (link offset)"), "{err}");
}

/// A hand winch: a crank geared 12:30 to a drum on a grounded base.
fn winch() -> Session {
    let mut s = Session::default();
    base(&mut s);
    disc(&mut s, "Crank", 0.0, "12 mm");
    disc(&mut s, "Drum", 42.0, "30 mm");
    run(&mut s, "joint.gear", json!({"a": "Crank", "b": "Drum", "ra": 12, "rb": 30}));
    s
}

/// Turn `angle` through each value and back, and check that the crank's own joint has all of it
/// and the drum has turned 12/30 of it the other way, in its value and where it stands.
fn check_winch_follows(s: &mut Session, way: f64) {
    for deg in [50.0, 150.0, 180.0, 185.0, 360.0, 1274.0, 1275.0, 7200.0, -900.0, 0.0] {
        run(s, "parameters.change", json!({"name": "turn", "expression": format!("{deg} deg")}));
        let (crank, drum) = (shown(s, "Crank"), shown(s, "Drum"));
        assert!(close_to(crank, way * deg), "the crank at {deg}: {crank}");
        assert!(close_to(drum, -way * deg * 0.4), "the drum at {deg}: {drum}");
        let list = run(s, "joint.list", json!({}));
        assert_eq!(list["conflicts"].as_array().map(Vec::len), Some(0), "{list}");
    }
}

/// A second joint on the crank's axis whose value is an expression turns the crank by all of it
///: the crank's own joint, which the drum is geared to, took only what was left
/// after whole turns, so at 1274° the drum stood as if the crank had turned -166°.
#[test]
fn a_joint_driven_by_a_second_one_on_its_axis_keeps_whole_turns() {
    for kind in ["revolute", "cylindrical"] {
        for (up, way) in [(1.0, 1.0), (-1.0, -1.0)] {
            let mut s = winch();
            run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
            let side = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, up], "x": [1, 0, 0]});
            let mut second = json!({"type": kind, "name": "Input", "flip": true, "a": side("Base"), "b": side("Crank"), "values": ["turn"]});
            if kind == "cylindrical" {
                second["values"] = json!(["turn", 0]);
            }
            run(&mut s, "joint.create", second);
            check_winch_follows(&mut s, way);
            // Where the drum stands: a point of its rim, turned by the gear's share.
            run(&mut s, "parameters.change", json!({"name": "turn", "expression": "1274 deg"}));
            let at = rim(&s, "Drum", 42.0, 30.0);
            assert!(near(at, turned(42.0, 30.0, -way * 1274.0 * 0.4)), "{kind}: {at:?}");
            // The same after a rebuild.
            run(&mut s, "timeline.compute_all", json!({}));
            assert!(close_to(shown(&mut s, "Crank"), way * 1274.0), "{}", shown(&mut s, "Crank"));
        }
    }
}

/// The turns kept do not depend on where the crank was before, or on the fixed angle that sets the
/// two joints apart; the crank's limits still hold it.
#[test]
fn whole_turns_come_from_the_expression_and_not_from_the_last_pose() {
    let build = |deg: &str| {
        let mut s = winch();
        run(&mut s, "parameters.add", json!({"name": "turn", "expression": deg}));
        let side = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
        run(
            &mut s,
            "joint.create",
            json!({"type": "revolute", "name": "Input", "flip": true, "a": side("Base"), "b": side("Crank"), "angle": 100, "values": ["turn"]}),
        );
        s
    };
    let mut at_once = build("800 deg");
    let mut in_steps = build("0 deg");
    for deg in ["-400 deg", "2000 deg", "800 deg"] {
        run(&mut in_steps, "parameters.change", json!({"name": "turn", "expression": deg}));
    }
    for s in [&mut at_once, &mut in_steps] {
        assert!(close_to(shown(s, "Crank"), 900.0) && close_to(shown(s, "Drum"), -360.0), "{} {}", shown(s, "Crank"), shown(s, "Drum"));
    }
    // Within half a turn either way the crank can only stand at the equal angle.
    let mut s = build("0 deg");
    run(&mut s, "joint.limits", json!({"joint": "Crank", "min": -180, "max": 180}));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "400 deg"}));
    assert!(close_to(shown(&mut s, "Crank"), 140.0), "{}", shown(&mut s, "Crank"));
}

/// The same with the winch in a design of its own, placed as a flexible subassembly: the joint
/// made in the outer design turns the winch's own crank, and with it the drum.
#[test]
fn a_flexible_subassemblys_crank_keeps_the_whole_turns_it_is_given() {
    let dir = std::env::temp_dir().join(format!("solidcraft-whole-turns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (file, top) = (dir.join("winch.sc"), dir.join("top.sc"));
    run(&mut winch(), "file.save", json!({"path": file}));
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    let placed = run(&mut s, "component.insert_design", json!({"path": file, "structure": true, "flexible": true}));
    run(&mut s, "occurrence.ground", json!({"occurrence": placed["occurrence"], "grounded": true}));
    let side = |o: u64| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]});
    let (a, b) = (side(occ(&s, "Base")), side(occ(&s, "Crank")));
    run(&mut s, "joint.create", json!({"type": "revolute", "name": "Input", "flip": true, "a": a, "b": b, "values": ["turn"]}));
    check_winch_follows(&mut s, 1.0);
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "1274 deg"}));
    run(&mut s, "file.save", json!({"path": top}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": top}));
    assert!(close_to(shown(&mut back, "Crank"), 1274.0) && close_to(shown(&mut back, "Drum"), -509.6), "{}", run(&mut back, "joint.list", json!({})));
    let _ = std::fs::remove_dir_all(dir);
}

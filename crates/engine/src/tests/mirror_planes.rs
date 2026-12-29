//! Commands that take a plane accept construction planes by name or id, like the origin planes
//! (user report: `solid.mirror` refused a construction plane although its docs list plane
//! names).

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::PointClass;

use super::run;
use crate::*;

fn min_x(s: &Session, body: &str) -> f64 {
    let b = s.model.state().body(body).map(|b| b.body.clone()).unwrap();
    solidcraft_kernel::measure(&b).unwrap().bbox.min.x
}

#[test]
fn mirror_across_a_construction_plane_follows_it() {
    let mut s = Session::default();
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "100 mm"}));
    let pl = run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": "w / 2", "name": "Mid"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Ledger"}));
    let before = s.model.state().bodies.len();
    // By name: the copy lands at x = 90…100.
    run(&mut s, "solid.mirror", json!({"bodies": ["Ledger"], "plane": "Mid"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 1);
    let copy = st.bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &copy) - 90.0).abs() < 1e-6, "{}", min_x(&s, &copy));
    // Parametric: moving the plane moves the copy.
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "60 mm"}));
    assert!((min_x(&s, &copy) - 50.0).abs() < 1e-6, "{}", min_x(&s, &copy));
    // By id, and case-insensitively by name.
    let id = pl["feature"].as_u64().unwrap();
    run(&mut s, "solid.mirror", json!({"bodies": ["Ledger"], "plane": id.to_string()}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Ledger"], "plane": "mid"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 3);
    for b in st.bodies.iter().skip(before) {
        assert!((min_x(&s, &b.name) - 50.0).abs() < 1e-6, "{}", b.name);
    }
}

/// A plane `{origin, normal}` takes length expressions in its origin, as a primitive's corner
/// does, and the mirror follows them through parameter changes, renames and a save (#1492).
#[test]
fn mirror_plane_origin_follows_its_parameters() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "half", "expression": "50 mm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20}));
    run(&mut s, "solid.mirror", json!({"features": ["Box1"], "plane": {"origin": ["half", 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}));
    let at = |s: &Session| min_x(s, &last_body(s));
    // The box spans x = 0…20; mirrored about x = 50 it spans 80…100.
    assert!((at(&s) - 80.0).abs() < 1e-6, "{}", at(&s));
    run(&mut s, "parameters.change", json!({"name": "half", "expression": "30 mm"}));
    assert!((at(&s) - 40.0).abs() < 1e-6, "{}", at(&s));
    run(&mut s, "parameters.rename", json!({"name": "half", "new_name": "mid"}));
    run(&mut s, "parameters.change", json!({"name": "mid", "expression": "25 mm"}));
    assert!((at(&s) - 30.0).abs() < 1e-6, "{}", at(&s));
    // Saved and opened again, the plane still names the parameter.
    let mut s2 = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(s2.doc.to_json().contains("\"mid\""));
    run(&mut s2, "parameters.change", json!({"name": "mid", "expression": "60 mm"}));
    assert!((at(&s2) - 100.0).abs() < 1e-6, "{}", at(&s2));
    // A parameter the plane uses can't be deleted from under it.
    assert!(s2.execute("parameters.delete", &json!({"name": "mid"})).is_err());
    // Plain numbers still make a fixed plane.
    let r = run(&mut s2, "solid.mirror", json!({"features": ["Box1"], "plane": {"origin": [-10, 0, 0], "normal": [1, 0, 0]}}));
    let id = r["feature"].as_u64().unwrap();
    let f = s2.doc.feature(id).unwrap();
    assert!(matches!(f.kind, solidcraft_doc::FeatureKind::Mirror { plane: solidcraft_doc::PlaneRef::Custom { .. }, .. }), "{:?}", f.kind);
    assert!((at(&s2) + 40.0).abs() < 1e-6, "{}", at(&s2));
}

fn last_body(s: &Session) -> String {
    s.model.state().bodies.last().map(|b| b.name.clone()).unwrap()
}

#[test]
fn unknown_mirror_planes_are_refused_with_the_choices() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    let e = s.execute("solid.mirror", &json!({"bodies": ["B"], "plane": "Nope"})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
    let e = s.execute("solid.mirror", &json!({"bodies": ["B"], "plane": 5})).unwrap_err().to_string();
    assert!(e.contains("construction plane"), "{e}");
    // A plane object with an unreadable origin is refused, not put at the world origin.
    assert!(s.execute("solid.mirror", &json!({"bodies": ["B"], "plane": {"origin": ["x", 0, 0], "normal": [1, 0, 0]}})).is_err());
    // A feature that is not a plane is no plane.
    assert!(s.execute("solid.mirror", &json!({"bodies": ["B"], "plane": "Box1"})).is_err());
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// Section Analysis cuts along a construction plane too.
#[test]
fn section_by_a_construction_plane() {
    let mut s = Session::default();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 7, "name": "Cut"}));
    let r = run(&mut s, "inspect.section", json!({"plane": "Cut"}));
    assert_eq!(r["section"]["origin"][2].as_f64(), Some(7.0), "{r}");
    assert!(s.execute("inspect.section", &json!({"plane": "Nope"})).is_err());
}

/// A section plane's reply (the plane made and the list of planes) reads plain zeros for the
/// axes the plane does not lie along, for a named plane, a flipped one and an `{origin, normal}` one.
#[test]
fn section_plane_replies_have_no_negative_zero() {
    let mut s = Session::default();
    let mut signed = Vec::new();
    for plane in [json!({"plane": "XZ", "at": 3}), json!({"plane": "XY", "flip": true}), json!({"plane": "YZ", "flip": true})] {
        let r = run(&mut s, "inspect.section", plane.clone());
        for (path, v) in [("section.normal", &r["section"]["normal"]), ("planes[0].normal", &r["planes"][0]["normal"])] {
            for c in v.as_array().unwrap() {
                let x = c.as_f64().unwrap();
                if x == 0.0 && x.is_sign_negative() {
                    signed.push(format!("{plane} {path}: {v}"));
                    break;
                }
            }
        }
    }
    assert!(signed.is_empty(), "negative zero in a section reply: {signed:?}");
}

/// A plane the session already holds with a negative zero in its normal (a section saved before
/// the new planes were cleaned of it) is read with plain zeros in every reply that lists it: the
/// list of planes, and the state the plane kept as a saved section reports.
#[test]
fn a_stored_section_planes_negative_zero_is_not_in_the_replies() {
    let mut s = Session::default();
    let stored = Vec3::new(-0.0, 0.0, 1.0);
    s.section.push(SectionPlane { id: 1, origin: Vec3::new(0.0, 0.0, 5.0), normal: stored });
    s.section_hidden.push(SectionPlane { id: 2, origin: Vec3::new(0.0, 0.0, 9.0), normal: Vec3::new(0.0, -0.0, 1.0) });
    let r = run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 3, "add": true}));
    assert_eq!(r["planes"].as_array().map(Vec::len), Some(3), "the stored planes stay and the new one joins them: {r}");
    let mut signed = Vec::new();
    for (k, plane) in r["planes"].as_array().unwrap().iter().enumerate() {
        for c in plane["normal"].as_array().unwrap() {
            let x = c.as_f64().unwrap();
            if x == 0.0 && x.is_sign_negative() {
                signed.push(format!("planes[{k}].normal: {}", plane["normal"]));
                break;
            }
        }
    }
    assert!(signed.is_empty(), "negative zero in a stored plane's reply: {signed:?} of {r}");
}

/// Refs #6206: mirror both a revolve and its rectangular pattern, rather than substituting
/// two unrelated extrudes. Each annular cylinder has volume π(4² − 2²) × 4 = 48π.
#[test]
fn mirror_a_revolve_and_its_rectangular_pattern() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 2], "p1": [14, 4]}));
    run(&mut s, "solid.revolve", json!({"axis": "x", "angle": "360 deg", "operation": "new"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Revolve1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": "40 mm"}));
    run(&mut s, "solid.mirror", json!({"features": ["Revolve1", "RectangularPattern1"], "plane": "YZ"}));
    let report = run(&mut s, "inspect.measure", json!({}));
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 4, "{report}");
    for body in bodies {
        assert_eq!(body["closed"], json!(true), "{body}");
        let volume = body["volume_mm3"].as_f64().unwrap();
        assert!((volume - 48.0 * std::f64::consts::PI).abs() < 1e-6, "{body}");
    }
}

/// Refs #6307: mirror a hole and its earlier mirror together. The four separate through
/// holes remove 4 × π × 2² × 10 from a 60 × 60 × 10 block.
#[test]
fn mirror_a_hole_and_its_previous_mirror() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "diameter": 4, "depth": 10}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "XZ"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1"], "plane": "YZ", "combine": false}));
    let report = run(&mut s, "inspect.measure", json!({}));
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{report}");
    assert_eq!(bodies[0]["closed"], json!(true), "{report}");
    let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((volume - (36000.0 - 160.0 * std::f64::consts::PI)).abs() < 1e-6, "{report}");
}

/// The block of #36915, 40 × 34 × 20: `Bore`, 3 mm wide and 22 deep from the face y = 0 at
/// x = -10, and `Wide`, a hole 5 mm wide and 10 deep drilled into it from the same face.
fn hole_in_a_bore() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, 0, 0], "length": 40, "width": 34, "height": 20, "body_name": "P"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "S"}));
    run(&mut s, "sketch.circle.center", json!({"center": [-10, 10], "diameter": 3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": -22, "operation": "cut", "name": "Bore"}));
    run(&mut s, "solid.hole", json!({"position": [-10, 0, 10], "direction": [0, 1, 0], "diameter": 5, "depth": 10, "name": "Wide"}));
    s
}

fn total_volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// What the bore takes, π · 1.5² · 22, and what the hole takes round it, π · (2.5² - 1.5²) · 10.
const BORE: f64 = 49.5 * std::f64::consts::PI;
const WIDE_ROUND_BORE: f64 = 40.0 * std::f64::consts::PI;

/// #36915: a hole drilled into a bore starts at the face, over the bore's mouth. Its copy over the
/// copied bore starts there too, not on the bore's floor: with both features in one Mirror or
/// Pattern or in two, and with the block moved in between.
#[test]
fn a_copied_hole_drilled_into_a_bore_starts_at_the_face() {
    let want = 27200.0 - 2.0 * (BORE + WIDE_ROUND_BORE);
    let check = |s: &mut Session, what: &str| {
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{what}: {:?}", s.model.results);
        let got = total_volume(s);
        assert!((got - want).abs() < 1e-6, "{what}: {got}, not {want}");
    };
    let mut s = hole_in_a_bore();
    run(&mut s, "solid.mirror", json!({"features": ["Bore", "Wide"], "plane": "YZ"}));
    check(&mut s, "one mirror");
    let mut s = hole_in_a_bore();
    run(&mut s, "solid.mirror", json!({"features": ["Bore"], "plane": "YZ"}));
    run(&mut s, "solid.mirror", json!({"features": ["Wide"], "plane": "YZ"}));
    check(&mut s, "two mirrors");
    let mut s = hole_in_a_bore();
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Bore", "Wide"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
    check(&mut s, "pattern");
    let mut s = hole_in_a_bore();
    run(&mut s, "solid.move", json!({"bodies": ["P"], "translate": [0, 3, 7]}));
    run(&mut s, "solid.mirror", json!({"features": ["Bore", "Wide"], "plane": "YZ"}));
    check(&mut s, "moved block");
}

/// A hole that starts on the material is still copied onto the surface at each copy (#36915 changes
/// only a hole that started over an opening): over a pocket 4 deep, its copy starts on the floor.
#[test]
fn a_copy_of_a_hole_on_a_plain_face_still_starts_on_a_pockets_floor() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 20, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [35, 5, 16], "length": 10, "width": 10, "height": 4, "operation": "cut"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4, "depth": 6, "name": "Plain"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Plain"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    let want = 24000.0 - 400.0 - 2.0 * std::f64::consts::PI * 4.0 * 6.0;
    let got = total_volume(&mut s);
    assert!((got - want).abs() < 1e-6, "{got}, not {want}");
}

/// `mirrored-hole-in-bore-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: the block of
/// [`hole_in_a_bore`] with both features in one Mirror, whose copied hole that release drilled from
/// the floor of the copied bore, y = 22 to 32 (#36915). Opened now, the block is kept as saved and
/// the user is told that it came out differently; Undo shows the copy at the face.
#[test]
fn a_mirrored_hole_in_a_bore_saved_by_0_69_0_is_kept_and_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirrored-hole-in-bore-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    let saved = 27200.0 - 2.0 * BORE - WIDE_ROUND_BORE - 62.5 * std::f64::consts::PI;
    let kept = total_volume(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}, not {saved}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = total_volume(&mut s);
    let want = 27200.0 - 2.0 * (BORE + WIDE_ROUND_BORE);
    assert!((rebuilt - want).abs() < 1e-6, "rebuilt: {rebuilt}, not {want}");
}

/// Refs #6307: a blind hole mirrored across YZ, then the hole and that mirror mirrored across YZ
/// again. Each copy lands on the other hole, so both stay 6 mm deep: a 60 x 60 x 20 block loses
/// 2 x pi x 2^2 x 6 = 48 pi mm^3 (not 96 pi, the volume of two 12 mm deep holes).
#[test]
fn mirror_a_blind_hole_and_its_mirror_across_the_same_plane_keeps_the_depth() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4, "depth": 6}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    let one = run(&mut s, "inspect.measure", json!({}));
    let expected = 72000.0 - 48.0 * std::f64::consts::PI;
    let got = one["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!((got - expected).abs() < 1e-6, "after the first mirror {one}");
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1"], "plane": "YZ"}));
    let report = run(&mut s, "inspect.measure", json!({}));
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{report}");
    assert_eq!(bodies[0]["closed"], json!(true), "{report}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - expected).abs() < 1e-6, "expected {expected}, got {got}: {report}");
}

/// A counterbored or countersunk hole mirrored together with its own mirror, in one Mirror: both
/// copies land on the bores already there, so the block loses two holes and no more (review of
/// #35065: the second copy of the same Mirror drilled its bore again from the floor).
#[test]
fn mirror_a_counterbored_or_countersunk_hole_and_its_mirror_keeps_the_depth() {
    let pi = std::f64::consts::PI;
    // The bore is r 2 down to 5: below a counterbore of r 4, 2 deep, or a 90 degree cone from r 4
    // to r 2, also 2 deep.
    let cases = [
        (json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 2}), pi * (16.0 * 2.0 + 4.0 * 3.0)),
        (json!({"type": "countersink", "cs_diameter": 8, "cs_angle": "90 deg"}), pi * (2.0 / 3.0 * (16.0 + 8.0 + 4.0) + 4.0 * 3.0)),
    ];
    for (kind, hole) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
        let mut p = json!({"position": [10, 10, 20], "diameter": 4, "depth": 5});
        p.as_object_mut().unwrap().extend(kind.as_object().unwrap().clone());
        run(&mut s, "solid.hole", p);
        run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
        assert_removed(&mut s, 2.0 * hole, &format!("{kind} after the first mirror"));
        run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1"], "plane": "YZ"}));
        assert_removed(&mut s, 2.0 * hole, &format!("{kind} after the second mirror"));
    }
}

/// A plain hole through three mirrors across one plane, the last of the hole and both mirrors
/// before it: its four copies all land on the two bores already there.
#[test]
fn mirror_a_hole_with_both_its_mirrors_keeps_the_depth() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4, "depth": 5}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1"], "plane": "YZ"}));
    assert_removed(&mut s, 40.0 * std::f64::consts::PI, "after the second mirror");
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1", "Mirror2"], "plane": "YZ"}));
    assert_removed(&mut s, 40.0 * std::f64::consts::PI, "after the third mirror");
}

/// Two copies of one Mirror that land on the same new spot: Hole1 mirrored twice across YZ, then
/// all three mirrored across XZ. The copies of Mirror1 and Mirror2 drill one bore at (-10, -10).
#[test]
fn mirror_a_hole_mirrored_twice_drills_each_new_bore_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4, "depth": 5}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_removed(&mut s, 40.0 * std::f64::consts::PI, "after the second mirror");
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1", "Mirror2"], "plane": "XZ"}));
    assert_removed(&mut s, 80.0 * std::f64::consts::PI, "after the third mirror");
}

/// The 60 x 60 x 20 block is still one closed body, `removed` mm^3 smaller.
fn assert_removed(s: &mut Session, removed: f64, when: &str) {
    let report = run(s, "inspect.measure", json!({}));
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}: {report}");
    assert_eq!(bodies[0]["closed"], json!(true), "{when}: {report}");
    let got = 72000.0 - bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - removed).abs() < 1e-6, "{when}: expected {removed} removed, got {got}");
}

/// A Move between the hole and its second mirror is folded into the copies' transforms, so the
/// copies' spots are not in the model before the hole: they keep the depth they were given and
/// start on the moved top (CodeRabbit on #35065). The block's top is at z 20 and moves to 30.
#[test]
fn mirror_a_hole_and_its_mirror_again_after_a_move_keeps_the_depth() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [10, 10, 20], "diameter": 4, "depth": 6}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [0, 0, 10]}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1", "Mirror1"], "plane": "YZ"}));
    let report = run(&mut s, "inspect.measure", json!({}));
    let bodies = report["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{report}");
    assert_eq!(bodies[0]["closed"], json!(true), "{report}");
    let expected = 72000.0 - 48.0 * std::f64::consts::PI;
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - expected).abs() < 1e-6, "expected {expected}, got {got}: {report}");
    // The volume alone can't tell bores that start on the moved top from copies that drill
    // nothing past the existing bores: both bores span z 24 to 30 (the Ø4 hole, 6 deep from the
    // moved top at z 30), so there is no material at z 24.5 and 29.5 and there is at z 23.5.
    assert_holes_span_the_moved_top(&s, "Block");
}

/// The Ø4 bores at x = +-10, y = 10 of `body`, whose top is at z 30, are empty at z 24.5 and
/// 29.5 and filled at z 23.5.
fn assert_holes_span_the_moved_top(s: &Session, body: &str) {
    let b = s.model.state().body(body).map(|b| b.body.clone()).unwrap();
    for x in [10.0, -10.0] {
        let inside = |z: f64| matches!(b.classify_point(Vec3::new(x, 10.0, z)), Ok(PointClass::Inside));
        assert!(!inside(24.5) && !inside(29.5), "x {x}: the bore runs from the moved top, z 24 to 30");
        assert!(inside(23.5), "x {x}: material below the bore");
    }
}

/// Refs #4937: mirror the boss across XZ, then mirror both features across YZ.
/// The plate is 40 * 40 * 5 and the four disjoint bosses are each 5 * 5 * 5.
#[test]
fn mirror_of_a_mirrored_boss_makes_all_four_bosses() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5, "operation": "join"}));
    run(&mut s, "solid.mirror", json!({"features": ["Extrude2"], "plane": "XZ"}));
    run(&mut s, "solid.mirror", json!({"features": ["Extrude2", "Mirror1"], "plane": "YZ"}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    assert_eq!(measured["bodies"][0]["closed"], true);
    let got = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - (40.0 * 40.0 * 5.0 + 4.0 * 5.0 * 5.0 * 5.0)).abs() < 1e-6, "{measured}");
}

/// #32379 review: a Mirror of a Mirror carries by the bodies the inner one changes, not its
/// participants. The hole at x = 20 names the plate (x = -100 to 100); the inner Mirror over YZ
/// names another body as its participant, yet replay cuts its copy (x = -20) in the plate, as the
/// hole names it. Only the other body is then moved +10. Mirrored over x = 30, the copy lands at
/// x = 80. Before, the inner Mirror's participant set the carry, and the Move of the other body
/// put the copy at x = 70.
#[test]
fn a_mirror_of_a_mirror_carries_by_the_bodies_its_sources_cut() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10, "participants": ["Plate"]}));
    let hole = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.mirror", json!({"features": [hole], "plane": "YZ", "participants": ["Other"]}));
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Other"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    assert_eq!(hole_centres(&mut s), vec![[-20.0, 20.0], [20.0, 20.0], [80.0, 20.0]]);
}

/// #32379 review: a Mirror that makes a body and also cuts the plate (x = -150..150) is carried
/// only where both moved alike. The inner Mirror over YZ copies a box at x = 195..205 (to x = -205..-195) and the
/// hole at x = 20 in the plate (to x = -20). Only the box copy is then moved +10. Mirrored over
/// x = 50, the hole's copy is at x = 120, since the plate stayed. Before, the copier took its new
/// body's Move alone, and the hole's copy landed at x = 110.
#[test]
fn a_mirror_that_makes_a_body_and_cuts_another_follows_only_a_shared_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-150, 0, 0], "length": 300, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [195, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let block = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10, "participants": ["Plate"]}));
    let hole = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let before: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    run(&mut s, "solid.mirror", json!({"features": [block, hole], "plane": "YZ"}));
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| !before.contains(n)).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [copy], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    assert_eq!(hole_centres(&mut s), vec![[-20.0, 20.0], [20.0, 20.0], [120.0, 20.0]]);
}

/// #32379 review: each source of a nested copier is carried by the Moves of its own bodies. As
/// above, the inner Mirror over YZ copies a box at x = 195..205 (to x = -205..-195) and a hole in
/// the plate; only the box copy is moved +10, to x = -195..-185. Mirrored over x = 50, the box
/// copy's copy follows that Move, to x = 285..295, while the hole's copy stays at x = 120. Before,
/// the two Moves differed, nothing was carried, and the box's copy was at x = 295..305.
#[test]
fn a_mirror_that_makes_a_body_and_cuts_another_carries_the_new_body_by_its_own_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-150, 0, 0], "length": 300, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [195, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let block = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10, "participants": ["Plate"]}));
    let hole = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let before: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    run(&mut s, "solid.mirror", json!({"features": [block, hole], "plane": "YZ"}));
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| !before.contains(n)).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [copy], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": {"origin": [50, 0, 0], "normal": [1, 0, 0]}}));
    let outer = last_body(&s);
    assert!((min_x(&s, &outer) - 285.0).abs() < 1e-6, "{outer} at {}", min_x(&s, &outer));
    assert_eq!(hole_centres(&mut s), vec![[-20.0, 20.0], [20.0, 20.0], [120.0, 20.0]]);
}

/// #32379 review: a source whose copies an inner Pattern all excludes does not hold back the
/// others' carry. A (x = -100..150) and B (x = -150..150, beside it) are plates long enough to
/// take every copy. The Pattern (+40 along X) copies hole a on A (x = 0, to 40) and hole b on B
/// (x = 120), whose only copy is excluded. A alone is moved -50, so its holes are at -50 and -10.
/// Mirrored over YZ (the Mirror copies the Pattern's copies, not its seeds), a's copy follows that
/// Move, to 10, and b adds none. Before, B's count of Moves differed from A's, nothing was
/// carried, and a's copy was at -40.
#[test]
fn an_excluded_source_does_not_hold_back_a_nested_carry() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 250, "width": 40, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [-150, 50, 0], "length": 300, "width": 40, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.hole", json!({"position": [0, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "participants": ["A"]}));
    let a = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.hole", json!({"position": [120, 70, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "participants": ["B"]}));
    let b = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": [a, b.clone()], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "skip_members": [[2, b, 0]]}),
    );
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": "YZ"}));
    let xs: Vec<f64> = hole_centres(&mut s).iter().map(|c| c[0]).collect();
    assert_eq!(xs, vec![-50.0, -10.0, 10.0, 120.0]);
}

/// #32379 review: a copier's sources that name no bodies take the copier's participants into its
/// carry scope beside those of sources that name theirs. The inner Mirror (participant A) copies
/// a hole that names nothing (it cuts A) and a hole that names B. Only B is moved +10. Mirrored
/// over x = 30, A's copy is at x = 80, as A stayed. Before, the hole naming B set the scope alone,
/// so B's Move carried A's copy to x = 70.
#[test]
fn a_mirror_of_holes_on_two_bodies_follows_only_a_move_of_both() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [-100, 100, 0], "length": 200, "width": 40, "height": 10, "body_name": "B"}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    let on_a = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.hole", json!({"position": [20, 120, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10, "participants": ["B"]}));
    let on_b = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.mirror", json!({"features": [on_a, on_b], "plane": "YZ", "participants": ["A"]}));
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["B"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": {"origin": [30, 0, 0], "normal": [1, 0, 0]}}));
    let on_a: Vec<[f64; 2]> = hole_centres(&mut s).into_iter().filter(|c| c[1] == 20.0).collect();
    assert_eq!(on_a, vec![[-20.0, 20.0], [20.0, 20.0], [80.0, 20.0]]);
}

/// #32379 review: a Pattern spaced to a reference measures from the centre of where a rotating
/// Move took the seed's holes, not from the turned box around them. Holes at (0, 0), (10, 0) and
/// (0, 10) on a plate turned 45 degrees about Z lie at y = 0, 7.071 and 7.071: their centre is at
/// y = 3.536, and two copies toward the edge at y = 30 put the second 26.464 along Y. Before, the
/// turned box took in the empty corner (10, 10) at y = 14.142, its centre was at y = 7.071, and
/// the spacing was 22.929.
#[test]
fn a_reference_spaced_pattern_after_a_turn_measures_from_the_turned_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, -100, 0], "length": 200, "width": 200, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [300, 20, 0], "length": 10, "width": 10, "height": 10, "body_name": "Stop"}));
    run(&mut s, "sketch.create", json!({"name": "Spots", "plane": "XY", "offset": 10}));
    for p in [[0, 0], [10, 0], [0, 10]] {
        run(&mut s, "sketch.point", json!({"point": p}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch": "Spots", "points": ["p1", "p2", "p3"], "diameter": 3, "depth": 10, "participants": ["Plate"]}));
    let hole = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "axis": [0, 0, 1], "angle": "45 deg"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": [hole], "dir1": [0, 1, 0], "count1": 2, "reference1": {"edge": [305, 30, 10]}, "offset1": 0}),
    );
    let ys: Vec<f64> = hole_centres(&mut s).iter().filter(|c| c[0].abs() < 1e-6).map(|c| c[1]).collect();
    let step = 30.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(ys.len(), 2, "{ys:?}");
    assert!((ys[1] - ys[0] - step).abs() < 1e-5, "{ys:?}: the copy must lie {step} along Y");
}

/// #32379 review: a Mirror of a Combine is carried by the Combine's target. A root Combine cuts a
/// pin's hole at x = 20 in `Plate`, a body of a component; `Other`, a root body beside it, is then
/// moved +10. Mirrored over YZ, the cut's copy is at x = -20, as `Plate` stayed. Before, the
/// Combine named no operation targets, so its root's bodies set the carry, and `Other`'s Move
/// put the copy at x = -30.
#[test]
fn a_mirrored_combine_follows_its_target_not_a_body_beside_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Plate"], "component": "Part"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10, "base": [20, 20, 0], "axis": "Z", "body_name": "Pin"}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Other"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Pin"], "operation": "cut"}));
    let combine = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Other"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [combine], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-20.0, 20.0], [20.0, 20.0]]);
}

/// #32379 review: a Cylinder placed by a reference edge is rebuilt where the edge is now, so a
/// Move of its plate and of it is not carried a second time. The peg stands 120 from the plate's
/// left edge (x = 20); both move -50, so the peg's axis is at x = -30 and its mirror over YZ at
/// x = 30, the copy's lowest x 27. Carried once more, the copy lands at x = 80 (lowest x 77).
#[test]
fn a_mirrored_cylinder_placed_by_an_edge_is_moved_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 5, "base": [20, 20, 10], "axis": "Z", "body_name": "Peg",
               "references": [{"edge": [-100, 10, 10], "distance": 120}]}),
    );
    let peg = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate", "Peg"], "translate": [-50, 0, 0]}));
    assert!((min_x(&s, "Peg") + 33.0).abs() < 1e-6, "{}", min_x(&s, "Peg"));
    run(&mut s, "solid.mirror", json!({"features": [peg], "plane": "YZ"}));
    let copy = last_body(&s);
    assert!((min_x(&s, &copy) - 27.0).abs() < 1e-6, "{copy} at {}", min_x(&s, &copy));
}

/// #32379 review: a patterned Cylinder placed by a reference edge is measured from where it is,
/// as it is copied. The peg (x = 20, 120 from the plate's left edge) and the plate move -50, so
/// the peg is at x = -30. A pattern of it ending on a stop's edge at x = 40 puts its copy there
/// (lowest x 37). Measured from the seed carried twice (x = -80), the span was 120 and the copy
/// landed at x = 90.
#[test]
fn a_reference_spaced_pattern_of_a_cylinder_placed_by_an_edge_measures_from_it_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [40, 60, 0], "length": 10, "width": 10, "height": 10, "body_name": "Stop"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 5, "base": [20, 20, 10], "axis": "Z", "body_name": "Peg",
               "references": [{"edge": [-100, 10, 10], "distance": 120}]}),
    );
    let peg = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate", "Peg"], "translate": [-50, 0, 0]}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": [peg], "dir1": [1, 0, 0], "count1": 2, "reference1": {"edge": [40, 65, 10]}, "offset1": 0}),
    );
    let copy = last_body(&s);
    assert!((min_x(&s, &copy) - 37.0).abs() < 1e-6, "{copy} at {}", min_x(&s, &copy));
}

/// #32379 review: a Cylinder placed by a reference edge that a later Fillet rounds away is still
/// mirrored, from the model before it ran, where its edge is as drawn: the plate and peg move -50,
/// the edge is filleted, and the mirror's copy is at x = 30 (lowest x 27). Before, the carry
/// looked the edge up in the model now and the copy failed.
#[test]
fn a_mirrored_cylinder_whose_reference_edge_is_filleted_away_still_copies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-100, 0, 0], "length": 200, "width": 40, "height": 10, "body_name": "Plate"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 3, "height": 5, "base": [20, 20, 10], "axis": "Z", "body_name": "Peg",
               "references": [{"edge": [-100, 10, 10], "distance": 120}]}),
    );
    let peg = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate", "Peg"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[-150, 10, 10]], "radius": 2}));
    run(&mut s, "solid.mirror", json!({"features": [peg], "plane": "YZ"}));
    let copy = last_body(&s);
    assert!((min_x(&s, &copy) - 27.0).abs() < 1e-6, "{copy} at {}", min_x(&s, &copy));
}

/// The hole centres `inspect.holes` reports, sorted by x then y, rounded to 1e-6.
fn hole_centres(s: &mut Session) -> Vec<[f64; 2]> {
    let report = run(s, "inspect.holes", json!({}));
    let mut out: Vec<[f64; 2]> = report["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| {
            let c = &h["center"];
            let r = |v: &serde_json::Value| (v.as_f64().unwrap() * 1e6).round() / 1e6;
            [r(&c[0]), r(&c[1])]
        })
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// #32379: a feature Mirror after the body was moved copies the feature where it is now. The
/// hole is drawn at x = 20 on a 100 mm plate, the plate moved by -50 (hole at x = -30), and the
/// hole mirrored over YZ: the copy is at x = +30. Before, it was mirrored where it was drawn and
/// landed at x = -20, next to the original.
#[test]
fn a_feature_mirrored_after_a_move_is_mirrored_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// `mirror-after-move-0.64.0.sc` was saved by SolidCraft 0.64.0 from the design above (#32379),
/// when the Mirror placed its copy from the hole's drawn spot, at x = -20. Opened now, the saved
/// model is shown as it was, the rebuild beside the window says the plate came out differently and
/// keeps it, and Undo shows it rebuilt, with the copy at x = 30.
#[test]
fn a_feature_mirrored_after_a_move_saved_by_0_64_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-after-move-0.64.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = hole_centres(&mut opened);
    assert!(saved.contains(&[-20.0, 20.0]) && !saved.contains(&[30.0, 20.0]), "shown as 0.64.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    assert_eq!(hole_centres(&mut opened), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(hole_centres(&mut opened), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// Only a design with a Mirror or Pattern of features after an in-place Move needs the Moves'
/// records in its saved model (#32379): a model cache saved without them (by an older build) is
/// still adopted for a design with a Move and no such copier, and is evaluated again once a copier
/// follows the Move.
#[test]
fn only_a_copier_after_a_move_needs_the_moves_records_in_the_saved_model() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    assert!(saved.records.get("move_records").is_none(), "no copier: no mark");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &saved).is_ok(), "a Move alone is adopted as before");
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    let mut old_cache = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    assert!(old_cache.records.get("move_records").is_some(), "a copier after the Move: marked");
    assert!(saved_moves(&old_cache) > 0, "a copier after the Move: its record is kept");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &old_cache).is_ok());
    old_cache.records.as_object_mut().unwrap().remove("move_records");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &old_cache).is_err(), "saved without the records: evaluated again");
}

/// How many saved states hold Move records.
fn saved_moves(saved: &solidcraft_doc::SavedModel) -> usize {
    saved.records["states"].as_array().expect("saved states").iter().filter(|st| st.get("moved").is_some()).count()
}

/// With no feature copy after its Move, the saved states keep no Move record (they would grow
/// with the Moves times the later states), and the model is adopted without them. A Mirror added
/// afterwards changes the Move's fingerprint, so the model is evaluated again from the Move, with
/// its record, and the copy lands at X +30 (#32379 review).
#[test]
fn a_mirror_added_to_a_model_saved_without_move_records_rebuilds_from_the_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    assert_eq!(saved_moves(&saved), 0, "no copier: the states keep no Move record");
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("no copier: adopted without the records");
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379: the same for a turn. The plate, centred on the origin, is turned a half turn about Z,
/// so the hole drawn at (20, 10) is at (-20, -10), and mirrored over YZ its copy is at
/// (20, -10). Before, the copy was the image of the drawn spot, (-20, 10).
#[test]
fn a_feature_mirrored_after_a_turn_is_mirrored_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-50, -20, 0], "length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 10, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "axis": [0, 0, 1], "angle": "180 deg"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-20.0, -10.0], [20.0, -10.0]]);
}

/// #32379: a feature pattern after a Move has the same cause. The hole at x = -30 after the Move,
/// patterned twice 30 mm along X, has its copy at x = 0. Before, the copy was placed from the
/// drawn spot, at x = 50, on the plate's end face, and no second hole was cut.
#[test]
fn a_feature_patterned_after_a_move_is_patterned_from_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [0.0, 20.0]]);
}

/// #32379 review: a Fillet between the Move and the Mirror rebuilds the body without the Move's
/// frame, which the first fix read the motion from, so the copy fell back to x = -20. The Move's
/// own record carries it: the copy is at x = +30 with the Fillet as without it.
#[test]
fn a_feature_mirrored_after_a_move_and_a_fillet_is_mirrored_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 40, 10]], "radius": 2}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: a Mirror of a Mirror carries each copy at its own level. The hole is drawn at
/// (20, 10) on a centred plate, mirrored over YZ to (-20, 10), and the plate is then moved by
/// +10, so the holes are at 30 and -10. Mirroring the first Mirror over YZ copies its hole where
/// it is now, -10, to +10. Carrying the copy only at its leaf put it at +30, on the moved
/// original.
#[test]
fn a_mirror_of_a_mirror_after_a_move_is_mirrored_where_the_inner_copy_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-50, -20, 0], "length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 10, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["Mirror1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-10.0, 10.0], [10.0, 10.0], [30.0, 10.0]]);
}

/// #32379 review: a moved copy replays the bodies as they are now, so a later Move has carried it
/// already. A 10 mm cube centred at x = 20 is copied 30 mm along Y, both cubes are then moved
/// +10 along X, and the copy step is mirrored over YZ: its copy is the image of the moved copy,
/// x from -35 to -25. Carrying it by the Move again put it at -45.
#[test]
fn a_mirror_of_a_moved_copy_is_not_carried_by_a_later_move_twice() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [15, -5, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [0, 30, 0], "copy": true}));
    let copy = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Body1", copy], "translate": [10, 0, 0]}));
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": ["Move1"], "plane": "YZ"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 1);
    let mirrored = st.bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &mirrored) + 35.0).abs() < 1e-6, "{}", min_x(&s, &mirrored));
}

/// #32379 review: the Pattern's selection markers take the copies where replay puts them. The
/// hole at x = -30 after the Move, patterned twice 30 mm along X: the copy's marker is at x = 0,
/// where the copy is cut, not at x = 50, where the drawn spot was patterned to.
#[test]
fn a_patterns_markers_after_a_move_are_where_the_copies_are() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    let hole = s.doc.features.iter().find(|f| f.name == "Hole1").map(|f| f.id).unwrap();
    let pattern: solidcraft_doc::PatternKind =
        serde_json::from_value(serde_json::json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "30"})).unwrap();
    let st = s.model.state();
    let info = solidcraft_doc::pattern_marker_info(&s.doc, &st, 0, &pattern, &[solidcraft_doc::FeatureId(hole)], &[], &[]).unwrap();
    let mut xs: Vec<f64> = info.markers.iter().map(|m| (m.positions[0].x * 1e6).round() / 1e6).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    // the markers are the copies'; the source hole has none
    assert_eq!(xs, vec![0.0]);
}

/// #32379 review: renaming the moved body keeps its Move's record on it. The plate is moved by
/// -50 and renamed before the hole is mirrored over YZ: the copy is at x = +30. Before, the record
/// still named the old body, so the Move was not found and the copy landed at x = -20.
#[test]
fn a_feature_mirrored_after_a_move_and_a_rename_is_mirrored_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "body.rename", json!({"body": "Body1", "name": "Lid"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: a Move that lists the body twice moves it twice, and its copies follow both.
/// Listed twice with -25, the plate moves by -50 (hole at x = -30) and the mirrored copy is at
/// x = +30. Before, the copy was carried once, by -25, and landed at x = +5.
#[test]
fn a_feature_mirrored_after_a_move_that_lists_the_body_twice_follows_both_motions() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1", "Body1"], "translate": [-25, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: the Move's motion is that of the body's own geometry, in its component's frame,
/// and the copies are placed in the root's: it is taken into the root's frame first. A plate centred
/// on the origin in a component turned a quarter turn about Z, its hole drawn at local (20, 10) and
/// moved +10 along local X, is at world (-10, 30); mirrored over the root's YZ its copy is at
/// (10, 30). Composing the local motion with the root's mirror as it stands misplaces the copy.
#[test]
fn a_feature_in_a_turned_component_mirrored_after_a_move_is_mirrored_where_it_is_now() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let occ = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [-50, -20, 0], "length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 10, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [10, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-10.0, 30.0], [10.0, 30.0]]);
}

/// #32379 review: a body transfer after the Mirror does not stop the Mirror's copy from following
/// the Move before it: only a transfer between the source and the Mirror carries the copies
/// itself. The hole at x = -30 after the Move is mirrored to x = +30, and the plate is then moved
/// into a component, where it keeps its place. This pins the behaviour asked for in review; the
/// code before the round's fixes gives the same answer here (the copier's own walk already
/// stopped at it), so it guards against a later change rather than proving that round.
#[test]
fn a_body_transfer_after_the_mirror_keeps_the_copy_where_the_feature_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Body1"], "component": "Part"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: a moved copy nested under a Mirror is not carried twice. A 10 mm cube centred at
/// x = 0 is copied +20 (x = 20), the copy step is mirrored over YZ (x = -20), all three cubes move
/// +10, and the first Mirror is mirrored over YZ: its copy is the image of the mirrored cube where
/// it is now (x = -10), centred at x = 10. The enclosing Mirror's carry of +10 applied on top of
/// the moved copy, which already holds the Move, put it at x = 20.
#[test]
fn a_mirror_of_a_mirrored_moved_copy_is_the_image_of_where_the_copy_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [20, 0, 0], "copy": true}));
    let copy = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.mirror", json!({"features": ["Move1"], "plane": "YZ"}));
    let image = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &image) + 25.0).abs() < 1e-6, "{}", min_x(&s, &image));
    run(&mut s, "solid.move", json!({"bodies": ["Body1", copy, image], "translate": [10, 0, 0]}));
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": ["Mirror1"], "plane": "YZ"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 1);
    let mirrored = st.bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &mirrored) - 5.0).abs() < 1e-6, "{}", min_x(&s, &mirrored));
}

/// #32379 review: an edited Pattern's markers follow only the Moves before it, as its replay does.
/// The hole at x = -30 after the Move is patterned twice 30 mm along X (the copy at x = 0); the
/// plate itself is then moved into a component, a body transfer later in the timeline. The edit's
/// markers stay at x = 0, where replay cuts the copy. Planned to the end of the timeline, the
/// transfer of the plate turns the carry off, and the marker would be drawn at x = 50.
#[test]
fn an_edited_patterns_markers_ignore_a_body_transfer_after_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    let p = json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30});
    run(&mut s, "solid.pattern.rectangular", p.clone());
    let pattern = s.doc.features.last().map(|f| f.id).unwrap();
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Body1"], "component": "Part"}));
    let info = s.pattern_marker_info_for_edit("solid.pattern.rectangular", &p, Some(pattern)).unwrap();
    let mut xs: Vec<f64> = info.markers.iter().map(|m| (m.positions[0].x * 1e6).round() / 1e6).collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    assert_eq!(xs, vec![0.0]);
}

/// #32379 review: a body transfer of another body between the hole and its Mirror leaves the
/// plate's Move to carry the copy. The hole at x = 20 on the plate is at x = -30 after the plate's
/// Move by -50; a second body is then moved into a component, and the hole is mirrored over YZ:
/// the copy is at x = +30. Before, any transfer between them turned the carry off, so the copy
/// was the image of the drawn hole, at x = -20.
#[test]
fn a_transfer_of_another_body_leaves_the_mirrored_copy_carried() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10}));
    let other = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.move_bodies", json!({"bodies": [other], "component": "Part"}));
    run(&mut s, "solid.mirror", json!({"features": ["Hole1"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: a new body's copies follow its own Moves, whatever other bodies stand beside it.
/// The box drawn at x = 15..25 is moved by +10 while a second box stays where it is; the Mirror
/// of the box feature over YZ is at x = -35..-25. Before, the box's scope was every body there,
/// whose Moves differ, so the carry was turned off and the copy was at x = -25..-15.
#[test]
fn a_new_bodys_mirror_follows_its_own_move_beside_a_body_that_stays() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [15, -5, 0], "length": 10, "width": 10, "height": 10}));
    let moved = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let boxed = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.box", json!({"corner": [200, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.move", json!({"bodies": [moved], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [boxed], "plane": "YZ"}));
    let image = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &image) + 35.0).abs() < 1e-6, "{}", min_x(&s, &image));
}

/// #32379 review: a Pattern spaced to a reference measures from where the Moves carried its seed.
/// The hole drawn at x = 20 is at x = -30 after the plate's Move by -50; two copies toward the
/// plate's right edge (x = 50), 10 mm short of it, put the second at x = 40. Before, the spacing
/// was measured from the drawn hole (20 mm) and then carried by -50, so the copy was at x = -10.
#[test]
fn a_reference_spaced_pattern_after_a_move_measures_from_the_moved_seed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-50, 0, 0]}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole1"], "dir1": [1, 0, 0], "count1": 2, "reference1": {"edge": [50, 20, 10]}, "offset1": 10}),
    );
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [40.0, 20.0]]);
}

/// #32379 review: the nested case of `a_mirror_of_a_mirrored_moved_copy_is_the_image_of_where_the_copy_is`
/// in a component turned a quarter turn about Z, so the inner copier's rewind and the outer carry
/// are both taken into the root's frame. In the component a box at local x = -5..5 is copied +20
/// along local X, the copy mirrored over the local YZ (local x = -25..-15), and all three bodies
/// moved +10 along local X (the image at local x = -15..-5). Turned, the image is at world
/// y = -15..-5. Mirroring the inner Mirror over the root's XZ puts its copy at world y = 5..15.
#[test]
fn a_nested_mirror_in_a_turned_component_is_the_image_of_where_the_copy_is() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let occ = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [20, 0, 0], "copy": true}));
    let copy = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.mirror", json!({"features": ["Move1"], "plane": "YZ"}));
    let image = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Body1", copy, image], "translate": [10, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": ["Mirror1"], "plane": "XZ"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 1);
    let mirrored = st.bodies.last().map(|b| b.name.clone()).unwrap();
    // the copy's centre in the world, wherever the copy is kept
    let measured = run(&mut s, "inspect.measure", json!({"bodies": [mirrored]}));
    let centre = &measured["bodies"][0]["center_of_mass"];
    let (x, y) = (centre[0].as_f64().unwrap_or(f64::NAN), centre[1].as_f64().unwrap_or(f64::NAN));
    assert!(x.abs() < 1e-6 && (y - 10.0).abs() < 1e-6, "{x}, {y}: {measured}");
}

/// #32379 review: a feature that names no bodies is carried by the Moves of its own component's
/// bodies; an earlier body in another component that stays put does not stop the carry. The hole
/// drawn at x = 20, the plate moved by -50: mirrored over YZ, the holes are at x = -30 and +30.
/// Before, the other component's box counted as one of the hole's bodies, the Move did not move
/// it, and the copy was the image of the drawn hole (x = -20).
#[test]
fn a_body_in_another_component_that_stays_leaves_the_mirrored_copy_carried() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Other", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10}));
    let plate = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6.6, "depth": 10}));
    let hole = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [plate], "translate": [-50, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [hole], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// #32379 review: a new body made by a feature that keeps `targets` from an earlier operation
/// follows its own Moves, not those of the bodies it names. The cylinder made at x = 15..25 as a
/// new body, with `targets` naming the plate, stays where it is while the plate moves by +10; its
/// Mirror over YZ is at x = -25..-15. Before, the targets' motion carried it to x = -35..-25.
#[test]
fn a_new_body_keeping_targets_is_mirrored_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 40, "height": 10}));
    let plate = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Sketch1", "distance": 10, "operation": "new", "targets": [plate]}));
    let made = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [plate], "translate": [10, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [made], "plane": "YZ"}));
    let image = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    assert!((min_x(&s, &image) + 25.0).abs() < 1e-6, "{}", min_x(&s, &image));
}

/// #32379 review: a Fillet that names its body follows that body's Moves alone. The plate's
/// edge at x = 0 is filleted by name, a second box beside it stays, and the plate alone is moved
/// by +20, so the filleted edge is at x = 20. Mirrored over x = 70, the copy rounds the plate's
/// other edge, at x = 120: the plate loses two fillets' worth, 2 (4 - pi) 40 mm^3. Before, the
/// Fillet's scope was every body made before it, whose Moves differ, so the carry was dropped
/// and the copy was the image of the drawn edge, at x = 140, off the plate.
#[test]
fn a_fillet_naming_its_body_is_mirrored_where_that_body_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.fillet", json!({"body": "Plate", "radius": 2, "edges": [[0, 20, 10]]}));
    let fillet = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [20, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [fillet], "plane": {"origin": [70, 0, 0], "normal": [1, 0, 0]}}));
    let b = s.model.state().body("Plate").map(|b| b.body.clone()).unwrap();
    let m = solidcraft_kernel::measure(&b).unwrap();
    let expected = 40_000.0 - 2.0 * (4.0 - std::f64::consts::PI) * 40.0;
    assert!((m.volume - expected).abs() < 1e-3, "{} vs {expected}", m.volume);
    assert!((m.bbox.min.x - 20.0).abs() < 1e-6 && (m.bbox.max.x - 120.0).abs() < 1e-6, "{:?}", m.bbox);
}

/// #32379 review: an Offset Face that names its body follows that body's Moves alone, as a
/// Fillet does. The plate's end face at x = 0 is pushed out 2 mm by name, a second box beside it
/// stays, and the plate alone is moved by +20 (x = 18 to 120). Mirrored over x = 70, the copy
/// pushes out the plate's other end face, at x = 120, to x = 122: 41,600 mm^3. Before, the scope
/// was every body made before it, whose Moves differ, so the carry was dropped and the copy's
/// pick was the image of the drawn face, at x = 140, off the plate.
#[test]
fn an_offset_face_naming_its_body_is_mirrored_where_that_body_is_now() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [300, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.offset_face", json!({"body": "Plate", "faces": [[0, 20, 5]], "distance": 2}));
    let offset = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [20, 0, 0]}));
    run(&mut s, "solid.mirror", json!({"features": [offset], "plane": {"origin": [70, 0, 0], "normal": [1, 0, 0]}}));
    let b = s.model.state().body("Plate").map(|b| b.body.clone()).unwrap();
    let m = solidcraft_kernel::measure(&b).unwrap();
    assert!((m.volume - 41_600.0).abs() < 1e-3, "{}", m.volume);
    assert!((m.bbox.min.x - 18.0).abs() < 1e-6 && (m.bbox.max.x - 122.0).abs() < 1e-6, "{:?}", m.bbox);
}

#[test]
fn joined_mirror_saved_piece_survives_merging_and_rebuild() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [2, 0, 0], "length": 2, "width": 4, "height": 3, "body_name": "Block", "name": "Seed"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ", "combine": true, "name": "Twin"}));
    assert!(s.model.state().body("Block (2)").is_some());
    run(&mut s, "solid.offset_face", json!({"body": "Block (2)", "faces": [[-4, 2, 1]], "distance": 1, "name": "Grow"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Block (2)"], "operation": "join", "name": "Together"}));
    // The seed now crosses the mirror plane. Its union with its reflection spans
    // x = -3..3, y = 0..4, z = 0..3. Growing the left wall by 1 adds 12 mm³.
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"corner": [-1, 0, 0], "length": "4"}}));
    for _ in 0..2 {
        // Cold replay must resolve the saved copy name too, without rewriting it.
        s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(&mut s, "timeline.compute_all", json!({}));
        for name in ["Twin", "Grow", "Together"] {
            let feature = s.doc.features.iter().find(|f| f.name == name).unwrap();
            assert_eq!(s.model.result(feature.id).unwrap().error, None, "{name}");
        }
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let body = &state.body("Block").unwrap().body;
        assert!(body.is_manifold_solid().unwrap());
        let measured = solidcraft_kernel::measure(body).unwrap();
        assert!((measured.volume - 84.0).abs() < 1e-6, "{}", measured.volume);
    }
}

/// A box beside the YZ plane, joined with its mirror image as two pieces, `Block` and `Block (2)`.
fn two_piece_mirror(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [2, 0, 0], "length": 2, "width": 4, "height": 3, "body_name": "Block", "name": "Seed"}));
    run(s, "solid.mirror", json!({"bodies": ["Block"], "plane": "YZ", "combine": true, "name": "Twin"}));
    assert!(s.model.state().body("Block (2)").is_some());
}

/// Widen the seed across the mirror plane: the union then spans x = -3..3, y = 0..4, z = 0..3.
fn merge_the_pieces(s: &mut Session) {
    run(s, "timeline.edit", json!({"feature": "Seed", "set": {"corner": [-1, 0, 0], "length": "4"}}));
}

fn assert_one_block(s: &Session, volume: f64) {
    for f in &s.doc.features {
        assert_eq!(s.model.result(f.id).unwrap().error, None, "{}", f.name);
    }
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Block").unwrap().body;
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - volume).abs() < 1e-6, "{}", measured.volume);
}

#[test]
fn a_tool_feature_still_joins_after_the_named_mirror_piece_merges() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    // 1 mm cube that stands 1 mm above the widened block, so it adds 1 mm³ to 6 x 4 x 3 = 72.
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 2], "length": 1, "width": 1, "height": 2, "operation": "new", "body_name": "Peg", "name": "PegBox"}),
    );
    run(
        &mut s,
        "solid.combine",
        json!({"target": "Block", "tools": ["Block (2)"], "tool_features": ["PegBox"], "operation": "join", "name": "Together"}),
    );
    merge_the_pieces(&mut s);
    assert_one_block(&s, 73.0);
}

#[test]
fn a_replayed_mirror_still_knows_the_piece_it_merged() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 1, "width": 1, "height": 1, "body_name": "Post", "name": "PostBox"}));
    two_piece_mirror(&mut s);
    run(&mut s, "solid.offset_face", json!({"body": "Block (2)", "faces": [[-4, 2, 1]], "distance": 1, "name": "Grow"}));
    merge_the_pieces(&mut s);
    // The mirror does not read the post: its cached change is replayed. Then Grow is rebuilt.
    run(&mut s, "timeline.edit", json!({"feature": "PostBox", "set": {"length": "2"}}));
    run(&mut s, "timeline.edit", json!({"feature": "Grow", "set": {"distance": "2"}}));
    for f in &s.doc.features {
        assert_eq!(s.model.result(f.id).unwrap().error, None, "{}", f.name);
    }
    // 6 x 4 x 3 = 72, and the 4 x 3 wall pushed 2 mm adds 24.
    let state = s.model.state();
    let body = &state.body("Block").unwrap().body;
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - 96.0).abs() < 1e-6, "{}", measured.volume);
}

#[test]
fn a_mirror_listing_a_body_twice_records_the_piece_it_merged() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Block (2)"], "operation": "join", "name": "Together"}));
    // The command refuses a body listed twice; a saved design can hold one.
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::Mirror { bodies, .. } = &mut f.kind {
            let again = bodies.first().cloned();
            bodies.extend(again);
        }
    }
    let mut s = Session::new(doc);
    merge_the_pieces(&mut s);
    // The one block of 6 x 4 x 3, which `Together` finds in one piece already.
    assert_one_block(&s, 72.0);
}

/// Every feature of `s` builds, and its body `name` holds `volume`.
fn assert_builds(s: &Session, name: &str, volume: f64) {
    for f in &s.doc.features {
        assert_eq!(s.model.result(f.id).unwrap().error, None, "{}", f.name);
    }
    let state = s.model.state();
    let body = &state.body(name).unwrap().body;
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - volume).abs() < 1e-6, "{name}: {}", measured.volume);
}

#[test]
fn a_sketch_on_a_mirrored_piece_keeps_its_face_when_the_piece_merges() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    // The wall at x = -4 of the piece, which is at x = -3 once the pieces merge.
    run(&mut s, "sketch.create", json!({"plane": {"face": [-4, 2, 1]}, "project_edges": false, "name": "OnWall"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnWall", "distance": 2, "operation": "new", "body_name": "Post"}));
    merge_the_pieces(&mut s);
    // 1 x 1 mm, 2 mm out from the wall: x = -5..-3, never out of the wall across the plane.
    assert_builds(&s, "Post", 2.0);
    let state = s.model.state();
    let post = solidcraft_kernel::measure(&state.body("Post").unwrap().body).unwrap();
    assert!((post.centroid.x + 4.0).abs() < 1e-6, "{:?}", post.centroid);
}

#[test]
fn an_extrude_that_names_a_mirrored_piece_works_on_the_body_it_merged_into() {
    // 0.5 x 1 mm in the piece before and after: x = -2.75..-2.25, y = 1..2, from z = 0.
    // Cut 3 mm deep it takes 1.5 of the 72 mm³; joined 4 mm high it stands 1 mm out, 0.5 mm³.
    for (operation, distance, volume) in [("cut", 3, 70.5), ("join", 4, 72.5)] {
        let mut s = Session::default();
        two_piece_mirror(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Flat"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-2.75, 1], "p1": [-2.25, 2]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Flat", "distance": distance, "operation": operation, "targets": ["Block (2)"]}));
        merge_the_pieces(&mut s);
        assert_one_block(&s, volume);
    }
}

#[test]
fn a_fillet_on_a_mirrored_piece_rounds_the_body_it_merged_into() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.fillet", json!({"body": "Block (2)", "edges": [[-4, 0, 1.5]], "radius": 1}));
    merge_the_pieces(&mut s);
    // A 1 mm round along the 3 mm edge takes 3 (1 - pi / 4) of the 72 mm³.
    assert_one_block(&s, 72.0 - 3.0 * (1.0 - std::f64::consts::FRAC_PI_4));
}

#[test]
fn a_body_listed_beside_its_merged_piece_is_scaled_and_moved_once() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.scale", json!({"bodies": ["Block", "Block (2)"], "factor": 2}));
    merge_the_pieces(&mut s);
    // 72 mm³ twice as large each way once, not twice: 72 x 8.
    assert_one_block(&s, 576.0);

    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.move", json!({"bodies": ["Block", "Block (2)"], "translate": [0, 0, 10]}));
    merge_the_pieces(&mut s);
    assert_one_block(&s, 72.0);
    // z = 0..3 has its middle at 1.5, and one move puts it 10 mm higher.
    let state = s.model.state();
    let whole = solidcraft_kernel::measure(&state.body("Block").unwrap().body).unwrap();
    assert!((whole.centroid.z - 11.5).abs() < 1e-6, "{:?}", whole.centroid);
}

#[test]
fn removing_a_mirrored_piece_never_removes_the_body_it_merged_into() {
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.remove", json!({"bodies": ["Block (2)"], "name": "Gone"}));
    merge_the_pieces(&mut s);
    assert!(s.model.state().body("Block").is_some());
}

/// The order of steps in #19104: a joined mirror, Offset Face on the piece, a sketch on a cap
/// of the source, and an extrude from it. Offset Face now works on the source, and moves another
/// face than the sketch's.
#[test]
fn a_sketch_on_the_source_keeps_its_cap_after_an_offset_face_on_the_merged_piece() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 2], "length": 4, "width": 2, "height": 3, "body_name": "Block", "name": "Seed"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "XY", "combine": true, "name": "Twin"}));
    run(&mut s, "solid.offset_face", json!({"body": "Block (2)", "faces": [[2, 1, -5]], "distance": 1, "name": "Grow"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [2, 1, 5]}, "project_edges": false, "name": "OnCap"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [1, 1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnCap", "distance": 1, "operation": "new", "body_name": "Post"}));
    // The seed is z = -1..3 now, one block of z = -3..3 with its image, and Grow adds 1 mm below.
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"corner": [0, 0, -1], "height": "4"}}));
    assert_builds(&s, "Block", 4.0 * 2.0 * 7.0);
    // 1 x 1 x 1 mm on the cap, which is at z = 3.
    assert_builds(&s, "Post", 1.0);
    let state = s.model.state();
    let post = solidcraft_kernel::measure(&state.body("Post").unwrap().body).unwrap();
    assert!((post.centroid.z - 3.5).abs() < 1e-6, "{:?}", post.centroid);
}

/// The design of #19104: a round bar joined with its mirror image, an Offset Face on a round wall,
/// a sketch on the source's cap, and a cut and a new body from it. The bar's length changes after
/// the sketch is drawn, so only the cap's own mark finds it, not the place it was in.
///
/// Where the two bars cross at an angle, the wall moved by 0.01 mm leaves two slivers of
/// 0.0001 mm² level with the image's cap. They carry its mark, so they were joined to it, and where
/// that failed every cap lost its mark and the sketch its face.
#[test]
fn a_sketch_on_a_round_cap_keeps_it_when_a_round_wall_is_offset() {
    // Two bars of radius 4 on one axis, and two of radius 2.5 crossing at the mirror plane. The
    // pick is on the wall that moves. The cap is at `cap`, facing along `normal`, and moves by
    // `further` along it when the bar's length becomes `longer`.
    let level = json!({"plane": "XY", "offset": -1, "name": "S"});
    let slanted = json!({"plane": {"origin": [0, 0, 0], "x_dir": [0.6, -0.8, 0], "y_dir": [0, 0, 1]}, "name": "S"});
    let up = json!({"sketch": "S", "distance": 3, "operation": "new", "body_name": "Block", "name": "Seed"});
    let both = json!({"sketch": "S", "distance": 6, "direction": "symmetric", "convention": "total_distance", "operation": "new", "body_name": "Block", "name": "Seed"});
    for (sketch, centre, radius, seed, mirror, wall, by, cap, normal, longer, further) in [
        (level, [0.0, 0.0], 4.0, up, "XY", [4.0, 0.0, 1.5], 1.0, Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 1.0), "4", 1.0),
        (slanted, [-6.0, 6.0], 2.5, both, "YZ", [3.6, 4.8, 8.5], 0.01, Vec3::new(-6.0, 3.0, 6.0), Vec3::new(-0.8, -0.6, 0.0), "6.5", 0.25),
    ] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", sketch);
        run(&mut s, "sketch.circle.center", json!({"center": centre, "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", seed);
        run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": mirror, "combine": true, "name": "Twin"}));
        run(&mut s, "solid.offset_face", json!({"body": "Block", "faces": [wall], "distance": by, "name": "Grow"}));
        run(&mut s, "timeline.suppress", json!({"feature": "Grow", "suppressed": true}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [cap.x, cap.y, cap.z]}, "project_edges": false, "name": "OnCap"}));
        // 1 x 1 mm in the middle of the cap.
        let corner = |out: f64| centre.map(|c| c + out);
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": corner(-0.5), "p1": corner(0.5)}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "OnCap", "distance": -0.4, "operation": "cut", "name": "Pocket"}));
        run(&mut s, "solid.extrude", json!({"sketch": "OnCap", "distance": 1, "operation": "new", "body_name": "Post"}));
        run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"extent.distance": longer}}));
        run(&mut s, "timeline.suppress", json!({"feature": "Grow", "suppressed": false}));
        // 1 x 1 x 1 mm out from the cap where it is now.
        assert_builds(&s, "Post", 1.0);
        let block = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
        let post = solidcraft_kernel::measure(&s.model.state().body("Post").unwrap().body).unwrap();
        assert!(((post.centroid - cap).dot(normal) - further - 0.5).abs() < 1e-6, "{:?}", post.centroid);
        // The pocket takes 1 x 1 x 0.4 mm.
        let cut = block(&s);
        run(&mut s, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
        let whole = block(&s);
        assert!((whole - cut - 0.4).abs() < 1e-6, "{whole} less the pocket is {cut}");
    }
}

/// #32727: a Mirror of a Mirror of a body Pattern whose seed alone is moved between the two
/// Mirrors must copy where the inner Mirror placed its bodies, not where the seed is now.
/// Seed box at x = 5..15 (centre 10), body Pattern copy at +20 (x = 25..35, centre 30), inner
/// Mirror over YZ (centres -10 and -30), Move seed alone by +10 (seed now at centre 20), outer
/// Mirror of the inner Mirror over YZ: expected outer copies at centres 10 and 30.
#[test]
fn a_mirror_of_a_mirror_of_a_body_pattern_ignores_a_later_move_of_the_seed_alone() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
    let pat = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.mirror", json!({"features": [pat], "plane": "YZ"}));
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [10, 0, 0]}));
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": "YZ"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 2);
    let mut centres: Vec<f64> = st.bodies[before..].iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().centroid.x).collect();
    centres.sort_by(f64::total_cmp);
    assert!((centres[0] - 10.0).abs() < 1e-6 && (centres[1] - 30.0).abs() < 1e-6, "expected outer Mirror centres at [10, 30], got {centres:?}");
}

/// #32727: when a body Pattern's two bodies are moved differently after an inner Mirror AND
/// the inner Mirror's own copies are moved together by +4 in X (to centres -6 and -26), a
/// second Mirror over YZ puts its copies at centres +6 and +26, and preview markers for a
/// Pattern of the inner Mirror land at the moved inner Mirror copies' patterned positions.
#[test]
fn a_nested_mirror_and_pattern_markers_track_per_body_moves_after_inner_mirror() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Body1"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
    let pat_copy = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    let pat = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let before_inner = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": [pat], "plane": "YZ"}));
    let inner_bodies: Vec<String> = s.model.state().bodies[before_inner..].iter().map(|b| b.name.clone()).collect();
    let inner = s.doc.features.last().map(|f| f.name.clone()).unwrap();
    let inner_id = s.doc.features.last().map(|f| f.id).unwrap();
    // Move the Pattern's two bodies differently, and move the inner Mirror's copies together by +4.
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [10, 0, 0]}));
    run(&mut s, "solid.move", json!({"bodies": [pat_copy], "translate": [-5, 0, 0]}));
    run(&mut s, "solid.move", json!({"bodies": inner_bodies, "translate": [4, 0, 0]}));
    // Preview markers for a Pattern shifting the inner Mirror by +100 in Y: centres at x = -26 and -6.
    let pattern: solidcraft_doc::PatternKind =
        serde_json::from_value(serde_json::json!({"type": "rectangular", "dir1": [0, 1, 0], "count1": "2", "spacing1": "100"})).unwrap();
    let st = s.model.state();
    let info = solidcraft_doc::pattern_marker_info(&s.doc, &st, 0, &pattern, &[solidcraft_doc::FeatureId(inner_id)], &[], &[]).unwrap();
    let mut marker_xs: Vec<f64> = info.markers.iter().map(|m| m.positions[0].x).collect();
    marker_xs.sort_by(f64::total_cmp);
    assert_eq!(marker_xs.len(), 2, "{marker_xs:?}");
    assert!((marker_xs[0] + 26.0).abs() < 1e-6 && (marker_xs[1] + 6.0).abs() < 1e-6, "expected markers at [-26, -6], got {marker_xs:?}");
    // Outer Mirror over YZ places its copies at centres +6 and +26.
    let before = s.model.state().bodies.len();
    run(&mut s, "solid.mirror", json!({"features": [inner], "plane": "YZ"}));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), before + 2);
    let mut centres: Vec<f64> = st.bodies[before..].iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().centroid.x).collect();
    centres.sort_by(f64::total_cmp);
    assert!((centres[0] - 6.0).abs() < 1e-6 && (centres[1] - 26.0).abs() < 1e-6, "expected outer Mirror centres at [6, 26], got {centres:?}");
}

/// `nested-mirror-after-seed-move-0.65.0.sc` was saved by SolidCraft 0.65.0 (which includes
/// #32381) from the design in
/// [`a_mirror_of_a_mirror_of_a_body_pattern_ignores_a_later_move_of_the_seed_alone`] (#32727),
/// when the outer Mirror replayed the body Pattern after the seed-only Move of Body1 (+10) and
/// shifted the outer copy of Body1 to x = 20 (leaving the outer copies at x = 20 and 30). Opened
/// now, the saved model is shown as it was, the rebuild beside the window says the shifted outer
/// copy came out differently and keeps it as saved, and Undo gives the new placement at [10, 30].
#[test]
fn a_nested_mirror_after_a_seed_move_saved_by_0_65_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/nested-mirror-after-seed-move-0.65.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let outer_centres = |s: &Session| -> Vec<f64> {
        let st = s.model.state();
        assert_eq!(st.bodies.len(), 6, "expected 6 bodies");
        let mut xs: Vec<f64> = st.bodies[4..].iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().centroid.x).collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    let saved = outer_centres(&opened);
    assert!((saved[0] - 20.0).abs() < 1e-6 && (saved[1] - 30.0).abs() < 1e-6, "shown as 0.65.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = outer_centres(&opened);
    assert!((kept[0] - saved[0]).abs() < 1e-6 && (kept[1] - saved[1]).abs() < 1e-6, "kept as saved: {kept:?} vs {saved:?}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = outer_centres(&opened);
    assert!((rebuilt[0] - 10.0).abs() < 1e-6 && (rebuilt[1] - 30.0).abs() < 1e-6, "after Undo, outer copies sit at [10, 30]: {rebuilt:?}");
}

/// #39643: an untargeted hole or cut carries its Pattern and Mirror copies by the body it
/// actually cut, even when a second untouched body in the design was not moved.
#[test]
fn untargeted_hole_and_cut_copies_follow_the_moved_body_with_a_second_body_present() {
    let setup = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 200, 0], "length": 20, "width": 20, "height": 10, "body_name": "Second", "operation": "new_body"}),
        );
        run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "H"}));
        run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [-50, 0, 0]}));
        s
    };

    // Rectangular Pattern: hole is at X = -30 after the Move, so the copy lands at X = 0 (not 50).
    let mut pat = setup();
    run(&mut pat, "solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    assert_eq!(hole_centres(&mut pat), vec![[-30.0, 20.0], [0.0, 20.0]]);

    // Mirror over YZ: hole is at X = -30 after the Move, so the copy lands at X = +30 (not -20).
    let mut mir = setup();
    run(&mut mir, "solid.mirror", json!({"features": ["H"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut mir), vec![[-30.0, 20.0], [30.0, 20.0]]);

    // Renaming the moved plate keeps the touched-body record aligned so the mirrored copy still
    // lands at X = +30.
    let mut renamed = setup();
    run(&mut renamed, "body.rename", json!({"body": "Plate", "name": "Lid"}));
    run(&mut renamed, "solid.mirror", json!({"features": ["H"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut renamed), vec![[-30.0, 20.0], [30.0, 20.0]]);

    // Untargeted box cut on Plate with Second unmoved: mirrored copy lands at X = +25..+35 (on
    // Plate at [-50, 50]), removing 2000 mm³ total instead of landing at X = -35..-25.
    let mut box_cut = Session::default();
    run(&mut box_cut, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
    run(
        &mut box_cut,
        "solid.box",
        json!({"corner": [0, 200, 0], "length": 20, "width": 20, "height": 10, "body_name": "Second", "operation": "new_body"}),
    );
    run(&mut box_cut, "solid.box", json!({"corner": [15, 15, 0], "length": 10, "width": 10, "height": 10, "operation": "cut", "name": "Slot"}));
    run(&mut box_cut, "solid.move", json!({"bodies": ["Plate"], "translate": [-50, 0, 0]}));
    run(&mut box_cut, "solid.mirror", json!({"features": ["Slot"], "plane": "YZ"}));
    let plate = box_cut.model.state().body("Plate").unwrap().body.clone();
    let vol = solidcraft_kernel::measure(&plate).unwrap().volume;
    assert!((vol - 38_000.0).abs() < 1e-3, "expected Plate volume 38000 after two 1000 mm³ cuts, got {vol}");
    // With the original slot at [-35, -25] and its YZ mirror at [+25, +35], the plate is symmetric in X.
    let cx = solidcraft_kernel::measure(&plate).unwrap().centroid.x;
    assert!(cx.abs() < 1e-6, "expected Plate symmetric about X=0, got centroid x={cx}");

    // Nested Mirror of an untargeted hole with Second unmoved: inner Mirror puts a hole at X = -20
    // on Plate (x = -150..150); moving Plate by -50 puts the two holes at -70 and -30 (Plate now
    // spans x = -200..100); outer Mirror over YZ copies the inner Mirror's copy to X = +70.
    let mut nested = Session::default();
    run(&mut nested, "solid.box", json!({"corner": [-150, 0, 0], "length": 300, "width": 40, "height": 10, "body_name": "Plate"}));
    run(
        &mut nested,
        "solid.box",
        json!({"corner": [0, 200, 0], "length": 20, "width": 20, "height": 10, "body_name": "Second", "operation": "new_body"}),
    );
    run(&mut nested, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "H"}));
    run(&mut nested, "solid.mirror", json!({"features": ["H"], "plane": "YZ", "name": "Inner"}));
    run(&mut nested, "solid.move", json!({"bodies": ["Plate"], "translate": [-50, 0, 0]}));
    run(&mut nested, "solid.mirror", json!({"features": ["Inner"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut nested), vec![[-70.0, 20.0], [-30.0, 20.0], [70.0, 20.0]]);

    // A hole that cuts two stacked plates (with a third untouched body beside them): moving both
    // cut plates together carries the copy; moving only one cut plate leaves no shared motion.
    let two_plates = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 10, "body_name": "Top"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, -10], "length": 100, "width": 40, "height": 10, "body_name": "Bottom", "operation": "new_body"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 200, 0], "length": 20, "width": 20, "height": 10, "body_name": "Third", "operation": "new_body"}),
        );
        run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 20, "name": "Through"}));
        s
    };
    let mut both_moved = two_plates();
    run(&mut both_moved, "solid.move", json!({"bodies": ["Top", "Bottom"], "translate": [-50, 0, 0]}));
    run(&mut both_moved, "solid.mirror", json!({"features": ["Through"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut both_moved), vec![[-30.0, 20.0], [-30.0, 20.0], [30.0, 20.0], [30.0, 20.0]]);

    let mut one_moved = two_plates();
    run(&mut one_moved, "solid.move", json!({"bodies": ["Top"], "translate": [-50, 0, 0]}));
    run(&mut one_moved, "solid.mirror", json!({"features": ["Through"], "plane": "YZ"}));
    assert_eq!(hole_centres(&mut one_moved), vec![[-30.0, 20.0], [-20.0, 20.0], [20.0, 20.0]]);

    // Inner Mirror combining an untargeted hole on A with a separate hole on B (both untargeted
    // and explicitly targeted): moving only A (-50) carries A's outer copy over X = 10 to +90
    // (2*10 - (-70)), while B's outer copy stays with B at +40 (2*10 - (-20)).
    for target_b in [false, true] {
        let mut mixed = Session::default();
        run(&mut mixed, "solid.box", json!({"corner": [-150, 0, 0], "length": 300, "width": 40, "height": 10, "body_name": "A"}));
        run(
            &mut mixed,
            "solid.box",
            json!({"corner": [-150, 100, 0], "length": 300, "width": 40, "height": 10, "body_name": "B", "operation": "new_body"}),
        );
        run(&mut mixed, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "HA"}));
        let hb_params = if target_b {
            json!({"position": [20, 120, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "HB", "participants": ["B"]})
        } else {
            json!({"position": [20, 120, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "HB"})
        };
        run(&mut mixed, "solid.hole", hb_params);
        run(&mut mixed, "solid.mirror", json!({"features": ["HA", "HB"], "plane": "YZ", "name": "Inner"}));
        run(&mut mixed, "solid.move", json!({"bodies": ["A"], "translate": [-50, 0, 0]}));
        run(&mut mixed, "solid.mirror", json!({"features": ["Inner"], "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
        let all = hole_centres(&mut mixed);
        let on_a: Vec<[f64; 2]> = all.iter().copied().filter(|c| c[1] == 20.0).collect();
        let on_b: Vec<[f64; 2]> = all.iter().copied().filter(|c| c[1] == 120.0).collect();
        assert_eq!(on_a, vec![[-70.0, 20.0], [-30.0, 20.0], [90.0, 20.0]], "target_b={target_b}");
        assert_eq!(on_b, vec![[-20.0, 120.0], [20.0, 120.0], [40.0, 120.0]], "target_b={target_b}");
    }
}

/// #39643: the hole's copies follow the plate it is in whenever the second body was made: after the
/// hole, before or after the Move (0.71.0 had these right), or first in the design, before the plate
/// (0.71.0 left the copies where the hole was drawn).
#[test]
fn copies_of_a_hole_follow_its_plate_whenever_the_second_body_is_made() {
    let plate = ("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 10, "body_name": "Plate", "operation": "new_body"}));
    let second =
        ("solid.box", json!({"corner": [0, 200, 0], "length": 20, "width": 20, "height": 10, "body_name": "Second", "operation": "new_body"}));
    let hole = ("solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "name": "H"}));
    let shift = ("solid.move", json!({"bodies": ["Plate"], "translate": [-50, 0, 0]}));
    let orders = [
        ("after the hole", [&plate, &hole, &second, &shift]),
        ("after the move", [&plate, &hole, &shift, &second]),
        ("first", [&second, &plate, &hole, &shift]),
    ];
    let mirror = ("solid.mirror", json!({"features": ["H"], "plane": "YZ"}), 30.0);
    let pattern = ("solid.pattern.rectangular", json!({"features": ["H"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}), 0.0);
    for (made, order) in orders {
        for (command, params, copy) in [&mirror, &pattern] {
            let mut s = Session::default();
            for (command, params) in order {
                run(&mut s, command, params.clone());
            }
            run(&mut s, command, params.clone());
            assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [*copy, 20.0]], "second body made {made}, {command}");
        }
    }
}

/// `mirror-after-one-body-moved-0.71.0.sc` was saved by the 0.71.0 release from the design of
/// #39643: a plate with an untargeted hole at x = 20, a second body, the plate alone moved by
/// -50, the hole mirrored over YZ. 0.71.0 put the copy at x = -20, next to the hole. The design
/// opens as saved, the rebuild says the plate came out differently, and Undo shows the copy at
/// x = 30.
#[test]
fn a_hole_mirrored_after_its_plate_alone_moved_saved_by_0_71_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirror-after-one-body-moved-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = hole_centres(&mut opened);
    assert_eq!(saved, vec![[-30.0, 20.0], [-20.0, 20.0]], "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    assert_eq!(hole_centres(&mut opened), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(hole_centres(&mut opened), vec![[-30.0, 20.0], [30.0, 20.0]]);
}

/// A 100 mm plate `Plate` on another, `Low`, with a hole `H` drilled through both at X = 20, and a
/// body `Third` the hole does not cut.
fn drilled_plates() -> Session {
    let mut s = Session::default();
    for (name, corner, size) in [("Plate", [0, 0, 0], [100, 40, 10]), ("Low", [0, 0, -10], [100, 40, 10]), ("Third", [0, 200, 0], [20, 20, 10])] {
        let [length, width, height] = size;
        run(
            &mut s,
            "solid.box",
            json!({"corner": corner, "length": length, "width": width, "height": height, "body_name": name, "operation": "new_body"}),
        );
    }
    run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 20, "name": "H"}));
    s
}

fn shift(s: &mut Session, bodies: &[&str], x: f64) {
    run(s, "solid.move", json!({"bodies": bodies, "translate": [x, 0, 0]}));
}

/// Two copies of `source`, 10 mm apart along -X, with `more` parameters of the Pattern.
fn pattern_back(s: &mut Session, source: &str, more: Value) -> Value {
    let mut params = json!({"features": [source], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 10});
    for (key, value) in more.as_object().unwrap() {
        params[key] = value.clone();
    }
    run(s, "solid.pattern.rectangular", params)
}

/// A Mirror `Inner` of the hole, to Y = 10 on both plates.
fn mirror_inner(s: &mut Session) -> Value {
    run(s, "solid.mirror", json!({"features": ["H"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}, "name": "Inner"}))
}

/// The note on copies of `source` that stay behind where `moved` moved.
fn left_behind(source: &str, moved: &str) -> String {
    format!(
        "copies of `{source}` are placed as if the bodies it changes had not moved ({moved} moved after it): copies follow only bodies of one component that move together"
    )
}

/// #39801: a hole drilled through two plates has no one motion where one of them was moved, or
/// each by a Move of its own. Its copies stay where they would be had neither moved, and the
/// Mirror or Pattern says so.
#[test]
fn copies_of_a_hole_through_plates_moved_apart_say_they_stay_behind() {
    // One plate moved: the copy is the image of the hole as drawn, X = -20.
    let mut s = drilled_plates();
    shift(&mut s, &["Plate"], -50.0);
    let reply = run(&mut s, "solid.mirror", json!({"features": ["H"], "plane": "YZ"}));
    assert_eq!(reply["warning"].as_str(), Some(left_behind("H", "`Plate`").as_str()), "{reply}");
    assert_eq!(hole_centres(&mut s), vec![[-30.0, 20.0], [-20.0, 20.0], [20.0, 20.0]]);

    let mut s = drilled_plates();
    shift(&mut s, &["Plate"], -50.0);
    let reply = pattern_back(&mut s, "H", json!({}));
    assert_eq!(reply["warning"].as_str(), Some(left_behind("H", "`Plate`").as_str()), "{reply}");

    // By the same amount, though each on its own.
    let mut s = drilled_plates();
    shift(&mut s, &["Plate"], -50.0);
    shift(&mut s, &["Low"], -50.0);
    let reply = pattern_back(&mut s, "H", json!({}));
    assert_eq!(reply["warning"].as_str(), Some(left_behind("H", "`Plate` and `Low`").as_str()), "{reply}");

    // The copies of a Mirror made before the Move stay behind too, by the bodies they cut.
    let mut s = drilled_plates();
    mirror_inner(&mut s);
    shift(&mut s, &["Plate"], -50.0);
    let reply = pattern_back(&mut s, "Inner", json!({}));
    assert_eq!(reply["warning"].as_str(), Some(left_behind("Inner", "`Plate`").as_str()), "{reply}");
}

/// Nothing is said of copies that follow their bodies, or have no Move to follow.
#[test]
fn copies_that_stay_with_their_plates_have_no_note() {
    for (what, moves) in [
        ("not moved", vec![]),
        ("together", vec![(vec!["Plate", "Low"], -50.0)]),
        ("another body", vec![(vec!["Third"], -50.0)]),
        ("out and back", vec![(vec!["Plate"], -50.0), (vec!["Plate"], 50.0)]),
    ] {
        let mut s = drilled_plates();
        for (bodies, x) in moves {
            shift(&mut s, &bodies, x);
        }
        let reply = pattern_back(&mut s, "H", json!({}));
        assert!(reply["warning"].is_null(), "{what}: {reply}");
    }
    let mut s = drilled_plates();
    let id = pattern_back(&mut s, "H", json!({}))["feature"].as_u64().unwrap();
    shift(&mut s, &["Plate"], -50.0);
    assert_eq!(s.model.result(id).unwrap().warning, None, "moved after the pattern");

    // Another plate in the hole's scope that it does not reach may move by itself.
    for scope in [json!({}), json!({"targets": ["Plate", "Low"]}), json!({"targets": ["*"]})] {
        let mut s = drilled_plates();
        let mut hole = json!({"position": [60, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 5, "name": "Blind"});
        if let Some(targets) = scope.get("targets") {
            hole["targets"] = targets.clone();
        }
        run(&mut s, "solid.hole", hole);
        shift(&mut s, &["Low"], -50.0);
        let reply = pattern_back(&mut s, "Blind", json!({}));
        assert!(reply["warning"].is_null(), "{scope}: {reply}");
    }
}

/// Copies left out of a Pattern are not behind: only one that is made is worth a note.
#[test]
fn only_copies_that_are_made_are_noted_as_left_behind() {
    let note = left_behind("H", "`Plate`");
    for (left_out, expected) in [
        (json!({"skip": [2]}), None),
        (json!({"skip_members": [[2, "H", 0]]}), None),
        (json!({"count1": 3, "skip": [2]}), Some(note.as_str())),
        (json!({"count1": 3, "skip_members": [[2, "H", 0]]}), Some(note.as_str())),
    ] {
        let mut s = drilled_plates();
        shift(&mut s, &["Plate"], -50.0);
        let reply = pattern_back(&mut s, "H", left_out.clone());
        assert_eq!(reply["warning"].as_str(), expected, "{left_out}: {reply}");
    }

    // The same of a Mirror's copies.
    for (left_out, expected) in [(json!({"skip": [2]}), None), (json!({"count1": 3, "skip": [2]}), Some(left_behind("Inner", "`Plate`")))] {
        let mut s = drilled_plates();
        mirror_inner(&mut s);
        shift(&mut s, &["Plate"], -50.0);
        let reply = pattern_back(&mut s, "Inner", left_out.clone());
        assert_eq!(reply["warning"].as_str(), expected.as_deref(), "{left_out}: {reply}");
    }
}

/// A Pattern of a Mirror that already said its copies stay behind copies them as they are: it has
/// nothing of its own to say.
#[test]
fn a_pattern_says_nothing_of_copies_its_source_left_behind() {
    let mut s = drilled_plates();
    shift(&mut s, &["Plate"], -10.0);
    let inner = mirror_inner(&mut s);
    assert_eq!(inner["warning"].as_str(), Some(left_behind("H", "`Plate`").as_str()), "{inner}");
    let outer = pattern_back(&mut s, "Inner", json!({}));
    assert!(outer["warning"].is_null(), "{outer}");
}

/// The same of a third Pattern, of a Pattern of a Mirror made before the Move.
#[test]
fn copies_nested_three_deep_say_they_stay_behind() {
    for (bodies, expected) in [(vec!["Plate"], true), (vec!["Plate", "Low"], false)] {
        let mut s = drilled_plates();
        mirror_inner(&mut s);
        pattern_back(&mut s, "Inner", json!({"name": "Middle"}));
        shift(&mut s, &bodies, 50.0);
        let reply = pattern_back(&mut s, "Middle", json!({"spacing1": 5}));
        let warning = reply["warning"].as_str().unwrap_or_default();
        assert_eq!(warning.contains(&left_behind("Middle", "`Plate`")), expected, "{bodies:?}: {reply}");
        assert_eq!(warning.contains("had not moved"), expected, "{bodies:?}: {reply}");
    }
}

/// A design saved before the note, with a Mirror of a hole through two plates of which one moved,
/// opens in a window as it was saved. Once this build has rebuilt it, the Mirror has the note and
/// the bodies are the same.
#[test]
fn a_saved_mirror_says_its_copies_stay_behind_once_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-mirrored-plates-moved-apart-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volumes = |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect() };
    let saved = volumes(&s);
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    let design = run(&mut s, "document.inspect", json!({}));
    let mirror = design["timeline"].as_array().unwrap().last().unwrap();
    assert_eq!(mirror["warning"].as_str(), Some(left_behind("H", "`Plate`").as_str()), "{mirror}");
    let rebuilt = volumes(&s);
    assert!(saved.len() == 2 && rebuilt.len() == 2, "{saved:?} {rebuilt:?}");
    assert!(saved.iter().zip(&rebuilt).all(|(a, b)| (a - b).abs() < 1e-6 * a), "{saved:?} {rebuilt:?}");
}

/// A round is no new body: one on both plates, of which one moved, stays behind like a hole. Its
/// copy rounds the edge it lands on, here the hole that was at X = 60.
#[test]
fn copies_of_a_fillet_on_plates_moved_apart_say_they_stay_behind() {
    for (bodies, expected) in [(vec!["Plate"], Some(left_behind("Rims", "`Plate`"))), (vec!["Plate", "Low"], None)] {
        let mut s = drilled_plates();
        for x in [40, 60] {
            run(&mut s, "solid.hole", json!({"position": [x, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 20}));
        }
        run(&mut s, "solid.fillet", json!({"edges": [[23, 20, 10], [23, 20, -10]], "radius": 1, "name": "Rims"}));
        shift(&mut s, &bodies, -20.0);
        let reply = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Rims"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}));
        assert_eq!(reply["warning"].as_str(), expected.as_deref(), "{bodies:?}: {reply}");
    }
}

/// Two plates 30 mm apart, each with holes along X, and one cosmetic thread, `Tapped`, on the first
/// hole of both.
fn tapped_plates() -> Session {
    let mut s = Session::default();
    for (name, z) in [("Upper", 0), ("Lower", -40)] {
        let plate = json!({"corner": [0, 0, z], "length": 120, "width": 40, "height": 10, "body_name": name, "operation": "new_body"});
        run(&mut s, "solid.box", plate);
        for x in [20, 40, 60, 80] {
            let hole = json!({"position": [x, 20, z + 10], "direction": [0, 0, -1], "diameter": 6, "depth": 10, "targets": [name]});
            run(&mut s, "solid.hole", hole);
        }
    }
    let faces = json!([{"body": "Upper", "point": [23, 20, 5]}, {"body": "Lower", "point": [23, 20, -35]}]);
    run(&mut s, "solid.thread", json!({"faces": faces, "name": "Tapped"}));
    s
}

/// The note, if any, that says copies stay behind, of a Pattern `name` of `features`: one copy, 20 mm along X.
fn left_behind_in_row(s: &mut Session, features: &[&str], name: &str) -> Option<String> {
    let row = json!({"features": features, "dir1": [1, 0, 0], "count1": 2, "spacing1": 20, "name": name});
    let reply = run(s, "solid.pattern.rectangular", row);
    reply["warning"].as_str().filter(|w| w.contains("had not moved")).map(str::to_string)
}

/// The same of one cosmetic thread on a hole in each plate, which changes no body.
#[test]
fn copies_of_a_thread_on_plates_moved_apart_say_they_stay_behind() {
    for (bodies, expected) in [(vec!["Upper"], Some(left_behind("Tapped", "`Upper`"))), (vec!["Upper", "Lower"], None)] {
        let mut s = tapped_plates();
        shift(&mut s, &bodies, -20.0);
        assert_eq!(left_behind_in_row(&mut s, &["Tapped"], "Row"), expected, "{bodies:?}");
    }
}

/// And of a Pattern of that thread, which has no record of a body it changed either. Where it copies
/// a new body too, that one stays where it is, so the copies do not follow even plates moved together.
#[test]
fn copies_of_copied_threads_on_moved_plates_say_they_stay_behind() {
    let both = ["Upper", "Lower"];
    for (sources, moved, expected) in [
        (&["Tapped"][..], &both[..1], Some("`Upper`")),
        (&["Tapped"], &both, None),
        (&["Tapped"], &[], None),
        (&["Post", "Tapped"], &both[..1], Some("`Upper`")),
        (&["Post", "Tapped"], &both, Some("`Upper` and `Lower`")),
        (&["Post", "Tapped"], &["Post"], None),
    ] {
        let mut s = tapped_plates();
        if sources.contains(&"Post") {
            let post =
                json!({"corner": [0, 100, 0], "length": 5, "width": 5, "height": 5, "body_name": "Post", "name": "Post", "operation": "new_body"});
            run(&mut s, "solid.box", post);
        }
        left_behind_in_row(&mut s, sources, "Row");
        if !moved.is_empty() {
            shift(&mut s, moved, -20.0);
        }
        let note = left_behind_in_row(&mut s, &["Row"], "Rows");
        let expected = expected.map(|names| left_behind("Row", names));
        assert_eq!(note.is_some(), expected.is_some(), "{sources:?}, {moved:?}: {note:?}");
        assert!(expected.is_none_or(|e| note.is_some_and(|n| n.contains(&e))), "{sources:?}, {moved:?}");
    }
}

/// Two new bodies, one of them moved: their copies are bodies too, and are not out of place.
#[test]
fn copies_of_new_bodies_moved_apart_have_no_note() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Post", "name": "Post"}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Post"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Posts"}));
    let copy = s.model.state().bodies.last().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [copy], "translate": [0, 0, 5]}));
    let reply = run(&mut s, "solid.pattern.rectangular", json!({"features": ["Post", "Posts"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20}));
    assert!(reply["warning"].is_null(), "{reply}");
}

/// A design saved with copies left behind says so again when it is opened and rebuilt, with the
/// holes where they were.
#[test]
fn a_reopened_design_says_again_that_copies_stay_behind() {
    let mut s = drilled_plates();
    shift(&mut s, &["Plate"], -50.0);
    let id = pattern_back(&mut s, "H", json!({}))["feature"].as_u64().unwrap();
    let holes = hole_centres(&mut s);
    let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(opened.model.result(id).unwrap().warning.as_deref(), Some(left_behind("H", "`Plate`").as_str()));
    assert_eq!(hole_centres(&mut opened), holes);
}

/// Plates of two components, one of them placed 5 mm aside, are kept in different frames, so no one
/// motion carries the hole even where one Move takes both plates.
#[test]
fn copies_of_a_hole_through_two_components_say_they_stay_behind() {
    let plates = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 40, "height": 10, "body_name": "Plate"}));
        run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, -10], "length": 100, "width": 40, "height": 10, "body_name": "Low"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Arm:1", "translate": [0, 5, 0]}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [20, 20, 10], "direction": [0, 0, -1], "diameter": 6, "depth": 20, "name": "H", "targets": ["Plate", "Low"]}),
        );
        s
    };
    let mut s = plates();
    let reply = pattern_back(&mut s, "H", json!({}));
    assert!(reply["warning"].is_null(), "not moved: {reply}");
    let mut s = plates();
    shift(&mut s, &["Plate", "Low"], -50.0);
    let reply = pattern_back(&mut s, "H", json!({}));
    assert_eq!(reply["warning"].as_str(), Some(left_behind("H", "`Plate` and `Low`").as_str()), "{reply}");
}

/// A new body by the name of a plate gone since is not the plate the hole cut (#39801): only the
/// other plate, where it moved, leaves the copies behind.
#[test]
fn a_new_body_by_a_removed_plates_name_leaves_no_copies_behind() {
    for (moves, expected) in [("Low", Some(left_behind("H", "`Low`"))), ("Plate", None)] {
        let mut s = drilled_plates();
        run(&mut s, "solid.remove", json!({"bodies": ["Plate"]}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [200, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Plate", "operation": "new_body"}),
        );
        shift(&mut s, &[moves], -50.0);
        let reply = pattern_back(&mut s, "H", json!({}));
        assert_eq!(reply["warning"].as_str(), expected.as_deref(), "{moves}: {reply}");
    }
}

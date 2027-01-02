//! Commands that take a plane accept construction planes by name or id, like the origin planes
//! (user report: `solid.mirror` refused a construction plane although its docs list plane
//! names).

use solidcraft_derive::json;
use solidcraft_kernel::PointClass;

use super::{run, run_as_saved};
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

/// A hole with `from_position` starts at its position, here 10 above the block, and counts its
/// depths from there. So do its copies: they were drilled from the face with the same depths, 10
/// deeper than the hole itself. A copy whose position lies on a face starts on that face.
#[test]
fn a_copy_of_a_hole_from_a_position_above_the_part_is_as_deep_as_the_hole() {
    let pi = std::f64::consts::PI;
    let (sin, cos) = (0.5, 0.75_f64.sqrt());
    // Each hole's fields beside its position, and what it takes from the block: a bore r 2, 16 less
    // 10 deep; a counterbore r 4, 14 less 10 deep, round a bore 18 less 10 deep; and the same
    // counterbore leaning 30 degrees, whose slanted face adds nothing on balance.
    let head = json!({"type": "counterbore", "cb_diameter": 8, "cb_depth": 14, "depth": 18});
    let cases = [
        ("blind", [0.0, 1.0], json!({"depth": 16}), pi * 4.0 * 6.0),
        ("counterbore", [0.0, 1.0], head.clone(), pi * (16.0 * 4.0 + 4.0 * 4.0)),
        ("slanted counterbore", [sin, cos], head, pi * (16.0 * 4.0 + 4.0 * 4.0)),
    ];
    let copiers = [
        ("solid.mirror", json!({"features": ["Hole"], "plane": "YZ"})),
        ("solid.pattern.rectangular", json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30})),
    ];
    for (what, [x, z], fields, hole) in cases {
        for (command, copier) in &copiers {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
            let mut p = json!({"position": [-15.0 - 10.0 * x, 0, 20.0 + 10.0 * z], "direction": [x, 0, -z], "diameter": 4, "from_position": true, "name": "Hole"});
            p.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
            run(&mut s, "solid.hole", p);
            assert_removed(&mut s, hole, &format!("{what}: the hole"));
            run(&mut s, command, copier.clone());
            assert_removed(&mut s, 2.0 * hole, &format!("{what}: {command}"));
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20}));
    run(&mut s, "solid.box", json!({"corner": [0, -30, 20], "length": 30, "width": 60, "height": 10, "operation": "join"}));
    let before = total_volume(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [-15, 0, 30], "direction": [0, 0, -1], "diameter": 4, "depth": 16, "from_position": true, "name": "Hole"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "YZ"}));
    let removed = before - total_volume(&mut s);
    assert!((removed - pi * 4.0 * (6.0 + 16.0)).abs() < 1e-6, "a copy on a face: {removed}");
    // Another part's face at the copy's position is no face to start on: the hole doesn't cut it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 20, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [10, -5, 30], "length": 10, "width": 10, "height": 5, "operation": "new", "body_name": "Other"}));
    let before = total_volume(&mut s);
    run(
        &mut s,
        "solid.hole",
        json!({"position": [-15, 0, 30], "direction": [0, 0, -1], "diameter": 4, "depth": 16, "from_position": true, "targets": ["P"], "name": "Hole"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "YZ", "participants": ["P"]}));
    let removed = before - total_volume(&mut s);
    assert!((removed - pi * 4.0 * 12.0).abs() < 1e-6, "a copy under another part: {removed}");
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
    run(&mut s, "solid.mirror", json!({"features": ["Copy/Move1"], "plane": "YZ"}));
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
    run_as_saved(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [-25, 0, 0]}), &["Body1", "Body1"]);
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
    run(&mut s, "solid.mirror", json!({"features": ["Copy/Move1"], "plane": "YZ"}));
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
    run(&mut s, "solid.mirror", json!({"features": ["Copy/Move1"], "plane": "YZ"}));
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

/// The Combine of #19104: a cut whose tool is a joined mirror's piece. Once the piece has merged with
/// its source, and an earlier Combine joined that to the target, the refusal says where the piece
/// went; with the pieces apart again the cut builds.
#[test]
fn a_cut_by_a_mirrored_piece_says_what_the_piece_merged_into() {
    let refusal = |s: &Session| s.model.result(s.doc.find_feature("Hole").unwrap().id).unwrap().error.clone().unwrap_or_default();
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    // 20 x 4 x 1 mm from z = -0.5: the block and its image each stand 0.5 mm deep in it.
    run(&mut s, "solid.box", json!({"corner": [-10, 0, -0.5], "length": 20, "width": 4, "height": 1, "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Block"], "operation": "join", "name": "Peg"}));
    run(&mut s, "solid.combine", json!({"target": "Plate", "tools": ["Block (2)"], "operation": "cut", "name": "Hole"}));
    // 80 for the plate, 2 x 4 x 2.5 more for the peg, 2 x 4 x 0.5 less for the hole.
    assert_builds(&s, "Plate", 80.0 + 20.0 - 4.0);
    merge_the_pieces(&mut s);
    let said = refusal(&s);
    for part in ["`Block (2)`", "it touches `Block`", "is part of `Plate` now", "can't be combined with a part of itself"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    run(&mut s, "timeline.edit", json!({"feature": "Seed", "set": {"corner": [2, 0, 0], "length": "2"}}));
    assert_builds(&s, "Plate", 96.0);

    // The piece's own source as the target: it went nowhere further.
    let mut s = Session::default();
    two_piece_mirror(&mut s);
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Block (2)"], "operation": "cut", "name": "Hole"}));
    merge_the_pieces(&mut s);
    let said = refusal(&s);
    assert!(said.contains("it touches `Block`") && !said.contains("is part of"), "{said}");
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

/// Where the round pins on `bodies` stand: the centre of each cylindrical or conical face's area,
/// which is on its axis, in plan, sorted and rounded to 1e-6.
fn pin_centres(s: &mut Session, bodies: &[&str]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for body in bodies {
        let report = run(s, "model.faces", json!({"body": body}));
        for face in report["faces"].as_array().unwrap() {
            if ["cylinder", "cone"].contains(&face["surface_type"].as_str().unwrap()) {
                let r = |k: usize| (face["centroid"][k].as_f64().unwrap() * 1e6).round() / 1e6;
                out.push([r(0), r(1)]);
            }
        }
    }
    out.sort_by(|a, b| a.partial_cmp(b).unwrap());
    out
}

/// Plate A, 50 x 40 x 10 at the origin, with a round pin or cone `F` at (12, 30) on its top, 12
/// from the left edge and 30 from the front one: placed from the edges `from` names, on A
/// (`"join"`), on whatever body it touches (`"join any"`) or as a body `Pin` of its own (`"new"`).
fn plate_with_pin(command: &str, from: &str, operation: &str) -> Session {
    let mut s = Session::default();
    add_plate_and_pin(&mut s, command, from, operation);
    s
}

fn add_plate_and_pin(s: &mut Session, command: &str, from: &str, operation: &str) {
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 40, "height": 10, "body_name": "A"}));
    add_pin(s, command, from, operation);
}

/// The pin of [`plate_with_pin`], on the plate A that is there.
fn add_pin(s: &mut Session, command: &str, from: &str, operation: &str) {
    let left = json!({"edge": [0, 20, 10], "distance": 12});
    let front = json!({"edge": [25, 0, 10], "distance": 30});
    let back = json!({"edge": [25, 40, 10], "distance": 10});
    let references = match from {
        "left" => json!([left]),
        "front" => json!([front]),
        "both" => json!([left, front]),
        "left and back" => json!([left, back]),
        _ => json!([]),
    };
    let mut pin = json!({"base": [12, 30, 10], "axis": [0, 0, 1], "radius": 2, "height": 3,
                         "operation": if operation == "new" { "new" } else { "join" }, "references": references, "name": "F"});
    if command == "solid.cone" {
        pin["top_radius"] = json!(1);
    }
    if operation == "new" {
        pin["body_name"] = json!("Pin");
    } else {
        pin["targets"] = if operation == "join" { json!(["A"]) } else { json!([]) };
    }
    run(s, command, pin);
}

/// #38753: a cylinder or cone placed from one edge is copied where it stands now, as one placed
/// from two edges or none is. A Move takes the pin at (12, 30) to (12 + dx, 30 + dy); mirrored
/// about x = 25 the copy is at (38 - dx, 30 + dy), and patterned 15 along X at (27 + dx, 30 + dy).
/// The part of the Move along the single edge was missed: after (0, -5) the copy of the pin
/// placed from the left edge was at y = 30, not 25.
#[test]
fn a_pin_placed_from_one_edge_is_copied_where_a_move_took_it() {
    for command in ["solid.cylinder", "solid.cone"] {
        for from in ["none", "left", "front", "both"] {
            // along the left edge, square to it, and at an angle
            for (dx, dy) in [(0.0, -5.0), (7.0, 0.0), (7.0, -5.0)] {
                let moved = || {
                    let mut s = plate_with_pin(command, from, "join");
                    // two Moves are one
                    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [dx, 0, 0]}));
                    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, dy, 0]}));
                    s
                };
                let pin = [12.0 + dx, 30.0 + dy];
                let mut s = moved();
                run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
                assert_eq!(pin_centres(&mut s, &["A"]), vec![pin, [38.0 - dx, pin[1]]], "mirrored {command} from {from}, moved {dx}, {dy}");
                let mut s = moved();
                run(&mut s, "solid.pattern.rectangular", json!({"features": ["F"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15}));
                assert_eq!(pin_centres(&mut s, &["A"]), vec![pin, [27.0 + dx, pin[1]]], "patterned {command} from {from}, moved {dx}, {dy}");
            }
        }
    }
}

/// #38753: the same for a turn. Half a turn about the plate's upright middle axis takes (12, 30)
/// to (38, 10), and mirrored about y = 20 the copy is at (38, 30). Half a turn about its long
/// middle axis (y = 20, z = 5) takes the pin to (12, 10) under the plate, and mirrored about
/// x = 25 the copy is at (38, 10). There the copy of a pin placed from edges was built into the
/// plate and lost, with two edges as with one.
#[test]
fn a_pin_placed_from_edges_is_copied_where_a_turn_took_it() {
    for from in ["none", "left", "front", "both"] {
        for (axis, plane, expected) in [
            ([0, 0, 1], json!({"origin": [0, 20, 0], "normal": [0, 1, 0]}), vec![[38.0, 10.0], [38.0, 30.0]]),
            ([1, 0, 0], json!({"origin": [25, 0, 0], "normal": [1, 0, 0]}), vec![[12.0, 10.0], [38.0, 10.0]]),
        ] {
            let mut s = plate_with_pin("solid.cylinder", from, "join");
            run(&mut s, "solid.move", json!({"bodies": ["A"], "axis": axis, "angle": "180 deg", "origin": [25, 20, 5]}));
            run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": plane}));
            assert_eq!(pin_centres(&mut s, &["A"]), expected, "from {from}, turned about {axis:?}");
        }
    }
}

/// #38753: a pin placed from a round edge keeps its height along that edge's axis, as one placed
/// from a straight edge keeps its place along it, and its offset is measured along the design's X
/// and Y whichever way the plate is turned. The pin is 13 left of and 10 behind the hole in the
/// plate's middle, at (12, 30): the plate raised by 4, mirrored about x = 25 its copy is at
/// (38, 30), on the plate (it was built 4 lower, inside it); turned half a turn about the hole,
/// the pin is at (38, 10) and mirrored about y = 20 its copy is at (38, 30) (it was at (12, 10)).
/// The hole itself is at (25, 20).
#[test]
fn a_pin_placed_from_a_round_edge_is_copied_where_a_move_took_it() {
    for (motion, plane, expected) in [
        (
            json!({"bodies": ["A"], "translate": [0, 0, 4]}),
            json!({"origin": [25, 0, 0], "normal": [1, 0, 0]}),
            vec![[12.0, 30.0], [25.0, 20.0], [38.0, 30.0]],
        ),
        (
            json!({"bodies": ["A"], "axis": [0, 0, 1], "angle": "180 deg", "origin": [25, 20, 5]}),
            json!({"origin": [0, 20, 0], "normal": [0, 1, 0]}),
            vec![[25.0, 20.0], [38.0, 10.0], [38.0, 30.0]],
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 40, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.hole", json!({"position": [25, 20, 10], "direction": [0, 0, -1], "diameter": 4, "depth": 5}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [12, 30, 10], "axis": [0, 0, 1], "radius": 2, "height": 3, "operation": "join", "targets": ["A"], "name": "F",
                   "references": [{"circle": [27, 20, 10], "offset": [-13, 10]}]}),
        );
        run(&mut s, "solid.move", motion);
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": plane}));
        assert_eq!(pin_centres(&mut s, &["A"]), expected);
    }
}

/// #38753: a Mirror of a Mirror made before the Move. The pin at (12, 30) is mirrored about
/// x = 25 to (38, 30), the plate moves by (0, -5), and that Mirror is mirrored about y = 15: its
/// copy is the image of (38, 25), at (38, 5). A pin whose distance to the front edge is given was
/// taken along by its edge and then by the Move, so its copy was at (38, 10).
#[test]
fn a_mirror_of_a_mirrored_pin_placed_from_edges_is_moved_once() {
    for from in ["none", "left", "front", "both"] {
        let mut s = plate_with_pin("solid.cylinder", from, "join");
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}, "name": "Twin"}));
        run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, -5, 0]}));
        run(&mut s, "solid.mirror", json!({"features": ["Twin"], "plane": {"origin": [0, 15, 0], "normal": [0, 1, 0]}}));
        assert_eq!(pin_centres(&mut s, &["A"]), vec![[12.0, 25.0], [38.0, 5.0], [38.0, 25.0]], "from {from}");
    }
}

/// #38753: a pin that is a body of its own is copied where that body is, whichever of the pin and
/// the plate its edges lie on was moved. Mirrored about x = 25, the pin moved alone by (7, -5) to
/// (19, 25) has its copy at (31, 25), and the pin that stayed at (12, 30) at (38, 30). Placed from
/// both edges, the copy was at (38, 30) and (31, 25): where the pin was drawn, and beside edges it
/// had not followed.
#[test]
fn a_pin_of_its_own_is_copied_where_it_is_when_only_it_or_its_plate_moved() {
    for from in ["none", "left", "front", "both"] {
        for (moved, copy) in [("Pin", [31.0, 25.0]), ("A", [38.0, 30.0])] {
            let mut s = plate_with_pin("solid.cylinder", from, "new");
            run(&mut s, "solid.move", json!({"bodies": [moved], "translate": [7, -5, 0]}));
            run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
            let made = last_body(&s);
            assert_eq!(pin_centres(&mut s, &[&made]), vec![copy], "from {from}, {moved} moved");
        }
    }
}

/// A pin on no named body, with a second plate far away that stays: no one Move carries every body
/// it may act on, and its copy stays beside its edges, level with the pin, as before #38753. The
/// pin at (12, 30) moves with plate A by (0, -5); mirrored about x = 25 the copy is at (38, 25).
#[test]
fn a_pin_placed_from_two_edges_is_copied_beside_them_when_another_plate_stays() {
    let mut s = Session::default();
    for (x, name) in [(0, "A"), (200, "B")] {
        run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 50, "width": 40, "height": 10, "body_name": name}));
    }
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [12, 30, 10], "axis": [0, 0, 1], "radius": 2, "height": 3, "operation": "join", "targets": [], "name": "F",
               "references": [{"edge": [0, 20, 10], "distance": 12}, {"edge": [25, 0, 10], "distance": 30}]}),
    );
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, -5, 0]}));
    run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
    assert_eq!(pin_centres(&mut s, &["A"]), vec![[12.0, 25.0], [38.0, 25.0]]);
}

/// #38753: the pin's edges on another body than the one that was moved, the piece `A (1)` split off
/// the plate since: that piece has no Move of its own before the split. Moved by (7, -5) the pin is
/// at (19, 25), and mirrored about x = 25 its copy is at (31, 25). Split at x = 30 instead, the
/// piece ends short of where the back edge was picked, at (32, 35) by then; mirrored about y = 15
/// the copy is at (19, 5). A Move of everything by (2, 0) after the split takes the pin to (21, 25)
/// and the copies to (29, 25) and (21, 5). A pin placed from the left edge alone had its copies 5
/// off along that edge.
#[test]
fn a_pin_placed_from_edges_is_copied_where_it_is_after_its_plate_was_split() {
    for from in ["none", "left", "left and back"] {
        for operation in ["join any", "new"] {
            for (cut, plane, copies) in [
                (
                    json!({"origin": [0, 10, 0], "normal": [0, -1, 0]}),
                    json!({"origin": [25, 0, 0], "normal": [1, 0, 0]}),
                    [[31.0, 25.0], [29.0, 25.0]],
                ),
                (json!({"origin": [30, 0, 0], "normal": [1, 0, 0]}), json!({"origin": [0, 15, 0], "normal": [0, 1, 0]}), [[19.0, 5.0], [21.0, 5.0]]),
            ] {
                for later in [false, true] {
                    let mut s = plate_with_pin("solid.cylinder", from, operation);
                    let own = operation == "new";
                    let moved = if own { json!(["A", "Pin"]) } else { json!(["A"]) };
                    run(&mut s, "solid.move", json!({"bodies": moved, "translate": [7, -5, 0]}));
                    run(&mut s, "solid.split_body", json!({"body": "A", "plane": cut}));
                    if later {
                        let moved = if own { json!(["A", "A (1)", "Pin"]) } else { json!(["A", "A (1)"]) };
                        run(&mut s, "solid.move", json!({"bodies": moved, "translate": [2, 0, 0]}));
                    }
                    let (pin, copy) = if later { ([21.0, 25.0], copies[1]) } else { ([19.0, 25.0], copies[0]) };
                    run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": plane}));
                    let (body, mut expected) = if own { (last_body(&s), vec![copy]) } else { ("A (1)".to_string(), vec![pin, copy]) };
                    expected.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    assert_eq!(pin_centres(&mut s, &[&body]), expected, "{operation} from {from}, split at {cut}, moved again: {later}");
                }
            }
        }
    }
}

/// #38753: the pin's edges on a plate `Z` that its own plate A was joined into since, by a bar, so
/// that Z's Moves are not the edges'. Mirrored about x = 25, a pin moved with A by (7, -5) to
/// (19, 25) has its copy at (31, 25), whether Z was moved by (0, 3) before or not; moved on with Z
/// by (2, 0) after the join, at (29, 25). A pin that stayed with A at (12, 30) has it at (38, 30).
#[test]
fn a_pin_placed_from_edges_is_copied_where_it_is_after_its_plate_was_joined_to_another() {
    let shift = |bodies: [&str; 2], by: [i32; 2]| json!({"bodies": bodies, "translate": [by[0], by[1], 0]});
    for from in ["none", "left", "left and back"] {
        for (before, after, copy) in [
            (vec![json!({"bodies": ["Z"], "translate": [0, 3, 0]}), shift(["A", "Pin"], [7, -5])], None, [31.0, 25.0]),
            (vec![shift(["A", "Pin"], [7, -5])], Some(shift(["Z", "Pin"], [2, 0])), [29.0, 25.0]),
            (vec![json!({"bodies": ["Z"], "translate": [0, 3, 0]})], None, [38.0, 30.0]),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [60, -5, 0], "length": 20, "width": 40, "height": 10, "body_name": "Z"}));
            add_plate_and_pin(&mut s, "solid.cylinder", from, "new");
            for motion in before {
                run(&mut s, "solid.move", motion);
            }
            let bar = json!({"corner": [50, 0, 0], "length": 20, "width": 5, "height": 5, "operation": "join", "targets": ["Z", "A"]});
            run(&mut s, "solid.box", bar);
            if let Some(motion) = after {
                run(&mut s, "solid.move", motion);
            }
            run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
            let made = last_body(&s);
            assert_eq!(pin_centres(&mut s, &[&made]), vec![copy], "from {from}, copy {copy:?}");
        }
    }
}

/// #38753: a pin moved alone by (7, -5) to (19, 25), while a plate X somewhere else was moved and
/// then joined into another: X's Move is none of the pin's edges'. Mirrored about x = 25 the copy
/// is at (31, 25), not at (38, 30), where the pin was drawn.
#[test]
fn a_pin_moved_alone_is_copied_where_it_is_when_another_moved_plate_was_joined_away() {
    for from in ["none", "left", "left and back"] {
        let mut s = plate_with_pin("solid.cylinder", from, "new");
        for (x, name) in [(200, "X"), (245, "Y")] {
            run(&mut s, "solid.box", json!({"corner": [x, 0, 0], "length": 50, "width": 40, "height": 10, "body_name": name}));
        }
        run(&mut s, "solid.move", json!({"bodies": ["X"], "translate": [0, 1, 0]}));
        run(&mut s, "solid.move", json!({"bodies": ["Pin"], "translate": [7, -5, 0]}));
        run(&mut s, "solid.combine", json!({"target": "Y", "tools": ["X"], "operation": "join"}));
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
        let made = last_body(&s);
        assert_eq!(pin_centres(&mut s, &[&made]), vec![[31.0, 25.0]], "from {from}");
    }
}

/// #38753: the same where the plate's picked left edge was cut short of the pick, (0, 20): it runs
/// from y = 25 now, and its line still tells that the plate stayed. A boss joined to the plate is
/// what leaves that open. The copy of the pin at (19, 25) is at (31, 25), not at (38, 30).
#[test]
fn a_pin_moved_alone_is_copied_where_it_is_when_its_picked_edge_was_cut_short() {
    for from in ["none", "left", "left and back"] {
        let mut s = plate_with_pin("solid.cylinder", from, "new");
        run(&mut s, "solid.move", json!({"bodies": ["Pin"], "translate": [7, -5, 0]}));
        let corner = json!({"corner": [-1, -1, -1], "length": 6, "width": 26, "height": 12, "operation": "cut", "targets": ["A"]});
        run(&mut s, "solid.box", corner);
        let boss = json!({"corner": [40, 2, 10], "length": 5, "width": 5, "height": 5, "operation": "join", "targets": ["A"]});
        run(&mut s, "solid.box", boss);
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
        let made = last_body(&s);
        assert_eq!(pin_centres(&mut s, &[&made]), vec![[31.0, 25.0]], "from {from}");
    }
}

/// #38753: an intersection leaves the plate's edges on the block `Z` it is made with, which had a
/// Move of its own, (0, 3). The pin, moved with the plate by (7, -5) to (19, 25), has its copy at
/// (31, 25).
#[test]
fn a_pin_placed_from_edges_is_copied_where_it_is_after_its_plate_was_intersected() {
    for from in ["none", "left", "left and back"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, -5], "length": 100, "width": 100, "height": 30, "body_name": "Z"}));
        add_plate_and_pin(&mut s, "solid.cylinder", from, "new");
        run(&mut s, "solid.move", json!({"bodies": ["Z"], "translate": [0, 3, 0]}));
        run(&mut s, "solid.move", json!({"bodies": ["A", "Pin"], "translate": [7, -5, 0]}));
        run(&mut s, "solid.combine", json!({"target": "Z", "tools": ["A"], "operation": "intersect"}));
        run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
        let made = last_body(&s);
        assert_eq!(pin_centres(&mut s, &[&made]), vec![[31.0, 25.0]], "from {from}");
    }
}

/// #38753: the plate edited after its edges were picked, to start at x = -5: a pin 12 from its left
/// edge is at (7, 30), and the picks no longer lie on that edge. The plate moved alone by (5, 0) has
/// its edge back on the pick, but it did move: the pin's copy about x = 25 is at (43, 30). Moved with
/// the pin by (7, -2) and split, the plate's edge at x = 2 is nearer to the pick than it was before:
/// the pin is at (14, 28) and its copy at (36, 28).
#[test]
fn a_pin_is_copied_where_it_is_when_its_plate_was_edited_before_the_move() {
    for from in ["none", "left", "left and back"] {
        for (bodies, by, split) in [(json!(["A"]), [5, 0, 0], false), (json!(["A", "Pin"]), [7, -2, 0], true)] {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "x0", "expression": "0 mm"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": ["x0", 0, 0], "length": "50 mm - x0", "width": 40, "height": 10, "operation": "new", "body_name": "A"}),
            );
            add_pin(&mut s, "solid.cylinder", from, "new");
            run(&mut s, "parameters.change", json!({"name": "x0", "expression": "-5 mm"}));
            run(&mut s, "solid.move", json!({"bodies": bodies, "translate": by}));
            if split {
                run(&mut s, "solid.split_body", json!({"body": "A", "plane": {"origin": [0, 10, 0], "normal": [0, -1, 0]}}));
            }
            run(&mut s, "solid.mirror", json!({"features": ["F"], "plane": {"origin": [25, 0, 0], "normal": [1, 0, 0]}}));
            // a pin placed from no edge stays at x = 12 when the plate is edited
            let expected = match (from, split) {
                ("none", false) => [38.0, 30.0],
                ("none", true) => [31.0, 28.0],
                (_, false) => [43.0, 30.0],
                (_, true) => [36.0, 28.0],
            };
            let made = last_body(&s);
            assert_eq!(pin_centres(&mut s, &[&made]), vec![expected], "from {from}, moved by {by:?}");
        }
    }
}

/// #38753 in a component turned a quarter turn about Z, mirrored by the root component's Mirror
/// (which also mirrors a box of the root's, so that it is the root's). The pin at local (12, 30)
/// moves by local (7, -5) to (19, 25), in the root at (-25, 19); mirrored over YZ its copy is at
/// (25, 19).
#[test]
fn a_pin_placed_from_edges_in_a_turned_component_is_copied_where_it_is_now() {
    for from in ["none", "left", "front", "both"] {
        let mut s = Session::default();
        let made = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        let occ = made["occurrence"].as_u64().unwrap();
        add_plate_and_pin(&mut s, "solid.cylinder", from, "join");
        run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [7, -5, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": occ, "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
        run(&mut s, "solid.box", json!({"corner": [200, 0, 0], "length": 5, "width": 5, "height": 5, "name": "Block"}));
        run(&mut s, "solid.mirror", json!({"features": ["F", "Block"], "plane": "YZ"}));
        assert_eq!(pin_centres(&mut s, &["A"]), vec![[-25.0, 19.0], [25.0, 19.0]], "from {from}");
    }
}

/// #38753: a pattern of a hole placed from one edge, ending at an edge, measures from where the
/// hole is, and its markers are where its copies are. The hole at (12, 30) moves with the plate by
/// (0, -5) to (12, 25); patterned twice toward a stop's edge at y = 2 its copy is at (12, 2), and
/// so is the copy's marker. Measured from y = 30, the span was 28 and the copy ran off the plate.
#[test]
fn a_reference_spaced_pattern_of_a_hole_placed_by_one_edge_measures_from_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 40, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [12, 30, 10], "direction": [0, 0, -1], "diameter": 2, "depth": 5, "references": [{"edge": [0, 20, 10], "distance": 12}]}),
    );
    let hole = s.doc.features.last().map(|f| f.id).unwrap();
    run(&mut s, "solid.move", json!({"bodies": ["A"], "translate": [0, -5, 0]}));
    run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 5, "width": 2, "height": 10, "body_name": "Stop"}));
    let p = json!({"features": [hole.to_string()], "dir1": [0, -1, 0], "count1": 2, "reference1": {"edge": [102, 2, 10]}, "offset1": 0});
    run(&mut s, "solid.pattern.rectangular", p.clone());
    assert_eq!(hole_centres(&mut s), vec![[12.0, 2.0], [12.0, 25.0]]);
    let pattern = s.doc.features.last().map(|f| f.id).unwrap();
    let info = s.pattern_marker_info_for_edit("solid.pattern.rectangular", &p, Some(pattern)).unwrap();
    assert!(!info.markers.is_empty());
    for marker in &info.markers {
        let at = marker.positions[0];
        assert!((at.x - 12.0).abs() < 1e-6 && (at.y - 2.0).abs() < 1e-6, "{at:?}");
    }
}

/// `mirrored-pin-after-move-0.70.0.sc` was saved by SolidCraft 0.70.0 from #38753's design (the
/// pin placed from the left edge, the plate moved by (0, -5), the pin mirrored about x = 25), with
/// the copy at (38, 30). Opened now, the saved model is shown as it was, the rebuild beside the
/// window says the plate came out differently and keeps it, and Undo shows it rebuilt, with the
/// copy at (38, 25), level with the pin.
#[test]
fn a_mirrored_pin_after_a_move_saved_by_0_70_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/mirrored-pin-after-move-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = vec![[12.0, 25.0], [38.0, 30.0]];
    assert_eq!(pin_centres(&mut opened, &["A"]), saved, "shown as 0.70.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert_eq!(pin_centres(&mut opened, &["A"]), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(pin_centres(&mut opened, &["A"]), vec![[12.0, 25.0], [38.0, 25.0]]);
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

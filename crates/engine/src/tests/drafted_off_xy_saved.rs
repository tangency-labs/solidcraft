use super::*;

/// The design of `drafted-off-xy-filleted-0.67.1.sc`, as SolidCraft 0.67.1 built and saved it:
/// a slot 40 long and 20 wide (two lines, two half circles of radius 10) drafted 3 deg outward
/// over 15, twice, each with its top rim filleted 2:
/// - Housing: sketched on XZ (Drafted, then Rim).
/// - Lid: sketched on a plane 0.00005 deg (8.7e-7 rad) off XY about X, 60 to 100 along x
///   (Drafted Flat, then Lid Rim). That is within the 1.7e-6 rad that 0.67.1's taper extrusion
///   snapped to ±Z: it gave the Lid spline walls where its slot's ends are cones, its far end
///   1e-6 off the height along the plane's normal.
///
/// Its section `t` along the normal is the slot grown by `s = t tan 3°`, so the area is
/// `2c(R + s) + π(R + s)²` with `c = 20` between the centres, and the volume of each drafted
/// slot is `2c(Rh + g h²/2) + π(R²h + R g h² + g² h³/3)`, `g = tan 3°`.
fn drafted_slot_volume() -> f64 {
    let (r, c, h) = (10.0_f64, 20.0_f64, 15.0_f64);
    let g = 3f64.to_radians().det_tan();
    2.0 * c * (r * h + g * h * h / 2.0) + PI * (r * r * h + r * g * h * h + g * g * h * h * h / 3.0)
}

/// The faces of `body` of the kind `kind` (plane, cone, spline, torus...).
fn faces_of(s: &mut Session, body: &str, kind: &str) -> usize {
    run(s, "model.select", json!({"kind": "face", "body": body, "type": kind}))["matches"].as_array().map_or(0, Vec::len)
}

/// Each body's volume, by name.
fn body_volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap())).collect()
}

/// #30493: a drafted extrusion whose sketch plane is off ±Z is built square to +Z and moved
/// back (the make family's pending result version, `make-drafted-extrusion-off-xy.txt`).
/// 0.67.1 already built the Housing on XZ with plane and cone walls. The Lid, within 0.67.1's
/// snap to ±Z, had spline walls. Opened at this build, the design shows as 0.67.1 saved it,
/// the Lid's spline walls included. The rebuild is the same shape within the bodies'
/// tolerances (0.67.1's splines lie on the cones, its far end 1e-6 off), so the open says
/// nothing, leaves nothing unsaved and shows the rebuild: both bodies have planes and two cones
/// for the slot's ends, each Rim still finds its rim and rounds it, and each drafted slot has
/// the closed-form volume.
#[test]
fn a_drafted_extrude_off_xy_saved_by_0_67_1_is_rebuilt_with_plane_and_cone_walls() {
    let saved = [("Housing", 11227.009726866327), ("Lid", 11227.009726861528)];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-off-xy-filleted-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session, what: &str| {
        let now = body_volumes(s);
        for (name, v) in saved {
            let got = now.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
            assert!(got.is_some_and(|g| (g - v).abs() < 1e-6), "{what}: {name} {got:?} against {v} saved");
        }
    };
    as_saved(&mut opened, "shown as 0.67.1 saved it at first");
    assert_eq!(faces_of(&mut opened, "Lid", "spline"), 2, "the Lid's saved spline walls");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same shape within tolerance: {said:?}");
    as_saved(&mut opened, "rebuilt");
    for body in ["Housing", "Lid"] {
        let kinds: Vec<usize> = ["plane", "cone", "spline", "other"].iter().map(|k| faces_of(&mut opened, body, k)).collect();
        assert_eq!(kinds, [4, 2, 0, 0], "{body}: planes, cones, splines, others after the rebuild");
        // The Rim found its rim again: the top's two straight edges are cylinders, its two
        // curved ones tori.
        assert_eq!((faces_of(&mut opened, body, "cylinder"), faces_of(&mut opened, body, "torus")), (2, 2), "{body}: the Rim");
    }
    // Rolled to before each Rim, each drafted slot has the closed-form volume.
    let exact = drafted_slot_volume();
    let feature = |s: &Session, name: &str| s.doc.features.iter().position(|f| f.name == name).unwrap();
    for (rim, body) in [("Rim", "Housing"), ("Lid Rim", "Lid")] {
        let at = feature(&opened, rim);
        run(&mut opened, "timeline.roll_to", json!({"position": at}));
        let v = body_volumes(&mut opened).into_iter().find(|(n, _)| n == body).map(|(_, v)| v).unwrap();
        assert!(rel(v, exact) < 1e-9, "{body}: {v} against the closed form {exact}");
    }
}

/// `extrude-spline-side-narrow-bump-0.69.0.sc` was saved by SolidCraft 0.69.0 (#36318): a profile
/// 8 x 4 whose top side is a control point spline of 201 points 0.04 apart on a straight line,
/// point 71 raised 0.3, extruded 10. 0.69.0 looked at a few points of the spline, took it for a
/// line and built a flat wall: 320.0 mm3, the bump lost. Opened now (the make family's pending
/// result version), Body1 is said to have come out differently and is kept as saved; Undo shows
/// the rebuilt one with the bump: a control point raised `h` adds `h` times the spacing to the
/// profile, 0.3 x 0.04 x 10 = 0.12 mm3.
#[test]
fn an_extrusion_saved_flat_over_a_narrow_bump_by_0_69_0_is_said_and_rebuilds_with_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-spline-side-narrow-bump-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| body_volumes(s).into_iter().find(|(n, _)| n == "Body1").map(|(_, v)| v).unwrap();
    assert!((volume(&mut opened) - 320.0).abs() < 1e-6, "shown as 0.69.0 saved it");
    assert_eq!(faces_of(&mut opened, "Body1", "spline"), 0);
    assert!(opened.rechecking(), "the saved extrusion must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!(said.contains("a flat side now follows the curve it was drawn with; volume 320.000 mm³ saved, 320.120 mm³ rebuilt"), "{said}");
    assert!((volume(&mut opened) - 320.0).abs() < 1e-6, "kept as 0.69.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 320.12).abs() < 1e-6, "{rebuilt}");
    assert_eq!(faces_of(&mut opened, "Body1", "spline"), 1, "the wall follows the bump");
}

/// `extrude-spline-side-narrow-bump-filleted-0.69.0.sc`: the design above with the lost bump's
/// top edge rounded 0.5, which 0.69.0 built because the wall was flat: 320 less the round's
/// (1 - pi/4) 0.5^2 along 8. On the bump the round does not fit (0.69.0 refuses it too where it
/// kept a bump). Opened now, the saved body is kept, round and all; the open says that the side
/// follows its curve now and that the fillet can't be rebuilt, and why. The fillet stays in the
/// timeline, suppressed, so no step of the design fails. The body kept takes more features: a
/// 1 x 1 x 1 corner cut from it. Undone, the design as rebuilt has the fillet back with its error.
#[test]
fn a_fillet_on_a_bump_lost_by_0_69_0_is_kept_as_saved_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-spline-side-narrow-bump-filleted-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = 320.0 - (1.0 - PI / 4.0) * 0.25 * 8.0;
    let volume = |s: &mut Session| body_volumes(s).into_iter().map(|(_, v)| v).sum::<f64>();
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as 0.69.0 saved it");
    assert!(opened.rechecking(), "the saved extrusion must be rechecked");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(said.contains("a flat side now follows the curve it was drawn with"), "{said}");
    assert!(said.contains("Fillet1 can't be rebuilt in this version (") && said.contains("does not fit"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as 0.69.0 saved it");
    assert_eq!(faces_of(&mut opened, "Body1", "cylinder"), 1, "with its round");
    assert!(said.contains("so it is suppressed in the timeline"), "{said}");
    assert!(opened.doc.features.iter().any(|f| f.name == "Fillet1" && f.suppressed), "the fillet's step is kept");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "no step fails: {:?}", opened.model.results);
    run(&mut opened, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, -4, 0]}));
    let tool = opened.model.state().bodies.iter().find(|b| b.name != "Body1").unwrap().name.clone();
    run(&mut opened, "solid.combine", json!({"target": "Body1", "tools": [tool], "operation": "cut"}));
    assert!((volume(&mut opened) - (saved - 1.0)).abs() < 1e-6, "the kept body takes a cut");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "after more work too: {:?}", opened.model.results);
    for _ in 0..3 {
        run(&mut opened, "edit.undo", json!({}));
    }
    let fillet = opened.doc.features.iter().find(|f| f.name == "Fillet1").unwrap();
    assert!(!fillet.suppressed && opened.model.result(fillet.id).unwrap().error.is_some(), "the design as rebuilt");
    assert!((volume(&mut opened) - 320.12).abs() < 1e-6, "with the bump");
}

/// `extrude-spline-side-narrow-bump-filleted-joined-0.69.0.sc`: the filleted design above, the end
/// of its round chamfered 0.1 at x = 8, then joined to a 2 x 4 x 5 block, so the bumped body is not
/// in the finished design by its name and the chamfer fails because the fillet does. Opened now,
/// the joined body is kept as 0.69.0 saved it and both steps stay, suppressed: none fails.
#[test]
fn features_lost_with_a_bump_on_a_body_joined_later_are_suppressed_too() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-spline-side-narrow-bump-filleted-joined-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| body_volumes(s).into_iter().map(|(_, v)| v).sum::<f64>();
    let saved = volume(&mut opened);
    // The profile less its round, and the block; the chamfer takes a little more.
    let unchamfered = 320.0 - (1.0 - PI / 4.0) * 0.25 * 8.0 + 40.0;
    assert!(saved < unchamfered && saved > unchamfered - 0.1, "{saved} against {unchamfered}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("The body as it was saved is kept"), "{said}");
    for step in ["Fillet1", "Chamfer1"] {
        assert!(said.contains(&format!("{step} can't be rebuilt in this version (")), "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == step && f.suppressed), "{step} is kept, suppressed: {said}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "no step fails: {:?}", opened.model.results);
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as 0.69.0 saved it");
}

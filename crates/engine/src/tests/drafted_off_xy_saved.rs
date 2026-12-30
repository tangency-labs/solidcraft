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
    assert!(!said.contains("built when this design was saved"), "told twice: {said}");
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
    assert!(!said.contains("built when this design was saved"), "told twice: {said}");
    assert!(said.contains("The body as it was saved is kept"), "{said}");
    for step in ["Fillet1", "Chamfer1"] {
        assert!(said.contains(&format!("{step} can't be rebuilt in this version (")), "{said}");
        assert!(opened.doc.features.iter().any(|f| f.name == step && f.suppressed), "{step} is kept, suppressed: {said}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "no step fails: {:?}", opened.model.results);
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as 0.69.0 saved it");
}

/// `extrude-spline-side-bump-{003,0003}[-filleted]-0.69.0.sc`: the two designs above with the point
/// raised only 0.03 and 0.003, saved by SolidCraft 0.69.0. The bump then adds 0.012 and 0.0012 mm3
/// to 320: less than a body's tolerance times its area can hide, but the wall was flat and is a
/// spline now, up to 2/3 of the raise off its plane (a cubic's middle basis value). Opened now,
/// the body is kept as saved and said to have come out differently, for the same reason at any
/// height; the fillet, which the wall no longer takes, stays suppressed, so no step fails; and
/// Undo shows the rebuilt body, with its bump.
#[test]
fn a_low_bump_lost_by_0_69_0_is_kept_as_saved_and_said() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    for (height, file) in [(0.03, "03"), (0.003, "003")] {
        for filleted in [false, true] {
            let case = format!("raised {height}, filleted {filleted}");
            let path = fixtures.join(format!("extrude-spline-side-bump-0{file}{}-0.69.0.sc", if filleted { "-filleted" } else { "" }));
            let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
            run(&mut opened, "doc.open", json!({"path": path}));
            let volume = |s: &mut Session| body_volumes(s).into_iter().map(|(_, v)| v).sum::<f64>();
            let saved = if filleted { 320.0 - (1.0 - PI / 4.0) * 0.25 * 8.0 } else { 320.0 };
            assert!((volume(&mut opened) - saved).abs() < 1e-6, "{case}: shown as saved");
            let said = opened.settle_recheck(true).join(" ");
            assert!(!said.contains("built when this design was saved"), "told twice: {said}");
            assert!(said.contains("Body1 came out differently") && said.contains("The body as it was saved is kept"), "{case}: {said}");
            assert!(said.contains("a flat side now follows the curve it was drawn with"), "{case}: {said}");
            assert!((volume(&mut opened) - saved).abs() < 1e-6, "{case}: kept as saved");
            assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{case}: no step fails: {:?}", opened.model.results);
            assert_eq!(said.contains("so it is suppressed in the timeline"), filleted, "{case}: {said}");
            assert_eq!(opened.doc.features.iter().any(|f| f.name == "Fillet1" && f.suppressed), filleted, "{case}");
            run(&mut opened, "edit.undo", json!({}));
            let bumped = 320.0 + height * 0.04 * 10.0;
            let got = volume(&mut opened);
            assert!((got - bumped).abs() < 1e-6, "{case}: {got} against {bumped} rebuilt");
        }
    }
}

/// The filleted design again, edited before its rebuild has ended: a box is added to it. The body
/// is kept as saved then too, the fillet the wall no longer takes is suppressed, and the box stays,
/// so no step of the design fails.
#[test]
fn a_fillet_lost_with_a_bump_is_suppressed_in_a_design_edited_meanwhile() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-spline-side-narrow-bump-filleted-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    run(&mut opened, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [20, 0, 0], "operation": "new"}));
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("built when this design was saved"), "told twice: {said}");
    assert!(said.contains("Body1 came out differently") && said.contains("The body as it was saved is kept"), "{said}");
    assert!(said.contains("Fillet1 can't be rebuilt in this version (") && said.contains("so it is suppressed in the timeline"), "{said}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "no step fails: {:?}", opened.model.results);
    let volume = body_volumes(&mut opened).into_iter().map(|(_, v)| v).sum::<f64>();
    let saved = 320.0 - (1.0 - PI / 4.0) * 0.25 * 8.0;
    assert!((volume - (saved + 1.0)).abs() < 1e-6, "{volume} against {saved} and the box");
}

/// #29743: `draft-leaning-side-refused-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --allow-errors --save`), is a 20 mm cube whose +x side is drafted 5° about z = 0 (Lean), then 3°
/// more (Lean More). Lean More was made while Lean was suppressed, on the upright side. With Lean
/// back, 0.70.0 refused it because the side already leans, and saved the cube with Lean alone.
///
/// A side leaning `a` about z = 0 takes a wedge 20 wide, 20 high and `20 tan a` deep off the cube:
/// `4000 tan a`. The design opens as saved (5°), says that Block came out differently and keeps it,
/// and Undo shows the side at 5° + 3° = 8° with no step failing.
///
/// Beyond main's test: it keeps adding its angle after an edit before it and one of its own (behaviour
/// decision 262). The block 24 high is 9600 mm3, its side `a` over takes `20 x 24 x 24 / 2 x tan a`.
#[test]
fn a_draft_of_a_leaning_side_refused_by_0_70_0_builds_when_opened() {
    let leaning = |degrees: f64| 8000.0 - 4000.0 * degrees.to_radians().det_tan();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-leaning-side-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, degrees: f64| {
        let now = body_volumes(s);
        assert!(matches!(&now[..], [(name, v)] if name == "Block" && (v - leaning(degrees)).abs() < 1e-6), "{when}: {now:?}");
    };
    holds(&mut s, "shown as saved", 5.0);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    holds(&mut s, "kept as saved", 5.0);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 8.0);
    let taller = |degrees: f64| 9600.0 - 5760.0 * degrees.to_radians().det_tan();
    for (feature, set, want) in [("Box1", json!({"height": "24"}), taller(8.0)), ("Lean More", json!({"angle": "4 deg"}), taller(9.0))] {
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        let now = body_volumes(&mut s);
        assert!(matches!(&now[..], [(_, v)] if (v - want).abs() < 1e-6), "{feature} edited: {now:?}, not {want}");
    }
}

/// Behaviour decision 262: a cube of 20 mm, its side at x = 20 drafted 5° about z = 0 and then 3°. A side
/// leaning `a` takes `20 x h x h / 2 x tan a` off a block `h` high. The second draft adds to the first,
/// 5° + 3° = 8°, made here or saved on solidcore. One of our builds on scx before the decision meant 3°,
/// and its design keeps that. Each stays so after the block is made 24 high, the angle edited to 4, and the
/// draft made again with 3. A draft added to any of them is a new one and adds its own angle. 0° is refused,
/// but in our builds' own draft, where it stands the side upright.
#[test]
fn a_draft_on_a_leaning_side_adds_its_angle_but_in_a_design_of_our_earlier_builds() {
    let holds = |s: &mut Session, when: &str, high: f64, degrees: f64| {
        let want = 400.0 * high - 10.0 * high * high * degrees.to_radians().det_tan();
        let now = body_volumes(s);
        assert!(matches!(&now[..], [(_, v)] if (v - want).abs() < 1e-6), "{when}: {now:?}, not {want}");
    };
    let more = |angle: f64| json!({"faces": [[20, 10, 0.1]], "angle": angle, "neutral": "XY"});
    let again = |angle: f64| json!({"feature": "Lean More", "command": "solid.draft", "params": more(angle)});
    let refused = |s: &mut Session, command: &str, p: Value| {
        let e = s.execute(command, &p).unwrap_err().to_string();
        assert!(e.contains("draft angle must be between −90° and 90°, and not 0°"), "{command}: {e}");
    };
    let mut made = Session::default();
    run(&mut made, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block", "name": "Cube"}));
    run(&mut made, "solid.draft", json!({"faces": [[20, 10, 10]], "angle": 5, "neutral": "XY", "name": "Lean"}));
    holds(&mut made, "the first draft", 20.0, 5.0);
    let mut second = more(3.0);
    second["name"] = json!("Lean More");
    run(&mut made, "solid.draft", second);
    holds(&mut made, "made here", 20.0, 8.0);
    refused(&mut made, "solid.draft", more(0.0));
    refused(&mut made, "timeline.redefine", again(0.0));
    holds(&mut made, "after two refusals", 20.0, 8.0);
    assert!(!made.doc.to_json().contains("from_pull"), "a new draft writes no mark");
    let open = |text: &str| Session::new(solidcraft_doc::Document::from_json(text).unwrap());
    // Saved by this build, which stamps it scx as our earlier builds did: they lack the change's name.
    let mut now: Value = serde_json::from_str(&made.doc.to_json()).unwrap();
    now["kernel"] = json!({"route": {"*": "scx"}});
    holds(&mut open(&now.to_string()), "saved and opened here", 20.0, 8.0);
    for (kernel, had) in [(Some("scx"), 0.0), (Some("solidcore"), 5.0), (None, 5.0)] {
        let mut file: Value = serde_json::from_str(&made.doc.to_json()).unwrap();
        file["format_pending"].as_array_mut().unwrap().retain(|n| n != "draft-from-pull");
        file.as_object_mut().unwrap().remove("kernel");
        if let Some(kernel) = kernel {
            file["kernel"] = json!({"route": {"*": kernel}});
        }
        let mut s = open(&file.to_string());
        holds(&mut s, &format!("{kernel:?}"), 20.0, had + 3.0);
        // Saved now, each draft says it itself, whoever's stamp the file has.
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        saved["kernel"] = json!({"route": {"*": "scx"}});
        holds(&mut open(&saved.to_string()), &format!("{kernel:?}, saved again"), 20.0, had + 3.0);
        run(&mut s, "timeline.edit", json!({"feature": "Cube", "set": {"height": "24"}}));
        holds(&mut s, &format!("{kernel:?}, the block 24 high"), 24.0, had + 3.0);
        run(&mut s, "timeline.edit", json!({"feature": "Lean More", "set": {"angle": "4 deg"}}));
        holds(&mut s, &format!("{kernel:?}, edited to 4"), 24.0, had + 4.0);
        run(&mut s, "timeline.redefine", again(3.0));
        holds(&mut s, &format!("{kernel:?}, made again with 3"), 24.0, had + 3.0);
        run(&mut s, "solid.draft", more(2.0));
        holds(&mut s, &format!("{kernel:?}, a new draft on it"), 24.0, had + 5.0);
        refused(&mut s, "solid.draft", more(0.0));
        let mut s = open(&file.to_string());
        if kernel == Some("scx") {
            run(&mut s, "timeline.redefine", again(0.0));
            holds(&mut s, "our own draft made again with 0", 20.0, 0.0);
        } else {
            refused(&mut s, "timeline.redefine", again(0.0));
        }
    }
}

/// A side drawn as a spline through 40 points on a straight 900 mm line, 19 m from the origin and
/// turned: rounding leaves the spline's points off the line by more than 1e-12 mm, which is no
/// bend. The wall is flat, so Offset Face moves it: 900 x 450 x 10, then 1 more on the 900 x 10
/// side, 4 059 000 mm3. Taken for bent, the side was a spline face and the move refused.
#[test]
fn a_straight_spline_side_far_from_the_origin_is_a_flat_face() {
    let turn = 0.125_330_719_181_161_34;
    let (s, c) = (solidcraft_math::det::sin(turn), solidcraft_math::det::cos(turn));
    let at = |x: f64, y: f64| [c * x - s * y - 18_784.0, s * x + c * y + 6_867.0];
    let mut session = Session::default();
    run(&mut session, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let points: Vec<[f64; 2]> = (0..40).map(|i| at(900.0 * f64::from(i) / 39.0, 0.0)).collect();
    run(&mut session, "sketch.spline.fit_point", json!({"points": points}));
    run(&mut session, "sketch.line", json!({"points": [at(900.0, 0.0), at(900.0, -450.0), at(0.0, -450.0), at(0.0, 0.0)]}));
    run(&mut session, "sketch.finish", json!({}));
    run(&mut session, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    let volume = |session: &mut Session| body_volumes(session).into_iter().map(|(_, v)| v).sum::<f64>();
    assert!((volume(&mut session) - 4_050_000.0).abs() < 1e-3);
    let [x, y] = at(450.0, 0.0);
    run(&mut session, "solid.offset_face", json!({"faces": [[x, y, 5]], "distance": 1}));
    let moved = volume(&mut session);
    assert!((moved - 4_059_000.0).abs() < 1e-3, "{moved}");
}

/// A Fillet, Chamfer, Shell or Offset Face on a side with a narrow bump (#36318: the wall above,
/// the point at x = 2.84 raised 0.3, 0.03 or 0.003) that is refused says where the bump is, half
/// way up the wall at that point, and what helps. One on another side is made, and one refused
/// there for its own size doesn't blame the bump.
#[test]
fn a_feature_refused_at_a_narrow_bump_names_it() {
    let wall = |height: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let points: Vec<[f64; 2]> = (0..=200).map(|i| [f64::from(i) * 0.04, if i == 71 { height } else { 0.0 }]).collect();
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        run(&mut s, "sketch.line", json!({"points": [[8, 0], [8, -4], [0, -4], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
        s
    };
    let note = "The flat side at (2.840, 0.000, 5.000) has a narrow bump, which is in the way. Straighten the spline";
    for height in [0.3, 0.03, 0.003] {
        // (a refused command leaves the design as it was)
        let mut s = wall(height);
        for (id, params) in [
            ("solid.fillet", json!({"edges": [[5, 0, 10]], "radius": 0.5})),
            ("solid.chamfer", json!({"edges": [[5, 0, 10]], "distance": 0.3})),
            ("solid.shell", json!({"faces": [[4, -2, 10]], "thickness": 0.5})),
            ("solid.offset_face", json!({"faces": [[5, 0, 5]], "distance": 1})),
        ] {
            let refused = s.execute(id, &params).map(|_| ()).unwrap_err().to_string();
            assert!(refused.contains(note), "raised {height}, {id}: {refused}");
            assert!(solidcraft_doc::bump_note::bump_note(&refused).is_some_and(|n| n.starts_with(note)), "{refused}");
        }
        let refused = s.execute("solid.fillet", &json!({"edges": [[4, -4, 10]], "radius": 50})).map(|_| ()).unwrap_err().to_string();
        assert!(!refused.contains("narrow bump"), "{refused}");
        run(&mut s, "solid.fillet", json!({"edges": [[4, -4, 10]], "radius": 0.4}));
    }
    // A size too large for the body, beside the bump or not, is refused for its size alone.
    let mut s = wall(0.3);
    for (id, params, reason) in [
        ("solid.fillet", json!({"edges": [[8, 0, 5]], "radius": 50}), "it builds at a radius of 3.99 mm"),
        // Test change: a refusal names a size that builds, not the largest that fits (behaviour decision 181).
        ("solid.chamfer", json!({"edges": [[8, 0, 5]], "distance": 50}), "it builds at a distance of 11.99 mm"),
        ("solid.shell", json!({"faces": [[4, -2, 10]], "thickness": 2.5}), "the wall may be too thick"),
        ("solid.shell", json!({"faces": [[4, -2, 10]], "thickness": 6}), "the wall may be too thick"),
        ("solid.offset_face", json!({"faces": [[5, 0, 5]], "distance": -5}), "the face may move in too far"),
    ] {
        let refused = s.execute(id, &params).map(|_| ()).unwrap_err().to_string();
        assert!(refused.contains(reason) && !refused.contains("narrow bump"), "{id}: {refused}");
    }
}

/// The port's own part of [`a_feature_refused_at_a_narrow_bump_names_it`]: a refusal in this
/// kernel's own kinds (what scx does not build, a refusal that carries its place) names the bump
/// too, after the refusal's own words, and keeps the place it carries.
#[test]
fn a_refusal_with_its_own_place_names_a_narrow_bump_too() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let points: Vec<[f64; 2]> = (0..=200).map(|i| [f64::from(i) * 0.04, if i == 71 { 0.3 } else { 0.0 }]).collect();
    run(&mut s, "sketch.spline.control_point", json!({"points": points}));
    run(&mut s, "sketch.line", json!({"points": [[8, 0], [8, -4], [0, -4], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10}));
    for (id, params) in
        [("solid.fillet", json!({"edges": [[5, 0, 10]], "radius": 0.5})), ("solid.chamfer", json!({"edges": [[5, 0, 10]], "distance": 0.3}))]
    {
        let refused = s.execute(id, &params).map(|_| ()).unwrap_err().to_string();
        let (own, note) =
            refused.split_once(". The flat side at (2.840, 0.000, 5.000) has a narrow bump").unwrap_or_else(|| panic!("{id}: {refused}"));
        assert!(!own.is_empty() && !note.contains("narrow bump"), "{id}: said once: {refused}");
    }
}

/// The volume of a U 1 thick about the open path (0, 0), (0, 20), (30, 20), (30, 0), the path's
/// corners rounded 1, extruded 10 with its walls leaning out by `t` per mm, 0.5 or more in all.
///
/// Moved out by `d = t z` the sharp U is `(1 + 2d)(70 + 2d) = 70 + 142 d + 4 d²`. A right corner
/// rounded to `r` holds `(1 - π/4) r²` between its arc and the corner: the two outside rounds, of
/// radius `1.5 + d`, leave that out, and the two inside ones, of radius `0.5 - d` until that is
/// used up at `d = 0.5`, fill it. With `dz = dd / t` and `D = 10 t` the integral is below.
fn leaning_u_volume(t: f64) -> f64 {
    let d = 10.0 * t;
    let cube = |x: f64| x * x * x;
    let sharp = 70.0 * d + 71.0 * d * d + 4.0 / 3.0 * cube(d);
    let rounds = 2.0 * (1.0 - PI / 4.0) * (cube(0.5) - cube(1.5 + d) + cube(1.5)) / 3.0;
    (sharp + rounds) / t
}

/// #38114, as reported: the taper uses up the inside rounds 5.715 mm up, and the corners go on
/// sharp from there. It was refused as closing the wall, which gets thicker all the way.
#[test]
fn a_thin_extrude_builds_past_the_height_where_its_taper_uses_up_the_inside_rounds() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 20], [30, 20], [30, 0]], "closed": false}));
    run(&mut s, "sketch.fillet", json!({"points": ["l1.end", "l2.end"], "radius": "1"}));
    run(&mut s, "sketch.finish", json!({}));
    let curves = ["l1", "a1", "l2", "a2", "l3"];
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": 1, "curves": curves, "thin": true, "side": "center", "thickness": "1", "taper": "5", "distance": "10", "operation": "new"}),
    );
    let want = leaning_u_volume(5f64.to_radians().det_tan());
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "{got} against {want}");
    let state = s.model.state();
    let b = &state.body("Body1").unwrap().body;
    assert_eq!(b.shell_count(), 1);
    assert!(b.validity().is_empty(), "{:?}", b.validity());
}

/// `thin-extrude-inside-round-used-up-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (#38114): a
/// 40 x 30 x 5 plate (Plate) and the U above joined on top of it (U), its taper the parameter
/// `Lean`. It was made at 2 degrees, where the rounds last, and then changed to 5, which 0.69.0
/// refused: it saved the plate alone. The design opens as saved, the note says that Plate came
/// out differently, and Undo shows it with the U.
#[test]
fn a_tapered_thin_extrude_refused_by_0_69_0_builds_when_opened() {
    let plate = 40.0 * 30.0 * 5.0;
    let rebuilt = plate + leaning_u_volume(5f64.to_radians().det_tan());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-extrude-inside-round-used-up-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut opened), plate) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    assert!(opened.model.results.iter().any(|r| r.name == "U" && r.error.is_some()), "0.69.0 refused the extrude");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    assert!(rel(volume(&mut opened), plate) < 1e-9, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    assert!(rel(volume(&mut opened), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut opened));
}

//! Drafts and drafted extrudes whose saved results change on open.
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN)).sum()
}

/// `draft-notch-split-0.67.1.sc` was saved by the SolidCraft 0.67.1 release CLI: the 10 × 4
/// profile notched down to (5, 1), `(0,0) (10,0) (10,4) (6,4) (5,1) (4,4) (0,4)`, extruded 1 with
/// a 45° inward taper and `corner: preserve_curvature`. 0.67.1 built it at 21.651561819869034 mm³,
/// a body whose section crossed itself where the notch's tip reaches the base (#33619). Opened
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// rebuilt as the two parts the section pinches into, at the closed form 22.495725 mm³
/// (solidcore-ops `tests/sweep.rs`, `a_drafted_notch_that_splits_the_section_extrudes_to_both_parts`).
#[test]
fn a_drafted_notch_saved_by_0_67_1_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-notch-split-0.67.1.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 21.651561819869034), "shown as 0.67.1 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 21.651561819869034), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 22.495725), "rebuilt: {rebuilt}");
}

/// A 26.1 × 55 × 55.7 block with a hole of radius 4.7 through it, its side at x = 26.1 drafted
/// by `angle` degrees about the XY plane, and the volume that leaves.
fn drafted_into_a_hole(angle: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 26.1, "width": 55.0, "height": 55.7, "corner": [0, 0, 0], "body_name": "A"}));
    let hole = json!({"base": [14.06, 27.5, -1], "axis": "Z", "radius": 4.7, "height": 57.7, "operation": "cut", "targets": ["A"]});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "solid.draft", json!({"faces": [[26.1, 27.5, 27.85]], "angle": angle, "neutral": "XY"}));
    volume(&s)
}

// Near the top the drafted face cuts into the hole (#37554). At height z the face stands at
// X(z) = 26.1 − z·tan a, which reaches the hole's side, x = 18.76, at z = 7.34/tan a. The part's
// volume is 55·(26.1·55.7 − tan a·55.7²/2) − π·4.7²·55.7, and with it the piece of the hole beyond
// the face, the integral from there to 55.7 of r²·acos(d/r) − d·√(r² − d²), d = X(z) − 14.06.

/// At 8° the face reaches the hole at z = 52.226814 and the piece beyond it is 1.915098.
#[test]
fn a_drafted_face_that_cuts_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(8.0);
    assert!((got - 64103.078965).abs() < 1e-4, "{got}");
}

/// At 7.9° the face reaches the hole at z = 52.896529 and the piece beyond it is 1.102338.
#[test]
fn a_drafted_face_that_cuts_slightly_less_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(7.9);
    assert!((got - 64254.079157).abs() < 1e-4, "{got}");
}

/// `draft-into-hole-refused-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the block
/// and hole above, drafted by the parameter `taper`, built at 7.9° and then changed to 8°, where
/// 0.70.0 refused the draft. So the design holds the block with its hole and no draft. Opened
/// now, it is shown as saved, then drafted, the note naming the step that builds now, and Undo
/// shows it as saved.
///
/// As saved: 26.1·55·55.7 − π·4.7²·55.7 = 79957.35 − 3865.456442 = 76091.893558.
///
/// Drafted, with t = tan 8° = 0.1405408347: the block is 55·(26.1·55.7 − t·55.7²/2)
/// = 55·(1453.77 − 218.013267) = 67966.620308. The face stands d = 26.1 − 55.7·t − 14.06
/// = 4.2118755 from the hole's axis at the top. At each height the part of the hole beyond the
/// face has the area r²·acos(d/r) − d·√(r² − d²), with r = 4.7, and dz = −dd/t, so over the
/// heights it is (r²·s − r²·d·acos(d/r) − s³/3)/t with s = √(r² − d²) = 2.0856905 and
/// acos(d/r) = 0.4597945, which is 1.915098. That volume is missing from the hole, so the part is
/// 67966.620308 − 3865.456442 + 1.915098 = 64103.078964.
#[test]
fn a_draft_into_a_hole_refused_by_0_70_0_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-into-hole-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-4;
    let saved = volume(&opened);
    assert!(near(saved, 76091.893558), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut opened, &said, "A");
    let kept = volume(&opened);
    assert!(near(kept, 76091.893558), "kept as saved: {kept}");
    run(&mut opened, "edit.redo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 64103.078965), "rebuilt: {rebuilt}");
}

/// `draft-floor-ribs-0.75.0.sc` was saved by the SolidCraft 0.75.0 release CLI (#13701): a block of
/// 80 x 79 x 32.5 with a pocket 74 x 73 in it, walls of 3, a floor of 2.5 and four ribs on the
/// floor, x from 46 to 51, 3 wide and up to z = 10. The floor is drafted 5 degrees about the
/// pocket's end x = 77. It falls by t = tan 5 = 0.0874886635 per mm, so it is at the underside at
/// x = 77 - 2.5 / t = 48.4248692 and leaves the block from there to the pocket's other end x = 3,
/// a slot 45.4248692 long. 0.75.0 left the underside closed there without a message: 26452.896481.
///
/// The pocket takes 73 (74 x 30 + t (74^2 - 45.4248692^2) / 2) = 172957.519 of the block's 205400.
/// A rib stands on the underside up to the slot's end and on the floor past it, so the ribs add
/// 4 x 3 (10 x 5 - t (51 - 48.4248692)^2 / 2) = 596.519019. Together that is 33038.999701.
///
/// Opened now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// rebuilt.
#[test]
fn a_floor_drafted_through_the_underside_between_ribs_saved_by_0_75_0_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-floor-ribs-0.75.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 26_452.896481), "shown as 0.75.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 26_452.896481), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 33_038.999701), "rebuilt: {rebuilt}");
}

/// A session with one tapered extrude of the closed polygon `pts`, or the refusal.
fn tapered(pts: serde_json::Value, extent: serde_json::Value) -> Result<Session, String> {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "S"});
    if let (Some(p), Some(extent)) = (p.as_object_mut(), extent.as_object()) {
        p.extend(extent.clone());
    }
    s.execute("solid.extrude", &p).map_err(|e| e.to_string())?;
    Ok(s)
}

fn warning(s: &Session) -> Option<String> {
    s.model.results.last().and_then(|r| r.warning.clone())
}

/// #36572: a 0.2 mm strip leaning in 3 degrees closes at 0.1 / tan 3 deg = 1.9081 mm, and the
/// extrude says so; one that runs its whole distance says nothing.
#[test]
fn a_taper_that_closes_the_profile_says_how_far_it_reached() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let note = "the taper closes the profile 1.908 mm from the start, short of the 10 mm asked for";
    let one = tapered(strip.clone(), json!({"distance": 10, "taper": "-3 deg"})).unwrap();
    assert_eq!(warning(&one).as_deref(), Some(note));
    let both = tapered(strip.clone(), json!({"distance": 10, "distance2": 1, "taper": "-3 deg"})).unwrap();
    assert_eq!(warning(&both).as_deref(), Some(note), "only the first side is short");
    for extent in
        [json!({"distance": 1.9, "taper": "-3 deg"}), json!({"distance": 10, "taper": "-0.5 deg"}), json!({"distance": 10, "taper": "3 deg"})]
    {
        assert_eq!(warning(&tapered(strip.clone(), extent.clone()).unwrap()), None, "{extent}");
    }
}

/// #36572: a 0.2 mm strip beside a 2 mm one is refused with its width, the depth 0.1 / tan 3 deg
/// it closes at, and a distance and a taper (below atan(0.1 / 10) = 0.5729 deg) that build.
#[test]
fn a_refused_taper_names_the_narrow_part_and_what_builds() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let Err(e) = tapered(step.clone(), json!({"distance": 10, "taper": "-3 deg"})) else { panic!("built") };
    assert!(e.contains("the profile is 0.2 mm wide there, which closes 1.9081 mm from the start"), "{e}");
    assert!(e.contains("a distance of 1.9042 mm builds, and so does a taper within 0.5717° of straight"), "{e}");
    for extent in [json!({"distance": 1.9042, "taper": "-3 deg"}), json!({"distance": 10, "taper": "-0.5717 deg"})] {
        assert_eq!(warning(&tapered(step.clone(), extent.clone()).unwrap()), None, "{extent}");
    }
}

/// #36572: what a refusal says builds was tried on one side of a two-sided extrude, so it names
/// the side: with the first distance shortened as it says, the second side is the one refused.
#[test]
fn a_refused_taper_on_two_sides_names_the_side() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let refusal = |extent: serde_json::Value| tapered(step.clone(), extent).err().unwrap();
    let e = refusal(json!({"distance": 10, "distance2": 10, "taper": "-3 deg"}));
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for the first side only)"), "{e}");
    let e = refusal(json!({"distance": 1.9042, "distance2": 10, "taper": "-3 deg"}));
    assert!(e.ends_with("(for the second side only)"), "{e}");
    let e = refusal(json!({"distance": 20, "direction": "symmetric", "taper": "-3 deg"}));
    assert!(e.ends_with("(for each side)"), "{e}");
}

/// #36572: Through All's tool runs past the bodies by a margin nobody asked for. A strip that
/// closes at 1.9081 mm goes through a 1.9 mm plate, and is short only in a thicker one.
#[test]
fn a_tapered_through_all_is_short_only_when_it_does_not_go_through() {
    let plate = json!([[-5, -5], [5, -5], [5, 25], [-5, 25]]);
    for (thick, note) in
        [(1.9, None), (5.0, Some("the taper closes the profile 1.908 mm from the start, short of the 5 mm to the far side of the bodies"))]
    {
        let mut s = tapered(plate.clone(), json!({"distance": thick})).unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Strip"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0.2, 0], [0.2, 20], [0, 20]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Strip", "through_all": true, "operation": "cut", "taper": "-3 deg"}));
        assert_eq!(warning(&s).as_deref(), note, "{thick} mm");
    }
}

/// A session with sketch `S` of the closed polygons `loops`.
fn sketched(loops: &[serde_json::Value]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for pts in loops {
        run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #36572: in the one sheet of a surface extrude a profile that runs the whole 10 mm must not hide
/// one that closes at 1.9081 mm, and a refusal says which profile its distance was tried on.
#[test]
fn a_tapered_surface_extrude_reports_each_profile() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let wide = json!([[5, 0], [10, 0], [10, 20], [5, 20]]);
    let step = json!([[20, 0], [22, 0], [22, 20], [20.2, 20], [20.2, 40], [20, 40]]);
    let extrude =
        |s: &mut Session| s.execute("surface.extrude", &json!({"sketch": "S", "distance": 10, "taper": "-3 deg"})).map_err(|e| e.to_string());
    let mut s = sketched(&[strip, wide.clone()]);
    extrude(&mut s).unwrap();
    let note = "the taper closes 1 of 2 profiles 1.908 mm from the start, short of the 10 mm asked for";
    assert_eq!(warning(&s).as_deref(), Some(note));
    let e = extrude(&mut sketched(&[wide, step])).unwrap_err();
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for profile 2 of 2 only)"), "{e}");
}

/// #36572: the distance a refusal names was tried on the outline that closes, not on the profile's
/// holes, so with a hole it says so.
#[test]
fn a_refused_taper_of_a_profile_with_a_hole_names_the_outline() {
    let step = json!([[0, 0], [10, 0], [10, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let mut s = sketched(&[step, json!([[4, 5], [6, 5], [6, 7], [4, 7]])]);
    let p = json!({"sketch": "S", "profiles": [{"point": [1, 1]}], "distance": 10, "taper": "-3 deg"});
    let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for one outline of the profile only)"), "{e}");
}

/// Draws sketch `name` of the closed polygon `pts` (none when empty) and a circle of `radius` about
/// the origin.
fn draw_round(s: &mut Session, name: &str, pts: serde_json::Value, radius: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": name}));
    if pts.as_array().is_some_and(|p| !p.is_empty()) {
        run(s, "sketch.line", json!({"points": pts, "closed": true}));
    }
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
    run(s, "sketch.finish", json!({}));
}

/// #38870: an outward taper narrows a hole. One of radius 0.5 in a plate closes at
/// 0.5 / tan 3 deg = 9.5406 mm, so a 20 mm plate has a blind hole and says so. At 1 deg it would
/// close at 28.6 mm, past the far side, and nothing is said.
#[test]
fn a_taper_that_closes_a_hole_says_how_far_it_reached() {
    let plate = json!([[-20, -20], [20, -20], [20, 20], [-20, 20]]);
    let note = "the taper closes a hole 9.541 mm from the start, short of the 20 mm asked for";
    for (command, extent, want) in [
        ("solid.extrude", json!({"distance": 20, "taper": "3 deg"}), Some(note)),
        ("solid.extrude", json!({"distance": 40, "direction": "symmetric", "taper": "3 deg"}), Some(note)),
        ("solid.extrude", json!({"distance": 20, "distance2": 5, "taper": "3 deg", "taper2": "-3 deg"}), Some(note)),
        ("surface.extrude", json!({"distance": 20, "taper": "3 deg"}), Some(note)),
        ("solid.extrude", json!({"distance": 20, "taper": "1 deg"}), None),
        ("solid.extrude", json!({"distance": 9.5, "taper": "3 deg"}), None),
        ("solid.extrude", json!({"distance": 20, "taper": "-3 deg"}), None),
        ("surface.extrude", json!({"distance": 20, "taper": "1 deg"}), None),
    ] {
        let mut s = Session::default();
        draw_round(&mut s, "S", plate.clone(), 0.5);
        let mut p = json!({"sketch": "S", "profiles": [0]});
        if let (Some(p), Some(extent)) = (p.as_object_mut(), extent.as_object()) {
            p.extend(extent.clone());
        }
        run(&mut s, command, p);
        assert_eq!(warning(&s).as_deref(), want, "{command} {extent}");
    }
}

/// #38870: both sides of a closed curve's thin wall lean one way, so an inward taper closes its
/// inside. A wall 2 mm thick inside a circle of radius 5 has an inside of radius 3, which closes at
/// 3 mm at 45 deg, before the outside does at 5 mm.
#[test]
fn a_taper_that_closes_the_inside_of_a_thin_wall_says_so() {
    for (distance, want) in [(4.0, Some("the taper closes a hole 3 mm from the start, short of the 4 mm asked for")), (2.5, None)] {
        let mut s = Session::default();
        draw_round(&mut s, "S", json!([]), 5.0);
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch": "S", "thin": true, "thickness": 2, "side": "inside", "distance": distance, "taper": "-45 deg"}),
        );
        assert_eq!(warning(&s).as_deref(), want, "{distance} mm");
    }
}

/// #38870: a disc of radius 10 under a face at z = 30 on the axis, slanted or a cylinder's side,
/// closes at 10 mm at 45 deg and never meets it. At 18.2 deg it closes at 10 / tan 18.2 deg =
/// 30.4 mm, just past the face, which cuts its tip off: it reaches the face, and nothing is said.
/// A plate's hole of radius 0.5 closes at 9.5406 mm at 3 deg, at 57.3 mm at 0.5 deg.
#[test]
fn a_taper_that_closes_before_a_slanted_or_curved_to_face_says_so() {
    let to_face = |round: bool, plate: bool, extent: serde_json::Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "W"}));
        if round {
            run(&mut s, "sketch.circle.center", json!({"center": [0, -60], "radius": 30}));
        } else {
            run(&mut s, "sketch.line", json!({"points": [[-40, -26], [40, -34], [40, -50], [-40, -50]], "closed": true}));
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "W", "profiles": [0], "distance": 60, "direction": "symmetric"}));
        if plate {
            draw_round(&mut s, "S", json!([[-20, -20], [20, -20], [20, 20], [-20, 20]]), 0.5);
        } else {
            draw_round(&mut s, "S", json!([]), 10.0);
        }
        let mut p = json!({"sketch": "S", "profiles": [0], "to": [0, 0, 30], "operation": "new_body"});
        if let (Some(p), Some(extent)) = (p.as_object_mut(), extent.as_object()) {
            p.extend(extent.clone());
        }
        run(&mut s, "solid.extrude", p);
        warning(&s)
    };
    let disc = "the taper closes the profile 10 mm from the start, short of the To face";
    let offset = "the taper closes the profile 10 mm from the start, short of the To face with its offset of -5 mm";
    let hole = "the taper closes a hole 9.541 mm from the start, short of the To face";
    for (round, plate, extent, want) in [
        (false, false, json!({"taper": "-45 deg"}), Some(disc)),
        (false, false, json!({"taper": "-45 deg", "distance2": 3}), Some(disc)),
        (false, false, json!({"taper": "-45 deg", "to_offset": -5}), Some(offset)),
        (false, false, json!({"taper": "-18.2 deg"}), None),
        (false, false, json!({"taper": "-10 deg"}), None),
        (true, false, json!({"taper": "-45 deg"}), Some(disc)),
        (true, false, json!({"taper": "-10 deg"}), None),
        (false, true, json!({"taper": "3 deg"}), Some(hole)),
        (false, true, json!({"taper": "0.5 deg"}), None),
    ] {
        assert_eq!(to_face(round, plate, extent.clone()).as_deref(), want, "round {round}, plate {plate}, {extent}");
    }
}

/// Two tapered extrudes saved by the SolidCraft 0.71.0 release CLI, each a wrong body it gave
/// without a message (#38852):
///
/// - `taper-slots-crossing-0.71.0.sc`: a sharp comb outline leaning out, whose slots close on the
///   way up. 0.71.0 let their walls run through each other, 267,639.080 mm³ for 246,989.621.
/// - `taper-round-past-a-side-0.71.0.sc`: a comb outline with rounds leaning in, whose sections
///   part on the way up, 35,708.301 mm³ for 1,318.596.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in or out
/// step by step. Opened now, each is shown and kept as saved with a message that it came out
/// differently; Undo shows the right body.
#[test]
fn tapered_extrudes_saved_wrong_by_0_71_0_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let cases =
        [("taper-slots-crossing-0.71.0.sc", 267_639.0797328142, 246_989.621), ("taper-round-past-a-side-0.71.0.sc", 35_708.30100975355, 1_318.596)];
    crate::run_parallel(cases.len(), |i| {
        let (file, was, right) = cases[i];
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let shown = volume(&opened);
        assert!(near(shown, was), "{file}: shown as saved at first: {shown}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{file}: {said}");
        let kept = volume(&opened);
        assert!(near(kept, was), "{file}: kept as saved: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&opened);
        assert!(near(rebuilt, right), "{file}: rebuilt: {rebuilt}");
    });
}

/// Two plates with a keyhole slot, extruded with a deep inward taper, each saved by a SolidCraft
/// release CLI as a wrong body it gave without a message (#39691). The slot's round is drawn as
/// two arcs, and it is where they join that the round reaches the plate's far side:
///
/// - `taper-keyhole-0.72.0.sc`: 5,254.555 mm³ for 5,286.638.
/// - `taper-keyhole-turned-0.71.0.sc`: 3,148.431 mm³ for 3,400.494.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in step by
/// step. Opened now, each is shown and kept as saved with a message that it came out differently;
/// Undo shows the right body.
#[test]
fn tapered_keyhole_plates_saved_wrong_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let cases = [("taper-keyhole-0.72.0.sc", 5_254.554523, 5_286.637_7), ("taper-keyhole-turned-0.71.0.sc", 3_148.431345, 3_400.493_6)];
    crate::run_parallel(cases.len(), |i| {
        let (file, was, right) = cases[i];
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let shown = volume(&opened);
        assert!(near(shown, was), "{file}: shown as saved at first: {shown}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{file}: {said}");
        let kept = volume(&opened);
        assert!(near(kept, was), "{file}: kept as saved: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&opened);
        assert!(near(rebuilt, right), "{file}: rebuilt: {rebuilt}");
    });
}

fn check_step_draft(s: &Session, name: &str, origin: [f64; 3], normal: [i32; 3], faces: serde_json::Value, want: f64) {
    let mut t = s.scratch();
    run(&mut t, "solid.draft", json!({"angle": "2 deg", "neutral": {"origin": origin, "normal": normal}, "faces": faces}));
    let state = t.model.state();
    let [part] = state.bodies.as_slice() else { panic!("{name} should give one body") };
    assert!(part.body.is_manifold_solid().unwrap(), "{name}");
    let checks = solidcraft_kernel::validity(&part.body);
    assert!(checks.record.is_ok() && matches!(checks.smlib, Some(solidcraft_kernel::SmlibCheck::Valid)), "{name} {checks:?}");
    let got = volume(&t);
    assert!((got - want).abs() < 1e-6, "{name} got {got}, want {want}");
}

/// At depth h below the neutral rib top the walls move out by d = h tan 2°. The extra area is
/// 61d through the plate, 12d + 2d(0.25 + d) through the skirt, and 6d + (6 + 2d)(1.6 + 2d) − 9.6
/// above it. Both ribs share the window wall. Integrate over the three height ranges bounded by 0, 8.7, 11.7 and 14.1.
#[test]
fn draft_rib_past_the_skirt() {
    let t = cad_geom::det::tan(2.0_f64.to_radians());
    let plate = (76.8 * 89.3 - 9.0 * (4.0 - std::f64::consts::PI) - 68.0 * 61.0 - 44.0 * 10.0) * 2.4;
    let skirt = (71.5 * 84.0 - 68.5 * 81.0 - 22.0 * 1.5) * 3.0;
    let want = plate + skirt + 4.0 * 88.02 + 3073.374 * t + 1506.744 * t * t;
    let mut script = crate::session();
    script.run_script(&serde_json::from_str(include_str!("../../../examples/regressions/lid_ribs_flush_with_window.json")).unwrap()).unwrap();
    let mut saved = crate::session();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/solidcraft-cli/tests/corpus/issue-616-lid-ribs.solidcraft");
    run(&mut saved, "doc.open", json!({"path": path}));
    for s in [&script, &saved] {
        for (rib, y) in [("F10", 14), ("F11", 48)] {
            let faces = json!([[172.4, 40, 1], [174, y + 3, 9], [173, y, 11], [173, y + 6, 11]]);
            check_step_draft(s, rib, [173.0, f64::from(y + 3), 14.1], [0, 0, 1], faces, want);
        }
    }
}

/// The two L prisms less the three through cuts. Slice parallel to the neutral face at signed
/// depth h. Each selected wall of length L adds L h tan 2° and each pair meeting at a convex
/// (concave) corner adds (subtracts) h² tan² 2°. The coefficients are sums over the steps of
/// L Δ(h²)/2 and signed Δ(h³), respectively. Integrate the latter with the factor 1/3.
#[test]
fn draft_stepped_walls_past_the_cross_cuts() {
    let mut s = crate::session();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/action_matrix/designs/crazy-geom-cuts.sc");
    run(&mut s, "doc.open", json!({"path": path}));
    let t = cad_geom::det::tan(2.0_f64.to_radians());
    let want = |linear: f64, cubic: f64| 4363.736 + linear * t + cubic * t * t / 3.0;
    let l1 = json!([[6.6, -2, 6], [-4, -9, 2.6], [-8, -9, 10], [10, -9, -6], [7.4, -9, -1], [9, 2, 0]]);
    check_step_draft(&s, "F2:side:l1", [9.0, 0.0, 6.0], [0, 1, 0], l1, want(1066.812, 2021.296));
    let l4 = json!([[-1, 3.4, 6], [-8, 10, -6], [-4, -9, 2.6], [-8, -9, 10]]);
    check_step_draft(&s, "F2:side:l4", [0.0, 6.0, 6.0], [1, 0, 0], l4, want(1238.628, 1289.792));
    let l9 = json!([
        [-10, -9, 1],
        [-6.4, -9, 1],
        [-8, -9, 0],
        [-8, -9, 10],
        [-4, -9, 2.6],
        [10, -9, -6],
        [7.4, -9, -1],
        [3, -9, -2.6],
        [-8, 2, -10],
        [0, -9, -6]
    ]);
    check_step_draft(&s, "F2:side:l9", [5.0, -10.0, 6.0], [0, -1, 0], l9, want(13_543.816, 15_495.848));
    let l8 = json!([[6.6, -2, -6], [3, -5, -3.2], [3, 6, -2.6], [10, -9, -6], [7.4, -9, -1], [9, -5, 2.4]]);
    check_step_draft(&s, "F5:side:l8", [9.0, -1.8, 1.0], [0, -1, 0], l8, want(540.388, -854.36));
    let l10 = json!([[0, -9, -6], [3, -5, -3.2], [3, -9, -2.6], [10, -9, -6], [7.4, -9, -1], [9, -5, 2.4]]);
    check_step_draft(&s, "F5:side:l10", [9.0, -7.8, 1.0], [0, 1, 0], l10, want(-2409.896, 823.616));
}

/// With the rib's +Y side (F10:+y) fixed, the window edge at y = 66.4 cuts
/// through the skirt edge at x = 104.15. Neither edge ends at the crossing.
#[test]
fn draft_refuses_a_rib_whose_window_loop_crosses_itself() {
    let mut s = crate::session();
    s.run_script(&serde_json::from_str(include_str!("../../../examples/regressions/lid_ribs_flush_with_window.json")).unwrap()).unwrap();
    let draft = json!({
        "angle": "2 deg",
        "body": "Lid",
        "faces": [
            [104.4, 39.93333333333334, 0.8],
            [103.33333333333333, 16.0, 14.1],
            [102.8, 16.0, 8.3],
            [104.31666666666668, 38.666666666666664, 2.4],
            [104.15, 38.66666666666666, 3.4],
            [149.81666666666666, 3.15, 5.4]
        ],
        "neutral": {"normal": [0, 1, 0], "origin": [103.78333333333333, 20.0, 11.2]}
    });
    let error = s.execute("solid.draft", &draft).unwrap_err();
    assert!(error.to_string().contains("crosses itself"), "{error}");
}

fn check_touching_draft(s: &Session, want: f64) {
    let state = s.model.state();
    let [part] = state.bodies.as_slice() else { panic!("expected one drafted solid") };
    assert!(part.body.is_manifold_solid().unwrap());
    let checks = solidcraft_kernel::validity(&part.body);
    assert!(checks.record.is_ok() && matches!(checks.smlib, Some(solidcraft_kernel::SmlibCheck::Valid)), "{checks:?}");
    let got = volume(s);
    assert!((got - want).abs() < 1e-6, "got {got}, want {want} mm³");
}

/// At (-1, 17, 10) the corner reaches the edge and turns back on the same side.
/// At signed height h from the neutral plane, integrate (32 + 2h)(14 + 2h) from -6 to 0,
/// (5 + 2h)(15 + h) from 0 to 10, and the projecting strip 3(5 + 2h) from 0 to 4.
#[test]
fn draft_builds_when_a_wedge_corner_touches_an_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 32, "width": 14, "height": 6, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [3, 2, 6], "length": 5, "width": 15, "height": 10, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.box", json!({"corner": [0, 8, 6], "length": 5, "width": 5, "height": 4, "operation": "join", "targets": ["A"]}));
    let faces = json!([
        [13.3333333333, 14, 2],
        [0, 7.3333333333, 2],
        [10.6666666667, 0, 2],
        [32, 4.6666666667, 2],
        [8, 11, 12.6666666667],
        [4.6666666667, 2, 12.6666666667],
        [3, 9, 14],
        [2, 8, 8.6666666667],
        [2, 13, 7.3333333333]
    ]);
    let neutral = json!({"origin": [24, 5.3333333333, 6], "normal": [0, 0, 1]});
    run(&mut s, "solid.draft", json!({"body": "A", "angle": -45, "faces": faces, "neutral": neutral}));
    check_touching_draft(&s, 1320.0 + 9500.0 / 3.0 + 108.0);
}

/// The end wall passes (2, 24) where the circular boss is tangent to the side wall.
/// With d(x) = (15.757272 - x) tan(4.5746782°), the plate, block and boss contribute
/// 14·34(4 + d(7)), 13·15·14 + 15d(14.5) and 16π(17 + d(6)). Subtract 14 times the
/// overlapping circular segment 16 acos(1/4) - √15. Only the short end wall left of the
/// boss moves. Its added area is the integral from y = 23 to 24 + d(2) of the smaller
/// of 4 - √(16 - (y - 24)²) and (23 + d(2) - y)/tan(4.5746782°), or 0.042108855318 mm².
#[test]
fn draft_builds_when_a_boss_touches_the_side_wall() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 14, "width": 34, "height": 4, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [2, 8, 4], "length": 13, "width": 15, "height": 14, "operation": "join", "targets": ["A"]}));
    run(&mut s, "solid.cylinder", json!({"axis": "Z", "base": [6, 24, 4], "radius": 4, "height": 17, "operation": "join", "targets": ["A"]}));
    let faces = json!([
        [4.666666666666666, 11.333333333333332, 0.0],
        [14.333333333333332, 18.0, 4.0],
        [2.0423388845975277, 23.0, 11.0],
        [6.635516523279638, 21.582489713262767, 21.0]
    ]);
    let neutral = json!({"origin": [15.757272, 13.0, 8.666666666666666], "normal": [1, 0, 0]});
    run(&mut s, "solid.draft", json!({"body": "A", "angle": 4.5746782, "faces": faces, "neutral": neutral}));
    check_touching_draft(&s, 5621.7611256063265 + 14.0 * 0.042108855318);
}

/// The tilted top has height (y - 40 + r)/2 above the plate. Its low point
/// touches the foot, and its mean height over the disk is the centre height.
fn draft_round_boss_to_foot(r: f64, neutral_y: f64, ribs: usize) {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 23.52, "body_name": "P"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [50, 40, 11.76], "radius": r, "height": 31.133, "axis": [0, 0, 1], "operation": "join", "targets": ["P"]}),
    );
    let mut want = 100.0 * 80.0 * 23.52 + std::f64::consts::PI * r * r * (19.373 - (neutral_y - 40.0) / 2.0);
    for x in [25, 50].into_iter().take(ribs) {
        run(&mut s, "solid.box", json!({"corner": [x, 41, 23.52], "length": 25, "width": 2, "height": 2, "operation": "join", "targets": ["P"]}));
        // Both ribs stay below the top. Subtract the overlap with the half disk
        // by integrating sqrt(r² - u²) from u = 1 to 3, where u = y - 40.
        let under = |u: f64| (u * (r * r - u * u).sqrt() + r * r * cad_geom::det::asin(u / r)) / 2.0;
        want += 2.0 * (25.0 * 2.0 - (under(3.0) - under(1.0)));
    }
    let neutral = json!({"origin": [50, neutral_y, 23.52], "normal": [0, 1, 0]});
    run(&mut s, "solid.draft", json!({"body": "P", "angle": "-atan(0.5)", "faces": [[50.09168, 40.18336, 42.893]], "neutral": neutral}));
    check_touching_draft(&s, want);
}

#[test]
fn draft_round_boss_touches_foot() {
    draft_round_boss_to_foot(9.168, 69.578, 0);
    draft_round_boss_to_foot(10.168, 68.578, 0);
}

#[test]
fn draft_round_boss_touches_foot_with_one_rib() {
    draft_round_boss_to_foot(9.168, 69.578, 1);
}

#[test]
fn draft_round_boss_touches_foot_with_two_ribs() {
    draft_round_boss_to_foot(9.168, 69.578, 2);
}

#[test]
fn draft_round_boss_crossing_foot_with_split_lines_is_refused() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 80, "height": 23.52, "body_name": "P"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [50, 40, 11.76], "radius": 9.168, "height": 31.1329, "axis": [0, 0, 1], "operation": "join", "targets": ["P"]}),
    );
    for x in [49.943, 50.057] {
        run(&mut s, "solid.split_face", json!({"body": "P", "faces": [[99, 1, 23.52]], "plane": {"origin": [x, 40, 23.52], "normal": [1, 0, 0]}}));
    }
    let neutral = json!({"origin": [50, 69.578, 23.52], "normal": [0, 1, 0]});
    let err = s
        .execute("solid.draft", &json!({"body": "P", "angle": "-atan(0.5)", "faces": [[50.09168, 40.18336, 42.8929]], "neutral": neutral}))
        .expect_err("split-face self-crossing draft must be refused");
    let msg = err.to_string().to_lowercase();
    assert!(msg.contains("crosses itself"), "expected self-crossing refusal, got {msg}");
}

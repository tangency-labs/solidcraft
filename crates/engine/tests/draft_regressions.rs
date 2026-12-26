//! Drafts and drafted extrudes whose saved results change on open.
use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_math::det::DetMath;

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
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// drafted.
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
fn a_draft_into_a_hole_refused_by_0_70_0_builds_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-into-hole-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-4;
    let saved = volume(&opened);
    assert!(near(saved, 76091.893558), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 76091.893558), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 64103.078965), "rebuilt: {rebuilt}");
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

/// A profile leaning in by 3 degrees has moved in by `z` tan 3 deg at height `z`, and its 0.2 mm wide
/// part is gone from 0.1 / tan 3 deg = 1.908114 mm on. This is the integral of `of(moved in)` over the
/// height, up to `to`: Simpson's rule below and above that height, exact as `of` is a quadratic in each.
fn over_the_height(to: f64, of: impl Fn(f64) -> f64) -> f64 {
    let lean = 3f64.to_radians().det_tan();
    let closes = 0.1 / lean;
    let simpson = |a: f64, b: f64| (b - a) / 6.0 * (of(a * lean) + 4.0 * of((a + b) / 2.0 * lean) + of(b * lean));
    simpson(0.0, to.min(closes)) + if to > closes { simpson(closes, to) } else { 0.0 }
}

/// The section of a `wide` x 20 mm block with a 0.2 x 20 mm strip on its end, each side moved in by `d`.
fn step_section(wide: f64, d: f64) -> f64 {
    (wide - 2.0 * d) * (20.0 - 2.0 * d) + (0.2 - 2.0 * d).max(0.0) * 20.0
}

/// #36572: a 0.2 mm strip leaning in 3 degrees closes at 0.1 / tan 3 deg = 1.9081 mm, and the
/// extrude says so; one that runs its whole distance says nothing.
///
/// Test change (r45): decision 152's words, which also give the place: the strip's two long walls meet over
/// its middle, x = 0.1, and the ridge's middle is y = 10.
#[test]
fn a_taper_that_closes_the_profile_says_how_far_it_reached() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let note = "The walls meet 1.908114 mm along, near (0.1, 10, 1.908), so it ends there, short of the 10 mm asked";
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

/// #36572: a 0.2 mm strip beside a 2 mm one closes at 0.1 / tan 3 deg = 1.9081 mm.
///
/// Test change (r45): main refuses the whole extrude there and names a distance and a taper that build. Here
/// only the strip ends (decision 152) and the wide part goes on to the 10 mm asked, 292.181213 mm³ by the
/// integral of its sections; the note names the strip's end. What main says builds still does, without a note.
#[test]
fn a_refused_taper_names_the_narrow_part_and_what_builds() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let built = tapered(step.clone(), json!({"distance": 10, "taper": "-3 deg"})).unwrap();
    let note = "The walls of one piece meet 1.908114 mm along, near (0.1, 29.9, 1.908), so that piece ends there, short of the 10 mm asked";
    assert_eq!(warning(&built).as_deref(), Some(note));
    let (got, right) = (volume(&built), over_the_height(10.0, |d| step_section(2.0, d)));
    assert!((got - right).abs() < 1e-6, "{got}, not {right}");
    for extent in [json!({"distance": 1.9042, "taper": "-3 deg"}), json!({"distance": 10, "taper": "-0.5717 deg"})] {
        assert_eq!(warning(&tapered(step.clone(), extent.clone()).unwrap()), None, "{extent}");
    }
}

/// #36572: a two-sided extrude says on which side the narrow part closes.
///
/// Test change (r45): main refuses these and names the side in the refusal. Here they build (decision 152): the
/// note's place is above the sketch for the first side and below it for the second, and each volume is the
/// integral of the sections of both sides.
#[test]
fn a_refused_taper_on_two_sides_names_the_side() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let note =
        |z: &str| format!("The walls of one piece meet 1.908114 mm along, near (0.1, 29.9, {z}), so that piece ends there, short of the 10 mm asked");
    let (first, second) = (note("1.908"), note("-1.908"));
    let both = format!("{first}; {second}");
    let side = |to: f64| over_the_height(to, |d| step_section(2.0, d));
    for (extent, says, right) in [
        (json!({"distance": 10, "distance2": 10, "taper": "-3 deg"}), &both, 2.0 * side(10.0)),
        (json!({"distance": 1.9042, "distance2": 10, "taper": "-3 deg"}), &second, side(1.9042) + side(10.0)),
        (json!({"distance": 20, "direction": "symmetric", "taper": "-3 deg"}), &both, 2.0 * side(10.0)),
    ] {
        let built = tapered(step.clone(), extent.clone()).unwrap();
        assert_eq!(warning(&built).as_deref(), Some(says.as_str()), "{extent}");
        let got = volume(&built);
        assert!((got - right).abs() < 1e-6, "{extent}: {got}, not {right}");
    }
}

/// #36572: Through All's tool runs past the bodies by a margin nobody asked for. A strip that
/// closes at 1.9081 mm goes through a 1.9 mm plate, and is short only in a thicker one.
///
/// Test change (r45): decision 152's words. The strip's middle is (0.1, 10), and it closes at 1.908 mm.
#[test]
fn a_tapered_through_all_is_short_only_when_it_does_not_go_through() {
    let plate = json!([[-5, -5], [5, -5], [5, 25], [-5, 25]]);
    for (thick, note) in [(1.9, None), (5.0, Some("The walls meet inside the body, near (0.1, 10, 1.908), so it does not go all the way through"))] {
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
/// one that closes at 1.9081 mm.
///
/// Test change (r45): decision 152's words, which name the profile by the place where its walls meet, not by a
/// count. Main refuses the second sheet; here only its profile's 0.2 mm part ends early. Each sheet's area is
/// its outline's length at each height, over cos 3 deg.
#[test]
fn a_tapered_surface_extrude_reports_each_profile() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let wide = json!([[5, 0], [10, 0], [10, 20], [5, 20]]);
    let step = json!([[20, 0], [22, 0], [22, 20], [20.2, 20], [20.2, 40], [20, 40]]);
    let around = |x: f64, y: f64, d: f64| 2.0 * ((x - 2.0 * d).max(0.0) + y - 2.0 * d);
    let upright = 3f64.to_radians().det_cos();
    let closes = 0.1 / 3f64.to_radians().det_tan();
    let wide_walls = over_the_height(10.0, |d| around(5.0, 20.0, d)) / upright;
    let step_walls = |to: f64, long: f64| over_the_height(to, |d| around(2.0, long, d)) / upright;
    let step_walls = step_walls(closes, 40.0) + step_walls(10.0, 20.0) - step_walls(closes, 20.0);
    for (loops, note, right) in [
        (
            [strip, wide.clone()],
            "The walls meet 1.908114 mm along, near (0.1, 10, 1.908), so it ends there, short of the 10 mm asked",
            wide_walls + over_the_height(closes, |d| around(0.2, 20.0, d)) / upright,
        ),
        (
            [wide, step],
            "The walls of one piece meet 1.908114 mm along, near (20.1, 29.9, 1.908), so that piece ends there, short of the 10 mm asked",
            wide_walls + step_walls,
        ),
    ] {
        let mut s = sketched(&loops);
        run(&mut s, "surface.extrude", json!({"sketch": "S", "distance": 10, "taper": "-3 deg"}));
        assert_eq!(warning(&s).as_deref(), Some(note));
        let measured = s.execute("inspect.measure", &json!({})).unwrap();
        let got = measured["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN);
        assert!((got - right).abs() < 1e-6, "{got}, not {right}");
    }
}

/// #36572: a profile with a hole whose outline has a 0.2 mm part.
///
/// Test change (r45): main refuses it and says that the distance it names was tried on one outline only. Here the
/// narrow part ends at 1.9081 mm (decision 152) and the rest goes on: the volume is the integral of the sections,
/// the 2 mm hole growing by as much on each side as the outline moves in.
#[test]
fn a_refused_taper_of_a_profile_with_a_hole_names_the_outline() {
    let step = json!([[0, 0], [10, 0], [10, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let mut s = sketched(&[step, json!([[4, 5], [6, 5], [6, 7], [4, 7]])]);
    run(&mut s, "solid.extrude", json!({"sketch": "S", "profiles": [{"point": [1, 1]}], "distance": 10, "taper": "-3 deg"}));
    let note = "The walls of one piece meet 1.908114 mm along, near (0.1, 29.9, 1.908), so that piece ends there, short of the 10 mm asked";
    assert_eq!(warning(&s).as_deref(), Some(note));
    let (got, right) = (volume(&s), over_the_height(10.0, |d| step_section(10.0, d) - (2.0 + 2.0 * d) * (2.0 + 2.0 * d)));
    assert!((got - right).abs() < 1e-6, "{got}, not {right}");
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
    for (file, was, right) in
        [("taper-slots-crossing-0.71.0.sc", 267_639.0797328142, 246_989.621), ("taper-round-past-a-side-0.71.0.sc", 35_708.30100975355, 1_318.596)]
    {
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
    }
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
    for (file, was, right) in [("taper-keyhole-0.72.0.sc", 5_254.554523, 5_286.637_7), ("taper-keyhole-turned-0.71.0.sc", 3_148.431345, 3_400.493_6)]
    {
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
    }
}

use super::*;

/// The design of `boundary-crown-circle-thickened-0.70.0.sc`: four quarter arcs of radius 50 about
/// the origin, a Boundary Surface through them with crown 0.12, thickened by 2.
fn crowned_circle_thickened(s: &mut Session) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let ends = [[50, 0], [0, 50], [-50, 0], [0, -50], [50, 0]];
    for w in ends.windows(2) {
        run(s, "sketch.arc.center_point", json!({"center": [0, 0], "start": w[0], "end": w[1]}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "surface.boundary", json!({"sketch": "S", "curves": ["a1", "a2", "a3", "a4"], "crown": 0.12, "body_name": "B"}));
    run(s, "surface.thicken", json!({"bodies": ["B"], "thickness": 2}));
}

/// #37200: SolidCraft 0.70.0 saved `boundary-crown-circle-thickened-0.70.0.sc` from the design
/// above, when a crown was a bump cut off along the patch's grid, wrinkled round its foot. This
/// build makes it a smooth dome (the pending result version
/// `make-boundary-loop-crown-smooth.txt`), so the saved wall is not this build's result: opened,
/// it is shown as saved, the rebuild says it came out differently and keeps it, and Undo shows it
/// rebuilt, as the design built fresh here.
///
/// The new wall's volume has a formula to compare with. The dome is the surface of revolution
/// `h = H (1 - r^2/R^2)^2`, `H = 0.12 * 1.02 * 100 sqrt(2)`. A wall of thickness `t` on one side
/// of a surface has the volume `A t +- t^2 M + t^3 G / 3`: `A` the area, the integral of
/// `2 pi r sqrt(1 + p^2)` with `p = h'`; `M` its integrated mean curvature, which is
/// `pi` times the integral of `p - atan p`, as `r atan p` is zero at both ends; and `G` its
/// integrated Gaussian curvature, `2 pi (1 - cos)` of the slope at the rim, zero as the rim is
/// level. The wall is held to that to one part in 10^4.
#[test]
fn a_crowned_circle_saved_by_0_70_0_says_it_came_out_differently() {
    let mut fresh = Session::default();
    crowned_circle_thickened(&mut fresh);
    let now = volume(&mut fresh);
    let (radius, height) = (50.0, 0.12 * 1.02 * 100.0 * 2f64.sqrt());
    let (mut area, mut bend) = (0.0, 0.0);
    for i in 0..20_000 {
        let dr = radius / 20_000.0;
        let r = (f64::from(i) + 0.5) * dr;
        let p = -4.0 * height * r / (radius * radius) * (1.0 - r * r / (radius * radius));
        area += std::f64::consts::TAU * r * (1.0 + p * p).sqrt() * dr;
        bend += std::f64::consts::PI * (p - cad_geom::det::atan(p)) * dr;
    }
    let off = [2.0 * area + 4.0 * bend, 2.0 * area - 4.0 * bend].map(|want| (now - want).abs());
    assert!(off[0].min(off[1]) < 1e-4 * now, "the smooth dome's wall: {now} against {area} twice, {bend}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-crown-circle-thickened-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((now - saved).abs() > 100.0, "a smooth dome's wall differs from the wrinkled one's: {now} vs {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The area of the design's one body, `B`.
fn area(s: &mut Session) -> f64 {
    let measured = run(s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "B", "{measured}");
    bodies[0]["area_mm2"].as_f64().unwrap()
}

/// Opens the fixture `name` as a window does: shown as it was saved, not rebuilt yet.
fn opened(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #38810: `boundary-crown-narrow-loop-0.70.0.sc`, saved by SolidCraft 0.70.0, holds a Boundary
/// Surface with crown 0.02 through the lines (0, 0), (29.18519, 50.48365), (12.39874, 31.77571),
/// (0.30116, 20.51877): a narrow loop with an inward corner. Its edges and corners state a
/// tolerance of 0.678 mm, though they lie on the face within 0.00001 mm. Along the loop's 120 mm
/// that much allows more area than the face has, so 0.70.0's lumpy crown passed for this build's
/// smooth one, and the design changed shape with nothing said.
///
/// 0.70.0 measures its own surface as 303.204 mm² (#38810). It is kept, and said to be.
#[test]
fn a_crowned_narrow_loop_saved_by_0_70_0_is_kept_as_saved() {
    let saved = 303.204;
    let mut s = opened("boundary-crown-narrow-loop-0.70.0.sc");
    let shown = area(&mut s);
    assert!((shown - saved).abs() < 1e-3, "shown as 0.70.0 saved it: {shown}");
    let said = s.settle_recheck(true);
    assert!(said.len() == 1 && said[0].starts_with("B came out differently"), "{said:?}");
    let kept = area(&mut s);
    assert!((kept - saved).abs() < 1e-3, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s);
    assert!((rebuilt - saved).abs() > 10.0, "Undo shows the smooth dome: {rebuilt}");
}

/// The same narrow loop with no crown, saved by 0.70.0, has the same loose tolerance and is the
/// same flat patch in this build: it opens with nothing said and nothing added to its timeline.
#[test]
fn a_flat_narrow_loop_saved_by_0_70_0_opens_with_no_message() {
    let mut s = opened("boundary-narrow-loop-0.70.0.sc");
    let shown = area(&mut s);
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    let rebuilt = area(&mut s);
    assert!((rebuilt - shown).abs() < 1e-6 * shown, "{shown} saved, {rebuilt} rebuilt");
    assert_eq!(s.doc.features.len(), 2, "the sketch and the surface");
}

/// A dome (crown 0.01) stitched into the hole of a flat 55 x 70 plate, over a 30 x 40 rectangle or
/// (`-loose`) the narrow loop above with its tolerance of 0.678 mm. The saved model is this build's
/// shape with the plate's face first; rebuilt, the dome's comes first. The plate holds the dome's
/// edges, so it was taken for the flat side the dome had been, though the dome lies over its hole.
/// The shape is the same, so nothing is said and nothing is added to the timeline.
#[test]
fn a_dome_in_a_plate_with_its_faces_in_another_order_opens_with_no_message() {
    for name in ["boundary-crown-in-plate-faces-reordered.sc", "boundary-crown-in-plate-faces-reordered-loose.sc"] {
        let mut s = opened(name);
        let first = |s: &mut Session| run(s, "inspect.face_kernel_info", json!({"body": "B", "face": 0}))["kind"].as_str().unwrap().to_owned();
        assert_eq!(first(&mut s), "plane", "{name}: shown as saved");
        let shown = area(&mut s);
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{name}: {said:?}");
        assert_eq!(first(&mut s), "spline", "{name}: rebuilt, in another order");
        let rebuilt = area(&mut s);
        assert!((rebuilt - shown).abs() < 1e-6 * shown, "{name}: {shown} saved, {rebuilt} rebuilt");
        assert_eq!(s.doc.features.len(), 5, "{name}");
    }
}

/// #38273: `boundary-inward-corner-0.70.0.sc`, a Boundary Surface saved by 0.70.0 through a flat
/// loop of two lines, a cubic spline and an arc of radius 12.672595 with an inward corner between
/// the last two. 0.70.0's face lies folded over itself beside that corner, 487.007 mm² of it, and
/// its corners have a tolerance to match, which hid the difference from this build's flat face:
/// it opened with the new face without a word. It is kept as saved now, with a note, and Undo
/// shows the new one.
///
/// The flat face's area is the loop's, by Green's theorem: 390.612324 for the four corners, and
/// 11.822158 and 72.468077 between the spline, the arc and their chords.
#[test]
fn a_sheet_folded_at_an_inward_corner_by_0_70_0_opens_as_saved_and_says_so() {
    let sheet = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("B").unwrap().body).unwrap().area;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-inward-corner-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = sheet(&s);
    assert!((saved - 487.007).abs() < 1e-3, "0.70.0's own face: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((sheet(&s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!((sheet(&s) - 474.902559).abs() < 1e-4, "rebuilt: {}", sheet(&s));
}

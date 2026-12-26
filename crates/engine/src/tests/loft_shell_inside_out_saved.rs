//! A shell of a loft from a circle over a rectangle to a circle, open at the top, that 0.71.0
//! built as the solid less its skin and saved so (#38764), and shells of such lofts built now.
//!
//! The kernel finds which side of the hollow is outside with a ray from beside it. Here the ray
//! ran almost along the curved wall it met and was read as coming from inside, so the cut kept
//! what it should remove.

use super::*;

/// The design opens with the body as saved. The rebuild hollows it, which is said, and the saved
/// body is kept beside the timeline; Undo shows the hollow one.
#[test]
fn a_loft_s_shell_saved_inside_out_by_0_71_0_opens_as_saved_and_undo_shows_it_hollow() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-shell-inside-out-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, 1075.603959) < 1e-6, "{saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!(s.doc.find_feature("A Saved Model").is_some(), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, saved) < 1e-6, "{kept} against {saved}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let hollow = volume(&mut s);
    assert!(rel(hollow, 449.602542) < 1e-6, "{hollow}");
}

/// The volume of the loft from a circle of radius `first` over a rectangle of `width` by `depth`
/// to a circle of radius `last`, each `half` above the one before: solid without a `wall`, else
/// hollowed with one, open at the heights of `open`; then the area of its faces.
fn loft([first, width, depth, last, half]: [f64; 5], wall: Option<(f64, &[f64])>) -> (f64, f64) {
    let mut s = Session::default();
    let plane = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    run(&mut s, "sketch.create", json!({"plane": plane(0.0), "name": "S0"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": first}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": plane(half), "name": "S1"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-width / 2.0, -depth / 2.0], "p1": [width / 2.0, depth / 2.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": plane(2.0 * half), "name": "S2"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": last}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "operation": "new"}));
    if let Some((wall, open)) = wall {
        let faces: Vec<_> = open.iter().map(|z| json!([0, 0, z])).collect();
        run(&mut s, "solid.shell", json!({"thickness": wall, "faces": faces}));
    }
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"].as_array().map(Vec::len), Some(1), "{m}");
    let read = |what: &str| m["bodies"][0][what].as_f64().unwrap();
    (read("volume_mm3"), read("area_mm2"))
}

/// Opening the top takes the slice of the hollow's height one wall thick under it, whether the
/// bottom is open or not: `closed - top = bottom - both`. The other three shells came out hollow
/// before.
///
/// That holds for any one wall, so the closed one is held against the wall asked for too: a skin
/// `wall` thick under faces of the area `area` has `area * wall`, less what overlaps where the faces
/// meet and bend, which is 4 to 11 percent for these three.
#[track_caller]
fn hollowed_from_the_top(sizes: [f64; 5], wall: f64) {
    let top = 2.0 * sizes[4];
    let shell = |open: &[f64]| loft(sizes, Some((wall, open))).0;
    let (open_top, closed, bottom, both) = (shell(&[top]), shell(&[]), shell(&[0.0]), shell(&[0.0, top]));
    let want = closed - (bottom - both);
    assert!(rel(open_top, want) < 1e-6, "{sizes:?}: {open_top} against {want}");
    let (solid, area) = loft(sizes, None);
    let skin = closed / (area * wall);
    assert!((0.88..1.0).contains(&skin), "{sizes:?}: {skin} of a skin {wall} thick");
    assert!(both < open_top && open_top < closed && closed < solid / 2.0, "{sizes:?}: {both}, {open_top}, {closed} of {solid}");
}

#[test]
fn lofts_from_a_circle_over_a_rectangle_to_a_circle_are_hollowed_from_the_top() {
    hollowed_from_the_top([3.35, 18.48, 10.31, 3.03, 5.93], 0.72);
    hollowed_from_the_top([6.38, 36.07, 12.75, 5.94, 11.3], 0.47);
    hollowed_from_the_top([5.75, 24.75, 11.51, 6.79, 5.35], 0.46);
}

/// A thin shell of a loft from an octagon over a circle to a slot, open at both ends, was refused
/// when the rays that settle where the outside is were fired at the body itself: they add trim
/// curves to it, and the check then refused one of them. By `closed - top = bottom - both` its
/// volume follows from the three shells beside it, which were built all along.
#[test]
fn a_loft_from_an_octagon_to_a_slot_is_hollowed_open_at_both_ends() {
    let (over, top) = (18.157275125354307, 28.086804357907184);
    let shell = |open: &[f64]| {
        let mut s = Session::default();
        let plane = |z: f64| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        let (a, b, c, d) = (5.134642186018762, 3.661674747404155, 1.0415452643113696, 6.219935353089402);
        run(&mut s, "sketch.create", json!({"plane": plane(0.0), "name": "S0"}));
        let corners = json!([[a, b], [c, d], [-b, a], [-d, c], [-a, -b], [-c, -d], [b, -a], [d, -c]]);
        run(&mut s, "sketch.line", json!({"points": corners, "closed": true, "infer": false}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sketch.create", json!({"plane": plane(over), "name": "S1"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 6.247840468526851}));
        run(&mut s, "sketch.finish", json!({}));
        let (x, r) = (9.883659571641692, 7.004168407823235);
        run(&mut s, "sketch.create", json!({"plane": plane(top), "name": "S2"}));
        run(&mut s, "sketch.line", json!({"points": [[-x, -r], [x, -r]], "infer": false}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [x, -r], "end": [x, r], "through": [x + r, 0]}));
        run(&mut s, "sketch.line", json!({"points": [[x, r], [-x, r]], "infer": false}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [-x, r], "end": [-x, -r], "through": [-x - r, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "operation": "new"}));
        let faces: Vec<_> = open.iter().map(|z| json!([0, 0, z])).collect();
        run(&mut s, "solid.shell", json!({"thickness": 0.39, "faces": faces}));
        volume(&mut s)
    };
    let (closed, open_top, bottom, both) = (shell(&[]), shell(&[top]), shell(&[0.0]), shell(&[0.0, top]));
    let want = bottom - (closed - open_top);
    assert!(rel(both, want) < 1e-6, "{both} against {want}");
}

//! Lofted round tubes through sections that are not evenly spaced.
//!
//! A loft's surface used to pass through its sections at uniform parameters, so a section close to
//! its neighbour (a bore that runs 5 mm past the end of a tube whose other sections are 12 mm
//! apart, or 60 mm in a snail) made the surface overshoot between the others, by several times the
//! tube's radius. The overshoot also made booleans with the tube fail for some section counts and
//! not for their neighbours.

use cad_geom::det::DetMath;
use solidcraft_derive::json;
use std::f64::consts::PI;

use super::*;

/// `sections` circles of radius `radius` centred on an arc of radius `path` turning `angle`
/// (radians), in planes normal to the arc, lofted into the body `body`; `over` extends the
/// sections past both ends along the tangent.
fn tube(s: &mut Session, body: &str, radius: f64, path: f64, angle: f64, sections: usize, over: f64) {
    let mut stations: Vec<[f64; 4]> = (0..sections)
        .map(|i| {
            let t = angle * i as f64 / (sections - 1) as f64;
            [path * t.det_cos(), path * t.det_sin(), -t.det_sin(), t.det_cos()]
        })
        .collect();
    if over > 0.0 {
        let (a, b) = (stations[0], stations[sections - 1]);
        stations.insert(0, [a[0] - over * a[2], a[1] - over * a[3], a[2], a[3]]);
        stations.push([b[0] + over * b[2], b[1] + over * b[3], b[2], b[3]]);
    }
    let mut list = Vec::new();
    for (i, [x, y, tx, ty]) in stations.iter().enumerate() {
        let name = format!("{body}{i}");
        run(s, "sketch.create", json!({"plane": {"origin": [x, y, 0], "x_dir": [0, 0, 1], "y_dir": [ty, -tx, 0]}, "name": name}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(s, "sketch.finish", json!({}));
        list.push(json!({"sketch": name}));
    }
    run(s, "solid.loft", json!({"sections": list, "operation": "new", "name": format!("Loft{body}"), "body_name": body}));
}

fn bounds(s: &mut Session, body: &str) -> ([f64; 3], [f64; 3]) {
    let m = run(s, "inspect.measure", json!({}));
    let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == body).unwrap();
    let get = |k: &str| -> [f64; 3] {
        let v = b["bbox"][k].as_array().unwrap();
        [v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap()]
    };
    (get("min"), get("max"))
}

#[test]
fn a_bore_with_a_short_overrun_stays_inside_its_tube() {
    // 14 sections 12 mm apart, and one more 5 mm beyond each end: the bore is a tube of radius 18
    // around the arc (z within 18 of the arc's plane), and used to reach z = 88.
    let mut s = Session::default();
    tube(&mut s, "Bore", 18.0, 100.0, PI / 2.0, 14, 5.0);
    let (lo, hi) = bounds(&mut s, "Bore");
    assert!(hi[2] < 18.0 + 0.1 && lo[2] > -18.0 - 0.1, "z from {} to {}", lo[2], hi[2]);
    let want = PI * 18.0 * 18.0 * (100.0 * PI / 2.0 + 10.0);
    let got = volume(&mut s);
    assert!(rel(got, want) < 2e-3, "{got} vs {want}");
}

#[test]
fn a_hollow_elbow_is_cut_for_any_number_of_sections() {
    let (path, outer, inner) = (100.0, 30.0, 18.0);
    // Each of these gave "no result" (the first six) or failed in another way.
    for (degrees, sections) in [(60.0, 5), (60.0, 7), (90.0, 10), (90.0, 14), (120.0, 7), (120.0, 13)] {
        let angle = degrees * PI / 180.0;
        let mut s = Session::default();
        tube(&mut s, "Outer", outer, path, angle, sections, 0.0);
        tube(&mut s, "Inner", inner, path, angle, sections, 5.0);
        run(&mut s, "solid.combine", json!({"target": "Outer", "tools": ["Inner"], "operation": "cut", "name": "Hollow"}));
        assert_eq!(s.model.state().bodies.len(), 1, "{degrees} degrees, {sections} sections");
        let want = PI * (outer * outer - inner * inner) * path * angle;
        let got = volume(&mut s);
        assert!(rel(got, want) < 3e-3, "{degrees} degrees, {sections} sections: {got} vs {want}");
    }
}

/// #15263: both ends of this arch are separate regions of one XY sketch. Measuring the
/// loft used to fail with "no mass", even though all six faces had been built.
#[test]
fn a_loft_returning_to_its_start_plane_has_mass_properties() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Ends"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [15, 0, 5], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Middle"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.loft",
        json!({"sections": [
            {"sketch": "Ends", "profiles": [{"point": [5, 5]}]},
            {"sketch": "Middle"},
            {"sketch": "Ends", "profiles": [{"point": [25, 5]}]}
        ], "operation": "new", "body_name": "Arch"}),
    );

    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(!body.is_surface());
    assert_eq!(body.shell_count(), 1);
    assert_eq!(body.face_count(), 6);

    let faces = run(&mut s, "model.faces", json!({"body": "Arch"}));
    let cap_normals: Vec<_> = faces["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["plane_normal"].as_array())
        .filter(|n| n[2].as_f64().unwrap().abs() > 0.999999)
        .collect();
    assert_eq!(cap_normals.len(), 2, "{faces}");
    assert!(cap_normals.iter().all(|n| n[2].as_f64().unwrap() < -0.999999), "{faces}");

    let measured = run(&mut s, "inspect.measure", json!({"bodies": ["Arch"]}));
    assert_eq!(measured["body_count"], 1, "{measured}");
    let arch = &measured["bodies"][0];
    eprintln!("returning loft mass properties: {arch}");
    assert_eq!(arch["closed"], true, "{measured}");
    for property in ["volume_mm3", "area_mm2", "mass_g"] {
        let value = arch[property].as_f64().unwrap_or_else(|| panic!("missing {property}: {measured}"));
        assert!(value.is_finite() && value > 0.0, "{property}: {measured}");
    }
    // Exact area between the untwisted quadratic arch boundaries, times width 10.
    let volume = arch["volume_mm3"].as_f64().unwrap();
    assert!((volume - 8000.0 / 3.0).abs() < 1e-5, "{measured}");
    assert!(
        arch["center_of_mass"].as_array().is_some_and(|p| p.len() == 3 && p.iter().all(|v| v.as_f64().is_some_and(f64::is_finite))),
        "{measured}"
    );
}

/// The sections of #36268, each a fitted spline through these points closed by a straight line.
const IRREGULAR: [&[[f64; 2]]; 4] = [
    &[[0.0, 0.0], [51.0, -75.0], [82.0, -89.0], [109.0, -69.0], [164.0, -108.0], [187.0, -97.0], [276.0, -42.0], [300.0, 0.0]],
    &[[30.0, 0.0], [83.0, -65.0], [114.0, -71.0], [137.0, -71.0], [161.0, -87.0], [186.0, -84.0], [242.0, -44.0], [270.0, 0.0]],
    &[[60.0, 0.0], [84.0, -45.0], [111.0, -66.0], [132.0, -64.0], [193.0, -68.0], [210.0, -53.0], [240.0, 0.0]],
    &[[90.0, 0.0], [124.0, -64.0], [139.0, -66.0], [161.0, -67.0], [166.0, -42.0], [191.0, -35.0], [210.0, 0.0]],
];

/// The volume of the loft through all four [`IRREGULAR`] sections at z = 0, 2, 4, 6, worked out
/// apart from the kernel: each section is the natural cubic spline through its points at their
/// chord lengths, closed by its line; the four are written on the union of their knots, and the
/// wall is the cubic in u through them at u = 0, 0.38285523, 0.67991324, 1 (the chord lengths
/// between their control points, averaged). The volume is the integral over u of the section's
/// area times dz/du, by an 8-point Gauss rule on each span. The same sum gives what 0.69.1 builds
/// through the first three sections, 58780.757083810226, and through all four 4 mm apart,
/// 147697.32097434576, to ten figures.
const IRREGULAR_VOLUME: f64 = 73836.7810526168;

/// The loft through these of the [`IRREGULAR`] sections, each at its own height, 2 mm apart.
fn irregular_loft(s: &mut Session, sections: &[usize]) {
    let mut list = Vec::new();
    for (i, &section) in sections.iter().enumerate() {
        let points = IRREGULAR[section];
        let name = format!("S{i}");
        run(s, "sketch.create", json!({"plane": "XY", "offset": 2 * section, "name": name}));
        run(s, "sketch.spline.fit_point", json!({"points": points}));
        run(s, "sketch.line", json!({"points": [points[points.len() - 1], points[0]]}));
        run(s, "sketch.finish", json!({}));
        list.push(json!({"sketch": name}));
    }
    run(s, "solid.loft", json!({"sections": list}));
}

/// #36268: 2 mm apart, the four sections were refused with a gap of 0.296 between an edge and
/// the wall it bounds: the drop onto the shallow wall stopped at a neighbouring stretch. Every
/// three of them built, and build the same (the volumes are 0.69.1's).
#[test]
fn a_loft_through_four_irregular_sections_close_together_builds() {
    let mut s = Session::default();
    irregular_loft(&mut s, &[0, 1, 2, 3]);
    let got = volume(&mut s);
    assert!(rel(got, IRREGULAR_VOLUME) < 1e-9, "{got} vs {IRREGULAR_VOLUME}");
    {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let bad = state.bodies[0].body.validity();
        assert!(bad.is_empty(), "{bad:?}");
    }
    // the first and last sections close the body at their planes
    let (lo, hi) = bounds(&mut s, "Body1");
    assert!(lo[2].abs() < 1e-9 && (hi[2] - 6.0).abs() < 1e-9, "z from {} to {}", lo[2], hi[2]);
    for (sections, want) in
        [([1, 2, 3], 38923.99790265087), ([0, 2, 3], 74581.26397077666), ([0, 1, 3], 73705.68566525952), ([0, 1, 2], 58780.757083810226)]
    {
        let mut s = Session::default();
        irregular_loft(&mut s, &sections);
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-10, "{sections:?}: {got} vs {want}");
    }
}

/// `loft-four-irregular-sections-refused-0.69.1.sc`, saved by 0.69.1: a block of 100 x 40 x 5
/// under z = 0, inside the first section of [`IRREGULAR`], and the loft through the four sections
/// joined to it, built 4 mm apart and the spacing then set to 2 mm. 0.69.1 refused that loft, so
/// the block was saved alone. This build makes it (`make-loft-edge-on-a-shallow-wall.txt`).
/// Opened, the block is shown as saved until the rebuild, which shows it with the loft on it and
/// says so (#37848): they share only the block's top. Undo shows the block as it was saved.
#[test]
fn a_loft_refused_by_0_69_1_builds_when_opened() {
    let block = 100.0 * 40.0 * 5.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-four-irregular-sections-refused-0.69.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - block).abs() < 1e-7, "as 0.69.1 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Loft1 failed when this design was saved") && said.contains("Base is shown as rebuilt"), "{said}");
    let want = block + IRREGULAR_VOLUME;
    assert!(rel(volume(&mut opened), want) < 1e-9, "with the loft: {} against {want}", volume(&mut opened));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - block).abs() < 1e-7, "as it was saved: {}", volume(&mut opened));
}

/// Six elliptic spline sections on parallel planes, the first a small loop only 0.5 mm before the
/// next (#15863). With that loop centred on the others the loft builds. Moved 3 mm or more off
/// their centre line, it used to build a closed body of the wrong shape: its surface swung out
/// far past every section (to z = -3.2 and y = 21.7 for 4 mm) and its volume fell by a fifth,
/// to the same 13122.84 mm³ for every such offset. Later its skin dipped 12 µm behind the first
/// section's plane and the check refused it (an edge 7.6 µm off its faces). Moved off centre,
/// the loft now builds within its sections, ending exactly on the first and last sections'
/// planes, near the centred loft's volume.
#[test]
fn a_small_end_section_moved_off_centre_never_builds_a_body_past_its_sections() {
    // (x of the plane, half-width along y, half-height along z, centre z)
    let loft = |first_centre: f64| {
        let sections = [
            (-30.0, 2.5, 1.25, first_centre),
            (-29.5, 7.0, 3.5, 20.0),
            (-27.8, 12.0, 6.0, 20.0),
            (-24.5, 16.0, 8.0, 20.0),
            (-15.0, 19.0, 10.0, 20.0),
            (0.0, 20.0, 12.0, 20.0),
        ];
        let mut s = Session::default();
        let mut list = Vec::new();
        for (i, (x, a, b, c)) in sections.into_iter().enumerate() {
            let name = format!("Sec{i}");
            run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": x, "name": name}));
            let points: Vec<[f64; 2]> = (0..12)
                .map(|k| {
                    let t = PI * k as f64 / 6.0;
                    [a * t.det_sin(), c - b * t.det_cos()]
                })
                .collect();
            run(&mut s, "sketch.spline.fit_point", json!({"points": points, "periodic": true}));
            run(&mut s, "sketch.finish", json!({}));
            list.push(json!({"sketch": name}));
        }
        let built = s.execute("solid.loft", &json!({"sections": list, "operation": "new", "name": "Loft", "body_name": "Body"}));
        (s, built)
    };
    let (mut centred, built) = loft(20.0);
    built.unwrap_or_else(|e| panic!("centred: {e}"));
    let want = volume(&mut centred);
    for first_centre in [17.0, 16.0, 15.0] {
        let (mut moved, built) = loft(first_centre);
        built.unwrap_or_else(|e| panic!("centre {first_centre}: {e:?}"));
        let (lo, hi) = bounds(&mut moved, "Body");
        assert!(
            lo[1] > -20.0 - 0.05 && hi[1] < 20.0 + 0.05 && lo[2] > 8.0 - 0.05 && hi[2] < 32.0 + 0.05,
            "centre {first_centre}: from {lo:?} to {hi:?}"
        );
        // the skin ends on the first and last sections' planes
        assert!((lo[0] + 30.0).abs() < 1e-9 && hi[0].abs() < 1e-9, "centre {first_centre}: x from {} to {}", lo[0], hi[0]);
        let got = volume(&mut moved);
        assert!(rel(got, want) < 1e-2, "centre {first_centre}: {got} vs {want}");
    }
}

/// `loft-circles-leave-angle-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a 40 x 40 x 5 block
/// from z = 10, and a loft from a circle of radius 5 (z = 0) to one of radius R (z = 10) joined
/// to it, leaving the first at 60 degrees. R was changed from 6 to 10 mm, where 0.69.0 refused
/// the loft: between the quarters' ends its turn was 1.41 times too large, and turned the wall
/// into the circle's plane.
///
/// Turned alike all round, the wall is the surface of revolution of the cubic Hermite from
/// (r, z) = (5, 0) with the derivative (5 cos 60 + 10 sin 60, 10 cos 60 - 5 sin 60) to (10, 10)
/// with (5, 10). Its volume is `pi ∫ r² z' dt`, of degree 8 in `t`: 2249.316941337 by Simpson's
/// rule on 4000 steps, beside the block's 8000.
#[test]
fn a_loft_angle_0_69_0_refused_between_circles_builds_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-circles-leave-angle-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 8000.0).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Block");
    assert!((volume(&mut s) - 8000.0).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - (8000.0 + 2249.316941337)).abs() < 1e-3, "rebuilt: {}", volume(&mut s));
}

/// #38677: `loft-through-its-axis-0.72.0.sc`, saved by SolidCraft 0.72.0: circles of radius 8, 3 and 4
/// about the z axis at 0, 10 and 12, lofted with a g3 end. The wall that meets that end runs its radius
/// through 0 between the last two circles, so it passes through its own axis; 0.72.0 built it without a
/// word, with 9861.150196 mm3 (its own number: no solid has this shape).
///
/// A new loft of these circles is refused. A saved one keeps its old end speeds, so the design opens
/// as saved, nothing is said, and it rebuilds to the same body.
#[test]
fn a_loft_through_its_own_axis_saved_by_0_72_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-through-its-axis-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 9861.150196360668;
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = volume(&mut s);
    assert!(rel(shown, saved) < 1e-9, "shown as saved: {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.kept_as_saved().is_empty(), "no saved body is kept in its place");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(again.model.results.iter().all(|r| r.error.is_none()), "{:?}", again.model.results);
    let rebuilt = volume(&mut again);
    assert!(rel(rebuilt, saved) < 1e-9, "rebuilt: {rebuilt}");
}

/// Both fixtures were written by the release CLI of the version in their name: the two
/// cubic-Bezier sides in `a_single_rail_airfoil_loft_keeps_the_equal_sections_span`, 100 mm apart,
/// followed by a section scaled by 0.8 and shifted over the last 20 mm: by 20 mm in 0.71.0's, and
/// by 8 in 0.69.0's, where it stands over the others' middle. Shifted by 20 the old stations tip
/// out of their planes and run backwards, and such a loft is made anew whichever way it is spaced.
fn airfoil_loft_saved_by(version: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/loft-rails-airfoil-{version}.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// 0.69.0 spaced its lofts another way, and a loft it saved keeps the shape it was made with,
/// its stations between the sections included: it rebuilds to the saved volume and follows edits.
/// A new loft of the same sketches does not pinch between its equal sections
/// (`a_single_rail_airfoil_loft_keeps_the_equal_sections_span`).
#[test]
fn a_railed_loft_saved_by_0_69_0_rebuilds_as_it_was() {
    let mut opened = airfoil_loft_saved_by("0.69.0");
    let saved = volume(&mut opened);
    assert!(saved < 100.0 * 162.0, "the old spacing pinches the equal sections' span: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(opened.kept_as_saved().is_empty(), "no saved body is kept in its place");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&opened.doc.to_json()).unwrap());
    let rebuilt = volume(&mut again);
    assert!(rel(rebuilt, saved) < 1e-9, "rebuilt: {rebuilt}, saved {saved}");
}

/// 0.71.0 made the loft with today's spacing and pinched the span between the equal sections.
/// Green's theorem gives the airfoil area as 162 mm². The equal span alone
/// therefore contributes 16200 mm³. The full volume is at most the root area
/// times the rail's chord-length bound used in the command regression.
#[test]
fn a_railed_loft_saved_by_0_71_0_says_it_came_out_differently() {
    let mut opened = airfoil_loft_saved_by("0.71.0");
    let saved = volume(&mut opened);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    let minimum = 100.0 * 162.0;
    let maximum = 162.0 * (100.0 + 800.0_f64.sqrt());
    assert!(rebuilt >= minimum && rebuilt <= maximum, "rebuilt volume {rebuilt} outside [{minimum}, {maximum}]");
}

/// `loft-quarter-turn-half-disc-0.75.0.sc` was saved by SolidCraft 0.75.0 (`solidcraft-cli run
/// --save`): a half disc of radius 4 on a block 6 by 8, its flat side 40 from the z axis, lofted
/// to itself a quarter turn round the axis. The release joined the arc to the block's back. It
/// opens as saved, says that the loft came out differently, and Undo shows the sides joined to
/// their own.
///
/// A point at the distance `r` from the axis sweeps a triangle of area `r²/2`, so the volume is
/// the section's first moment about the axis: `48 (40 − 3)` for the block and
/// `8π (40 + 16/(3π))` for the half disc.
#[test]
fn a_quarter_turn_loft_saved_by_0_75_0_is_said_and_made_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-quarter-turn-half-disc-0.75.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 931.8711).abs() < 1e-3, "as 0.75.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Elbow came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as 0.75.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let expected = 48.0 * 37.0 + 8.0 * PI * 40.0 + 128.0 / 3.0;
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - expected).abs() < 1e-4, "{rebuilt} against {expected}");
}

/// `loft-rails-pass-each-other-0.75.0.sc` was saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`):
/// two squares of 20, 40 apart, one guide rail up a corner and the other from the next corner to
/// beyond the first. Two thirds of the way up both guide the same point of the section, whose scale
/// has no value there; the release stepped past that height and made a solid of 306,521.936 mm³, where
/// the plain loft has 16,000. It opens as saved, the loft says why it is refused, and the
/// solid stays until Undo shows the rebuild.
#[test]
fn a_loft_whose_rails_pass_each_other_saved_by_0_75_0_reopens_to_its_refusal() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rails-pass-each-other-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let error = |s: &Session| {
        let id = s.doc.find_feature("Loft1").unwrap().id;
        s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
    };
    let refused = |e: Option<String>| e.is_some_and(|e| e.contains("guide rails pass each other round the sections between sections 1 and 2"));
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(error(&s), None, "0.75.0 built it");
    let saved = volume(&mut s);
    assert!((saved - 306_521.936).abs() < 1e-2, "shown as 0.75.0 saved it: {saved}");
    s.settle_recheck(true);
    assert!(refused(error(&s)), "{:?}", error(&s));
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(refused(error(&s)), "{:?}", error(&s));
}

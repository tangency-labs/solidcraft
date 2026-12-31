//! Lofted round tubes through sections that are not evenly spaced, and the round walls of a loft
//! between two sections.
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

/// The faces of the design's one body: cylinders, cones, planes and others.
fn face_kinds(s: &mut Session) -> [u64; 4] {
    let m = run(s, "inspect.measure", json!({}));
    ["cylinder", "cone", "plane", "other"].map(|kind| m["bodies"][0]["face_types"][kind].as_u64().unwrap_or(0))
}

/// #14421: a loft from a circle of radius 10 at z = 0 to one 10 above it has a true round wall
/// where it is one. To radius 5: one cone and two planes, 10 π / 3 (100 + 50 + 25). To radius 10:
/// one cylinder and two planes, 1000 π. To radius 5 centred 2 along x the wall is no cone and
/// stays free-form; every section is still a circle, of radius 10 - 5 t, so the volume is the
/// cone's.
#[test]
fn a_loft_between_two_circles_has_a_cone_or_cylinder_wall_where_it_is_one() {
    let frustum = 10.0 * PI / 3.0 * 175.0;
    for (x, r, kinds, want) in [(0, 5, [0, 1, 2, 0], frustum), (0, 10, [1, 0, 2, 0], 1000.0 * PI), (2, 5, [0, 0, 2, 1], frustum)] {
        let mut s = Session::default();
        for (name, z, x, r) in [("Low", 0, 0, 10), ("High", 10, x, r)] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [x, 0], "radius": r}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "new"}));
        assert_eq!(face_kinds(&mut s), kinds, "radius {r}, {x} off the axis");
        let got = volume(&mut s);
        assert!(rel(got, want) < 1e-6, "radius {r}, {x} off the axis: {got} vs {want}");
    }
}

/// A loft between circles about z: radius `r0` at z = 0, `r1` at `h`.
fn round_loft(r0: f64, r1: f64, h: f64) -> Session {
    let mut s = Session::default();
    for (name, z, r) in [("Low", 0.0, r0), ("High", h, r1)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "new", "body_name": "L"}));
    s
}

/// #38008: a badge across the line a lofted cylinder's circles start at (+X) is raised as on an
/// extruded one, to the same volume: a circle of radius 5.68 wrapped on a wall of radius 28.4 and
/// raised by 1.145. The wrap keeps the badge's area on the wall, so it has
/// π 5.68² (29.545² - 28.4²) / (2 · 28.4) = 118.4 mm³. Across that line, on either wall, the badge
/// comes out 1.8 mm³ short of that.
#[test]
fn an_emboss_crosses_the_start_line_of_a_lofted_cylinder() {
    let (r, h, badge, depth) = (28.4, 39.6, 5.68, 1.145);
    let mut extruded = Session::default();
    run(&mut extruded, "sketch.create", json!({"plane": "XY", "name": "Low"}));
    run(&mut extruded, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
    run(&mut extruded, "sketch.finish", json!({}));
    run(&mut extruded, "solid.extrude", json!({"sketch": "Low", "distance": h, "operation": "new"}));
    let [got, want] = [round_loft(r, r, h), extruded].map(|mut s| {
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [r, 0, h / 2.0]}, "name": "Tp"}));
        run(&mut s, "sketch.create", json!({"plane": "Tp", "name": "Q"}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": badge}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.emboss", json!({"sketch": "Q", "face": [r, 0, h / 2.0], "depth": depth}));
        volume(&mut s)
    });
    assert!(rel(got, want) < 1e-9, "{got} vs {want}");
    let raised = PI * badge * badge * ((r + depth) * (r + depth) - r * r) / (2.0 * r);
    assert!((got - PI * r * r * h - raised).abs() < 2.0, "{got}: the badge is raised by {raised}");
}

/// #38008: Edit Face with Convert to freeform takes a lofted cylinder and cone. The control point
/// between the start of the upper circle and its quarter, at 45 degrees, moves m = 0.2 √2 towards
/// the axis. It bends that quarter at the height t of the way up by t φ(u) m, with
/// φ = 2 w u (1 - u) / ((1 - u)² + 2 w u (1 - u) + u²) and w = cos 45°, so the section there loses
/// t m r(t) I, where I = ∫ φ cos(θ - 45°) dθ = 0.403613953 over the quarter. Added up over the
/// height, with r from r0 to r1, that is h m I (r0 / 2 + (r1 - r0) / 3).
#[test]
fn a_lofted_round_wall_is_edited_as_a_freeform_face() {
    for (r0, r1, h) in [(28.4, 28.4, 39.6), (17.53, 25.69, 34.07), (12.3, 7.9, 21.7)] {
        let mut s = round_loft(r0, r1, h);
        let whole = volume(&mut s);
        let half = 0.5 * (r0 + r1);
        let at = json!([-half, 0, h / 2.0]);
        let net = run(&mut s, "model.control_net", json!({"body": "L", "face": at, "edit": true}));
        let rows: Vec<Vec<[f64; 3]>> = serde_json::from_value(net["control_points"].clone()).unwrap_or_else(|e| panic!("{e}: {net}"));
        let corner = [r1, r1, h];
        let near = |p: &[f64; 3]| p.iter().zip(corner).all(|(a, b)| (a - b).abs() < 1e-6);
        let (i, j) = rows
            .iter()
            .enumerate()
            .find_map(|(i, row)| row.iter().position(near).map(|j| (i, j)))
            .unwrap_or_else(|| panic!("no control point at {corner:?}: {net}"));
        run(&mut s, "surface.edit_face", json!({"body": "L", "face": at, "freeform": true, "moves": [{"at": [i, j], "by": [-0.2, -0.2, 0]}]}));
        let lost = h * 0.2 * 2.0_f64.sqrt() * 0.403_613_953 * (r0 / 2.0 + (r1 - r0) / 3.0);
        let got = whole - volume(&mut s);
        assert!((got - lost).abs() < 1e-3, "radius {r0} to {r1}: {got} taken off, not {lost}");
    }
}

/// #14421: `loft-bent-strip-0.69.0.sc`, saved by the 0.69.0 release, lofts a strip 2 thick, bent
/// about (6, 6) (radii 6 and 4) with legs to x = 20 and y = 20, to the same strip 30 above with
/// its leg to x = 30. The two bends are the same arcs moved straight up, but 0.69.0 made them
/// spline walls that sagged inside their own edges: 2450.960 mm³. By hand the section is
/// 14 · 2 + 14 · 2 + π (36 - 16) / 4 = 56 + 5 π below and 20 more above, growing evenly, so
/// V = 30 (56 + 5 π) + 300 = 2451.239. Opened, the design is shown as saved, the rebuild says
/// the strip came out differently and keeps it, and Undo shows it with its two cylinders.
#[test]
fn a_bent_strip_loft_saved_by_0_69_0_is_rebuilt_with_cylinders() {
    let (saved, want) = (2450.960081916697, 30.0 * (56.0 + 5.0 * PI) + 300.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-bent-strip-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(face_kinds(&mut opened), [0, 0, 8, 2], "shown as 0.69.0 saved it at first");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Strip came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(face_kinds(&mut opened), [2, 0, 8, 0], "rebuilt with its bends round");
    assert!((volume(&mut opened) - want).abs() < 1e-4, "rebuilt: {} vs {want}", volume(&mut opened));
}

/// The volume left by hollowing, with a wall of 0.1 on every side, a quarter of a cone about z from
/// radius `r` at z = 0 to `r + slope h` at `h`. The whole is `π h / 12 (r² + r t + t²)`, `t` the
/// upper radius. The hollow runs from z = 0.1 to `h - 0.1`; at z it is the quarter disc of radius
/// `ρ = r + slope z - 0.1 √(1 + slope²)` (the wall is 0.1 thick square to the cone's side) less a
/// strip of 0.1 along each straight side: `ρ² (π / 4 - asin(0.1 / ρ)) - 0.1 √(ρ² - 0.01) + 0.01`.
/// Simpson's rule over 400 steps adds that up.
fn hollowed_quarter_cone(r: f64, slope: f64, h: f64) -> f64 {
    let (w, t) = (0.1, r + slope * h);
    let area = |z: f64| {
        let p = r + slope * z - w * (1.0 + slope * slope).sqrt();
        p * p * (PI / 4.0 - (w / p).det_asin()) - w * (p * p - w * w).sqrt() + w * w
    };
    let step = (h - 2.0 * w) / 400.0;
    let hollow: f64 = (0..=400)
        .map(|i| {
            let share = if i == 0 || i == 400 {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            share * area(w + f64::from(i) * step)
        })
        .sum();
    PI * h / 12.0 * (r * r + r * t + t * t) - hollow * step / 3.0
}

/// #38008: a quarter disc lofted to a wider one, or the same part revolved, is hollowed with a wall
/// of 0.1 however low it is. From radius 20 to 21, 1 high (72.924612 mm³ left), and from 50 to 50.6,
/// 2 high (430.323565 mm³), the cone's axis was read back tilted by the rounding of its circles'
/// centres, and hollowing it could be refused. From 20 to 28, 8 high (171.532969 mm³), it never was.
#[test]
fn a_low_quarter_cone_is_hollowed_lofted_or_revolved() {
    for (r, slope, h) in [(20.0, 1.0, 1.0), (50.0, 0.3, 2.0), (20.0, 1.0, 8.0)] {
        let top = r + slope * h;
        let want = hollowed_quarter_cone(r, slope, h);
        for lofted in [true, false] {
            let at = format!("radius {r} to {top}, {h} high, lofted {lofted}");
            let mut s = Session::default();
            if lofted {
                for (name, z, r) in [("Low", 0.0, r), ("High", h, top)] {
                    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
                    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [r, 0], "end": [0, r]}));
                    run(&mut s, "sketch.line", json!({"points": [[0, r], [0, 0], [r, 0]]}));
                    run(&mut s, "sketch.finish", json!({}));
                }
                run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "operation": "new", "body_name": "W"}));
            } else {
                // the sketch's y runs along -Z
                run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Half"}));
                run(&mut s, "sketch.line", json!({"points": [[0, 0], [r, 0], [top, -h], [0, -h]], "closed": true}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.revolve", json!({"sketch": "Half", "axis": "Z", "angle": "90 deg", "operation": "new", "body_name": "W"}));
            }
            assert_eq!(face_kinds(&mut s), [0, 1, 4, 0], "{at}");
            run(&mut s, "solid.shell", json!({"body": "W", "faces": [], "thickness": 0.1, "direction": "inside"}));
            assert_eq!(face_kinds(&mut s), [0, 2, 8, 0], "{at}: hollowed");
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-9, "{at}: {got} vs {want}");
        }
    }
}

/// #38008: `revolve-low-cone-hollow-refused-0.69.0.sc`, saved by the 0.69.0 release, is a quarter
/// turn (Turn) of a profile from radius 50 at z = 0 to 50.6 at z = 2, hollowed with a wall of 0.1
/// (Hollow). 0.69.0 refused the hollowing and saved the part solid,
/// `π 2 / 12 (50² + 50 50.6 + 50.6²) = 3974.303202` mm³. Opened, the design is shown as saved, the
/// rebuild shows the part hollow and says so, and Undo shows it as it was saved.
#[test]
fn a_low_cone_whose_hollowing_0_69_0_refused_is_hollowed_when_opened() {
    let saved = PI / 6.0 * (2500.0 + 2530.0 + 2560.36);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/revolve-low-cone-hollow-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let refused = |s: &Session| s.model.results.iter().any(|r| r.name == "Hollow" && r.error.is_some());
    assert!(refused(&opened), "0.69.0 refused it");
    assert!(rel(volume(&mut opened), saved) < 1e-9, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Hollow failed when this design was saved") && said.contains("W is shown as rebuilt"), "{said}");
    assert!(!refused(&opened), "it is hollowed now");
    let want = hollowed_quarter_cone(50.0, 0.3, 2.0);
    assert!(rel(volume(&mut opened), want) < 1e-9, "rebuilt: {} vs {want}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert!(rel(volume(&mut opened), saved) < 1e-9, "as it was saved: {}", volume(&mut opened));
}

/// #38008: `loft-round-wall-cyl-0.70.0.sc` and `loft-round-wall-cone-free-0.70.0.sc`, saved by the
/// 0.70.0 release, are lofts between two circles about z, the upper one `H` up: radius 20 and 20 with
/// H = 30, and 17.53 and 25.69 with H = 34.07. Edit Face moved the control point at the upper
/// circle's corner at 45 degrees by (-0.2, -0.1, 0), on the cone with Convert to freeform. The wall
/// was a spline of 2 x 9 points then and is a cylinder or cone of 9 x 2 now. The edit stays on it: the
/// designs open as saved, and with H 5 more they have the volume 0.70.0 gave them, whose wall was
/// the same surface; so they have with H as it was.
#[test]
fn an_edit_of_a_lofted_round_wall_saved_by_0_70_0_follows_the_loft() {
    for (file, h, saved, taller) in [("cyl", 30.0, 37673.42600837174, 43952.33034310037), ("cone-free", 34.07, 50544.469477657796, 57962.20788060142)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/loft-round-wall-{file}-0.70.0.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(rel(volume(&mut s), saved) < 1e-9, "{file}, as saved: {} against {saved}", volume(&mut s));
        s.settle_recheck(true);
        for (h, want) in [(h + 5.0, taller), (h, saved)] {
            run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
            let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
            assert!(refused.is_empty(), "{file}, H {h}: {refused:?}");
            assert!(rel(volume(&mut s), want) < 1e-7, "{file}, H {h}: {} against {want}", volume(&mut s));
        }
    }
}

/// #38008: the two designs of [`an_edit_of_a_lofted_round_wall_saved_by_0_70_0_follows_the_loft`]
/// with the same move given by a parameter, `Dent`, along X. A move by numbers and one by
/// expressions stand at the same point of the 2 x 9 net the wall had, so the wall follows `Dent` and
/// `H` to the volumes 0.70.0 gave the move by numbers, at -0.2 and -0.5.
#[test]
fn a_move_from_an_expression_on_a_lofted_round_wall_follows_its_parameter() {
    for (file, h, shallow, deep) in [
        ("cyl", 30.0, [37673.42600837174, 43952.33034310037], [37647.74017366597, 43922.363535943645]),
        ("cone-free", 34.07, [50544.469477657796, 57962.20788060142], [50510.96710525423, 57923.78881133793]),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/loft-round-wall-{file}-0.70.0.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        run(&mut s, "parameters.add", json!({"name": "Dent", "expression": "-0.2 mm"}));
        let mut turned = 0;
        for f in &mut s.doc_mut().features {
            let solidcraft_doc::FeatureKind::EditFace { field, driven, .. } = &mut f.kind else { continue };
            let row = field.count.v;
            assert_eq!([field.count.u, row], [2, 9], "{file}");
            let i = field.vectors.iter().position(|v| *v != [0.0; 3]).unwrap();
            assert_eq!(std::mem::take(&mut field.vectors[i]), [-0.2, -0.1, 0.0], "{file}");
            let i = u32::try_from(i).unwrap();
            driven.push(solidcraft_doc::DrivenMove {
                by: ["Dent".into(), "-0.1 mm".into(), "0 mm".into()],
                points: vec![solidcraft_doc::DrivenPoint { at: [i / row, i % row], weight: 1.0 }],
            });
            assert!(field.vectors.iter().all(|v| *v == [0.0; 3]), "{file}: one point was moved");
            turned += 1;
        }
        assert_eq!(turned, 1, "{file}");
        for (dent, wants) in [(-0.5, deep), (-0.2, shallow)] {
            run(&mut s, "parameters.change", json!({"name": "Dent", "expression": format!("{dent} mm")}));
            for (h, want) in [(h + 5.0, wants[1]), (h, wants[0])] {
                run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
                let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
                assert!(refused.is_empty(), "{file}, H {h}, Dent {dent}: {refused:?}");
                assert!(rel(volume(&mut s), want) < 1e-7, "{file}, H {h}, Dent {dent}: {} against {want}", volume(&mut s));
            }
        }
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
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - 8000.0).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - (8000.0 + 2249.316941337)).abs() < 1e-3, "rebuilt: {}", volume(&mut s));
}

/// #38008: `loft-round-walls-fair-0.70.0.sc`, saved by the 0.70.0 release, holds two lofts between
/// circles about their own axis, `H` = 30 mm up: `Tube` of radius 20 and 20, and `Cone` of 17 and
/// 26. Each has a Fair on its wall, the tube's with the edges not kept. The walls were splines of
/// two rows then, which Fair left as they were, and are a cylinder and a cone now: Fair still
/// leaves them, at `H` as saved and 5 more. The volume is `pi H (400 + (17² + 17·26 + 26²) / 3)`.
#[test]
fn a_fair_on_a_lofted_round_wall_saved_by_0_70_0_still_leaves_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-round-walls-fair-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = |h: f64| PI * h * (400.0 + 1407.0 / 3.0);
    assert!(rel(volume(&mut s), want(30.0)) < 1e-9, "as saved: {}", volume(&mut s));
    s.settle_recheck(true);
    for h in [35.0, 30.0] {
        run(&mut s, "parameters.change", json!({"name": "H", "expression": format!("{h} mm")}));
        let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
        assert!(refused.is_empty(), "H {h}: {refused:?}");
        assert!(rel(volume(&mut s), want(h)) < 1e-9, "H {h}: {}", volume(&mut s));
    }
}

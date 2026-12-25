use super::*;

/// #39380: a cubic with a very short handle can cross the outline's next curve a hair from their
/// corner: here 3e-5 mm and 6e-3 mm from it. Extrude took the inside of the prism for its outside
/// there and made a body with no volume, without a word. Now it says so, or, where the outline is
/// turned and the inside is found, makes the outline's volume.
#[test]
fn an_outline_crossing_itself_beside_a_corner_never_extrudes_to_a_body_without_volume() {
    type Pieces = [&'static [[f64; 2]]];
    // The first is refused for its tight curve (Bad CurveCusp), but came out with no volume where
    // that curve was cut in two beside its end. The second did in 0.71.0 too.
    let outlines: [&Pieces; 2] = [
        &[
            &[[7.649, 1.828], [0.73, 8.83]],
            &[[0.73, 8.83], [12.239, 17.892]],
            &[[12.239, 17.892], [12.228, 17.899], [16.107, 9.461], [18.64, 7.057]],
            &[[18.64, 7.057], [15.387, 4.553], [10.808, 4.696], [7.649, 1.828]],
        ],
        &[
            &[[18.794, 8.295], [18.758, 8.129], [13.725, 12.821], [11.504, 14.813]],
            &[[11.504, 14.813], [7.14, 14.52]],
            &[[7.14, 14.52], [3.629, 8.764]],
            &[[3.629, 8.764], [4.679, 6.799], [4.953, 4.79], [6.314, 2.769]],
            &[[6.314, 2.769], [8.919, 2.882], [11.048, 2.251], [12.923, 1.014]],
            &[[12.923, 1.014], [14.276, 3.343], [16.309, 5.788], [18.794, 8.295]],
        ],
    ];
    // The area by Green's theorem, half the sum of the integrals of x dy - y dx: a line gives its
    // ends' cross product, and a cubic with control points p0..p3 gives
    // (6 p0xp1 + 3 p0xp2 + p0xp3 + 3 p1xp2 + 3 p1xp3 + 6 p2xp3) / 10.
    let cross = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let twice = |c: &[[f64; 2]]| match *c {
        [a, b] => cross(a, b),
        [a, b, c, d] => {
            let near = 6.0 * cross(a, b) + 3.0 * cross(a, c) + cross(a, d);
            (near + 3.0 * cross(b, c) + 3.0 * cross(b, d) + 6.0 * cross(c, d)) / 10.0
        }
        _ => f64::NAN,
    };
    for (i, outline) in outlines.iter().enumerate() {
        let area = (outline.iter().map(|c| twice(c)).sum::<f64>() / 2.0).abs();
        for (turn, distance) in [(0, 2.0), (1, 2.0), (2, 2.0), (3, 2.0), (0, -2.0)] {
            let at = format!("outline {i}, {turn} quarter turns, {distance} mm");
            let turned = |p: [f64; 2]| (0..turn).fold(p, |[x, y], _| [-y, x]);
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            for piece in *outline {
                let points: Vec<_> = piece.iter().map(|&p| turned(p)).collect();
                let command = if points.len() == 2 { "sketch.line" } else { "sketch.spline.control_point" };
                run(&mut s, command, json!({ "points": points }));
            }
            run(&mut s, "sketch.finish", json!({}));
            let extruded = s.execute("solid.extrude", &json!({"distance": distance, "operation": "new"}));
            if turn == 0 {
                let said = extruded.as_ref().expect_err(&at).to_string();
                assert!(i == 0 || said.contains("the profile crosses itself beside a corner"), "{at}: {said}");
            }
            if extruded.is_err() {
                continue;
            }
            let measured = run(&mut s, "inspect.measure", json!({}));
            let bodies = measured["bodies"].as_array().unwrap();
            assert_eq!(bodies.len(), 1, "{at}: {measured}");
            assert_eq!(bodies[0]["closed"], true, "{at}: {measured}");
            // The bound is the 1e-6 mm modelling tolerance over the solid's area, under 600 mm^2.
            let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
            assert!((volume - 2.0 * area).abs() < 6e-4, "{at}: {volume} vs {} mm^3", 2.0 * area);
        }
    }
}

/// The second outline above, extruded and saved by 0.71.0 with its body of no volume. It opens
/// as it was saved; the rebuild says that Extrude refuses it now, and the saved body stays.
#[test]
fn a_body_without_volume_saved_by_0_71_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extrude-crossing-itself-at-a-corner-0.71.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let bodies = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(bodies(&opened), ["T"], "shown as 0.71.0 saved it");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("the profile crosses itself beside a corner"), "{said}");
    assert_eq!(bodies(&opened), ["T"], "kept as saved: {said}");
}

type Curves = Vec<Vec<[f64; 2]>>;

/// An outline whose first curve, its first handle 5e-2 mm long, crosses the last line 7e-4 mm from
/// their corner: 0.71.0 made it a body without volume by every command below. With `clear`, that
/// handle and the outline's other short one are longer, and it crosses itself nowhere.
fn outline(clear: bool) -> Curves {
    let [a, b] = if clear { [[6.6, 17.0], [8.5, 1.2]] } else { [[6.9924, 17.5739], [9.9967, 1.023]] };
    vec![
        vec![[6.977, 17.617], a, [5.559, 16.596], [5.687, 14.603]],
        vec![[5.687, 14.603], [5.664, 10.592], [4.789, 8.287], [3.731, 3.593]],
        vec![[3.731, 3.593], [6.75, 1.984], b, [10.053, 0.914]],
        vec![[10.053, 0.914], [6.977, 17.617]],
    ]
}

/// The outline's area and its centroid's x: half the integral of x dy - y dx, and of x² dy, by
/// Green's theorem. Both integrands are polynomials of degree 8 at most along a cubic, which
/// Gauss's five points integrate exactly.
fn area_and_centroid(outline: &Curves) -> (f64, f64) {
    let (near, far) = ((5.0 - 2.0 * (10.0f64 / 7.0).sqrt()).sqrt() / 3.0, (5.0 + 2.0 * (10.0f64 / 7.0).sqrt()).sqrt() / 3.0);
    let (wide, thin) = ((322.0 + 13.0 * 70.0f64.sqrt()) / 900.0, (322.0 - 13.0 * 70.0f64.sqrt()) / 900.0);
    let (mut area, mut moment) = (0.0, 0.0);
    for curve in outline {
        for (x, w) in [(0.0, 128.0 / 225.0), (-near, wide), (near, wide), (-far, thin), (far, thin)] {
            let t = (1.0 + x) / 2.0;
            // De Casteljau: the last two points give the tangent, their mean the point.
            let mut p = curve.clone();
            while p.len() > 2 {
                p = p.windows(2).map(|q| [0, 1].map(|i| q[0][i] * (1.0 - t) + q[1][i] * t)).collect();
            }
            let [px, py] = [0, 1].map(|i| p[0][i] * (1.0 - t) + p[1][i] * t);
            let [dx, dy] = [0, 1].map(|i| (p[1][i] - p[0][i]) * (curve.len() - 1) as f64);
            area += w / 2.0 * (px * dy - py * dx) / 2.0;
            moment += w / 2.0 * px * px * dy / 2.0;
        }
    }
    (area.abs(), moment / area)
}

fn draw(s: &mut Session, name: &str, plane: serde_json::Value, outline: &Curves) {
    run(s, "sketch.create", json!({"plane": plane, "name": name}));
    for points in outline {
        let command = if points.len() == 2 { "sketch.line" } else { "sketch.spline.control_point" };
        run(s, command, json!({ "points": points }));
    }
    run(s, "sketch.finish", json!({}));
}

/// `make` on the crossing outline is refused in words, and leaves no body; on the clear one it
/// makes one closed body of the volume `want` gives for its area and its centroid's x, to 1e-3 of it
/// (a loft's and a turned wall's fitted surfaces).
fn refused_only_where_it_crosses(what: &str, make: impl Fn(&mut Session, &Curves) -> Result<serde_json::Value>, want: impl Fn(f64, f64) -> f64) {
    let mut s = Session::default();
    draw(&mut s, "T", json!("XY"), &outline(false));
    let said = make(&mut s, &outline(false)).expect_err(what).to_string();
    assert!(said.contains("the profile crosses itself beside a corner"), "{what}: {said}");
    assert!(s.model.state().bodies.is_empty(), "{what}");

    let mut s = Session::default();
    draw(&mut s, "T", json!("XY"), &outline(true));
    make(&mut s, &outline(true)).expect(what);
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!((bodies.len(), &bodies[0]["closed"]), (1, &json!(true)), "{what}: {measured}");
    let (area, x) = area_and_centroid(&outline(true));
    let (got, want) = (bodies[0]["volume_mm3"].as_f64().unwrap(), want(area, x));
    assert!(rel(got, want) < 1e-3, "{what}: {got} against {want}");
}

/// A turn about the line x = -30 sweeps the area times the way of its centroid (Pappus).
#[test]
fn an_outline_crossing_itself_beside_a_corner_never_revolves_to_a_body_without_volume() {
    for degrees in [90.0, 360.0f64] {
        let turn = |s: &mut Session, _: &Curves| {
            let axis = json!({"origin": [-30, 0, 0], "dir": [0, 1, 0]});
            let turn = json!({"sketch": "T", "axis": axis, "angle": format!("{degrees} deg"), "operation": "new"});
            s.execute("solid.revolve", &turn)
        };
        refused_only_where_it_crosses(&format!("{degrees} degrees"), turn, |area, x| area * (30.0 + x) * degrees.to_radians());
    }
}

/// Along a line 10 long, and along a quarter circle about a line parallel to y, 60 from the start
/// of the path at x = 5: Pappus again.
#[test]
fn an_outline_crossing_itself_beside_a_corner_never_sweeps_to_a_body_without_volume() {
    let along = |command: &'static str, path: serde_json::Value, name: &'static str| {
        move |s: &mut Session, _: &Curves| {
            run(s, "sketch.create", json!({"plane": {"origin": [5, 5, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Path"}));
            run(s, command, path.clone());
            run(s, "sketch.finish", json!({}));
            let sweep = json!({"sketch": "T", "path_sketch": "Path", "path": [name], "operation": "new"});
            s.execute("solid.sweep", &sweep)
        }
    };
    let line = along("sketch.line", json!({"points": [[0, 0], [0, 10]]}), "l1");
    refused_only_where_it_crosses("a line", line, |area, _| area * 10.0);
    let arc = json!({"center": [-60, 0], "start": [0, 0], "end": [-60, 60], "clockwise": false});
    let arc = along("sketch.arc.center_point", arc, "a1");
    refused_only_where_it_crosses("an arc", arc, |area, x| area * (55.0 + x) * PI / 2.0);
}

/// To the same outline at 0.8 of its size, 10 mm up: a frustum's volume.
#[test]
fn an_outline_crossing_itself_beside_a_corner_never_lofts_to_a_body_without_volume() {
    let loft = |s: &mut Session, outline: &Curves| {
        let small: Curves = outline.iter().map(|c| c.iter().map(|p| p.map(|x| 0.8 * x)).collect()).collect();
        draw(s, "Top", json!({"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}), &small);
        let loft = json!({"sections": [{"sketch": "T"}, {"sketch": "Top"}], "operation": "new"});
        s.execute("solid.loft", &loft)
    };
    refused_only_where_it_crosses("a loft", loft, |area, _| area * 10.0 * (1.0 + 0.8 + 0.64) / 3.0);
}

/// The volume of the block the letters below are cut into and joined to; it reaches 3 mm up from
/// their sketch's plane.
const BLOCK: f64 = 160.0 * 160.0 * 6.0;

/// A letter whose first curve crosses the last one at their corner. As a new body it has no volume, and
/// cut into a block it came out right, in 0.71.0 too: refusing it as a body lost that cut.
fn letter_cut_right() -> Curves {
    vec![
        vec![[17.9651, 10.3695], [17.9514, 10.3098], [15.3433, 12.1748], [13.7978, 13.1092]],
        vec![[13.7978, 13.1092], [8.9034, 16.3931]],
        vec![[8.9034, 16.3931], [7.459, 15.1309], [5.7828, 15.1062], [4.2361, 14.216]],
        vec![[4.2361, 14.216], [3.3215, 11.9501], [1.6537, 10.4149], [0.2399, 8.5852]],
        vec![[0.2399, 8.5852], [4.411, 2.7344]],
        vec![[4.411, 2.7344], [5.6643, 1.9158], [7.1189, 1.0395], [8.9469, 0.8512]],
        vec![[8.9469, 0.8512], [14.0749, 3.7063]],
        vec![[14.0749, 3.7063], [14.8526, 6.1952], [16.3503, 8.3131], [17.9651, 10.3695]],
    ]
}

/// Holds that the session has one body of volume `want`, to the 1e-6 mm modelling tolerance over the
/// letter's faces, under 700 mm².
fn one_body_of(s: &mut Session, want: f64, at: &str) {
    let measured = run(s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1, "{at}: {measured}");
    let got = measured["total"]["volume_mm3"].as_f64().expect(at);
    assert!((got - want).abs() < 7e-4, "{at}: {got}, {want}");
}

/// The letter above is still cut into the block. Another, whose last curve comes back to their corner
/// past the first, turns too tightly there for the kernel: it is joined with the right volume or
/// refused with the block as it was, and nothing else.
#[test]
fn a_letter_crossing_itself_at_a_corner_is_cut_and_never_joined_wrong() {
    let joined: Curves = vec![
        vec![[18.5733, 9.8137], [18.5609, 9.7978], [14.4406, 12.8599], [13.4644, 14.628]],
        vec![[13.4644, 14.628], [9.2623, 15.4191]],
        vec![[9.2623, 15.4191], [7.6785, 15.9357], [6.241, 15.4819], [4.5678, 15.6295]],
        vec![[4.5678, 15.6295], [3.1333, 14.2046], [2.5282, 12.2271], [1.496, 10.5435]],
        vec![[1.496, 10.5435], [4.8424, 5.7341]],
        vec![[4.8424, 5.7341], [6.5999, 4.465], [8.6204, 2.555], [10.7689, 1.4706]],
        vec![[10.7689, 1.4706], [12.7049, 5.6435]],
        vec![[12.7049, 5.6435], [13.9486, 7.0922], [18.5721, 9.8192], [18.5733, 9.8137]],
    ];
    // 2 mm of the joined letter's 5 stand out of the block
    for (operation, letter, distance, by) in [("cut", letter_cut_right(), 2.0, -2.0), ("join", joined, 5.0, 2.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"center": [0, 0, 0], "length": 160, "width": 160, "height": 6, "operation": "new", "body_name": "P"}));
        draw(&mut s, "T", json!("XY"), &letter);
        let made = s.execute("solid.extrude", &json!({"sketch": "T", "distance": distance, "operation": operation}));
        assert!(made.is_ok() || operation == "join", "{operation}: {made:?}");
        let by = if made.is_ok() { by } else { 0.0 };
        one_body_of(&mut s, BLOCK + by * area_and_centroid(&letter).0, operation);
    }
}

/// That cut, 2 mm deep, saved by 0.71.0: it opens as saved, and follows an edit of its depth.
#[test]
fn a_cut_crossing_itself_saved_by_0_71_0_opens_and_follows_an_edit() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cut-crossing-itself-at-a-corner-0.71.0.sc");
    let (area, _) = area_and_centroid(&letter_cut_right());
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    one_body_of(&mut s, BLOCK - 2.0 * area, "as saved");
    let said = s.settle_recheck(true).join(" ");
    one_body_of(&mut s, BLOCK - 2.0 * area, &format!("rebuilt: {said}"));
    run(&mut s, "timeline.edit", json!({"feature": "E", "set": {"extent.distance": 1}}));
    one_body_of(&mut s, BLOCK - area, "1 mm deep");
}

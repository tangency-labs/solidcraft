use super::*;

/// The design of `chamfer-open-rim-inclined-hole-0.67.0.sc`: a 40 x 40 x 10 plate cut by a hole
/// of radius 5 leaning 30 degrees, a box cut 3 deep from the top across the rim where the hole's
/// side splits it (x > -3.7, y > -0.6), and the rim's open arc left on the top, one edge from
/// about 130 to 353 degrees round the hole, chamfered 1. Along the arc the wedge varies between
/// 60 and 120 degrees.
fn open_inclined_rim_chamfered(s: &mut Session) {
    let (sn, cs) = (0.5_f64, 3f64.sqrt() / 2.0);
    run(s, "solid.box", json!({"corner": [-20, -20, -10], "length": 40, "width": 40, "height": 10}));
    run(s, "solid.cylinder", json!({"base": [-15.0 * sn, 0, -15.0 * cs], "axis": [sn, 0, cs], "radius": 5, "height": 30, "operation": "cut"}));
    run(s, "solid.box", json!({"corner": [-3.7, -0.6, -3], "length": 23.7, "width": 20.6, "height": 3, "operation": "cut"}));
    run(s, "solid.chamfer", json!({"edges": [[-5.0 / cs / 2f64.sqrt(), -5.0 / 2f64.sqrt(), 0]], "distance": 1}));
}

/// T-7073: SolidCraft 0.67.0 saved `chamfer-open-rim-inclined-hole-0.67.0.sc` from the design
/// above, when an equal chamfer on a single open edge kept one offset taken at one wedge (the
/// plate's volume then was 13742.096760314786 mm3). This build holds its setback at every
/// station (the blend family's pending result version, `blend-open-chamfer-stationwise.txt`),
/// so the saved chamfer is not this build's result: opened, it is shown as saved, the rebuild
/// says the plate came out differently and keeps it, and Undo shows it rebuilt, as the design
/// built fresh here.
#[test]
fn an_open_rim_chamfer_saved_by_0_67_0_says_it_came_out_differently() {
    let saved_volume = 13742.096760314786;
    let mut fresh = Session::default();
    open_inclined_rim_chamfered(&mut fresh);
    let now = volume(&mut fresh);
    assert!((now - saved_volume).abs() > 1e-4, "held at every station, the chamfer differs: {now} vs {saved_volume}");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-open-rim-inclined-hole-0.67.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "shown as 0.67.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!((volume(&mut opened) - now).abs() < 1e-6, "rebuilt as built here: {} vs {now}", volume(&mut opened));
}

/// The volume of a cylinder of radius `r` and height `h` about Z, standing on z = 0, with
/// everything past the plane `x = x0 + m z` cut off, where the plane leaves the cylinder below
/// its top. At the height z the part is the disc's share with `x < t`, `t = x0 + m z`, of the area
/// `A(t) = r^2 (pi / 2 + asin(t / r)) + t sqrt(r^2 - t^2)`, whose integral over t is
/// `t A(t) + 2/3 (r^2 - t^2)^1.5`. From `t = r` up the disc is whole.
fn cut_cylinder(r: f64, h: f64, x0: f64, m: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let summed = |t: f64| {
        let half = (r * r - t * t).max(0.0).sqrt();
        t * (r * r * (pi / 2.0 + cad_geom::det::asin(t / r)) + t * half) + 2.0 / 3.0 * half * half * half
    };
    (summed(r) - summed(x0)) / m + pi * r * r * (h - (r - x0) / m)
}

/// #38168: `chamfer-no-room-under-the-top-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of
/// radius 14.54 and height 22.36 with a slanted cut that leaves its wall 0.003 below the top, and
/// a chamfer of 0.432 on the slanted edge. 0.69.0 took 29.647 off, where a chamfer of that size
/// takes 5.583: it used one offset for the whole edge, 0.432 at its highest point and 1.47 at its
/// ends. There is no room on the wall for the chamfer, so it is refused.
///
/// The design opens as saved, the note says B came out differently, and Undo shows the cylinder
/// without the chamfer, with the reason on the chamfer.
#[test]
fn a_chamfer_0_69_0_made_too_wide_under_the_top_is_kept_and_its_refusal_said() {
    let plain = cut_cylinder(14.54, 22.36, -2.532, 0.7636);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-no-room-under-the-top-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 10914.546907013364;
    assert!((volume(&mut s) - saved).abs() < 1e-6, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-6, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - plain).abs() < 1e-3, "rebuilt: {} against {plain}", volume(&mut s));
    let refused = s
        .model
        .results
        .iter()
        .any(|r| r.name == "Chamfer1" && r.error.as_deref().is_some_and(|e| e.contains("larger than the faces beside its edges allow")));
    assert!(refused, "{:?}", s.model.results);
}

/// What a chamfer of `d` takes from the slanted edge a cut leaves on a cylinder, both of its
/// setbacks `d` at every point of the edge, by hand. The cylinder has the radius `r` about Z and
/// stands on z = 0, and everything past the plane `x = x0 - m z` is cut off.
///
/// At the angle `f` the outward normals are `(cos f, sin f, 0)` on the wall and `(1, 0, m) / l`
/// on the cut, `l = sqrt(1 + m^2)`, and `p = cos f / l` is their product. The wedge's half angle
/// then has the tangent `q / d`, `q = d sqrt((1 + p) / (1 - p))`: the ball of radius `q` inside
/// both faces touches each at `d` from where the two tangents meet. Its centre is at the
/// radius `r - q` and `q` inside the cut, so at the height `(x0 - (r - q) cos f - q l) / m`. The
/// chamfer is the chords between its two contacts.
///
/// The volume is the outward flux of `(x - x0 + m z, 0, 0)`, whose divergence is 1 and which
/// is 0 on the cut and runs along z = 0. That leaves the wall's part, over each angle
/// `-r cos f m / 2 h^2` with `h` the height taken, and the chords' part.
fn chamfered_off_a_slanted_edge(r: f64, x0: f64, m: f64, d: f64) -> f64 {
    let l = (1.0 + m * m).sqrt();
    let contacts = |f: f64| {
        let (s, c) = cad_geom::det::sin_cos(f);
        let p = c / l;
        let q = d * ((1.0 + p) / (1.0 - p)).sqrt();
        let z = (x0 - (r - q) * c - q * l) / m;
        ([(r - q) * c + q / l, (r - q) * s, z + q * m / l], [r * c, r * s, z])
    };
    let steps = 4000;
    let step = std::f64::consts::PI / f64::from(steps);
    let mut taken = 0.0;
    for i in 0..steps {
        // the edge lies where x < 0
        let f = std::f64::consts::FRAC_PI_2 + (f64::from(i) + 0.5) * step;
        let c = cad_geom::det::cos(f);
        let (a, b) = contacts(f);
        let edge = (x0 - r * c) / m;
        if edge > 0.0 {
            let h = edge - b[2].max(0.0);
            taken -= step * r * c * m / 2.0 * h * h;
        }
        // the chord from the cut down to the wall, as far as it stays above z = 0; the flux is a
        // cubic along it at most, which Simpson's rule sums exactly
        let near = 1e-5;
        let ((a0, b0), (a1, b1)) = (contacts(f - near), contacts(f + near));
        let above = (a[2] / (a[2] - b[2])).clamp(0.0, 1.0);
        let flux = |t: f64| {
            let on = |i: usize| a[i] + t * (b[i] - a[i]);
            let turned = |i: usize| ((a1[i] - a0[i]) * (1.0 - t) + (b1[i] - b0[i]) * t) / (2.0 * near);
            (on(0) - x0 + m * on(2)) * (turned(1) * (b[2] - a[2]) - turned(2) * (b[1] - a[1]))
        };
        taken += step * above / 6.0 * (flux(0.0) + 4.0 * flux(above / 2.0) + flux(above));
    }
    taken
}

/// Part 1 of #38168: a cylinder of radius 15.83 and height 23.3, turned so that its seam is at
/// 14.63 degrees, everything past the plane `x = -4.33 - 0.9129 z` cut off by a sketch
/// extruded, its top at `top`, and the slanted edge chamfered by 0.474. What the chamfer took.
fn slanted_cut_chamfered(top: f64) -> f64 {
    let (r, x0, m, z) = (15.83_f64, -4.33_f64, 0.9129_f64, 4.7322_f64);
    let x = x0 - m * z;
    let y = -(r * r - x * x).sqrt();
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": r, "height": 23.3, "body_name": "B"}));
    run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{} deg", 14.63 - 35.128)}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 50, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Q"}));
    run(&mut s, "sketch.line", json!({"points": [[x0 + m * 23.3, -23.3], [150, -23.3], [150, top], [x0 - m * top, top]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 100, "operation": "cut", "targets": ["B"]}));
    let whole = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[x, y, z]], "distance": 0.474}));
    whole - volume(&mut s)
}

/// The commands of #38168 part 1, number for number.
fn slanted_cut_of_the_issue() -> f64 {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 15.83, "height": 23.3, "body_name": "B"}));
    run(
        &mut s,
        "sketch.create",
        json!({"plane": {"origin": [-0.30667490734610103, 47.489009786488545, 0], "x_dir": [0.9999791490100767, 0.006457673349044031, 0], "y_dir": [0, 0, 1]}, "name": "Q"}),
    );
    run(
        &mut s,
        "sketch.line",
        json!({"points": [[16.94057, -23.3], [491.22171000000003, -23.3], [491.22171000000003, 46.6], [-46.871140000000004, 46.6]], "closed": true}),
    );
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Q", "distance": 94.98, "operation": "cut", "targets": ["B"]}));
    let whole = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[-8.564239081726663, -13.313253131786597, 4.732208510025287]], "distance": 0.474}));
    whole - volume(&mut s)
}

/// #38168 part 1: the chamfer takes its full size along the slanted edge, 4.4470 mm3, wherever
/// the sketch that cut the cylinder ended. With one offset for the whole edge it took 2.468.
#[test]
fn a_slanted_edge_is_chamfered_to_its_size_however_it_was_cut() {
    let by_hand = chamfered_off_a_slanted_edge(15.83, -4.33, 0.9129, 0.474);
    assert!((by_hand - 4.447).abs() < 1e-3, "{by_hand}");
    let took = [slanted_cut_chamfered(30.0), slanted_cut_chamfered(46.6), slanted_cut_of_the_issue()];
    assert!(took.iter().all(|t| (t - by_hand).abs() < 1e-3), "{took:?} against {by_hand}");
}

/// Temporary, for one run (#38168 part 1): it fails on purpose, with what the search for the
/// chamfer's ends did in the message. Each body is made in a process of its own, with
/// `PROBE38203` set, which is what makes the kernel print.
#[test]
fn probe_38203_the_ends_found() {
    const TEST: &str = "tests::chamfer_open_rim_saved::probe_38203_the_ends_found";
    const CASE: &str = "PROBE38203";
    if let Ok(case) = std::env::var(CASE) {
        let took = match case.as_str() {
            "sketch-46.6" => slanted_cut_chamfered(46.6),
            "sketch-30" => slanted_cut_chamfered(30.0),
            _ => slanted_cut_of_the_issue(),
        };
        eprintln!("PROBE38203 [test] {case} took {took}");
        return;
    }
    let mut said = Vec::new();
    for case in ["sketch-46.6", "issue", "sketch-30"] {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CASE, case)
            .output()
            .unwrap();
        said.push(format!("==== {case} ({})", out.status));
        let err = String::from_utf8_lossy(&out.stderr);
        said.extend(err.lines().filter(|l| l.starts_with(CASE)).map(str::to_owned));
        // a child that failed says why at its end
        if !out.status.success() {
            let lines: Vec<&str> = err.lines().filter(|l| !l.starts_with(CASE)).collect();
            said.extend(lines.iter().rev().take(6).rev().map(|l| format!("[child] {l}")));
        }
    }
    panic!("what the search for the ends did:\n{}", said.join("\n"));
}

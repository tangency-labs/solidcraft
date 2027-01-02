use super::*;

/// The heights and radii of the four circles about the z axis the saved designs loft (#38194).
const CIRCLES: [[f64; 2]; 4] = [[0.0, 8.471436], [1.184637, 26.839209], [2.395514, 4.137695], [5.098547, 7.776229]];

/// The volume the saved designs had: the wall folds back through itself.
const SAVED: [(&str, f64); 2] = [("0.69.0", 1019.8773440217365), ("0.70.0", 831.4546271358759)];

/// The volume between the circles. Between two heights the rim is a cubic in the height and the
/// radius over one parameter `t`. The two inner radii are the largest and the smallest beside them, so
/// the wall stands upright there, with 2.4 times the height's even derivative (the longest the
/// kernel takes, as the wall beside runs far sideways). It leaves each end with the height's even
/// derivative and 1.5 times the radius's. Simpson's rule in 2000 steps a piece.
fn volume_between() -> f64 {
    let mut volume = 0.0;
    for (i, pair) in CIRCLES.windows(2).enumerate() {
        let ([z0, r0], [z1, r1]) = (pair[0], pair[1]);
        let (h, d) = (z1 - z0, r1 - r0);
        // The derivatives at either side: of the height over `h`, of the radius over `d`.
        let (a, p) = if i == 0 { (1.0, 1.5) } else { (2.4, 0.0) };
        let (b, q) = if i == 2 { (1.0, 1.5) } else { (2.4, 0.0) };
        let ring = |t: f64| {
            let u = 1.0 - t;
            let radius = r0 + d * (p * t * u * u + t * t * (3.0 - 2.0 * t) - q * t * t * u);
            radius * radius * h * (6.0 * t * u + a * u * (1.0 - 3.0 * t) - b * t * (2.0 - 3.0 * t))
        };
        for j in 0..2000 {
            let (from, to) = (f64::from(j) / 2000.0, f64::from(j + 1) / 2000.0);
            volume += std::f64::consts::PI / 12000.0 * (ring(from) + 4.0 * ring(0.5 * (from + to)) + ring(to));
        }
    }
    volume
}

/// The one body's volume.
#[track_caller]
fn volume_of(s: &mut Session, when: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Body1" && bodies[0]["closed"] == true, "{when}: {m}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// #38194: `loft-between-very-different-circles-<version>.sc`, saved by SolidCraft 0.69.0 and
/// 0.70.0, is a loft through [`CIRCLES`]. Its wall went up, down and up again between them and
/// through itself, and nothing said so.
///
/// The design opens as saved, the note says Body1 came out differently, and Undo shows the loft
/// whose wall rises all the way.
#[test]
fn a_loft_older_versions_folded_between_circles_opens_as_saved_and_rebuilds_right() {
    for (version, saved) in SAVED {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/loft-between-very-different-circles-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let got = volume_of(&mut s, "shown as saved");
        assert!((got - saved).abs() < 1e-3, "{version}, shown as saved: {got}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Body1 came out differently"), "{version}: {said}");
        let got = volume_of(&mut s, "kept as saved");
        assert!((got - saved).abs() < 1e-3, "{version}, kept as saved: {got}");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", s.model.results);
        let (got, want) = (volume_of(&mut s, "rebuilt"), volume_between());
        assert!((got - want).abs() < 1e-3, "{version}, rebuilt: {got} against {want}");
    }
}

/// A design `fixture` of one Loft, saved by 0.80.0 with the volume `saved`: it opens with that body
/// and keeps it, with a note, and Undo makes it again with the volume `want`, between its sections.
fn opens_as_saved_and_rebuilds(fixture: &str, saved: f64, want: f64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let size = |s: &mut Session| {
        let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
        (body["volume_mm3"].as_f64().unwrap(), body["bbox"]["min"][2].as_f64().unwrap())
    };
    let (volume, _) = size(&mut s);
    assert!((volume - saved).abs() < 1e-3, "shown as saved: {volume}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Loft came out differently"), "{said}");
    let (volume, _) = size(&mut s);
    assert!((volume - saved).abs() < 1e-3, "kept as saved: {volume}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (volume, lowest) = size(&mut s);
    assert!((volume - want).abs() < 1e-3, "rebuilt: {volume} against {want}");
    assert!(lowest.abs() < 1e-6, "the lowest point is at {lowest}");
}

/// #46555: `loft-three-close-squares-0.80.0.sc`, saved by SolidCraft 0.80.0, is a loft through squares
/// 60, 6 and 20 mm wide at 0, 1 and 40 mm. Its wall ran 1.67 mm below the first and through its end face,
/// and nothing said so. The design opens as saved; rebuilt, the body keeps between the first and the last.
///
/// The volume: the half side and the height are cubics over `t` between two squares. The middle
/// square is the smallest, so the wall stands upright there, with 2.4 times the height's even
/// derivative; it leaves either end with the even derivative and 1.5 times the half side's.
#[test]
fn a_loft_0_80_folded_between_three_squares_opens_as_saved_and_rebuilds_right() {
    let saved = 1_411.834_756;
    let mut want = 0.0;
    // Of each piece: the height it rises, the half sides, the middle square's first.
    for (rise, middle, end) in [(1.0, 3.0, 30.0), (39.0, 3.0, 10.0)] {
        // `t` runs from the middle square to the end.
        let slab = |t: f64| {
            let u = 1.0 - t;
            let half = middle + (end - middle) * (t * t * (3.0 - 2.0 * t) - 1.5 * t * t * u);
            4.0 * half * half * rise * (6.0 * t * u + 2.4 * u * (1.0 - 3.0 * t) - t * (2.0 - 3.0 * t))
        };
        for j in 0..1000 {
            let j = f64::from(j);
            want += (slab(j / 1000.0) + 4.0 * slab((j + 0.5) / 1000.0) + slab((j + 1.0) / 1000.0)) / 6000.0;
        }
    }
    opens_as_saved_and_rebuilds("loft-three-close-squares-0.80.0.sc", saved, want);
}

/// The same three squares, 60, 6 and 20 mm wide at 0, 1 and 40 mm, with the last end asked to lean
/// 30 degrees outward (#46680). 0.80.0 saved a body that runs past the first sketch. Made again, each
/// piece is a cubic by the derivatives at its ends, and only the last end's is another: without the
/// angle it runs 10.5 mm outward and 39 mm up, 1.5 times the straight way's 7 mm outward, and that is
/// turned by 30 degrees.
#[test]
fn a_loft_0_80_folded_with_an_angle_at_its_end_opens_as_saved_and_rebuilds_right() {
    let (s, c) = cad_geom::det::sin_cos(30.0_f64.to_radians());
    let mut want = 0.0;
    // Of each piece: the height it rises, the half sides, and the end's derivative, outward and
    // away from the middle square.
    for (rise, middle, end, [out, up]) in [(1.0, 3.0, 30.0, [1.5 * 27.0, 1.0]), (39.0, 3.0, 10.0, [10.5 * c - 39.0 * s, 39.0 * c + 10.5 * s])] {
        // `t` runs from the middle square to the end.
        let slab = |t: f64| {
            let u = 1.0 - t;
            let half = middle + (end - middle) * t * t * (3.0 - 2.0 * t) - out * t * t * u;
            4.0 * half * half * (rise * (6.0 * t * u + 2.4 * u * (1.0 - 3.0 * t)) - up * t * (2.0 - 3.0 * t))
        };
        for j in 0..1000 {
            let j = f64::from(j);
            want += (slab(j / 1000.0) + 4.0 * slab((j + 0.5) / 1000.0) + slab((j + 1.0) / 1000.0)) / 6000.0;
        }
    }
    opens_as_saved_and_rebuilds("loft-three-close-squares-angle-0.80.0.sc", 2_129.209_986, want);
}

/// Rounded rectangles 94, 6, 6 and 5 wide on planes 3, 1 and 11 apart, each well to the side of the
/// one before (one of the lofts of #38194's sweep). Every wall tried between them runs through
/// itself. The loft used to build one that does; it is refused, with what to do about it.
#[test]
fn a_loft_whose_walls_cross_however_they_are_made_is_refused() {
    // The centre, half the width and height, and the corners' radius.
    let sections = [
        ([9.533096, 4.865743, 0.0], [46.893, 20.538], 12.667),
        ([-11.734152, 19.215708, 2.80879], [3.189, 1.963], 0.454),
        ([10.430481, -19.423299, 4.187249], [3.25, 3.696], 1.96),
        ([15.540994, -15.639337, 14.947841], [2.633, 3.13], 1.607),
    ];
    let mut s = Session::default();
    for (i, (centre, [a, b], r)) in sections.into_iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": {"origin": centre, "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": format!("S{i}")}));
        // How far a corner's middle is from both sides.
        let h = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let corners = [
            [[a - r, -b], [a - h, -b + h], [a, -b + r]],
            [[a, b - r], [a - h, b - h], [a - r, b]],
            [[-a + r, b], [-a + h, b - h], [-a, b - r]],
            [[-a, -b + r], [-a + h, -b + h], [-a + r, -b]],
        ];
        for (j, [start, through, end]) in corners.into_iter().enumerate() {
            run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
            run(&mut s, "sketch.line", json!({"points": [end, corners[(j + 1) % 4][0]]}));
        }
        run(&mut s, "sketch.finish", json!({}));
    }
    let list: Vec<_> = (0..4).map(|i| json!({"sketch": format!("S{i}")})).collect();
    let said = s.execute("solid.loft", &json!({"sections": list, "operation": "new"})).unwrap_err().to_string();
    assert!(said.contains("loft walls cross between sections"), "{said}");
}

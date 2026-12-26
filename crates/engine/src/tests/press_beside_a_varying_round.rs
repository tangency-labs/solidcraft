use super::*;

/// An L-shaped block with a round of varying radius in its inner corner (#39489).
fn inner_corner_round() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 57.47, "width": 30.21, "height": 57.57, "body_name": "P"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [28.735, 15.105, -1], "length": 57.47, "width": 30.21, "height": 59.57, "operation": "cut", "targets": ["P"]}),
    );
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[28.735, 15.105, 28.785]], "type": "variable", "start": [28.735, 15.105, 0], "radius": 3.445, "radius2": 5.291, "tangent_chain": false}),
    );
    s
}

/// The volume and the number of faces of the one body, with every step built.
fn measured(s: &mut Session, when: &str) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{when}: {:?}", s.model.results);
    assert_eq!(m["body_count"].as_u64(), Some(1), "{when}: {m}");
    (m["total"]["volume_mm3"].as_f64().unwrap(), m["total"]["faces"].as_u64().unwrap())
}

/// The area of the bottom: the L's, and what the round, of radius 3.445 there, fills.
fn bottom() -> f64 {
    57.47 * 30.21 - 28.735 * 15.105 + (1.0 - std::f64::consts::FRAC_PI_4) * 3.445 * 3.445
}

/// Its bottom face pushed in by 0.483: an upright slice over the bottom is taken off, and the round,
/// which widens upwards, keeps the hair outside it. The round starts upright, so its wall and the
/// slice's are tangent along the edge they share; the curve they cross in beside it is a cut there
/// and not a second reading of the edge.
#[test]
fn a_face_beside_a_round_in_an_inner_corner_is_pushed_in() {
    let mut s = inner_corner_round();
    let (whole, _) = measured(&mut s, "rounded");
    run(&mut s, "solid.press_pull", json!({"face": [17.241, 10.5735, 0], "distance": -0.483}));
    let (volume, faces) = measured(&mut s, "pushed in");
    let slice = 0.483 * bottom();
    assert!(rel(whole - volume, slice) < 1e-5, "{} against {slice}", whole - volume);
    // 0.70.0 and 0.71.0
    assert!(rel(volume, 74572.413696) < 1e-8, "{volume}");
    assert_eq!(faces, 11);
}

/// Parts whose round and slice run within the tolerance of each other so closely that rounding
/// decides whether they cross: a crossing that stops inside both walls is no edge. Each part is a
/// block of `size` with a quarter cut out from half its length and width, its inner corner rounded
/// from `radii[0]` at the bottom to `radii[1]` at the top, and the face at height `z` moved by `d`.
/// The volumes are 0.71.0's; the slice taken off is `d` times the area of the face, but for the
/// little the round widens or narrows over it.
#[test]
fn faces_beside_rounds_that_hardly_leave_the_slice_are_pushed_in() {
    let parts = [
        ([25.505, 42.091, 20.404], [1.734, 1.443], 20.404, -1.98, 14844.245184),
        ([20.902, 25.718, 42.66], [4.517, 4.958], 0.0, -0.08, 17372.165993),
        ([46.15, 40.428, 40.19], [1.193, 2.009], 0.0, -0.437, 55649.384672),
        ([45.296, 42.078, 47.019], [1.689, 1.003], 47.019, -0.099, 67089.565344),
    ];
    for (size, radii, z, d, volume) in parts {
        push_in(size, true, radii, z, d, volume);
    }
}

/// Such parts whose first answer does not stand: 0.71.0 and 0.72.0 build the first, by a crossing
/// that is dropped at every angle; neither the second, which builds with it kept;
/// 0.72.0 the last, a block with a rounded outer corner, by taking a crossing beside the shared edge
/// for the edge. The slice is as above; the volumes are those versions'.
#[test]
fn faces_beside_rounds_are_pushed_in_by_another_reading_of_the_crossing() {
    push_in([51.987, 58.961, 45.694], true, [1.884, 1.966], 0.0, -1.758, 101039.655638);
    push_in([52.609, 58.209, 29.369], true, [3.544, 3.081], 29.369, -0.811, 65657.85434);
    push_in([58.689, 20.484, 43.397], false, [3.909, 5.713], 0.0, -0.628, 51200.383187);
}

/// Such parts whose slice and round all but coincide beside the shared edge, so that rounding decides
/// how the curve they cross in runs along them: it came out with a kink a few nanometres wide, which
/// the check refuses (#41102, its part first). The volumes are worked out by hand ([`by_hand`]).
#[test]
fn faces_beside_rounds_are_pushed_in_without_a_kink_where_the_walls_cross() {
    let parts = [
        ([54.56, 33.691, 34.203], [4.375, 4.507], 0.0, -0.471),
        ([39.087, 29.332, 32.549], [5.386, 5.263], 32.549, -0.527),
        ([21.469, 35.356, 53.663], [4.263, 4.513], 0.0, -0.455),
        ([22.312, 21.799, 28.757], [5.201, 5.054], 28.757, -0.549),
    ];
    for (size, radii, z, d) in parts {
        let ([_, got], faces) = pushed_in(size, true, radii, z, d);
        let want = by_hand(size, radii, z, -d);
        // (the round's sections are circles but for its slope squared, 1e-4 at most)
        assert!(rel(got, want) < 1e-7, "{size:?}: {got} against {want}");
        assert_eq!(faces, 10, "{size:?}");
    }
}

/// The volume of a block of `size` without a quarter, its inner corner rounded from `r0` at the bottom
/// to `r1` at the top, once a slice `d` thick over the face at height `z` is taken off. A corner of
/// radius `r` fills `(1 - π/4) r²`, so between two heights a round that runs evenly from `r` to `s`
/// fills `(1 - π/4) (r² + r s + s²) / 3` of each mm. Where the round widens away from the face, what
/// it fills outside the slice stays.
fn by_hand([a, b, h]: [f64; 3], [r0, r1]: [f64; 2], z: f64, d: f64) -> f64 {
    let filled = |r: f64, s: f64| (1.0 - std::f64::consts::FRAC_PI_4) * (r * r + r * s + s * s) / 3.0;
    let (at_face, far) = if z == 0.0 { (r0, r1) } else { (r1, r0) };
    let at_cut = at_face + (far - at_face) * d / h;
    let left_out = (filled(at_face, at_cut) - filled(at_face, at_face)).max(0.0);
    (0.75 * a * b + filled(at_cut, far)) * (h - d) + left_out * d
}

/// A block of `size`, with a quarter cut out of it (`inner`) or not, rounded from `radii` in the
/// corner that leaves or at the origin; its face at height `z` is moved by `d`.
fn push_in(size: [f64; 3], inner: bool, [r0, r1]: [f64; 2], z: f64, d: f64, volume: f64) {
    let ([whole, got], _) = pushed_in(size, inner, [r0, r1], z, d);
    let [a, b, h] = size;
    assert!(rel(got, volume) < 1e-8, "{a} x {b} x {h}: {got} against {volume}");
    let r = if z == 0.0 { r0 } else { r1 };
    let corner = (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let face = if inner { 0.75 * a * b + corner } else { a * b - corner };
    assert!(rel(whole - got, -d * face) < 1e-3, "{a} x {b} x {h}: {} against {}", whole - got, -d * face);
}

/// The volumes of the part of [`push_in`] before and after its face is moved, and its faces then.
fn pushed_in([a, b, h]: [f64; 3], inner: bool, [r0, r1]: [f64; 2], z: f64, d: f64) -> ([f64; 2], u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": a, "width": b, "height": h, "body_name": "P"}));
    let [x, y] = if inner { [a / 2.0, b / 2.0] } else { [0.0; 2] };
    if inner {
        let quarter = json!({"corner": [x, y, -1], "length": a, "width": b, "height": h + 2.0, "operation": "cut", "targets": ["P"]});
        run(&mut s, "solid.box", quarter);
    }
    let round = json!({"edges": [[x, y, h / 2.0]], "type": "variable", "start": [x, y, 0], "radius": r0, "radius2": r1, "tangent_chain": false});
    run(&mut s, "solid.fillet", round);
    let (whole, _) = measured(&mut s, "rounded");
    run(&mut s, "solid.press_pull", json!({"face": [0.3 * a, 0.35 * b, z], "distance": d}));
    let (got, faces) = measured(&mut s, "pushed in");
    ([whole, got], faces)
}

/// The same part saved by SolidCraft 0.71.0 opens and rebuilds as saved, with nothing said, and
/// takes a deeper push: 0.017 mm more of the same slice.
#[test]
fn a_face_pushed_in_beside_a_round_saved_by_0_71_0_rebuilds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pushed-in-beside-a-varying-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, faces) = measured(&mut s, "as saved");
    assert!(rel(saved, 74572.413696) < 1e-8 && faces == 11, "{saved}, {faces} faces");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    let (rebuilt, faces) = measured(&mut s, "rebuilt");
    assert!(rel(rebuilt, saved) < 1e-8 && faces == 11, "{rebuilt}, {faces} faces");
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "0.5"}}));
    let (deeper, _) = measured(&mut s, "pushed in further");
    assert!(rel(saved - deeper, 0.017 * bottom()) < 1e-4, "{} against {}", saved - deeper, 0.017 * bottom());
}

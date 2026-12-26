use super::*;

/// The faces of the design's one body that are neither planes, cones nor cylinders, and its
/// kernel face count.
fn other_faces(s: &mut Session) -> (u64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = &m["bodies"][0];
    (body["face_types"]["other"].as_u64().unwrap_or(0), body["kernel"]["faces"].as_u64().unwrap())
}

/// #32351: `boss-round-beside-bore-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a plate of radius
/// 40 and height 8, on it a cone boss 24 high from radius 20 to 14.6, a bore through both, the
/// boss's top edge rounded 3 and its foot rounded 4. The top round ends on the top face at the
/// radius 12.2, and the bore's radius is 12.19997. 0.69.0 refused the top round there and saved the
/// boss without it.
///
/// By hand: the plate holds `1600 pi 8` and the boss `pi 24 (20² + 20 14.6 + 14.6²) / 3`. A round is
/// an arc in the half plane through the axis, and what it takes or adds is the ring between that
/// arc and the boss's side, `pi` times the difference of their squared radii, integrated over the
/// height. The top round takes 100.5388152642 and the foot's adds 258.6663748266, so without the
/// bore, `pi 12.19997² 32`, the part holds 63119.6655760984.
///
/// The design opens as saved, the note says Boss came out differently, and Undo shows the round.
#[test]
fn a_top_round_beside_a_bore_refused_by_0_69_0_builds_when_opened() {
    let rebuilt = 63_119.665_576_098_4 - PI * 12.19997 * 12.19997 * 32.0;
    let saved = rebuilt + 100.538_815_264_2;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boss-round-beside-bore-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Boss came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), rebuilt) < 1e-9, "rebuilt: {} against {rebuilt}", volume(&mut s));
}

/// T-7253: `fillet-run-out-onto-cone-frusta-0.67.1.sc` is the reporter's design (a public test
/// case) saved by SolidCraft 0.67.1: two frusta 30 mm apart, radius 10 at the base, narrowing at
/// 5 degrees, joined by a stadium 10 high round them, and the slab's top edge on the -Y side
/// rounded 3, out onto both frusta. 0.67.1 capped each end of the round with a 3-edged spline
/// face lying on the frustum's cone (13 faces in the kernel, 2 of them splines). This build caps
/// it on the cone itself, where it joins the cone face beside it (the blend family's pending
/// result version, `blend-end-patch-on-its-cone.txt`): 11 faces, none a spline, the same solid
/// (the volume is the same to the rounding). Opened, the design is shown as saved, and the rebuild
/// is proved the same solid (decision 97: the saved spline caps lie on the cones, and the edges of
/// the two bodies within the 4e-5 mm the saved ones record), so it is shown with nothing said.
///
/// Test change (D97): the open said it came out differently and kept the saved body, for the caps
/// alone. A cone cut into a cone and a spline cap on it is the same wall, so nothing differs.
#[test]
fn a_round_run_out_onto_cone_frusta_saved_by_0_67_1_opens_rebuilt_on_the_cones() {
    let saved_volume = 13320.657255463751;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-run-out-onto-cone-frusta-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert_eq!(other_faces(&mut opened), (2, 13), "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same solid: {said:?}");
    assert_eq!(other_faces(&mut opened), (0, 11), "rebuilt on the cones");
    assert!(rel(volume(&mut opened), saved_volume) < 1e-12, "the same solid: {}", volume(&mut opened));
}

/// `variable-round-slight-law-corner-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI
/// (`solidcraft-cli run --save`) from the 60 x 40 x 25 box at (-30, -20, 0) with its edge at
/// (-30, 0, 25) rounded 1.5 -> 2.31 -> 3 from (-30, -20, 25), the radius's corner at the middle
/// (`smooth: false`). 0.69.0 built the round smoothly across that corner as one face, 59953.89382
/// mm³ and 7 faces (its CLI measured both when saving the fixture). This build splits the round
/// there (the blend family's pending result version, `blend-slight-law-corner.txt`): the balls'
/// 59953.78539 mm³ with 8 faces. Opened, the design is shown as saved, the rebuild says the body
/// came out differently and keeps it, and Undo shows it rebuilt.
///
/// Test change (scx port, r45): the record holds the round as the balls' surface with its radius law,
/// 1.5 -> 2.31 -> 3 with the corner in it, and scx measures that surface, so the saved body has the balls'
/// volume at once and not 0.69.0's number. That volume, worked out from the sizes alone: at a place `s0`
/// along the edge and `x` in from the side, the round lies under the top by the least over `s` of
/// `r(s) - √(r(s)² - (x - r(s))² - (s - s0)²)`; that depth integrated over `x` and `s0` and taken from
/// 60000 leaves 59953.784954 mm³. scx cannot decide whether the faces turn across one of the edges, so the
/// message says "could not be verified" for "came out differently" (D97), and still gives both face counts.
#[test]
fn a_variable_round_with_a_slight_law_corner_saved_by_0_69_0_is_rebuilt_split_there() {
    let measured = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        (body["volume_mm3"].as_f64().unwrap(), body["kernel"]["faces"].as_u64().unwrap())
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-slight-law-corner-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let (saved, faces) = measured(&mut opened);
    let slack = volume_slack(&mut opened);
    assert!((saved - 59953.784954).abs() < slack && faces == 7, "shown as saved at first: {saved} with {faces} faces");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("could not be verified against the saved body") && said.contains("7 faces saved, 8 rebuilt"), "{said}");
    let (kept, faces) = measured(&mut opened);
    assert!((kept - saved).abs() < 1e-9 && faces == 7, "kept as saved: {kept} with {faces} faces");
    run(&mut opened, "edit.undo", json!({}));
    let (rebuilt, faces) = measured(&mut opened);
    assert!((rebuilt - 59953.78539).abs() <= 2e-3 && faces == 8, "rebuilt split at the corner: {rebuilt} with {faces} faces");
}

/// The two rows of #36213's review that 0.69.0 builds and whose split at a slight corner in the
/// law fails at the first tolerance, as the app runs them: the 60 x 40 x 25 box at (-30, -20, 0)
/// with its edge at (-30, 0, 25) rounded from (-30, -20, 25).
///
/// 1.5 -> 1.94916 -> 3 with the corner at 0.3 (a dip 0.00084 below the straight line) is split on
/// the blend's second try, at a looser tolerance: one closed body of 8 faces with the balls'
/// volume, 59954.97001 mm³ (derived at the same row in `solidcore-ops`, `tests/blend.rs`; 0.69.0
/// built it smoothly across the corner, 59954.96871).
///
/// 1.5 -> 2.99854 -> 3 at 0.999 (0.04 mm from the edge's end, where a face of the split round lies
/// on no piece) is built as before, smoothly across the corner: 7 faces with the volume the 0.69.0
/// release CLI gives, 59954.96849 mm³ (the balls' is 59954.95365). It is tested here and not in
/// `solidcore-ops`: there the call on a plain box refuses it on the build before the law's corners
/// were read as well.
///
/// Test change (r45): the first row has 9 faces. The law dips, so its corner turns outward along the
/// round: the box's 6, the round's two sides, and between them the ball that stands at the corner, as in
/// the shelled design below. The second row is left as it was: scx refuses it.
#[test]
fn a_variable_round_is_split_at_a_slight_law_corner_or_built_as_0_69_0_built_it() {
    for (at, middle, want, want_faces) in [(0.3, 1.94916, 59954.97001, 9), (0.999, 2.99854, 59954.96849, 7)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "corner": [-30, -20, 0], "operation": "new", "body_name": "Part"}));
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[-30, 0, 25]], "radius": 1.5, "type": "variable", "radius2": 3, "start": [-30, -20, 25], "mid": [[at, middle]], "smooth": false}),
        );
        let m = run(&mut s, "inspect.measure", json!({}));
        let body = &m["bodies"][0];
        let (got, faces) = (body["volume_mm3"].as_f64().unwrap(), body["kernel"]["faces"].as_u64().unwrap());
        assert_eq!(body["closed"], json!(true), "{middle} at {at}");
        assert!((got - want).abs() <= 1e-4 && faces == want_faces, "{middle} at {at}: {got} with {faces} faces, want {want} with {want_faces}");
    }
}

/// `variable-round-dip-shelled-0.70.0.sc`, saved by SolidCraft 0.70.0: the same box with its edge
/// rounded from 2 to 2, 1.998 at 0.95, then shelled 1 mm open at the bottom. 0.70.0 smoothed the
/// dip over, 0.0152 mm³ off. Split at it, the shell met the ball's face between the round's two
/// sides and was refused. It builds with the balls' volume, 7077.83597 mm³ (derived at the same
/// row in `solidcore-ops`, `tests/blend.rs`).
///
/// Test change (scx port, r45): the record holds the round with its dip, and scx measures it so. The
/// saved body thus has the balls' volume within the design tolerance at once, not 0.70.0's number.
#[test]
fn a_shell_over_a_slight_dip_saved_by_0_70_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-dip-shelled-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let saved = volume(&mut s);
    let slack = volume_slack(&mut s);
    assert!((saved - 7077.83597).abs() < slack, "as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 7077.83597).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// solidcraft#36213: a box with an edge rounded at a dip in the radius that stands exactly on the
/// hollow's end wall (38.67 = 40 - 1.33 and so on), then shelled. The wall cuts a sliver off the
/// ball's zone at the dip; the sliver was kept as the hollow and the part came back solid, without
/// a message. Each is hollow (a box's hollow is over half of the part here) or refused.
#[test]
fn a_shell_with_a_dip_on_the_hollows_end_wall_is_not_left_solid() {
    type Row<'a> = ([f64; 3], &'a [(f64, f64)], [f64; 2], f64, bool);
    let rows: [Row; 7] = [
        // (the first dip's end is left out with the wall: solidcraft#38694)
        ([60.0, 40.0, 25.0], &[(0.232, 1.9949), (38.841, 1.9756)], [2.0, 1.98], 1.159, false),
        ([60.0, 40.0, 25.0], &[(38.67, 1.99)], [2.0, 2.0], 1.33, false),
        ([60.0, 40.0, 25.0], &[(2.83, 2.995), (37.17, 2.98)], [3.0, 3.0], 2.83, false),
        ([60.0, 40.0, 25.0], &[(2.29, 2.946), (37.71, 2.914)], [3.0, 2.93], 2.29, true),
        ([30.0, 80.0, 20.0], &[(2.383, 1.98), (78.73, 1.98)], [2.0, 2.0], 1.27, true),
        ([30.0, 80.0, 20.0], &[(77.62, 2.98)], [3.0, 3.0], 2.38, false),
        ([24.0, 15.0, 18.0], &[(1.1, 1.9661)], [2.0, 1.81], 1.1, true),
    ];
    for ([x, y, z], dips, [first, last], wall, open) in rows {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": x, "width": y, "height": z, "corner": [0, 0, 0], "operation": "new", "body_name": "Part"}));
        let mid: Vec<_> = dips.iter().map(|&(at, radius)| json!([at / y, radius])).collect();
        run(
            &mut s,
            "solid.fillet",
            json!({"edges": [[0, y / 2.0, z]], "radius": first, "type": "variable", "radius2": last, "start": [0, 0, z], "mid": mid, "smooth": false}),
        );
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        let part = volume(&mut s);
        let faces = if open { json!([[x * 0.4, y / 2.0, 0]]) } else { json!([]) };
        if s.execute("solid.shell", &json!({"body": "Part", "faces": faces, "thickness": wall})).is_ok() {
            let left = volume(&mut s);
            assert!(left < 0.5 * part, "{dips:?}, wall {wall}: left solid, {left} of {part}");
        }
    }
}

/// `variable-round-end-in-wall-start-0.70.0.sc`, saved by SolidCraft 0.70.0: a 60 x 40 x 25 box
/// with an edge rounded from 2 to 2, 1.994 at 0.04, then a closed shell of 1.795 mm. 0.70.0
/// smoothed the dip over (15992.28765 mm³). Split at it, the round's first piece, 1.6 mm long,
/// lies wholly in the end wall and the shell was refused. It builds with the balls' volume,
/// 15992.34085 mm³ (derived at the same row in `solidcore-ops`, `tests/blend.rs`).
#[test]
fn a_shell_whose_end_wall_holds_a_rounds_first_piece_saved_by_0_70_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-end-in-wall-start-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let saved = volume(&mut s);
    assert!((saved - 15992.28765).abs() < 1e-4, "as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(said.contains("came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 15992.34085).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// solidcraft#40687: a block of 24 x 15 x 18 with an edge rounded 1.5 mm, 1.52 mm at 1.305009 along it,
/// then closed and hollowed by 1.305 mm. The hollow's end wall stands 0.000009 mm from that corner of the
/// radius. The merge kept only a sliver of two faces as the hollow, and the part came back solid,
/// without a message. The hollow is 21.39 x 12.39 x 15.39 mm less its rounded edge, so the part is
/// 2394.083 mm³, or the shell is refused.
#[test]
fn a_shell_with_a_bulge_beside_the_hollows_end_wall_is_not_left_solid() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 24, "width": 15, "height": 18, "corner": [0, 0, 0], "operation": "new", "body_name": "Part"}));
    run(
        &mut s,
        "solid.fillet",
        json!({"edges": [[0, 7.5, 18]], "radius": 1.5, "type": "variable", "radius2": 1.5, "start": [0, 0, 18], "mid": [[1.305_009 / 15.0, 1.52]], "smooth": false}),
    );
    if s.execute("solid.shell", &json!({"body": "Part", "faces": [], "thickness": 1.305})).is_ok() {
        let got = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        assert!((got - 2394.083).abs() < 1e-2, "{got}");
    }
}

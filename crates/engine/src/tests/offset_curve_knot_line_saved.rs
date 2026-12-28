//! Offset Curve along a face and Inset Surface in a design saved by 0.75.0: a geodesic that starts a
//! rounding off a knot line of the face (#37096) stays as that release made it, and a new one is right.

use super::*;

const TURN: f64 = 20.0;

/// The wires of the sketch `Off`, in their order: points spread along each.
fn offsets(s: &Session) -> Vec<Vec<[f64; 3]>> {
    use solidcraft_kernel::api::eval::CurveEval as _;
    let id = s.doc.features.iter().find(|f| f.name == "Off").unwrap().id;
    let st = s.model.state();
    let points = |w: &solidcraft_sketch::Wire| {
        let piece = &w.exact[0];
        let curve = solidcraft_kernel::record_curve(&piece.curve).unwrap();
        let [a, b] = piece.interval;
        (0..=64).map(|k| curve.point(a + (b - a) * f64::from(k) / 64.0).unwrap()).map(|p| [p.x, p.y, p.z]).collect()
    };
    st.sketch(id).unwrap().sketch.wires.iter().map(points).collect()
}

/// How far the end of `wire` at z = 30 lies from `at`.
fn end_from(wire: &[[f64; 3]], at: [f64; 2]) -> f64 {
    let end = wire.iter().find(|p| (p[2] - 30.0).abs() < 1e-6).expect("an end at z = 30");
    (end[0] - at[0]).det_hypot(end[1] - at[1])
}

/// The line 9 or 12 along the wall from the marked one, which stands at 120 degrees: unrolled the
/// wall is flat, so it stands `distance / 20` farther round.
fn right(distance: f64) -> [f64; 2] {
    let angle = 120f64.to_radians() + distance / TURN;
    [TURN * angle.det_cos(), TURN * angle.det_sin()]
}

/// `offset-curve-knot-line-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`): a wall
/// of radius 20 about z, lofted through five arcs of 160 degrees at z = 0, 10, 20, 30 and 40; the
/// line `Mark` up it from z = 10 to 30; in the sketch `Off` its offset 9 along the wall; and the wall
/// inset 3. The geodesic from the line's upper end runs along a knot line of the loft from a rounding
/// off it, and 0.75.0 ended it 0.00096 off, within the curve's tolerance of 0.01 (edited to 12,
/// 0.00085 off): how far its point lies from [`right`] round the wall.
///
/// Opened, rebuilt, edited and undone the curve ends where 0.75.0 has it for the same edit (the
/// points are its own), and so does the inset, whose area is `(20 a - 2 d)(40 - 2 d)`, a the 160 degrees.
/// The same curve added new to the same sketch is right all along ([`right`]) and changes nothing of
/// the old one beside it.
#[test]
fn a_curve_offset_by_0_75_0_stays_and_a_new_one_beside_it_is_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-curve-knot-line-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (nine, twelve) = ([-16.538834708947373, 11.245752374568694], [-18.033619548521774, 8.648038273456754]);
    let inset = |d: f64| (TURN * 160f64.to_radians() - 2.0 * d) * (40.0 - 2.0 * d);
    let area = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Wall"]}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let is = |s: &mut Session, what: &str, end: [f64; 2], d: f64| {
        let made = offsets(s);
        assert_eq!(made.len(), 1, "{what}");
        assert!(end_from(&made[0], end) < 1e-8, "{what}: {:?}, not {end:?}", made[0].last());
        let got = area(s);
        assert!((got - inset(d)).abs() < 1e-6, "{what}: the inset is {got}, not {}", inset(d));
    };
    is(&mut s, "as saved", nine, 3.0);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    is(&mut s, "rebuilt", nine, 3.0);

    run(&mut s, "timeline.edit", json!({"feature": "Inset", "set": {"distance": 4}}));
    is(&mut s, "inset 4", nine, 4.0);
    run(&mut s, "edit.undo", json!({}));

    // on the wall beside the line, 5 round from it
    let face = [-13.974286491331785, 14.308015832329161, 20.0];
    let call = |distance: f64| json!({"face": face, "body": "Wall", "from": {"sketch": "Mark", "curve": "l1"}, "distance": distance});
    for (distance, end, off) in [(12.0, twelve, 0.000853055211), (9.0, nine, 0.000959687076)] {
        let mut edit = call(distance);
        edit["link"] = json!("j1");
        run(&mut s, "sketch.edit", json!({"sketch": "Off"}));
        run(&mut s, "surface.offset_curve", edit);
        run(&mut s, "sketch.finish", json!({}));
        is(&mut s, &format!("offset {distance}"), end, 3.0);
        let ends_off = end_from(&offsets(&s)[0], right(distance));
        assert!((ends_off - off).abs() < 1e-8, "offset {distance}: {ends_off} off the line it should be on, not 0.75.0's {off}");
    }
    let saved = |s: &Session| serde_json::to_string(&s.doc.features.iter().find(|f| f.name == "Off").unwrap().kind).unwrap();
    assert!(!saved(&s).contains("meets_knots"), "edited, it is still one of 0.75.0's");

    run(&mut s, "sketch.edit", json!({"sketch": "Off"}));
    let reply = run(&mut s, "surface.offset_curve", call(9.0));
    run(&mut s, "sketch.finish", json!({}));
    assert!(reply["deviation"].as_f64().unwrap() < 1e-6, "{reply}");
    let made = offsets(&s);
    assert_eq!(made.len(), 2);
    assert!(end_from(&made[0], nine) < 1e-8, "the old one beside a new one");
    let at = right(9.0);
    assert!(made[1].iter().all(|p| (p[0] - at[0]).det_hypot(p[1] - at[1]) < 1e-6), "{:?}", made[1]);
    assert_eq!(saved(&s).matches("meets_knots").count(), 1);
}

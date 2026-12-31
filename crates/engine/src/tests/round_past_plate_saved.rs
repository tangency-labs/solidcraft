use super::*;

/// #34106's plate: 60 x 40 x 1.1 (Plate), its four upright corners rounded 8, and its front top
/// edge alone rounded `r`, more than the plate is thick (Front).
fn plate_rounded(s: &mut Session, r: f64) {
    run(s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 1.1, "body_name": "Plate"}));
    run(s, "solid.fillet", json!({"edges": [[-30, -20, 0.55], [30, -20, 0.55], [30, 20, 0.55], [-30, 20, 0.55]], "radius": 8}));
    run(s, "solid.fillet", json!({"edges": [[0, -20, 1.1]], "radius": r, "tangent_chain": false, "name": "Front"}));
}

/// Half a disc of radius 25 and height 10 about (100, 0), y >= 0 (Disc), its top rim chamfered 1,
/// and the upright edge at (125, 0), where the flat side meets the round one, chamfered 2, past
/// the rim's chamfer.
fn split_disc_chamfered(s: &mut Session) {
    run(s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 25, "height": 10, "body_name": "Disc"}));
    run(s, "solid.chamfer", json!({"edges": [[100, 25, 10]], "distance": 1}));
    let half = json!({"corner": [70, -30, -1], "length": 60, "width": 30, "height": 12, "operation": "cut", "targets": ["Disc"]});
    run(s, "solid.box", half);
    run(s, "solid.chamfer", json!({"edges": [[125, 0, 4.5]], "distance": 2}));
}

/// The plate's volume with its front edge rounded `r`: `1.1 (2400 - (4 - pi) 64)` less what the
/// round takes. Its axis is `r` behind the front and `r` below the top. At the turn `a` of its arc,
/// from `asin((r - 1.1) / r)` at the bottom to `pi / 2` at the top, it leaves the plate behind
/// y = -20 + d, `d = r (1 - cos a)`, over a height of `r cos a da`. The plate in front of that is
/// 44 wide between the corners, and `depth(d)` in each corner's quarter disc of radius 8. Summed
/// by Simpson's rule.
fn plate_left(r: f64) -> f64 {
    let quarter = |u: f64| 0.5 * (u * (64.0 - u * u).max(0.0).sqrt() + 64.0 * (u / 8.0).det_asin());
    let depth = |d: f64| quarter(d - 8.0) - quarter(-8.0);
    let taken = |a: f64| {
        let d = r * (1.0 - a.det_cos());
        (44.0 * d + 2.0 * depth(d)) * r * a.det_cos()
    };
    let (from, n) = (((r - 1.1) / r).det_asin(), 4000);
    let step = (PI / 2.0 - from) / f64::from(n);
    let inner: f64 = (1..n).map(|i| if i % 2 == 0 { 2.0 } else { 4.0 } * taken(from + f64::from(i) * step)).sum();
    1.1 * (2400.0 - (4.0 - PI) * 64.0) - (taken(from) + inner + taken(PI / 2.0)) * step / 3.0
}

/// The half disc's volume: `pi 25^2 10 / 2`, less the rim's chamfer, half the ring of the triangle
/// of legs 1 whose centroid is at the radius `25 - 1/3`, less the chamfer of the upright edge,
/// 19.4128554116, the closed form of `a_split_disc_edge_blend_runs_past_the_rim_cones_at_its_ends`
/// (solidcore-ops tests/blend.rs).
fn disc_left() -> f64 {
    PI * 3125.0 - PI * 0.5 * (25.0 - 1.0 / 3.0) - 19.412_855_411_6
}

fn body_volume(s: &mut Session, body: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// #34106: SolidCraft 0.69.0 saved `round-past-plate-and-split-disc-0.69.0.sc` from the plate
/// rounded 2 and the half disc above. Both blends run past their edge's end, where this build
/// carries on the end face from that end's corners alone (the blend family's pending result
/// version, `blend-open-end-continuation-local-corners.txt`), so both are rebuilt once on open.
/// 0.69.0 built them right, and the rebuild gives the same bodies: nothing is said and nothing is
/// left unsaved.
#[test]
fn blends_past_their_edges_ends_saved_by_0_69_0_reopen_as_saved() {
    let near = |s: &mut Session, what: &str| {
        for (body, want) in [("Plate", plate_left(2.0)), ("Disc", disc_left())] {
            let got = body_volume(s, body);
            assert!((got - want).abs() < 1e-8, "{body} {what}: {got} against {want}");
        }
    };
    let mut fresh = Session::default();
    plate_rounded(&mut fresh, 2.0);
    split_disc_chamfered(&mut fresh);
    near(&mut fresh, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-past-plate-and-split-disc-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(&mut opened, "as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same bodies: {said:?}");
    near(&mut opened, "rebuilt");
}

/// #34106: 0.69.0 refused that plate's front edge at 1.2 ("it builds at a radius of 1.099"), and
/// saved `round-past-plate-refused-0.69.0.sc` with the round failed and the plate's edge sharp.
/// This build makes the round, so opened, the plate is shown as saved first; once rebuilt it says
/// Front failed when saved and Plate is shown as rebuilt (rounded), and Undo brings back the sharp
/// saved plate.
#[test]
fn a_round_past_a_plate_refused_by_0_69_0_builds_when_opened() {
    let sharp = 1.1 * (2400.0 - (4.0 - PI) * 64.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-past-plate-refused-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = body_volume(&mut opened, "Plate");
    assert!((saved - sharp).abs() < 1e-8, "as 0.69.0 saved it: {saved} against {sharp}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(
        said.contains("Front failed when this design was saved") && said.contains("Plate is shown as rebuilt") && said.contains("Undo"),
        "{said}"
    );
    let (rebuilt, want) = (body_volume(&mut opened, "Plate"), plate_left(1.2));
    assert!((rebuilt - want).abs() < 1e-8, "shown as rebuilt: {rebuilt} against {want}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    run(&mut opened, "edit.undo", json!({}));
    let kept = body_volume(&mut opened, "Plate");
    assert!((kept - sharp).abs() < 1e-8, "Undo back to saved: {kept} against {sharp}");
}

use super::*;

/// The underside of a plate moved out by 1.017 with Offset Face. The plate is 51.22 x 41.36 x 11.93
/// with its upright edges rounded at 10.46; a boss of radius 2.56 stands on it near one of those
/// corners, and the round of 2.421 at the boss's foot runs past the corner's edge. 0.70.0 builds
/// this move. It was refused while coincident faces dropped the margin their cover is given where
/// that margin runs into a fold of the surface (#35230).
///
/// The underside is flat and the plate's walls stand square on it, so the move adds the plate's
/// outline times the distance, whatever the round above looks like: 2024.539479 x 1.017.
#[test]
fn a_plates_underside_moves_out_below_a_round_that_runs_past_its_corner() {
    let (length, width, corner, out) = (51.22, 41.36, 10.46, 1.017);
    let (x, y) = (length / 2.0, width / 2.0);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-x, -y, 0], "length": length, "width": width, "height": 11.93, "body_name": "P"}));
    let uprights = [[x, y, 5.965], [x, -y, 5.965], [-x, y, 5.965], [-x, -y, 5.965]];
    run(&mut s, "solid.fillet", json!({"edges": uprights, "body": "P", "radius": corner}));
    let boss = json!({"base": [19.928, -14.998, 11.93], "axis": [0, 0, 1], "radius": 2.56, "height": 13.31, "operation": "new", "body_name": "B"});
    run(&mut s, "solid.cylinder", boss);
    run(&mut s, "solid.combine", json!({"target": "P", "tools": ["B"], "operation": "join"}));
    run(&mut s, "solid.fillet", json!({"edges": [[17.368, -14.998, 11.93]], "body": "P", "radius": 2.421}));
    let before = volume(&mut s);
    run(&mut s, "solid.offset_face", json!({"faces": [[0, 0, 0]], "body": "P", "distance": out}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let added = volume(&mut s) - before;
    let want = (length * width - (4.0 - PI) * corner * corner) * out;
    assert!(rel(added, want) < 1e-7, "{added} against {want}");
}

use super::*;

/// #38843: a plate 14.287 thick whose side is a row of arcs, with a bore of radius 6 cut into it.
/// The top edge of the second arc is rounded. Past the corner at x = 8 the first arc bows in under
/// that round, 0.290348 at its deepest, so a round of more than that is left standing there by
/// `r - sqrt(r² - (r - 0.290348)²)`: 0.00013 high at 0.299 and 0.00035 at 0.305. `main` refused
/// 0.291 to 0.305 and built 0.306, where it is 0.00040. (Up to 0.298 it is under 0.0001, about what
/// the kernel can tell apart, and stays refused.)
///
/// By hand: the plate's outline is the trapezia under the arcs' chords with the arcs' segments, less
/// the bore's part inside, 334.011474793766, so it holds 4772.02194037854. At depth `u` behind the
/// second arc, radius 12.754853, the round takes the height `r - sqrt(r² - (r - u)²)`. That is
/// integrated over the round's band: from the deepest point of the first arc and from outside that
/// arc on the left, to the third arc carried on over the second on the right.
#[test]
fn a_round_that_just_passes_the_wall_beside_it_is_built() {
    for (radius, takes) in [(0.299, 0.158_888_187_543), (0.3, 0.159_960_165_910), (0.305, 0.165_375_538_090), (0.306, 0.166_469_720_567)] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        let arcs = [
            ([0.0, 10.281], [4.0, 9.408780034845535], [8.0, 10.559]),
            ([8.0, 10.559], [12.0, 10.69181058882954], [16.0, 9.504]),
            ([16.0, 9.504], [20.0, 10.545575894666143], [24.0, 12.775]),
            ([24.0, 12.775], [28.0, 9.26511928456935], [32.0, 7.713]),
            ([32.0, 7.713], [36.0, 9.638950785245214], [40.0, 10.269]),
        ];
        for (start, through, end) in arcs {
            run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
        }
        run(&mut s, "sketch.line", json!({"points": [[40, 10.269], [40, 0], [0, 0], [0, 10.281]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 14.287, "operation": "new", "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [22, 10, -1], "axis": [0, 0, 1], "radius": 6, "height": 16.287, "body_name": "T"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["T"], "operation": "cut"}));
        assert!(rel(volume(&mut s), 4_772.021_940_378_54) < 1e-9, "the plate: {}", volume(&mut s));
        let edge = [10.522668970961242, 10.226323029454486, 14.287];
        run(&mut s, "solid.fillet", json!({"body": "A", "edges": [edge], "radius": radius}));
        let got = volume(&mut s);
        let want = 4_772.021_940_378_54 - takes;
        assert!((got - want).abs() < 1e-6, "radius {radius}: {got}, not {want}");
    }
}

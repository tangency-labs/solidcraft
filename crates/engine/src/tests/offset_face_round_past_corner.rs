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

/// The dip in the front round splits both rails and puts a spherical patch between two
/// spline arcs sharing their ends. On the app's box the offset lost that patch while
/// lifting its UV loop, before either arc could be paired with its copy (#40434).
#[cfg(feature = "solidcore")]
#[test]
fn moving_the_back_wall_keeps_the_variable_rounds_sphere_and_both_arcs() {
    use solidcraft_kernel::api::record::brep::{Curve, Loop, Surface};

    let corner = |body: &solidcraft_kernel::Body| {
        assert!(body.is_manifold_solid().unwrap());
        let record = body.record();
        // Six planes, two spans of the round and their ball. The split rails add two
        // vertices and two edges to an ordinary round (7/15/10), the arcs two more edges.
        assert_eq!((record.faces.len(), record.edges.len(), record.vertices.len()), (9, 19, 12));
        let mut balls = record.faces.iter().filter_map(|f| match f.surface {
            Surface::BallPatch { center, radius } => Some((f, center, radius)),
            _ => None,
        });
        let (ball, [x, y, z], r) = balls.next().expect("the ball at the middle radius");
        assert!(balls.next().is_none());
        assert!((r - 4.641).abs() < 1e-6 && (x - 13.935).abs() < 1e-6);
        assert!((y - r).abs() < 1e-6 && (z - (21.36 - r)).abs() < 1e-6);
        let [Loop::Edges { edges }] = ball.loops.as_slice() else { panic!("one loop on the ball") };
        let [a, b] = edges.as_slice() else { panic!("two arcs on the ball") };
        let [v, w] = record.edges[a.edge as usize].vertices;
        assert_ne!(v, w);
        let ends = record.edges[b.edge as usize].vertices;
        assert!(ends == [v, w] || ends == [w, v]);
        let arcs = [a, b].map(|u| {
            let edge = &record.edges[u.edge as usize];
            assert!(matches!(edge.parameters(), Curve::Spline { .. } | Curve::RationalSpline { .. }));
            (edge.parameters().clone(), edge.interval, u.pcurve.clone(), u.forward)
        });
        assert_ne!(arcs[0].0, arcs[1].0);
        ((ball.surface.clone(), ball.nurbs.clone()), arcs)
    };

    // Follow the design's setting as the CLI does, through the extruded box and the
    // ordered copy the adapter gives Offset Face.
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
        run(
            &mut s,
            "solid.box",
            json!({"corner": [0, 0, 0], "length": 27.87, "width": 29.02, "height": 21.36, "operation": "new", "body_name": "P"}),
        );
        run(
            &mut s,
            "solid.fillet",
            json!({
                "edges": [[13.935, 0, 21.36]], "type": "variable", "radius": 3.78, "radius2": 5.55,
                "start": [0.1, 0, 21.36], "body": "P", "tangent_chain": false, "mid": [[0.5, 4.641]]
            }),
        );
        let input = s.model.state();
        run(&mut s, "solid.offset_face", json!({"faces": [[16.722, 29.02, 8.544]], "distance": 0.2, "body": "P"}));
        let got = volume(&mut s);
        let before = &input.body("P").unwrap().body;
        // A loop can start on either arc. Each must keep its own UV trim and interval.
        let (sphere, arcs) = corner(before);
        let (kept_sphere, kept_arcs) = corner(&s.model.state().body("P").unwrap().body);
        assert_eq!(kept_sphere, sphere);
        assert!(arcs.iter().all(|arc| kept_arcs.contains(arc)));
        // The front cut is stationary. Only the full rectangular slab at the back is added.
        let want = solidcraft_kernel::measure(before).unwrap().volume + 27.87 * 21.36 * 0.2;
        assert!(rel(got, want) <= 1e-8, "volume {got}, want {want}");
    });
}

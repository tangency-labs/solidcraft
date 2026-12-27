use super::*;
use solidcraft_derive::json;
use std::f64::consts::PI;

/// The design with the imported block of `file` as `A` and a ball `B`, its centre in one of the
/// block's faces.
fn block_and_ball(file: &str, centre: [f64; 3], radius: f64) -> Session {
    let step = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": step}));
    let name = s.model.state().bodies[0].name.clone();
    if name != "A" {
        run(&mut s, "body.rename", json!({"body": name, "name": "A"}));
    }
    run(&mut s, "solid.sphere", json!({"center": centre, "radius": radius, "operation": "new", "body_name": "B"}));
    s
}

/// The volume of the one body that `op` of the block and the ball leaves.
fn combined(s: &mut Session, op: &str) -> f64 {
    run(s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": op}));
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{op}: {m}");
    bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// The cap of height `h` of a ball of radius `r`.
fn cap(r: f64, h: f64) -> f64 {
    PI * h * h * (3.0 * r - h) / 3.0
}

/// An imported block whose edges bow up to 0.02 mm off their straight lines, and a ball centred in
/// its face y = 28.3672, so that the ball's seam runs in that face and over two of its edges. Half
/// the ball lies in the block, less the halves of the two caps past x = 0 and z = 56.7392. 0.71.0
/// refused both: the vertex where the seam meets the edge is moved off the edge, onto the seam. Now a
/// refused one is tried again with the vertex left on the edge.
#[test]
fn a_ball_with_its_seam_over_a_bowed_edge_is_cut_and_intersected() {
    let ([x, y, z], centre, r) = ([52.1664, 28.3672, 56.7392], [18.249822003604955, 28.3672, 45.07997488788512], 18.8868);
    let common = 2.0 / 3.0 * PI * r * r * r - cap(r, r - centre[0]) / 2.0 - cap(r, r - (z - centre[2])) / 2.0;
    for (op, want) in [("intersect", common), ("cut", x * y * z - common)] {
        let got = combined(&mut block_and_ball("block-bowed-edges-ball-over-two-edges.step", centre, r), op);
        assert!((got - want).abs() < 1e-5, "{op}: {got}, by formula {want}");
    }
}

/// An imported block whose edges bow up to 0.05 mm off their straight lines, cut by a ball whose centre
/// lies in the face y = 0 and that reaches over the block on three sides and grazes the fourth, x = 0.
/// Two crossings lie close together there, so the cut is held against points of the two bodies. One
/// of them lies on a bowed edge 0.07 mm inside the ball: the loose end of the edge that stays covers
/// it, and no wall does (#39348).
#[test]
fn a_ball_that_grazes_a_block_with_bowed_edges_is_cut() {
    let ([x, y, z], centre, r) = ([32.4279, 19.3658, 12.4577], [18.69869479721199, 0.0, 3.4801], 18.6989_f64);
    // half a disc for every height, less its part past the block's end
    let slice = |h: f64| {
        let (q, d) = ((r * r - solidcraft_math::det::powi(h - centre[2], 2)).sqrt(), x - centre[0]);
        let past = if q > d { (q * q * solidcraft_math::det::acos(d / q) - d * (q * q - d * d).sqrt()) / 2.0 } else { 0.0 };
        PI * q * q / 2.0 - past
    };
    let n = 4000;
    let common = (0..n).map(|i| slice(z * (f64::from(i) + 0.5) / f64::from(n))).sum::<f64>() * z / f64::from(n);
    let got = combined(&mut block_and_ball("block-bowed-edges-ball-grazes-a-side.step", centre, r), "cut");
    assert!((got - (x * y * z - common)).abs() < 1e-3, "{got}, by formula {}", x * y * z - common);
}

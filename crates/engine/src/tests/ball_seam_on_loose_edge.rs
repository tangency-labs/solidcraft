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

/// The same with edges bowed up to 0.0363 mm and the ball over one edge, joined: the block, the half
/// of the ball outside its face y = 0 and half the cap past x = 11.7234. 0.71.0 refused it.
#[test]
fn a_ball_with_its_seam_over_a_bowed_edge_is_joined() {
    let ([x, y, z], centre, r) = ([11.7234, 38.9354, 55.6833], [11.30123420655395, 0.0, 33.82316926463002], 7.5906);
    let want = x * y * z + 2.0 / 3.0 * PI * r * r * r + cap(r, r - (x - centre[0])) / 2.0;
    let got = combined(&mut block_and_ball("block-bowed-edges-ball-over-one-edge.step", centre, r), "join");
    assert!((got - want).abs() < 1e-5, "{got}, by formula {want}");
}

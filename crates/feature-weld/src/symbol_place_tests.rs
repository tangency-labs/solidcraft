use super::*;

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn the_frame_runs_along_the_joint_toward_the_side_and_across() {
    let run = [[0.0, 0.0, 0.0], [40.0, 0.0, 0.0]];
    let side = unit_side([0.0, 3.0, 4.0]).unwrap();
    assert!(near(side, [0.0, 0.6, 0.8]));
    let [u, s, w] = frame(run, side);
    assert!(near(u, [1.0, 0.0, 0.0]) && near(s, side) && near(w, [0.0, -0.8, 0.6]), "{u:?} {s:?} {w:?}");
    assert!(near(at(run, 0.25), [10.0, 0.0, 0.0]));
    assert!(near(elbow(run, side, [10.0, 0.0, 0.0], [1.0, 10.0, 0.0]), [11.0, 6.0, 8.0]));
    assert!(near(offset(run, side, [10.0, 0.0, 0.0], [11.0, 6.0, 8.0]).unwrap(), [1.0, 10.0, 0.0]));
    let (arrow, by) = ([10.0, -2.0, 5.0], [-3.0, 7.5, 12.0]);
    assert!(near(offset(run, side, arrow, elbow(run, side, arrow, by)).unwrap(), by));
    // A point takes a design axis square to its side.
    let [u, _, _] = frame([[1.0, 2.0, 3.0]; 2], [0.0, 0.0, 1.0]);
    assert!(u[2].abs() < 1e-12 && (length(u) - 1.0).abs() < 1e-12);
}

#[test]
fn far_out_runs_keep_their_ends_and_unusable_ones_are_told() {
    let far = [[-1e308, 0.0, 0.0], [1e308, 0.0, 0.0]];
    assert!(!finite_run(far), "the step between its ends overflows");
    let wide = [[-1e307, 5.0, 0.0], [1e307, 5.0, 0.0]];
    assert!(finite_run(wide));
    assert_eq!(at(wide, 0.0), wide[0]);
    assert_eq!(at(wide, 1.0), wide[1]);
    assert_eq!(unit_side([0.0; 3]), None);
    assert_eq!(unit_side([f64::NAN, 0.0, 1.0]), None);
    assert!(!finite_run([[f64::INFINITY, 0.0, 0.0], [0.0; 3]]));
}

//! Whether a Form keeps an offset from a body, and the raises that make it (`Body::form_clearance`,
//! `Body::form_raises`), on flat Forms whose distance from the body is plain. The first two tests
//! are main's, of solidcore's `form_clearance`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solidcraft_kernel::{Body, KernelError, Stop, box_solid, sphere};
use solidcraft_kernel_api::Vec3;
use solidcraft_kernel_services::form_pull::form_clearance::{Answer, FormCage, MAX_LOOKS, Want};

const WANT: Want = Want { offset: 1.0, tolerance: 0.005 };

/// 25 controls over x and y from 0 to 4, all at `z`: the surface is that flat square, its corners
/// rounded as a cage without sharp corners rounds them. Its edge there is a cubic B-spline whose
/// corner control is (0, 0) between (1, 0) and (0, 1), so it passes through ((0 + 0 + 1) / 6,
/// (1 + 0 + 0) / 6) = (1/6, 1/6), and that is its nearest point to the corner.
fn panel(z: f64) -> FormCage {
    FormCage {
        points: (0..5).flat_map(|y| (0..5).map(move |x| Vec3::new(f64::from(x), f64::from(y), z))).collect(),
        placement: (Vec3::ZERO, [Vec3::X, Vec3::Y, Vec3::Z]),
        faces: (0..4).flat_map(|y| (0..4).map(move |x| y * 5 + x)).map(|a| vec![a, a + 1, a + 6, a + 5]).collect(),
        edges: Vec::new(),
        vertices: Vec::new(),
    }
}

/// A block whose top is at z = 0 and whose side is at x = 15.
fn block() -> Body {
    box_solid(Vec3::new(-5.0, -5.0, -10.0), Vec3::new(15.0, 15.0, 0.0)).unwrap()
}

fn all() -> Vec<usize> {
    (0..16).collect()
}

#[test]
fn a_panel_over_a_box_is_kept_raised_and_stopped() {
    let body = block();
    let looks = &mut { MAX_LOOKS };
    let found = body.form_clearance(&panel(1.0), &all(), WANT, looks).unwrap();
    assert_eq!(found.answer, Answer::Kept);
    // the same panel standing beside the box, which ends at x = 15: its z runs along X
    let mut beside = panel(1.0);
    for (x, answer) in [(15.0, Answer::Kept), (14.9, Answer::Broken)] {
        beside.placement = (Vec3::new(x, 0.0, -8.0), [Vec3::Y, Vec3::Z, Vec3::X]);
        let found = body.form_clearance(&beside, &all(), WANT, looks).unwrap();
        assert_eq!(found.answer, answer, "{x}: {found:?}");
    }
    // a quarter lower, every control point may be lifted: by 0.25 mm each, no more
    let low = panel(0.75);
    let found = body.form_clearance(&low, &all(), WANT, looks).unwrap();
    assert_eq!(found.answer, Answer::Broken);
    assert!((found.least.unwrap().0 - 0.75).abs() < 1e-9, "{found:?}");
    let raises: Vec<_> = (0..25).map(|i| vec![(i, Vec3::Z)]).collect();
    let found = body.form_raises(&low, &all(), WANT, &raises, 5.0, looks).unwrap();
    assert!(found.enough, "{found:?}");
    assert!(found.raises.iter().all(|&r| r < 0.4), "{found:?}");
    assert_eq!(low.moved_faces(&[0]).unwrap(), [0, 1, 4, 5]);
    let stop = Stop::new();
    stop.stop();
    let stopped = stop.within(|| body.form_clearance(&low, &all(), WANT, looks));
    assert!(matches!(stopped, Err(KernelError::Stopped(_))), "{stopped:?}");
}

/// An edge creased once is the same edge from either end. Creased twice, the later entry would
/// decide whether it is sharp: refused, as a vertex creased twice, by every entry.
#[test]
fn a_cage_creased_twice_at_one_place_is_refused() {
    let body = block();
    let looks = &mut { MAX_LOOKS };
    let raises = [vec![(12, Vec3::Z)]];
    for ends in [[6, 7], [7, 6]] {
        let mut once = panel(1.5);
        once.edges = vec![(ends, 10.0)];
        once.vertices = vec![(12, 2.0)];
        assert_eq!(body.form_clearance(&once, &[5], WANT, looks).unwrap().answer, Answer::Kept);
        assert!(once.moved_faces(&[12]).is_ok());
    }
    let mut edge = panel(1.5);
    edge.edges = vec![([6, 7], 10.0), ([7, 6], 0.0)];
    let mut vertex = panel(1.5);
    vertex.vertices = vec![(12, 2.0), (12, 0.0)];
    for cage in [edge, vertex] {
        let clearance = body.form_clearance(&cage, &[5], WANT, looks);
        assert!(matches!(clearance, Err(KernelError::Invalid(_))), "{clearance:?}");
        let raised = body.form_raises(&cage, &[5], WANT, &raises, 5.0, looks);
        assert!(matches!(raised, Err(KernelError::Invalid(_))), "{raised:?}");
        assert!(cage.moved_faces(&[12]).is_err());
    }
}

/// A ball of radius 10 whose top is at (2, 2, 0), under the panel's middle: the panel is its height
/// from it there and farther everywhere else (at a corner, 2^½ (2 - 1/6) = 2.593 mm from the middle,
/// (2.593² + 11²)^½ - 10 = 1.301 mm for a height of 1). From inside, a panel through the ball's
/// centre is 10 deep there and at a corner, where it's the least deep, 10 - 2.593 = 7.407 mm.
#[test]
fn a_panel_over_and_in_a_ball_is_measured_to_its_round_face() {
    let looks = &mut { MAX_LOOKS };
    let ball = sphere(Vec3::new(2.0, 2.0, -10.0), 10.0).unwrap();
    assert_eq!(ball.form_clearance(&panel(1.0), &all(), WANT, looks).unwrap().answer, Answer::Kept);
    let low = ball.form_clearance(&panel(0.75), &all(), WANT, looks).unwrap();
    assert_eq!(low.answer, Answer::Broken);
    let (distance, at) = low.least.unwrap();
    // The least it found, within the tolerance of the least there is; so far the panel's point is
    // from the ball's centre line at the most: (10.755² - 10.75²)^½ = 0.328 mm.
    assert!((0.75 - 1e-9..0.75 + WANT.tolerance).contains(&distance), "{low:?}");
    assert!((at.x - 2.0) * (at.x - 2.0) + (at.y - 2.0) * (at.y - 2.0) < 0.328 * 0.328 && (at.z - 0.75).abs() < 1e-9, "{low:?}");
    for (deep, answer) in [(7.3, Answer::Kept), (7.5, Answer::Broken)] {
        let want = Want { offset: -deep, tolerance: 0.005 };
        let found = ball.form_clearance(&panel(-10.0), &all(), want, looks).unwrap();
        assert_eq!(found.answer, answer, "{deep}: {found:?}");
    }
}

//! Issue #29710: a modelled thread on a post narrower than twice the wall.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{Body, BoolOp, boolean, box_solid, cylinder, measure, shell, sweep_helix_radial};

/// The ISO external thread's groove for `major` diameter and `pitch`, from its root out past
/// the shaft, wound `turns` turns up z from `base` as the thread feature winds it.
fn groove(major: f64, pitch: f64, base: f64, turns: f64) -> Body {
    let h = pitch * 3f64.sqrt() / 2.0;
    let slope = 1.0 / 3f64.sqrt();
    let (root, out) = (major / 2.0 - 5.0 * h / 8.0, major / 2.0 + 0.05 * pitch);
    let (low, high) = (pitch / 8.0, (pitch / 4.0 + 2.0 * (out - root) * slope) / 2.0);
    let section = Loop2::polygon(&[Vec2::new(root, -low), Vec2::new(out, -high), Vec2::new(out, high), Vec2::new(root, low)]);
    let origin = Vec3::new(0.0, 0.0, base);
    let plane = Plane { origin, x: Vec3::Y, y: Vec3::Z };
    let region = Region2 { outer: section, holes: Vec::new() };
    sweep_helix_radial(&plane, &region, origin, Vec3::Z, pitch, turns, &[], true).unwrap()
}

/// A 12 mm post of 10 mm diameter on a 60 x 60 x 40 block, plain or with an M10x1.5 thread over
/// its whole height, shelled closed with a 9.6 mm wall. The post is narrower than two walls, so
/// it holds no cavity and the shell takes out the block's inset alone:
/// (60 - 2t)^2 (40 - 2t) = 40.8^2 * 20.8, six faces, whatever the post's own shape. The threaded
/// post was refused ("the wall is thicker than the face curves"): its roots, which meet the
/// flanks at concave edges, were left out of the feature, and the flank that runs out at the
/// foot was measured over its whole parameter rectangle, which goes on below the foot.
#[test]
fn a_threaded_post_narrower_than_two_walls_stays_solid() {
    let foots = [0.0_f64, 40.0, 350.0, 1000.0];
    std::thread::scope(|scope| {
        let handles: Vec<_> = foots
            .iter()
            .map(|&foot| std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn_scoped(scope, move || shells_round_the_post(foot)).unwrap())
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// The shell of the block and its post with the block's top face at z = `foot`. The result does
/// not depend on it: the post's outline, left on the cavity's ceiling, split that face in two
/// wherever the top face was not at z = 0.
fn shells_round_the_post(foot: f64) {
    let t = 9.6;
    let cavity = (60.0 - 2.0 * t) * (60.0 - 2.0 * t) * (40.0 - 2.0 * t);
    let block = box_solid(Vec3::new(-30.0, -30.0, foot - 40.0), Vec3::new(30.0, 30.0, foot)).unwrap();
    let plain = cylinder(Vec3::new(0.0, 0.0, foot), Vec3::Z, 5.0, 12.0).unwrap();
    let threaded = boolean(&plain, &groove(10.0, 1.5, foot - 1.5, 10.0), BoolOp::Cut).unwrap().unwrap();
    for (name, post) in [("plain", plain), ("threaded", threaded)] {
        let part = boolean(&block, &post, BoolOp::Union).unwrap().unwrap();
        let before = measure(&part).unwrap().volume;
        let shelled = shell(&part, &[], t).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(shelled.validity().is_empty(), "{name}: {:?}", shelled.validity());
        assert_eq!(shelled.shell_count(), 2, "{name}: the block's skin and its cavity");
        let (volume, want) = (measure(&shelled).unwrap().volume, before - cavity);
        assert!((volume - want).abs() < 1e-6 * want, "{name}: {volume} vs {want}");
        assert_eq!(shelled.face_count(), part.face_count() + 6, "{name} at {foot}");
    }
}

/// The groove cut after the post is joined, three turns further down: the thread goes on below
/// the block's top face, into the block, so the post does not stand on that face and is not
/// taken off there. The shell stays refused.
#[test]
fn a_thread_that_goes_on_below_the_foot_is_still_refused() {
    let block = box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, 40.0)).unwrap();
    let post = cylinder(Vec3::new(0.0, 0.0, 40.0), Vec3::Z, 5.0, 12.0).unwrap();
    let part = boolean(&block, &post, BoolOp::Union).unwrap().unwrap();
    let threaded = boolean(&part, &groove(10.0, 1.5, 35.5, 12.0), BoolOp::Cut).unwrap().unwrap();
    assert!(threaded.validity().is_empty(), "{:?}", threaded.validity());
    let shelled = shell(&threaded, &[], 9.6);
    assert!(shelled.is_err(), "{:?}", shelled.map(|b| measure(&b).map(|m| m.volume)));
}

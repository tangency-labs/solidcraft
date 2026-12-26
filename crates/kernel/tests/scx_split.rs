//! Splits on scx through the router, against closed forms.
//! `cargo test -p solidcraft-kernel-scx --test split -- --nocapture`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;
use std::sync::Arc;

use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::scx::{NAME, ScxKernel};
use solidcraft_kernel::{Body, BoolOp, SplitTool, held_kernel};
use solidcraft_kernel_api::{Plane, Seg2, Vec2, Vec3};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

fn on_scx(b: &Body) -> bool {
    b.held_body().is_some_and(|h| h.backend().0 == NAME)
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn scx<R>(f: impl FnOnce() -> R) -> R {
    held_kernel::with(Arc::new(ScxKernel), f)
}

fn plane(origin: Vec3, x: Vec3, y: Vec3) -> Plane {
    Plane { origin, x, y }
}

/// Each part's volume and centroid, in order.
fn summary(parts: &[Body]) -> Vec<(f64, Vec3, usize)> {
    parts
        .iter()
        .map(|p| {
            let m = solidcraft_kernel::measure(p).unwrap();
            (p.volume_at(1e-9).unwrap(), m.centroid, p.face_count())
        })
        .collect()
}

/// Every part's faces come from the body or are new (the section), over `[body]`.
fn history_over_body(parts: &[Body]) {
    for p in parts {
        let h = p.history().expect("a part carries its history");
        assert_eq!(h.operands, 1);
        assert!(h.faces.iter().all(|f| f.origins.iter().all(|o| matches!(o, FaceOrigin::Face { operand: 0, .. }))), "{:#?}", h.faces);
    }
}

/// A body made on scx, split by `tool` on scx: scx holds every part, each carries its history over
/// the body, and the split ran on scx; the parts' volumes, centroids and face counts, in order.
fn compare_split(make: impl Fn() -> Body, tool: impl Fn(&Body) -> SplitTool<'static>) -> Vec<(f64, Vec3, usize)> {
    let (ours, fb) = scx(|| {
        let b = make();
        assert!(on_scx(&b));
        let before = held_kernel::unported_counts();
        let parts = solidcraft_kernel::split_body(&b, &tool(&b)).unwrap();
        assert!(parts.iter().all(on_scx), "scx holds every part");
        history_over_body(&parts);
        (summary(&parts), before == held_kernel::unported_counts())
    });
    assert!(fb, "the split ran on scx: {:?}", held_kernel::unported_counts());
    ours
}

#[test]
fn a_box_split_by_a_plane() {
    let parts = compare_split(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |_| SplitTool::Plane(plane(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))),
    );
    assert_eq!(parts.len(), 2);
    assert!(close(parts[0].0, 4000.0) && close(parts[1].0, 4000.0));
    assert!(parts[0].1.z < 10.0 && parts[1].1.z > 10.0, "the back part first");
}

#[test]
fn a_plane_turned_over_gives_the_parts_the_other_way() {
    let parts = compare_split(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |_| SplitTool::Plane(plane(v(0.0, 0.0, 5.0), v(0.0, 1.0, 0.0), v(1.0, 0.0, 0.0))),
    );
    assert!(close(parts[0].0, 20.0 * 20.0 * 15.0), "the back is above a plane facing down");
}

#[test]
fn a_plane_that_misses_leaves_the_body_whole() {
    let parts = compare_split(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |_| SplitTool::Plane(plane(v(0.0, 0.0, 30.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))),
    );
    assert_eq!(parts.len(), 1);
    assert!(close(parts[0].0, 8000.0));
}

/// A U split across both arms: one part behind, two in front.
#[test]
fn a_u_split_across_its_arms_gives_three_parts() {
    let u = || {
        let b = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(30.0, 10.0, 20.0)).unwrap();
        let slot = solidcraft_kernel::box_solid(v(10.0, -1.0, 5.0), v(20.0, 11.0, 21.0)).unwrap();
        solidcraft_kernel::boolean(&b, &slot, BoolOp::Cut).unwrap().unwrap()
    };
    let parts = compare_split(u, |_| SplitTool::Plane(plane(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))));
    assert_eq!(parts.len(), 3);
    assert!(close(parts[0].0, 30.0 * 10.0 * 10.0 - 10.0 * 10.0 * 5.0));
    assert!(close(parts[1].0, 1000.0) && close(parts[2].0, 1000.0));
}

/// A box with a ball-shaped cavity, split through the cavity: two dished halves.
#[test]
fn a_hollow_box_split_through_its_cavity() {
    let hollow = || {
        let b = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
        let ball = solidcraft_kernel::sphere(v(10.0, 10.0, 10.0), 5.0).unwrap();
        solidcraft_kernel::boolean(&b, &ball, BoolOp::Cut).unwrap().unwrap()
    };
    let half = (8000.0 - 4.0 / 3.0 * PI * 125.0) / 2.0;
    let parts = compare_split(hollow, |_| SplitTool::Plane(plane(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))));
    assert_eq!(parts.len(), 2);
    assert!(close(parts[0].0, half) && close(parts[1].0, half), "{parts:?}");
}

/// A box with a cavity split clear of it: the cavity stays inside its part.
#[test]
fn a_hollow_box_split_clear_of_its_cavity() {
    let hollow = || {
        let b = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
        let ball = solidcraft_kernel::sphere(v(10.0, 10.0, 6.0), 3.0).unwrap();
        solidcraft_kernel::boolean(&b, &ball, BoolOp::Cut).unwrap().unwrap()
    };
    let parts = compare_split(hollow, |_| SplitTool::Plane(plane(v(0.0, 0.0, 12.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0))));
    assert!(close(parts[0].0, 20.0 * 20.0 * 12.0 - 4.0 / 3.0 * PI * 27.0), "{parts:?}");
}

/// Split by a face of another body scx holds: its plane, extended, facing out of that body.
#[test]
fn a_box_split_by_another_boxs_face() {
    let parts = scx(|| {
        let b = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
        let other = solidcraft_kernel::box_solid(v(30.0, 0.0, 0.0), v(40.0, 10.0, 7.0)).unwrap();
        let top = (0..other.face_count())
            .find(|&f| other.planar_face(f).is_some_and(|p| (p.origin.z - 7.0).abs() < 1e-9 && p.normal().z.abs() > 0.5))
            .unwrap();
        let ours = solidcraft_kernel::split_body(&b, &SplitTool::Face { body: &other, face: top }).unwrap();
        assert!(ours.iter().all(on_scx));
        summary(&ours)
    });
    assert_eq!(parts.len(), 2);
    assert!(close(parts[0].0, 20.0 * 20.0 * 7.0) && parts[0].1.z < 7.0, "the back of the outward face is below it: {parts:?}");
}

/// A sketch line swept along the sketch normal splits as its plane, the left of the line in
/// front.
#[test]
fn a_box_split_by_a_sketch_line() {
    let curves = vec![vec![Seg2::Line { a: Vec2::new(5.0, -5.0), b: Vec2::new(5.0, 30.0) }]];
    let parts = compare_split(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |_| SplitTool::Curves {
            plane: plane(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
            curves: curves.clone(),
            along: None,
            one_curve: Vec::new(),
        },
    );
    assert_eq!(parts.len(), 2);
}

/// The faces scx split and the body face each came from: the split keeps the body's volume, and
/// every face it was not asked to split stays whole (one piece each).
fn compare_split_faces(make: impl Fn() -> Body, faces: impl Fn(&Body) -> Vec<usize>, tool: &SplitTool<'_>) -> (usize, Vec<usize>) {
    scx(|| {
        let b = make();
        let listed = faces(&b);
        let before = held_kernel::unported_counts();
        let (s, map) = solidcraft_kernel::split_faces_with_map(&b, &listed, tool).unwrap();
        assert!(on_scx(&s));
        assert_eq!(before, held_kernel::unported_counts(), "the split ran on scx");
        assert!(close(s.volume_at(1e-9).unwrap(), b.volume_at(1e-9).unwrap()), "a face split keeps the volume");
        assert_eq!(map.len(), s.face_count());
        for f in 0..b.face_count() {
            let pieces = map.iter().filter(|p| **p == f).count();
            if listed.contains(&f) {
                assert!(pieces >= 1, "face {f} has no piece");
            } else {
                assert_eq!(pieces, 1, "face {f} is not split, kept whole");
            }
        }
        (s.face_count(), map)
    })
}

fn top_face(b: &Body, z: f64) -> usize {
    (0..b.face_count()).find(|&f| b.planar_face(f).is_some_and(|p| (p.origin.z - z).abs() < 1e-9 && p.normal().z.abs() > 0.5)).unwrap()
}

#[test]
fn a_top_face_split_by_a_plane() {
    let (count, _) = compare_split_faces(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |b| vec![top_face(b, 20.0)],
        &SplitTool::Plane(plane(v(7.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0))),
    );
    assert_eq!(count, 7);
}

#[test]
fn a_top_face_split_by_a_sketch_circle() {
    let curves = vec![vec![Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: 4.0, start: 0.0, sweep: 2.0 * PI }]];
    let (count, _) = compare_split_faces(
        || solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap(),
        |b| vec![top_face(b, 20.0)],
        &SplitTool::Curves { plane: plane(v(0.0, 0.0, 20.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)), curves, along: None, one_curve: Vec::new() },
    );
    assert_eq!(count, 7);
}

/// A face the tool misses is refused.
#[test]
fn a_missed_face_is_refused() {
    scx(|| {
        let b = solidcraft_kernel::box_solid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0)).unwrap();
        let tool = SplitTool::Plane(plane(v(50.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)));
        assert!(solidcraft_kernel::split_faces_with_map(&b, &[top_face(&b, 20.0)], &tool).is_err());
    });
}

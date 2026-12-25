//! Solid lofts through closed 3D loops that are not flat (#32026), against volumes worked out by
//! hand. All loops here have their corners straight above one another, so a loft between two of
//! them has upright walls (or walls that taper evenly) and its volume follows from its two ends.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use solidcore_record::brep::Surface;
use solidcore_record::{Plane, Seg2, Vec2, Vec3};

use crate::history::FaceOrigin;
use crate::{Body, KernelError, PathSeg, PointPath, PointPiece, SpaceLoftSection, loft_space_solid, measure};

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// The square of half side `h` at height `z`, its corners alternately `a` up and `a` down, as four
/// drawn lines from corner `from` on, the other way round when `back`.
fn quad(h: f64, z: f64, a: f64, from: usize, back: bool) -> SpaceLoftSection {
    let c = [Vec3::new(-h, -h, z + a), Vec3::new(h, -h, z - a), Vec3::new(h, h, z + a), Vec3::new(-h, h, z - a)];
    let p = |k: usize| c[(from + if back { 4 - k % 4 } else { k }) % 4];
    SpaceLoftSection::Space(PointPath { pieces: (0..4).map(|k| PointPiece::Polyline(vec![p(k), p(k + 1)])).collect() })
}

/// The flat square of half side `h` at height `z`, as a profile.
fn square(h: f64, z: f64) -> SpaceLoftSection {
    let c = [Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)];
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
    SpaceLoftSection::Planar { plane, segs: (0..4).map(|k| Seg2::Line { a: c[k], b: c[(k + 1) % 4] }).collect() }
}

fn loft(sections: &[SpaceLoftSection]) -> crate::Result<(Body, Vec<Vec<usize>>)> {
    let joins = vec![Vec::new(); sections.len()];
    loft_space_solid(sections, &joins, false)
}

/// The volume of a sound solid of `faces` faces and `edges` edges: closed, each edge between two
/// faces, so the ends share the walls' own edges.
fn solid(b: &Body, faces: usize, edges: usize, what: &str) -> f64 {
    assert!(!b.is_surface() && b.validity().is_empty(), "{what}: {:?}", b.validity());
    let r = b.record();
    assert_eq!((r.faces.len(), r.edges.len()), (faces, edges), "{what}");
    assert!(r.edges.iter().all(|e| e.uses.len() == 2), "{what}: an edge that is not shared by two faces");
    measure(b).unwrap().volume
}

/// The faces of `b` that are its caps, start then end.
fn caps(b: &Body) -> [usize; 2] {
    let h = b.history().unwrap();
    [false, true].map(|end| h.faces.iter().position(|f| f.origins == [FaceOrigin::Cap { end }]).unwrap())
}

/// Upright walls between two ends: the volume is the outline's area times the mean height between
/// them, and the smooth face over a square with its corners `a` up and down has its mean height at
/// the middle, by symmetry.
/// - 20 × 20, both bent by 2, 30 apart: 400 · 30 = 12000. The same with the second loop started at
///   another corner and drawn the other way round.
/// - Bent by 2 to the flat profile, either way up: 12000, the flat end an exact plane.
/// - Bent by 30, as deep as the loft is long: 12000.
/// - Bent, flat, bent: 12000.
///
/// Every solid has six faces and the box's twelve edges.
#[test]
fn upright_lofts_between_bent_squares_have_the_volume_between_their_ends() {
    let cases = [
        ("bent to bent", vec![quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 30.0, 2.0, 0, false)]),
        ("another corner, the other way", vec![quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 30.0, 2.0, 2, true)]),
        ("deep", vec![quad(10.0, 0.0, 30.0, 0, false), quad(10.0, 30.0, 30.0, 0, false)]),
        ("flat to bent", vec![square(10.0, 0.0), quad(10.0, 30.0, 2.0, 0, false)]),
        ("bent to flat", vec![quad(10.0, 0.0, 2.0, 0, false), square(10.0, 30.0)]),
        ("three sections", vec![quad(10.0, 0.0, 2.0, 0, false), square(10.0, 15.0), quad(10.0, 30.0, 2.0, 0, false)]),
    ];
    for (what, sections) in cases {
        let (b, numbers) = loft(&sections).unwrap_or_else(|e| panic!("{what}: {e}"));
        let v = solid(&b, 6, 12, what);
        assert!(close(v, 12_000.0, 1e-6), "{what}: {v}");
        assert_eq!(numbers, vec![vec![0, 1, 2, 3]; sections.len()], "{what}: a segment a side");
        // The start cap is at the first section, the end cap at the last (each within 2 mm of its
        // height, but for the deep one's).
        let r = b.record();
        for (cap, z) in caps(&b).into_iter().zip([0.0, 30.0]).filter(|_| what != "deep") {
            let at = b.point_inside_face(cap).unwrap();
            assert!((at.z - z).abs() < 15.0, "{what}: the cap at z = {z} is at {at}");
        }
        // A flat end is an exact plane.
        for (cap, sec) in caps(&b).into_iter().zip([sections.first().unwrap(), sections.last().unwrap()]) {
            let flat = matches!(sec, SpaceLoftSection::Planar { .. });
            assert_eq!(matches!(r.faces[cap].surface, Surface::Plane { .. }), flat, "{what}: {:?}", r.faces[cap].surface);
        }
    }
}

/// From the 20 × 20 square bent by 2 to the 12 × 12 one bent the other way, 30 above. The walls
/// between two corners are straight in height, so the section at each height is a square of side
/// 20 − 8t with corners up and down alike: the bends add as much as they take away, and the volume is
/// the frustum's, 30/3 · (400 + √(400 · 144) + 144) = 7840.
#[test]
fn a_tapered_loft_between_opposite_bends_has_the_frustums_volume() {
    let (b, _) = loft(&[quad(10.0, 0.0, 2.0, 0, false), quad(6.0, 30.0, -2.0, 0, false)]).unwrap();
    let v = solid(&b, 6, 12, "taper");
    assert!(close(v, 7840.0, 1e-6), "{v}");
}

/// A half circle of radius 10 closed by two lines dipping 4 below its plane, to the same 30
/// higher: the loop moved straight up, so 30 times the area it covers seen from above, the half
/// disc's 50π and the triangle's ½ · 20 · 5: 30 (50π + 50). Three walls and two caps on nine edges;
/// the arc's wall is named by its one drawn curve.
#[test]
fn a_loop_of_an_arc_and_two_lines_moved_up_covers_its_shadow_times_its_height() {
    let d = |z: f64| {
        let at = |x: f64, y: f64, h: f64| Vec3::new(x, y, h + z);
        SpaceLoftSection::Space(PointPath {
            pieces: vec![
                PointPiece::Spans(vec![PathSeg::Arc { a: at(10.0, 0.0, 0.0), center: at(0.0, 0.0, 0.0), axis: Vec3::new(0.0, 0.0, 1.0), angle: PI }]),
                PointPiece::Polyline(vec![at(-10.0, 0.0, 0.0), at(0.0, -5.0, -4.0)]),
                PointPiece::Polyline(vec![at(0.0, -5.0, -4.0), at(10.0, 0.0, 0.0)]),
            ],
        })
    };
    let (b, numbers) = loft(&[d(0.0), d(30.0)]).unwrap();
    let v = solid(&b, 5, 9, "arc and lines");
    let want = 30.0 * (50.0 * PI + 50.0);
    assert!(close(v, want, 1e-6), "{v} vs {want}");
    // The arc may be cut where it turns with its loop's mean plane: each piece is still piece 0.
    for of in &numbers {
        let mut drawn = of.clone();
        drawn.dedup();
        assert_eq!(drawn, [0, 1, 2], "{numbers:?}");
    }
}

/// What does not make one sound solid is refused: ends that pass through each other (bent by 2 one
/// way and the other, 1 apart, where the steps by hand sew a closed body of 400 mm³ whose walls
/// cross), a loft that turns back so that its last end lies across its walls (squares 20 wide at
/// 0 and 30, then 28 wide at 10), and an open loop.
#[test]
fn a_loft_that_would_pass_through_itself_is_refused() {
    let refusal = |sections: &[SpaceLoftSection]| loft(sections).map(|(b, _)| measure(&b).unwrap().volume).unwrap_err();
    let near = refusal(&[quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 1.0, -2.0, 0, false)]);
    assert!(matches!(&near, KernelError::Invalid(m) if m.contains("sections 1 and 2, meet or pass through each other")), "{near:?}");
    let back = refusal(&[quad(10.0, 0.0, 2.0, 0, false), square(10.0, 30.0), square(14.0, 10.0)]);
    assert!(matches!(&back, KernelError::Failed(m) if m.contains("pass through itself")), "{back:?}");
    let open = SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, 0.0, 30.0), Vec3::new(9.0, 0.0, 31.0)])] });
    let open = refusal(&[quad(10.0, 0.0, 2.0, 0, false), open]);
    assert!(matches!(&open, KernelError::Invalid(m) if m.contains("section 2 is not closed")), "{open:?}");
}

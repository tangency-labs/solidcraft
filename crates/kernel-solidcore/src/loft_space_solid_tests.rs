//! Solid lofts through closed 3D loops that are not flat (#32026), against volumes worked out by
//! hand. All loops here have their corners straight above one another, so a loft between two of
//! them has upright walls (or walls that taper evenly) and its volume follows from its two ends.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::PI;

use cad_geom::det::DetMath as _;
use cad_geom::vec_geom::Vec3Geom as _;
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

/// Four arcs over the sides of the square of half side `h` at height `z`, its corners at that
/// height: the middles of the sides at x = ±`h` are `b` higher, those at y = ±`h` `b` lower.
fn arched(h: f64, z: f64, b: f64) -> SpaceLoftSection {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
    let c = [v(h, -h, z), v(h, h, z), v(-h, h, z), v(-h, -h, z)];
    // Over a chord 2h, b high: its centre r − b to the other side of the chord.
    let r = (h * h + b * b) / (2.0 * b);
    let angle = 2.0 * h.det_atan2(r - b);
    let (up, down) = (z + b - r, z - b + r);
    let sides = [
        (c[0], v(h, 0.0, up), v(-1.0, 0.0, 0.0)),
        (c[1], v(0.0, h, down), v(0.0, 1.0, 0.0)),
        (c[2], v(-h, 0.0, up), v(1.0, 0.0, 0.0)),
        (c[3], v(0.0, -h, down), v(0.0, -1.0, 0.0)),
    ];
    let pieces = sides.map(|(a, center, axis)| PointPiece::Spans(vec![PathSeg::Arc { a, center, axis, angle }]));
    SpaceLoftSection::Space(PointPath { pieces: pieces.into() })
}

fn loft(sections: &[SpaceLoftSection]) -> crate::Result<(Body, Vec<Vec<usize>>)> {
    let joins = vec![Vec::new(); sections.len()];
    loft_space_solid(sections, &joins, false).map(|(b, numbers, _)| (b, numbers))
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
/// - A 40 × 40 square of arcs, 8 up over two sides and 8 down over the others, moved 30 up:
///   1600 · 30 = 48000. Its ends reach 8 below the first section's mean plane and 8 above the
///   last's, and each has a saddle point in its own.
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
        ("arcs", vec![arched(20.0, 0.0, 8.0), arched(20.0, 30.0, 8.0)]),
    ];
    for (what, sections) in cases {
        let want = if what == "arcs" { 48_000.0 } else { 12_000.0 };
        let (b, numbers) = loft(&sections).unwrap_or_else(|e| panic!("{what}: {e}"));
        let v = solid(&b, 6, 12, what);
        assert!(close(v, want, 1e-6), "{what}: {v}");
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
    // The walls alone say it too, and with a section between the two that cross.
    let walls = |sections: &[SpaceLoftSection]| crate::loft_sheet_space_with_rails(sections, &[], crate::RailFit::Scale).map(|_| ()).unwrap_err();
    for (sections, which) in [
        (vec![quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 1.0, -2.0, 0, false)], "sections 1 and 2, meet"),
        (vec![quad(10.0, 1.0, -2.0, 0, false), quad(10.0, 0.0, 2.0, 0, false)], "sections 1 and 2, meet"),
        (vec![quad(10.0, 0.0, 2.0, 0, false), square(10.0, 40.0), quad(10.0, 1.0, -2.0, 0, false)], "sections 1 and 3, meet"),
    ] {
        for said in [walls(&sections), refusal(&sections)] {
            assert!(matches!(&said, KernelError::Invalid(m) if m.contains(which)), "{which}: {said:?}");
        }
    }
    let back = refusal(&[quad(10.0, 0.0, 2.0, 0, false), square(10.0, 30.0), square(14.0, 10.0)]);
    assert!(matches!(&back, KernelError::Failed(m) if m.contains("would pass through itself")), "{back:?}");
    let open = SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, 0.0, 30.0), Vec3::new(9.0, 0.0, 31.0)])] });
    let open = refusal(&[quad(10.0, 0.0, 2.0, 0, false), open]);
    assert!(matches!(&open, KernelError::Invalid(m) if m.contains("section 2 is not closed")), "{open:?}");
}

/// Ends that come near each other but do not cross are made: bent alike 1 apart, and bent by 2 one way
/// and the other 4.1 apart, 0.1 at two corners. 20 × 20 seen from above, so 400 times the distance.
#[test]
fn ends_that_pass_near_each_other_without_crossing_are_lofted() {
    for (z, a) in [(1.0, 2.0), (4.1, -2.0)] {
        let (b, _) = loft(&[quad(10.0, 0.0, 2.0, 0, false), quad(10.0, z, a, 0, false)]).unwrap_or_else(|e| panic!("{z}: {e}"));
        let v = solid(&b, 6, 12, "near ends");
        assert!(close(v, 400.0 * z, 1e-6), "{z}: {v}");
    }
}

/// An end that passes through the walls outside the sections' planes: from a 40 × 40 square of
/// arcs, 8 up over two sides and 8 down over the others, to a flat 8 × 8 square 1 above its corners
/// (sewn by hand a closed body of 661 mm³), and to ones 1.5 and 2 above. Under a side that dips,
/// the wall to the small square rises 9 over its 16 in, 0.56 to 1, and the end over the loop starts
/// out steeper, at 0.67 to 1 over the middle of the side. So the wall is under the end there for
/// more than half its way up, by up to 0.4 (0.07 with the square 2 above), all of it below the
/// first section's plane, where cuts between the two sections see nothing.
///
/// To one 3 above, the wall rises 11 over the 16, 0.69 to 1, stays above the end, and the loft is
/// made; so it is to one 4 above. Over the plan of the walls the arcs raise two sides as much as
/// they lower the other two, so the volume is the one between flat squares, z above each other:
/// z/3 · (40² + 40 · 8 + 8²), 1984 and 7936/3.
#[test]
fn an_end_that_passes_through_the_walls_below_the_first_section_is_refused() {
    let both = |z: f64| [vec![arched(20.0, 0.0, 8.0), square(4.0, z)], vec![square(4.0, -z), arched(20.0, 0.0, 8.0)]];
    for z in [1.0, 1.5, 2.0] {
        // The second the other way up, past the last section's plane.
        for (sections, way) in both(z).into_iter().zip(["above", "below"]) {
            let crossed = loft(&sections).map(|(b, _)| measure(&b).unwrap().volume);
            let crossed = crossed.err().unwrap_or_else(|| panic!("{z} {way}: made"));
            assert!(matches!(&crossed, KernelError::Failed(m) if m.contains("would pass through itself")), "{z} {way}: {crossed:?}");
        }
    }
    for z in [3.0, 4.0] {
        for (sections, way) in both(z).into_iter().zip(["above", "below"]) {
            let (b, _) = loft(&sections).unwrap_or_else(|e| panic!("{z} {way}: {e}"));
            let v = solid(&b, 6, 12, way);
            assert!(close(v, z / 3.0 * 1984.0, 1e-6), "{z} {way}: {v}");
        }
    }
}

/// The look for a crossing, stopped at its first check for a stop or a later one, says it was
/// stopped, not that the solid is sound or that it is not.
#[test]
fn a_stopped_look_for_a_crossing_is_a_stop() {
    let (b, _) = loft(&[quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 30.0, 2.0, 0, false)]).unwrap();
    let planes = [0.0, 30.0].map(|z| Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y });
    let look = || crate::validity::passes_through_itself(&b, &planes, 24);
    assert!(!look().unwrap());
    for polls in [1, 10, 40] {
        let (answer, spent) = solidcraft_smlib::stop::within_polls(polls, look);
        assert!(spent && matches!(answer, Err(KernelError::Stopped(_))), "at {polls}: {answer:?}");
    }
}

/// Bent loops about one mean plane bound a ring and no volume: a solid loft refuses them, where
/// a surface loft makes the band between them (#33031).
#[test]
fn a_solid_loft_between_bent_loops_about_one_plane_is_refused() {
    let sections = [quad(10.0, 0.0, 2.0, 0, false), quad(20.0, 0.0, 2.0, 0, false)];
    let e = loft(&sections).unwrap_err();
    assert!(matches!(&e, KernelError::Invalid(why) if why.contains("no volume between them")), "{e:?}");
    let band = crate::loft_sheet_space_with_rails(&sections, &[], crate::RailFit::Scale).unwrap();
    assert_eq!((band.is_surface(), band.face_count()), (true, 4));
}

/// A loft stopped while its walls are made, or at any later step, says it was stopped, not that it
/// can't be made: the walls alone too, which Surface Loft makes the same way.
#[test]
fn a_loft_stopped_at_any_step_is_a_stop() {
    let sections = [quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 30.0, 2.0, 0, false)];
    let walls = || crate::surfaces::lofted_sheet_space(&sections, None, &[], crate::RailFit::Scale, true, false, false, false).map(|_| ());
    let (answer, spent) = solidcraft_smlib::stop::within_polls(1, walls);
    assert!(spent && matches!(answer, Err(KernelError::Stopped(_))), "the walls: {answer:?}");
    let mut stops = 0;
    for polls in [1, 2, 5, 20, 100, 500, 2_000] {
        let (answer, spent) = solidcraft_smlib::stop::within_polls(polls, || loft(&sections).map(|_| ()));
        assert!(!spent || matches!(answer, Ok(()) | Err(KernelError::Stopped(_))), "at {polls}: {answer:?}");
        assert!(spent || answer.is_ok(), "at {polls}: {answer:?}");
        stops += u32::from(answer.is_err());
    }
    assert!(stops > 0);
}

/// Walls that fold where the loft's two ends cross are refused for that, and the refusal looks for the
/// crossing. Stopped at the last check for a stop, which is in that look, or at one before it, the loft says
/// it was stopped, not that its walls fold.
#[test]
fn a_surface_loft_stopped_while_its_ends_are_compared_is_a_stop() {
    let sections = [quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 1.0, -2.0, 0, false)];
    let walls = |polls: u64| {
        let made = || crate::loft_sheet_space_with_rails(&sections, &[], crate::RailFit::Scale).map(|_| ());
        let (answer, spent) = solidcraft_smlib::stop::within_polls(polls, made);
        let right = if spent {
            matches!(answer, Err(KernelError::Stopped(_)))
        } else {
            matches!(&answer, Err(KernelError::Invalid(m)) if m.contains("sections 1 and 2, meet"))
        };
        assert!(right, "at {polls}, stopped {spent}: {answer:?}");
        spent
    };
    let mut enough = 1;
    while walls(enough) {
        enough *= 2;
    }
    let mut stopped = enough / 2;
    while enough - stopped > 1 {
        let polls = stopped + (enough - stopped) / 2;
        if walls(polls) {
            stopped = polls;
        } else {
            enough = polls;
        }
    }
    assert!(stopped > 0, "the loft never asks for a stop");
}

/// Each end of a loft is proved to run along its loop between sample points too: a curved end of
/// bent squares and one of arcs hold their edges. With one edge raised by 1e-3 at its middle only,
/// over a hundredth of its length, where a look at twenty places along it sees nothing, the end does
/// not hold it.
#[test]
fn a_curved_end_is_proved_to_run_along_its_whole_loop() {
    use solidcore_record::brep::Curve;
    for (what, section, above) in
        [("lines", quad(10.0, 0.0, 2.0, 0, false), quad(10.0, 30.0, 2.0, 0, false)), ("arcs", arched(20.0, 0.0, 8.0), arched(20.0, 30.0, 8.0))]
    {
        let (b, _) = loft(&[section, above]).unwrap();
        let [start, _] = caps(&b);
        let around: Vec<usize> = (0..b.record().edges.len()).filter(|e| b.record().edges[*e].uses.iter().any(|u| u.face as usize == start)).collect();
        assert_eq!(around.len(), 4, "{what}");
        let (end, _) = crate::fill::patch_edge_loop(&b, &around).unwrap().unwrap();
        let faces = end.smlib().unwrap();
        let mut record = end.record().clone();
        assert!(crate::loft_space_solid::holds_its_edges(&record, &faces).unwrap(), "{what}");
        if what == "arcs" {
            continue;
        }
        let edge = &mut record.edges[0];
        let [a, z] = [edge.vertices[0], edge.vertices[1]].map(|v| record.vertices[v as usize].point);
        let [t0, t1] = edge.interval;
        let at = |s: f64, up: f64| [a[0] + s * (z[0] - a[0]), a[1] + s * (z[1] - a[1]), a[2] + s * (z[2] - a[2]) + up];
        let t = |s: f64| t0 + s * (t1 - t0);
        let points = vec![at(0.0, 0.0), at(0.505, 0.0), at(0.51, 1e-3), at(0.515, 0.0), at(1.0, 0.0)];
        (edge.curve, edge.nurbs) = (Curve::Spline { knots: vec![t0, t0, t(0.505), t(0.51), t(0.515), t1, t1], points }, None);
        assert!(!crate::loft_space_solid::holds_its_edges(&record, &faces).unwrap(), "{what}: raised at its middle");
    }
}

/// Sixty-four walls through ten sections 10 apart: a flat ring of 64 sides at each end and eight
/// between whose corners go 1 up and 1 down in turn. The walls are upright, so the volume is the
/// ring's area, ½ · 64 · 40² · sin(2π/64), times 90. It prints what the loft takes and what the
/// look for a crossing takes of it.
#[test]
fn a_loft_of_many_walls_and_sections_is_checked_in_bounded_time() {
    let at = |k: u32| std::f64::consts::TAU * f64::from(k % 64) / 64.0;
    let corner = |k: u32| Vec2::new(40.0 * at(k).det_cos(), 40.0 * at(k).det_sin());
    let ring = |z: f64, a: f64| -> SpaceLoftSection {
        if a == 0.0 {
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
            return SpaceLoftSection::Planar { plane, segs: (0..64).map(|k| Seg2::Line { a: corner(k), b: corner(k + 1) }).collect() };
        }
        let p = |k: u32| Vec3::new(corner(k).x, corner(k).y, z + if k.is_multiple_of(2) { a } else { -a });
        SpaceLoftSection::Space(PointPath { pieces: (0..64).map(|k| PointPiece::Polyline(vec![p(k), p(k + 1)])).collect() })
    };
    let heights: Vec<f64> = (0..10).map(|k| 10.0 * f64::from(k)).collect();
    let sections: Vec<SpaceLoftSection> = heights.iter().map(|z| ring(*z, if *z > 0.0 && *z < 90.0 { 1.0 } else { 0.0 })).collect();
    let start = std::time::Instant::now();
    let (b, _) = loft(&sections).unwrap();
    let whole = start.elapsed();
    let v = solid(&b, 66, 192, "64 walls");
    let want = 0.5 * 64.0 * 1600.0 * at(1).det_sin() * 90.0;
    assert!(close(v, want, 1e-6), "{v} vs {want}");
    let planes: Vec<Plane> = heights.iter().map(|z| Plane { origin: Vec3::new(0.0, 0.0, *z), x: Vec3::X, y: Vec3::Y }).collect();
    let start = std::time::Instant::now();
    assert!(!crate::validity::passes_through_itself(&b, &planes, 24).unwrap());
    eprintln!("64 walls through 10 sections: the loft {whole:?}, the look for a crossing {:?} of it", start.elapsed());
}

/// Two loops of five lines that are not flat (#42375), and the loop of the middles between each two
/// corners of theirs.
const A: [[f64; 3]; 5] = [
    [8.92363, 2.06382, 2.84122],
    [4.97931, 7.86315, -2.60264],
    [-7.69974, 3.69765, 2.96069],
    [-9.28064, -5.12014, 0.96717],
    [2.36691, -7.64203, -0.85679],
];
const Z: [[f64; 3]; 5] = [
    [7.79387, 2.19891, 16.78576],
    [3.14523, 6.09352, 15.0707],
    [-8.20424, 7.15262, 20.77815],
    [-6.2257, -6.00332, 18.89927],
    [0.02209, -9.11641, 20.1836],
];

fn middles() -> [[f64; 3]; 5] {
    std::array::from_fn(|k| std::array::from_fn(|i| 0.5 * (A[k][i] + Z[k][i])))
}

/// The loop of lines through `corners`, drawn from corner `from` on, the other way round when `back`.
fn ring(corners: &[[f64; 3]], from: usize, back: bool) -> SpaceLoftSection {
    let n = corners.len();
    let p = |k: usize| Vec3::from(corners[(from + if back { n - k % n } else { k }) % n]);
    SpaceLoftSection::Space(PointPath { pieces: (0..n).map(|k| PointPiece::Polyline(vec![p(k), p(k + 1)])).collect() })
}

/// The flat polygon under or over `corners` at height `z`.
fn flat(corners: &[[f64; 3]], z: f64) -> SpaceLoftSection {
    let n = corners.len();
    let p = |k: usize| Vec2::new(corners[k % n][0], corners[k % n][1]);
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
    SpaceLoftSection::Planar { plane, segs: (0..n).map(|k| Seg2::Line { a: p(k), b: p(k + 1) }).collect() }
}

fn volume(b: &Body, what: &str) -> f64 {
    assert!(!b.is_surface() && b.validity().is_empty(), "{what}: {:?}", b.validity());
    measure(b).unwrap().volume
}

/// The control points, row by row, of the end of `b` over its first section, or its last.
fn end_net(b: &Body, last: bool) -> Vec<Vec<Vec3>> {
    let face = caps(b)[usize::from(last)];
    match b.record().faces[face].parameters() {
        Surface::Spline { points, .. } => points.iter().map(|row| row.iter().map(|p| Vec3::from(*p)).collect()).collect(),
        Surface::RationalSpline { homogeneous, .. } => {
            homogeneous.iter().map(|row| row.iter().map(|[x, y, z, w]| Vec3::new(x / w, y / w, z / w)).collect()).collect()
        }
        other => panic!("an end that is no fitted surface: {other:?}"),
    }
}

/// Two ends are one surface: as many control points, the same in turn, or in turn with rows and columns
/// changed over: a sewn solid turns a face whose normal points into it by swapping its u and v, and two
/// lofts on either side of a loop have opposite normals there. The fits differ by rounding at most,
/// which the control points past the loop, hanging on little, take up to 1e-7 of; 1e-6 is the kernel's
/// same-point tolerance.
fn one_end(a: &[Vec<Vec3>], b: &[Vec<Vec3>], what: &str) {
    let columns = b.first().map_or(0, Vec::len);
    let turned: Vec<Vec<Vec3>> = (0..columns).map(|k| b.iter().map(|row| row[k]).collect()).collect();
    let off = |b: &[Vec<Vec3>]| {
        let alike = a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.len() == q.len());
        alike.then(|| a.iter().flatten().zip(b.iter().flatten()).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max))
    };
    let offs = [off(b), off(&turned)];
    assert!(offs.iter().flatten().any(|off| *off <= 1e-6), "{what}: {offs:?}");
}

/// A loft cut in two at a bent loop of its own walls is its two halves (#42375). The middle loop's
/// corners are the middles of the walls' straight edges, and a wall between two lines is bilinear, so
/// each half's walls are halves of the whole's and the volumes add up. They missed by 0.38 % while an
/// end's tolerance came from the size of its walls: over the second loop the whole's end was fitted on
/// 16 spans and the upper half's on 32. The two ends over the middle loop, one the last of its loft and
/// the other the first, are one surface, and so are the whole's ends and the halves'.
#[test]
fn two_lofts_on_one_bent_loop_fit_exactly() {
    let m = middles();
    let made = |a: &[[f64; 3]], b: &[[f64; 3]]| loft(&[ring(a, 0, false), ring(b, 0, false)]).unwrap().0;
    let (whole, lower, upper) = (made(&A, &Z), made(&A, &m), made(&m, &Z));
    let (v, l, u) = (volume(&whole, "whole"), volume(&lower, "lower"), volume(&upper, "upper"));
    assert!(close(l + u, v, 1e-7), "{l} + {u} = {} for {v}", l + u);
    one_end(&end_net(&lower, true), &end_net(&upper, false), "the middle loop");
    one_end(&end_net(&lower, false), &end_net(&whole, false), "the first loop");
    one_end(&end_net(&upper, true), &end_net(&whole, true), "the second loop");
}

/// The two halves combine into one closed solid of the whole's volume, with nothing left of the face
/// between them: the ten walls, or five where the halves of a wall are joined, and the two ends.
#[test]
fn two_lofts_on_one_bent_loop_combine_without_a_sliver() {
    let m = middles();
    let made = |a: &[[f64; 3]], b: &[[f64; 3]]| loft(&[ring(a, 0, false), ring(b, 0, false)]).unwrap().0;
    let (lower, upper) = (made(&A, &m), made(&m, &Z));
    let halves = volume(&lower, "lower") + volume(&upper, "upper");
    for (a, b) in [(&lower, &upper), (&upper, &lower)] {
        let one = crate::boolean(a, b, crate::BoolOp::Union).unwrap().unwrap();
        let v = volume(&one, "combined");
        assert!(close(v, halves, 1e-6), "{v} for {halves}");
        let faces = one.record().faces.len();
        assert!(faces == 12 || faces == 7, "{faces} faces");
        assert_eq!(one.record().shells.len(), 1, "one shell");
    }
}

/// An end is the loop's alone, whatever stands on it. The loop A closed by a flat polygon straight
/// over it at 30 and at 300 has upright walls, so the second body is the first and a prism of the
/// loop's shadow 270 high: 184.3545336821 · 270 = 49775.7240942 (the shadow's area by the shoelace
/// formula). A tolerance by the body's size was over eight times the first's in the second. The end
/// is the same surface in both, and
///
/// - with the loop drawn from another corner, or the other way round,
/// - with the sections the other way up in the list, the loop the last one,
/// - under a polygon of six corners, for which the loft cuts one of the loop's lines in two. The sixth
///   stands off the middle of the second side by a tenth of the side's length L. The wall there leaves
///   the upright one by a tenth of L at the corner, evenly less down to the loop and along to the side's
///   ends, so it adds L · L/10 · h/4, h the height over the line's middle (half of L · L/10 all along,
///   and half of that from the loop up),
/// - with a third section past the flat one,
/// - moved by (100, -50, 20) with everything, when it is moved back.
#[test]
fn the_end_over_a_loop_is_the_same_under_any_loft() {
    let on = |sections: &[SpaceLoftSection]| loft(sections).unwrap().0;
    let low = on(&[ring(&A, 0, false), flat(&A, 30.0)]);
    let high = on(&[ring(&A, 0, false), flat(&A, 300.0)]);
    let between = volume(&high, "300") - volume(&low, "30");
    assert!(close(between, 49775.7240942, 1e-7), "{between}");
    let want = end_net(&low, false);
    one_end(&end_net(&high, false), &want, "300 high");
    for from in 0..5 {
        for back in [false, true] {
            let b = on(&[ring(&A, from, back), flat(&A, 30.0)]);
            one_end(&end_net(&b, false), &want, &format!("from corner {from}, back {back}"));
        }
    }
    let b = on(&[flat(&A, 30.0), ring(&A, 0, false)]);
    one_end(&end_net(&b, true), &want, "the last section");
    let mut six = A.to_vec();
    let [mx, my, mz] = std::array::from_fn(|i| 0.5 * (A[1][i] + A[2][i]));
    let (dx, dy) = (A[2][0] - A[1][0], A[2][1] - A[1][1]);
    six.insert(2, [mx + 0.1 * dy, my - 0.1 * dx, mz]);
    let b = on(&[ring(&A, 0, false), flat(&six, 30.0)]);
    let start = caps(&b)[0];
    let around = b.record().edges.iter().filter(|e| e.uses.iter().any(|u| u.face as usize == start)).count();
    assert_eq!(around, 6, "a line of the loop is cut in two");
    let more = 0.1 * (dx * dx + dy * dy) * (30.0 - mz) / 4.0;
    assert!(close(volume(&b, "six"), volume(&low, "30") + more, 1e-7));
    one_end(&end_net(&b, false), &want, "with a line cut in two");
    let b = on(&[ring(&A, 0, false), flat(&A, 30.0), ring(&Z.map(|[x, y, z]| [x, y, z + 40.0]), 0, false)]);
    one_end(&end_net(&b, false), &want, "with a third section");
    let by = [100.0, -50.0, 20.0];
    let there = A.map(|p| std::array::from_fn(|i| p[i] + by[i]));
    let b = on(&[ring(&there, 0, false), flat(&there, 50.0)]);
    let home: Vec<Vec<Vec3>> = end_net(&b, false).iter().map(|row| row.iter().map(|p| *p - Vec3::from(by)).collect()).collect();
    one_end(&home, &want, "moved");
}

/// Loops that sit exactly on the edge of a choice the fit makes, so that rounding made it: a rhombus
/// whose diagonals are 86 and 64.5 (its box is 3/4 as wide as long: 6 or 7 spans beside 8), one with
/// diagonals 40 and 20 turned by 3-4-5 (16 or 17 beside 32), and a rectangle bent up and down on a plane
/// at 45 degrees (its normal either way). Lofted to the same loop moved along its normal, each has one
/// end surface from every corner and both ways round. The corner drawn first gave two of them, up to
/// 0.04, 0.1 and 0.18 apart.
#[test]
fn a_loop_on_the_edge_of_a_choice_has_one_end_from_every_corner() {
    let cases = [
        ([[93.0, 6.0, -43.0], [50.0, 38.25, -49.0], [7.0, 6.0, -43.0], [50.0, -26.25, -49.0]], [0.0, 0.0, 60.0]),
        ([[52.0, 10.1, 40.3], [30.0, 6.1, 35.3], [20.0, -13.9, 40.3], [42.0, -9.9, 35.3]], [0.0, 0.0, 60.0]),
        ([[-15.0, -20.0, 53.0], [-81.0, -74.0, 53.0], [-75.0, -80.0, 13.0], [-21.0, -14.0, 13.0]], [60.0, -60.0, 0.0]),
    ];
    for (corners, by) in cases {
        let there: [[f64; 3]; 4] = corners.map(|p| std::array::from_fn(|i| p[i] + by[i]));
        let made = |from: usize, back: bool| loft(&[ring(&corners, from, back), ring(&there, from, back)]).unwrap().0;
        let want = end_net(&made(0, false), false);
        for from in 0..4 {
            for back in [false, true] {
                one_end(&end_net(&made(from, back), false), &want, &format!("{corners:?} from {from}, back {back}"));
            }
        }
    }
}

/// Two loops of eight corners, about 200 across, that the fit follows only to about twice a millionth of
/// their size. A loft ten times as long as the loop allowed that by its own size, and a short one
/// was refused; both are made now, with one end surface. Under the loop's flat shadow at 60 and at 2000 the
/// walls are upright, so the second loft is the first and a prism of the shadow 1940 high: its area, by
/// the shoelace formula, is 21939.5 and 22763.
#[test]
fn a_loop_of_eight_corners_is_closed_in_a_short_loft_as_in_a_long_one() {
    let first = [[93.0, 0.0, 29.0], [62.0, 43.0, -22.0], [4.0, 89.0, 15.0], [-66.0, 74.0, -30.0]];
    let first = [first, [[-80.0, -11.0, 23.0], [-82.0, -56.0, 16.0], [17.0, -88.0, -19.0], [71.0, -49.0, -25.0]]].concat();
    let second = [[98.0, -19.0, 2.0], [61.0, 62.0, 30.0], [-8.0, 99.0, 12.0], [-54.0, 57.0, -19.0]];
    let second = [second, [[-98.0, -8.0, -19.0], [-67.0, -60.0, 19.0], [-9.0, -92.0, -21.0], [43.0, -63.0, -21.0]]].concat();
    for (corners, area) in [(first, 21939.5), (second, 22763.0)] {
        let on = |z: f64| loft(&[ring(&corners, 0, false), flat(&corners, z)]).unwrap_or_else(|e| panic!("{z}: {e}")).0;
        let (low, high) = (on(60.0), on(2000.0));
        let between = volume(&high, "2000") - volume(&low, "60");
        assert!(close(between, area * 1940.0, 1e-7), "{between}");
        one_end(&end_net(&high, false), &end_net(&low, false), "60 and 2000 high");
    }
}

/// A loop of twelve corners, about 195 across, with a side of 0.1 (0.06 by 0.08, level): no grid follows
/// it within 1e-5 of its size (0.0019), so its end is held to a twentieth of that side, 0.005, and lies
/// about 0.0026 off it (by a separate reckoning of the fit), which the loft says. Its edges hold twice the
/// tolerance, 0.01, and it closes: twelve walls and two ends on 36 edges, each between two faces, the
/// side of 0.1 still there at both ends with its two corners apart. Under the loop's flat shadow at 60 and
/// at 260 the walls are upright, so the second loft is the first and a prism 200 high of the shadow's
/// area, 24100.62 by the shoelace formula.
///
/// Another such loop, which no grid follows within 0.005 (0.012 at best), is refused.
#[test]
fn a_loose_end_beside_a_short_side_still_meets_the_walls() {
    let held = [[99.0, 6.0, -15.0], [98.94, 6.08, -15.0], [75.0, 34.0, -12.0], [41.0, 84.0, -1.0], [0.0, 91.0, 5.0], [-60.0, 70.0, 7.0]];
    let held =
        [held, [[-92.0, 22.0, -6.0], [-81.0, -29.0, -17.0], [-46.0, -63.0, -2.0], [-5.0, -96.0, 15.0], [31.0, -84.0, -14.0], [78.0, -49.0, -9.0]]];
    let held: Vec<[f64; 3]> = held.concat();
    let made = |z: f64| {
        let (b, _, loose) = loft_space_solid(&[ring(&held, 0, false), flat(&held, z)], &[vec![], vec![]], false).unwrap();
        let [(0, off)] = loose[..] else { panic!("{z}: one loose end, at the first section: {loose:?}") };
        assert!(off > 0.0019 && off <= 0.005, "{z}: {off}");
        let v = solid(&b, 14, 36, "a short side");
        let r = b.record();
        let start = caps(&b)[0] as u32;
        let around: Vec<_> = r.edges.iter().filter(|e| e.uses.iter().any(|u| u.face == start)).collect();
        assert_eq!(around.len(), 12, "{z}");
        assert!(around.iter().all(|e| e.tolerance >= off), "{z}: an edge that claims less than the gap");
        let long = |e: &solidcore_record::brep::Edge| {
            let [p, q] = e.vertices.map(|v| Vec3::from(r.vertices[v as usize].point));
            p.dist(q)
        };
        let short: Vec<f64> = r.edges.iter().map(long).filter(|l| *l < 1.0).collect();
        assert_eq!(short.len(), 2, "{z}: {short:?}");
        assert!(short.iter().all(|l| (l - 0.1).abs() < 1e-6), "{z}: {short:?}");
        v
    };
    let between = made(260.0) - made(60.0);
    assert!(close(between, 24100.62 * 200.0, 1e-6), "{between}");
    let past = [[92.0, -13.0, 5.0], [91.94, -12.92, 5.0], [78.0, 55.0, -14.0], [50.0, 86.0, -26.0], [-13.0, 90.0, 27.0], [-52.0, 77.0, -25.0]];
    let past =
        [past, [[-86.0, 27.0, 21.0], [-93.0, -15.0, -21.0], [-67.0, -73.0, 21.0], [-20.0, -73.0, -28.0], [37.0, -66.0, 17.0], [85.0, -44.0, 26.0]]];
    let past: Vec<[f64; 3]> = past.concat();
    let refused = loft(&[ring(&past, 0, false), flat(&past, 60.0)]).unwrap_err();
    assert!(matches!(&refused, KernelError::Failed(m) if m.contains("over section 1 could not be closed")), "{refused:?}");
}

/// Five corners, about 2860 across: the first tolerance, 1e-6 of that, is 0.0029, and the end within it lies
/// about 0.0022 off its loop, by a separate reckoning of the fit. The loft says so, though the end is not
/// fitted loosely for its size. The end over the flat section is a plane, and nothing is said of it.
#[test]
fn an_end_within_the_tolerance_of_a_large_loop_says_how_far_off_it_is() {
    let corners = [[1500.0, 0.0, -80.0], [460.0, 1430.0, -80.0], [-1210.0, 880.0, -80.0], [-1210.0, -880.0, 60.0], [460.0, -1430.0, -210.0]];
    let (_, _, fitted) = loft_space_solid(&[ring(&corners, 0, false), flat(&corners, 3000.0)], &[vec![], vec![]], false).unwrap();
    let [(0, off)] = fitted[..] else { panic!("one fitted end, at the first section: {fitted:?}") };
    assert!(off > 0.001 && off < 0.0029, "{off}");
}

/// Eleven corners, about 201 across, that no grid follows closer than about 0.0006 (0.0009 with the notches of
/// the tests cut), by a separate reckoning of the fit: the end is taken at 1e-5 of the size, about 0.002, and
/// sewn across ten times that. It stays within the loop's own heights. The shadow's area is 24254.5 by the shoelace
/// formula.
const WAVY: [[f64; 3]; 11] = [
    [92.0, -13.0, -16.0],
    [78.0, 55.0, 8.0],
    [50.0, 86.0, 15.0],
    [-13.0, 90.0, 23.0],
    [-52.0, 77.0, 17.0],
    [-86.0, 27.0, -22.0],
    [-93.0, -15.0, 24.0],
    [-67.0, -73.0, -20.0],
    [-20.0, -73.0, -3.0],
    [37.0, -66.0, 21.0],
    [85.0, -44.0, 4.0],
];

/// [`WAVY`] seen from above, but its heights go up and down so much from corner to corner that a smooth surface
/// through it rises to about 640 inside, by the same reckoning.
const JAGGED: [[f64; 3]; 11] = [
    [92.0, -13.0, 5.0],
    [78.0, 55.0, -14.0],
    [50.0, 86.0, -26.0],
    [-13.0, 90.0, 27.0],
    [-52.0, 77.0, -25.0],
    [-86.0, 27.0, 21.0],
    [-93.0, -15.0, -21.0],
    [-67.0, -73.0, 21.0],
    [-20.0, -73.0, -28.0],
    [37.0, -66.0, 17.0],
    [85.0, -44.0, 26.0],
];

/// Six corners about 189 across, the first at the height `z`. A smooth surface through them rises past them by a
/// share of their height that grows as `z` falls: 0.085 at -14, 0.096 at -15, 0.109 at -16, by the same reckoning.
/// Seen from above it is 16697.5 by the shoelace formula.
fn rising(z: f64) -> [[f64; 3]; 6] {
    [[75.0, 46.0, z], [-5.0, 93.0, -14.0], [-47.0, 48.0, 14.0], [-73.0, -23.0, -16.0], [18.0, -95.0, -18.0], [52.0, -49.0, -6.0]]
}

/// `corners` with one more, off the middle of the side from corner 1 to 2 by a tenth of its length in plan.
fn one_more(corners: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let (p, q) = (corners[1], corners[2]);
    let mut more = corners.to_vec();
    more.insert(2, [0.5 * (p[0] + q[0]) + 0.1 * (q[1] - p[1]), 0.5 * (p[1] + q[1]) - 0.1 * (q[0] - p[0]), 0.5 * (p[2] + q[2])]);
    more
}

/// What a loft refused for its end over section `section` says from there on, and how far that end would run past
/// the section and how high the section is.
fn runs_past(sections: &[SpaceLoftSection], section: usize, what: &str) -> (String, [f64; 2]) {
    let refused = loft(sections).map(|(b, _)| measure(&b).unwrap().volume).unwrap_err();
    let KernelError::Failed(said) = &refused else { panic!("{what}: {refused:?}") };
    let start = format!("the loft's end over section {section} would run ");
    let said = said.strip_prefix(&start).unwrap_or_else(|| panic!("{what}: {said}"));
    assert!(said.contains("make the section flatter or give it fewer turns"), "{what}: {said}");
    let (distance, rest) = said.split_once(" mm past that section, which is ").unwrap();
    let (height, _) = rest.split_once(" mm high").unwrap();
    (said.to_string(), [distance, height].map(|n| n.parse().unwrap()))
}

/// An end that would run far past its loop is refused by name, not made into a closed solid that is not the part:
/// over [`JAGGED`] it would rise about 607 past a loop 63.5 high. The answer is the loop's alone: the same from other
/// corners and either way round, as first or last section, in a short loft as in a long one, and under a polygon of
/// twelve corners, for which the loft cuts one of the loop's lines in two.
#[test]
fn an_end_that_would_run_far_past_its_loop_is_refused() {
    let (said, [distance, height]) = runs_past(&[ring(&JAGGED, 0, false), flat(&JAGGED, 800.0)], 1, "jagged");
    assert!(close(distance, 607.0, 0.02) && close(height, 63.51, 1e-3), "{said}");
    for from in [0, 4, 9] {
        for back in [false, true] {
            let what = format!("from {from}, back {back}");
            assert_eq!(runs_past(&[ring(&JAGGED, from, back), flat(&JAGGED, 800.0)], 1, &what).0, said, "{what}");
        }
    }
    let cut = one_more(&JAGGED);
    for (sections, section, what) in [
        ([ring(&JAGGED, 0, false), flat(&JAGGED, 60.0)], 1, "a short loft"),
        ([ring(&JAGGED, 0, false), flat(&cut, 800.0)], 1, "a side cut in two"),
        ([flat(&JAGGED, -60.0), ring(&JAGGED, 0, false)], 2, "the last section"),
    ] {
        assert_eq!(runs_past(&sections, section, what).0, said, "{what}");
    }
}

/// The line is a tenth of the loop's height. [`rising`] at -15 stays just under it and is made, from every corner and
/// either way round, 200 more of height adding the shadow's area times 200; at -16 it is just over, and refused
/// alike from every corner, either way round and with a side cut in two.
///
/// A nearly flat loop is made whatever the share is: at a hundredth of its heights the same loop is 0.28 high, and
/// its end rises about 0.17 past it, under 0.002 of the loop's size. At a tenth, 2.8 high, it would rise about 1.07.
#[test]
fn an_end_may_run_past_its_loop_by_a_tenth_of_its_height() {
    let area = 16697.5;
    let (under, over) = (rising(-15.0), rising(-16.0));
    let made =
        |corners: &[[f64; 3]], from: usize, back: bool, z: f64| volume(&loft(&[ring(corners, from, back), flat(corners, z)]).unwrap().0, "under");
    let low = made(&under, 0, false, 60.0);
    let between = made(&under, 0, false, 260.0) - low;
    assert!(close(between, area * 200.0, 1e-6), "{between}");
    let (said, [distance, height]) = runs_past(&[ring(&over, 0, false), flat(&over, 60.0)], 1, "over");
    assert!(close(distance, 3.04, 0.02) && close(height, 28.014, 1e-3), "{said}");
    for from in 0..6 {
        for back in [false, true] {
            let what = format!("from {from}, back {back}");
            assert!(close(made(&under, from, back, 60.0), low, 1e-7), "{what}");
            assert_eq!(runs_past(&[ring(&over, from, back), flat(&over, 60.0)], 1, &what).0, said, "{what}");
        }
    }
    loft(&[ring(&under, 0, false), flat(&one_more(&under), 60.0)]).unwrap();
    assert_eq!(runs_past(&[ring(&over, 0, false), flat(&one_more(&over), 60.0)], 1, "cut").0, said);

    let lower = |by: f64| over.map(|[x, y, z]| [x, y, z * by]);
    let between = made(&lower(0.01), 0, false, 260.0) - made(&lower(0.01), 0, false, 60.0);
    assert!(close(between, area * 200.0, 1e-6), "nearly flat: {between}");
    let (said, [distance, _]) = runs_past(&[ring(&lower(0.1), 0, false), flat(&lower(0.1), 60.0)], 1, "a tenth");
    assert!(close(distance, 1.07, 0.02), "{said}");
}

/// Only a solid's end is refused. Surface Loft makes the six walls on the loop a solid loft refuses, and Patch
/// closes them over it as before: by patches about a middle, or by the one surface, and then it says how far that
/// runs past the loop.
#[test]
fn a_patch_over_a_loop_no_loft_ends_on_is_still_made() {
    let over = rising(-16.0);
    let sections = [ring(&over, 0, false), flat(&over, 60.0)];
    runs_past(&sections, 1, "the solid");
    let walls = crate::loft_sheet_space_with_rails(&sections, &[], crate::RailFit::Scale).unwrap();
    assert_eq!((walls.is_surface(), walls.face_count()), (true, 6));
    let sides: Vec<Vec3> = (0..6).map(|k| (Vec3::from(over[k]) + Vec3::from(over[(k + 1) % 6])) * 0.5).collect();
    let (patch, report) = crate::patch_edges_report(&walls, &sides, &crate::PatchSpec::default()).unwrap();
    assert!(patch.is_surface() && (report.general || report.past.is_some()), "{report:?}");
}

fn too_near(sections: &[SpaceLoftSection], apart: &str) {
    let refused = loft(sections).unwrap_err();
    assert!(matches!(&refused, KernelError::Failed(m) if m.starts_with(&format!("the loft has two corners only {apart} mm apart"))), "{refused:?}");
}

/// A small round in a loop has no corners, so it does not hold the end's fit back, but it has two ends
/// that must not be sewn into one. The first corner of [`WAVY`] is rounded by an arc that leaves both
/// its lines `d` from it. With u and v the lines' unit directions from the corner, the arc's ends are
/// d |u - v| apart: 0.0088 for d = 0.005, less than half of what the ends are sewn across, which is refused by name.
/// For d = 5 they are 8.8 apart, and the loft to the same loop 60 up is the shadow's area times 60:
/// 24254.5 less what the round cuts off, d r - r² (π - θ) / 2 in the lines' plane, θ the angle between
/// them and r = d tan(θ / 2), times the slope of that plane's normal to the vertical.
#[test]
fn a_round_shorter_than_the_ends_are_sewn_across_is_refused() {
    let corner = |k: usize| Vec3::from(WAVY[k]);
    let c = corner(0);
    let (u, v) = ((corner(10) - c).normalized().unwrap(), (corner(1) - c).normalized().unwrap());
    let angle = u.cross(v).len().det_atan2(u.dot(v));
    let half = 0.5 * angle;
    let rounded = |d: f64, up: f64| {
        let lift = Vec3::new(0.0, 0.0, up);
        let (a, b) = (c + u * d + lift, c + v * d + lift);
        let center = c + (u + v).normalized().unwrap() * (d / half.det_cos()) + lift;
        let axis = (a - center).cross(b - center).normalized().unwrap();
        let line = |p: Vec3, q: Vec3| PointPiece::Polyline(vec![p, q]);
        let mut pieces = vec![PointPiece::Spans(vec![PathSeg::Arc { a, center, axis, angle: PI - angle }]), line(b, corner(1) + lift)];
        pieces.extend((1..10).map(|k| line(corner(k) + lift, corner(k + 1) + lift)));
        pieces.push(line(corner(10) + lift, a));
        SpaceLoftSection::Space(PointPath { pieces })
    };
    let (b, _) = loft(&[rounded(5.0, 0.0), rounded(5.0, 60.0)]).unwrap();
    let r = 5.0 * half.det_sin() / half.det_cos();
    let cut = (5.0 * r - 0.5 * r * r * (PI - angle)) * u.cross(v).normalized().unwrap().z.abs();
    let got = volume(&b, "rounded by 5");
    assert!(close(got, (24254.5 - cut) * 60.0, 1e-6), "{got}");
    too_near(&[rounded(0.005, 0.0), rounded(0.005, 60.0)], "0.0088");
}

/// The ends' sewing reaches the whole body, so a short edge at the other end counts too: [`WAVY`] is
/// lofted to its flat shadow at 60 and 260 (200 more of height add its area times 200), but not to the shadow with its first
/// corner cut by a side of 0.01 (0.006 by 0.008).
#[test]
fn a_short_side_at_the_other_end_from_a_loose_one_is_refused() {
    let on = |z: f64| volume(&loft(&[ring(&WAVY, 0, false), flat(&WAVY, z)]).unwrap().0, "wavy");
    let between = on(260.0) - on(60.0);
    assert!(close(between, 24254.5 * 200.0, 1e-6), "{between}");
    let mut cut = WAVY.to_vec();
    cut.insert(1, [91.994, -12.992, -16.0]);
    too_near(&[ring(&WAVY, 0, false), flat(&cut, 60.0)], "0.0100");
    too_near(&[flat(&cut, -60.0), ring(&WAVY, 0, false)], "0.0100");
}

/// Two corners of one loop with no side between them are kept apart as well. A notch in the side of
/// [`WAVY`] from (37, -66, 21) to (85, -44, 4) is 10 deep, square to the side in plan, 10 wide at its
/// bottom and `mouth` wide where it opens, about the side's middle (61, -55, 12.5), widths along the side.
/// Its shortest side is 10, and no grid follows the loop within the first tolerance. A mouth of 0.01 is
/// refused by name: nearest are its corners in the flat shadow, 0.01 s = 0.0095 apart, s the
/// side's length in plan over its length. With a mouth of 10, 200 more of height add the shadow's area
/// times 200: 24254.5 less the notch's 10 s · 10.
#[test]
fn a_notch_with_a_mouth_narrower_than_the_ends_are_sewn_across_is_refused() {
    let along = Vec3::new(48.0, 22.0, -17.0).normalized().unwrap();
    let s = Vec3::new(along.x, along.y, 0.0).len();
    let inwards = Vec3::new(-along.y, along.x, 0.0) * (10.0 / s);
    let notched = |mouth: f64| {
        let middle = Vec3::new(61.0, -55.0, 12.5);
        let notch = [middle - along * (0.5 * mouth), middle + inwards - along * 5.0, middle + inwards + along * 5.0, middle + along * (0.5 * mouth)];
        let mut corners = WAVY.to_vec();
        corners.splice(10..10, notch.map(|p| [p.x, p.y, p.z]));
        corners
    };
    let wide = notched(10.0);
    let on = |z: f64| volume(&loft(&[ring(&wide, 0, false), flat(&wide, z)]).unwrap().0, "a wide mouth");
    let between = on(260.0) - on(60.0);
    assert!(close(between, (24254.5 - 100.0 * s) * 200.0, 1e-6), "{between}");
    let narrow = notched(0.01);
    too_near(&[ring(&narrow, 0, false), flat(&narrow, 60.0)], "0.0095");
}

/// A corner near the middle of a side it does not end is kept off it as well, though no two corners are
/// near: the sewing would split the side there. A notch in the same side of [`WAVY`], widths t along the
/// side from its middle and w square to it in plan, runs (4, 0), (4, 4), (-10, `off`), (-10, 10), (14, 10),
/// (14, 0): its third corner is `off` from the side, which runs on from t = -27.7 to 4 there, and 8 or more
/// from every other corner. The fit follows the loop within 0.0007 (by the separate reckoning), so it is
/// taken at 1e-5 of the size and sewn across about 0.02.
///
/// `off` = 0.01 is refused by name, at the other end from the loose one too. With `off` = 2, 200 more of height
/// add the shadow's area times 200: 24254.5 less the notch's 24 · 10 - 14 (2 + 4) / 2 = 198, times s, the
/// side's length in plan over its length.
#[test]
fn a_corner_near_the_middle_of_another_side_is_refused() {
    let along = Vec3::new(48.0, 22.0, -17.0).normalized().unwrap();
    let s = Vec3::new(along.x, along.y, 0.0).len();
    let inwards = Vec3::new(-along.y, along.x, 0.0) * (1.0 / s);
    let hooked = |off: f64| {
        let at = |t: f64, w: f64| Vec3::new(61.0, -55.0, 12.5) + along * t + inwards * w;
        let notch = [at(4.0, 0.0), at(4.0, 4.0), at(-10.0, off), at(-10.0, 10.0), at(14.0, 10.0), at(14.0, 0.0)];
        let mut corners = WAVY.to_vec();
        corners.splice(10..10, notch.map(|p| [p.x, p.y, p.z]));
        corners
    };
    let clear = hooked(2.0);
    let on = |z: f64| volume(&loft(&[ring(&clear, 0, false), flat(&clear, z)]).unwrap().0, "2 off the side");
    let between = on(260.0) - on(60.0);
    assert!(close(between, (24254.5 - 198.0 * s) * 200.0, 1e-6), "{between}");
    let near = hooked(0.01);
    for sections in [[ring(&near, 0, false), flat(&near, 60.0)], [flat(&near, -60.0), ring(&near, 0, false)]] {
        let refused = loft(&sections).unwrap_err();
        let want = "the loft has a corner or side only 0.0100 mm from another side it does not meet";
        assert!(matches!(&refused, KernelError::Failed(m) if m.starts_with(want)), "{refused:?}");
    }
}

/// The least distance between two points, whichever axis it is along and whatever order they come in.
#[test]
fn the_nearest_two_of_several_points() {
    let v = Vec3::new;
    let points = vec![v(0.0, 0.0, 0.0), v(5.0, 0.0, 0.0), v(0.5, 40.0, 0.0), v(9.0, 0.0, 3.0), v(1.0, 0.0, 30.0), v(0.25, 40.0, 1.0)];
    // (0.5, 40, 0) to (0.25, 40, 1): the root of 1/16 + 1
    let want = 1.0625f64.sqrt();
    assert!((cad_geom::close_points::nearest_two(points.clone()) - want).abs() < 1e-15);
    assert!((cad_geom::close_points::nearest_two(points.into_iter().rev().collect()) - want).abs() < 1e-15);
    assert!(cad_geom::close_points::nearest_two(vec![v(1.0, 2.0, 3.0)]).is_infinite());
}

/// A flat end among bent ones is still its exact plane, also where its loop is one round curve with no
/// corner: a circle of radius 10 under a bent square.
#[test]
fn a_round_flat_end_under_a_bent_loop_is_a_plane() {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let circle = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: 2.0 * PI };
    let (b, _) = loft(&[SpaceLoftSection::Planar { plane, segs: vec![circle] }, quad(5.0, 20.0, 1.0, 0, false)]).unwrap();
    volume(&b, "round to bent");
    let [start, end] = caps(&b);
    assert!(matches!(b.record().faces[start].surface, Surface::Plane { .. }));
    assert!(!matches!(b.record().faces[end].surface, Surface::Plane { .. }));
}

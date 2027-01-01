//! Sections with free-form segments held between two outlines: simple, closed and the right way round.
use super::*;
use cad_geom::det::DetMath;

use crate::segments::{Boxed, area, inside};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

/// The point at `t` of the cubic over `c`.
fn point(c: &[Vec2; 4], t: f64) -> Vec2 {
    Seg2::Cubic { p0: c[0], p1: c[1], p2: c[2], p3: c[3] }.point_at(t)
}

/// A curve of one cubic span, over `c`, read exactly.
fn curve(c: &[Vec2]) -> WallCurve {
    WallCurve::of_spline(&[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], c, 0.0).unwrap()
}

/// A plate's outline of three lines and a cubic, the curve a whole span of a profile.
fn nosed(c: [Vec2; 4], holes: Vec<Loop2>) -> (Region2, WallCurve) {
    let outer = Loop2 {
        segs: vec![
            Seg2::Line { a: v(0.0, c[0].y), b: c[0] },
            Seg2::Cubic { p0: c[0], p1: c[1], p2: c[2], p3: c[3] },
            Seg2::Line { a: c[3], b: v(0.0, c[3].y) },
            Seg2::Line { a: v(0.0, c[3].y), b: v(0.0, c[0].y) },
        ],
    };
    (Region2 { outer, holes }, curve(&c))
}

fn boxed(regions: &[Region2]) -> Vec<Boxed> {
    regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(|s| (*s, s.bounds())).collect()
}

/// Whether no two segments of the loops meet but neighbours at their shared end.
fn is_simple(regions: &[Region2]) -> bool {
    let loops: Vec<&Loop2> = regions.iter().flat_map(Region2::loops).collect();
    for (i, x) in loops.iter().enumerate() {
        for (j, y) in loops.iter().enumerate() {
            for (a, s) in x.segs.iter().enumerate() {
                for (b, t) in y.segs.iter().enumerate() {
                    if (i, a) >= (j, b) {
                        continue;
                    }
                    let next = i == j && (b == (a + 1) % x.segs.len() || a == (b + 1) % x.segs.len());
                    let shared =
                        [s.start(), s.end()].into_iter().filter(|p| t.start().dist(*p) < 1e-9 || t.end().dist(*p) < 1e-9).collect::<Vec<_>>();
                    if meetings(s, t).any(|p| !(next && shared.iter().any(|q| q.dist(p) < 1e-6))) {
                        return false;
                    }
                }
            }
        }
    }
    true
}

const NOSE: [Vec2; 4] = [Vec2::new(5.0, -5.0), Vec2::new(10.0, -3.0), Vec2::new(10.0, 3.0), Vec2::new(5.0, 5.0)];

/// A plate's outline with a spline nose is held between two simple outlines, of lines and arcs: the
/// curve between them, the area of the one more than the plate's and of the other less, by no more
/// than the band along the nose.
#[test]
fn an_outline_with_a_spline_side_is_held_between_two_simple_ones() {
    let (region, profile) = nosed(NOSE, Vec::new());
    let band = 1e-5;
    let (outer, inner) = bounded(std::slice::from_ref(&region), &[profile], band).unwrap();
    for side in [&outer, &inner] {
        assert!(side.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).all(|s| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })));
        assert!(is_simple(side));
        // Each loop closes.
        for l in side.iter().flat_map(Region2::loops) {
            for (k, s) in l.segs.iter().enumerate() {
                assert!(s.end().dist(l.segs[(k + 1) % l.segs.len()].start()) < 1e-9);
            }
        }
    }
    let (o, i) = (boxed(&outer), boxed(&inner));
    // (Points off the pieces' ends, which both outlines pass through.)
    for k in 1..1000 {
        let q = point(&NOSE, (f64::from(k) + 0.37) / 1000.0);
        assert!(inside(q, &o) && !inside(q, &i), "{q:?}");
    }
    let (a, ao, ai) = (area(&region.outer), area(&outer[0].outer), area(&inner[0].outer));
    let long = Seg2::Cubic { p0: NOSE[0], p1: NOSE[1], p2: NOSE[2], p3: NOSE[3] }.length();
    assert!(ai < a && a < ao && ao - ai < band * long, "{ai} {a} {ao}");
}

/// A hole a rounding error inside the curved side lies in its band: no outline that lies in the part
/// can be made, and the section is refused. Further in, it stays a hole of both.
#[test]
fn a_hole_in_the_band_of_a_curved_side_is_refused() {
    let x = point(&NOSE, 0.5).x;
    for (off, kept) in [(1e-11, false), (0.5, true)] {
        let hole = Loop2::polygon(&[v(x - off - 0.2, -0.1), v(x - off - 0.2, 0.1), v(x - off, 0.1), v(x - off, -0.1)]);
        assert!(area(&hole) < 0.0);
        let (region, profile) = nosed(NOSE, vec![hole]);
        let held = bounded(std::slice::from_ref(&region), &[profile], 1e-5);
        assert_eq!(held.is_some(), kept, "{off}");
        if let Some((outer, inner)) = held {
            assert_eq!((outer[0].holes.len(), inner[0].holes.len()), (1, 1));
            assert!(!inside(v(x - off - 0.1, 0.0), &boxed(&inner)));
        }
    }
}

/// A segment that is not the trace of a profile's curve leaves the section unread.
#[test]
fn a_curve_no_wall_is_swept_from_is_refused() {
    let (region, _) = nosed(NOSE, Vec::new());
    let other = curve(&NOSE.map(|p| p + v(0.0, 1e-3)));
    assert!(bounded(&[region], &[other], 1e-5).is_none());
}

/// A gear's section of `teeth` spline teeth about the origin, each one cubic from radius 20 out to 21
/// and back, and the curves its walls are swept from.
fn toothed(teeth: u32) -> (Region2, Vec<WallCurve>) {
    let step = std::f64::consts::TAU / f64::from(teeth);
    let at = |r: f64, a: f64| v(r * a.det_cos(), r * a.det_sin());
    let roots: Vec<Vec2> = (0..teeth).map(|i| at(20.0, step * f64::from(i))).collect();
    let mut segs = Vec::new();
    let mut profiles = Vec::new();
    for ((p0, p3), i) in roots.iter().zip(roots.iter().cycle().skip(1)).zip(0..teeth) {
        let a = step * f64::from(i);
        let c = [*p0, at(21.4, a + 0.25 * step), at(21.4, a + 0.75 * step), *p3];
        segs.push(Seg2::Cubic { p0: c[0], p1: c[1], p2: c[2], p3: c[3] });
        profiles.push(curve(&c));
    }
    (Region2 { outer: Loop2 { segs }, holes: Vec::new() }, profiles)
}

/// A section of many spline walls is read with a few comparisons for each piece of its outlines, the
/// segments compared only with those near them, not each with every other; one of more pieces than are
/// read is refused before any, and its walls are told to have too many before it is cut.
#[test]
fn a_section_of_many_spline_walls_is_read_or_refused_within_a_set_amount_of_work() {
    let band = 5e-5;
    for (teeth, read) in [(20, true), (60, true), (90, true), (300, false)] {
        let (region, profiles) = toothed(teeth);
        // Its pieces, each wall held alone.
        let all: usize = region
            .outer
            .segs
            .iter()
            .zip(&profiles)
            .map(|(s, profile)| {
                let trace = [s.start(), s.point_at(0.25), s.point_at(0.5), s.point_at(0.75), s.end()];
                profile.held(trace, s.derivative(0.5), MATCH, band, usize::MAX).map_or(0, |p| p.len())
            })
            .sum();
        assert_eq!(all <= MAX_PIECES, read, "{teeth}: {all}");
        assert_eq!(too_many_pieces(&profiles, band), !read, "{teeth}");
        let mut compared = 0;
        let held = bounded_counted(std::slice::from_ref(&region), &profiles, band, &mut compared);
        assert_eq!(held.is_some(), read, "{teeth}");
        match held {
            // (Each with every other would be some (2 * pieces)^2 / 2: 30 million at 90 teeth.)
            Some((outer, _)) => assert!(compared <= 64 * outer[0].outer.segs.len(), "{teeth}: {compared}"),
            None => assert_eq!(compared, 0, "{teeth}"),
        }
    }
}

/// A plate 5 thick with its back at x = 0 and its nose one spline through `points`, from the bottom up.
fn nose_through(points: &[Vec2]) -> Body {
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut segs = vec![Seg2::Line { a: v(0.0, last.y), b: v(0.0, first.y) }, Seg2::Line { a: v(0.0, first.y), b: first }];
    let spans = solidcraft_kernel::curves::fit_beziers(points, false).unwrap();
    segs.extend(spans.into_iter().map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }));
    segs.push(Seg2::Line { a: last, b: v(0.0, last.y) });
    let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
    let one_side = |s: &Seg2, t: &Seg2| matches!((s, t), (Seg2::Cubic { .. }, Seg2::Cubic { .. }));
    let mut made = solidcraft_kernel::extrude_whole_sides(&Plane::XY, &[region], 0.0, 5.0, &one_side).unwrap();
    assert_eq!(made.len(), 1);
    made.remove(0)
}

/// Five points of a nose whose section, cut a hair more than a rounding error off square to its wall,
/// comes back in many short pieces, some more than a micrometre off the wall.
const TRACED: [Vec2; 5] = [
    Vec2::new(6.219763, -8.313435),
    Vec2::new(8.822337, -2.942969),
    Vec2::new(9.937726, 1.912027),
    Vec2::new(8.450541, 4.539123),
    Vec2::new(6.219763, 8.313435),
];

/// A section through a wall swept from a spline comes back as the wall's own curve where the plane is
/// square to it but for rounding, and else traced in many short pieces. A part whose section is traced
/// is read all the same, from its caps: without a cut by the kernel, in some hundred arcs, and with a few
/// comparisons for each.
#[test]
fn a_spline_nose_whose_section_is_traced_in_short_pieces_is_read_from_its_caps_in_a_set_amount_of_work() {
    let nose = nose_through(&TRACED);
    // As a cap's normal may be worked out: a rounding error off z.
    let plane = Plane::from_normal(crate::Vec3::ZERO, crate::Vec3::new(8.25e-17, 0.0, 1.0)).unwrap();
    let walls: Vec<WallCurve> = (0..nose.face_count()).filter_map(|f| wall_curve(&nose, f, &plane)).collect();
    assert_eq!(walls.len(), 1);
    let band = crate::BAND * nose.size();
    // Tilted by more than rounding, so that the kernel traces the wall instead of taking its own curve.
    let tilted = Plane::from_normal(crate::Vec3::ZERO, crate::Vec3::new(1e-12, 0.0, 1.0)).unwrap();
    // Its section as the kernel cuts it: more pieces than the spline's four and the three lines, and no
    // trace of the wall.
    let cut = crate::section(&nose, &tilted.offset(2.5)).unwrap();
    assert!(cut[0].outer.segs.len() > 7, "{}", cut[0].outer.segs.len());
    assert!(bounded(&cut, &walls, band).is_none());
    // Read whole, without a cut.
    let before = crate::SECTIONS_CUT.with(std::cell::Cell::get);
    let read = crate::tests::outlines(&nose);
    assert_eq!(crate::SECTIONS_CUT.with(std::cell::Cell::get) - before, 0);
    assert_eq!(read.len(), 1);
    let [layer] = read[0].layers.as_slice() else { panic!("one layer") };
    assert!(layer.curved && layer.segs.len() < 200, "{}", layer.segs.len());
    let surfaces: Vec<_> = (0..nose.face_count()).map(|f| solidcraft_kernel::face_surface(&nose, f)).collect();
    let caps = crate::capped(&nose, &surfaces, &plane.offset(5.0), 1.0).unwrap();
    assert_eq!(caps[0].outer.segs.len(), 7);
    let mut compared = 0;
    let (outer, inner) = bounded_counted(&caps, &walls, band, &mut compared).unwrap();
    assert!(compared <= 64 * outer[0].outer.segs.len(), "{compared}");
    // The curve lies between the two outlines (off the pieces' ends, which both pass through).
    let (o, i) = (boxed(&outer), boxed(&inner));
    for [p0, p1, p2, p3] in solidcraft_kernel::curves::fit_beziers(&TRACED, false).unwrap() {
        for k in 0..250 {
            let q = point(&[p0, p1, p2, p3], (f64::from(k) + 0.37) / 250.0);
            assert!(inside(q, &o) && !inside(q, &i), "{q:?}");
        }
    }
}

/// A part of one, two and three layers with a spline wall: the lowest and the highest are read from their
/// caps, one between them is cut, and each has the area its section has.
#[test]
fn only_a_layer_between_the_lowest_and_the_highest_of_a_part_with_a_spline_wall_is_cut() {
    let slab = |x: f64, lo: f64, hi: f64| {
        let outer = Loop2::polygon(&[v(x, -4.0), v(x + 2.0, -4.0), v(x + 2.0, 4.0), v(x, 4.0)]);
        solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], lo, hi).unwrap()
    };
    let with = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let one = nose_through(&[v(5.0, -5.0), v(10.0, 0.0), v(5.0, 5.0)]);
    let two = with(&one, &slab(1.0, 4.0, 8.0));
    let three = with(&two, &slab(1.5, -3.0, 1.0));
    for (part, layers, cuts) in [(one, 1, 0), (two, 2, 0), (three, 3, 1)] {
        let before = crate::SECTIONS_CUT.with(std::cell::Cell::get);
        let read = crate::tests::outlines(&part);
        assert_eq!(crate::SECTIONS_CUT.with(std::cell::Cell::get) - before, cuts, "{layers}");
        let o = read.iter().find(|o| o.plane.normal().z.abs() > 0.5).unwrap();
        assert_eq!(o.layers.len(), layers);
        for layer in &o.layers {
            let covered = |rs: &[Region2]| rs.iter().flat_map(Region2::loops).map(area).sum::<f64>();
            let cut = covered(&crate::section(&part, &o.plane.offset(0.5 * (layer.lo + layer.hi))).unwrap());
            assert!((covered(&layer.regions) - cut).abs() < 1e-3, "{layers}: {} {cut}", covered(&layer.regions));
        }
    }
}

/// A cap in two faces has an edge no section has: the part is cut, and read whole.
#[test]
fn a_part_with_a_spline_wall_and_a_cap_in_two_faces_is_cut() {
    let whole = nose_through(&[v(5.0, -5.0), v(10.0, 0.0), v(5.0, 5.0)]);
    let plane = Plane::XY;
    let cap = solidcraft_kernel::planar_faces_on(&whole, &plane.offset(5.0), crate::READ).unwrap()[0].face;
    let across = Plane { origin: crate::Vec3::new(3.0, 0.0, 0.0), x: crate::Vec3::Y, y: crate::Vec3::Z };
    let split = solidcraft_kernel::split_faces(&whole, &[cap], &solidcraft_kernel::SplitTool::Plane(across)).unwrap();
    assert_eq!(split.face_count(), whole.face_count() + 1);
    let surfaces: Vec<_> = (0..split.face_count()).map(|f| solidcraft_kernel::face_surface(&split, f)).collect();
    assert!(crate::capped(&split, &surfaces, &plane.offset(5.0), 1.0).is_none());
    // The cap below, still one face, is read; asked for as one that faces up it is not.
    assert!(crate::capped(&split, &surfaces, &plane, -1.0).is_some());
    assert!(crate::capped(&split, &surfaces, &plane, 1.0).is_none());
}

/// A line or an arc of a cap is taken only where it lies on a wall as near as a section is read: a line
/// ten times that off its wall, as a nearly straight stretch of a spline may be read, is not.
#[test]
fn a_line_or_an_arc_of_a_cap_has_to_lie_on_a_wall() {
    let outer = Loop2::polygon(&[v(0.0, 0.0), v(20.0, 0.0), v(20.0, 10.0), v(0.0, 10.0)]);
    let region = Region2 { outer, holes: vec![Loop2::circle(v(10.0, 5.0), 2.0)] };
    let part = solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[region], 0.0, 5.0).unwrap();
    let surfaces: Vec<_> = (0..part.face_count()).map(|f| solidcraft_kernel::face_surface(&part, f)).collect();
    let on = |s: Seg2| crate::on_a_wall(&s, &surfaces, &Plane::XY.offset(5.0));
    let off = 10.0 * crate::READ;
    assert!(on(Seg2::Line { a: v(20.0, 0.0), b: v(20.0, 10.0) }));
    assert!(!on(Seg2::Line { a: v(20.0, 0.0), b: v(20.0 - off, 10.0) }));
    let arc = |x: f64, radius: f64| Seg2::Arc { center: v(x, 5.0), radius, start: 0.0, sweep: -1.0 };
    assert!(on(arc(10.0, 2.0)));
    assert!(!on(arc(10.0 + off, 2.0)) && !on(arc(10.0, 2.0 + off)));
}

/// A part of two layers that is not its own mirror image: each layer is read from a cap, one of them
/// from a cap that faces against the outline's normal, and both lie where the part does, not mirrored.
#[test]
fn a_layer_read_from_a_cap_that_faces_down_lies_where_the_part_does() {
    let outer = Loop2::polygon(&[v(1.0, -4.0), v(3.0, -4.0), v(3.0, 2.0), v(1.0, 2.0)]);
    let slab = solidcraft_kernel::extrude_planar_regions(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 4.0, 8.0).unwrap();
    let part = solidcraft_kernel::boolean(&nose_through(&TRACED), &slab, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
    let before = crate::SECTIONS_CUT.with(std::cell::Cell::get);
    let read = crate::tests::outlines(&part);
    assert_eq!(crate::SECTIONS_CUT.with(std::cell::Cell::get) - before, 0);
    let o = read.iter().find(|o| o.plane.normal().z.abs() > 0.5).unwrap();
    assert_eq!(o.layers.len(), 2);
    // Whether the point (x, y, z) is in the most its layer can be, and in the least.
    let holds = |x: f64, y: f64, z: f64| {
        let p = crate::Vec3::new(x, y, z);
        let h = o.plane.height(p);
        let layer = o.layers.iter().find(|l| l.lo < h && h < l.hi).unwrap();
        let least = layer.least.as_deref().unwrap_or(layer);
        let q = o.plane.to_local(p);
        (inside(q, &boxed(&layer.regions)), inside(q, &boxed(&least.regions)))
    };
    // The nose, along its spline: a point just in from it is in the least, one just out of it is not in
    // the most.
    for [p0, p1, p2, p3] in solidcraft_kernel::curves::fit_beziers(&TRACED, false).unwrap() {
        for k in 0..50 {
            let q = point(&[p0, p1, p2, p3], (f64::from(k) + 0.37) / 50.0);
            assert_eq!(holds(q.x - 0.1, q.y, 2.5), (true, true), "{q:?}");
            assert_eq!(holds(q.x + 0.1, q.y, 2.5), (false, false), "{q:?}");
        }
    }
    // The slab on it, to one side.
    assert_eq!(holds(2.0, -3.0, 6.5), (true, true));
    assert_eq!(holds(2.0, 3.0, 6.5), (false, false));
}

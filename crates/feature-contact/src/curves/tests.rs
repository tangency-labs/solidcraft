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

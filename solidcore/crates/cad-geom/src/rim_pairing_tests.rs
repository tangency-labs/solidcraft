//! Two open rims paired square across ([`crate::rim_pairing`]): straight across clear of a bend,
//! the ends pinned, through a fold with both rims moving, and each side leaving its face within
//! its cross-section's plane.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use cad_values::Vec3;

use crate::det::DetMath as _;
use crate::rim_pairing::{leaves_from, section_leave, side_towards, square_pairing, turning};
use crate::vec_geom::Vec3Geom as _;

/// `count` fractions evenly from 0 to 1.
fn even(count: usize) -> Vec<f64> {
    (0..count)
        .map(|i| i as f64 / (count.max(2) - 1) as f64)
        .collect()
}

/// `n` points along `f` over [0, 1].
fn path(n: usize, f: impl Fn(f64) -> Vec3) -> Vec<Vec3> {
    (0..n).map(|i| f(i as f64 / (n - 1) as f64)).collect()
}

/// The point a fraction `f` of the way along the polyline `p` by arclength, and the direction
/// the polyline runs there.
fn along_polyline(p: &[Vec3], f: f64) -> (Vec3, Vec3) {
    let s: Vec<f64> = std::iter::once(0.0)
        .chain(
            p.windows(2)
                .scan(0.0, |s, w| Some(*s + w[0].dist(w[1])).inspect(|x| *s = *x)),
        )
        .collect();
    let at = |f: f64| {
        let target = f.clamp(0.0, 1.0) * s[s.len() - 1];
        let k = s.partition_point(|x| *x < target).clamp(1, p.len() - 1);
        p[k - 1] + (p[k] - p[k - 1]) * ((target - s[k - 1]) / (s[k] - s[k - 1]))
    };
    (at(f), (at(f + 1e-4) - at(f - 1e-4)).normalized().unwrap())
}

/// How far each pair's chord leans off square to the chains' mean direction, in degrees, with
/// the mean arclength of the pair.
fn leans(a: &[Vec3], b: &[Vec3], pairs: &[[f64; 2]]) -> Vec<(f64, f64)> {
    let length = |p: &[Vec3]| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let (la, lb) = (length(a), length(b));
    pairs
        .iter()
        .map(|[fa, fb]| {
            let ((pa, ta), (pb, tb)) = (along_polyline(a, *fa), along_polyline(b, *fb));
            let chord = pb - pa;
            let off = chord.dot((ta + tb).normalized().unwrap()) / chord.len();
            (
                0.5 * (fa * la + fb * lb),
                off.clamp(-1.0, 1.0).det_asin().to_degrees().abs(),
            )
        })
        .collect()
}

#[test]
fn square_pairs_meet_straight_across_and_pin_the_ends() {
    // Two parallel lines 3 apart, the second starting 5 before the first and ending 2 short of it
    // (and the same with the two swapped): away from the ends the pairs run straight across,
    // within the run-outs of three times each overhang they swing to pair the ends.
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| Vec3::new(-5.0 + 103.0 * f, 3.0, 0.0));
    for (a, b) in [(&a, &b), (&b, &a)] {
        let pairs = square_pairing(a, b).unwrap().pairs(&even(41)).unwrap().0;
        assert_eq!(
            (pairs[0], pairs[40]),
            ([0.0, 0.0], [1.0, 1.0]),
            "the ends pair"
        );
        assert!(
            pairs
                .windows(2)
                .all(|w| w[1][0] > w[0][0] && w[1][1] > w[0][1]),
            "both chains' fractions rise strictly: {pairs:?}"
        );
        let total = 0.5 * (100.0 + 103.0);
        for (m, lean) in leans(a, b, &pairs) {
            if m > 15.0 && m < total - 6.0 {
                assert!(lean < 1e-6, "square across at {m}: {lean}° off");
            }
        }
    }
}

/// An arc of radius `r` in a level plane from `start`, which lies in the direction `from` from its
/// centre, turning `degrees`.
fn arc(start: Vec3, r: f64, from: f64, degrees: f64) -> Vec<Vec3> {
    let out = |at: f64| Vec3::new(at.to_radians().det_cos(), at.to_radians().det_sin(), 0.0);
    path(2049, |f| start + (out(from + degrees * f) - out(from)) * r)
}

/// The direction the arc of [`arc`] runs in at `at` degrees, turning by `degrees`.
fn running(at: f64, degrees: f64) -> Vec3 {
    let t = at.to_radians();
    Vec3::new(-t.det_sin(), t.det_cos(), 0.0) * degrees.signum()
}

#[test]
fn blends_of_arcs_about_one_axis_end_in_planes_through_it() {
    // Blends on either side of the end meet there when both end in the plane through the axis. The
    // last two arcs are shorter than the gap between them.
    for (r0, r1, z, degrees) in [
        (13.0, 10.0, -3.0, 90.0),
        (13.0, 10.0, -3.0, -90.0),
        (30.0, 22.0, 10.0, 60.0),
        (13.0, 10.0, -3.0, 20.0),
        (6.0, 5.0, 12.0, 90.0),
    ] {
        let (a, b) = (
            arc(Vec3::new(r0, 0.0, 0.0), r0, 0.0, degrees),
            arc(Vec3::new(r1, 0.0, z), r1, 0.0, degrees),
        );
        let pairing = square_pairing(&a, &b).unwrap();
        let (pairs, spine) = pairing.pairs(&even(41)).unwrap();
        let planes = pairing.square_at_ends(&pairs, &spine).unwrap();
        for (got, at) in [(planes[0], 0.0), (planes[40], degrees)] {
            let want = running(at, degrees);
            assert!(
                got.iter().all(|n| n.dist(want) < 1e-6),
                "radius {r0} to {r1}, {degrees} degrees: at {at} the planes are square to {got:?}, not {want:?}"
            );
        }
    }
}

#[test]
fn at_an_end_each_side_leaves_square_to_its_own_chain() {
    // Two arcs that run 15 degrees apart where they start and alike where they end. What the spine
    // makes of that start is this side's: a blend that carries on past it makes something else.
    for (r, degrees) in [(30.0, 60.0), (45.0, -40.0)] {
        let apart = 15.0 * f64::signum(degrees);
        let r1 = r * degrees / (degrees - apart);
        let (a, b) = (
            arc(Vec3::ZERO, r, 0.0, degrees),
            arc(Vec3::new(-6.0, 0.0, 5.0), r1, apart, degrees - apart),
        );
        let pairing = square_pairing(&a, &b).unwrap();
        let (pairs, spine) = pairing.pairs(&even(41)).unwrap();
        let planes = pairing.square_at_ends(&pairs, &spine).unwrap();
        for (got, at) in [(planes[0], 0.0), (planes[40], degrees)] {
            let other = if at == 0.0 { apart } else { at };
            let want = [running(at, degrees), running(other, degrees)];
            assert!(
                got.iter().zip(want).all(|(n, w)| n.dist(w) < 1e-6),
                "radius {r}, {degrees} degrees: at {at} square to {got:?}, not {want:?}"
            );
        }
        let middle = planes[20];
        assert!(
            middle.iter().all(|n| n.dist(spine[20]) < 1e-12),
            "radius {r}, {degrees} degrees: half way along, one plane square to the spine, not {middle:?}"
        );
    }
}

/// A line, and 3 beside it one that climbs 2 between x = 40 and 44.
fn line_and_step() -> (Vec<Vec3>, Vec<Vec3>) {
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| {
        let x = 100.0 * f;
        let u = ((x - 40.0) / 4.0).clamp(0.0, 1.0);
        Vec3::new(x, 3.0, 2.0 * u * u * (3.0 - 2.0 * u))
    });
    (a, b)
}

/// Each pair's chord direction, with where it starts along the first chain.
fn chords(a: &[Vec3], b: &[Vec3], pairs: &[[f64; 2]]) -> Vec<(f64, Vec3)> {
    pairs
        .iter()
        .map(|[fa, fb]| {
            let (pa, pb) = (along_polyline(a, *fa).0, along_polyline(b, *fb).0);
            (pa.x, (pb - pa).normalized().unwrap())
        })
        .collect()
}

#[test]
fn square_pairs_leave_a_bend_square_to_it_and_fan_on_the_straight_chain() {
    // The climbing chain bends where the line beside it runs straight, and it is longer, so equal
    // fractions pair points that drift apart along x after the step. Square pairs meet straight
    // across 6 clear of it. Through the climb the chords run under 8.5 degrees off square to either
    // chain, so the pairs fan out on the line; neighbouring chords lean under 3.5 degrees apart.
    let (a, b) = line_and_step();
    let equal: Vec<[f64; 2]> = even(161).iter().map(|f| [*f; 2]).collect();
    let worst = |pairs: &[[f64; 2]]| {
        leans(&a, &b, pairs)
            .iter()
            .map(|(_, l)| *l)
            .fold(0.0f64, f64::max)
    };
    assert!(
        worst(&equal) > 2.0,
        "equal fractions lean after the step: {}°",
        worst(&equal)
    );
    let pairs = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap().0;
    let chords = chords(&a, &b, &pairs);
    let off = |c: Vec3, t: Vec3| c.dot(t).abs().clamp(0.0, 1.0).det_asin().to_degrees();
    let (mut off_line, mut off_climb) = (0.0f64, 0.0f64);
    for ((x, c), [_, fb]) in chords.iter().zip(&pairs) {
        if (x - 42.0).abs() > 8.0 {
            assert!(c.x.abs() < 1e-6, "straight across at x = {x}: chord {c:?}");
        }
        let (pb, tb) = along_polyline(&b, *fb);
        if pb.x > 40.0 && pb.x < 44.0 {
            (off_line, off_climb) = (off_line.max(off(*c, Vec3::X)), off_climb.max(off(*c, tb)));
        }
    }
    assert!(
        off_climb < 8.5 && off_line < 8.5,
        "through the climb the chords run {off_climb}° off square to it, {off_line}° to the line"
    );
    let lean = |c: Vec3| c.x.clamp(-1.0, 1.0).det_asin().to_degrees();
    for w in chords.windows(2) {
        assert!(
            (lean(w[0].1) - lean(w[1].1)).abs() < 3.5,
            "neighbouring chords at x = {} lean {}° and {}°",
            w[0].0,
            lean(w[0].1),
            lean(w[1].1)
        );
    }
}

#[test]
fn square_pairs_take_the_nearest_partner() {
    // Two rims over rounded box ends, each running 9 up the end, a quarter circle of radius 1, then
    // 39 along the top; the second 10 over in y and 5 higher. The end face just past the second's
    // corner turns faster than the first's top, so a chord from that top to the point level with
    // it on the end is square to their spine, 22 long; the nearest partner, straight across, is
    // the rib. Along the tops, clear of the corner, the pairs meet within 0.6 degrees of straight
    // across.
    let rim = |y: f64, top: f64| {
        path(4097, move |f| {
            let s = f * (48.0 + FRAC_PI_2);
            if s <= 9.0 {
                Vec3::new(40.0, y, top - 10.0 + s)
            } else if s <= 9.0 + FRAC_PI_2 {
                Vec3::new(
                    39.0 + (s - 9.0).det_cos(),
                    y,
                    top - 1.0 + (s - 9.0).det_sin(),
                )
            } else {
                Vec3::new(39.0 - (s - 9.0 - FRAC_PI_2), y, top)
            }
        })
    };
    let (a, b) = (rim(10.0, 10.0), rim(20.0, 15.0));
    let pairs = square_pairing(&a, &b)
        .expect("the rims pair square")
        .pairs(&even(81))
        .unwrap()
        .0;
    for (x, c) in chords(&a, &b, &pairs) {
        if x < 25.0 {
            assert!(
                c.x.abs() < 0.01,
                "straight across the tops at x = {x}: {c:?}"
            );
        }
    }
}

#[test]
fn the_pairing_finds_where_each_chain_reaches_a_point() {
    // Where either chain of the step pairs reaches a fraction of its length, the measure is where
    // that pair stands: a joint on either chain maps to the station that lands on it.
    let (a, b) = line_and_step();
    let pairing = square_pairing(&a, &b).unwrap();
    let at = even(41);
    let (pairs, _) = pairing.pairs(&at).unwrap();
    for (f, [fa, fb]) in at.iter().zip(&pairs) {
        for (side, g) in [(0, fa), (1, fb)] {
            let back = pairing.measure_at(side, *g).unwrap();
            assert!(
                (back - f).abs() < 1e-9,
                "chain {side} at {g} maps back to {back}, not {f}"
            );
        }
    }
}

#[test]
fn a_section_leaves_both_faces_within_its_plane() {
    // One face climbs along y at 37 degrees, the other is flat; the chord crosses 2.4 in x and
    // drops 4 to the flat one, square to the mean of the two directions. The section plane square
    // to that mean holds the chord and meets both chains equally far off square; each side leaves
    // its face within it, towards the other, so the cross-section's four control points lie in
    // one plane. A section plane within 30 degrees of a chain's direction leaves that side square
    // to its chain instead.
    let (c, s) = (0.8, 0.6);
    let (ta, na, tb, nb) = (
        Vec3::new(0.0, c, s),
        Vec3::new(0.0, -s, c),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let chord = Vec3::new(2.4, 4.0 * s / (1.0 + c), -4.0);
    let normal = (ta + tb).normalized().unwrap();
    assert!(chord.dot(normal).abs() < 1e-12, "the plane holds the chord");
    assert!(
        (chord.dot(ta).abs() - chord.dot(tb).abs()).abs() < 1e-12,
        "both off square alike"
    );
    let la = section_leave(na, normal, ta, chord).unwrap();
    let lb = section_leave(nb, normal, tb, chord * -1.0).unwrap();
    for (l, n, towards) in [(la, na, chord), (lb, nb, chord * -1.0)] {
        assert!(
            l.dot(n).abs() < 1e-12 && l.dot(normal).abs() < 1e-12 && l.dot(towards) > 0.0,
            "{l:?} in the face and the plane, towards the other"
        );
    }
    let (p1, p2) = (la, chord + lb);
    assert!(
        p2.dot(p1.cross(chord)).abs() < 1e-12,
        "the control points P0 = 0, {p1:?}, {p2:?}, P3 = {chord:?} lie in one plane"
    );
    let shallow = Vec3::new(0.0, 0.3, 1.0).normalized().unwrap();
    assert!(
        section_leave(nb, shallow, tb, chord).is_none(),
        "a plane 17 degrees off the chain leaves square to it"
    );
}

#[test]
fn a_direction_turns_to_the_side_another_points_to() {
    let w = Vec3::new(0.0, 1.0, 0.0);
    assert_eq!(side_towards(w, Vec3::new(1.0, 2.0, 0.0)), w);
    assert_eq!(side_towards(w, Vec3::new(1.0, -0.5, 3.0)), w * -1.0);
    assert_eq!(side_towards(w, Vec3::new(1.0, 0.0, 0.0)), w, "square to it");
}

#[test]
fn a_blend_leaves_each_rim_towards_the_other_or_the_point_it_is_aligned_to() {
    let (a, b) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 3.0, 4.0));
    let there = Vec3::new(0.0, 0.6, 0.8);
    let near = |got: Option<[Vec3; 2]>, want: [Vec3; 2]| {
        got.unwrap()
            .iter()
            .zip(want)
            .all(|(g, w)| g.dist(w) < 1e-12)
    };
    assert!(near(leaves_from([a, b], None), [there, there * -1.0]));
    let align = [Vec3::new(1.0, 0.0, 5.0), Vec3::new(9.0, 3.0, 4.0)];
    let (up, along) = (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0));
    assert!(near(leaves_from([a, b], Some(align)), [up, along]));
    assert_eq!(leaves_from([a, a], None), None, "the middles are one");
    let on_b = leaves_from([a, b], Some([align[0], b]));
    assert_eq!(on_b, None, "aligned to its own middle");
}

#[test]
fn a_section_plane_is_judged_against_the_chains_direction_at_any_length() {
    // The chain's direction comes as an edge curve's derivative: an r15 arc's is 15 long, a short
    // line's 0.01. A plane 17 degrees off the chain leaves square to it however long that is, and
    // a plane square to the chain sets the leave however short.
    let (n, other, along) = (
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let shallow = Vec3::new(0.0, 0.3, 1.0).normalized().unwrap();
    for length in [0.01, 1.0, 15.0] {
        assert!(
            section_leave(n, shallow, along * length, other).is_none(),
            "{length}: 17 degrees off the chain"
        );
        let w = section_leave(n, along, along * length, other).unwrap();
        assert!(w.dist(other) < 1e-12, "{length}: {w:?}");
    }
    assert!(
        section_leave(n, along, Vec3::new(0.0, 0.0, 0.0), other).is_none(),
        "no direction"
    );
}

/// A line, and 3 beside it one that climbs 2 between x = 40 and 41: tighter than the gap.
fn line_and_fold() -> (Vec<Vec3>, Vec<Vec3>) {
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 0.0));
    let b = path(2049, |f| {
        let x = 100.0 * f;
        let u = (x - 40.0).clamp(0.0, 1.0);
        Vec3::new(x, 3.0, 2.0 * u * u * (3.0 - 2.0 * u))
    });
    (a, b)
}

#[test]
fn square_pairs_keep_both_chains_moving_through_a_fold() {
    // A point near the fold's climb has up to four square partners. The pairs run through the
    // middle of the fold with each chain moving at least a quarter as fast as the other, never
    // standing still, and straight across clear of the climbing chain's turning (averaged over
    // 2 gaps) either side of it. Through it they fan out on the line, the line's points past the
    // climb pairing back to its top: up to 40 degrees off the chains' mean direction.
    let (a, b) = line_and_fold();
    let pairs = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap().0;
    let length = |p: &[Vec3]| p.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let (la, lb) = (length(&a), length(&b));
    for w in pairs.windows(2) {
        let (da, db) = ((w[1][0] - w[0][0]) * la, (w[1][1] - w[0][1]) * lb);
        assert!(
            da > 0.0 && db > 0.0 && da.min(db) > 0.24 * da.max(db),
            "both chains move: {da} and {db}"
        );
    }
    for ((_, lean), [fa, _]) in leans(&a, &b, &pairs).iter().zip(&pairs) {
        let x = 100.0 * fa;
        let most = if (x - 42.5).abs() > 7.5 { 1e-6 } else { 40.0 };
        assert!(*lean < most, "at x = {x}: {lean}° off square");
    }
}

#[test]
fn a_straight_chain_leaves_in_order_opposite_a_fold() {
    // Opposite the fold the line's stations bunch while the chords swing fast. Each side leaves its
    // face (the line's flat top, the climbing chain's face square to y) within the plane square to
    // its pair's spine, or square to its chain where that plane lies within 60 degrees of it, a
    // third of the chord out. Those handle points advance along each chain at least 0.3 as far as
    // the chain itself: neither row swings back.
    let (a, b) = line_and_fold();
    let (pairs, spine) = square_pairing(&a, &b).unwrap().pairs(&even(161)).unwrap();
    let leave = |n: Vec3, plane: Vec3, t: Vec3, towards: Vec3| {
        section_leave(n, plane, t, towards).unwrap_or_else(|| {
            let across = n.cross(t).normalized().unwrap();
            if across.dot(towards) < 0.0 {
                across * -1.0
            } else {
                across
            }
        })
    };
    let rows: Vec<[Vec3; 4]> = pairs
        .iter()
        .zip(&spine)
        .map(|([fa, fb], m)| {
            let ((pa, ta), (pb, tb)) = (along_polyline(&a, *fa), along_polyline(&b, *fb));
            let (chord, nb) = (pb - pa, tb.cross(Vec3::Y));
            let h = chord.len() / 3.0;
            [
                pa,
                pa + leave(Vec3::Z, *m, ta, chord) * h,
                pb + leave(nb, *m, tb, chord * -1.0) * h,
                pb,
            ]
        })
        .collect();
    for w in rows.windows(2) {
        for (edge, tip) in [(0, 1), (3, 2)] {
            let step = w[1][edge] - w[0][edge];
            let ahead = (w[1][tip] - w[0][tip]).dot(step.normalized().unwrap());
            assert!(
                ahead > 0.3 * step.len(),
                "at x = {}: the handle on chain {edge} moves {ahead} where the chain moves {}",
                w[0][0].x,
                step.len()
            );
        }
    }
}

#[test]
fn a_chain_turns_by_its_corners_and_by_the_way_it_is_left() {
    // A right-angle corner turns a quarter turn, half on each side of it; a straight run turns
    // nothing. Leaves that turn a quarter turn between the last two points add it there; leaves
    // at only some of the points add nothing.
    let corner = [
        Vec3::ZERO,
        Vec3::X,
        Vec3::new(1.0, 1.0, 0.0),
        Vec3::new(1.0, 2.0, 0.0),
    ];
    let turn = turning(&corner, None);
    assert_eq!(turn.len(), 3);
    for (t, want) in turn.iter().zip([FRAC_PI_4, FRAC_PI_4, 0.0]) {
        assert!((t - want).abs() < 1e-15, "{turn:?}");
    }
    let leaves = [Vec3::Z, Vec3::Z, Vec3::Z, Vec3::X];
    let left = turning(&corner, Some(&leaves));
    for (t, want) in left.iter().zip([FRAC_PI_4, FRAC_PI_4, FRAC_PI_2]) {
        assert!((t - want).abs() < 1e-15, "{left:?}");
    }
    let straight = [Vec3::ZERO, Vec3::X, Vec3::new(2.0, 0.0, 0.0)];
    assert_eq!(
        turning(&straight, Some(&[Vec3::Z, Vec3::X])),
        vec![0.0, 0.0]
    );
    assert!(turning(&[Vec3::ZERO], None).is_empty());
}

/// `count` values from `from` to `to`, both included, evenly spaced.
fn spaced(from: f64, to: f64, count: usize) -> impl Iterator<Item = f64> {
    (0..count).map(move |i| from + (to - from) * i as f64 / (count - 1) as f64)
}

/// A rim 6 out in y from the straight rim (0, 0, 10) to (100, 0, 10) and 4 higher, with a step at
/// x = 40 rounded at both corners: back in plan from y 6 to 14 (radius 3 either side of a 2 run
/// along y) or, with `climb`, up from z 14 to 24 (radius 4 either side of a 2 run up). The points
/// are 2049, even by arclength.
fn stepped_rim(climb: bool) -> Vec<Vec3> {
    let quarter = || spaced(0.0, FRAC_PI_2, 40);
    let mut p: Vec<Vec3> = Vec::new();
    if climb {
        p.extend(spaced(0.0, 36.0, 50).map(|x| Vec3::new(x, 6.0, 14.0)));
        p.extend(
            quarter().map(|t| Vec3::new(36.0 + 4.0 * t.det_sin(), 6.0, 18.0 - 4.0 * t.det_cos())),
        );
        p.extend(spaced(18.0, 20.0, 5).map(|z| Vec3::new(40.0, 6.0, z)));
        p.extend(
            quarter().map(|t| Vec3::new(44.0 - 4.0 * t.det_cos(), 6.0, 20.0 + 4.0 * t.det_sin())),
        );
        p.extend(spaced(44.0, 100.0, 80).map(|x| Vec3::new(x, 6.0, 24.0)));
    } else {
        p.extend(spaced(0.0, 37.0, 50).map(|x| Vec3::new(x, 6.0, 14.0)));
        p.extend(
            quarter().map(|t| Vec3::new(37.0 + 3.0 * t.det_sin(), 9.0 - 3.0 * t.det_cos(), 14.0)),
        );
        p.extend(spaced(9.0, 11.0, 5).map(|y| Vec3::new(40.0, y, 14.0)));
        p.extend(
            quarter().map(|t| Vec3::new(43.0 - 3.0 * t.det_cos(), 11.0 + 3.0 * t.det_sin(), 14.0)),
        );
        p.extend(spaced(43.0, 100.0, 80).map(|x| Vec3::new(x, 14.0, 14.0)));
    }
    p.dedup();
    path(2049, |f| along_polyline(&p, f).0)
}

/// The straight rim paired with [`stepped_rim`] at 301 even stations: each pair's ends meet
/// straight across 25 clear of the step, lean at most 7.5 along x, and lean under 2 degrees apart
/// from their neighbours'.
fn pairs_clear_of_the_step_meet_straight_across(climb: bool) {
    let a = path(2049, |f| Vec3::new(100.0 * f, 0.0, 10.0));
    let b = stepped_rim(climb);
    let pairs = square_pairing(&a, &b).unwrap().pairs(&even(301)).unwrap().0;
    let ends: Vec<(Vec3, Vec3)> = pairs
        .iter()
        .map(|[fa, fb]| (along_polyline(&a, *fa).0, along_polyline(&b, *fb).0))
        .collect();
    let mut worst = 0.0f64;
    for (pa, pb) in &ends {
        let drift = pb.x - pa.x;
        worst = worst.max(drift.abs());
        if (pa.x - 40.0).abs() >= 25.0 && (pb.x - 40.0).abs() >= 25.0 {
            assert!(
                drift.abs() < 0.05,
                "straight across at x = {}: {drift} along x",
                pa.x
            );
        }
    }
    assert!(worst <= 7.5, "the pairs lean up to {worst} along x");
    let lean = |(pa, pb): &(Vec3, Vec3)| {
        let c = *pb - *pa;
        c.x.det_atan2(Vec3::new(0.0, c.y, c.z).len()).to_degrees()
    };
    for w in ends.windows(2) {
        let (l0, l1) = (lean(&w[0]), lean(&w[1]));
        assert!(
            (l0 - l1).abs() < 2.0,
            "neighbouring chords at x = {} lean {l0}° and {l1}°",
            w[0].0.x
        );
    }
}

#[test]
fn opposite_a_straight_rim_a_rounded_jog_leans_only_the_pairs_near_it() {
    // Near the jog the spine follows the stepped rim, so a chord square to it can run nearer along
    // the straight rim than across it, to a partner far past the jog. Kept, such partners lean the
    // pairs 16.6 along x at x = 70, 30 past the jog. A chord leaning more than 45 degrees off
    // square to either rim pairs nothing: then the pairs lean at most 6.6, beside the jog.
    pairs_clear_of_the_step_meet_straight_across(false);
}

#[test]
fn opposite_a_straight_rim_a_rounded_climb_leans_only_the_pairs_near_it() {
    // The same step climbing: the far partners lean the pairs 18.8 along x at x = 70; without
    // them the pairs lean at most 7.4, beside the climb.
    pairs_clear_of_the_step_meet_straight_across(true);
}

use cad_geom::det::DetMath;
use std::collections::HashSet;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};

use super::*;
use crate::frame::{self, Anchor};
use crate::frame_layout::MemberPlane;

fn seg(id: &str, a: (f64, f64), b: (f64, f64)) -> (String, Vec3, Vec3) {
    (id.to_string(), Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0))
}

fn square(lo: f64, hi: f64) -> Vec<Region2> {
    let pts = [Vec2::new(lo, lo), Vec2::new(hi, lo), Vec2::new(hi, hi), Vec2::new(lo, hi)];
    vec![Region2 { outer: Loop2::polygon(&pts), holes: vec![] }]
}

/// Each member's section placed square to its line at `at`, as `eval_frame::evaluate` places it, with the
/// profile point `anchor` on the line.
fn placer(segments: &[(String, Vec3, Vec3)], anchor: Vec2) -> impl Fn(usize, Vec3) -> Plane + '_ {
    move |m, at| {
        let (_, a, b) = &segments[m];
        let (x, y) = frame::member_axes(*b - *a, 0.0, frame::UpAxis::Z).unwrap();
        Plane::new(at - x * anchor.x - y * anchor.y, x, y).unwrap()
    }
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// The L of the cut tests: (0,0)→(600,0) and (0,0)→(0,400), meeting at the origin.
fn ell() -> Vec<(String, Vec3, Vec3)> {
    vec![seg("a", (0.0, 0.0), (600.0, 0.0)), seg("b", (0.0, 0.0), (0.0, 400.0))]
}

#[test]
fn a_rectangle_has_four_corners() {
    let segs = vec![
        seg("a", (0.0, 0.0), (600.0, 0.0)),
        seg("b", (600.0, 0.0), (600.0, 400.0)),
        seg("c", (600.0, 400.0), (0.0, 400.0)),
        seg("d", (0.0, 400.0), (0.0, 0.0)),
    ];
    let corners = find_corners(&segs);
    // In member-pair order: (a, b), (a, d), (b, c), (c, d).
    let points: Vec<Vec3> = corners.iter().map(|c| c.point).collect();
    assert_eq!(points, vec![Vec3::new(600.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0), Vec3::new(600.0, 400.0, 0.0), Vec3::new(0.0, 400.0, 0.0)]);
    let ends: Vec<_> = corners.iter().map(|c| c.ends).collect();
    assert_eq!(ends, vec![[(0, false), (1, true)], [(0, true), (3, false)], [(1, false), (2, true)], [(2, false), (3, true)]]);
}

#[test]
fn three_ends_at_a_point_or_an_end_on_a_middle_is_no_corner() {
    let tee = vec![seg("a", (0.0, 0.0), (100.0, 0.0)), seg("b", (0.0, 0.0), (0.0, 100.0)), seg("c", (0.0, 0.0), (-100.0, 0.0))];
    assert!(find_corners(&tee).is_empty());
    // Three ends at a point: crowded, every end by member index.
    assert_eq!(find_crowded(&tee), vec![(Vec3::new(0.0, 0.0, 0.0), vec![(0, true), (1, true), (2, true)])]);
    let on_middle = vec![seg("a", (-100.0, 0.0), (100.0, 0.0)), seg("b", (0.0, 0.0), (0.0, 100.0))];
    assert!(find_corners(&on_middle).is_empty());
    // Two ends meet, but a third line passes through the point.
    let crossed = vec![seg("a", (0.0, 0.0), (100.0, 0.0)), seg("b", (0.0, 0.0), (0.0, 100.0)), seg("c", (-50.0, -50.0), (50.0, 50.0))];
    assert!(find_corners(&crossed).is_empty());
    // Three ends meet, and a fourth line passes through: neither.
    let mut crowded = tee.clone();
    crowded.push(seg("d", (-50.0, -50.0), (50.0, 50.0)));
    assert!(find_corners(&crowded).is_empty() && find_crowded(&crowded).is_empty());
}

#[test]
fn ends_within_a_thousandth_meet() {
    let near = vec![seg("a", (0.0, 0.0), (100.0, 0.0)), seg("b", (100.0, 0.0009), (100.0, 100.0))];
    assert_eq!(find_corners(&near).len(), 1);
    let apart = vec![seg("a", (0.0, 0.0), (100.0, 0.0)), seg("b", (100.0, 0.0011), (100.0, 100.0))];
    assert!(find_corners(&apart).is_empty());
}

#[test]
fn the_longer_member_runs_through() {
    let corner = |segs: &[(String, Vec3, Vec3)]| find_corners(segs).into_iter().next().unwrap();
    // The longer one, though the other lies along X.
    let longer = vec![seg("a", (0.0, 0.0), (400.0, 0.0)), seg("b", (0.0, 0.0), (0.0, 600.0))];
    assert_eq!(through(&longer, &corner(&longer), &segment_length(&longer), Some(Vec3::X), &[]), 1);
    // Within 1 mm: the one nearer X.
    let tie = vec![seg("a", (0.0, 0.0), (0.0, 400.5)), seg("b", (0.0, 0.0), (400.0, 0.0))];
    assert_eq!(through(&tie, &corner(&tie), &segment_length(&tie), Some(Vec3::X), &[]), 1);
    // Both at 45° to X and within 1 mm: the earlier.
    let diagonal = vec![seg("a", (0.0, 0.0), (300.0, 300.0)), seg("b", (0.0, 0.0), (-300.5, 300.5))];
    assert_eq!(through(&diagonal, &corner(&diagonal), &segment_length(&diagonal), Some(Vec3::X), &[]), 0);
    // No sketch plane: the earlier.
    assert_eq!(through(&tie, &corner(&tie), &segment_length(&tie), None, &[]), 0);
}

#[test]
fn mitre_cuts_on_the_bisector() {
    let segs = ell();
    let c = find_corners(&segs).into_iter().next().unwrap();
    let place = placer(&segs, Vec2::ZERO);
    let (cuts, cope) =
        corner_cuts(CornerType::Mitre, false, 0.0, &c, &segs, &segment_length(&segs), &place, &square(-20.0, 20.0), Some(Vec3::X), &[]).unwrap();
    assert_eq!(cope, None);
    assert_eq!(cuts.len(), 2);
    let d = Vec3::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0);
    for (m, at_start, cut) in &cuts {
        assert!(at_start);
        assert!(close(cut.origin, Vec3::ZERO));
        assert!(close(cut.normal, if *m == 0 { d } else { -d }), "{cut:?}");
        // Each member keeps its own side: its far end is kept.
        let far = segs[*m].2;
        assert!((far - cut.origin).dot(cut.normal) > 0.0);
    }
}

#[test]
fn butt_through_member_is_flush_with_the_other_outer_face() {
    let segs = ell();
    let c = find_corners(&segs).into_iter().next().unwrap();
    let place = placer(&segs, Vec2::ZERO);
    let regions = square(-20.0, 20.0);
    let cut_of = |cuts: &[(usize, bool, Cut)], m: usize| cuts.iter().find(|(k, _, _)| *k == m).map(|(_, _, cut)| *cut).unwrap();

    let (cuts, cope) = corner_cuts(CornerType::Butt, false, 0.0, &c, &segs, &segment_length(&segs), &place, &regions, Some(Vec3::X), &[]).unwrap();
    assert_eq!((cuts.len(), cope), (2, None));
    // T is the 600 member: it keeps x ≥ −20, and U keeps y ≥ 20.
    let t = cut_of(&cuts, 0);
    assert!(close(t.normal, Vec3::X) && (t.origin.x + 20.0).abs() < 1e-9, "{t:?}");
    let u = cut_of(&cuts, 1);
    assert!(close(u.normal, Vec3::Y) && (u.origin.y - 20.0).abs() < 1e-9, "{u:?}");

    let (cuts, _) = corner_cuts(CornerType::Butt, true, 0.0, &c, &segs, &segment_length(&segs), &place, &regions, Some(Vec3::X), &[]).unwrap();
    // Flipped, T is the 400 member: it keeps y ≥ −20, and U keeps x ≥ 20.
    let t = cut_of(&cuts, 1);
    assert!(close(t.normal, Vec3::Y) && (t.origin.y + 20.0).abs() < 1e-9, "{t:?}");
    let u = cut_of(&cuts, 0);
    assert!(close(u.normal, Vec3::X) && (u.origin.x - 20.0).abs() < 1e-9, "{u:?}");

    // Coped Butt: T's cut only, and the pair (T, U) to cope.
    let (cuts, cope) =
        corner_cuts(CornerType::CopedButt, false, 0.0, &c, &segs, &segment_length(&segs), &place, &regions, Some(Vec3::X), &[]).unwrap();
    assert_eq!(cuts.len(), 1);
    assert_eq!(cuts[0].0, 0);
    assert_eq!(cope, Some((0, 1)));
}

#[test]
fn none_in_line_and_too_sharp() {
    let place_ell = ell();
    let c = find_corners(&place_ell).into_iter().next().unwrap();
    let place = placer(&place_ell, Vec2::ZERO);
    let regions = square(-20.0, 20.0);
    assert_eq!(
        corner_cuts(CornerType::None, false, 0.0, &c, &place_ell, &segment_length(&place_ell), &place, &regions, None, &[]).unwrap(),
        (vec![], None)
    );

    let straight = vec![seg("a", (0.0, 0.0), (100.0, 0.0)), seg("b", (100.0, 0.0), (200.0, 0.0))];
    let c = find_corners(&straight).into_iter().next().unwrap();
    assert!((interior(&straight, &c) - PI).abs() < 1e-12);
    let place = placer(&straight, Vec2::ZERO);
    assert_eq!(
        corner_cuts(CornerType::Butt, false, 0.0, &c, &straight, &segment_length(&straight), &place, &regions, None, &[]).unwrap(),
        (vec![], None)
    );

    let p = (12.5, -0.001);
    let (s, co) = (3f64.to_radians().det_sin(), 3f64.to_radians().det_cos());
    let sharp = vec![seg("a", p, (p.0 + 100.0, p.1)), seg("b", p, (p.0 + 100.0 * co, p.1 + 100.0 * s))];
    let c = find_corners(&sharp).into_iter().next().unwrap();
    let place = placer(&sharp, Vec2::ZERO);
    let err = corner_cuts(CornerType::Mitre, false, 0.0, &c, &sharp, &segment_length(&sharp), &place, &regions, None, &[]).unwrap_err();
    assert_eq!(err.to_string(), "Corner at (12.5, 0, 0) is too sharp to finish");
    assert!(corner_cuts(CornerType::None, false, 0.0, &c, &sharp, &segment_length(&sharp), &place, &regions, None, &[]).is_ok());
}

#[test]
fn reach_of_a_centred_square_and_a_bottom_left_one() {
    let regions = square(-20.0, 20.0);
    assert!((reach(&Plane::XY, &regions, Vec3::ZERO, Vec3::X) - 20.0).abs() < 1e-9);
    // Anchored at its bottom left: the plane's origin sits that far from the line.
    let at = frame::anchor_point(&regions, Anchor::BottomLeft);
    let plane = Plane::new(Vec3::ZERO - Vec3::X * at.x - Vec3::Y * at.y, Vec3::X, Vec3::Y).unwrap();
    assert!((reach(&plane, &regions, Vec3::ZERO, Vec3::X) - 40.0).abs() < 1e-9);
    assert!(reach(&plane, &regions, Vec3::ZERO, -Vec3::X).abs() < 1e-9);
    // An arc's extreme, not only its ends: a circle of radius 10 reaches 10 along a diagonal.
    let circle = vec![Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] }];
    let diagonal = Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0);
    assert!((reach(&Plane::XY, &circle, Vec3::ZERO, diagonal) - 10.0).abs() < 1e-9);
}

#[test]
fn extension_reaches_every_point_of_each_cut() {
    let regions = square(-20.0, 20.0);
    // How far past the corner each member a corner cuts is built, in `corner_cuts` order.
    let built = |segs: &[(String, Vec3, Vec3)], kind| {
        let c = find_corners(segs).into_iter().next().unwrap();
        let place = placer(segs, Vec2::ZERO);
        let (cuts, _) = corner_cuts(kind, false, 0.0, &c, segs, &segment_length(segs), &place, &regions, None, &[]).unwrap();
        cuts.iter()
            .map(|(m, s, cut)| extension(&place(*m, c.point), &regions, c.point, away(segs, (*m, *s)).unwrap(), cut).unwrap())
            .collect::<Vec<_>>()
    };
    // A square mitre: the section's far corner is 20 back from the corner, and 1 mm more.
    let e = built(&ell(), CornerType::Mitre);
    assert!(e.iter().all(|e| (e - 21.0).abs() < 1e-9), "{e:?}");
    // A butt at 150°: T (along +x) runs back to U's outer face, 20 (1 + cos 30°) / sin 150° =
    // 74.641 at its far side. U is cut short of the corner and needs only the 1 mm.
    let (c, s) = (150f64.to_radians().det_cos(), 150f64.to_radians().det_sin());
    let wide = vec![seg("t", (0.0, 0.0), (400.0, 0.0)), seg("u", (0.0, 0.0), (300.0 * c, 300.0 * s))];
    let e = built(&wide, CornerType::Butt);
    let t = 20.0 * (1.0 + 30f64.to_radians().det_cos()) / s + 1.0;
    assert!(e.len() == 2 && (e[0] - t).abs() < 1e-9 && (e[1] - 1.0).abs() < 1e-9, "{e:?} vs {t}");
}

#[test]
fn a_member_not_at_a_corner_has_no_end_there() {
    let segs = ell();
    let c = find_corners(&segs).into_iter().next().unwrap();
    for e in c.ends {
        assert_eq!(end_at(&c, e.0).unwrap(), e);
    }
    let e = end_at(&c, 7).unwrap_err().to_string();
    assert!(e.contains("not at the corner"), "{e}");
}

#[test]
fn coped_cuts_a_butt_as_coped_butt_and_reads_an_old_coped_butt_as_butt() {
    // Under Coped (#17854) a Butt is cut as Coped Butt; every other type is cut as it is, and nothing without Coped.
    for kind in [CornerType::None, CornerType::Auto, CornerType::Mitre, CornerType::Butt] {
        let want = if kind == CornerType::Butt { CornerType::CopedButt } else { kind };
        assert_eq!((kind.coped(true), kind.coped(false)), (want, kind));
    }
    // An older build's `coped_butt`, the frame's or an override's, is Butt with Coped.
    let line = |l: &str| MemberRef { feature: None, line: l.into() };
    let o = |kind| CornerOverride { members: vec![line("a"), line("b")], kind, gap: None, coped: None };
    for (frame, over, want) in [
        (CornerType::CopedButt, CornerType::Mitre, (CornerType::Butt, CornerType::Mitre, true)),
        (CornerType::Mitre, CornerType::CopedButt, (CornerType::Mitre, CornerType::Butt, true)),
        (CornerType::Butt, CornerType::Mitre, (CornerType::Butt, CornerType::Mitre, false)),
    ] {
        let (mut corner, mut corners, mut coped) = (frame, vec![o(over)], false);
        read_coped(&mut corner, &mut corners, &mut coped);
        assert_eq!((corner, corners[0].kind, coped), want);
    }
}

#[test]
fn old_corner_records_read_in_the_new_shape() {
    // A test build's record: bare string members, `corner`, `flip` (ignored: the members keep their written order).
    let old: CornerOverride = serde_json::from_str(r#"{"members":["l1","l2"],"corner":"butt","flip":true}"#).unwrap();
    let line = |l: &str| MemberRef { feature: None, line: l.into() };
    assert_eq!(old, CornerOverride { members: vec![line("l1"), line("l2")], kind: CornerType::Butt, gap: None, coped: None });
    assert_eq!(old.lines().collect::<Vec<_>>(), ["l1", "l2"]);
    assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"members":[{"line":"l1"},{"line":"l2"}],"kind":"butt"}"#);
    // #4003's shape round-trips unchanged.
    let new = r#"{"members":[{"line":"l1"},{"feature":"Frame Member1","line":"l2"}],"kind":"auto"}"#;
    assert_eq!(serde_json::to_string(&serde_json::from_str::<CornerOverride>(new).unwrap()).unwrap(), new);
    // An older `coped_butt` still reads as Butt with Coped.
    let mut corners = vec![serde_json::from_str::<CornerOverride>(r#"{"members":["a","b"],"corner":"coped_butt"}"#).unwrap()];
    let (mut corner, mut coped) = (CornerType::Mitre, false);
    read_coped(&mut corner, &mut corners, &mut coped);
    assert_eq!((corners[0].kind, coped), (CornerType::Butt, true));
}

// ---- #27231: the pairwise scans of `meetings` and `tees` against their pre-index references ----

type Segs = Vec<(String, Vec3, Vec3)>;

/// A small deterministic generator (splitmix64): no dependency, same members on every run.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub(crate) fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            v.swap(i, j);
        }
    }
}

fn named(v: Vec<(Vec3, Vec3)>) -> Segs {
    v.into_iter().enumerate().map(|(k, (a, b))| (format!("m{k}"), a, b)).collect()
}

/// A planar truss of `n` bars on a lattice of 50 mm: random bars up to three cells long, so some end on another's
/// middle, some cross, some run on another and some repeat.
pub(crate) fn truss(n: usize, seed: u64) -> Segs {
    let mut rng = Rng(seed);
    let at = |x: u64, y: u64| Vec3::new(x as f64 * 50.0, y as f64 * 50.0, 0.0);
    let side = ((n as f64).sqrt() as u64 * 2).max(8);
    named(
        (0..n)
            .map(|_| {
                let (x, y) = (rng.below(side), rng.below(side));
                let (dx, dy) = (rng.below(7) as i64 - 3, rng.below(7) as i64 - 3);
                let (x2, y2) = ((x as i64 + dx).max(0) as u64, (y as i64 + dy).max(0) as u64);
                (at(x, y), at(x2, y2))
            })
            .collect(),
    )
}

/// A 3D grid frame of `n` bars: the lattice's edges along x, y and z in shuffled order, a tenth of them re-ended on the
/// middle of another edge (a T-junction), a tenth reversed.
pub(crate) fn grid3d(n: usize, seed: u64) -> Segs {
    let mut rng = Rng(seed);
    let k = (1..).find(|k: &u64| 3 * k * k * (k - 1) >= n as u64).unwrap_or(2);
    let p = |x: u64, y: u64, z: u64| Vec3::new(x as f64 * 100.0, y as f64 * 100.0, z as f64 * 100.0);
    let mut bars = Vec::new();
    for x in 0..k {
        for y in 0..k {
            for z in 0..k {
                if x + 1 < k {
                    bars.push((p(x, y, z), p(x + 1, y, z)));
                }
                if y + 1 < k {
                    bars.push((p(x, y, z), p(x, y + 1, z)));
                }
                if z + 1 < k {
                    bars.push((p(x, y, z), p(x, y, z + 1)));
                }
            }
        }
    }
    rng.shuffle(&mut bars);
    bars.truncate(n);
    let mids: Vec<Vec3> = bars.iter().map(|b| (b.0 + b.1) * 0.5).collect();
    for b in bars.iter_mut() {
        if rng.below(10) == 0
            && let Some(&m) = mids.get(rng.below(mids.len() as u64) as usize)
        {
            b.1 = m;
        }
        if rng.below(10) == 0 {
            *b = (b.1, b.0);
        }
    }
    named(bars)
}

/// Bars on one line: touching, overlapping, repeated, reversed.
fn collinear() -> Segs {
    let x = |a: f64, b: f64| (Vec3::new(a, 0.0, 0.0), Vec3::new(b, 0.0, 0.0));
    named(vec![x(0.0, 100.0), x(100.0, 200.0), x(50.0, 150.0), x(0.0, 100.0), x(200.0, 100.0), x(100.0, 100.0), x(300.0, 400.0)])
}

/// Ends and middles at, just inside and just outside CORNER_TOL of each other.
fn at_tolerance() -> Segs {
    let t = CORNER_TOL;
    let offsets = [0.0, t, t * (1.0 - 1e-12), t * (1.0 + 1e-12), t * 0.5, t * 2.0, -t, -t * (1.0 + 1e-12)];
    let mut v = vec![(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0))];
    for (k, &o) in offsets.iter().enumerate() {
        let x = 10.0 + 10.0 * k as f64;
        // A bar ending beside the long one's middle, and one beside its end.
        v.push((Vec3::new(x, o, 0.0), Vec3::new(x, 40.0, 0.0)));
        v.push((Vec3::new(100.0 + o, 0.0, 0.0), Vec3::new(100.0 + o, -50.0 - k as f64, 0.0)));
        v.push((Vec3::new(o, 0.0, 5.0 * k as f64), Vec3::new(-40.0, 3.0, 5.0 * k as f64)));
    }
    named(v)
}

/// Coordinates the index does not place: huge, not finite, negative zero, on the edge of the limit.
fn extreme() -> Segs {
    let big = [1e6, 1e6 + 1.0, -1e6, 1e7, 1e12, 1e300, f64::MAX, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 0.0, 1e-300];
    let mut v = vec![(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0)), (Vec3::new(50.0, 0.0, 0.0), Vec3::new(50.0, 80.0, 0.0))];
    for (k, &c) in big.iter().enumerate() {
        let d = big[(k * 5 + 3) % big.len()];
        v.push((Vec3::new(c, 0.0, 0.0), Vec3::new(100.0, d, 0.0)));
        v.push((Vec3::new(50.0, c, 0.0), Vec3::new(c, c, d)));
        v.push((Vec3::new(c, c, c), Vec3::new(c, c, c)));
        v.push((Vec3::new(c, 0.0, 0.0), Vec3::new(c + 100.0, 0.0, 0.0)));
        v.push((Vec3::new(c, 0.0, 0.0), Vec3::new(c, 50.0, 0.0)));
    }
    named(v)
}

/// Far from the origin but inside the limit: the same truss moved by `by`.
fn shifted(mut s: Segs, by: Vec3) -> Segs {
    for m in s.iter_mut() {
        m.1 += by;
        m.2 += by;
    }
    s
}

/// Every case the parity tests walk: (name, members, planes).
pub(crate) fn cases() -> Vec<(String, Segs)> {
    let mut v = vec![
        ("collinear".to_string(), collinear()),
        ("tolerance".to_string(), at_tolerance()),
        ("extreme".to_string(), extreme()),
        ("empty".to_string(), Vec::new()),
        ("one".to_string(), truss(1, 1)),
        ("duplicates".to_string(), {
            let mut t = truss(40, 5);
            t.extend(t.clone());
            t
        }),
        ("near_limit".to_string(), shifted(truss(60, 6), Vec3::new(999_950.0, -999_950.0, 999_990.0))),
        ("past_limit".to_string(), shifted(truss(60, 7), Vec3::new(1e6, 1e6, 1e6))),
        ("negative".to_string(), shifted(grid3d(80, 8), Vec3::new(-1e5, -1e5, -1e5))),
    ];
    for seed in 1..=6u64 {
        v.push((format!("truss_{seed}"), truss(30 + 20 * seed as usize, seed)));
        v.push((format!("grid3d_{seed}"), grid3d(30 + 20 * seed as usize, seed)));
    }
    v.push(("truss_max".to_string(), truss(crate::frame::MAX_MEMBERS, 11)));
    v.push(("grid3d_max".to_string(), grid3d(crate::frame::MAX_MEMBERS, 12)));
    v
}

/// [`meetings`] as it was before the segment index: every point checks every member.
fn meetings_reference(segments: &Segs) -> Vec<(Vec3, Vec<(usize, bool)>)> {
    let ends: Vec<(usize, bool, Vec3)> =
        segments.iter().enumerate().flat_map(|(m, (_, a, b))| [(m, true, *a), (m, false, *b)]).filter(|e| e.2.is_finite()).collect();
    let cell = |p: Vec3| ((p.x / CORNER_TOL).floor() as i64, (p.y / CORNER_TOL).floor() as i64, (p.z / CORNER_TOL).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<usize>> = HashMap::new();
    for (k, e) in ends.iter().enumerate() {
        grid.entry(cell(e.2)).or_default().push(k);
    }
    let with_near = |k: usize, p: Vec3| {
        let (x, y, z) = cell(p);
        let mut out = vec![k];
        for dx in -1..=1i64 {
            for dy in -1..=1i64 {
                for dz in -1..=1i64 {
                    let key = (x.wrapping_add(dx), y.wrapping_add(dy), z.wrapping_add(dz));
                    let hits = grid.get(&key).into_iter().flatten();
                    out.extend(hits.filter(|&&j| j != k && ends.get(j).is_some_and(|e| e.2.dist(p) <= CORNER_TOL)));
                }
            }
        }
        out.sort_unstable();
        out
    };
    let mut out = Vec::new();
    for (i, &(_, _, pi)) in ends.iter().enumerate() {
        let here = with_near(i, pi);
        if here.len() < 2 || here.first() != Some(&i) || here.iter().skip(1).any(|&j| ends.get(j).is_none_or(|e| with_near(j, e.2) != here)) {
            continue;
        }
        let at: Vec<(usize, bool, Vec3)> = here.iter().filter_map(|&j| ends.get(j).copied()).collect();
        if at.windows(2).any(|w| matches!(w, [a, b] if a.0 == b.0)) {
            continue;
        }
        let (Some(&(_, _, first)), n) = (at.first(), at.len()) else { continue };
        let point = at.iter().skip(1).fold(first, |s, e| s + e.2) * (1.0 / n as f64);
        let crossed = segments.iter().enumerate().any(|(m, (_, a, b))| !at.iter().any(|e| e.0 == m) && dist_to_seg(point, *a, *b) <= CORNER_TOL);
        if !crossed {
            out.push((point, at.into_iter().map(|(m, s, _)| (m, s)).collect()));
        }
    }
    out
}

/// [`crate::eval::frame_member::tees`] as it was before the indexes: every end against every member.
fn tees_reference(segments: &Segs, planes: &[MemberPlane], drawn: &[usize], fitted: &HashSet<(usize, bool)>) -> Vec<crate::frame_layout::Fit> {
    let tol = CORNER_TOL;
    let ends: Vec<(usize, bool, Vec3)> = segments.iter().enumerate().flat_map(|(m, (_, a, b))| [(m, true, *a), (m, false, *b)]).collect();
    let found: Vec<(usize, bool, Vec3, Vec<usize>)> = ends
        .iter()
        .filter(|e| !fitted.contains(&(e.0, e.1)))
        .filter_map(|&(m, at_start, p)| {
            let passing: Vec<usize> = (segments.iter().enumerate())
                .filter(|(k, (_, a, b))| *k != m && dist_to_seg(p, *a, *b) <= tol && p.dist(*a) > tol && p.dist(*b) > tol)
                .map(|(k, _)| k)
                .collect();
            (!passing.is_empty()).then_some((m, at_start, p, passing))
        })
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    let mut laid = vec![usize::MAX; segments.len()];
    for (i, r) in crate::frame_layout::ranks(segments, planes, drawn).iter().enumerate() {
        if let Some(p) = laid.get_mut(r.member) {
            *p = i;
        }
    }
    let place = |m: usize| (laid.get(m).copied().unwrap_or(usize::MAX), m);
    found
        .into_iter()
        .map(|(m, at_start, p, mut against)| {
            against.extend(
                ends.iter()
                    .filter(|e| {
                        probe::bump(&probe::END_DISTS);
                        e.0 != m && e.2.dist(p) <= tol && place(e.0) < place(m)
                    })
                    .map(|e| e.0),
            );
            against.sort_by_key(|&k| place(k));
            against.dedup();
            crate::frame_layout::Fit { member: m, at_start, against, gap: None, coped: None }
        })
        .collect()
}

/// A bit-exact text of the meetings: floats as their bits.
fn meeting_bits(v: &[(Vec3, Vec<(usize, bool)>)]) -> Vec<String> {
    v.iter().map(|(p, e)| format!("{:016x} {:016x} {:016x} {e:?}", p.x.to_bits(), p.y.to_bits(), p.z.to_bits())).collect()
}

/// The `fitted` sets the tee parity runs: none, and every third end.
fn fitted_sets(n: usize) -> Vec<HashSet<(usize, bool)>> {
    vec![HashSet::new(), (0..n).filter(|m| m % 3 == 0).map(|m| (m, m % 2 == 0)).collect()]
}

#[test]
fn meetings_match_the_pre_index_scan_bit_for_bit() {
    for (name, segs) in cases() {
        probe::take();
        let before = meetings_reference(&segs);
        let (_, dists_before, _) = probe::take();
        let after = meetings(&segs);
        let (_, dists_after, _) = probe::take();
        assert_eq!(meeting_bits(&after), meeting_bits(&before), "{name}");
        assert!(dists_after <= dists_before, "{name}: {dists_after} segment distances after, {dists_before} before");
    }
}

#[test]
fn tees_match_the_pre_index_scan_bit_for_bit() {
    for (name, segs) in cases() {
        let planes = vec![None; segs.len()];
        let drawn: Vec<usize> = (0..segs.len()).collect();
        for (k, fitted) in fitted_sets(segs.len()).iter().enumerate() {
            probe::take();
            let before = tees_reference(&segs, &planes, &drawn, fitted);
            let (_, dists_before, ends_before) = probe::take();
            let after = crate::eval::frame_member::tees(&segs, &planes, &drawn, None, fitted);
            let (_, dists_after, ends_after) = probe::take();
            assert_eq!(format!("{after:?}"), format!("{before:?}"), "{name} fitted {k}");
            assert!(dists_after <= dists_before && ends_after <= ends_before, "{name}: {dists_after}/{ends_after} vs {dists_before}/{ends_before}");
        }
    }
}

#[test]
fn the_index_cuts_the_scans_by_count() {
    for (name, segs) in [("truss", truss(crate::frame::MAX_MEMBERS, 21)), ("grid3d", grid3d(crate::frame::MAX_MEMBERS, 22))] {
        probe::take();
        let before = meetings_reference(&segs);
        let (_, dists_before, _) = probe::take();
        let after = meetings(&segs);
        let (_, dists_after, _) = probe::take();
        assert_eq!(meeting_bits(&after), meeting_bits(&before), "{name}");
        assert!(dists_before > 20 * dists_after.max(1), "{name} meetings: {dists_before} segment distances before, {dists_after} after");

        let planes = vec![None; segs.len()];
        let drawn: Vec<usize> = (0..segs.len()).collect();
        let none = HashSet::new();
        probe::take();
        let before = tees_reference(&segs, &planes, &drawn, &none);
        let (_, dists_before, ends_before) = probe::take();
        let after = crate::eval::frame_member::tees(&segs, &planes, &drawn, None, &none);
        let (_, dists_after, ends_after) = probe::take();
        assert_eq!(format!("{after:?}"), format!("{before:?}"), "{name}");
        assert!(dists_before > 20 * dists_after.max(1), "{name} tees: {dists_before} segment distances before, {dists_after} after");
        assert!(ends_before > 20 * ends_after.max(1), "{name} tees: {ends_before} end distances before, {ends_after} after");
    }
}

/// `cargo test -p solidcraft-doc --lib --profile profiling bench_meetings_and_tees -- --ignored --nocapture`
#[test]
#[ignore = "bench: prints counts and times"]
fn bench_meetings_and_tees() {
    use std::time::Instant;
    for n in [512usize, crate::frame::MAX_MEMBERS] {
        for (kind, segs) in [("truss", truss(n, 31)), ("grid3d", grid3d(n, 32))] {
            let planes = vec![None; segs.len()];
            let drawn: Vec<usize> = (0..segs.len()).collect();
            let none = HashSet::new();
            probe::take();
            let t = Instant::now();
            let before = meetings_reference(&segs);
            let tb = t.elapsed();
            let (_, db, _) = probe::take();
            let t = Instant::now();
            let after = meetings(&segs);
            let ta = t.elapsed();
            let (_, da, _) = probe::take();
            println!(
                "BENCH meetings {kind} n={n} segment_dists {db} -> {da}  time {tb:?} -> {ta:?}  parity {}",
                meeting_bits(&before) == meeting_bits(&after)
            );
            let t = Instant::now();
            let before = tees_reference(&segs, &planes, &drawn, &none);
            let tb = t.elapsed();
            let (_, db, eb) = probe::take();
            let t = Instant::now();
            let after = crate::eval::frame_member::tees(&segs, &planes, &drawn, None, &none);
            let ta = t.elapsed();
            let (_, da, ea) = probe::take();
            println!(
                "BENCH tees {kind} n={n} segment_dists {db} -> {da}  end_dists {eb} -> {ea}  time {tb:?} -> {ta:?}  parity {}",
                format!("{before:?}") == format!("{after:?}")
            );
        }
    }
}

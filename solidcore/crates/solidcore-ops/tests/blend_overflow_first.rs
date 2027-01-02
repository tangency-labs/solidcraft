//! The rounds that overflow go first, and the rounds that go second meet them as one blend:
//! [`solidcore_ops::blend`] hands its second pass the faces its first made (the kernel's
//! `FilletSession::add_earlier_pass_face`), so a round running on into a first round's end
//! is not capped at a smooth vertex. On SolidCraft's own inputs (the kernel's issue 2364
//! files, its rig's blend-call dumps): the plate (fillets/5158) and the notched block
//! (fillets/1080). Each value is the kernel's own two-pass build of the same rounds
//! (`crates/solidcore/tests/issue_2364_alpha1_ends.rs`); with the cap the plate has 2 pi - 16/3
//! more and the block 15 faces. Its own test binary: the fix set is the process kernel's.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test helpers

/// #16735's leak checks on a body read into the kernel: test code measuring geometry, which
/// this crate itself does not (docs/layers.md §4).
#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

#[path = "../../solidcore/tests/support/volume_leak.rs"]
#[allow(clippy::disallowed_methods)]
mod volume_leak;

use solidcore::geom::attribute::AttributeStore;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::api_files::read_brep_from_file;
use solidcore::topology::brep::p10::TopologyEnv;
use solidcore::topology::loopuse;
use solidcore::topology::topology::NotifyRecords;
use solidcore::Vec3;
use solidcore_ops::{blend, session, Blend, Body, CheckLevel, Corners};

const PLATE: &[u8] =
    include_bytes!("../../solidcore/tests/data/issue_2364_solidcraft_5158_plate.smb");
const NOTCHED: &[u8] =
    include_bytes!("../../solidcore/tests/data/issue_2364_solidcraft_1080_notched_block.smb");

/// SolidCraft's rig set at the time of the kernel's check: every fix but those listed.
fn fixes() {
    let off = ["fillet_round_on_round_as_definition"];
    let on = solidcore::kernel::UpstreamFixes::NAMES
        .iter()
        .copied()
        .filter(|n| !off.contains(n));
    session::set_thread_fixes(on).unwrap();
}

/// The index of the edge nearest each point, read as `Body::from_smb` reads the file (the same
/// order).
fn edges_at(bytes: &[u8], at: &[[f64; 3]]) -> Vec<usize> {
    let mut k = Kernel::default();
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &loopuse::notify_ref,
        records: &mut records,
        next_key: 1 << 50,
    };
    let b = read_brep_from_file(&mut k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
    at.iter()
        .map(|p| {
            let q = Vec3::new(p[0], p[1], p[2]);
            let d =
                |e| edge_closest_point(&k, &b, e, q).map_or(f64::INFINITY, |c| c.closest.distance);
            let list = b.edge_list();
            (0..list.len())
                .min_by(|&i, &j| d(list[i]).total_cmp(&d(list[j])))
                .unwrap()
        })
        .collect()
}

/// The tolerance of the edge at index `i`, read as [`edges_at`] reads the file.
fn edge_tolerance(bytes: &[u8], i: usize) -> f64 {
    let mut k = Kernel::default();
    let mut attributes = AttributeStore::default();
    let mut records = NotifyRecords::new();
    let mut env = TopologyEnv {
        all_attributes: &[],
        attributes: &mut attributes,
        key_of: &loopuse::notify_ref,
        records: &mut records,
        next_key: 1 << 50,
    };
    let b = read_brep_from_file(&mut k, Some(bytes.to_vec()), false, false, &mut env).unwrap();
    solidcore::topology::edge::tolerance(&b, b.edge_list()[i]).unwrap()
}

fn rounded(bytes: &[u8], at: &[[f64; 3]], r: f64) -> (usize, f64, Vec<bool>) {
    fixes();
    let edges = edges_at(bytes, at);
    let b = Body::from_smb(bytes.to_vec(), false).unwrap();
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    (
        b.counts().unwrap()[0],
        b.volume(1e-8).unwrap(),
        made.dropped,
    )
}

/// The plate's two top edges rounded r 2 in one call: the hole-side edge (-15, 0, 2)
/// overflows and goes first, the other's round meets it as one blend. 8 faces, the kernel's
/// two passes' 1681.903764986 (the closed form 1681.903758348; capped, 1682.853610631) until
/// `brep_volume` closed tolerant edges' gaps (#16735): the 2.0e-8 excess was its leak, and the
/// body is now the closed form to 1.2e-11 (MEASURED).
#[test]
fn the_plate_s_second_round_meets_the_first() {
    let (faces, v, dropped) = rounded(PLATE, &[[-15.0, 0.0, 2.0], [0.0, 15.5, 2.0]], 2.0);
    assert_eq!(faces, 8, "8 as one blend; 10 with the smooth-vertex caps");
    assert!((v - 1_681.903_758_348).abs() <= 1e-10 * v, "{v}");
    assert_eq!(dropped, vec![false, false]);
}

/// The notched block's top outline R8 in one call: the front and right edges (over the
/// notch) go first, then the back and left meet them. 13 faces, 10198.718249145 (capped, 15
/// faces and 10320.299091700) until `brep_volume` closed tolerant edges' gaps (#16735): the
/// 2.1e-8 excess was its leak, and the body is now the closed form 10198.718038816 to 5.8e-12
/// (MEASURED, `issue_2364_alpha1_ends`).
#[test]
fn the_notched_block_s_second_rounds_meet_the_first() {
    let at = [
        [20.0, 0.0, 10.0],
        [40.0, 15.0, 10.0],
        [20.0, 30.0, 10.0],
        [0.0, 15.0, 10.0],
    ];
    let (faces, v, dropped) = rounded(NOTCHED, &at, 8.0);
    assert_eq!(faces, 13, "13 as one blend; 15 with the smooth-vertex caps");
    assert!((v - 10_198.718_038_816).abs() <= 1e-10 * v, "{v}");
    assert_eq!(dropped, vec![false; 4]);
}

/// A 60 x 40 plate with corners of radius 8, `h` thick, and its top outline: its four sides and
/// four corner arcs, one tangent chain (tangency-labs/solidcraft#10843: a mask's 1.1 rim with a
/// 1.3 round round its top).
fn rounded_plate(h: f64) -> (Body, Vec<usize>) {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let arc = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], c[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 8.0,
        start,
        end: start + FRAC_PI_2,
    };
    let profile = [
        line([-22.0, -20.0], [22.0, -20.0]),
        arc([22.0, -12.0], -FRAC_PI_2),
        line([30.0, -12.0], [30.0, 12.0]),
        arc([22.0, 12.0], 0.0),
        line([22.0, 20.0], [-22.0, 20.0]),
        arc([-22.0, 12.0], FRAC_PI_2),
        line([-30.0, 12.0], [-30.0, -12.0]),
        arc([-22.0, -12.0], PI),
    ];
    let b = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        h,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let s = 8.0 * FRAC_1_SQRT_2;
    let at: Vec<[f64; 3]> = [
        [0.0, -20.0],
        [30.0, 0.0],
        [0.0, 20.0],
        [-30.0, 0.0],
        [22.0 + s, -12.0 - s],
        [22.0 + s, 12.0 + s],
        [-22.0 - s, 12.0 + s],
        [-22.0 - s, -12.0 - s],
    ]
    .iter()
    .map(|p| [p[0], p[1], h])
    .collect();
    let edges = edges_at(&b.to_smb(false).unwrap(), &at);
    (b, edges)
}

/// The section a round of radius `r` takes off a right-angled edge of a wall `h` high, its
/// area and its first moment about the wall: the region between the edge and the arc, whose
/// distance from the wall at height `w` is `r - sqrt(r^2 - t^2)`, `t = w - h + r`, over the
/// wall (`t >= 0`). Past `r = h` the arc runs below the wall's foot and is cut there. With
/// `F(t) = (t sqrt(r^2 - t^2) + r^2 asin(t / r)) / 2` (the integral of `sqrt(r^2 - t^2)`) and
/// `a = max(r - h, 0)`, the area is `r (r - a) - (pi r^2 / 4 - F(a))` and the moment half the
/// integral of the distance squared, `2 r^2 (r - a) - (r^3 - a^3) / 3 - 2 r (pi r^2 / 4 -
/// F(a))`.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn round_section(r: f64, h: f64) -> (f64, f64) {
    let a = (r - h).max(0.0);
    let f = |t: f64| (t * (r * r - t * t).sqrt() + r * r * (t / r).asin()) / 2.0;
    let under = std::f64::consts::PI * r * r / 4.0 - f(a);
    let area = r * (r - a) - under;
    let moment = (2.0 * r * r * (r - a) - (r * r * r - a * a * a) / 3.0 - 2.0 * r * under) / 2.0;
    (area, moment)
}

/// The plate `h` thick with its whole top outline rounded `r`: the sides, 2 (44 + 24) = 136
/// long, each lose the section; the corner arcs, a whole circle of radius 8 about their axes
/// together, lose it turned about them (Pappus: 2 pi (8 area - moment)).
fn rounded_plate_volume(r: f64, h: f64) -> f64 {
    use std::f64::consts::PI;
    let (area, moment) = round_section(r, h);
    h * (2400.0 - (4.0 - PI) * 64.0) - 136.0 * area - 2.0 * PI * (8.0 * area - moment)
}

/// tangency-labs/solidcraft#10843: the 1.1 plate's top outline rounded past its thickness in one
/// call. Each round overflows the wall below it, whose foot is a cliff: the round is built on the
/// walls continued and trimmed where it crosses the bottom face, so the walls go and the sharp
/// edge moves down to the bottom (generic-blend.md §3.4). Each of the eight edges is first
/// classified alone, and a corner arc alone, its ends running on into unrounded sides, fails in
/// its trace (no section points, status 1001): that failure was the answer for the whole outline,
/// "Fillet Surface Computation Failure", though the outline together builds. An edge that cannot
/// be classified alone now goes as the first call found it, here with the others, in one pass. At
/// 1.0 and 1.1 the round stays on the walls and builds as before. The volume is the closed form
/// at each radius (`rounded_plate_volume`; MEASURED within 1e-15 of it).
#[test]
fn a_plate_s_whole_top_rounded_past_its_thickness_is_trimmed_at_its_bottom() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    for r in [1.0, 1.1, 1.3, 2.0] {
        let (b, edges) = rounded_plate(h);
        let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert_eq!(made.dropped, vec![false; 8], "r {r}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
        let (v, want) = (b.volume(1e-8).unwrap(), rounded_plate_volume(r, h));
        assert!((v - want).abs() <= 1e-10 * want, "r {r}: {v}, want {want}");
    }
}

/// The volume a Fillet of `r` takes off a convex prism `h` high over `outline` (counterclockwise),
/// at the top edge from corner `top` to the next one and at the upright edge at corner `up`. At
/// the distance `d` from the top edge's wall the prism is `h` high, less `r - sqrt(r^2 - (r - d)^2)`
/// where `d < r`. The width there is the outline's chord parallel to that wall, ended at the
/// upright round's arc where the chord runs past it. The two are integrated over `d` by the
/// midpoint rule, with `d = r (1 - cos t)` on the round, where the height has no bounded slope.
#[allow(clippy::disallowed_methods)] // the test's own integral, not ops computing geometry
fn taken_by_two_rounds(outline: &[[f64; 2]], h: f64, r: f64, top: usize, up: usize) -> f64 {
    let n = outline.len();
    let corner = |i: usize| outline[i % n];
    // the walls' inner normals and offsets: inside is `u . p >= c`
    let walls: Vec<([f64; 2], f64)> = (0..n)
        .map(|i| {
            let (a, b) = (corner(i), corner(i + 1));
            let l = (b[0] - a[0]).hypot(b[1] - a[1]);
            let u = [(a[1] - b[1]) / l, (b[0] - a[0]) / l];
            (u, u[0] * a[0] + u[1] * a[1])
        })
        .collect();
    // the arc's centre, `r` from both walls at the upright edge, and the line of its two ends
    let ((a, ca), (b, cb)) = (walls[(up + n - 1) % n], walls[up]);
    let det = a[0] * b[1] - a[1] * b[0];
    let centre = [
        ((ca + r) * b[1] - (cb + r) * a[1]) / det,
        ((cb + r) * a[0] - (ca + r) * b[0]) / det,
    ];
    let past = |p: [f64; 2]| {
        let q = [p[0] - centre[0], p[1] - centre[1]];
        let (s, t) = (-(q[0] * a[0] + q[1] * a[1]), -(q[0] * b[0] + q[1] * b[1]));
        // between the two contact directions and outside the ball
        let c = a[0] * b[0] + a[1] * b[1];
        s - c * t > 0.0 && t - c * s > 0.0 && q[0].hypot(q[1]) > r
    };
    let (wall, offset) = walls[top];
    let along = [wall[1], -wall[0]];
    let width = |d: f64, rounded: bool| -> f64 {
        let foot = [wall[0] * (offset + d), wall[1] * (offset + d)];
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        for (u, c) in &walls {
            let slope = u[0] * along[0] + u[1] * along[1];
            let left = c - (u[0] * foot[0] + u[1] * foot[1]);
            if slope > 1e-12 {
                lo = lo.max(left / slope);
            } else if slope < -1e-12 {
                hi = hi.min(left / slope);
            } else if left > 0.0 {
                return 0.0;
            }
        }
        if hi <= lo {
            return 0.0;
        }
        let at = |t: f64| [foot[0] + t * along[0], foot[1] + t * along[1]];
        let q = [foot[0] - centre[0], foot[1] - centre[1]];
        let half = -(q[0] * along[0] + q[1] * along[1]);
        let square = half * half - (q[0] * q[0] + q[1] * q[1] - r * r);
        if rounded && (past(at(lo)) || past(at(hi))) {
            if square <= 0.0 {
                return 0.0;
            }
            if past(at(lo)) {
                lo = half - square.sqrt();
            }
            if past(at(hi)) {
                hi = half + square.sqrt();
            }
        }
        (hi - lo).max(0.0)
    };
    let far = outline
        .iter()
        .map(|p| wall[0] * p[0] + wall[1] * p[1] - offset)
        .fold(0.0, f64::max);
    let steps = 40_000_u32;
    let mut taken = 0.0;
    for i in 0..steps {
        let share = (f64::from(i) + 0.5) / f64::from(steps);
        let t = share * std::f64::consts::FRAC_PI_2;
        let (d, dd) = (
            r * (1.0 - t.cos()),
            r * t.sin() * std::f64::consts::FRAC_PI_2,
        );
        let height = h - r + r * t.sin();
        taken += (width(d, false) * h - width(d, true) * height) * dd;
        let d = r + share * (far - r);
        taken += (width(d, false) - width(d, true)) * h * (far - r);
    }
    taken / f64::from(steps)
}

/// tangency-labs/solidcraft#44575: a top edge and an upright edge that do not meet, both rounded
/// wider than the walls beside them, so that both rounds run on past one corner of the block and
/// cross there. Both overflow, and built in one pass each stayed whole: a flap of the upright
/// round stuck out of the block, or the body was turned inside out. One is built after the other,
/// and the volume is the outline's less both rounds (`taken_by_two_rounds`), whichever edge is
/// picked first. Fillet 8 and 10 on the first block do not reach that corner together.
#[test]
fn two_overflowing_rounds_that_cross_past_a_corner_are_trimmed_by_each_other() {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let cut_corner = [
        [0.0, 0.0],
        [30.0, 0.0],
        [30.0, 12.0],
        [24.0, 20.0],
        [0.0, 20.0],
    ];
    let leaning = [
        [25.0, 0.0],
        [4.0, 8.0],
        [-5.0, 9.0],
        [-16.0, -2.0],
        [8.0, -9.0],
    ];
    for (outline, h, top, up, sizes) in [
        (cut_corner, 20.0, 3, 1, [8.0, 10.0, 14.0, 16.0]),
        (leaning, 12.0, 0, 3, [8.0, 10.0, 11.0, 11.5]),
    ] {
        let at = |i: usize| [outline[i % 5][0], outline[i % 5][1], 0.0];
        let profile: Vec<Curve> = (0..5)
            .map(|i| Curve::Line {
                start: at(i),
                end: at(i + 1),
            })
            .collect();
        let up_axis = [0.0, 0.0, 1.0];
        let block = || extrude(&profile, up_axis, h, 0.0, DraftCorner::default(), true).unwrap();
        let b = block();
        let (p, q, u) = (at(top), at(top + 1), at(up));
        let picks = [
            [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, h],
            [u[0], u[1], h / 2.0],
        ];
        let edges = edges_at(&b.to_smb(false).unwrap(), &picks);
        let whole = b.volume(1e-10).unwrap();
        for r in sizes {
            let want = taken_by_two_rounds(&outline, h, r, top, up);
            for picked in [[edges[0], edges[1]], [edges[1], edges[0]]] {
                let b = block();
                let made = blend(&b, Blend::Round, &picked, &[r], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
                assert_eq!(made.dropped, vec![false; 2], "r {r}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
                let taken = whole - b.volume(1e-10).unwrap();
                assert!((taken - want).abs() < 1e-3, "r {r}: {taken}, want {want}");
            }
        }
    }
}

/// Two upright edges of one wall 52 wide and a top edge that touches neither, all rounded at
/// 61.6162. The uprights' rounds take 46 and 50 off that wall, so they overlap on it, and the three
/// together are refused. The try after that heals the part over the wall: the walls beside it meet
/// at (149, -48), far outside the block, and a round of that corner built after the top edge's left
/// 13,671 of 412,920. The uprights alone build, and so does the top edge on their result: the
/// outline less the rounds, integrated in 400,000 strips by a program outside the kernel.
#[test]
fn two_uprights_that_consume_their_wall_beside_a_top_edge_are_refused() {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let outline = [
        [57.71229, 9.58926],
        [10.06482, 39.67828],
        [-50.28707, 20.38362],
        [-44.87944, -33.74049],
        [43.05822, -40.25453],
    ];
    let (h, r) = (63.5219, 61.6162);
    let at = |i: usize| [outline[i % 5][0], outline[i % 5][1], 0.0];
    let profile: Vec<Curve> = (0..5)
        .map(|i| Curve::Line {
            start: at(i),
            end: at(i + 1),
        })
        .collect();
    let block = || {
        let up = [0.0, 0.0, 1.0];
        extrude(&profile, up, h, 0.0, DraftCorner::default(), true).unwrap()
    };
    let picks = [
        [57.71229, 9.58926, 31.76095],
        [43.05822, -40.25453, 31.76095],
        [-20.111125, 30.03095, 63.5219],
    ];
    let e = edges_at(&block().to_smb(false).unwrap(), &picks);
    for picked in [[e[0], e[1], e[2]], [e[2], e[1], e[0]], [e[1], e[2], e[0]]] {
        let b = block();
        let whole = b.volume(1e-10).unwrap();
        let refused = blend(&b, Blend::Round, &picked, &[r], &[], Corners::Filled);
        assert!(
            matches!(
                refused,
                Err(solidcore_ops::Error::TooLarge { size, .. }) if (size - 33.245).abs() < 0.01
            ),
            "{refused:?}"
        );
        assert_eq!(b.volume(1e-10).unwrap().to_bits(), whole.to_bits());
    }
    let b = block();
    blend(&b, Blend::Round, &e[..2], &[r], &[], Corners::Filled).unwrap();
    assert!((b.volume(1e-10).unwrap() - 359_680.126).abs() < 2e-3);
    let top = edges_at(&b.to_smb(false).unwrap(), &picks[2..]);
    blend(&b, Blend::Round, &top, &[r], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert!((b.volume(1e-10).unwrap() - 298_050.553).abs() < 2e-3);
}

/// A plate 60 x 40 x 20 with a ball of radius `r` cut out of its top, the ball's centre in the
/// top face `gap` from the plate's side at `side` degrees about z (a multiple of 90), and the
/// indices of the pocket's rim's arcs.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn open_ball_pocket(r: f64, gap: f64, side: f64) -> (Body, Vec<usize>) {
    let (sin, cos) = side.to_radians().sin_cos();
    let centre = [(30.0 - gap) * cos.round(), (20.0 - gap) * sin.round(), 20.0];
    let plate = solidcore_ops::make_box([-30.0, -20.0, 0.0], [60.0, 40.0, 20.0]).unwrap();
    let ball = solidcore_ops::make_sphere(centre, r).unwrap();
    let b = solidcore_ops::boolean::boolean(plate, ball, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let at: Vec<[f64; 3]> = (0..72)
        .map(|i| {
            let (s, c) = f64::from(5 * i + 2).to_radians().sin_cos();
            [centre[0] + r * c, centre[1] + r * s, 20.0]
        })
        .filter(|p| p[0].abs() < 30.0 && p[1].abs() < 20.0)
        .collect();
    let mut edges = edges_at(&b.to_smb(false).unwrap(), &at);
    edges.sort_unstable();
    edges.dedup();
    (b, edges)
}

/// What a chamfer `d` takes off the rim of [`open_ball_pocket`]: at the depth `z` the chamfer's
/// cone has a circle that runs from `r + d` on the face to `r cos(t)` at `r sin(t)`, the chord
/// `d` from the rim round the ball (`t = 2 asin(d / 2r)`), and the ball one of radius
/// `sqrt(r^2 - z^2)`; both are cut off at the side, `gap` from the centre. Simpson's rule over
/// the depth.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn open_ball_pocket_chamfer(r: f64, gap: f64, d: f64) -> f64 {
    let inside = |rho: f64| {
        let past = if rho > gap {
            rho * rho * (gap / rho).acos() - gap * (rho * rho - gap * gap).sqrt()
        } else {
            0.0
        };
        std::f64::consts::PI * rho * rho - past
    };
    let (sin, cos) = (2.0 * (d / (2.0 * r)).asin()).sin_cos();
    let n = 20_000;
    let step = r * sin / f64::from(n);
    (0..=n)
        .map(|i| {
            let weight = match i {
                0 => 1.0,
                _ if i == n => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            let z = step * f64::from(i);
            let cone = r + d + (r * cos - r - d) * z / (r * sin);
            weight * step / 3.0 * (inside(cone) - inside((r * r - z * z).sqrt()))
        })
        .sum()
}

/// Chamfers the pocket's rim by `d` and holds the result to the closed form, with one face more
/// for each of the rim's arcs and no other.
fn chamfer_open_ball_pocket(r: f64, gap: f64, side: f64, d: f64) {
    let case = format!("ball {r}, {gap} from the side at {side} degrees, chamfer {d}");
    let (b, edges) = open_ball_pocket(r, gap, side);
    let (faces, before) = (b.counts().unwrap()[0], b.volume(1e-10).unwrap());
    let sizes = vec![d; edges.len()];
    let refused = blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).err();
    assert!(refused.is_none(), "{case}: {refused:?}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case}");
    let (taken, want) = (
        before - b.volume(1e-10).unwrap(),
        open_ball_pocket_chamfer(r, gap, d),
    );
    assert!(
        (taken - want).abs() <= 1e-6 * want,
        "{case}: it took off {taken}, not {want}"
    );
    assert_eq!(b.counts().unwrap()[0], faces + edges.len(), "{case}");
}

/// The rim of a ball's pocket that opens through a plate's side, chamfered so wide that the
/// chamfer's edge on the ball no longer reaches the side while the ball still does (#32020): the
/// chamfer takes the whole edge between the ball and the side, and its two ends meet past it.
/// Each end was closed with a flat cap where its edge on the ball comes nearest the side: a thin
/// piece of wall between the two caps stayed, or a wall of no thickness where they coincide. On
/// the sides away from the ball's seam; at every side, as the app builds it:
/// `kernel-solidcore`'s `a_chamfer_past_a_ball_pocket_s_opening_leaves_no_wall_in_it`.
#[test]
fn a_chamfer_past_a_ball_pocket_s_opening_leaves_no_wall_in_it() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for side in [90.0, 180.0, 270.0] {
        for d in [3.3, 3.5, 3.8] {
            chamfer_open_ball_pocket(5.0, 4.0, side, d);
        }
    }
}

/// The same plate's front side alone, rounded 1.3 past the 1.1 thickness, now builds (#34106):
/// its R = 8 upright corner cylinders continue axially past the bottom face to cut the
/// overflowing round while staying inside their 90-degree angular spans (historically #27832
/// checked a refusal here when open ends were cut only by planes; the corner arc alone right
/// below still covers #27832's fit-search refusal at 1.099).
#[test]
#[allow(clippy::disallowed_methods)] // analytical closed-form integral oracle in test
fn a_plate_s_side_alone_rounded_past_its_thickness_builds() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    let (b, edges) = rounded_plate(h);
    let front = edges[0];
    let before = b.volume(1e-10).unwrap();
    let made = blend(&b, Blend::Round, &[front], &[1.3], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.solid_count().unwrap(), 1);
    let taken = before - b.volume(1e-10).unwrap();
    // Exact removed volume for r = 1.3, h = 1.1 on the 60x40 plate with R = 8 upright corners:
    // at height z = h - r + r sin(theta) (theta in [asin((r - h)/r), pi/2]), the round cuts
    // depth y_lim = -20 + r(1 - cos(theta)), intersecting the R = 8 corners at u1 = y_lim + 12.
    let (r, rc, straight) = (1.3_f64, 8.0_f64, 44.0_f64);
    let antideriv = |u: f64| -> f64 {
        let clamped = (u / rc).clamp(-1.0, 1.0);
        0.5 * (u * (rc * rc - u * u).max(0.0).sqrt() + rc * rc * clamped.asin())
    };
    let f0 = antideriv(-rc);
    let (t0, t1) = (((r - h) / r).asin(), std::f64::consts::FRAC_PI_2);
    let n = 1000usize;
    let step = (t1 - t0) / n as f64;
    let integrand = |theta: f64| -> f64 {
        let c = theta.cos();
        let u1 = (-8.0 + r * (1.0 - c)).min(0.0);
        (straight * (u1 + rc) + 2.0 * (antideriv(u1) - f0)) * r * c
    };
    let expected: f64 = (0..=n)
        .map(|i| {
            let w = match i {
                0 => 1.0,
                _ if i == n => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            w * integrand(t0 + i as f64 * step)
        })
        .sum::<f64>()
        * step
        / 3.0;
    assert!(
        (taken - expected).abs() < 1e-4,
        "taken={taken:.9} expected={expected:.9}"
    );
}

/// A single corner arc on the same plate should give the usable radius when the
/// rolling ball would carry its rail past the bottom.
#[test]
fn a_plate_s_corner_arc_alone_reports_the_radius_that_fits() {
    use solidcore_ops::{Error, FitKind, RoomReason};
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let h = 1.1;
    let (b, edges) = rounded_plate(h);
    let arc = edges[4];
    let size = match blend(&b, Blend::Round, &[arc], &[1.3], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(RoomReason::RailLeavesFace),
            ..
        }) => size,
        other => panic!("{other:?}"),
    };
    // under the thickness by a step of a search for the largest (0.001 for a round asked at
    // 1.3), not by the kernel's margin (0.01), which that search then passed (#27832)
    let margin = 1000.0 * edge_tolerance(&b.to_smb(false).unwrap(), arc);
    assert!(size > h - margin && size < h, "size {size}");
    assert!((size - 1.099).abs() <= 1e-12, "size {size}");
    let made = blend(&b, Blend::Round, &[arc], &[size], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.solid_count().unwrap(), 1);
}

#[test]
fn a_bore_near_the_corner_blocks_the_wall_height_certificate() {
    use solidcore_ops::boolean::boolean;
    use solidcore_ops::{make_cylinder, BooleanOp, Error, FitKind};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (plate, _) = rounded_plate(1.1);
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let z = 7.4 * diagonal;
    let bore = make_cylinder([22.0 + z, -12.0 - z, -1.0], 0.18, 3.0).unwrap();
    let plate = boolean(plate, bore, BooleanOp::Subtract).unwrap().unwrap();
    let corner = [22.0 + 8.0 * diagonal, -12.0 - 8.0 * diagonal, 1.1];
    let arc = edges_at(&plate.to_smb(false).unwrap(), &[corner])[0];
    let refusal = blend(&plate, Blend::Round, &[arc], &[1.3], &[], Corners::Filled).unwrap_err();
    if let Error::TooLarge {
        size,
        kind: FitKind::Radius,
        ..
    } = refusal
    {
        assert!(
            (size - 1.09).abs() > 1e-9,
            "the cap rail meets the bore before the wall's foot sets its limit"
        );
    }
}

/// A round whose G^n section certificate starts with every first span unproved builds within
/// its work budget (SolidCraft's fuzz `atomic_commands`, seed 2: its body `b27` as the rig's
/// export gives it, edges 28 and 22 of the five-edge tangent chain at their record indices,
/// rounded 2.99). Edge 28's face is a 3 mm round already in the body, so the ball's offset tube
/// is 0.01 across, near the focal distance. Before the certificate kept the offset's
/// cancellation there (#16652), its spans stayed unproved: without a budget it certified after
/// 1,271 halvings (about 450 s, measured 2026-11-11) and the operation then failed with status
/// 1001; with this budget it was refused at 123 halvings (165 stations). It now certifies
/// within the budget, and the round builds a valid body. No real round is refused end to end
/// any more: the refusal itself is covered by the kernel's tests on synthetic rounds
/// (`blend::fillet_section::section`, `work_budget_case` and `budget_round`) and by
/// `blend::tests::a_certificate_past_its_budget_is_refused_as_not_certified`. A guard
/// cancels the round after five minutes, so a certificate that stops being held to its budget
/// fails the test instead of running on.
#[test]
fn the_fuzz_round_near_a_focal_distance_builds_within_its_budget() {
    use solidcore_ops::blend::{blend_ordered, BlendOptions};
    use std::io::Read;
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let gz: &[u8] = include_bytes!("data/atomic_seed2_b27.bodies.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut records: serde_json::Value = serde_json::from_str(&text).unwrap();
    let record: solidcore_record::brep::Brep =
        serde_json::from_value(records["b27"].take()).unwrap();
    let (input, order) = Body::from_record(&record, true).unwrap();
    let v0 = input.volume(1e-8).unwrap();
    // 5,577.325354466 with the integrator before #16735, which leaked through the tolerant
    // edges' gaps; with them closed it reads 1.3e-5 lower (MEASURED: no closed form). The move
    // is checked on the body: within its old leak bound, and origin-free.
    assert!((v0 - 5_577.325_341_277_863).abs() <= 1e-9 * v0, "{v0}");
    {
        let mut k = Kernel::default();
        let mut b = volume_leak::read_smb(&mut k, &input.to_smb(false).unwrap(), false);
        volume_leak::assert_moved_by_the_old_leak(&k, &mut b, 5_577.325_354_466, v0, 1e-8);
    }
    let (body, order) = input.copy_with_order(&order).unwrap();
    // a guard: a certificate that is not held to its budget is cancelled after five minutes
    // (and the test fails, Cancelled), instead of running on for hours. Held to it, the round
    // built in 74 to 85 s (goldens profile, a loaded 32-thread box, 2026-11-15)
    let token = solidcore_ops::cancel::CancelToken::default();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let guard = {
        let token = token.clone();
        std::thread::spawn(move || {
            if done_rx
                .recv_timeout(std::time::Duration::from_secs(300))
                .is_err()
            {
                token.cancel();
            }
        })
    };
    let r = solidcore_ops::cancel::within(&token, || {
        blend_ordered(
            &body,
            &order,
            Blend::Round,
            &[28, 22],
            &[2.99],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
    });
    let _ = done_tx.send(());
    guard.join().unwrap();
    r.unwrap();
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(body.counts().unwrap()[0], 16);
    // the round removes 26.371 of 5,577.325. Tolerance chosen, not derived: 1e-6 of the
    // volume (0.0056), far above the volume integral's 1e-8 accuracy and small station moves
    // a later certificate may make, and some 5,000 times below what the round removes
    let v = body.volume(1e-8).unwrap();
    assert!((v - 5_550.953_986_400).abs() <= 1e-6 * v, "{v}");
}

/// tangency-labs/solidcraft#37198: a bar 30 long (x from -15 to 15) whose side leans out, turns up
/// through an arc of radius 4.35 and goes on as an upright wall at y = 20.35; with `stepped`, its
/// end x = 15 is cut back above z = 32, across the arc, by a step leaning 45 degrees.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn bar_with_a_narrow_round(stepped: bool) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let along_x = |points: &[[f64; 2]]| -> Vec<Curve> {
        points
            .windows(2)
            .map(|w| Curve::Line {
                start: [-15.0, w[0][0], w[0][1]],
                end: [-15.0, w[1][0], w[1][1]],
            })
            .collect()
    };
    let mut profile = along_x(&[[-4.0, 9.0], [-0.85, 9.0], [19.15, 30.0]]);
    profile.push(Curve::Arc {
        center: [-15.0, 16.0, 33.0],
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 1.0, 0.0],
        radius: 4.35,
        start: -(3.0_f64.atan2(3.15)),
        end: 0.0,
    });
    profile.extend(along_x(&[
        [20.35, 33.0],
        [20.35, 56.0],
        [-4.0, 56.0],
        [-4.0, 9.0],
    ]));
    let bar = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        30.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    if stepped {
        cut_step(bar)
    } else {
        bar
    }
}

/// `bar` ([`bar_with_a_narrow_round`]) with its step cut.
fn cut_step(bar: Body) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let corners = [
        [10.0, 37.0],
        [10.0, 57.0],
        [16.0, 57.0],
        [16.0, 31.0],
        [10.0, 37.0],
    ];
    let profile: Vec<Curve> = corners
        .windows(2)
        .map(|w| Curve::Line {
            start: [w[0][0], -5.0, w[0][1]],
            end: [w[1][0], -5.0, w[1][1]],
        })
        .collect();
    let step = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        27.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    solidcore_ops::boolean::boolean(bar, step, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// tangency-labs/solidcraft#37198: the end edges of the leaning side and of the arc over it, rounded
/// together. The leaning side's round overflows its face and goes first; carried on straight past the
/// arc's edge into the step, it takes that edge whole. At 1 one pass over both builds, so both are
/// rounded and neither is `dropped`: the same volume as the bar without its step, its whole end
/// outline rounded on that side, and the step cut after. At 2.3 and 2.4 the arc's own round does not
/// fit, so the leaning side's round stands as it is built alone, and the arc's pick is `dropped`.
#[test]
fn a_round_that_runs_on_into_an_arc_rounds_it_too_where_that_builds() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let leaning = [15.0, 9.15, 19.5];
    let on_arc = [15.0, 19.825, 30.928];
    for r in [2.3, 2.4] {
        let volumes: Vec<f64> = [&[on_arc, leaning][..], &[leaning][..]]
            .into_iter()
            .map(|picks| {
                let b = bar_with_a_narrow_round(true);
                let edges = edges_at(&b.to_smb(false).unwrap(), picks);
                let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
                let taken: Vec<bool> = picks.iter().map(|&p| p == on_arc).collect();
                assert_eq!(made.dropped, taken, "r {r}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
                b.volume(1e-8).unwrap()
            })
            .collect();
        let (v, alone) = (volumes[0], volumes[1]);
        assert!(
            (v - alone).abs() <= 1e-10 * alone,
            "r {r}: {v}, alone {alone}"
        );
    }
    let b = bar_with_a_narrow_round(true);
    let edges = edges_at(&b.to_smb(false).unwrap(), &[on_arc, leaning]);
    let made = blend(&b, Blend::Round, &edges, &[1.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false, false]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let whole = bar_with_a_narrow_round(false);
    let outline = edges_at(
        &whole.to_smb(false).unwrap(),
        &[on_arc, leaning, [15.0, 20.35, 45.0]],
    );
    blend(&whole, Blend::Round, &outline, &[1.0], &[], Corners::Filled).unwrap();
    let (v, want) = (
        b.volume(1e-8).unwrap(),
        cut_step(whole).volume(1e-8).unwrap(),
    );
    assert!((v - want).abs() <= 1e-8 * want, "{v}, want {want}");
}

/// A plate 20 high whose front wall y = 0 turns `turn` degrees through a rounded corner of radius
/// `c` onto a wall 15 long. That wall ends at x = const, of which only a strip `strip` high is left
/// under the top: a 45 degree chamfer takes the rest from below. With it a point on each of the
/// three top edges, front to back.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn plate_with_an_undercut_end(c: f64, turn: f64, strip: f64) -> (Body, [[f64; 3]; 3]) {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let (sin, cos) = turn.to_radians().sin_cos();
    let from = [40.0 + c * sin, c * (1.0 - cos)];
    let to = [from[0] + 15.0 * cos, from[1] + 15.0 * sin];
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let profile = [
        line([0.0, 0.0], [40.0, 0.0]),
        Curve::Arc {
            center: [40.0, c, 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [0.0, -1.0, 0.0],
            radius: c,
            start: 0.0,
            end: turn.to_radians(),
        },
        line(from, to),
        line(to, [to[0], 60.0]),
        line([to[0], 60.0], [0.0, 60.0]),
        line([0.0, 60.0], [0.0, 0.0]),
    ];
    let up = [0.0, 0.0, 1.0];
    let plate = extrude(&profile, up, 20.0, 0.0, DraftCorner::default(), true).unwrap();
    let under = [to[0], 0.5 * (to[1] + 60.0), 0.0];
    let under = edges_at(&plate.to_smb(false).unwrap(), &[under]);
    let depth = [20.0 - strip];
    blend(&plate, Blend::Chamfer, &under, &depth, &[], Corners::Filled).unwrap();
    let (sin, cos) = (0.5 * turn).to_radians().sin_cos();
    let tops = [
        [20.0, 0.0, 20.0],
        [40.0 + c * sin, c * (1.0 - cos), 20.0],
        [0.5 * (from[0] + to[0]), 0.5 * (from[1] + to[1]), 20.0],
    ];
    (plate, tops)
}

/// The volume a round of `r` takes off the three edges of [`plate_with_an_undercut_end`]. Its
/// section is a square corner less a quarter disc, `area` = (1 - pi/4) r^2, whose first moment from
/// the wall is `moment` = (5/3 - pi/2) r^3 / 2.
/// - Along the front wall: 40 `area`.
/// - Round the corner (Pappus): `turn` (c `area` - `moment`).
/// - Along the last wall, cut slantwise by the end x = const: 15 `area` + tan(turn) `moment`.
/// - Less what the undercut had taken from that: `h` under the top the section is
///   d(h) = r - sqrt(r^2 - (r - h)^2) deep and the undercut reaches h - strip in from the end, so it
///   is the integral over h from strip to r of (h - strip) d(h) / cos(turn). With u = r - h and
///   m = r - strip that is (r m^2 / 2 - the integral over u from 0 to m of
///   (m - u) sqrt(r^2 - u^2)) / cos(turn).
#[allow(clippy::disallowed_methods)] // the test's expectation, not ops computing geometry
fn taken_by_a_round(c: f64, turn: f64, strip: f64, r: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    let turn = turn.to_radians();
    let area = (1.0 - FRAC_PI_4) * r * r;
    let moment = 0.5 * (5.0 / 3.0 - FRAC_PI_2) * r.powi(3);
    let m = (r - strip).max(0.0);
    let root = (r * r - m * m).sqrt();
    let sections = 0.5 * (m * root + r * r * (m / r).asin());
    let undercut = 0.5 * r * m * m - (m * sections - (r.powi(3) - root.powi(3)) / 3.0);
    55.0 * area + turn * (c * area - moment) + turn.tan() * moment - undercut / turn.cos()
}

/// A round along a front wall, its rounded corner and the wall after it, which ends on a face lower
/// than the round is large. That last wall's round overflows the low face and goes first; carried
/// on straight past the corner it is to end on the front wall, and it misses that wall's edge where
/// it takes the corner whole (r over c (1 - cos turn), 1.17157 for 4 and 45 degrees). One pass over
/// the three builds. The sizes lie on both sides of the strip's height, of that limit and of the
/// corner's own radius.
#[test]
fn a_round_past_a_low_end_goes_round_the_corner_before_it() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for (c, turn, strip, r) in [
        (4.0, 45.0, 1.0, 0.9),
        (4.0, 45.0, 1.0, 1.1),
        (4.0, 45.0, 1.0, 1.171),
        (4.0, 45.0, 1.0, 1.172),
        (4.0, 45.0, 1.0, 2.0),
        (4.0, 45.0, 1.0, 3.9),
        (4.0, 20.0, 1.0, 2.0),
        (8.0, 45.0, 0.3, 3.0),
    ] {
        let of = format!("corner {c}, turn {turn}, strip {strip}, r {r}");
        let (plate, tops) = plate_with_an_undercut_end(c, turn, strip);
        let edges = edges_at(&plate.to_smb(false).unwrap(), &tops);
        let before = plate.volume(1e-10).unwrap();
        let made = blend(&plate, Blend::Round, &edges, &[r], &[], Corners::Filled);
        assert_eq!(made.expect(&of).dropped, vec![false; 3], "{of}");
        assert!(plate.check(CheckLevel::All).unwrap().is_valid(), "{of}");
        let taken = before - plate.volume(1e-10).unwrap();
        let want = taken_by_a_round(c, turn, strip, r);
        // chosen: 1e-5 of the round, far under what a missed corner or end leaves behind
        assert!(
            (taken - want).abs() <= 1e-5 * want,
            "{of}: {taken}, want {want}"
        );
    }
}

/// A block 40 wide and 20 high whose end leans out over 45 degrees, its plane x - z = 41. A 10 mm
/// bevel runs along the edge between that end and the front y = 0, and the edge between the bevel
/// and the front is rounded by 4, so the top runs round an arc of an ellipse there.
fn block_with_a_leaning_end() -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let block = solidcore_ops::make_box([0.0; 3], [80.0, 40.0, 20.0]).unwrap();
    let corners = [
        [36.0, -5.0],
        [66.0, 25.0],
        [90.0, 25.0],
        [90.0, -5.0],
        [36.0, -5.0],
    ];
    let profile: Vec<Curve> = corners
        .windows(2)
        .map(|w| Curve::Line {
            start: [w[0][0], -5.0, w[0][1]],
            end: [w[1][0], -5.0, w[1][1]],
        })
        .collect();
    let along = [0.0, 1.0, 0.0];
    let off = extrude(&profile, along, 50.0, 0.0, DraftCorner::default(), true).unwrap();
    let block = solidcore_ops::boolean::boolean(block, off, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for (kind, at, size) in [
        (Blend::Chamfer, [50.5, 0.0, 9.5], 10.0),
        (Blend::Round, [36.858, 0.0, 10.0], 4.0),
    ] {
        let edge = edges_at(&block.to_smb(false).unwrap(), &[at]);
        blend(&block, kind, &edge, &[size], &[], Corners::Filled).unwrap();
    }
    block
}

/// `block` ([`block_with_a_leaning_end`]) cut off at x = 60, which leaves an upright end 1 high
/// under its top.
fn cut_at_60(block: Body) -> Body {
    let end = solidcore_ops::make_box([60.0, -5.0, -5.0], [90.0, 45.0, 25.0]).unwrap();
    solidcore_ops::boolean::boolean(block, end, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The three top edges round the rounded corner of [`block_with_a_leaning_end`], cut off so that the
/// last ends on a face 1 high. A round of 3 along the arc alone does not fit, as its two ends meet
/// no round. In the chain it does, for its neighbours run on. The volume is that of the block rounded
/// before it is cut off, where no round overflows.
#[test]
fn an_arc_too_tight_for_a_round_alone_is_rounded_with_its_chain() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let tops = [[10.0, 0.0, 20.0], [46.68, 0.304, 20.0], [54.0, 5.05, 20.0]];
    let rounded = |body: &Body, r: f64| {
        let edges = edges_at(&body.to_smb(false).unwrap(), &tops);
        let made = blend(body, Blend::Round, &edges, &[r], &[], Corners::Filled);
        assert_eq!(made.expect("r").dropped, vec![false; 3], "{r}");
        assert!(body.check(CheckLevel::All).unwrap().is_valid(), "{r}");
    };
    for r in [1.0, 1.9, 2.5, 3.0, 3.5] {
        let after = cut_at_60(block_with_a_leaning_end());
        rounded(&after, r);
        let before = block_with_a_leaning_end();
        rounded(&before, r);
        let (v, want) = (
            after.volume(1e-10).unwrap(),
            cut_at_60(before).volume(1e-10).unwrap(),
        );
        // chosen: the least of these rounds takes off 21 mm3 of 39,000
        assert!((v - want).abs() <= 1e-7 * want, "r {r}: {v}, want {want}");
    }
}

/// tangency-labs/solidcraft#38050: a 60 x 30 x 10 block with a slot cut through it along y, leaning
/// `deg` degrees up from x (`sin`, `cos` its direction), `w` wide, the centres of its two round ends
/// at `low` and `high` in the front plane. The slot cuts the top front edge in two.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn block_with_a_leaning_slot(
    [low, high]: [[f64; 2]; 2],
    [sin, cos]: [f64; 2],
    deg: f64,
    w: f64,
) -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    use std::f64::consts::{FRAC_PI_2, PI};
    let h = 0.5 * w;
    let lean = deg.to_radians();
    // `side` 1 is the wall over the slot's middle line, -1 the one under it
    let at = |c: [f64; 2], side: f64| [c[0] - side * h * sin, 40.0, c[1] + side * h * cos];
    let round_end = |c: [f64; 2], start: f64| Curve::Arc {
        center: [c[0], 40.0, c[1]],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: h,
        start,
        end: start + PI,
    };
    let profile = [
        Curve::Line {
            start: at(low, -1.0),
            end: at(high, -1.0),
        },
        round_end(high, lean - FRAC_PI_2),
        Curve::Line {
            start: at(high, 1.0),
            end: at(low, 1.0),
        },
        round_end(low, lean + FRAC_PI_2),
    ];
    let slot = extrude(
        &profile,
        [0.0, -1.0, 0.0],
        50.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let block = solidcore_ops::make_box([0.0; 3], [60.0, 30.0, 10.0]).unwrap();
    solidcore_ops::boolean::boolean(block, slot, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// tangency-labs/solidcraft#38050: both pieces of an edge a leaning slot cuts in two, rounded
/// together and one at a time. At 45 degrees the right piece ends on the slot's upper round end,
/// whose axis is at z = 11.121 and which the flat wall takes over from at z = 9.707. A round of 1
/// touches the front face at z = 9, under that round end's lowest point (z = 9.121): its contact
/// line never meets the round end's surface, but ends on the flat wall the round end runs on into.
/// The same holds for a round of 2 at 30 and 45 degrees, and for none of the others.
///
/// The volumes are integrals over z of the slot's outline. With `a(z)` and `b(z)` where the slot
/// begins and ends at height z (on a round end's circle or a flat wall), the slot takes
/// `30 (b - a)`, and a round `r` takes `d(z) a(z)` from the left piece and `d(z) (60 - b(z))` from
/// the right one over `10 - r <= z <= 10`, `d = r - sqrt(r^2 - (z - 10 + r)^2)`. The two pieces
/// share nothing, so what both rounds take is the sum: 17282.009097 for the 45 degree block,
/// less 5.997736 and 5.667802, is 17270.343559.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn both_pieces_of_an_edge_a_leaning_slot_cuts_are_rounded_together() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let left = [2.0, 0.0, 10.0];
    let right = [58.0, 0.0, 10.0];
    let half = std::f64::consts::FRAC_1_SQRT_2;
    // sin 60 = cos 30, and sin 15 = (sqrt 6 - sqrt 2) / 4, cos 15 = (sqrt 6 + sqrt 2) / 4
    let long = 0.5 * 3.0_f64.sqrt();
    let (six, two) = (6.0_f64.sqrt(), 2.0_f64.sqrt());
    let at_15 = [0.25 * (six - two), 0.25 * (six + two)];
    // the round ends' centres 3 either way of (30, 9)
    let about = |[sin, cos]: [f64; 2]| {
        [
            [30.0 - 3.0 * cos, 9.0 - 3.0 * sin],
            [30.0 + 3.0 * cos, 9.0 + 3.0 * sin],
        ]
    };
    let at_45 = ([[27.879, 6.879], [32.121, 11.121]], [half, half], 45.0);
    let at_15 = (about(at_15), at_15, 15.0);
    let at_30 = (about([0.5, long]), [0.5, long], 30.0);
    let at_60 = (about([long, 0.5]), [long, 0.5], 60.0);
    let both = &[left, right][..];
    for ((centres, lean, deg), r, picks, want) in [
        (at_45, 1.0, both, 17_270.343_559),
        (at_45, 1.0, &[left][..], 17_276.011_361),
        (at_45, 1.0, &[right][..], 17_276.341_295),
        (at_45, 2.0, both, 17_235.352_711),
        (at_45, 2.0, &[right][..], 17_259.151_926),
        (at_30, 2.0, both, 17_183.542_206),
        (at_15, 1.0, both, 17_163.219_880),
        (at_15, 2.0, both, 17_130.519_335),
        (at_60, 1.0, both, 17_301.055_469),
        (at_60, 2.0, both, 17_265.400_749),
    ] {
        let b = block_with_a_leaning_slot(centres, lean, deg, 4.0);
        let edges = edges_at(&b.to_smb(false).unwrap(), picks);
        let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled);
        let made = made.unwrap_or_else(|e| panic!("{deg} degrees, r {r}, {picks:?}: {e}"));
        assert_eq!(
            made.dropped,
            vec![false; picks.len()],
            "{deg} degrees, r {r}"
        );
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{deg} degrees, r {r}, {picks:?}"
        );
        let v = b.volume(1e-8).unwrap();
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "{deg} degrees, r {r}, {picks:?}: {v}, want {want}"
        );
    }
}

/// Native-list edge picks, without a record conversion that could reorder the edges.
fn notch_rim_edges(b: &Body, points: &[[f64; 3]]) -> Vec<usize> {
    let k = Kernel::default();
    let held = b.lock();
    points
        .iter()
        .map(|p| {
            let p = Vec3::new(p[0], p[1], p[2]);
            held.edge_list()
                .iter()
                .enumerate()
                .map(|(i, &e)| {
                    (
                        i,
                        edge_closest_point(&k, &held, e, p)
                            .unwrap()
                            .closest
                            .distance,
                    )
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
                .0
        })
        .collect()
}

/// The working split/consume neighbour of the drafted notch. Its side seam at
/// `(x,19.15,30)` is parallel to x. The two picked edges have tangent
/// `(0,20,21)` at their join, so their square cap plane is
/// `20*(y-19.15)+21*(z-30)=0`: it contains that entire seam, independently of radius.
/// Coupling the two before trying the original split would force the arc's round
/// into the first pass instead of letting the first round consume it (r=2.3 and 2.4).
/// The partition must permit the already-working construction that consumes the
/// arc, covered end to end by
/// [`a_round_that_runs_on_into_an_arc_rounds_it_too_where_that_builds`].
/// Without the square-seam test this fails at `mitred_edges().is_empty()`.
#[test]
fn a_square_tangent_join_keeps_its_consumed_neighbour_out_of_the_first_pass() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_geom::p1::FilletErrorType;

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    for radius in [2.3, 2.4] {
        for turned in [false, true] {
            let b = bar_with_a_narrow_round(true);
            let mut points = [[15.0, 19.825, 30.928], [15.0, 9.15, 19.5]];
            if turned {
                b.transform(&[
                    [-1.0, 0.0, 0.0, 0.0],
                    [0.0, -1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [30.0, 40.0, 80.0, 1.0],
                ])
                .unwrap();
                for point in &mut points {
                    *point = [30.0 - point[0], 40.0 - point[1], 80.0 + point[2]];
                }
                points.reverse();
            }
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let edges = notch_rim_edges(&b, &points);
            let mut k = Kernel {
                fixes: solidcraft_fixes::solidcraft_fixes(),
                ..Kernel::default()
            };
            let mut held = b.lock();
            let picked: Vec<_> = edges.iter().map(|&i| held.edge_list()[i]).collect();
            let mut s = FilletSession::new(&mut k, &mut held).unwrap();
            s.set_overflow_first(true);
            s.prepare_constant_radius_edges(&mut k, &picked, radius, 1, 1, 1.0)
                .unwrap();
            assert!(s.do_fillet(&mut k).is_err());
            assert_eq!(s.error_info().code, FilletErrorType::OverflowFirst as i32);
            assert!(!s.overflow_edges().is_empty());
            assert!(s.mitred_edges().is_empty(), "r {radius}, turned {turned}");
            assert!(
                s.tangent_join_edges().is_empty(),
                "r {radius}, turned {turned}"
            );
        }
    }
}

/// The report's 160 x 100 x 60 block, rounded through-notch, optional two-wall draft,
/// and shallow chamfer. All choices are made from exact edge/face queries.
#[allow(clippy::disallowed_methods)] // test geometry and independently derived picks
fn notch_at_shallow_chamfer(drafted: bool) -> Body {
    use solidcore_ops::blend::{chamfer_sides_facing, ChamferSecond};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let block = solidcore_ops::make_box([0.0; 3], [160.0, 100.0, 60.0]).unwrap();
    let tool = solidcore_ops::make_box([50.0, 60.0, -5.0], [60.0, 60.0, 80.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(block, tool, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let upright = notch_rim_edges(&b, &[[50.0, 60.0, 30.0], [110.0, 60.0, 30.0]]);
    blend(&b, Blend::Round, &upright, &[15.0], &[], Corners::Filled).unwrap();
    let rounded = 816_000.0 + 27_000.0 * (1.0 - std::f64::consts::PI / 4.0);
    assert!((b.volume(1e-8).unwrap() - rounded).abs() < 1e-3);
    if drafted {
        let order = b.own_order();
        let faces: Vec<usize> = [[80.0, 60.0, 30.0], [50.0, 90.0, 30.0]]
            .iter()
            .map(|p| {
                (0..order.faces.len())
                    .find(|&i| {
                        b.face_distances(&order, i, &[*p]).unwrap()[0].is_some_and(|d| d < 1e-8)
                    })
                    .unwrap()
            })
            .collect();
        solidcore_ops::offset::draft(
            &b,
            &order,
            &faces,
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            2.0_f64.to_radians(),
        )
        .unwrap();
    }
    let edge = notch_rim_edges(&b, &[[25.0, 100.0, 60.0]]);
    chamfer_sides_facing(
        &b,
        &edge,
        10.0,
        ChamferSecond::Angle(20.0_f64.to_radians()),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    b
}

/// Check both overflow partitions and the final solid. The first try uses main's
/// split; tangent pairs are additional constraints only after that try refuses.
#[allow(clippy::disallowed_methods)] // test geometry and independently derived picks
fn check_notch_rim(radius: f64, drafted: bool, mirrored: bool, expected: f64) {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_geom::p1::FilletErrorType;

    let b = notch_at_shallow_chamfer(drafted);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    if mirrored {
        let before = b.volume(1e-8).unwrap();
        // Body::transform uses row vectors, with translation in the last row.
        b.transform(&[
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [160.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert!((b.volume(1e-8).unwrap() - before).abs() < 1e-3);
    }
    let shift = if drafted {
        60.0 * 2.0_f64.to_radians().tan()
    } else {
        0.0
    };
    // One point on each of the five spans; the arc picks need only be nearer their
    // arcs than their neighbouring straight spans. Reverse the reflected pick order.
    let mut points = [
        [80.0, 60.0 - shift, 60.0],
        [54.0 - shift, 64.0 - shift, 60.0],
        [106.0, 64.0 - shift, 60.0],
        [50.0 - shift, 82.0, 60.0],
        [110.0, 85.0, 60.0],
    ];
    if mirrored {
        for p in &mut points {
            p[0] = 160.0 - p[0];
        }
    }
    let mut edges = notch_rim_edges(&b, &points);
    if mirrored {
        edges.reverse();
    }
    assert_eq!(
        edges
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        5
    );
    let (copy, copy_order) = b.copy_with_order(&b.own_order()).unwrap();
    {
        let mut k = Kernel {
            fixes: solidcraft_fixes::solidcraft_fixes(),
            ..Kernel::default()
        };
        let mut held = copy.lock();
        let picked: Vec<_> = edges.iter().map(|&i| copy_order.edges[i]).collect();
        let mut s = FilletSession::new(&mut k, &mut held).unwrap();
        s.set_overflow_first(true);
        s.prepare_constant_radius_edges(&mut k, &picked, radius, 1, 1, 1.0)
            .unwrap();
        assert!(s.do_fillet(&mut k).is_err());
        assert_eq!(s.error_info().code, FilletErrorType::OverflowFirst as i32);
        assert_eq!(s.overflow_edges().len(), 1);
        assert!(s.mitred_edges().is_empty());
        let coupled = s.tangent_join_edges();
        // Three drafted seams lean out of a square cap. The back/right-arc seam
        // has x=95 throughout, so its square cap fits even with draft. Without
        // draft all four seams are square and none needs retry coupling. None of
        // these tangent joins is mandatory on the first attempt, even with draft.
        assert_eq!(coupled.len(), if drafted { 3 } else { 0 });
        if drafted {
            assert!(picked
                .iter()
                .all(|e| coupled.iter().any(|pair| pair.contains(e))));
        }
    }
    let made = blend(&b, Blend::Round, &edges, &[radius], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; 5]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let v = b.volume(1e-8).unwrap();
    assert!((v - expected).abs() < 1e-3, "{v} vs {expected}");
}

/// The drafted notch of SolidCraft #42252. Independent volume derivation (mm):
/// put `H=60`, `R=15`, `r=5`, `s=sin(2deg)`, `c=cos(2deg)`, `t=s/c`,
/// `a=50-H*t`, `b=60-H*t`, `k=(1-s)/c`, `q=tan(20deg)`, `D=10*q`.
/// The sharp notch section is `(60+t*z)*(40+t*z)`. Projecting the two cylindrical
/// corner sectors onto a horizontal plane restores areas
/// `AL=R²*(1-sqrt(1+2*t²)*acos(s²)/2)` and `AR=R²*(1-pi/4)/c`.
/// Thus the drafted body is `816000-180000*t-72000*t²+H*(AL+AR)`.
/// The chamfer removes `a*50*q+t*1000*q²/6`, leaving 814545.219076396.
///
/// For the rim, integrate the flux of `(0,0,z-H)` over the replaced wall patches
/// and the new rolling-ball envelope. This avoids treating tilted cylinders as tori.
/// The centre curve is at `z=H-r`; its circular section is
/// `m+r*(cos(theta)*Nh+sin(theta)*Z)`, where `Nh` is the horizontal wall normal.
/// Put `A(v)=sqrt(1-v²)-pi/4+asin(v)/2-v*sqrt(1-v²)/2`,
/// `B(v)=1/6-v²/2+v³/3`, `C(v)=(1-v)²/2`.
/// Integrating the envelope from `theta=asin(v)` to `pi/2` gives `A` and `B`;
/// integrating the old wall from its contact height to `H` gives `C`.
/// The straight top lengths are `L=(100-b-R*c,95-a-R*c,100-b-R/c)`;
/// their centre lengths are `Lc=(L0-r*s*k,L1-r*s*k,L2-r*t)`.
/// Their loss is `r²*sum(Lc*A(v))`, `v=(s,s,0)`, less
/// `t*((L0+L1)*d²/2-2*t*d³/3)`, `d=r*(1-s)`: 435.373981208.
/// On the left arc, `phi=0..pi/2`, `beta=t*(cos(phi)+sin(phi))`,
/// `f=(1+2*t²)/(1+beta²)^(3/2)`; on the right, `phi=pi/2..pi`,
/// `beta=t*sin(phi)`, `f=(1+t²)/(1+beta²)^(3/2)`.
/// Here `v=beta/sqrt(1+beta²)` and `R*f` is the horizontal ellipse's curvature
/// radius. The arcs' loss is the integral of
/// `r²*((R+r)*f*A(v)-r*B(v)-beta*R*f*C(v))`: 252.724940651.
/// Finally the chamfer already removed the overlap
/// `J=integral(0..D,(t*w+r*k-sqrt(r²-(r-w)²))*(10-w/q) dw)`
/// = 34.915798114. Hence `V=814545.219076396-435.373981208-252.724940651+J`
/// = 813892.035952651. These are mathematical integrals, not measured expectations.
/// The original split caps the straight overflow round at the original smooth
/// vertex; its wall contact lies across the tilted cylinder seam and is refused.
/// The coupled retry must still build with this hand-derived volume.
#[test]
fn a_drafted_notch_rim_keeps_its_tangent_joins_through_an_overflow() {
    check_notch_rim(5.0, true, false, 813_892.035_952_651);
}

/// The same integrals at `r=4`, the smallest size reported as refused: the straight
/// lengths lose 278.978359304, the arcs 159.335820515, and the chamfer already took
/// 24.181290374, so `V=814545.219076396-278.978359304-159.335820515+24.181290374`.
#[test]
fn a_drafted_notch_rim_builds_at_a_smaller_overflowing_radius() {
    check_notch_rim(4.0, true, false, 814_131.086_186_951);
}

/// Reflecting `x` to `160-x` preserves every integral in the preceding derivation.
/// Reversing the picks exchanges solver/rail order. The uncoupled reflected join has
/// the same off-face cap. The original split is still tried before coupling.
#[test]
fn a_reflected_drafted_notch_rim_keeps_its_joins_with_reversed_picks() {
    check_notch_rim(5.0, true, true, 813_892.035_952_651);
}

/// With zero draft the preceding integrals reduce to the closed form:
/// `V0=816000+27000*(1-pi/4)-2500*tan(20deg)=820884.324002603`;
/// `L=80+15*pi`, rim loss `L*r²*(1-pi/4)+(pi/2)*r³*(5/3-pi/2)-J`,
/// `r=5`, `D=10*tan(20deg)`,
/// `J=integral(0..D,(r-sqrt(r²-(r-w)²))*(10-w/tan(20deg)) dw)`
/// = 37.266846683361. Therefore `V=820220.741246373`.
/// This neighbour already built: its first split and volume must stay the same.
/// All four side seams lie in square cap planes, so there are no retry pairs.
#[test]
fn an_undrafted_notch_rim_keeps_its_volume_with_separable_joins() {
    check_notch_rim(5.0, false, false, 820_220.741_246_373);
}

/// The pocket of #42811's review, in mm: block `160*100*60`, pocket `60*40` from
/// `(50,45,20)`, upright corner rounds `R=12.604`, all four walls drafted 4 degrees
/// about z=0. The 30-degree chamfer has top width `d=14.217`; the rim round is
/// `r=3.172`. At the top the far wall is `y=85+60*t`, `t=tan(4deg)`, so the
/// chamfer reaches past that rim by `e=d-(100-85-60*t)>r`. The chamfer's lower
/// edge remains above the pocket floor. The expected bounds are derived below.
#[allow(clippy::disallowed_methods)] // test geometry and independently derived picks
fn pocket_at_wide_chamfer() -> Body {
    use solidcore_ops::blend::{chamfer_sides_facing, ChamferSecond};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let block = solidcore_ops::make_box([0.0; 3], [160.0, 100.0, 60.0]).unwrap();
    let tool = solidcore_ops::make_box([50.0, 45.0, 20.0], [60.0, 40.0, 60.0]).unwrap();
    let b = solidcore_ops::boolean::boolean(block, tool, solidcore_ops::BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let upright = notch_rim_edges(
        &b,
        &[
            [50.0, 45.0, 40.0],
            [110.0, 45.0, 40.0],
            [50.0, 85.0, 40.0],
            [110.0, 85.0, 40.0],
        ],
    );
    blend(&b, Blend::Round, &upright, &[12.604], &[], Corners::Filled).unwrap();
    let order = b.own_order();
    let faces: Vec<usize> = [
        [80.0, 45.0, 40.0],
        [50.0, 65.0, 40.0],
        [110.0, 65.0, 40.0],
        [80.0, 85.0, 40.0],
    ]
    .iter()
    .map(|p| {
        (0..order.faces.len())
            .find(|&i| b.face_distances(&order, i, &[*p]).unwrap()[0].is_some_and(|d| d < 1e-8))
            .unwrap()
    })
    .collect();
    solidcore_ops::offset::draft(
        &b,
        &order,
        &faces,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        4.0_f64.to_radians(),
    )
    .unwrap();
    let edge = notch_rim_edges(&b, &[[81.0, 100.0, 60.0]]);
    chamfer_sides_facing(
        &b,
        &edge,
        14.217,
        ChamferSecond::Angle(30.0_f64.to_radians()),
        [0.0, 0.0, 1.0],
    )
    .unwrap();
    b
}

/// Hand-derived enclosing solids for the ENTIRE pocketed, chamfered, rounded block.
/// Put `H=60`, `h=20`, `W=60`, `L=40`, `R=12.604`, `r=3.172`,
/// `s=sin(4deg)`, `c=cos(4deg)`, `t=s/c`, `q=tan(30deg)`, `d=14.217`.
/// At height z the four drafted wall planes enclose `(W+2*t*z)*(L+2*t*z)`.
/// Each cylindrical corner restores
/// `A=R²*(1-sqrt(1+2*t²)*acos(s²)/2)` (the horizontal ellipse sector between
/// two drafted walls, as in the notch derivation). Integrating from h to H gives
/// the pre-chamfer body
/// `B=160*100*H-(W*L-4*A)*(H-h)-t*(W+L)*(H²-h²)-4*t²*(H³-h³)/3`.
///
/// The full chamfer wedge is `C=160*d²*q/2`. It overlaps the pocket, so subtracting
/// C alone is NOT the pre-rim volume. At `w=H-z`, overlap depth along y is
/// `e-a*w`, where `e=d-(100-85-H*t)>0`, `a=t+1/q`, `0<=w<=u=e/a`.
/// Each corner's tangent seam is R*c from the sharp corner, so the rectangle
/// between x margins R/c is inside the rounded pocket's far strip. Its width
/// is at least `W+2*t*(H-u)-2*R/c`; the containing sharp rectangle has width
/// at most `W+2*t*H`. The overlap is therefore bounded by those two widths
/// times `e²/(2*a)`. Here `e<R*c`, so this strip never reaches the near corners.
/// These give lower and upper pre-rim solids `B-C+Ilo` and `B-C+Ihi`.
///
/// For the rim, every removed point is in the top r slab within horizontal
/// distance r/c of the convex pocket section. Steiner's parallel-area formula
/// bounds that ring by `P*r/c+pi*(r/c)²`, with `P<=2*(W+L+4*t*H)`.
/// Thus `M=r*(2*(W+L+4*t*H)*r/c+pi*(r/c)²)` encloses all removed material,
/// including the part the chamfer already removed. This gives the lower solid.
/// For an upper solid, the near straight wall, away from both corners by R/c+r,
/// certainly loses a prism of length `ell=W-2*R/c-2*r`, width r/4, height r/8.
/// The rolling-ball section has removed width at least
/// `r*((1-s)/c-sqrt(15)/8)>r/4` throughout `0<=w<=r/8` (the wall's t*w
/// term only increases it). The prism misses the chamfer and both corners.
/// Hence the full final solid lies between `B-C+Ilo-M` and
/// `B-C+Ihi-ell*r²/32`. These bounds are chosen before any kernel run.
/// Reflection preserves the enclosing solids; reversing picks swaps solver order.
/// Without the repair both variants fail the mandatory-pair assertion: tangent
/// joins are incorrectly required on the first try.
#[allow(clippy::disallowed_methods)] // independent analytic enclosure in a test
fn check_pocket_rim_keeps_the_first_split(mirrored: bool) {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_geom::p1::FilletErrorType;
    use std::f64::consts::PI;

    let b = pocket_at_wide_chamfer();
    let (s, c) = 4.0_f64.to_radians().sin_cos();
    let t = s / c;
    let (h, floor, w, l, corner, r, d) = (60.0_f64, 20.0_f64, 60.0, 40.0, 12.604, 3.172, 14.217);
    let q = 30.0_f64.to_radians().tan();
    let area = corner * corner * (1.0 - (1.0 + 2.0 * t * t).sqrt() * (s * s).acos() / 2.0);
    let base = 160.0 * 100.0 * h
        - (w * l - 4.0 * area) * (h - floor)
        - t * (w + l) * (h * h - floor * floor)
        - 4.0 * t * t * (h.powi(3) - floor.powi(3)) / 3.0;
    let wedge = 160.0 * d * d * q / 2.0;
    let e = d - (100.0 - 85.0 - h * t);
    let a = t + 1.0 / q;
    let u = e / a;
    assert!(e > r && e < corner * c && h - u > floor);
    let overlap_lo = (w + 2.0 * t * (h - u) - 2.0 * corner / c) * e * e / (2.0 * a);
    let overlap_hi = (w + 2.0 * t * h) * e * e / (2.0 * a);
    let pre_lo = base - wedge + overlap_lo;
    let pre_hi = base - wedge + overlap_hi;
    let before = b.volume(1e-8).unwrap();
    assert!(
        (pre_lo - 1e-3..=pre_hi + 1e-3).contains(&before),
        "pre-rim {before}"
    );
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let shift = h * t;
    let mut points = [
        [80.0, 45.0 - shift, h],
        [50.0 - shift + 3.35, 45.0 - shift + 3.35, h],
        [110.0 + shift - 3.35, 45.0 - shift + 3.35, h],
        [50.0 - shift, 65.0, h],
        [110.0 + shift, 65.0, h],
        [50.0 - shift + 2.2, 85.0 + shift - 6.7, h],
        [110.0 + shift - 2.2, 85.0 + shift - 6.7, h],
    ];
    if mirrored {
        b.transform(&[
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [160.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        assert!((b.volume(1e-8).unwrap() - before).abs() < 1e-3);
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        for point in &mut points {
            point[0] = 160.0 - point[0];
        }
        points.reverse();
    }
    let edges = notch_rim_edges(&b, &points);
    assert_eq!(
        edges
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        7
    );
    let (copy, order) = b.copy_with_order(&b.own_order()).unwrap();
    {
        let mut k = Kernel {
            fixes: solidcraft_fixes::solidcraft_fixes(),
            ..Kernel::default()
        };
        let mut held = copy.lock();
        let picked: Vec<_> = edges.iter().map(|&i| order.edges[i]).collect();
        let mut session = FilletSession::new(&mut k, &mut held).unwrap();
        session.set_overflow_first(true);
        session
            .prepare_constant_radius_edges(&mut k, &picked, r, 1, 1, 1.0)
            .unwrap();
        assert!(session.do_fillet(&mut k).is_err());
        assert_eq!(
            session.error_info().code,
            FilletErrorType::OverflowFirst as i32
        );
        assert!(!session.overflow_edges().is_empty());
        assert!(session.mitred_edges().is_empty());
        assert!(!session.tangent_join_edges().is_empty());
    }
    let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; 7]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let reach = r / c;
    let max_loss = r * (2.0 * (w + l + 4.0 * t * h) * reach + PI * reach * reach);
    let ell = w - 2.0 * corner / c - 2.0 * r;
    assert!(ell > 0.0 && (1.0 - s) / c - 15.0_f64.sqrt() / 8.0 > 0.25);
    let lower = pre_lo - max_loss;
    let upper = pre_hi - ell * r * r / 32.0;
    let volume = b.volume(1e-8).unwrap();
    assert!(
        (lower - 1e-3..=upper + 1e-3).contains(&volume),
        "{volume}: [{lower}, {upper}]"
    );
    // The inner upper enclosure alone can overlap the pre-rim interval; check
    // the actual removed bite as well, without taking it as an expected volume.
    assert!(volume < before - ell * r * r / 32.0 + 1e-3);
}

/// Main's successful split remains the first attempt even though the drafted
/// seams also supply optional tangent pairs. Full-solid bounds are derived above.
#[test]
fn a_drafted_pocket_rim_at_a_wide_chamfer_keeps_the_first_split() {
    check_pocket_rim_keeps_the_first_split(false);
}

/// Reflection and reversed picks preserve the same enclosing solids and first try.
#[test]
fn a_reflected_pocket_rim_at_a_wide_chamfer_keeps_the_first_split() {
    check_pocket_rim_keeps_the_first_split(true);
}

type BlindHole = ([f64; 3], f64, f64);

/// The five-sided extruded prism of tangency-labs/solidcraft#43975 (height 17.691, acute 48.74°
/// corner at `(17.957509, 0)`) and the two blind holes straddling the two top corner edges' bands.
fn corner_prism_43975() -> (Body, [[f64; 3]; 3], [BlindHole; 2]) {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let pts = [
        [0.0, 0.0],
        [17.957_509, 0.0],
        [11.255_094, 7.640_501],
        [-8.208_859, 26.320_537],
        [-18.535_489, 35.685_697],
        [0.0, 0.0],
    ];
    let profile: Vec<Curve> = pts
        .windows(2)
        .map(|w| Curve::Line {
            start: [w[0][0], w[0][1], 0.0],
            end: [w[1][0], w[1][1], 0.0],
        })
        .collect();
    let prism = extrude(
        &profile,
        [0.0, 0.0, 1.0],
        17.691,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap();
    let edges = [
        [14.606_301_5, 3.820_250_5, 17.691],
        [8.978_754_5, 0.0, 17.691],
        [17.957_509, 0.0, 7.076_4],
    ];
    let holes = [
        (
            [11.013_096_858_764_156, 4.427_416_717_481_606, 13.768],
            0.7656,
            30.0,
        ),
        (
            [9.853_539_438_686_854, 1.948_654_942_942_867_5, 15.672],
            1.1511,
            30.0,
        ),
    ];
    (prism, edges, holes)
}

fn cut_blind_holes(mut body: Body, holes: &[([f64; 3], f64, f64)]) -> Body {
    for &(base, radius, height) in holes {
        let cyl = solidcore_ops::make_cylinder(base, radius, height).unwrap();
        body = solidcore_ops::boolean::boolean(body, cyl, solidcore_ops::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    body
}

/// tangency-labs/solidcraft#43975: rounding the three edges meeting at the acute corner across
/// two blind holes in the top rails' bands must match fillet-first-then-holes (same volume,
/// same 16 faces including the corner Ball sphere, and `CheckLevel::All` valid) across radii
/// where one top rail crosses a hole (`R = 1.0, 1.2, 1.4`) and where both top rails cross holes
/// (`R = 1.6, 1.7359, 2.3`). Previously `overflow_first` did not couple the three edges of a
/// `Ball` corner, splitting two overflowing top edges (mitred) from the upright edge (dropping
/// the sphere patch and leaving `+0.1506 * R^3` extra material) or refusing single-overflow radii.
#[test]
fn a_three_edge_corner_fillet_crossing_blind_holes_matches_fillet_first() {
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_geom::p1::FilletErrorType;

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    // Verify the session itself couples all three edges of the Ball corner at OverflowFirst.
    {
        let (prism, pick_pts, holes) = corner_prism_43975();
        let holed = cut_blind_holes(prism, &holes);
        let picked_idx = notch_rim_edges(&holed, &pick_pts);
        let mut k = Kernel {
            fixes: solidcraft_fixes::solidcraft_fixes(),
            ..Kernel::default()
        };
        let mut held = holed.lock();
        let picked: Vec<_> = picked_idx.iter().map(|&i| held.edge_list()[i]).collect();
        let mut s = FilletSession::new(&mut k, &mut held).unwrap();
        s.set_overflow_first(true);
        s.prepare_constant_radius_edges(&mut k, &picked, 1.7359, 1, 1, 1.0)
            .unwrap();
        assert!(s.do_fillet(&mut k).is_err());
        assert_eq!(s.error_info().code, FilletErrorType::OverflowFirst as i32);
        let coupled = s.mitred_edges();
        assert_eq!(
            coupled.len(),
            4,
            "Ball corner couples all 3 edges in 2 pairs"
        );
        for &e in &picked {
            assert!(
                coupled.contains(&e),
                "edge {e:?} missing from coupled {coupled:?}"
            );
        }
    }
    for radius in [1.0, 1.2, 1.4, 1.6, 1.7359, 2.3] {
        let (prism_hf, pick_pts, holes) = corner_prism_43975();
        let hf = cut_blind_holes(prism_hf, &holes);
        let hf_edges = notch_rim_edges(&hf, &pick_pts);
        let made = blend(
            &hf,
            Blend::Round,
            &hf_edges,
            &[radius],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("holes-first r={radius}: {e}"));
        assert_eq!(made.dropped, vec![false; 3], "r={radius}");
        assert!(hf.check(CheckLevel::All).unwrap().is_valid(), "r={radius}");

        let (prism_ff, _, _) = corner_prism_43975();
        let ff_edges = notch_rim_edges(&prism_ff, &pick_pts);
        blend(
            &prism_ff,
            Blend::Round,
            &ff_edges,
            &[radius],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let ff = cut_blind_holes(prism_ff, &holes);
        assert!(ff.check(CheckLevel::All).unwrap().is_valid(), "r={radius}");

        let (vf, vr) = (hf.volume(1e-8).unwrap(), ff.volume(1e-8).unwrap());
        assert_eq!(
            hf.counts().unwrap()[0],
            ff.counts().unwrap()[0],
            "r={radius}"
        );
        // 7 prism + 3 fillet rounds + 1 spherical corner patch + 4 hole faces (2 blind holes) +
        // the cap where the E1 round ends square on the 4.92° neighbouring wall.
        assert_eq!(hf.counts().unwrap()[0], 16, "r={radius}");
        assert!(
            (vf - vr).abs() <= 1e-8 * vr,
            "r={radius}: holes-first {vf} vs fillet-first {vr}"
        );
    }
}

/// tangency-labs/solidcraft#43975: single-hole controls, no-hole control, edge subsets, and
/// chord-length rounds (whose acute-corner corner event is a `Setback` rather than a `Ball`)
/// all match fillet-first-then-holes with the same face count and volume.
#[test]
fn a_three_edge_corner_with_single_hole_subsets_and_chord_matches_fillet_first() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (_, pick_pts, holes) = corner_prism_43975();
    // Single-hole and no-hole controls at R = 1.7359
    // (7 prism + 3 rounds + 1 corner patch + 1 cap + 2 faces per blind hole).
    for (label, subset, want_faces) in [
        ("H1 only", &holes[..1], 14usize),
        ("H2 only", &holes[1..], 14usize),
        ("no holes", &holes[..0], 12usize),
    ] {
        let (prism_hf, _, _) = corner_prism_43975();
        let hf = cut_blind_holes(prism_hf, subset);
        let hf_edges = notch_rim_edges(&hf, &pick_pts);
        let made = blend(
            &hf,
            Blend::Round,
            &hf_edges,
            &[1.7359],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(made.dropped, vec![false; 3], "{label}");
        assert!(hf.check(CheckLevel::All).unwrap().is_valid(), "{label}");

        let (prism_ff, _, _) = corner_prism_43975();
        let ff_edges = notch_rim_edges(&prism_ff, &pick_pts);
        blend(
            &prism_ff,
            Blend::Round,
            &ff_edges,
            &[1.7359],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let ff = cut_blind_holes(prism_ff, subset);

        let (vf, vr) = (hf.volume(1e-8).unwrap(), ff.volume(1e-8).unwrap());
        assert_eq!(hf.counts().unwrap()[0], want_faces, "{label}");
        assert_eq!(hf.counts().unwrap()[0], ff.counts().unwrap()[0], "{label}");
        assert!((vf - vr).abs() <= 1e-8 * vr, "{label}: {vf} vs {vr}");
    }
    // Single-edge and two-edge subsets with both holes at R = 1.7359.
    let [e1, e2, e3] = pick_pts;
    for (label, pts) in [
        ("E1", &[e1][..]),
        ("E2", &[e2][..]),
        ("E3", &[e3][..]),
        ("E1+E2", &[e1, e2][..]),
        ("E1+E3", &[e1, e3][..]),
        ("E2+E3", &[e2, e3][..]),
    ] {
        let (prism_hf, _, _) = corner_prism_43975();
        let hf = cut_blind_holes(prism_hf, &holes);
        let hf_edges = notch_rim_edges(&hf, pts);
        blend(
            &hf,
            Blend::Round,
            &hf_edges,
            &[1.7359],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(hf.check(CheckLevel::All).unwrap().is_valid(), "{label}");

        let (prism_ff, _, _) = corner_prism_43975();
        let ff_edges = notch_rim_edges(&prism_ff, pts);
        blend(
            &prism_ff,
            Blend::Round,
            &ff_edges,
            &[1.7359],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let ff = cut_blind_holes(prism_ff, &holes);

        let (vf, vr) = (hf.volume(1e-8).unwrap(), ff.volume(1e-8).unwrap());
        assert_eq!(hf.counts().unwrap()[0], ff.counts().unwrap()[0], "{label}");
        assert!((vf - vr).abs() <= 1e-8 * vr, "{label}: {vf} vs {vr}");
    }
    // Chord round W = 2.4 (Setback corner due to 48.74° vs 90° wedges) with both holes and H1 only.
    for (label, subset, want_faces) in [
        ("chord 2 holes", &holes[..], 16usize),
        ("chord H1 only", &holes[..1], 14usize),
    ] {
        let (prism_hf, _, _) = corner_prism_43975();
        let hf = cut_blind_holes(prism_hf, subset);
        let hf_edges = notch_rim_edges(&hf, &pick_pts);
        let made = blend(&hf, Blend::Chord, &hf_edges, &[2.4], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!(made.dropped, vec![false; 3], "{label}");
        assert!(hf.check(CheckLevel::All).unwrap().is_valid(), "{label}");

        let (prism_ff, _, _) = corner_prism_43975();
        let ff_edges = notch_rim_edges(&prism_ff, &pick_pts);
        blend(
            &prism_ff,
            Blend::Chord,
            &ff_edges,
            &[2.4],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let ff = cut_blind_holes(prism_ff, subset);

        let (vf, vr) = (hf.volume(1e-8).unwrap(), ff.volume(1e-8).unwrap());
        assert_eq!(hf.counts().unwrap()[0], want_faces, "{label}");
        assert_eq!(hf.counts().unwrap()[0], ff.counts().unwrap()[0], "{label}");
        assert!((vf - vr).abs() <= 1e-8 * vr, "{label}: {vf} vs {vr}");
    }
}

/// On a 15 x 15 x 10 box with two blind holes straddling the top rails at `R = 2.0`:
/// - a third blind hole on the bisector at `(3, 3)` of radius `0.5` sits at bisector radius
///   `3 - 0.5 / sqrt(2) = 2.6464 > R = 2.0` (clear of the corner ball at `(2, 2)` yet within
///   `2 R = 4.0`), so `overflows_meet_at_a_corner` must NOT refuse it, and holes-first matches
///   fillet-first (`16` faces, `CheckLevel::All` valid);
/// - a blind hole centred on the ball contact `(2, 2)` of radius `0.8` puts the ball contact
///   past the hole's rim from `r* = 2 - 0.8 / sqrt(2) = 1.434315` up, so `R = 2.0` is refused
///   naming `r*` less the open fit margin.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form limit in test
fn a_three_edge_corner_with_distant_bisector_hole_builds_and_contact_hole_refuses() {
    use solidcore_ops::{Error, FitKind};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let corner_pts = [[7.5, 0.0, 10.0], [0.0, 7.5, 10.0], [0.0, 0.0, 5.0]];
    let far_holes = [
        ([8.0, 2.0, 6.0], 0.8, 10.0),
        ([2.0, 8.0, 6.0], 0.8, 10.0),
        ([3.0, 3.0, 6.0], 0.5, 10.0),
    ];
    let hf = cut_blind_holes(
        solidcore_ops::make_box([0.0; 3], [15.0, 15.0, 10.0]).unwrap(),
        &far_holes,
    );
    let hf_edges = notch_rim_edges(&hf, &corner_pts);
    let made = blend(&hf, Blend::Round, &hf_edges, &[2.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.dropped, vec![false; 3]);
    assert!(hf.check(CheckLevel::All).unwrap().is_valid());

    let ff_base = solidcore_ops::make_box([0.0; 3], [15.0, 15.0, 10.0]).unwrap();
    let ff_edges = notch_rim_edges(&ff_base, &corner_pts);
    blend(
        &ff_base,
        Blend::Round,
        &ff_edges,
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let ff = cut_blind_holes(ff_base, &far_holes);
    assert_eq!(hf.counts().unwrap()[0], ff.counts().unwrap()[0]);
    assert_eq!(hf.counts().unwrap()[0], 16);
    let (vf, vr) = (hf.volume(1e-8).unwrap(), ff.volume(1e-8).unwrap());
    assert!((vf - vr).abs() <= 1e-8 * vr, "{vf} vs {vr}");
    // By hand: the box less the rounds' sections `(1 - pi/4) R^2` over the 13 + 13 + 8 of the
    // edges past the ball, the corner `(1 - pi/6) R^3` at the ball, and the holes, 4 deep from the
    // top. The two of radius `a = 0.8` lie centred on a round's contact line: over half of each the
    // top is `R - sqrt(R^2 - u^2)` lower at `u = a sin t` from that line, over the hole's width
    // `2 a cos t` there. Under the third the top is flat.
    let (r, a) = (2.0_f64, 0.8_f64);
    let n = 1_000_u32;
    let half_turn = std::f64::consts::FRAC_PI_2;
    let missing: f64 = (0..n)
        .map(|i| {
            let (sin, cos) = ((f64::from(i) + 0.5) / f64::from(n) * half_turn).sin_cos();
            (r - (r * r - (a * sin).powi(2)).sqrt()) * 2.0 * (a * cos).powi(2) * half_turn
                / f64::from(n)
        })
        .sum();
    let pi = std::f64::consts::PI;
    let rounded = 2250.0 - (1.0 - pi / 4.0) * r * r * 34.0 - (1.0 - pi / 6.0) * r.powi(3);
    let want = rounded - 2.0 * (pi * a * a * 4.0 - missing) - pi * 0.25 * 4.0;
    assert!((vf - want).abs() <= 1e-7 * want, "{vf}, by hand {want}");

    let on_contact = [([2.0, 2.0, 6.0], 0.8, 10.0)];
    let blocked = cut_blind_holes(
        solidcore_ops::make_box([0.0; 3], [15.0, 15.0, 10.0]).unwrap(),
        &on_contact,
    );
    let edges = notch_rim_edges(&blocked, &corner_pts);
    let r_star = 2.0 - 0.8 / 2.0_f64.sqrt();
    match blend(&blocked, Blend::Round, &edges, &[2.0], &[], Corners::Filled) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            ..
        }) => {
            assert!(
                size < r_star && (r_star - size) <= 0.02,
                "size {size} against r* {r_star}"
            );
        }
        other => panic!("expected TooLarge naming <= r*={r_star}, got {other:?}"),
    }
}

/// Unequal radii (`1.0` and `2.0`) on the two overflowing top edges of a 3-edge corner meeting
/// a corner hole whose common-ball limit lies between them (`r* = 2 - 0.8 / sqrt(2) = 1.4343`)
/// must refuse identically regardless of which top edge receives the smaller vs. larger radius
/// (or the order in which the edges are picked).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form limit in test
fn an_unequal_radius_three_edge_corner_meeting_a_corner_hole_refuses_in_either_edge_order() {
    use solidcore_ops::{Error, FitKind};

    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let e_x = [10.0, 0.0, 12.0];
    let e_y = [0.0, 10.0, 12.0];
    let e_z = [0.0, 0.0, 6.0];
    // Two band holes straddling both R = 1.0 and R = 2.0 (distance [0.7, 2.3] from each edge)
    // plus a corner hole on the bisector at (2, 2), r = 0.8 (common-ball r* = 1.434315).
    let holes = [
        ([10.0, 1.5, 8.0], 0.8, 10.0),
        ([1.5, 10.0, 8.0], 0.8, 10.0),
        ([2.0, 2.0, 8.0], 0.8, 10.0),
    ];
    let r_star = 2.0 - 0.8 / 2.0_f64.sqrt();

    let mut reported_sizes = Vec::new();
    for (label, pick_pts, radii) in [
        ("ex=1.0, ey=2.0", [e_x, e_y, e_z], [1.0, 2.0, 1.5]),
        ("ex=2.0, ey=1.0", [e_x, e_y, e_z], [2.0, 1.0, 1.5]),
        ("ey=1.0, ex=2.0", [e_y, e_x, e_z], [1.0, 2.0, 1.5]),
        ("ey=2.0, ex=1.0", [e_y, e_x, e_z], [2.0, 1.0, 1.5]),
    ] {
        let body = cut_blind_holes(
            solidcore_ops::make_box([0.0; 3], [20.0, 20.0, 12.0]).unwrap(),
            &holes,
        );
        let edges = notch_rim_edges(&body, &pick_pts);
        match blend(&body, Blend::Round, &edges, &radii, &[], Corners::Filled) {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                ..
            }) => {
                assert!(
                    size < r_star && (r_star - size) <= 0.02,
                    "{label}: size {size} against r* {r_star}"
                );
                reported_sizes.push(size);
            }
            other => panic!("{label}: expected TooLarge naming <= r*={r_star}, got {other:?}"),
        }
    }
    for &s in &reported_sizes[1..] {
        assert!(
            (s - reported_sizes[0]).abs() <= 1e-6,
            "order-dependent refusal sizes: {reported_sizes:?}"
        );
    }
}

/// PR #44564 geometry review: a 3-edge corner where two small top rounds (`1.038 mm`) meet a
/// single wide upright round (`20.9568 mm`, wider than the `17.7569 mm` face beside it) must
/// fall back to the two-pass cliff-overflow build when the single pass over all three edges is
/// refused, matching the two-pass rolling-ball-on-cylinder solid (`~8080.14 mm³`, 8 faces).
#[test]
fn a_wide_upright_round_beside_two_small_top_rounds_falls_back_to_two_passes() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (bx, by, bz) = (24.9647, 17.7569, 23.1367);
    let corner_pts = [
        [bx * 0.5, 0.0, bz],
        [0.0, by * 0.5, bz],
        [0.0, 0.0, bz * 0.5],
    ];
    let body = solidcore_ops::make_box([0.0; 3], [bx, by, bz]).unwrap();
    let edges = notch_rim_edges(&body, &corner_pts);
    let made = blend(
        &body,
        Blend::Round,
        &edges,
        &[1.038, 1.038, 20.9568],
        &[],
        Corners::Filled,
    )
    .expect("wide upright + two small top rounds must build via two-pass fallback");
    assert_eq!(made.dropped, vec![false; 3]);
    assert!(body.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(body.counts().unwrap()[0], 8);

    let v = body.volume(1e-8).unwrap();
    // Rolling-ball upright cylinder R=20.9568 trimmed at y=17.7569 leaves 8081.8052 mm³; the two
    // 1.038 mm top rounds trim another ~1.6628 mm³ off the surviving y=0 edge and upright transition.
    assert!(
        (v - 8_080.142_445).abs() <= 1e-3,
        "expected ~8080.1424 mm³, got {v}"
    );
}

/// PR #44564 geometry review: a box (`16.8315 x 24.8690 x 25.8412`) with two top blind holes
/// where Hole 1 (`r = 2.5329` at `(2.2930, 3.0687)`) breaks through the `x = 0` side wall and
/// splits the `x = 0` top edge into `[0, 1.9927]` and `[4.1447, 24.8690]`:
/// - when all 9 edge pieces (4 top + 4 upright, including the short `[0, 1.9927]` segment) are
///   picked at `R = 2.7393`, holes-first matches fillet-first exactly (`10204.457720 mm³`,
///   23 faces, sound);
/// - when only 8 edges are picked (omitting the short `[0, 1.9927]` segment at `(0, 0, bz)`),
///   corner `(0, 0, bz)` has only two picked edges and builds the exact 2-edge-mitre solid
///   (`22` faces, sound, exceeding fillet-first by the exact analytical integral
///   `0.444533264 mm³` between the 2-edge mitre and 3-edge ball outside Hole 1).
#[test]
fn a_box_with_a_side_breaking_hole_matches_fillet_first_when_all_split_edge_pieces_are_picked() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (bx, by, bz) = (16.8315, 24.8690, 25.8412);
    let holes = [
        ([2.2930, 3.0687, 11.9366], 2.5329, 30.0),
        ([1.9875, 7.1071, 16.2589], 1.4087, 30.0),
    ];
    let r = 2.7393;
    let eight_pts = [
        [bx * 0.5, 0.0, bz],
        [bx, by * 0.5, bz],
        [bx * 0.5, by, bz],
        [0.0, by * 0.75, bz],
        [0.0, 0.0, bz * 0.25],
        [bx, 0.0, bz * 0.5],
        [bx, by, bz * 0.5],
        [0.0, by, bz * 0.5],
    ];
    let mut nine_pts = eight_pts.to_vec();
    nine_pts.push([0.0, 1.0, bz]); // short x = 0 top segment [0, 1.9927] split off by Hole 1

    // Fillet-first reference (rounds the entire x = 0 top edge before Hole 1 splits it).
    let ff_box = solidcore_ops::make_box([0.0; 3], [bx, by, bz]).unwrap();
    let ff_edges = notch_rim_edges(&ff_box, &eight_pts);
    blend(&ff_box, Blend::Round, &ff_edges, &[r], &[], Corners::Filled).unwrap();
    let ff = cut_blind_holes(ff_box, &holes);
    assert!(ff.check(CheckLevel::All).unwrap().is_valid());
    let vr = ff.volume(1e-8).unwrap();
    let fr = ff.counts().unwrap()[0];

    // All 9 pieces picked (including the short x = 0 top segment): exact match to fillet-first.
    let hf9 = cut_blind_holes(
        solidcore_ops::make_box([0.0; 3], [bx, by, bz]).unwrap(),
        &holes,
    );
    let e9 = notch_rim_edges(&hf9, &nine_pts);
    let made9 = blend(&hf9, Blend::Round, &e9, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made9.dropped, vec![false; 9]);
    assert!(hf9.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(hf9.counts().unwrap()[0], fr);
    let v9 = hf9.volume(1e-8).unwrap();
    assert!((v9 - vr).abs() <= 1e-8 * vr, "9-edge {v9} vs FF {vr}");

    // Only 8 pieces picked (short x = 0 segment omitted): exact 2-edge mitre at (0, 0, bz).
    let hf8 = cut_blind_holes(
        solidcore_ops::make_box([0.0; 3], [bx, by, bz]).unwrap(),
        &holes,
    );
    let e8 = notch_rim_edges(&hf8, &eight_pts);
    let made8 = blend(&hf8, Blend::Round, &e8, &[r], &[], Corners::Filled).unwrap();
    assert_eq!(made8.dropped, vec![false; 8]);
    assert!(hf8.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(hf8.counts().unwrap()[0], fr - 1);
    let v8 = hf8.volume(1e-8).unwrap();
    let exact_mitre_minus_ball_outside_hole1 = 0.444_533_264_349;
    assert!(
        ((v8 - vr) - exact_mitre_minus_ball_outside_hole1).abs() <= 1e-5,
        "8-edge delta {} vs exact analytical {}",
        v8 - vr,
        exact_mitre_minus_ball_outside_hole1
    );
}

/// A loft through three closed chains of 36 arcs (#18859), the drawn points at `digits` decimals.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn fluted_loft(digits: i32) -> Body {
    use solidcore_ops::sweep::{loft, Curve};
    let q = 10f64.powi(digits);
    let at = |r: f64, d: f64, z: f64| {
        let (s, c) = d.to_radians().sin_cos();
        [(r * c * q).round() / q, (r * s * q).round() / q, z]
    };
    let section = |z: f64, r: f64| -> Vec<Curve> {
        (0..36)
            .map(|i| {
                let d = 10.0 * f64::from(i);
                let (a, m, b) = (
                    at(r * 0.963, d - 5.0, z),
                    at(r, d, z),
                    at(r * 0.963, 10.0 * f64::from((i + 1) % 36) - 5.0, z),
                );
                // the circle through the three points
                let (ux, uy, vx, vy) = (m[0] - a[0], m[1] - a[1], b[0] - a[0], b[1] - a[1]);
                let (u2, v2, cross) = (
                    ux * ux + uy * uy,
                    vx * vx + vy * vy,
                    2.0 * (ux * vy - uy * vx),
                );
                let (cx, cy) = ((vy * u2 - uy * v2) / cross, (ux * v2 - vx * u2) / cross);
                let radius = cx.hypot(cy);
                let turn = (-cy).atan2(-cx);
                let end = (vy - cy).atan2(vx - cx) - turn;
                Curve::Arc {
                    center: [a[0] + cx, a[1] + cy, z],
                    axis: [0.0, 0.0, 1.0],
                    reference: [-cx / radius, -cy / radius, 0.0],
                    radius,
                    start: 0.0,
                    end: end.rem_euclid(std::f64::consts::TAU),
                }
            })
            .collect()
    };
    loft(
        &[section(0.0, 20.0), section(10.0, 15.0), section(20.0, 8.0)],
        2,
        true,
    )
    .unwrap()
}

/// The volume a round of radius `r` takes off the top rim's flutes `picked`, checked in full.
#[allow(clippy::disallowed_methods)] // the test's own set-up, not ops computing geometry
fn fluted_rim_round(digits: i32, picked: &[u32], r: f64) -> f64 {
    let plate = fluted_loft(digits);
    let tops: Vec<[f64; 3]> = picked
        .iter()
        .map(|&i| {
            let (s, c) = (10.0 * f64::from(i)).to_radians().sin_cos();
            [8.0 * c, 8.0 * s, 20.0]
        })
        .collect();
    let edges = edges_at(&plate.to_smb(false).unwrap(), &tops);
    let before = plate.volume(1e-6).unwrap();
    let made = blend(&plate, Blend::Round, &edges, &[r], &[], Corners::Filled);
    let found = session::take_check_findings();
    assert!(
        made.is_ok(),
        "{picked:?} at {r}: {:?} {found:?}",
        made.err()
    );
    let made = made.unwrap();
    assert!(
        !made.dropped.contains(&true),
        "{picked:?} at {r}: {:?}",
        made.dropped
    );
    assert!(
        plate.check(CheckLevel::All).unwrap().is_valid(),
        "{picked:?} at {r}"
    );
    before - plate.volume(1e-6).unwrap()
}

/// A round on the end rim of a loft with 36 flutes, whose points are given to four decimals
/// (#18859). In some valleys the two rounds then meet the wall's edge 1.3e-5 mm apart, and the
/// piece left between them kinked the rim. The same loft with its points to nine decimals has
/// no such gap and always built: the round takes as much there.
#[test]
fn rounds_that_meet_a_hair_apart_in_a_lofts_valley_leave_no_kink() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    session::set_thread_certify(false);
    for (from, r) in [(7, 0.3), (7, 0.35), (16, 0.3), (25, 0.3), (34, 0.3)] {
        let picked = [from, from + 1];
        let (near, exact) = (
            fluted_rim_round(4, &picked, r),
            fluted_rim_round(9, &picked, r),
        );
        assert!(
            exact > 0.0 && (near - exact).abs() < 1e-3 * exact,
            "{picked:?} at {r}: {near} for {exact}"
        );
    }
}

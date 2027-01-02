//! A flat face moved beside a round (a part of a cylinder or cone): the round is made longer or
//! shorter and stays the cylinder or cone it was. Moved outward, it came out as a spline
//! surface. Every volume is by hand, or that of the same part built at its new size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::f64::consts::PI;

use solidcore::curve::curve::Curve;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;
use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, make_box, make_cone, make_cylinder, offset_faces, Blend, Body, BooleanOp, CheckLevel,
    Corners,
};
use solidcore_record::brep::Surface;

/// `body` with its flat face at `at` moved `d` along its normal, checked.
fn moved(body: &Body, at: [f64; 3], d: f64) -> Body {
    let b = body.copy().unwrap();
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face there");
    offset_faces(&b, &order, &[f], d).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    b
}

/// The radii of the cylinders and the number of cones among `b`'s faces, and how many faces it
/// has.
fn rounds(b: &Body) -> (Vec<f64>, usize, usize) {
    let faces = b.to_record().unwrap().0.faces;
    let radii = faces.iter().filter_map(|f| match f.surface {
        Surface::Cylinder { radius, .. } => Some(radius),
        _ => None,
    });
    let cones = faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Cone { .. }))
        .count();
    (radii.collect(), cones, faces.len())
}

/// A 30 high block whose upright edge is a quarter of a cylinder of radius 5: the section is
/// 40 x 20 less the corner's `25 (1 - PI / 4)`. Its top and its far side are moved both ways.
#[test]
fn a_quarter_round_stays_a_cylinder_when_the_face_at_its_end_moves() {
    let corner = make_box([0.0; 3], [5.0, 5.0, 30.0]).unwrap();
    let round = make_cylinder([5.0, 5.0, 0.0], 5.0, 30.0).unwrap();
    let gone = boolean(corner, round, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let block = make_box([0.0; 3], [40.0, 20.0, 30.0]).unwrap();
    let b = boolean(block, gone, BooleanOp::Subtract).unwrap().unwrap();
    let cut = 25.0 * (1.0 - PI / 4.0);
    assert_eq!(rounds(&b), (vec![5.0], 0, 7));
    for d in [-5.0, -1.0, -0.1, 0.1, 1.0, 5.0, 40.0] {
        let up = moved(&b, [20.0, 10.0, 30.0], d);
        let want = (800.0 - cut) * (30.0 + d);
        let got = up.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-8 * want, "{d}: {got}, not {want}");
        assert_eq!(rounds(&up), (vec![5.0], 0, 7), "{d}");
        // and moved back again, from the body the move made
        let back = moved(&up, [20.0, 10.0, 30.0 + d], -d);
        assert_eq!(rounds(&back), (vec![5.0], 0, 7), "{d} and back");
    }
}

/// solidcraft#40020: a cone, radius 5 to 2.5 over a height of 120, cut by the plane x = 1.5, its
/// curved top edge rounded at 0.25, and its wall moved 0.1 out. The round follows: the part is the
/// one built from the cone whose radii are larger by `0.1 sqrt(1 + (2.5 / 120)^2)`, what 0.1 along
/// the wall's normal is square to the axis, cut and rounded the same way. The cone's seam is
/// turned round the axis, on the wall and off it.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn the_wall_of_a_cut_cone_moves_out_with_the_round_on_its_top_edge() {
    let grown = 0.1 * (1.0_f64 + (2.5_f64 / 120.0).powi(2)).sqrt();
    let part = |more: f64, turn: f64| {
        let cone = make_cone([0.0; 3], 5.0 + more, 2.5 + more, 120.0).unwrap();
        cone.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
            .unwrap();
        let side = make_box([1.5, -50.0, -5.0], [50.0, 100.0, 130.0]).unwrap();
        let cut = boolean(cone, side, BooleanOp::Subtract).unwrap().unwrap();
        let top = common::edge_at(&cut, [0.0, -2.5 - more, 120.0]);
        blend(&cut, Blend::Round, &[top], &[0.25], &[], Corners::Filled).unwrap();
        cut
    };
    let want = part(grown, 0.0).volume(1e-10).unwrap();
    for turn in [0.0, PI / 4.0, PI / 2.0, PI] {
        let out = moved(&part(0.0, turn), [0.0, -3.75, 60.0], 0.1);
        let got = out.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{turn}: {got}, not {want}"
        );
    }
}

/// Half a cone, radius 10 at z = 0 to 6 at z = 20, and its flat ends moved: the cone runs on at
/// its own slope of 1 in 5, `PI h / 6 (r0^2 + r0 r1 + r1^2)`.
#[test]
fn half_a_cone_stays_a_cone_when_an_end_moves() {
    let whole = make_cone([0.0; 3], 10.0, 6.0, 20.0).unwrap();
    let half = make_box([0.0, -20.0, -1.0], [20.0, 40.0, 30.0]).unwrap();
    let b = boolean(whole, half, BooleanOp::Subtract).unwrap().unwrap();
    let volume = |h: f64, r0: f64, r1: f64| PI * h / 6.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    for d in [-2.0, 1.0, 5.0] {
        for (at, want) in [
            ([-3.0, 0.0, 20.0], volume(20.0 + d, 10.0, 6.0 - 0.2 * d)),
            ([-3.0, 0.0, 0.0], volume(20.0 + d, 10.0 + 0.2 * d, 6.0)),
        ] {
            let m = moved(&b, at, d);
            let got = m.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-8 * want,
                "{d} at {at:?}: {got}, not {want}"
            );
            assert_eq!(rounds(&m).1, 1, "{d} at {at:?}");
        }
    }
}

/// A step's section: how long it is, where its wall stands and how high its top lies, with the
/// radii of the round on its outer edge and of the one on its inner edge, which rolls onto the
/// first, no flat left between.
#[derive(Clone, Copy)]
struct RolledStep {
    long: f64,
    wall: f64,
    top: f64,
    outer: f64,
    inner: f64,
}

/// A step 40 long, its upper part 20 high.
const STEP: RolledStep = RolledStep {
    long: 40.0,
    wall: 15.0,
    top: 20.0,
    outer: 6.0,
    inner: 5.0,
};

impl RolledStep {
    /// The section's area with the lower part `low` high: both rounds' sections as sectors and
    /// trapezia.
    #[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
    fn area(self, low: f64) -> f64 {
        let (r, s) = (self.outer, self.inner);
        let (outer, inner) = ((self.wall + r, self.top - r), low + s);
        // the inner arc's centre is its radius above the ground, and both radii from the outer's
        let down = inner - outer.1;
        let across = ((r + s).powi(2) - down * down).sqrt();
        let x = outer.0 - across;
        let at = (outer.0 - across * r / (r + s), outer.1 + down * r / (r + s));
        // both arcs turn from the upright to that normal
        let turn = (across / (r + s)).asin();
        // under each arc: the trapezium between its centre and where they meet, less the inner
        // arc's sector or with the outer one's
        let under_inner = (at.0 - x) * (inner + at.1) / 2.0 - s * s / 2.0 * turn;
        let under_outer = (outer.0 - at.0) * (outer.1 + at.1) / 2.0 + r * r / 2.0 * turn;
        x * low + under_inner + under_outer + (self.long - outer.0) * self.top
    }

    /// The step, `thick`, its lower part `low` high.
    fn body(self, low: f64, thick: f64) -> Body {
        let ground = make_box([0.0; 3], [self.long, low, thick]).unwrap();
        let size = [self.long - self.wall, self.top, thick];
        let high = make_box([self.wall, 0.0, 0.0], size).unwrap();
        let b = boolean(ground, high, BooleanOp::Union).unwrap().unwrap();
        for (height, radius) in [(self.top, self.outer), (low, self.inner)] {
            let edge = common::edge_at(&b, [self.wall, height, thick / 2.0]);
            blend(&b, Blend::Round, &[edge], &[radius], &[], Corners::Filled).unwrap();
        }
        b
    }
}

/// The step's lower wall moved, alone and with a square boss flush with it: its round, which
/// runs smoothly into the next one, follows it. The sharp corner it hides lies past the arc the
/// next round's face was made with, and the move was refused (solidcraft#39065).
#[test]
fn a_wall_moves_whose_round_runs_smoothly_into_the_next_one() {
    let alone = STEP.body(10.0, 8.0);
    let close = |got: f64, want: f64, d: f64| {
        assert!((got - want).abs() < 1e-7 * want, "{d}: {got} for {want}");
    };
    close(alone.volume(1e-10).unwrap(), 8.0 * STEP.area(10.0), 0.0);
    // the boss, 4 x 5 and 3 above the step's end face, its front in the wall's plane
    let boss = make_box([3.0, 5.0, 4.0], [4.0, 5.0, 7.0]).unwrap();
    let with_boss = boolean(STEP.body(10.0, 8.0), boss, BooleanOp::Union)
        .unwrap()
        .unwrap();
    for d in [-0.99, -0.1, 0.1, 0.8, 2.0] {
        let want = 8.0 * STEP.area(10.0 + d);
        let b = moved(&alone, [2.0, 10.0, 2.0], d);
        close(b.volume(1e-10).unwrap(), want, d);
        let (mut radii, cones, faces) = rounds(&b);
        radii.sort_by(f64::total_cmp);
        assert_eq!((cones, faces), (0, 9), "{d}");
        assert!(
            (radii[0] - 5.0).abs() < 1e-9 && (radii[1] - 6.0).abs() < 1e-9,
            "{d}: {radii:?}"
        );
        let b = moved(&with_boss, [2.0, 10.0, 2.0], d);
        close(b.volume(1e-10).unwrap(), want + 4.0 * 3.0 * (5.0 + d), d);
    }
}

/// The same wall moved so far down that its round and the next one no longer meet: a flat piece
/// of the wall between them would have to come back. Such a move is refused, as the round put
/// back ran on along the back of the next one's cylinder and left an undercut
/// (solidcraft#39065). The rounds just touch where their centres are level.
#[test]
fn a_wall_whose_round_would_leave_the_next_one_stays() {
    let part = RolledStep {
        long: 100.0,
        wall: 30.265,
        top: 50.0,
        outer: 11.796,
        inner: 5.341,
    };
    // its corner lies so little past the arc that the exact removal's first try widens the
    // cylinder that far, though it fails
    let near = RolledStep {
        long: 31.39,
        wall: 19.074,
        top: 17.349,
        outer: 4.441,
        inner: 3.393,
    };
    for (step, low, thick, far) in [
        (part, 35.6, 26.592, -6.276),
        (STEP, 10.0, 8.0, -1.5),
        (near, 12.113, 8.524, -3.1),
    ] {
        let b = step.body(low, thick);
        let volume = b.volume(1e-10).unwrap();
        let level = step.top - step.outer - step.inner - low;
        let at = [2.0, low, thick / 2.0];
        let up = moved(&b, at, level + 0.01);
        let want = thick * step.area(low + level + 0.01);
        let got = up.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-7 * want, "{got} for {want}");
        for d in [level - 0.01, level - 0.1, far] {
            let c = b.copy().unwrap();
            let order = c.to_record().unwrap().1;
            let f = c.face_at(&order, at, 1e-3).unwrap().expect("the wall");
            let refused = offset_faces(&c, &order, &[f], d).unwrap_err().to_string();
            assert!(
                refused.contains("would no longer meet the round it runs into"),
                "{d}: {refused}"
            );
            assert!(
                (c.volume(1e-10).unwrap() - volume).abs() < 1e-9 * volume,
                "{d}: unchanged"
            );
        }
    }
}

/// solidcraft#43491: a stepped pocket whose lower round rolls directly into the upper round (no
/// flat wall between them). Moving the step's lower wall on the rolled side keeps the exact
/// two-round section; moving it past where the two rounds touch (where a flat piece of wall would
/// have to come back) is refused instead of letting the lower round undercut the back of the upper
/// round's cylinder. Covers both the defeature take-off path (`H_step >= ru`, including the report
/// and comment pockets plus rotated/scaled variants) and the exact-removal path (`H_step < ru`,
/// where the upper round was clipped short of 90° and only crosses its equator during the move).
#[test]
#[allow(clippy::disallowed_methods)] // closed-form test area, not ops computing geometry
fn a_pocket_wall_moved_past_touching_rounds_is_refused_without_undercut() {
    let pocket_body =
        |w: f64, h: f64, depth: f64, pad: f64, sx: f64, sy: f64, ru: f64, rl: f64, turn: f64| {
            let block = make_box([-pad, -pad, 0.0], [w + 2.0 * pad, h + 2.0 * pad, depth]).unwrap();
            let p1 = make_box([0.0, 0.0, -1.0], [w, sy, depth + 2.0]).unwrap();
            let p2 = make_box([sx, 0.0, -1.0], [w - sx, h, depth + 2.0]).unwrap();
            let pocket = boolean(p1, p2, BooleanOp::Union).unwrap().unwrap();
            let b = boolean(block, pocket, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let e_up = common::edge_at(&b, [sx, h, depth / 2.0]);
            blend(&b, Blend::Round, &[e_up], &[ru], &[], Corners::Filled).unwrap();
            let e_lo = common::edge_at(&b, [sx, sy, depth / 2.0]);
            blend(&b, Blend::Round, &[e_lo], &[rl], &[], Corners::Filled).unwrap();
            if turn != 0.0 {
                b.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
                    .unwrap();
            }
            b
        };

    // Exact solid volume of the pocket block on the rolled side (sy_now > h - ru - rl).
    let rolled_volume =
        |w: f64, h: f64, depth: f64, pad: f64, sx: f64, sy_now: f64, ru: f64, rl: f64| {
            let step = RolledStep {
                long: w,
                wall: sx,
                top: h,
                outer: ru,
                inner: rl,
            };
            // The pocket cut equals the complement of the step in [0, w] x [0, h] mirrored;
            // specifically the solid kept inside [0, w] x [0, h] is w*h - step.area(sy_now)
            // because the step occupies the upper-left corner [0, sx] x [sy_now, h].
            let block_area = (w + 2.0 * pad) * (h + 2.0 * pad);
            let pocket_area = step.area(sy_now);
            (block_area - pocket_area) * depth
        };

    // 1. Report's pocket (#43491), upright and rotated 37°, plus 10x scale (~400 mm).
    for (scale, turn) in [(1.0, 0.0), (1.0, 0.65), (10.0, 0.0)] {
        let (w, h, depth, pad, sx, sy, ru, rl) = (
            40.0 * scale,
            20.0 * scale,
            14.475 * scale,
            4.0 * scale,
            12.652 * scale,
            13.534 * scale,
            4.074 * scale,
            2.657 * scale,
        );
        let b = pocket_body(w, h, depth, pad, sx, sy, ru, rl, turn);
        let before = b.volume(1e-10).unwrap();
        let want_before = rolled_volume(w, h, depth, pad, sx, sy, ru, rl);
        assert!(
            (before - want_before).abs() < 1e-7 * want_before,
            "scale={scale} turn={turn}: before {before} != {want_before}"
        );
        let (s, c) = turn.sin_cos();
        let at = [
            0.8 * scale * c - sy * s,
            0.8 * scale * s + sy * c,
            depth / 2.0,
        ];
        // Rolled-side moves stay exact.
        for d in [-0.5 * scale, 0.25 * scale] {
            let m = moved(&b, at, d);
            let want = rolled_volume(w, h, depth, pad, sx, sy - d, ru, rl);
            let got = m.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-7 * want,
                "scale={scale} turn={turn} d={d}: got {got}, want {want}"
            );
        }
        // Moves past threshold (d > sy - (h - ru - rl) = 0.265 * scale) are refused, unchanged.
        for d in [0.28 * scale, 1.4874 * scale] {
            let copy = b.copy().unwrap();
            let order = copy.to_record().unwrap().1;
            let f = copy
                .face_at(&order, at, 1e-2 * scale)
                .unwrap()
                .expect("wall");
            let refused = offset_faces(&copy, &order, &[f], d)
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains("would no longer meet the round it runs into"),
                "scale={scale} turn={turn} d={d}: {refused}"
            );
            assert!(
                (copy.volume(1e-10).unwrap() - before).abs() < 1e-9 * before,
                "scale={scale} turn={turn} d={d}: body changed on refusal"
            );
        }
    }

    // 2. Comment pocket: 60x30x12, step 20x9, rounds 6 and 3.5 (threshold d = 0.5).
    {
        let b = pocket_body(60.0, 30.0, 12.0, 4.0, 20.0, 21.0, 6.0, 3.5, 0.0);
        let before = b.volume(1e-10).unwrap();
        let at = [2.0, 21.0, 6.0];
        let ok = moved(&b, at, 0.4);
        let want = rolled_volume(60.0, 30.0, 12.0, 4.0, 20.0, 20.6, 6.0, 3.5);
        assert!((ok.volume(1e-10).unwrap() - want).abs() < 1e-7 * want);
        for d in [0.6, 2.0, 4.0] {
            let copy = b.copy().unwrap();
            let order = copy.to_record().unwrap().1;
            let f = copy.face_at(&order, at, 1e-3).unwrap().expect("wall");
            assert!(offset_faces(&copy, &order, &[f], d).is_err(), "d={d}");
            assert!((copy.volume(1e-10).unwrap() - before).abs() < 1e-9 * before);
        }
    }

    // 3. Flat wall already between rounds: must continue to succeed with exact volume.
    {
        let b = pocket_body(50.0, 24.0, 10.0, 4.0, 15.0, 16.0, 4.0, 3.4, 0.0);
        let m = moved(&b, [2.0, 16.0, 5.0], 1.5);
        // Block 58x32 = 1856; pocket 50x24 = 1200 less step 15x9.5 = 142.5,
        // plus upper concave round +4^2*(1-pi/4) minus lower convex round -3.4^2*(1-pi/4).
        let want = (58.0 * 32.0 - 50.0 * 24.0
            + 15.0 * 9.5
            + (4.0_f64.powi(2) - 3.4_f64.powi(2)) * (1.0 - PI / 4.0))
            * 10.0;
        let got = m.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-7 * want, "got {got}, want {want}");
    }

    // 4. Exact-removal path (H_step = 5.5 < ru = 6.0): the upper round is a cliff fillet through
    // (12, 14.5) tangent to y = 20, so its axis sits at x = 12 + sqrt(6^2 - 0.5^2). A rolled-side
    // move d = 3.5 stays valid (contact still above the 90° equator), while d = 4.1 and d = 5.0
    // (past 90°) are refused.
    {
        let b = pocket_body(40.0, 20.0, 12.0, 4.0, 12.0, 14.5, 6.0, 3.5, 0.0);
        let before = b.volume(1e-10).unwrap();
        let sx_eff = 12.0 + (6.0_f64.powi(2) - 0.5_f64.powi(2)).sqrt() - 6.0;
        let want_before = rolled_volume(40.0, 20.0, 12.0, 4.0, sx_eff, 14.5, 6.0, 3.5);
        assert!((before - want_before).abs() < 1e-7 * want_before);
        let at = [2.0, 14.5, 6.0];
        let ok = moved(&b, at, 3.5);
        let want = rolled_volume(40.0, 20.0, 12.0, 4.0, sx_eff, 11.0, 6.0, 3.5);
        let got = ok.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-7 * want,
            "path1 rolled d=3.5: got {got}, want {want}"
        );
        for d in [4.1, 5.0] {
            let copy = b.copy().unwrap();
            let order = copy.to_record().unwrap().1;
            let f = copy.face_at(&order, at, 1e-3).unwrap().expect("wall");
            let refused = offset_faces(&copy, &order, &[f], d)
                .unwrap_err()
                .to_string();
            assert!(
                refused.contains("would no longer meet the round it runs into"),
                "path1 d={d}: {refused}"
            );
            assert!((copy.volume(1e-10).unwrap() - before).abs() < 1e-9 * before);
        }
    }
}

/// The prism of the polygon `outline` (counter-clockwise) from z = 0 to `high`, each upright edge
/// rounded with its radius and then the whole top rim with `top`, and the edges' tangent points:
/// the closed-form volume of it grown by `t` on every side, the bottom too or not.
struct RoundedPrism {
    outline: Vec<[f64; 2]>,
    upright: Vec<f64>,
    top: f64,
    high: f64,
}

#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
impl RoundedPrism {
    /// At each corner: the corner, the unit direction to the next one, half the angle inside it
    /// and how far along its two sides its round begins.
    fn corners(&self) -> Vec<([f64; 2], [f64; 2], f64, f64)> {
        let n = self.outline.len();
        let to = |a: [f64; 2], b: [f64; 2]| {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].hypot(d[1]);
            [d[0] / l, d[1] / l]
        };
        (0..n)
            .map(|i| {
                let at = self.outline[i];
                let next = to(at, self.outline[(i + 1) % n]);
                let last = to(at, self.outline[(i + n - 1) % n]);
                let half = (next[0] * last[0] + next[1] * last[1]).acos() / 2.0;
                (at, next, half, self.upright[i] / half.tan())
            })
            .collect()
    }

    fn build(&self) -> Body {
        let n = self.outline.len();
        let outline = self.outline.clone();
        let high = self.high;
        let b = common::built(move |k| {
            let mut sides = Vec::new();
            for i in 0..n {
                let [a, c] = [outline[i], outline[(i + 1) % n]];
                sides.push(Curve::from(create_line_segment(
                    Vec3::new(a[0], a[1], 0.0),
                    Vec3::new(c[0], c[1], 0.0),
                )?));
            }
            let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
            create_taper_extrude(k, &sides, high, 0.0, 3, false)
        });
        let corners = self.corners();
        let upright: Vec<usize> = corners
            .iter()
            .map(|(at, ..)| common::edge_at(&b, [at[0], at[1], high / 2.0]))
            .collect();
        blend(
            &b,
            Blend::Round,
            &upright,
            &self.upright,
            &[],
            Corners::Filled,
        )
        .unwrap();
        // the straight pieces of the rim, each picked at its middle: the round runs on over the rest
        let mut rim = Vec::new();
        for i in 0..n {
            let (at, along, half, begins) = corners[i];
            let (to, .., ends) = corners[(i + 1) % n];
            let length = (to[0] - at[0]).hypot(to[1] - at[1]);
            let s = (begins + length - ends) / 2.0;
            rim.push(common::edge_at(
                &b,
                [at[0] + along[0] * s, at[1] + along[1] * s, high],
            ));
            // and the arc at the corner, at its middle
            let last = corners[(i + n - 1) % n].1;
            let inward = [along[0] - last[0], along[1] - last[1]];
            let l = inward[0].hypot(inward[1]);
            let far = self.upright[i] / half.sin() - self.upright[i];
            let middle = [at[0] + inward[0] / l * far, at[1] + inward[1] / l * far];
            rim.push(common::edge_at(&b, [middle[0], middle[1], high]));
        }
        let radii = vec![self.top; rim.len()];
        blend(&b, Blend::Round, &rim, &radii, &[], Corners::Filled).unwrap();
        b
    }

    /// The section `d` inside the rounded outline of area `A` and length `P` is `A - P d + pi d²`:
    /// the outline is smooth and turns once. Below the rim's round the part is `A (high - top)`.
    /// In it, at the angle `a` from its foot, `d = top (1 - sin a)` and the height grows by
    /// `top sin a da`, which over a quarter turn is
    /// `top (A - P top (1 - pi / 4) + pi top² (5 / 3 - pi / 2))`. Grown by `t`, the outline has the
    /// area `A + P t + pi t²` and the length `P + 2 pi t`, and the round the radius `top + t`.
    fn grown(&self, t: f64, bottom: bool) -> f64 {
        let n = self.outline.len();
        let (mut area, mut length) = (0.0, 0.0);
        for (i, (at, along, half, begins)) in self.corners().into_iter().enumerate() {
            let next = self.outline[(i + 1) % n];
            area += (at[0] * next[1] - at[1] * next[0]) / 2.0;
            length += (next[0] - at[0]).hypot(next[1] - at[1]);
            // a corner's round takes its two lengths to the tangent points and puts its arc there,
            // and the area between them is gone, or added at a corner that turns in
            let last = self.corners()[(i + n - 1) % n].1;
            let turns_out = last[0] * along[1] - last[1] * along[0] > 0.0;
            let (r, arc) = (self.upright[i], PI - 2.0 * half);
            length -= 2.0 * begins - r * arc;
            let gone = begins * r - r * r * arc / 2.0;
            area -= if turns_out { gone } else { -gone };
        }
        let (area, length) = (area + length * t + PI * t * t, length + 2.0 * PI * t);
        let (top, high) = (self.top + t, self.high + if bottom { 2.0 * t } else { t });
        let round =
            area - length * top * (1.0 - PI / 4.0) + PI * top * top * (5.0 / 3.0 - PI / 2.0);
        area * (high - top) + top * round
    }
}

/// solidcraft#45631: a prism whose upright edges are rounded and whose top rim is rounded after
/// them moves all its faces by one distance, the bottom with them or not, out and in: a box with
/// wide and with narrow corners (the rim's round over a narrow one turns about a circle smaller
/// than itself), with corners as round as the rim (each is then a piece of a ball), one turning in,
/// walls at other angles, and corners exactly twice as wide as the rim, whose tube touches its
/// axis. All of them were refused: at the end of each round three faces touch and cross nowhere.
/// Each has the volume of the same part built at its new size ([`RoundedPrism::grown`]).
#[test]
fn a_prism_rounded_up_its_corners_and_round_its_top_moves_whole() {
    common::all_fixes();
    let block = vec![[0.0, 0.0], [70.0, 0.0], [70.0, 44.0], [0.0, 44.0]];
    let bent = vec![
        [0.0, 0.0],
        [71.0, 3.0],
        [69.0, 26.0],
        [31.0, 24.0],
        [28.0, 60.0],
        [0.0, 57.0],
    ];
    let parts = [
        (&block, vec![5.0; 4], 3.0, 14.0),
        (&block, vec![3.0; 4], 3.0, 14.0),
        (&block, vec![4.0, 2.0, 7.0, 2.0], 2.0, 5.0),
        (&bent, vec![6.0, 2.5, 8.0, 4.5, 2.5, 3.0], 2.5, 20.0),
        (&bent, vec![3.4, 3.4, 3.4, 7.0, 3.4, 3.4], 1.7, 20.0),
    ];
    for (outline, upright, top, high) in parts {
        let part = RoundedPrism {
            outline: outline.clone(),
            upright,
            top,
            high,
        };
        for (t, bottom) in [(-1.5, true), (0.01, false), (4.0, false)] {
            let b = part.build();
            let (record, order) = b.to_record().unwrap();
            let floor = b.face_at(&order, [15.0, 12.0, 0.0], 1e-6).unwrap();
            let faces: Vec<usize> = (0..record.faces.len())
                .filter(|&f| bottom || Some(f) != floor)
                .collect();
            offset_faces(&b, &order, &faces, t).unwrap();
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{}", report.text);
            let (got, want) = (b.volume(1e-10).unwrap(), part.grown(t, bottom));
            let of = (&part.upright, top, t, bottom);
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{of:?}: {got}, not {want}"
            );
        }
    }
}

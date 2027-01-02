//! A flat face moved beside a round (a part of a cylinder or cone): the round is made longer or
//! shorter and stays the cylinder or cone it was. Moved outward, it came out as a spline
//! surface. Every volume is by hand, or that of the same part built at its new size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::f64::consts::PI;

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

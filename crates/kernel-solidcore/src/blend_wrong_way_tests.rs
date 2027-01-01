use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::*;

/// Robustness seed 57's part: a block with an arc side, a ball cut from the edge of its back
/// face, just touching its bottom face.
fn block_with_ball_cut() -> Body {
    let p = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let (c, r) = (p(24.0625, 11.25), 26.5625);
    let start = (p(0.0, 22.5) - c).angle();
    let sweep = ((p(0.0, 0.0) - c).angle() - start).rem_euclid(std::f64::consts::TAU);
    let segs = vec![
        line(p(0.0, 0.0), p(47.5, 0.0)),
        line(p(47.5, 0.0), p(47.5, 22.5)),
        line(p(47.5, 22.5), p(27.5, 22.5)),
        line(p(27.5, 22.5), p(27.5, 12.5)),
        line(p(27.5, 12.5), p(15.0, 12.5)),
        line(p(15.0, 12.5), p(15.0, 22.5)),
        line(p(15.0, 22.5), p(0.0, 22.5)),
        Seg2::Arc { center: c, radius: r, start, sweep },
    ];
    let block = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 17.5).unwrap().remove(0);
    let ball = crate::sphere(Vec3::new(2.5, 22.5, 5.0), 5.0).unwrap();
    boolean(&block, &ball, BoolOp::Cut).unwrap().unwrap()
}

/// The ball's rim on the back face dips to 0.04 mm above the bottom: a 0.5 mm chamfer of it
/// would run off the back face, and what was built grew the part (by 0.65 mm³, more with other
/// edge orders). On a convex edge a chamfer takes material away, so it is refused, as too large
/// (SMLib's NO_ROOM).
#[test]
fn a_chamfer_that_would_grow_the_part_on_a_convex_edge_is_refused() {
    let body = block_with_ball_cut();
    let rim = Vec3::new(3.1526309873924174, 22.5, 0.04277569594852188);
    let e = chamfer(&body, &[rim], 0.5).expect_err("refused");
    assert!(matches!(e, KernelError::TooLarge(_)), "{e}");
}

/// Curved convex edges that a chamfer does take material from still build: a hole's rim in a
/// plate.
#[test]
fn a_chamfer_of_a_hole_rim_still_builds() {
    let plate = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 10.0)).unwrap();
    let hole = crate::cylinder(Vec3::new(20.0, 15.0, -1.0), Vec3::Z, 5.0, 12.0).unwrap();
    let body = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
    let v0 = crate::measure(&body).unwrap().volume;
    let out = chamfer(&body, &[Vec3::new(25.0, 15.0, 10.0)], 1.0).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    // A ring of a 1 mm chamfer round a 5 mm hole: (1/2)·2π·(5 + 1/3).
    let taken = v0 - crate::measure(&out).unwrap().volume;
    let want = std::f64::consts::PI * (5.0 + 1.0 / 3.0);
    assert!((taken - want).abs() < 0.02 * want, "{taken} vs {want}");
}

/// The inner corner of three walls 4 thick and 12 wide that run 80 along the axes, the ends of
/// the two walls along `axis` chamfered over their whole width, as a corner guard's are (#15509).
fn corner_guard(axis: usize) -> Body {
    let wall = |size: [f64; 3]| box_solid(Vec3::ZERO, Vec3::new(size[0], size[1], size[2])).unwrap();
    let mut body = wall([80.0, 12.0, 4.0]);
    for size in [[80.0, 4.0, 12.0], [12.0, 80.0, 4.0], [4.0, 80.0, 12.0], [12.0, 4.0, 80.0], [4.0, 12.0, 80.0]] {
        body = boolean(&body, &wall(size), BoolOp::Union).unwrap().unwrap();
    }
    for thin in [(axis + 1) % 3, (axis + 2) % 3] {
        // the end's edge across the wall that is 4 thick along `thin`
        let mut at = [12.0; 3];
        at[axis] = 80.0;
        at[thin] = 2.0;
        body = chamfer(&body, &[Vec3::new(at[0], at[1], at[2])], 12.0).unwrap();
    }
    body
}

/// The middle of [`corner_guard`]'s inner edge along `axis`.
fn inner_edge(axis: usize) -> Vec3 {
    let mut at = [4.0; 3];
    at[axis] = 40.0;
    Vec3::new(at[0], at[1], at[2])
}

/// The area a curvature-continuous round of radius 1 leaves in a square corner, and the integral of
/// max(x, y) over it, x and y from the corner along its two sides: the area is a circle's,
/// 1 - pi / 4, which settles the thumbweight w of the section
/// x(t) = (1 - t)^3 / ((1 - t)^3 + t^3) (1 - t) (1 - w) / (1 - w (1 - t)), y(t) = x(1 - t).
/// Both are summed over the triangles from the corner to 20,000 steps of the curve.
fn smooth_section() -> (f64, f64) {
    const STEPS: u32 = 20_000;
    let sums = |w: f64| {
        let x = |i: u32| {
            let t = f64::from(i) / f64::from(STEPS);
            let q = 1.0 - t;
            q * q * q / (q * q * q + t * t * t) * q * (1.0 - w) / (1.0 - w * q)
        };
        // the half where x is the larger, twice
        (0..STEPS / 2).fold((0.0, 0.0), |(area, moment), i| {
            let (x0, y0, x1, y1) = (x(i), x(STEPS - i), x(i + 1), x(STEPS - i - 1));
            let twice = x0 * y1 - x1 * y0;
            (area + twice, moment + twice * (x0 + x1) / 3.0)
        })
    };
    let (mut low, mut high) = (-1.0, 0.9);
    for _ in 0..50 {
        let w = 0.5 * (low + high);
        if sums(w).0 > 1.0 - std::f64::consts::FRAC_PI_4 {
            low = w;
        } else {
            high = w;
        }
    }
    sums(low)
}

/// #15509: an inner edge between two walls whose ends are both chamfered stops, at 76, at a vertex
/// on the ridge between the two sloped faces. Its blend was refused there: "Unable to Process
/// Rollover", or "Fillet Face Creation Error" along another axis. It runs from the third wall, at
/// 4, to the lower of the two slopes, 76 - max(u, v) at (u, v) from the edge, so its volume is 72
/// times its section's area less the integral of max(u, v) over the section.
///
/// A round's section is the square of side r less the quarter disc about (r, r). The integral is
/// 2 r^3 / 3 over the square. Over the quarter disc max(u, v) is r less the smaller distance from
/// the two axes through the centre, whose integral is 2 (r^3 / 3) (1 - 1 / sqrt 2).
///
/// A chamfer's is the triangle of legs d. The ridge cuts it in halves of area d^2 / 4, over each
/// of which max(u, v) is linear, 0, d and d / 2 at the corners: d^3 / 8 each.
///
/// The cube with the guard cut out of it has the same edge the other way round, a convex one
/// running into two sloped walls: the same volume comes off it.
#[test]
fn a_blend_ending_between_two_chamfered_wall_ends_builds() {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};
    type Blend = fn(&Body, &[Vec3], f64) -> crate::Result<Body>;
    let round = |r: f64| {
        let over_disc = r * r * r * (FRAC_PI_4 - 2.0 / 3.0 * (1.0 - FRAC_1_SQRT_2));
        72.0 * r * r * (1.0 - FRAC_PI_4) - (2.0 / 3.0 * r * r * r - over_disc)
    };
    let flat = |d: f64| 36.0 * d * d - d * d * d / 4.0;
    // #46081: a curvature-continuous one ended on one of the two slopes
    let (area, moment) = smooth_section();
    let smooth = |r: f64| 72.0 * r * r * area - r * r * r * moment;
    let cases: [(&str, Blend, f64, f64); 7] = [
        ("round", fillet, 0.2, round(0.2)),
        ("round", fillet, 0.5, round(0.5)),
        ("round", fillet, 1.0, round(1.0)),
        ("chamfer", chamfer, 0.5, flat(0.5)),
        ("chamfer", chamfer, 1.0, flat(1.0)),
        ("curvature round", fillet_g2, 0.5, smooth(0.5)),
        ("curvature round", fillet_g2, 1.0, smooth(1.0)),
    ];
    for axis in 0..3 {
        let guard = corner_guard(axis);
        let cube = box_solid(Vec3::ZERO, Vec3::new(90.0, 90.0, 90.0)).unwrap();
        let around = boolean(&cube, &guard, BoolOp::Cut).unwrap().unwrap();
        for (body, sign) in [(&guard, 1.0), (&around, -1.0)] {
            let before = measure(body).unwrap().volume;
            for (kind, blend, size, want) in cases {
                let what = format!("{kind} {size} along axis {axis}, sign {sign}");
                let made = blend(body, &[inner_edge(axis)], size).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(made.validity().is_empty(), "{what}: {:?}", made.validity());
                let got = sign * (measure(&made).unwrap().volume - before);
                assert!((got - want).abs() < 1e-6, "{what}: {got} vs {want}");
            }
        }
    }
}

/// An inner edge that ends in the valley between two sloped end faces: an L of side 20, 300 mm²,
/// its inner edge along z at x = y = 0, under the higher of the planes z = 20 + x and z = 20 + y.
/// Each rail ends on the plane that rises along it, and the two cross over the blend at x = y.
/// One of them was carried on over the whole end: a closed solid, a little too small.
///
/// The blend fills its section up to 20 + max(x, y), so its volume is 20 times the section's area
/// and the integral of max(x, y) over it, which
/// [`a_blend_ending_between_two_chamfered_wall_ends_builds`] works out. The block with the L cut
/// out of it has the same edge the other way round, and the same volume comes off it.
#[test]
fn a_blend_ending_in_a_valley_between_two_sloped_ends_is_closed_on_both() {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};
    type Blend = fn(&Body, &[Vec3], f64) -> crate::Result<Body>;
    let round = |r: f64| {
        let over_disc = r * r * r * (FRAC_PI_4 - 2.0 / 3.0 * (1.0 - FRAC_1_SQRT_2));
        20.0 * r * r * (1.0 - FRAC_PI_4) + 2.0 / 3.0 * r * r * r - over_disc
    };
    let flat = |d: f64| 10.0 * d * d + d * d * d / 4.0;
    let (area, moment) = smooth_section();
    let smooth = |r: f64| 20.0 * r * r * area + r * r * r * moment;
    let cases: [(&str, Blend, f64, f64); 6] = [
        ("round", fillet, 1.0, round(1.0)),
        ("round", fillet, 4.0, round(4.0)),
        ("chamfer", chamfer, 1.0, flat(1.0)),
        ("chamfer", chamfer, 4.0, flat(4.0)),
        ("curvature round", fillet_g2, 1.0, smooth(1.0)),
        ("curvature round", fillet_g2, 4.0, smooth(4.0)),
    ];
    // the square prism under 20 + x or 20 + y: 30 high, its far top edge chamfered over its width
    let sloped = |edge: Vec3| {
        let prism = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 30.0)).unwrap();
        chamfer(&prism, &[edge], 20.0).unwrap()
    };
    let square = boolean(&sloped(Vec3::new(-10.0, 0.0, 30.0)), &sloped(Vec3::new(0.0, -10.0, 30.0)), BoolOp::Union).unwrap().unwrap();
    let corner = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 40.0)).unwrap();
    let inner = boolean(&square, &corner, BoolOp::Cut).unwrap().unwrap();
    // 20 over the L, and the integral of max(x, y): 4000 / 3 over the square, 2000 / 3 over the corner
    assert!((measure(&inner).unwrap().volume - (6000.0 + 2000.0 / 3.0)).abs() < 1e-6);
    let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 40.0)).unwrap();
    let outer = boolean(&block, &inner, BoolOp::Cut).unwrap().unwrap();
    for (body, sign) in [(&inner, 1.0), (&outer, -1.0)] {
        let before = measure(body).unwrap().volume;
        for (kind, blend, size, want) in cases {
            let what = format!("{kind} {size}, sign {sign}");
            let made = blend(body, &[Vec3::new(0.0, 0.0, 10.0)], size).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(made.validity().is_empty(), "{what}: {:?}", made.validity());
            let got = sign * (measure(&made).unwrap().volume - before);
            assert!((got - want).abs() < 1e-6, "{what}: {got} vs {want}");
        }
    }
}

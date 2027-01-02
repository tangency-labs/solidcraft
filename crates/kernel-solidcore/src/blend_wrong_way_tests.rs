use cad_geom::det::DetMath;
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

/// Both long edges of a step's wall rounded larger than the wall is high, with a pin on the wall:
/// the top edge's round takes the wall away, and the foot's is made after it. The pin was left
/// ending at the old wall, a gap behind it (#40639, #43452). It goes on down to the rounds, as a
/// pin joined after them does; one near the foot, whose gap the foot's round fills, stays as the
/// rounds leave it.
#[test]
fn a_pin_on_a_wall_that_two_rounds_take_away_goes_on_down_to_them() {
    let _keep = crate::fillet_overflow_scope(FilletOverflow::KeepEdges);
    for (wall, top, radius, pin) in [(8.066, 15.682, 6.068, (4.724, 4.712, 11.862, 0.55)), (7.4264, 14.7425, 5.0343, (17.0, 1.9197, 10.8589, 0.4648))]
    {
        let p = Vec2::new;
        let corners = [p(0.0, 0.0), p(20.0, 0.0), p(20.0, top), p(wall, top), p(wall, 10.0), p(0.0, 10.0)];
        let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
        let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let step = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().remove(0);
        let (x, y, z, r) = pin;
        let pin = crate::cylinder(Vec3::new(x, y, z), Vec3::Y, r, wall - y + 3.0).unwrap();
        let round = |b: &Body| {
            let picks = [Vec3::new(0.31, wall, top), Vec3::new(0.31, wall, 10.0)];
            crate::fillet_removing(b, &picks, radius, FilletTurn::MitreFirst).unwrap().0
        };
        let got = round(&boolean(&step, &pin, BoolOp::Union).unwrap().unwrap());
        let bare = round(&step);
        let want = boolean(&bare, &pin, BoolOp::Union).unwrap().unwrap();
        assert!(got.validity().is_empty(), "{:?}", got.validity());
        assert_eq!(got.face_count(), want.face_count(), "radius {radius}");
        // (the later round's edge is one the first round made, which no history over both can tell yet)
        assert_eq!(got.history().is_some(), bare.history().is_some(), "radius {radius}");
        let (got, want) = (crate::measure(&got).unwrap().volume, crate::measure(&want).unwrap().volume);
        assert!((got - want).abs() < 1e-9 * want, "radius {radius}: {got} vs {want}");
    }
}

/// A pin on a wall with three edges: the end of a channel with a V section, 10 deep and as wide as
/// the block. The round of the wall's top edge, 15, takes the wall away. The pin's foot, one circle,
/// made the wall's fourth edge, and the wall was taken for a plain one with nothing on it, the pin
/// left ending at the old wall (#40639).
///
/// By hand: the pin adds its length in front of the wall, 5, times its section, and behind it the
/// depth of the round at each height over the section: `15 - sqrt(225 - (11.5 - t)^2)` at `t` under the
/// pin's axis, 3.5 under the top, times the chord there. With `t = sin a` that is smooth and
/// periodic in `a`, so the sum over even steps is right to rounding.
#[test]
fn a_pin_on_a_wall_with_three_edges_goes_on_down_to_the_round() {
    let p = Vec2::new;
    let line = |corners: [Vec2; 3]| corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
    let block = crate::box_solid(Vec3::new(-30.0, -30.0, -40.0), Vec3::new(30.0, 30.0, 0.0)).unwrap();
    // (its sides run on past the block's upright edges)
    let section = Region2 { outer: Loop2 { segs: line([p(0.0, -10.0), p(36.0, 2.0), p(-36.0, 2.0)]) }, holes: vec![] };
    let across = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let channel = crate::extrude(&across, &[section], 0.0, 40.0).unwrap().remove(0);
    let part = boolean(&block, &channel, BoolOp::Cut).unwrap().unwrap();
    let pin = crate::cylinder(Vec3::new(0.0, -5.0, -3.5), Vec3::Y, 1.0, 9.0).unwrap();
    let pinned = boolean(&part, &pin, BoolOp::Union).unwrap().unwrap();
    let volume = |b: &Body| crate::measure(b).unwrap().volume;
    assert!((volume(&pinned) - volume(&part) - 5.0 * std::f64::consts::PI).abs() < 1e-6, "the pin stands on the wall");
    let round = |b: &Body| crate::fillet_removing(b, &[Vec3::ZERO], 15.0, FilletTurn::MitreFirst).unwrap().0;
    let (bare, got) = (round(&part), round(&pinned));
    assert!(got.validity().is_empty(), "{:?}", got.validity());
    assert_eq!(got.material_region_count(), 1);
    let steps = 64;
    let a = std::f64::consts::PI / f64::from(steps);
    let behind: f64 = (0..steps)
        .map(|i| {
            let (t, c) = ((f64::from(i) + 0.5) * a - std::f64::consts::FRAC_PI_2).det_sin_cos();
            2.0 * c * c * (15.0 - (225.0 - (11.5 - t) * (11.5 - t)).sqrt()) * a
        })
        .sum();
    let (added, want) = (volume(&got) - volume(&bare), 5.0 * std::f64::consts::PI + behind);
    assert!((added - want).abs() < 1e-6, "{added} vs {want}");
}

/// [`a_pin_on_a_wall_that_two_rounds_take_away_goes_on_down_to_them`] for a thin pin that leans 10.5
/// degrees and that the top's round leaves loose: the foot's round comes out past most of the pin's end
/// at the old wall, and caught it there with a gap of 0.0001 mm³ left beside itself, in one piece and
/// without a word. The rounds are refused, naming the pin.
#[test]
fn a_thin_leaning_pin_that_the_later_round_catches_with_a_gap_under_it_is_refused() {
    let _keep = crate::fillet_overflow_scope(FilletOverflow::KeepEdges);
    let p = Vec2::new;
    let corners = [p(0.0, 0.0), p(30.0, 0.0), p(30.0, 13.4872), p(7.2607, 13.4872), p(7.2607, 10.0), p(0.0, 10.0)];
    let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
    let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
    let step = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().remove(0);
    let way = Vec3::new(0.1818423065277999, 0.983327705069195, 0.0);
    let pin = crate::cylinder(Vec3::new(13.09, 6.0403, 11.0065), way, 0.10353, 6.8668).unwrap();
    let picks = [Vec3::new(0.31, 7.2607, 13.4872), Vec3::new(0.31, 7.2607, 10.0)];
    let part = boolean(&step, &pin, BoolOp::Union).unwrap().unwrap();
    let made = crate::fillet_removing(&part, &picks, 3.6657, FilletTurn::MitreFirst);
    let e = made.map(|(b, _)| crate::measure(&b).unwrap().volume).expect_err("refused");
    assert!(e.to_string().contains("take away the wall under the boss at (13.2"), "{e}");
}

/// [`a_pin_on_a_wall_that_two_rounds_take_away_goes_on_down_to_them`] for a pin with a hole down its
/// middle that ends at the wall, or 0.3 short of or behind it. The foot's round comes out past the
/// wall at the hole's height: made with the pin still loose behind, it ran on into the hole (0.007 to
/// 0.08 mm³), and with the pin standing on the first round it doesn't build. So both rounds together
/// are refused, naming the pin, as before both could be made in turn. The top's alone keeps the hole
/// as if it had been cut last.
#[test]
fn a_hole_in_a_pin_on_a_wall_that_rounds_take_away_is_never_filled() {
    let _keep = crate::fillet_overflow_scope(FilletOverflow::KeepEdges);
    let p = Vec2::new;
    let corners = [p(0.0, 0.0), p(24.0, 0.0), p(24.0, 16.0), p(9.0, 16.0), p(9.0, 10.0), p(0.0, 10.0)];
    let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
    let plane = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
    let step = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().remove(0);
    let pin = crate::cylinder(Vec3::new(12.0, 6.5, 12.2), Vec3::Y, 1.5, 10.5).unwrap();
    let (top, foot) = (Vec3::new(0.31, 9.0, 16.0), Vec3::new(0.31, 9.0, 10.0));
    let round = |b: &Body, picks: &[Vec3], radius: f64| crate::fillet_removing(b, picks, radius, FilletTurn::MitreFirst).map(|(b, _)| b);
    let bare = round(&step, &[top], 6.3).unwrap();
    for past in [-0.3, 0.0, 0.3] {
        let hole = crate::cylinder(Vec3::new(12.0, 5.5, 12.2), Vec3::Y, 0.8, 3.5 + past).unwrap();
        let with_pin = |b: &Body| boolean(&boolean(b, &pin, BoolOp::Union).unwrap().unwrap(), &hole, BoolOp::Cut).unwrap().unwrap();
        let part = with_pin(&step);
        let (got, want) = (round(&part, &[top], 6.3).unwrap(), with_pin(&bare));
        assert!(got.validity().is_empty(), "{past}: {:?}", got.validity());
        assert_eq!(got.face_count(), want.face_count(), "{past}");
        let (got, want) = (crate::measure(&got).unwrap().volume, crate::measure(&want).unwrap().volume);
        assert!((got - want).abs() < 1e-9 * want, "{past}: {got} vs {want}");
        let e = round(&part, &[top, foot], 6.3).map(|b| crate::measure(&b).unwrap().volume).expect_err("refused");
        // (one that goes on behind the wall is a hollow the top's round would break into)
        let says = if past > 0.0 { "break through a wall into the hollow" } else { "take away the wall under the boss" };
        assert!(e.to_string().contains(says), "{past}: {e}");
    }
    // the foot's round reaches no more than the low side of a hole's part behind the wall: 0.0012 and
    // 0.0024 mm³ of it were filled without a word
    for (y, h, at, pin, hole, radius) in [
        (8.7573, 7.2292, [17.8408, 6.3922, 13.0017], (1.2217, 10.3651), (0.5474, 3.7293), 7.747),
        (7.9398, 3.3311, [6.6824, 3.9886, 11.7216], (0.983, 11.9512), (0.5275, 5.2434), 3.569),
    ] {
        let corners = [p(0.0, 0.0), p(24.0, 0.0), p(24.0, 10.0 + h), p(y, 10.0 + h), p(y, 10.0), p(0.0, 10.0)];
        let segs = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect();
        let step = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 30.0).unwrap().remove(0);
        let at = Vec3::new(at[0], at[1], at[2]);
        let pin = crate::cylinder(at, Vec3::Y, pin.0, pin.1).unwrap();
        let hole = crate::cylinder(at - Vec3::Y, Vec3::Y, hole.0, hole.1).unwrap();
        let part = boolean(&boolean(&step, &pin, BoolOp::Union).unwrap().unwrap(), &hole, BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(0.0131, y, 10.0 + h), Vec3::new(0.0131, y, 10.0)];
        let e = round(&part, &picks, radius).map(|b| crate::measure(&b).unwrap().volume).expect_err("refused");
        assert!(e.to_string().contains("take away the wall under the boss"), "{radius}: {e}");
    }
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
    let cases: [(&str, Blend, f64, f64); 5] = [
        ("round", fillet, 0.2, round(0.2)),
        ("round", fillet, 0.5, round(0.5)),
        ("round", fillet, 1.0, round(1.0)),
        ("chamfer", chamfer, 0.5, flat(0.5)),
        ("chamfer", chamfer, 1.0, flat(1.0)),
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
    let cases: [(&str, Blend, f64, f64); 4] = [
        ("round", fillet, 1.0, round(1.0)),
        ("round", fillet, 4.0, round(4.0)),
        ("chamfer", chamfer, 1.0, flat(1.0)),
        ("chamfer", chamfer, 4.0, flat(4.0)),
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

//! Plug and slot welds: round, slot, square-cornered L, countersunk and counterbored holes filled
//! flush, partly, convex and concave against their volumes by hand, each weld checked valid; the
//! parts left as they were; the gap named; the refusals the parts can bring about (`NotClosed` and
//! `FloorUnmeasured` guard ops' answers and no valid pair of parts reaches them).

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::record::brep::Brep;
use solidcraft_kernel::{SmlibCheck, box_solid, validity};

use super::*;

thread_local! {
    /// How many parts were read beside a plate, past their boxes, and the one, by how many faces it has, that fails to be.
    static READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FAILS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Whether what lies over a hole's floor fails to be read.
    static NO_HOLLOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Called where a hole is asked whether it runs on into a tray.
pub(super) fn hollow_read() -> Result<()> {
    if NO_HOLLOW.get() { Err(PlugRefusal::NoTopFace) } else { Ok(()) }
}

/// Called where the part `b` is read beside a plate ([`standing::holes`]).
pub(super) fn read_of(b: &Body) -> Result<()> {
    READS.set(READS.get() + 1);
    if FAILS.get() == Some(b.face_count()) { Err(PlugRefusal::NoTopFace) } else { Ok(()) }
}

/// The top part's thickness.
const T: f64 = 8.0;
const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// What a body is: its record.
fn record(b: &Body) -> Brep {
    b.try_record().unwrap().clone()
}

/// A box from corner `a` to corner `b`.
fn cuboid(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// `a` with `b` cut out of it.
fn cut(a: Body, b: Body) -> Body {
    solidcraft_kernel::boolean(&a, &b, BoolOp::Cut).unwrap().unwrap()
}

/// The part below: 60 x 60 x 5 under z = 0, `w` wide in x from -30.
fn lower(w: f64) -> Body {
    cuboid([-30.0, -30.0, -5.0], [w - 30.0, 30.0, 0.0])
}

/// The top part: 60 x 60 x `T` from z = `z`, the tools cut out of it.
fn upper(z: f64, tools: Vec<Body>) -> Body {
    tools.into_iter().fold(cuboid([-30.0, -30.0, z], [30.0, 30.0, z + T]), cut)
}

/// Turned about z: radius `r0` at `z0` to `r1` at `z1`.
fn turned(r0: f64, z0: f64, r1: f64, z1: f64) -> Body {
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], 0.0, a[1]], end: [b[0], 0.0, b[1]] };
    profiles::revolve_curves(
        &[l([0.0, z0], [r0, z0]), l([r0, z0], [r1, z1]), l([r1, z1], [0.0, z1]), l([0.0, z1], [0.0, z0])],
        [0.0; 3],
        UP,
        TAU,
        true,
        None,
    )
    .unwrap()
}

fn prism(outline: &[Curve], h: f64) -> Body {
    profiles::extrude_curves(outline, UP, h, true).unwrap()
}

/// A stadium slot `l` long along x and `w` wide, on z = -1, through the top part.
fn stadium(l: f64, w: f64) -> Body {
    let (a, r) = (l / 2.0 - w / 2.0, w / 2.0);
    let arc = |cx: f64, start: f64| Curve::Arc { center: [cx, 0.0, -1.0], axis: UP, reference: [1.0, 0.0, 0.0], radius: r, start, end: start + PI };
    let line = |x0: f64, y: f64, x1: f64| Curve::Line { start: [x0, y, -1.0], end: [x1, y, -1.0] };
    prism(&[arc(a, -FRAC_PI_2), line(a, r, -a), arc(-a, FRAC_PI_2), line(-a, -r, a)], T + 2.0)
}

fn round_hole() -> Body {
    turned(6.0, -1.0, 6.0, T + 1.0)
}

/// The face of `top` a line from `at` along `dir` meets first.
fn wall(top: &Body, at: [f64; 3], dir: [f64; 3]) -> usize {
    top.face_hits_by_ray(at, dir).unwrap()[0].face
}

fn weld(top: &Body, below: &Body, at: [f64; 3], dir: [f64; 3], style: PlugStyle) -> Result<Plug> {
    plug_weld(top, below, wall(top, at, dir), &style)
}

/// The weld's volume, once the kernel's full check passes on it (brett19 on #22646: every weld).
fn volume(p: &Plug) -> f64 {
    let v = validity(&p.body);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "the weld fails the kernel's check: {v:?}");
    p.body.volume_at(1e-9).unwrap()
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() <= 1e-6 * want.abs().max(1.0), "got {got}, want {want}");
}

const IN: [f64; 3] = [0.0, 0.0, 4.0];
const X: [f64; 3] = [1.0, 0.0, 0.0];
const ROUND: f64 = PI * 36.0;

#[test]
fn a_round_plug_fills_its_hole_flush_and_leaves_both_parts_as_they_were() {
    let (top, below) = (upper(0.0, vec![round_hole()]), lower(60.0));
    let before = (record(&top), record(&below));
    let p = weld(&top, &below, IN, X, PlugStyle::default()).unwrap();
    close(volume(&p), ROUND * T);
    assert_eq!(p.gap, None);
    assert_eq!((record(&top), record(&below)), before);
}

/// W510: the hole a plug weld spills into may be as wide as AWS D1.1:2025 4.5.5.1 allows, and as long as
/// 4.5.5.2, and is at least 8 + 8 = 16 wide. By hand, 8 thick: 8 + 8 + 3 = 19 wide (2.25 x 8 = 18) and 80 long;
/// 10 thick: 22.5 (21).
#[test]
fn a_hole_past_the_standard_s_plug_is_told_w510() {
    assert!((widest_hole(8.0) - 19.0).abs() < 1e-12 && (widest_hole(10.0) - 22.5).abs() < 1e-12);
    let past = |x: f64, tool: Body| {
        let top = cut(cuboid([-x, -30.0, 0.0], [x, 30.0, T]), tool);
        past_widest(&top, wall(&top, IN, [0.0, 1.0, 0.0]))
    };
    assert_eq!(past(30.0, turned(9.5, -1.0, 9.5, T + 1.0)), None);
    let wide = past(30.0, turned(9.6, -1.0, 9.6, T + 1.0)).unwrap();
    assert!(wide.contains("19.20 mm wide") && wide.contains("19.00 mm") && wide.contains("4.5.5.1"), "{wide}");
    assert_eq!(past(60.0, stadium(80.0, 19.0)), None);
    let wide = past(60.0, stadium(40.0, 20.0)).unwrap();
    assert!(wide.contains("20.00 mm wide"), "{wide}");
    let long = past(60.0, stadium(90.0, 12.0)).unwrap();
    assert!(long.contains("90.00 mm long") && long.contains("80.00 mm") && long.contains("4.5.5.2"), "{long}");
    let least = |r: f64| {
        let top = cut(cuboid([-30.0, -30.0, 0.0], [30.0, 30.0, T]), turned(r, -1.0, r, T + 1.0));
        under_least(&top, wall(&top, IN, [0.0, 1.0, 0.0]))
    };
    assert_eq!(least(8.0), None);
    let small = least(7.9).unwrap();
    assert!(small.contains("15.80 mm wide") && small.contains("16.00 mm") && small.contains("4.5.5.1"), "{small}");
}

/// W583: a plug's symbol gives its hole where the parts meet (ISO 2553:2019 5.6, 5.7): r 6 is 12 round, a stadium
/// 40 x 12 is a slot 12 wide and 40 long from end to end, and a hole sunk from r 9.5 to r 5.5 at the part below is 11.
#[test]
fn the_width_of_a_hole_is_read_where_the_parts_meet_w583() {
    for (tool, wide, slot) in [(round_hole(), 12.0, false), (stadium(40.0, 12.0), 12.0, true), (turned(5.0, -1.0, 10.0, T + 1.0), 11.0, false)] {
        let top = upper(0.0, vec![tool]);
        let read = faying_width(&top, &lower(60.0), wall(&top, IN, X)).unwrap();
        assert!((read.0 - wide).abs() < 1e-6 && read.1 == slot, "{read:?}, not {wide}");
        assert!(if slot { read.2.is_some_and(|long| (long - 40.0).abs() < 1e-6) } else { read.2.is_none() }, "{read:?}");
    }
}

#[test]
fn a_slot_fills_flush_and_partly() {
    let area = 28.0 * 12.0 + ROUND;
    let (top, below) = (upper(0.0, vec![stadium(40.0, 12.0)]), lower(60.0));
    close(volume(&weld(&top, &below, IN, X, PlugStyle::default()).unwrap()), area * T);
    let half = PlugStyle { fill: PlugFill::Partial { depth: 4.0 }, ..PlugStyle::default() };
    close(volume(&weld(&top, &below, IN, X, half).unwrap()), area * 4.0);
}

#[test]
fn a_countersunk_and_a_counterbored_hole_are_filled_by_their_walls() {
    let frustum = |h: f64, r0: f64, r1: f64| PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    let below = lower(60.0);
    // radius 5.5 at the bottom face, 9.5 at the top
    let sunk = upper(0.0, vec![turned(5.0, -1.0, 10.0, T + 1.0)]);
    close(volume(&weld(&sunk, &below, IN, X, PlugStyle::default()).unwrap()), frustum(T, 5.5, 9.5));
    let half = PlugStyle { fill: PlugFill::Partial { depth: 4.0 }, ..PlugStyle::default() };
    close(volume(&weld(&sunk, &below, IN, X, half).unwrap()), frustum(4.0, 5.5, 7.5));
    // r 6 through, r 10 from z 5 up
    let bored = upper(0.0, vec![round_hole(), turned(10.0, 5.0, 10.0, T + 1.0)]);
    close(volume(&weld(&bored, &below, [0.0, 0.0, 2.0], X, PlugStyle::default()).unwrap()), PI * (36.0 * 5.0 + 100.0 * 3.0));
}

#[test]
fn convex_and_concave_faces_add_and_take_the_dome() {
    let h = 1.5;
    let cap = PI * h * (3.0 * 36.0 + h * h) / 6.0;
    let area = 28.0 * 12.0 + ROUND;
    let cases = [
        (false, PlugStyle { face: PlugFace::Convex { height: h, shape: None }, ..PlugStyle::default() }, ROUND * T + cap),
        (false, PlugStyle { face: PlugFace::Convex { height: h, shape: Some(DomeShape::Spherical) }, ..PlugStyle::default() }, ROUND * T + cap),
        (false, PlugStyle { face: PlugFace::Concave { depth: h, shape: None }, ..PlugStyle::default() }, ROUND * T - cap),
        (
            false,
            PlugStyle { face: PlugFace::Concave { depth: h, shape: Some(DomeShape::Elliptical) }, ..PlugStyle::default() },
            ROUND * T - 2.0 / 3.0 * ROUND * h,
        ),
        (true, PlugStyle { face: PlugFace::Convex { height: h, shape: None }, ..PlugStyle::default() }, area * T + 2.0 / 3.0 * area * h),
        (
            true,
            PlugStyle { face: PlugFace::Convex { height: h, shape: Some(DomeShape::Elliptical) }, ..PlugStyle::default() },
            area * T + 2.0 / 3.0 * area * h,
        ),
    ];
    std::thread::scope(|sc| {
        let handles: Vec<_> = cases
            .into_iter()
            .map(|(is_slot, style, want)| {
                sc.spawn(move || {
                    let top = if is_slot { upper(0.0, vec![stadium(40.0, 12.0)]) } else { upper(0.0, vec![round_hole()]) };
                    let below = lower(60.0);
                    close(volume(&weld(&top, &below, IN, X, style).unwrap()), want);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// B24-1: a round hole takes the ball's cap whichever way its plate faces, and where its rim is two half
/// circles, which the kernel's dome reads as no circle. By hand: r 8 through 8 is 1608.495, the cap 2
/// high π 2 (3 · 64 + 4) / 6 = 205.251.
#[test]
fn a_round_hole_takes_a_ball_s_cap_whichever_way_the_plate_faces_w426() {
    let h = 2.0;
    let faces = [PlugFace::Convex { height: h, shape: None }, PlugFace::Concave { depth: h, shape: None }];
    let cap = |r: f64| PI * h * (3.0 * r * r + h * h) / 6.0;
    let round = |p: [f64; 3], way: [f64; 3], r: f64| solidcraft_kernel::cylinder(p.into(), way.into(), r, 20.0).unwrap();
    for x in [0.0, 160.0, 1810.0] {
        for (way, from) in [([1.0, 0.0, 0.0], x - 1.0), ([-1.0, 0.0, 0.0], x + 9.0)] {
            let top = cut(cuboid([x, 0.0, 0.0], [x + 8.0, 80.0, 60.0]), round([from, 40.0, 30.0], way, 8.0));
            let below = if way[0] > 0.0 { [x - 10.0, x] } else { [x + 8.0, x + 18.0] };
            let below = cuboid([below[0], 0.0, 0.0], [below[1], 80.0, 60.0]);
            for (face, sign) in faces.into_iter().zip([1.0, -1.0]) {
                let p = weld(&top, &below, [x + 4.0, 40.0, 30.0], [0.0, 1.0, 0.0], PlugStyle { face, ..PlugStyle::default() }).unwrap();
                close(volume(&p), PI * 64.0 * 8.0 + sign * cap(8.0));
            }
        }
    }
    // the same circle as two edges, each half a turn
    let half = |start: f64| Curve::Arc { center: [0.0, 0.0, -1.0], axis: UP, reference: X, radius: 6.0, start, end: start + PI };
    let (top, below) = (upper(0.0, vec![prism(&[half(0.0), half(PI)], T + 2.0)]), lower(60.0));
    for (face, sign) in faces.into_iter().zip([1.0, -1.0]) {
        close(volume(&weld(&top, &below, IN, X, PlugStyle { face, ..PlugStyle::default() }).unwrap()), ROUND * T + sign * cap(6.0));
    }
}

/// B24-2: a square sleeve on a square tube flush with its end, and one that runs past both ends: the
/// sleeve's end is a face with the bore in it, no reason to refuse the hole in its wall. By hand:
/// π 49 · 4 = 615.752.
#[test]
fn a_hole_in_a_sleeve_s_wall_is_filled_wherever_the_tube_in_it_ends_w426() {
    let sleeve = cut(cuboid([0.0, 0.0, 0.0], [60.0, 50.0, 50.0]), cuboid([-1.0, 4.0, 4.0], [61.0, 46.0, 46.0]));
    let sleeve = cut(sleeve, solidcraft_kernel::cylinder([30.0, 25.0, 40.0].into(), UP.into(), 7.0, 20.0).unwrap());
    for [from, to] in [[0.0, 60.0], [-20.0, 100.0], [5.0, 55.0]] {
        let tube = cut(cuboid([from, 4.0, 4.0], [to, 46.0, 46.0]), cuboid([from - 1.0, 8.0, 8.0], [to + 1.0, 42.0, 42.0]));
        let p = weld(&sleeve, &tube, [30.0, 25.0, 48.0], X, PlugStyle::default()).unwrap_or_else(|e| panic!("tube {from} to {to}: {e}"));
        close(volume(&p), PI * 49.0 * 4.0);
        assert_eq!(p.gap, None);
    }
}

/// B24-9: a round sleeve on a tube, a hole r 6 through its wall (r 20 to 24): the plug's ends run on in
/// the sleeve's own faces. By hand: the integral over the hole's circle of √(24² − y²) − √(20² − y²) is
/// 456.75616. A tube that ends under the hole is told, and a bar standing in the hole is no part below.
#[test]
fn a_hole_in_a_round_sleeve_is_filled_to_the_sleeve_s_own_faces_w426() {
    let rod = |x: f64, r: f64, l: f64| solidcraft_kernel::cylinder([x, 0.0, 0.0].into(), X.into(), r, l).unwrap();
    let up = |z: f64, r: f64, l: f64| solidcraft_kernel::cylinder([30.0, 0.0, z].into(), UP.into(), r, l).unwrap();
    let sleeve = cut(cut(rod(0.0, 24.0, 60.0), rod(-1.0, 20.0, 62.0)), up(10.0, 6.0, 30.0));
    let tube = |to: f64| cut(rod(-20.0, 20.0, to + 20.0), rod(-21.0, 16.0, to + 22.0));
    let (at, whole) = ([30.0, 0.0, 22.0], tube(80.0));
    let hole = wall(&sleeve, at, X);
    let p = plug_weld(&sleeve, &whole, hole, &PlugStyle::default()).unwrap();
    close(volume(&p), 456.756_157);
    assert_eq!(p.gap, None);
    let (mouth, way) = mouth_among(&sleeve, &whole, &[], hole).unwrap();
    assert!((mouth[2] - 24.0).abs() < 0.2 && mouth[1].abs() < 1e-3 && (mouth[0] - 30.0).abs() < 1e-3 && way[2] > 0.999, "{mouth:?} {way:?}");
    assert!(matches!(plug_weld(&sleeve, &tube(33.0), hole, &PlugStyle::default()), Err(PlugRefusal::FloorShort { .. })));
    let convex = PlugStyle { face: PlugFace::Convex { height: 1.0, shape: None }, ..PlugStyle::default() };
    assert!(matches!(plug_weld(&sleeve, &whole, hole, &convex), Err(PlugRefusal::CurvedPlate)));
    assert!(plug_holes(&sleeve, &up(0.0, 5.9, 40.0)).unwrap().is_empty(), "a bar standing in the hole");
}

#[test]
fn an_l_shaped_slot_fills_flush_but_takes_no_dome() {
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], -1.0], end: [b[0], b[1], -1.0] };
    let pts = [[0.0, 0.0], [20.0, 0.0], [20.0, 6.0], [6.0, 6.0], [6.0, 20.0], [0.0, 20.0]];
    let outline: Vec<Curve> = (0..6).map(|i| l(pts[i], pts[(i + 1) % 6])).collect();
    let (top, below) = (upper(0.0, vec![prism(&outline, T + 2.0)]), lower(60.0));
    let at = [3.0, 3.0, 4.0];
    close(volume(&weld(&top, &below, at, X, PlugStyle::default()).unwrap()), (20.0 * 6.0 + 6.0 * 14.0) * T);
    let convex = PlugStyle { face: PlugFace::Convex { height: PROPOSED_CROWN, shape: None }, ..PlugStyle::default() };
    assert!(matches!(weld(&top, &below, at, X, convex), Err(PlugRefusal::Dome(DomeRefusal::NotStar))));
}

#[test]
fn a_gap_below_is_named_and_left_open() {
    let (top, below) = (upper(0.5, vec![turned(6.0, -1.0, 6.0, T + 2.0)]), lower(60.0));
    let p = weld(&top, &below, IN, X, PlugStyle::default()).unwrap();
    close(volume(&p), ROUND * T);
    close(p.gap.unwrap(), 0.5);
}

#[test]
fn a_floor_that_does_not_reach_under_the_whole_hole_is_refused() {
    let top = upper(0.0, vec![stadium(40.0, 12.0)]);
    // the part below ends at x = 10, the slot runs to x = 20
    assert!(matches!(weld(&top, &lower(40.0), IN, X, PlugStyle::default()), Err(PlugRefusal::FloorShort { .. })));
    // a hole of radius 3 in the part below, under a plug of radius 6
    let holed = cut(lower(60.0), turned(3.0, -6.0, 3.0, 1.0));
    let plug = upper(0.0, vec![round_hole()]);
    assert!(matches!(weld(&plug, &holed, IN, X, PlugStyle::default()), Err(PlugRefusal::FloorShort { .. })));
}

/// W130: the same two short floors, welded over as far as they reach.
#[test]
fn a_short_floor_is_welded_over_as_far_as_it_reaches() {
    let on_floor = |top: &Body, below: &Body, style: PlugStyle| plug_on_floor(top, below, &[], wall(top, IN, X), &style).unwrap();
    // the slot runs from x = -20 to 20 with round ends of radius 6, the floor to x = 10: the left
    // half disc and the 24 x 12 between x = -14 and 10
    let area = PI * 36.0 / 2.0 + 24.0 * 12.0;
    let (slot, short) = (upper(0.0, vec![stadium(40.0, 12.0)]), lower(40.0));
    let p = on_floor(&slot, &short, PlugStyle::default());
    close(volume(&p), area * T);
    assert_eq!(p.gap, None);
    let half = PlugStyle { fill: PlugFill::Partial { depth: 4.0 }, ..PlugStyle::default() };
    close(volume(&on_floor(&slot, &short, half)), area * 4.0);
    // a hole of radius 3 in the floor under a plug of radius 6: the ring between them
    let holed = cut(lower(60.0), turned(3.0, -6.0, 3.0, 1.0));
    close(volume(&on_floor(&upper(0.0, vec![round_hole()]), &holed, PlugStyle::default())), PI * (36.0 - 9.0) * T);
}

/// W135: a through hole with nothing under it is filled shut, its crown on the side clicked; a pin
/// in it, flush with both ends, is filled round.
#[test]
fn a_hole_with_no_part_under_it_is_filled_shut() {
    let top = upper(0.0, vec![round_hole()]);
    assert_eq!(through_holes(&top).unwrap().len(), 1, "the hole once, not once from each end");
    let hole = wall(&top, IN, X);
    let shut = |others: &[&Body], from: [f64; 3], style: PlugStyle| {
        let body = shut_weld(&top, others, hole, Some(from), &style).unwrap();
        Plug { body, gap: None, tilt: 0.0 }
    };
    close(volume(&shut(&[], IN, PlugStyle::default())), ROUND * T);
    let h = 1.5;
    let convex = PlugStyle { face: PlugFace::Convex { height: h, shape: None }, ..PlugStyle::default() };
    for (clicked, crowned, flat) in [(T, T + 1.0, -1.0), (0.0, -1.0, T + 1.0)] {
        let p = shut(&[], [20.0, 20.0, clicked], convex);
        close(volume(&p), ROUND * T + PI * h * (3.0 * 36.0 + h * h) / 6.0);
        assert_eq!(p.body.classify_point(v3([0.0, 0.0, crowned])).unwrap(), PointClass::Inside, "clicked at z {clicked}");
        assert_eq!(p.body.classify_point(v3([0.0, 0.0, flat])).unwrap(), PointClass::Outside, "clicked at z {clicked}");
    }
    let pin = turned(3.0, 0.0, 3.0, T);
    close(volume(&shut(&[&pin], IN, PlugStyle::default())), PI * (36.0 - 9.0) * T);
}

/// W135, W562: a hole r 6 through a round tube's wall, r 20 to 24, with nothing under it is filled to the tube's own
/// faces, 456.75616 mm3 as over a tube inside it, its mouth on the side clicked; with a bar standing in it, refused as
/// before. The bore of a tube coped to a cylinder r 40 at one end ends on a curved face, and is no such hole.
#[test]
fn a_hole_in_a_round_tube_is_filled_shut_but_not_round_a_bar_nor_is_its_bore_w562() {
    let rod = |x: f64, r: f64, l: f64| solidcraft_kernel::cylinder([x, 0.0, 0.0].into(), X.into(), r, l).unwrap();
    let up = |x: f64, z: f64, r: f64, l: f64| solidcraft_kernel::cylinder([x, 0.0, z].into(), UP.into(), r, l).unwrap();
    let plain = cut(rod(0.0, 24.0, 60.0), rod(-1.0, 20.0, 62.0));
    let tube = cut(plain.clone(), up(30.0, 10.0, 6.0, 30.0));
    let hole = wall(&tube, [30.0, 0.0, 22.0], X);
    assert_eq!(curved_shut_holes(&tube).unwrap().len(), 1, "the hole once");
    for (z, mouth) in [(24.0, 24.0), (20.0, 19.08)] {
        let from = Some([30.0, 0.0, z]);
        let body = shut_weld(&tube, &[], hole, from, &PlugStyle::default()).unwrap();
        close(volume(&Plug { body, gap: None, tilt: 0.0 }), 456.756_157);
        let (at, way) = shut_mouth(&tube, hole, from).unwrap();
        assert!((at[2] - mouth).abs() < 0.2 && (way[2] > 0.999) == (z > 22.0), "clicked at z {z}: {at:?} {way:?}");
    }
    assert!(shut_weld(&tube, &[&up(30.0, 0.0, 5.9, 40.0)], hole, None, &PlugStyle::default()).is_err(), "a bar in it");
    let convex = PlugStyle { face: PlugFace::Convex { height: 1.0, shape: None }, ..PlugStyle::default() };
    assert_eq!(shut_weld(&tube, &[], hole, None, &convex).unwrap_err(), PlugRefusal::CurvedPlate);
    let coped = cut(plain, up(90.0, -50.0, 40.0, 100.0));
    assert!(curved_shut_holes(&coped).unwrap().is_empty(), "a tube's bore");
}

#[test]
fn a_slot_open_at_the_part_s_edge_and_depths_past_the_top_are_refused() {
    let open = upper(0.0, vec![cuboid([10.0, -5.0, -1.0], [40.0, 5.0, T + 1.0])]);
    let below = lower(60.0);
    assert!(matches!(weld(&open, &below, [20.0, 0.0, 4.0], [0.0, 1.0, 0.0], PlugStyle::default()), Err(PlugRefusal::NotAHole { .. })));
    let top = upper(0.0, vec![round_hole()]);
    let deep = PlugStyle { fill: PlugFill::Partial { depth: T }, ..PlugStyle::default() };
    assert_eq!(weld(&top, &below, IN, X, deep).unwrap_err(), PlugRefusal::TooDeep { max: T });
    let dish = PlugStyle { face: PlugFace::Concave { depth: T, shape: None }, ..PlugStyle::default() };
    assert!(matches!(weld(&top, &below, IN, X, dish), Err(PlugRefusal::TooDeep { .. })));
    let bad = PlugStyle { fill: PlugFill::Partial { depth: f64::NAN }, ..PlugStyle::default() };
    assert!(matches!(weld(&top, &below, IN, X, bad), Err(PlugRefusal::Invalid(_))));
}

/// Turned about z through the profile points `(r, z)`, in order, closed back to the first.
fn turned_profile(points: &[[f64; 2]]) -> Body {
    let n = points.len();
    let line = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], 0.0, a[1]], end: [b[0], 0.0, b[1]] };
    let profile: Vec<Curve> = (0..n).map(|i| line(points[i], points[(i + 1) % n])).collect();
    profiles::revolve_curves(&profile, [0.0; 3], UP, TAU, true, None).unwrap()
}

#[test]
fn a_part_with_chamfered_outer_edges_still_has_its_top() {
    // a round plate, its top edge chamfered: the top face touches the chamfer, not the side
    let disc = turned_profile(&[[0.0, 0.0], [30.0, 0.0], [30.0, 6.0], [28.0, 8.0], [0.0, 8.0]]);
    let top = cut(disc, round_hole());
    close(volume(&weld(&top, &lower(60.0), IN, X, PlugStyle::default()).unwrap()), ROUND * T);
}

#[test]
fn a_partial_fill_is_cut_where_the_hole_widens_past_the_part_s_bottom() {
    // the part widens from radius 10 to 30, its hole from 2 to 18: at depth 2 the cut must reach
    // past radius 10 (CodeRabbit's case on #22646)
    let frustum = |h: f64, r0: f64, r1: f64| PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    let part = turned_profile(&[[0.0, 0.0], [10.0, 0.0], [30.0, T], [0.0, T]]);
    let top = cut(part, turned(1.0, -0.5, 19.0, T + 0.5));
    let below = lower(60.0);
    let at = [0.0, 0.0, 1.0];
    close(volume(&weld(&top, &below, at, X, PlugStyle::default()).unwrap()), frustum(T, 2.0, 18.0));
    let two = PlugStyle { fill: PlugFill::Partial { depth: 2.0 }, ..PlugStyle::default() };
    close(volume(&weld(&top, &below, at, X, two).unwrap()), frustum(2.0, 2.0, 6.0));
}

#[test]
fn a_counterbore_from_below_is_filled_from_the_faying_face() {
    // r 6 through, r 10 from the bottom up to z 3: the counterbore's ceiling faces down with a hole
    // in it, but the weld stands on the plate's bottom face (brett19 on #22646)
    let top = upper(0.0, vec![round_hole(), turned(10.0, -1.0, 10.0, 3.0)]);
    let below = lower(60.0);
    let full = PI * (100.0 * 3.0 + 36.0 * 5.0);
    // picked on the through hole, on the counterbore's wall and on its ceiling (a step)
    for (at, dir) in [([0.0, 0.0, 6.0], X), ([0.0, 0.0, 1.5], X), ([8.0, 0.0, 1.5], UP)] {
        let p = weld(&top, &below, at, dir, PlugStyle::default()).unwrap();
        close(volume(&p), full);
        assert_eq!(p.gap, None);
    }
    let two = PlugStyle { fill: PlugFill::Partial { depth: 2.0 }, ..PlugStyle::default() };
    close(volume(&weld(&top, &below, IN, X, two).unwrap()), PI * 100.0 * 2.0);
    let five = PlugStyle { fill: PlugFill::Partial { depth: 5.0 }, ..PlugStyle::default() };
    close(volume(&weld(&top, &below, IN, X, five).unwrap()), PI * (100.0 * 3.0 + 36.0 * 2.0));
    let h = 1.5;
    let convex = PlugStyle { face: PlugFace::Convex { height: h, shape: None }, ..PlugStyle::default() };
    close(volume(&weld(&top, &below, IN, X, convex).unwrap()), full + PI * h * (3.0 * 36.0 + h * h) / 6.0);
}

#[test]
fn the_part_s_top_face_picked_names_no_hole() {
    let (top, below) = (upper(0.0, vec![round_hole()]), lower(60.0));
    let picked = weld(&top, &below, [20.0, 20.0, T + 1.0], [0.0, 0.0, -1.0], PlugStyle::default());
    assert!(matches!(picked, Err(PlugRefusal::NotAHole { .. })), "{picked:?}");
}

#[test]
fn a_blind_hole_from_below_has_no_top() {
    let (top, below) = (upper(0.0, vec![turned(6.0, -1.0, 6.0, 4.0)]), lower(60.0));
    assert_eq!(weld(&top, &below, [0.0, 0.0, 2.0], X, PlugStyle::default()).unwrap_err(), PlugRefusal::NoTopFace);
}

#[test]
fn a_floor_that_is_not_flat_is_refused() {
    // the part below is a shallow cone, its apex under the hole's middle
    let cone = turned_profile(&[[0.0, -5.0], [30.0, -5.0], [30.0, -1.0], [0.0, 0.0]]);
    let top = upper(0.0, vec![round_hole()]);
    assert!(matches!(weld(&top, &cone, IN, X, PlugStyle::default()), Err(PlugRefusal::FloorNotFlat { .. })));
}

/// W515: round a pin r 10 in a square hole of 22 the gap is 1 at the sides and 11 root 2 - 10 = 5.56 at the corners:
/// a convex face goes by the 1, so it is at most 0.5 high. By the 5.56 it stood as a step against the sides.
#[test]
fn a_face_round_a_pin_in_a_square_hole_goes_by_the_narrowest_gap_w515() {
    let plate = cut(cuboid([-50.0, -45.0, 34.0], [50.0, 45.0, 40.0]), cuboid([-11.0, -11.0, 33.0], [11.0, 11.0, 41.0]));
    let pin = solidcraft_kernel::cylinder([0.0; 3].into(), [0.0, 0.0, 1.0].into(), 10.0, 40.0).unwrap();
    let style = PlugStyle { face: PlugFace::Convex { height: 2.7, shape: None }, ..PlugStyle::default() };
    let high = weld(&plate, &pin, [0.0, 0.0, 37.0], [0.0, -1.0, 0.0], style);
    assert!(matches!(high, Err(PlugRefusal::CrownTooHigh { fits }) if (fits - 0.5).abs() < 1e-6), "{high:?}");
}

#[test]
fn parts_that_overlap_under_the_hole_are_refused() {
    // the part below reaches 0.5 into the top part: the line down starts inside it and meets its
    // bottom face, which faces down (brett19 on #22646: once read as a 4.5 gap)
    let raised = cuboid([-30.0, -30.0, -4.5], [30.0, 30.0, 0.5]);
    let top = upper(0.0, vec![round_hole()]);
    assert!(matches!(weld(&top, &raised, IN, X, PlugStyle::default()), Err(PlugRefusal::PartsOverlap { .. })));
}

/// B7-7: a sheet 2 thick and 60 wide, one tab 20 wide of it up through a slot 0.2 clear in a 3 mm plate,
/// its shoulders against the plate: filled round as a tab without shoulders is, the slot's 20.4 x 2.4 less
/// the tab's 20 x 2 (8.96 mm2) by 3, flush, 5 proud or standing farther out of the top than below; 1 short,
/// 1 mm over the tab as well. It was refused as a floor that does not reach under the whole hole.
#[test]
fn a_tab_with_shoulders_is_filled_round_as_one_without_w419() {
    let plate = cut(cuboid([-50.0, -40.0, 0.0], [50.0, 40.0, 3.0]), cuboid([-10.2, -1.2, -1.0], [10.2, 1.2, 4.0]));
    for (below, top, want) in [(-30.0, 3.0, 26.88), (-30.0, 8.0, 26.88), (-3.0, 13.0, 26.88), (-30.0, 2.0, 26.88 + 40.0)] {
        let sheet = cuboid([-30.0, -1.0, below], [30.0, 1.0, 0.0]);
        let tab = solidcraft_kernel::boolean(&sheet, &cuboid([-10.0, -1.0, -1.0], [10.0, 1.0, top]), BoolOp::Union).unwrap().unwrap();
        let holes = plug_holes(&plate, &tab).unwrap();
        assert!(holes.len() == 1 && holes[0].standing, "the slot once, to z {top}: {holes:?}");
        let got = weld(&plate, &tab, [0.0, 0.0, 2.5], [0.0, -1.0, 0.0], PlugStyle::default()).unwrap();
        assert_eq!(got.gap, None);
        close(volume(&got), want);
    }
}

/// W521: the gap round a part in a hole is read from the room round the part. A post 20 x 20 in a hole 24 x 24 up
/// to 6 of the plate's 10 and 34 x 34 over that, another hole 1 mm beside it: 24^2 x 6 + 34^2 x 4 - 20^2 x 10
/// = 4080 mm3, one body, whichever wall is picked. In a notch open at the plate's side it stands in no hole.
#[test]
fn a_post_in_a_stepped_hole_is_filled_round_and_in_an_open_notch_is_not_w521() {
    let plate = || cuboid([-50.0, -40.0, 0.0], [50.0, 40.0, 10.0]);
    let post = cuboid([-10.0, -10.0, -20.0], [10.0, 10.0, 10.0]);
    let stepped = cut(cut(plate(), cuboid([-12.0, -12.0, -1.0], [12.0, 12.0, 7.0])), cuboid([-17.0, -17.0, 6.0], [17.0, 17.0, 11.0]));
    let stepped = cut(stepped, cuboid([18.0, -12.0, -1.0], [30.0, 12.0, 11.0]));
    let holes = plug_holes(&stepped, &post).unwrap();
    assert!(holes.len() == 1 && holes[0].standing, "the post's hole alone: {holes:?}");
    for z in [3.0, 8.0] {
        let got = weld(&stepped, &post, [11.0, 0.0, z], X, PlugStyle::default()).unwrap();
        close(volume(&got), 4080.0);
        assert_eq!(got.body.lumps().unwrap().len(), 1, "one body round the post, picked at {z}");
    }
    let notched = cut(plate(), cuboid([-12.0, -12.0, -1.0], [60.0, 12.0, 11.0]));
    assert!(plug_holes(&notched, &post).unwrap().is_empty(), "open at the side");
}

/// W521: a tab 20 x 6 pressed 0.02 into one side of its slot 20.6 x 6.6 in a plate 10 thick is found from every
/// side: 20.6 x 6.6 x 10 less the 20 x 5.98 x 10 of it in the slot, 163.6 mm3.
#[test]
fn a_tab_pressed_a_hair_into_one_wall_is_filled_round_w521() {
    let plate = cut(cuboid([-50.0, -40.0, 0.0], [50.0, 40.0, 10.0]), cuboid([-10.3, -3.3, -1.0], [10.3, 3.3, 11.0]));
    for side in [0.32, -0.32] {
        let tab = cuboid([-10.0, side - 3.0, -20.0], [10.0, side + 3.0, 10.0]);
        let holes = plug_holes(&plate, &tab).unwrap();
        assert!(holes.len() == 1 && holes[0].standing, "{side}: {holes:?}");
        let body = plug_weld(&plate, &tab, holes[0].faces[0], &PlugStyle::default()).unwrap().body;
        close(body.volume_at(1e-9).unwrap(), 163.6);
    }
}

/// W521: a post on the floor of a tray, beside a drain hole in it, stands in no hole: the room round it is the
/// tray, and none of the post is over the drain.
#[test]
fn a_post_beside_a_drain_in_a_tray_stands_in_no_hole_w521() {
    let tray = cut(cuboid([0.0, 0.0, 0.0], [200.0, 200.0, 50.0]), cuboid([5.0, 5.0, 5.0], [195.0, 195.0, 51.0]));
    let tray = cut(tray, cuboid([50.0, 50.0, -1.0], [70.0, 70.0, 6.0]));
    let post = cuboid([10.0, 100.0, 5.0], [50.0, 140.0, 30.0]);
    let holes = plug_holes(&tray, &post).unwrap();
    assert!(holes.is_empty(), "{holes:?}");
}

/// W521: a pipe r 10, its bore r 8, in a hole r 12 through 10 of plate, flush with it or ending 4 under its top: the
/// ring round it, pi (144 - 100) x 10, and over the lower one's end pi (100 - 64) x 4 more; the bore stays open.
#[test]
fn a_pipe_in_a_hole_is_filled_round_and_its_bore_left_open_w521() {
    let round = |r: f64, z: [f64; 2]| solidcraft_kernel::cylinder([0.0, 0.0, z[0]].into(), UP.into(), r, z[1] - z[0]).unwrap();
    let plate = cut(cuboid([-50.0, -40.0, 0.0], [50.0, 40.0, 10.0]), round(12.0, [-1.0, 11.0]));
    for (top, want) in [(10.0, PI * 440.0), (6.0, PI * 584.0)] {
        let pipe = cut(round(10.0, [-20.0, top]), round(8.0, [-21.0, top + 1.0]));
        let got = weld(&plate, &pipe, [0.0, 0.0, 9.0], X, PlugStyle::default()).unwrap();
        close(volume(&got), want);
        assert_eq!(got.body.classify_point(v3([0.0, 0.0, 9.0])).unwrap(), PointClass::Outside, "over the bore, the pipe up to {top}");
    }
}

/// W521: a loose post on the base, or hung in the hole from above, is left out of what fills a plate's hole over that base,
/// whichever way the fill is asked: 576 mm2 6 deep from below, less the post's 100 mm2 from z 4 up, 3256 mm3; over a base
/// that ends at x = 10 the 30 x 10 there of a slot 40 x 10, 10 deep, less a post 4 x 4 x 6, 2904. A round sleeve's hole over
/// a tube with a pin loose in it is refused, and filled as before with the pin elsewhere, 456.756 mm3.
#[test]
fn a_loose_post_over_a_floor_is_left_out_of_the_fill_w521() {
    let base = |to: f64| cuboid([-50.0, -40.0, -5.0], [to, 40.0, 0.0]);
    let hung = bar([10.0; 2], [0.0; 2], [4.0, 40.0]);
    let plate = slab(10.0, vec![opening([24.0; 2], [0.0; 2])]);
    let deep = PlugStyle { fill: PlugFill::Partial { depth: 6.0 }, ..PlugStyle::default() };
    let got = plug_among(&plate, &base(50.0), &[&hung], wall(&plate, [11.0, 11.0, 5.0], X), &deep).unwrap();
    close(volume(&got), 3256.0);
    let b = got.body.exact_bounds().unwrap();
    assert!(b.min.z.abs() < 1e-6 && (b.max.z - 6.0).abs() < 1e-6, "from below: {b:?}");

    let (slotted, short) = (slab(10.0, vec![opening([40.0, 10.0], [0.0; 2])]), base(10.0));
    let post = bar([4.0; 2], [-10.0, 0.0], [0.0, 6.0]);
    let on = wall(&slotted, [0.0, 4.0, 5.0], X);
    let why = plug_among(&slotted, &short, &[&post], on, &PlugStyle::default()).unwrap_err();
    assert!(matches!(why, PlugRefusal::FloorShort { .. }), "{why:?}");
    close(volume(&plug_on_floor(&slotted, &short, &[&post], on, &PlugStyle::default()).unwrap()), 2904.0);

    let along = |x: f64, r: f64, l: f64| solidcraft_kernel::cylinder([x, 0.0, 0.0].into(), X.into(), r, l).unwrap();
    let sleeve = cut(cut(along(0.0, 24.0, 60.0), along(-1.0, 20.0, 62.0)), rod(6.0, [30.0, 0.0], [10.0, 40.0]));
    let tube = cut(along(-20.0, 20.0, 100.0), along(-21.0, 16.0, 102.0));
    let hole = wall(&sleeve, [30.0, 0.0, 22.0], X);
    let with = |x: f64| plug_among(&sleeve, &tube, &[&rod(2.0, [x, 0.0], [20.5, 26.0])], hole, &PlugStyle::default());
    assert_eq!(with(30.0).unwrap_err(), PlugRefusal::Held);
    close(volume(&with(90.0).unwrap()), 456.756_157);
}

/// W521: what the kernel could not read of a part near a hole counts for that hole only where the part holds room of it. A
/// fill 10 x 10 x 10: a part that touches it, or lies beside it, leaves it as it is; one 2 in is told with what was not read,
/// or as standing there where nothing failed.
#[test]
fn a_part_not_read_counts_only_in_the_hole_it_is_in_w521() {
    let fill = || cuboid([0.0; 3], [10.0; 3]);
    let (off, beside, within) =
        (cuboid([15.0, 0.0, 0.0], [20.0, 10.0, 10.0]), cuboid([10.0, 0.0, 0.0], [20.0, 10.0, 10.0]), cuboid([8.0, 2.0, 0.0], [20.0, 6.0, 10.0]));
    let unread = || Some(PlugRefusal::NoTopFace);
    close(empty(fill(), &[&off, &beside], unread(), 1e-5).unwrap().volume_at(1e-9).unwrap(), 1000.0);
    assert_eq!(empty(fill(), &[&off, &within], unread(), 1e-5).unwrap_err(), PlugRefusal::NoTopFace);
    assert_eq!(empty(fill(), &[&within], None, 1e-5).unwrap_err(), PlugRefusal::Held);
}

/// W637: a part the kernel fails to read is told where it stands in the hole picked, on the way there too, not only by
/// [`empty`]: a post r 5, 6 high, loose on the base in one of two holes 24 x 24 through 10, or one body with that base.
/// The other hole is filled over the base, 5760 mm3; read right, the post's own 5760 - 25 pi x 6.
#[test]
fn a_read_that_fails_refuses_the_hole_picked_alone_w637() {
    let plate = slab(10.0, vec![opening([24.0; 2], [-25.0, 0.0]), opening([24.0; 2], [25.0, 0.0])]);
    let base = cuboid([-50.0, -40.0, -5.0], [50.0, 40.0, 0.0]);
    let post = rod(5.0, [-25.0, 0.0], [0.0, 6.0]);
    let by = |x: f64| plug_among(&plate, &base, &[&post], wall(&plate, [x, 10.0, 5.0], X), &PlugStyle::default());
    FAILS.set(Some(post.face_count()));
    let (held, free) = (by(-25.0), by(25.0));
    FAILS.set(None);
    assert_eq!(held.unwrap_err(), PlugRefusal::NoTopFace);
    close(volume(&free.unwrap()), 5760.0);
    close(volume(&by(-25.0).unwrap()), 5760.0 - PI * 150.0);

    let column = join(&base, &rod(5.0, [-25.0, 0.0], [-1.0, 6.0]));
    let by = || weld(&plate, &column, [-25.0, 10.0, 5.0], X, PlugStyle::default());
    FAILS.set(Some(column.face_count()));
    let held = by();
    FAILS.set(None);
    assert_eq!(held.unwrap_err(), PlugRefusal::NoTopFace);
    close(volume(&by().unwrap()), 5760.0 - PI * 150.0);
}

/// W637: a plate 10 thick with five holes r 6 and a bolt r 5 in four of them: the plug in the empty one, 360 pi mm3, reads
/// none of the bolts, and one round a bolt, (36 - 25) x 10 pi, that bolt alone.
#[test]
fn a_plug_reads_no_part_in_another_hole_w637() {
    let at = [-40.0, -20.0, 0.0, 20.0, 40.0];
    let plate = slab(10.0, at.iter().map(|&x| rod(6.0, [x, 0.0], [-1.0, 11.0])).collect());
    let bolts: Vec<Body> = at.iter().filter(|x| **x != 0.0).map(|&x| rod(5.0, [x, 0.0], [0.0, 10.0])).collect();
    let others: Vec<&Body> = bolts.iter().collect();
    // (0.5 under the plate: its box touches nothing)
    let base = cuboid([-50.0, -40.0, -5.5], [50.0, 40.0, -0.5]);
    for (x, reads, want) in [(0.0, 0, PI * 360.0), (20.0, 1, PI * 110.0)] {
        READS.set(0);
        // (just off the hole's wall: a bolt stands in its middle)
        let hole = wall(&plate, [x + 5.5, 0.0, 5.0], X);
        let got = plug_among(&plate, &base, &others, hole, &PlugStyle::default()).unwrap();
        assert_eq!(READS.get(), reads, "parts read for the hole at {x}");
        close(volume(&got), want);
    }
}

/// W637: a point inside a face that is small in the plane it was cut from: a tab 20 x 6 cut out of a long one by a slab 380
/// wide, whose faces the kernel finds no point in at all.
#[test]
fn a_small_face_cut_from_a_large_one_gives_a_point_inside_it_w637() {
    let slab = block([0.0; 3], UP, 190.0, 10.0).unwrap();
    let tab = solidcraft_kernel::boolean(&slab, &bar([20.0, 6.0], [0.0; 2], [-20.0, 30.0]), BoolOp::Intersect).unwrap().unwrap();
    for f in 0..tab.face_count() {
        let p = standing::inner_point(&tab, f).unwrap_or_else(|| panic!("face {f}: no point"));
        let edges = face_loops(&tab, f).concat();
        let to = |faces: &[usize], edges: &[usize]| tab.closest_to_point(faces, edges, p).unwrap().unwrap().distance;
        assert!(to(&[f], &[]) < 1e-6 && to(&[], &edges) > 1e-3, "face {f}: {p:?}");
    }
}

/// W637: asked for all its holes, a plate does not list one as empty that a part stands in where that part cannot be read.
#[test]
fn a_hole_with_a_part_not_read_in_it_is_not_listed_as_empty_w637() {
    let plate = slab(10.0, vec![opening([24.0; 2], [-25.0, 0.0]), opening([24.0; 2], [25.0, 0.0])]);
    let column = join(&cuboid([-50.0, -40.0, -5.0], [50.0, 40.0, 0.0]), &rod(5.0, [-25.0, 0.0], [-1.0, 6.0]));
    let listed = || plug_holes(&plate, &column).unwrap().iter().map(|h| (h.standing, h.at[0] < 0.0)).collect::<Vec<_>>();
    FAILS.set(Some(column.face_count()));
    let missed = listed();
    FAILS.set(None);
    assert_eq!(missed, [(false, false)], "the empty one alone");
    assert_eq!(listed(), [(true, true), (false, false)]);
}

/// `a` and `b` as one body.
fn join(a: &Body, b: &Body) -> Body {
    solidcraft_kernel::boolean(a, b, BoolOp::Union).unwrap().unwrap()
}

/// W637: what of a part reaches up into a hole stands in it, whatever of that part lies under the hole's rim, and the
/// weld's top is the end its foot is not at. Through 10 of plate: a post 20 x 20 on its own base in 24 x 24, flush or 30
/// proud, 176 mm2 by 10; one only 4 high, 5760 - 1600; its base 30 below and the hole 26 x 26, 276 by 10; a tenon 16 x 16
/// with shoulders all round in 17 x 17, 33 by 10; a bolt r 5 with a head r 9 on the plate in r 5.5, 52.5 pi, its top
/// under the plate. Another hole 24 x 24 beside the post is filled over the base: 5760.
#[test]
fn what_of_a_part_reaches_into_a_hole_stands_there_w637() {
    let square = |x: f64| slab(10.0, vec![opening([x; 2], [0.0; 2])]);
    let on_base = |z: f64, x: f64, top: f64| join(&cuboid([-50.0, -40.0, z - 5.0], [50.0, 40.0, z]), &bar([20.0; 2], [x, 0.0], [z - 1.0, top]));
    let (z, over, under) = ([0.0, 10.0], Some([0.0, 0.0, 10.0]), Some([0.0; 3]));
    let mut cases = crate::weld_motion_tests::Cases::default();
    cases.case("flush", || welded_round(&square(24.0), &on_base(0.0, 0.0, 10.0), 1760.0, 1, z, over));
    cases.case("30 proud", || welded_round(&square(24.0), &on_base(0.0, 0.0, 40.0), 1760.0, 1, z, over));
    cases.case("4 high", || welded_round(&square(24.0), &on_base(0.0, 0.0, 4.0), 4160.0, 1, z, over));
    cases.case("its base 30 below", || welded_round(&square(26.0), &on_base(-30.0, 0.0, 10.0), 2760.0, 1, z, over));
    cases.case("a tenon with shoulders all round", || {
        let tenon = join(&bar([20.0; 2], [0.0; 2], [-20.0, 0.0]), &bar([16.0; 2], [0.0; 2], [-1.0, 10.0]));
        welded_round(&square(17.0), &tenon, 330.0, 1, z, over);
    });
    cases.case("a bolt from above", || {
        let bolt = join(&rod(9.0, [0.0; 2], [10.0, 16.0]), &rod(5.0, [0.0; 2], [-20.0, 11.0]));
        welded_round(&slab(10.0, vec![rod(5.5, [0.0; 2], [-1.0, 11.0])]), &bolt, PI * 52.5, 1, z, under);
    });
    cases.case("the hole beside the post", || {
        let plate = slab(10.0, vec![opening([24.0; 2], [-25.0, 0.0]), opening([24.0; 2], [25.0, 0.0])]);
        let base = on_base(0.0, -25.0, 10.0);
        let standing: Vec<bool> = plug_holes(&plate, &base).unwrap().iter().map(|h| h.standing).collect();
        assert_eq!(standing, [true, false], "the post in one, the base under the other");
        close(volume(&weld(&plate, &base, [25.0, 0.0, 5.0], X, PlugStyle::default()).unwrap()), 5760.0);
        close(volume(&weld(&plate, &base, [-14.0, 0.0, 5.0], X, PlugStyle::default()).unwrap()), 1760.0);
    });
    cases.done();
}

/// A block from `lo` to `hi` as a mesh body of 12 triangles.
fn mesh_block(lo: [f64; 3], hi: [f64; 3]) -> Body {
    let corner = |i: usize| -> Vec3 { [0, 1, 2].map(|k: usize| if (i >> k) & 1 == 1 { hi[k] } else { lo[k] }).into() };
    let corners: Vec<Vec3> = (0..8).map(corner).collect();
    let triangles =
        [[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 7, 3], [2, 6, 7], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]];
    solidcraft_kernel::mesh_body(&corners, &triangles).unwrap()
}

/// W637: a mesh in a hole cannot be cut out of the fill, and nothing is filled through it, over a base or with none, a post
/// 10 x 10 inside the hole 24 x 24 or 40 long right through it. One in no hole, or lying on the plate over this one, 0.02
/// into it, keeps nothing from being filled: 24 x 24 x 10 = 5760 mm3.
#[test]
fn a_mesh_in_a_hole_is_not_filled_through_w637() {
    let plate = slab(10.0, vec![opening([24.0; 2], [0.0; 2])]);
    let base = cuboid([-50.0, -40.0, -5.0], [50.0, 40.0, 0.0]);
    let hole = wall(&plate, [0.0, 0.0, 5.0], X);
    for (what, lo, hi, held) in [
        ("on the base", [-5.0, -5.0, 0.0], [5.0, 5.0, 6.0], true),
        ("right through", [-5.0, -5.0, -20.0], [5.0, 5.0, 20.0], true),
        ("on the plate, over the hole", [-20.0, -20.0, 9.98], [20.0, 20.0, 15.0], false),
        ("beside it", [30.0, -5.0, -2.0], [40.0, 5.0, 20.0], false),
    ] {
        let mesh = mesh_block(lo, hi);
        let over = plug_among(&plate, &base, &[&mesh], hole, &PlugStyle::default()).map(|p| p.body);
        let shut = shut_weld(&plate, &[&mesh], hole, None, &PlugStyle::default());
        for (how, got) in [("over a base", over), ("shut", shut)] {
            match got {
                Err(why) => assert!(held && why == PlugRefusal::Held, "{what}, {how}: {why:?}"),
                Ok(body) => {
                    assert!(!held, "{what}, {how}: filled");
                    close(body.volume_at(1e-9).unwrap(), 5760.0);
                }
            }
        }
    }
}

/// W637: a stub on the tube under a round sleeve's hole r 6 is refused as a pin loose there is, 2 high in the middle or
/// right through beside it; past the sleeve it changes nothing, 456.756 mm3. So is a bar in a round tube's hole with no
/// part under it, told as standing there.
#[test]
fn a_stub_in_a_round_sleeve_s_hole_is_not_filled_through_w637() {
    let along = |x: f64, r: f64, l: f64| solidcraft_kernel::cylinder([x, 0.0, 0.0].into(), X.into(), r, l).unwrap();
    let sleeve = cut(cut(along(0.0, 24.0, 60.0), along(-1.0, 20.0, 62.0)), rod(6.0, [30.0, 0.0], [10.0, 40.0]));
    let tube = cut(along(-20.0, 20.0, 100.0), along(-21.0, 16.0, 102.0));
    let hole = wall(&sleeve, [30.0, 0.0, 22.0], X);
    let on = |stub: Body| plug_weld(&sleeve, &join(&tube, &stub), hole, &PlugStyle::default());
    assert_eq!(on(rod(3.0, [30.0, 0.0], [17.0, 22.0])).unwrap_err(), PlugRefusal::Held);
    assert_eq!(on(rod(2.0, [33.0, 0.0], [17.0, 40.0])).unwrap_err(), PlugRefusal::Held);
    close(volume(&on(rod(3.0, [70.0, 0.0], [17.0, 40.0])).unwrap()), 456.756_157);
    // a ball r 3 half sunk in the tube, its top 3 over it, with no edge under the hole's rim
    let ball = solidcraft_kernel::sphere([30.0, 0.0, 20.0].into(), 3.0).unwrap();
    assert_eq!(on(ball).unwrap_err(), PlugRefusal::Held);
    // a small one off the hole's middle, at (2.78, 1.12) from it, on the tube's skin there
    let small = solidcraft_kernel::sphere([32.78, 1.12, (400.0_f64 - 1.12 * 1.12).sqrt()].into(), 1.2).unwrap();
    assert_eq!(on(small).unwrap_err(), PlugRefusal::Held);
    let bar = rod(5.9, [30.0, 0.0], [0.0, 40.0]);
    assert_eq!(shut_weld(&sleeve, &[&bar], hole, None, &PlugStyle::default()).unwrap_err(), PlugRefusal::Held);
}

/// W637: a boss 40 round and 30 high, r 8 through it and r 14 from z 10 up, thin as it is, is filled over that step round a
/// post r 6: pi (64 x 10 + 196 x 20 - 36 x 30) = 3480 pi, by the wall under the step and by the one over it. A tray's drain
/// is filled up to its floor, (400 - 256) x 5 = 720, also with a flange 60 wide round the tray's bottom.
#[test]
fn a_counterbore_is_filled_over_its_step_and_a_tray_is_not_w637() {
    let boss = cut(cut(rod(20.0, [0.0; 2], [0.0, 30.0]), rod(8.0, [0.0; 2], [-1.0, 31.0])), rod(14.0, [0.0; 2], [10.0, 31.0]));
    let post = rod(6.0, [0.0; 2], [-20.0, 30.0]);
    let mut cases = crate::weld_motion_tests::Cases::default();
    cases.case("a thin boss", || welded_round(&boss, &post, PI * 3480.0, 1, [0.0, 30.0], Some([0.0, 0.0, 30.0])));
    for z in [5.0, 20.0] {
        cases.case(&format!("a thin boss, by its wall at {z}"), || {
            close(volume(&weld(&boss, &post, [7.0, 0.0, z], X, PlugStyle::default()).unwrap()), PI * 3480.0);
        });
    }
    let (block, floor) = (cuboid([0.0; 3], [200.0, 200.0, 50.0]), cuboid([-60.0, -60.0, 0.0], [260.0, 260.0, 5.0]));
    for (what, block) in [("a tray", block.clone()), ("a tray with a flange", join(&block, &floor))] {
        cases.case(what, || {
            let tray = cut(cut(block, cuboid([5.0, 5.0, 5.0], [195.0, 195.0, 51.0])), cuboid([50.0, 50.0, -1.0], [70.0, 70.0, 6.0]));
            let post = cuboid([52.0, 52.0, -40.0], [68.0, 68.0, 30.0]);
            welded_round(&tray, &post, 720.0, 1, [0.0, 5.0], Some([60.0, 60.0, 5.0]));
        });
    }
    cases.done();
}

/// W637: a big thin tray, 400 x 400 x 50 of 1 mm, a post 16 x 16 in its drain 20 x 20: (400 - 256) x 1 = 144 mm3, up to its floor.
/// Where what lies over that floor cannot be read, the drain is still that, and the tray's own wall is told, not filled to the rim.
#[test]
fn a_thin_tray_s_drain_is_never_filled_to_its_rim_w637() {
    let tray = cut(cuboid([0.0; 3], [400.0, 400.0, 50.0]), cuboid([1.0, 1.0, 1.0], [399.0, 399.0, 51.0]));
    let tray = cut(tray, cuboid([50.0, 50.0, -1.0], [70.0, 70.0, 2.0]));
    let post = cuboid([52.0, 52.0, -40.0], [68.0, 68.0, 30.0]);
    welded_round(&tray, &post, 144.0, 1, [0.0, 1.0], Some([60.0, 60.0, 1.0]));
    NO_HOLLOW.set(true);
    let drain = weld(&tray, &post, [51.0, 60.0, 0.5], [-1.0, 0.0, 0.0], PlugStyle::default());
    let side = weld(&tray, &post, [10.0, 200.0, 20.0], [-1.0, 0.0, 0.0], PlugStyle::default());
    NO_HOLLOW.set(false);
    close(volume(&drain.unwrap()), 144.0);
    assert_eq!(side.unwrap_err(), PlugRefusal::NoTopFace);
}

/// W637: a washer r 8, bore r 4 and 2 thick, loose on the base in a hole r 10 through 10 is filled over, its bore too: pi (1000
/// - 48 x 2) = 904 pi. A pipe on the base, r 8 and bore r 4, up to the plate's top is filled round alone, 360 pi.
#[test]
fn a_washer_on_the_base_is_filled_over_and_a_pipe_there_is_not_w637() {
    let plate = slab(10.0, vec![rod(10.0, [0.0; 2], [-1.0, 11.0])]);
    let base = cuboid([-50.0, -40.0, -5.0], [50.0, 40.0, 0.0]);
    let hole = wall(&plate, [0.0, 0.0, 5.0], X);
    for (high, want) in [(2.0, PI * 904.0), (10.0, PI * 360.0)] {
        let ring = cut(rod(8.0, [0.0; 2], [0.0, high]), rod(4.0, [0.0; 2], [-1.0, high + 1.0]));
        let got = plug_among(&plate, &base, &[&ring], hole, &PlugStyle::default()).unwrap();
        close(got.body.volume_at(1e-9).unwrap(), want);
    }
}

/// How long the holes of a plate with 20 slots take to read beside a tab in each, 20 parts and then one sheet with
/// 20 tabs (printed, nothing judged but that each tab is in its own slot).
#[test]
#[ignore = "a timing: run it alone"]
fn time_twenty_slots_with_a_tab_in_each_w521() {
    let at = |k: u32| 30.0 * f64::from(k);
    let slotted = (0..20)
        .fold(cuboid([-30.0, -40.0, 0.0], [600.0, 40.0, 10.0]), |plate, k| cut(plate, cuboid([at(k) - 3.3, -10.3, -1.0], [at(k) + 3.3, 10.3, 11.0])));
    let tabs: Vec<Body> = (0..20).map(|k| cuboid([at(k) - 3.0, -10.0, -20.0], [at(k) + 3.0, 10.0, 10.0])).collect();
    let start = std::time::Instant::now();
    for tab in &tabs {
        assert_eq!(plug_holes(&slotted, tab).unwrap().iter().filter(|h| h.standing).count(), 1);
    }
    println!("TIME 20 slots, 20 tabs: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
    let comb = tabs.iter().fold(cuboid([-30.0, -10.0, -40.0], [600.0, 10.0, -10.0]), |comb, tab| {
        solidcraft_kernel::boolean(&comb, tab, BoolOp::Union).unwrap().unwrap()
    });
    let start = std::time::Instant::now();
    assert_eq!(plug_holes(&slotted, &comb).unwrap().iter().filter(|h| h.standing).count(), 20);
    println!("TIME 20 slots, one sheet with 20 tabs: {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
}

/// A plate 100 x 80 and `t` thick on z = 0, less the `tools`.
fn slab(t: f64, tools: Vec<Body>) -> Body {
    tools.into_iter().fold(cuboid([-50.0, -40.0, 0.0], [50.0, 40.0, t]), cut)
}

/// A block `x` by `y` about the upright line through `at`, from z `z[0]` to `z[1]`.
fn bar([x, y]: [f64; 2], at: [f64; 2], z: [f64; 2]) -> Body {
    cuboid([at[0] - x / 2.0, at[1] - y / 2.0, z[0]], [at[0] + x / 2.0, at[1] + y / 2.0, z[1]])
}

/// The tool of a hole `size` about `at` through every plate of [`slab`].
fn opening(size: [f64; 2], at: [f64; 2]) -> Body {
    bar(size, at, [-1.0, 61.0])
}

fn rod(r: f64, at: [f64; 2], z: [f64; 2]) -> Body {
    solidcraft_kernel::cylinder([at[0], at[1], z[0]].into(), UP.into(), r, z[1] - z[0]).unwrap()
}

/// An L with its outer corner at (a, a), its legs up to `b` long and `c - a` wide, from z `z[0]` to `z[1]`.
fn ell([a, b, c]: [f64; 3], z: [f64; 2]) -> Body {
    let points = [[a, a], [b, a], [b, c], [c, c], [c, b], [a, b]];
    let at = |i: usize| [points[i % 6][0], points[i % 6][1], z[0]];
    let sides: Vec<Curve> = (0..6).map(|i| Curve::Line { start: at(i), end: at(i + 1) }).collect();
    prism(&sides, z[1] - z[0])
}

/// `b` turned by `degrees` about the line through (0, 0, 5) along `axis`.
fn leaned(b: &Body, axis: [f64; 3], degrees: f64) -> Body {
    solidcraft_kernel::transform(b, Vec3::ZERO, [0.0, 0.0, 5.0].into(), axis.into(), degrees.to_radians()).unwrap()
}

/// That `part` stands in the one hole of `plate` and is welded round flush: `want` mm3 in `pieces` pieces between the
/// levels `z`, the same by the hole's first face and by its last, its symbol at `mouth` (none given: the part reaches
/// as far out of both sides, so either may be the top).
fn welded_round(plate: &Body, part: &Body, want: f64, pieces: usize, z: [f64; 2], mouth: Option<[f64; 3]>) {
    let holes = plug_holes(plate, part).unwrap();
    assert!(holes.len() == 1 && holes[0].standing, "{} holes: {holes:?}", holes.len());
    let faces = &holes[0].faces;
    for wall in [faces[0], faces[faces.len() - 1]] {
        let plug = plug_weld(plate, part, wall, &PlugStyle::default()).unwrap_or_else(|e| panic!("refused: {e}"));
        assert_eq!(plug.gap, None, "no gap under a part that stands in the hole");
        // (the kernel's full check is of one solid)
        close(if pieces == 1 { volume(&plug) } else { plug.body.volume_at(1e-9).unwrap() }, want);
        assert_eq!(plug.body.lumps().unwrap().len(), pieces, "pieces");
        let b = plug.body.exact_bounds().unwrap();
        assert!((b.min.z - z[0]).abs() < 1e-6 && (b.max.z - z[1]).abs() < 1e-6, "z {} to {}, not {z:?}", b.min.z, b.max.z);
        let (at, _) = mouth_among(plate, part, &[], wall).unwrap();
        assert!(mouth.is_none_or(|m| (0..3).all(|k| (at[k] - m[k]).abs() < 1e-6)), "the symbol at {at:?}, not {mouth:?}");
    }
}

/// W570: a tab x by y in a slot c wider all round, flush in a plate 10 thick: ((x + 2c)(y + 2c) - x y) 10 mm3.
#[test]
fn tabs_of_every_size_and_clearance_are_filled_round_w570() {
    let mut cases = crate::weld_motion_tests::Cases::default();
    for ([x, y], c, want) in [
        ([20.0, 6.0], 0.05, 26.1),
        ([20.0, 6.0], 0.1, 52.4),
        ([20.0, 6.0], 0.3, 159.6),
        ([20.0, 6.0], 1.0, 560.0),
        ([20.0, 6.0], 2.5, 1550.0),
        ([20.0, 6.0], 5.0, 3600.0),
        ([2.0, 1.0], 0.1, 6.4),
        ([1.0, 1.0], 0.05, 2.1),
        ([40.0, 2.0], 0.2, 169.6),
        ([60.0, 30.0], 0.5, 910.0),
        ([90.0, 3.0], 0.5, 940.0),
        ([6.0, 6.0], 5.0, 2200.0),
    ] {
        cases.case(&format!("{x} x {y}, {c} clear"), || {
            let plate = slab(10.0, vec![opening([x + 2.0 * c, y + 2.0 * c], [0.0; 2])]);
            welded_round(&plate, &bar([x, y], [0.0; 2], [-20.0, 10.0]), want, 1, [0.0, 10.0], Some([0.0, 0.0, 10.0]));
        });
    }
    cases.done();
}

/// W570: where the part stands in the hole changes nothing of the volume: the slot 20.6 x 6.6 less the tab 20 x 6,
/// 15.96 mm2, by the plate's 10. Against both ends, 20.6 x (6.6 - 6) x 10 = 123.6 mm3 in two pieces. The tab turned
/// 5 degrees in 24 x 12: (288 - 120) 10; 30 degrees in 24 x 24: (576 - 120) 10; leaning 10 degrees across 24 x 12 its
/// level section is 120 / cos 10 = 121.851 mm2: 1661.488 mm3.
#[test]
fn a_tab_anywhere_in_its_slot_is_filled_round_w570() {
    let slot = |x: f64, y: f64| slab(10.0, vec![opening([x, y], [0.0; 2])]);
    let tab = |at: [f64; 2]| bar([20.0, 6.0], at, [-20.0, 10.0]);
    let (z, top) = ([0.0, 10.0], Some([0.0, 0.0, 10.0]));
    let mut cases = crate::weld_motion_tests::Cases::default();
    cases.case("against one long side", || welded_round(&slot(20.6, 6.6), &tab([0.0, 0.3]), 159.6, 1, z, top));
    cases.case("against one end", || welded_round(&slot(20.6, 6.6), &tab([-0.3, 0.0]), 159.6, 1, z, top));
    cases.case("in a corner", || welded_round(&slot(20.6, 6.6), &tab([0.3, -0.3]), 159.6, 1, z, top));
    cases.case("0.05 off one side", || welded_round(&slot(20.6, 6.6), &tab([0.0, 0.25]), 159.6, 1, z, top));
    cases.case("against both ends", || {
        welded_round(&slot(20.6, 6.6), &bar([20.6, 6.0], [0.0; 2], [-20.0, 10.0]), 123.6, 2, z, top);
    });
    cases.case("off centre both ways", || welded_round(&slot(30.0, 16.0), &tab([3.0, 3.0]), 3600.0, 1, z, top));
    cases.case("turned 5 degrees", || welded_round(&slot(24.0, 12.0), &leaned(&tab([0.0; 2]), UP, 5.0), 1680.0, 1, z, top));
    cases.case("turned 30 degrees", || welded_round(&slot(24.0, 24.0), &leaned(&tab([0.0; 2]), UP, 30.0), 4560.0, 1, z, top));
    cases.case("leaning 10 degrees", || {
        let tab = leaned(&bar([20.0, 6.0], [0.0; 2], [-20.0, 20.0]), X, 10.0);
        welded_round(&slot(24.0, 12.0), &tab, 1_661.488_065_737, 1, z, top);
    });
    cases.done();
}

/// W570: how far the tab 20 x 6 reaches through its slot 20.6 x 6.6 in a plate 10 thick: the slot's 1359.6 mm3 less
/// 120 mm2 by what of the tab lies in the plate; the weld's top is on the side the tab reaches less far out of.
#[test]
fn a_tab_above_flush_with_and_below_the_top_is_filled_round_w570() {
    let plate = slab(10.0, vec![opening([20.6, 6.6], [0.0; 2])]);
    let mut cases = crate::weld_motion_tests::Cases::default();
    for (z, want, top) in [
        ([-20.0, 10.0], 159.6, Some(10.0)),
        ([-20.0, 10.02], 159.6, Some(10.0)),
        ([-20.0, 15.0], 159.6, Some(10.0)),
        ([-20.0, 9.98], 162.0, Some(10.0)),
        ([-20.0, 8.0], 399.6, Some(10.0)),
        ([-20.0, 5.0], 759.6, Some(10.0)),
        ([-20.0, 0.5], 1299.6, Some(10.0)),
        // farther out of the top, or let in from above: read from there, so the underside is its top
        ([-5.0, 40.0], 159.6, Some(0.0)),
        ([5.0, 40.0], 759.6, Some(0.0)),
        // as far out of both sides, and as deep as the plate
        ([-20.0, 30.0], 159.6, None),
        ([0.0, 10.0], 159.6, None),
        // whole inside the slot, nearer the underside
        ([2.0, 7.0], 759.6, Some(10.0)),
    ] {
        cases.case(&format!("z {z:?}"), || {
            welded_round(&plate, &bar([20.0, 6.0], [0.0; 2], z), want, 1, [0.0, 10.0], top.map(|z| [0.0, 0.0, z]));
        });
    }
    cases.done();
}

/// W570: holes and parts of other shapes, by hand the hole's area less the part's by the plate's thickness: a pin
/// r 10 in a hole r 10.5, (110.25 - 100) pi 10; in a square of 22, (484 - 100 pi) 10; a post 14 x 14 in a hole r 12,
/// (144 pi - 196) 10; a tab 30 x 6 in a slot 40 x 8 with round ends, (32 x 8 + 16 pi - 180) 8; an L of legs 30 x 8 round
/// one of 28 x 6, 416 - 300 = 116, or round a tab 20 x 6 in one leg, 296; a pin r 5 in a triangle 30 wide and 26 high,
/// (390 - 25 pi) 10; the same pin in a countersink r 6 to 14 over 8, pi (8 / 3 x 316 - 200), under a counterbore r 12
/// from 6 up over r 8, pi (384 + 576 - 250), and a post 20 x 20 in 34 x 34 up to 4 and 24 x 24 over it, 4080 mm3.
#[test]
fn round_square_long_and_l_shaped_holes_are_filled_round_w570() {
    let up = [-20.0, 10.0];
    let (z, top) = ([0.0, 10.0], Some([0.0, 0.0, 10.0]));
    let round = |r: f64| slab(10.0, vec![rod(r, [0.0; 2], [-1.0, 11.0])]);
    let mut cases = crate::weld_motion_tests::Cases::default();
    cases.case("a pin in a round hole", || welded_round(&round(10.5), &rod(10.0, [0.0; 2], up), PI * 102.5, 1, z, top));
    cases.case("a pin off the hole's middle", || welded_round(&round(10.5), &rod(10.0, [0.4, 0.0], up), PI * 102.5, 1, z, top));
    cases.case("a pin against the hole's wall", || welded_round(&round(10.5), &rod(10.0, [0.5, 0.0], up), PI * 102.5, 1, z, top));
    cases.case("a pin in a square hole", || {
        welded_round(&slab(10.0, vec![opening([22.0; 2], [0.0; 2])]), &rod(10.0, [0.0; 2], up), 4840.0 - PI * 1000.0, 1, z, top);
    });
    cases.case("a square post in a round hole", || {
        welded_round(&round(12.0), &bar([14.0; 2], [0.0; 2], up), PI * 1440.0 - 1960.0, 1, z, top);
    });
    cases.case("a slot with round ends", || {
        let tab = bar([30.0, 6.0], [0.0; 2], [-20.0, 8.0]);
        welded_round(&slab(8.0, vec![stadium(40.0, 8.0)]), &tab, 608.0 + PI * 128.0, 1, [0.0, 8.0], Some([0.0, 0.0, 8.0]));
    });
    let ell_hole = || slab(10.0, vec![ell([0.0, 30.0, 8.0], [-1.0, 11.0])]);
    let corner = Some([15.0, 15.0, 10.0]);
    cases.case("an L in an L", || welded_round(&ell_hole(), &ell([1.0, 29.0, 7.0], up), 1160.0, 1, z, corner));
    cases.case("a tab in one leg of an L", || welded_round(&ell_hole(), &bar([20.0, 6.0], [19.0, 4.0], up), 2960.0, 1, z, corner));
    cases.case("a pin in a triangle", || {
        let points = [[-15.0, -10.0], [15.0, -10.0], [0.0, 16.0]];
        let at = |i: usize| [points[i % 3][0], points[i % 3][1], -1.0];
        let sides: Vec<Curve> = (0..3).map(|i| Curve::Line { start: at(i), end: at(i + 1) }).collect();
        let plate = slab(10.0, vec![prism(&sides, 12.0)]);
        welded_round(&plate, &rod(5.0, [0.0, -1.0], up), 3900.0 - PI * 250.0, 1, z, Some([0.0, 3.0, 10.0]));
    });
    cases.case("a pin in a countersink", || {
        let plate = slab(8.0, vec![turned(5.0, -1.0, 15.0, 9.0)]);
        let want = PI * (8.0 / 3.0 * 316.0 - 200.0);
        welded_round(&plate, &rod(5.0, [0.0; 2], [-20.0, 8.0]), want, 1, [0.0, 8.0], Some([0.0, 0.0, 8.0]));
    });
    cases.case("a pin under a counterbore", || {
        let plate = slab(10.0, vec![rod(8.0, [0.0; 2], [-1.0, 11.0]), rod(12.0, [0.0; 2], [6.0, 11.0])]);
        welded_round(&plate, &rod(5.0, [0.0; 2], up), PI * 710.0, 1, z, top);
    });
    cases.case("a post in a hole wider below", || {
        let plate = slab(10.0, vec![opening([24.0; 2], [0.0; 2]), bar([34.0; 2], [0.0; 2], [-1.0, 4.0])]);
        welded_round(&plate, &bar([20.0; 2], [0.0; 2], up), 4080.0, 1, z, top);
    });
    cases.done();
}

/// A sheet 3 thick and 80 wide along y, flat on z = 0 from x = -50, bent up on an inner radius of 3 to a flange between
/// x = 33 and 36, up to z = 40.
fn bent_sheet() -> Body {
    let p = |x: f64, z: f64| [x, -40.0, z];
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let down = [0.0, 0.0, -1.0];
    let outer = Curve::Arc { center: p(30.0, 6.0), axis: [0.0, -1.0, 0.0], reference: down, radius: 6.0, start: 0.0, end: FRAC_PI_2 };
    let inner = Curve::Arc { center: p(30.0, 6.0), axis: [0.0, 1.0, 0.0], reference: X, radius: 3.0, start: 0.0, end: FRAC_PI_2 };
    let outline = [
        line(p(-50.0, 0.0), p(30.0, 0.0)),
        outer,
        line(p(36.0, 6.0), p(36.0, 40.0)),
        line(p(36.0, 40.0), p(33.0, 40.0)),
        line(p(33.0, 40.0), p(33.0, 6.0)),
        inner,
        line(p(30.0, 3.0), p(-50.0, 3.0)),
        line(p(-50.0, 3.0), p(-50.0, 0.0)),
    ];
    profiles::extrude_curves(&outline, [0.0, 1.0, 0.0], 80.0, true).unwrap()
}

/// W570: the plate round the slot. Every ring is the slot 20.6 x 6.6 less the tab 20 x 6, 15.96 mm2, by the
/// thickness, but: two slots across each other, 2 x 135.96 - 6.6^2 - 120 = 108.36 mm2; a pocket 6 x 12 through one end,
/// 15.96 + 72 - 2.3 x 6.6 = 72.78 mm2; a pocket 8 x 30 from the top down to 6, 1359.6 + 8 x 23.4 x 4 - 1200 = 908.4 mm3.
#[test]
fn a_tab_in_any_plate_is_filled_round_w570() {
    let slot = |at: [f64; 2]| opening([20.6, 6.6], at);
    let tab = |at: [f64; 2], z: [f64; 2]| bar([20.0, 6.0], at, z);
    let o = [0.0; 2];
    let up = [-20.0, 10.0];
    let mut cases = crate::weld_motion_tests::Cases::default();
    for (t, want) in [(0.5, 7.98), (1.0, 15.96), (3.0, 47.88), (60.0, 957.6)] {
        cases.case(&format!("{t} thick"), || {
            welded_round(&slab(t, vec![slot(o)]), &tab(o, [-20.0, t]), want, 1, [0.0, t], Some([0.0, 0.0, t]));
        });
    }
    for left in [1.0, 0.1] {
        cases.case(&format!("{left} of plate left beside the slot's end"), || {
            let at = [39.7 - left, 0.0];
            welded_round(&slab(10.0, vec![slot(at)]), &tab(at, up), 159.6, 1, [0.0, 10.0], Some([at[0], 0.0, 10.0]));
        });
    }
    let on = |tools: Vec<Body>, want: f64, x: f64| welded_round(&slab(10.0, tools), &tab(o, up), want, 1, [0.0, 10.0], Some([x, 0.0, 10.0]));
    cases.case("two slots across each other", || on(vec![slot(o), opening([6.6, 20.6], o)], 1083.6, 0.0));
    cases.case("a pocket through the slot's end", || on(vec![slot(o), opening([6.0, 12.0], [11.0, 0.0])], 727.8, 1.85));
    cases.case("a pocket from the top over the slot", || on(vec![slot(o), bar([8.0, 30.0], o, [6.0, 11.0])], 908.4, 0.0));
    cases.case("holes 1 mm beside the slot", || {
        on(vec![slot(o), slot([0.0, 7.6]), rod(5.0, [16.3, 0.0], [-1.0, 11.0])], 159.6, 0.0);
    });
    cases.case("the upper one of two plates", || {
        let plate = cut(cuboid([-50.0, -40.0, 10.0], [50.0, 40.0, 16.0]), slot(o));
        welded_round(&plate, &tab(o, [-20.0, 16.0]), 95.76, 1, [10.0, 16.0], Some([0.0, 0.0, 16.0]));
    });
    cases.case("the lower one of two plates", || {
        welded_round(&slab(10.0, vec![slot(o)]), &tab(o, [-20.0, 16.0]), 159.6, 1, [0.0, 10.0], Some([0.0, 0.0, 10.0]));
    });
    cases.case("the flat of a bent sheet", || {
        let plate = cut(bent_sheet(), slot(o));
        welded_round(&plate, &tab(o, [-20.0, 3.0]), 47.88, 1, [0.0, 3.0], Some([0.0, 0.0, 3.0]));
    });
    cases.case("the flange of a bent sheet", || {
        let plate = cut(bent_sheet(), cuboid([32.0, -10.3, 16.7], [37.0, 10.3, 23.3]));
        let tab = cuboid([0.0, -10.0, 17.0], [36.0, 10.0, 23.0]);
        welded_round(&plate, &tab, 47.88, 1, [16.7, 23.3], Some([36.0, 0.0, 20.0]));
    });
    // a square tube 60 x 4, 200 long, the tab through its upper wall or through both
    let tube = |walls: Vec<Body>| {
        let tube = cut(cuboid([-30.0, -100.0, 0.0], [30.0, 100.0, 60.0]), cuboid([-26.0, -101.0, 4.0], [26.0, 101.0, 56.0]));
        walls.into_iter().fold(tube, cut)
    };
    cases.case("one wall of a square tube", || {
        let plate = tube(vec![bar([20.6, 6.6], o, [50.0, 61.0])]);
        welded_round(&plate, &tab(o, [40.0, 60.0]), 63.84, 1, [56.0, 60.0], Some([0.0, 0.0, 60.0]));
    });
    cases.case("both walls of a square tube", || {
        let (plate, tab) = (tube(vec![slot(o)]), tab(o, [-10.0, 70.0]));
        let holes = plug_holes(&plate, &tab).unwrap();
        assert!(holes.len() == 2 && holes.iter().all(|h| h.standing), "{holes:?}");
        for hole in &holes {
            close(volume(&plug_weld(&plate, &tab, hole.faces[0], &PlugStyle::default()).unwrap()), 63.84);
        }
    });
    cases.done();
}

/// W570: the same welds on parts turned 37 degrees about (1, 2, 3), moved and read back from their records, and on parts
/// more than 20 m from the origin: the same volumes, in one piece.
#[test]
fn a_part_in_a_hole_turned_moved_and_far_off_is_filled_the_same_w570() {
    let far = |b: &Body| solidcraft_kernel::transform(b, [10_000.0, -20_000.0, 5_000.0].into(), Vec3::ZERO, [1.0, 2.0, 3.0].into(), 0.6).unwrap();
    let slotted = || slab(10.0, vec![opening([20.6, 6.6], [0.0; 2])]);
    let tab = |z: f64| bar([20.0, 6.0], [0.0; 2], [-20.0, z]);
    let mut cases = crate::weld_motion_tests::Cases::default();
    for far_off in [false, true] {
        let put = |b: &Body| if far_off { far(b) } else { crate::weld_motion_tests::moved_read_back(b) };
        for (what, plate, part, want) in [
            ("a flush tab", slotted(), tab(10.0), 159.6),
            ("a tab 2 below the top", slotted(), tab(8.0), 399.6),
            ("a tab 5 proud", slotted(), tab(15.0), 159.6),
            ("a pin", slab(10.0, vec![rod(10.5, [0.0; 2], [-1.0, 11.0])]), rod(10.0, [0.0; 2], [-20.0, 10.0]), PI * 102.5),
            ("an L", slab(10.0, vec![ell([0.0, 30.0, 8.0], [-1.0, 11.0])]), ell([1.0, 29.0, 7.0], [-20.0, 10.0]), 1160.0),
        ] {
            cases.case(&format!("{what}, far off {far_off}"), || {
                let (plate, part) = (put(&plate), put(&part));
                let holes = plug_holes(&plate, &part).unwrap();
                assert!(holes.len() == 1 && holes[0].standing, "{holes:?}");
                let plug = plug_weld(&plate, &part, holes[0].faces[0], &PlugStyle::default()).unwrap();
                close(volume(&plug), want);
                assert_eq!(plug.body.lumps().unwrap().len(), 1);
            });
        }
    }
    cases.done();
}

/// W570: partly deep and convex, round the tab 20 x 6 in its slot 20.6 x 6.6 in a plate 10 thick. The depth is counted
/// from the side the tab comes from: 15.96 mm2 by it, and 120 mm2 over a tab's end under it. A convex face 0.1 high over
/// the 0.3 gap is a segment of a circle r 0.1625, 0.0216789 mm2, its middle 0.15 off the tab, 2 (20 + 6) + 8 x 0.15 = 53.2
/// long: 1.153317 mm3.
#[test]
fn a_partial_and_a_convex_fill_round_a_tab_w570() {
    let plate = slab(10.0, vec![opening([20.6, 6.6], [0.0; 2])]);
    let partly = |depth: f64| PlugFill::Partial { depth };
    let convex = PlugFace::Convex { height: 0.1, shape: None };
    let mut cases = crate::weld_motion_tests::Cases::default();
    for (what, tab, face, fill, want, z) in [
        ("4 deep", [-20.0, 10.0], PlugFace::Flush, partly(4.0), 63.84, [0.0, 4.0]),
        ("0.5 deep", [-20.0, 10.0], PlugFace::Flush, partly(0.5), 7.98, [0.0, 0.5]),
        ("2 deep under a tab from above", [-5.0, 40.0], PlugFace::Flush, partly(2.0), 31.92, [8.0, 10.0]),
        ("3 deep, the tab's end over it", [-20.0, 8.0], PlugFace::Flush, partly(3.0), 47.88, [0.0, 3.0]),
        ("9 deep, over the tab's end at 8", [-20.0, 8.0], PlugFace::Flush, partly(9.0), 263.64, [0.0, 9.0]),
        ("convex", [-20.0, 10.0], convex, PlugFill::Full, 160.753_317, [0.0, 10.1]),
        ("convex round a proud tab", [-20.0, 15.0], convex, PlugFill::Full, 160.753_317, [0.0, 10.1]),
        ("convex, 4 deep", [-20.0, 10.0], convex, partly(4.0), 64.993_317, [0.0, 4.1]),
    ] {
        cases.case(what, || {
            let got = weld(&plate, &bar([20.0, 6.0], [0.0; 2], tab), [0.0, 3.1, 9.5], [0.0, 1.0, 0.0], PlugStyle { face, fill }).unwrap();
            assert!((volume(&got) - want).abs() < 1e-3, "{} against {want}", volume(&got));
            let b = got.body.exact_bounds().unwrap();
            assert!((b.min.z - z[0]).abs() < 1e-6 && (b.max.z - z[1]).abs() < 1e-6, "z {} to {}, not {z:?}", b.min.z, b.max.z);
        });
    }
    cases.done();
}

/// W570: what is refused round a part in a hole, and why; and parts that stand in no hole: one in a notch or a slot
/// cut open to the plate's side, and a post on a tray's floor beside its drain or with none.
#[test]
fn what_is_no_weld_round_a_part_in_a_hole_is_refused_for_its_reason_w570() {
    let slot = || opening([20.6, 6.6], [0.0; 2]);
    let (plate, tab) = (slab(10.0, vec![slot()]), bar([20.0, 6.0], [0.0; 2], [-20.0, 10.0]));
    let y = [0.0, 1.0, 0.0];
    let refused = |plate: &Body, part: &Body, style: PlugStyle| weld(plate, part, [0.0, 0.0, 5.0], y, style).unwrap_err();
    let with = |face: PlugFace, fill: PlugFill| refused(&plate, &tab, PlugStyle { face, fill });
    let mut cases = crate::weld_motion_tests::Cases::default();
    for (what, tool) in [("a notch", opening([60.0, 6.6], [30.0, 0.0])), ("a saw cut to the side", opening([60.0, 1.0], [30.0, 0.0]))] {
        cases.case(what, || {
            let open = cut(plate.clone(), tool);
            assert!(plug_holes(&open, &tab).unwrap().is_empty(), "it stands in a hole");
            let why = refused(&open, &tab, PlugStyle::default());
            assert!(matches!(why, PlugRefusal::NotAHole { .. }), "{why:?}");
        });
    }
    cases.case("a tab that fills its slot leaves nothing to fill", || {
        let why = refused(&plate, &bar([20.6, 6.6], [0.0; 2], [-20.0, 10.0]), PlugStyle::default());
        assert_eq!(why, PlugRefusal::NotClosed);
    });
    cases.case("the plate's side clicked", || {
        let why = weld(&plate, &tab, [60.0, 0.0, 5.0], [-1.0, 0.0, 0.0], PlugStyle::default()).unwrap_err();
        assert!(matches!(why, PlugRefusal::NotAHole { .. }), "{why:?}");
    });
    for depth in [10.0, 12.0] {
        cases.case(&format!("{depth} deep in 10"), || {
            let why = with(PlugFace::Flush, PlugFill::Partial { depth });
            assert!(matches!(why, PlugRefusal::TooDeep { max } if (max - 10.0).abs() < 1e-9), "{why:?}");
        });
    }
    for depth in [0.0, -1.0, f64::NAN] {
        cases.case(&format!("{depth} deep"), || {
            let why = with(PlugFace::Flush, PlugFill::Partial { depth });
            assert!(matches!(why, PlugRefusal::Invalid(_)), "{why:?}");
        });
    }
    cases.case("convex, higher than half the 0.3 gap", || {
        let why = with(PlugFace::Convex { height: 1.0, shape: None }, PlugFill::Full);
        assert!(matches!(why, PlugRefusal::CrownTooHigh { fits } if (fits - 0.15).abs() < 1e-6), "{why:?}");
    });
    cases.case("concave", || {
        let why = with(PlugFace::Concave { depth: 0.1, shape: None }, PlugFill::Full);
        assert_eq!(why, PlugRefusal::Dome(DomeRefusal::Holes));
    });
    let tray = || cut(cuboid([0.0, 0.0, 0.0], [200.0, 200.0, 50.0]), cuboid([5.0, 5.0, 5.0], [195.0, 195.0, 51.0]));
    let drained = || cut(tray(), cuboid([50.0, 50.0, -1.0], [70.0, 70.0, 6.0]));
    for (what, tray, lo, hi) in [
        ("a post by the wall, off the drain", drained(), [10.0, 100.0], [50.0, 140.0]),
        ("a post against the drain's rim", drained(), [70.0, 50.0], [110.0, 70.0]),
        ("a post in the far corner", drained(), [150.0, 150.0], [190.0, 190.0]),
        ("a post in a tray with no drain", tray(), [60.0, 60.0], [100.0, 100.0]),
    ] {
        cases.case(what, || {
            let post = cuboid([lo[0], lo[1], 5.0], [hi[0], hi[1], 30.0]);
            assert!(plug_holes(&tray, &post).unwrap().is_empty(), "{:?}", plug_holes(&tray, &post));
            let why = weld(&tray, &post, [100.0, 30.0, 40.0], X, PlugStyle::default()).unwrap_err();
            assert!(matches!(why, PlugRefusal::NotAHole { .. }), "{why:?}");
        });
    }
    cases.done();
}

/// W570: a part under the hole is its floor, not a part standing in it: the whole hole is filled, 20.6 x 6.6 x 10 =
/// 1359.6 mm3, a gap of 3 told. A boss 20 x 20 on that part, up in a hole 24 x 24, stands in it: the fill round it is
/// (576 - 400) x 10 = 1760 mm3, whichever way it is asked (W637).
#[test]
fn a_part_under_the_hole_stays_a_floor_w570() {
    let plate = slab(10.0, vec![opening([20.6, 6.6], [0.0; 2])]);
    let mut cases = crate::weld_motion_tests::Cases::default();
    for (what, under, gap) in [("touching", 0.0, None), ("3 below", -3.0, Some(3.0))] {
        cases.case(what, || {
            let base = cuboid([-50.0, -40.0, under - 5.0], [50.0, 40.0, under]);
            let holes = plug_holes(&plate, &base).unwrap();
            assert!(holes.len() == 1 && !holes[0].standing, "{holes:?}");
            let plug = weld(&plate, &base, [0.0, 0.0, 5.0], X, PlugStyle::default()).unwrap();
            close(volume(&plug), 1359.6);
            assert!(plug.gap.is_some() == gap.is_some() && plug.gap.zip(gap).is_none_or(|(a, b): (f64, f64)| (a - b).abs() < 1e-6), "{:?}", plug.gap);
        });
    }
    cases.case("a boss in the hole", || {
        let plate = slab(10.0, vec![opening([24.0; 2], [0.0; 2])]);
        let base = cuboid([-50.0, -40.0, -5.0], [50.0, 40.0, 0.0]);
        let base = solidcraft_kernel::boolean(&base, &bar([20.0; 2], [0.0; 2], [-1.0, 10.0]), BoolOp::Union).unwrap().unwrap();
        let holes = plug_holes(&plate, &base).unwrap();
        assert!(holes.len() == 1 && holes[0].standing, "{holes:?}");
        let wall = holes[0].faces[0];
        for plug in [plug_weld(&plate, &base, wall, &PlugStyle::default()), plug_on_floor(&plate, &base, &[], wall, &PlugStyle::default())] {
            let plug = plug.unwrap();
            close(volume(&plug), 1760.0);
            assert_eq!(plug.gap, None);
        }
    });
    cases.done();
}

/// F12 ruling (19 Dec, guide TS03): a tab standing through its slot, its top flush with the
/// plate's and nothing under the slot, is filled round: the clearance through the plate, one body,
/// flush or partly; concave is refused, as a dome takes one outline. W497: a convex face lies between the
/// slot's walls and the tab, at the top or 2 deep. By hand: 0.8 wide and 0.2 high it is a segment of a circle
/// r 0.5, 0.111824 mm2, its middle 0.4 off the tab all round, 2 (40 + 6) + 8 x 0.4 = 95.2 long: 10.6456 mm3;
/// higher than half the gap it is refused, naming 0.4.
#[test]
fn a_tab_standing_in_its_slot_is_filled_round_slottab() {
    let plate = cut(cuboid([-50.0, -45.0, 34.0], [50.0, 45.0, 40.0]), cuboid([-20.8, -3.8, 33.0], [20.8, 3.8, 41.0]));
    let tab = cuboid([-20.0, -3.0, 0.0], [20.0, 3.0, 40.0]);
    assert_eq!(plug_holes(&plate, &tab).unwrap().len(), 1, "the slot once");
    let at = [0.0, 0.0, 37.0];
    let side = [0.0, -1.0, 0.0];
    let flush = weld(&plate, &tab, at, side, PlugStyle::default()).unwrap();
    assert_eq!(flush.gap, None);
    assert_eq!(flush.body.lumps().unwrap().len(), 1, "one body round the tab");
    let ring = 41.6 * 7.6 - 40.0 * 6.0;
    close(volume(&flush), ring * 6.0);
    let two = PlugStyle { fill: PlugFill::Partial { depth: 2.0 }, ..PlugStyle::default() };
    close(volume(&weld(&plate, &tab, at, side, two).unwrap()), ring * 2.0);
    let convex = |height: f64| PlugFace::Convex { height, shape: None };
    for (fill, deep) in [(PlugFill::Full, 6.0), (PlugFill::Partial { depth: 2.0 }, 2.0)] {
        let got = weld(&plate, &tab, at, side, PlugStyle { face: convex(0.2), fill }).unwrap();
        assert!((volume(&got) - ring * deep - 10.6456).abs() < 1e-3, "{deep} deep: {}", volume(&got));
        assert_eq!(got.body.lumps().unwrap().len(), 1, "{deep} deep: one body");
        close(got.body.exact_bounds().unwrap().max.z, 34.0 + deep + 0.2);
    }
    let refused = |face: PlugFace| weld(&plate, &tab, at, side, PlugStyle { face, ..PlugStyle::default() });
    let high = refused(convex(1.0));
    assert!(matches!(high, Err(PlugRefusal::CrownTooHigh { fits }) if (fits - 0.4).abs() < 1e-6), "{high:?}");
    let dish = refused(PlugFace::Concave { depth: 1.0, shape: None });
    assert!(matches!(dish, Err(PlugRefusal::Dome(DomeRefusal::Holes))), "{dish:?}");
}

/// A plate 8 thick that leans every way, a hole with three corners through it: the middle of the box round the hole's
/// outline is off the plate's face, the place its symbol points at is on it.
#[test]
fn the_mouth_of_a_hole_in_a_leaning_plate_lies_on_its_face() {
    use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
    let corners = |points: &[[f64; 2]]| Loop2::polygon(&points.iter().map(|&[x, y]| Vec2::new(x, y)).collect::<Vec<_>>());
    let up = Vec3::new(-1.0, -1.0, 1.0) * (1.0 / 3.0_f64.sqrt());
    let frame = Plane::from_normal(Vec3::ZERO, up).unwrap();
    let region = Region2 {
        outer: corners(&[[-30.0, -30.0], [30.0, -30.0], [30.0, 30.0], [-30.0, 30.0]]),
        holes: vec![corners(&[[0.0, 0.0], [0.0, 20.0], [16.0, 0.0]])],
    };
    let plate = solidcraft_kernel::extrude_planar_regions(&frame, &[region], 0.0, T).unwrap();
    let mouths: Vec<[f64; 3]> = (0..plate.face_count()).filter_map(|wall| shut_mouth(&plate, wall, None).ok()).map(|(at, _)| at).collect();
    assert_eq!(mouths.len(), 3);
    for at in mouths {
        let level = (at[0] * up.x) + (at[1] * up.y) + (at[2] * up.z);
        assert!(level.abs() < 1e-6 || (level - T).abs() < 1e-6, "{at:?}: {level}");
    }
}

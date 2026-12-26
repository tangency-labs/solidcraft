use cad_geom::det;
use cad_geom::plate_layout::seg_tangent;

use super::*;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2};

fn m(deg: f64, through: bool, start: f64, reach: f64) -> Member {
    let a = deg.to_radians();
    Member { dir: Vec2::new(det::cos(a), det::sin(a)), side: 0.0, width: 100.0, flat: 80.0, through, start, reach, ends: None }
}

const STRAIGHT: OutlineSpec = OutlineSpec { edges: Edges::Straight, setback: 0.0, cutback: 0.0, sharp_angle: 0.0, sharp_cutback: 0.0 };

fn corners(l: &Loop2) -> Vec<(f64, f64)> {
    l.segs
        .iter()
        .map(|s| {
            let p = s.start();
            (p.x, p.y)
        })
        .collect()
}

fn k() -> Vec<Member> {
    vec![m(0.0, true, 0.0, 260.0), m(45.0, false, 0.0, 260.0), m(135.0, false, 0.0, 260.0)]
}

fn assert_corners(l: &Loop2, want: &[(f64, f64)]) {
    let got = corners(l);
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() < 1e-3 && (g.1 - w.1).abs() < 1e-3, "{got:?} vs {want:?}");
    }
}

fn area(l: &Loop2) -> f64 {
    l.signed_area()
}

#[test]
fn k_joint_is_the_trapezoid() {
    let a = 260.0 / 2f64.sqrt();
    let o = outline(&k(), &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(260.0, -50.0), (a, a), (-a, a), (-260.0, -50.0)]);
    let s = area(&o.boundary);
    assert!((s - 103792.8066).abs() < 1e-3, "{s} vs 103792.8066");
    assert!(o.notes.is_empty());
}

#[test]
fn l_corner_is_a_triangle() {
    let ms = [m(0.0, false, -50.0, 260.0), m(90.0, false, -50.0, 260.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(260.0, -50.0), (-50.0, 260.0), (-50.0, -50.0)]);
    let s = area(&o.boundary);
    assert!((s - 48050.0).abs() < 1e-3, "{s} vs 48050");
}

#[test]
fn t_joint_is_a_triangle() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, false, 0.0, 260.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(260.0, -50.0), (0.0, 260.0), (-260.0, -50.0)]);
}

#[test]
fn cross_is_a_square_on_the_centrelines() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(260.0, 0.0), (0.0, 260.0), (-260.0, 0.0), (0.0, -260.0)]);
}

#[test]
fn a_sideways_axis_moves_its_corners() {
    let mut ms = k();
    if let Some(chord) = ms.first_mut() {
        chord.side = 10.0;
    }
    let o = outline(&ms, &STRAIGHT).unwrap();
    let c = corners(&o.boundary);
    let (first, last) = (c[0], c[c.len() - 1]);
    assert!((first.0 - 260.0).abs() < 1e-3 && (first.1 + 40.0).abs() < 1e-3, "{c:?}");
    assert!((last.0 + 260.0).abs() < 1e-3 && (last.1 + 40.0).abs() < 1e-3, "{c:?}");
}

#[test]
fn members_pointing_the_same_way_are_refused() {
    let ms = [m(0.0, true, 0.0, 260.0), m(0.5, false, 0.0, 260.0)];
    assert!(outline(&ms, &STRAIGHT).is_err());
}

#[test]
fn hostile_numbers_are_refused() {
    let with = |f: &dyn Fn(&mut Member)| {
        let mut ms = k();
        f(&mut ms[1]);
        ms
    };
    let cases: Vec<Vec<Member>> = vec![
        with(&|x| x.width = f64::NAN),
        with(&|x| x.width = 0.0),
        with(&|x| x.width = -1.0),
        with(&|x| x.reach = f64::INFINITY),
        with(&|x| x.reach = MAX_REACH + 1.0),
        with(&|x| x.dir = Vec2::new(0.8, 0.8)),
        vec![m(0.0, true, 0.0, 260.0)],
        (0..7).map(|i| m(f64::from(i) * 50.0, false, 0.0, 260.0)).collect(),
    ];
    for ms in &cases {
        assert!(outline(ms, &STRAIGHT).is_err(), "{ms:?}");
    }
}

const ARC: OutlineSpec = OutlineSpec { edges: Edges::Arc, ..STRAIGHT };

/// Each segment's kind: `Some((centre, radius))` for an arc, `None` for a line.
fn kinds(l: &Loop2) -> Vec<Option<(Point2, f64)>> {
    l.segs
        .iter()
        .map(|s| match *s {
            Seg2::Arc { center, radius, .. } => Some((center, radius)),
            _ => None,
        })
        .collect()
}

fn assert_arc(s: Option<&Seg2>, center: (f64, f64), radius: f64, from: (f64, f64), to: (f64, f64)) {
    let Some(&Seg2::Arc { center: c, radius: r, sweep, .. }) = s else {
        panic!("{s:?} is not an arc");
    };
    let (a, b) = (s.unwrap().start(), s.unwrap().end());
    assert!(sweep > 0.0, "{s:?}");
    for (g, w) in [(c.x, center.0), (c.y, center.1), (r, radius), (a.x, from.0), (a.y, from.1), (b.x, to.0), (b.y, to.1)] {
        assert!((g - w).abs() < 1e-3, "{g} vs {w} in {s:?}");
    }
}

#[test]
fn l_arc_is_a_quarter_disc_on_the_outer_corner() {
    let ms = [m(0.0, false, -50.0, 260.0), m(90.0, false, -50.0, 260.0)];
    let o = outline(&ms, &ARC).unwrap();
    assert_arc(o.boundary.segs.first(), (-50.0, -50.0), 310.0, (260.0, -50.0), (-50.0, 260.0));
    let k = kinds(&o.boundary);
    assert_eq!(k.len(), 3, "{k:?}");
    assert!(k[1].is_none() && k[2].is_none(), "{k:?}");
    let s = area(&o.boundary);
    let want = PI * 310.0 * 310.0 / 4.0;
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    assert!((s - 75476.76).abs() < 1e-2, "{s} vs 75476.76");
    assert!(o.notes.is_empty());
}

#[test]
fn t_arc_is_one_circle_through_three_corners() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, false, 0.0, 260.0)];
    let o = outline(&ms, &ARC).unwrap();
    let c = (0.0, -125.0 / 31.0);
    let r: f64 = 8185.0 / 31.0;
    assert!((r - 264.0323).abs() < 1e-4);
    assert_eq!(o.boundary.segs.len(), 3, "{:?}", o.boundary);
    assert_arc(o.boundary.segs.first(), c, r, (260.0, -50.0), (0.0, 260.0));
    assert_arc(o.boundary.segs.get(1), c, r, (0.0, 260.0), (-260.0, -50.0));
    assert!(kinds(&o.boundary)[2].is_none());
    let theta = TAU - 2.0 * det::asin(260.0 / r);
    let want = r * r / 2.0 * (theta - det::sin(theta));
    let s = area(&o.boundary);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    assert!(o.notes.is_empty());
}

#[test]
fn cross_arc_is_a_full_circle() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let o = outline(&ms, &ARC).unwrap();
    let k = kinds(&o.boundary);
    assert_eq!(k.len(), 4, "{k:?}");
    for (c, r) in k.iter().map(|x| x.unwrap()) {
        assert!(c.x.abs() < 1e-3 && c.y.abs() < 1e-3 && (r - 260.0).abs() < 1e-3);
    }
    let s = area(&o.boundary);
    let want = PI * 260.0 * 260.0;
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    assert!(o.notes.is_empty());
}

#[test]
fn corners_off_one_circle_refuse_the_arc() {
    let ms = [m(0.0, true, 0.0, 260.0), m(45.0, false, 0.0, 200.0), m(135.0, false, 0.0, 260.0)];
    let o = outline(&ms, &ARC).unwrap();
    assert_eq!(o.notes, [Note::ArcRefused]);
    assert_eq!(o.boundary, outline(&ms, &STRAIGHT).unwrap().boundary);
}

#[test]
fn k_trapezoid_is_cyclic_so_it_takes_an_arc() {
    let o = outline(&k(), &ARC).unwrap();
    assert!(o.notes.is_empty());
    let k = kinds(&o.boundary);
    assert_eq!(k.len(), 4, "{k:?}");
    assert!(k[..3].iter().all(Option::is_some) && k[3].is_none(), "{k:?}");
    let a = 260.0 / 2f64.sqrt();
    assert_corners(&o.boundary, &[(260.0, -50.0), (a, a), (-a, a), (-260.0, -50.0)]);
    // The circle through the trapezoid's corners: centre (0, y0) on its axis.
    let y0 = -2500.0 / (100.0 + 2.0 * a);
    let r = (det::powi(260.0, 2) + det::powi(50.0 + y0, 2)).sqrt();
    let segment = |chord: f64| {
        let theta = 2.0 * det::asin(chord / (2.0 * r));
        r * r / 2.0 * (theta - det::sin(theta))
    };
    let side = (det::powi(260.0 - a, 2) + det::powi(a + 50.0, 2)).sqrt();
    let want = 103792.8066 + 2.0 * segment(side) + segment(2.0 * a);
    let s = area(&o.boundary);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
}

#[test]
fn arcs_that_would_wind_round_twice_are_refused() {
    // The chord's corners sit 1 mm above the branch's: the three corners go round Kåsa's
    // circle (centre (0, 33900.5)) clockwise, so counter-clockwise arcs would wind twice.
    let mut ms = vec![m(0.0, true, 0.0, 260.0), m(90.0, false, 0.0, 100.0)];
    ms[0].side = 151.0;
    let straight = outline(&ms, &STRAIGHT);
    assert!(straight.is_err(), "{straight:?}");
    assert_eq!(outline(&ms, &ARC), straight);
}

/// The reason `outline` refuses `ms` with.
fn refusal(ms: &[Member]) -> &'static str {
    match outline(ms, &STRAIGHT) {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn each_width_check_refuses_on_its_own() {
    let with = |f: &dyn Fn(&mut Member)| {
        let mut ms = k();
        f(&mut ms[1]);
        ms
    };
    let width = "a member width that is not positive";
    let flat = "a flat width outside 0 to the member width";
    for (ms, want) in [
        (
            with(&|x| {
                x.width = 0.0;
                x.flat = 0.0;
            }),
            width,
        ),
        (with(&|x| x.flat = 100.5), flat),
        (with(&|x| x.flat = -1.0), flat),
    ] {
        assert_eq!(refusal(&ms), want, "{ms:?}");
    }
}

#[test]
fn a_side_past_the_largest_reach_is_refused() {
    let mut ms = k();
    ms[0].side = -(MAX_REACH + 1.0);
    assert_eq!(refusal(&ms), "a side or start past 1500 mm from J");
}

#[test]
fn a_start_past_the_largest_reach_is_refused() {
    let mut ms = k();
    ms[1].start = MAX_REACH + 1.0;
    assert_eq!(refusal(&ms), "a side or start past 1500 mm from J");
}

fn l() -> Vec<Member> {
    vec![m(0.0, false, -50.0, 260.0), m(90.0, false, -50.0, 260.0)]
}

#[test]
fn k_setback_and_cutback() {
    let spec = OutlineSpec { setback: 8.0, cutback: 15.0, ..STRAIGHT };
    let o = outline(&k(), &spec).unwrap();
    assert_corners(
        &o.boundary,
        &[
            (238.8582, -42.0),
            (251.6551, -24.3744),
            (191.7533, 159.5714),
            (158.3167, 183.8478),
            (-158.3167, 183.8478),
            (-191.7533, 159.5714),
            (-251.6551, -24.3744),
            (-238.8582, -42.0),
        ],
    );
    let s = area(&o.boundary);
    assert!((s - 98707.1291).abs() < 1e-3, "{s} vs 98707.1291");
    assert!(o.notes.is_empty());
}

#[test]
fn cutback_is_limited_with_a_note() {
    let spec = OutlineSpec { cutback: 400.0, ..STRAIGHT };
    let o = outline(&l(), &spec).unwrap();
    assert_eq!(o.notes, [Note::CutbackLimited]);
    let s = area(&o.boundary);
    assert!((s - 24559.4003).abs() < 1e-3, "{s} vs 24559.4003");
    assert_corners(&o.boundary, &[(120.5, -50.0), (161.3586, 48.6414), (48.6414, 161.3586), (-50.0, 120.5), (-50.0, 89.5), (89.5, -50.0)]);
}

#[test]
fn setback_trims_an_arc_exactly() {
    let spec = OutlineSpec { setback: 8.0, ..ARC };
    let o = outline(&l(), &spec).unwrap();
    let x = -50.0 + (det::powi(310.0, 2) - 64.0).sqrt();
    assert!((x - 259.8968).abs() < 1e-4, "{x}");
    let arc = o.boundary.segs.iter().find(|s| matches!(s, Seg2::Arc { .. }));
    assert_arc(arc, (-50.0, -50.0), 310.0, (x, -42.0), (-42.0, x));
}

#[test]
fn clip_half_plane_of_a_square() {
    let p = |x, y| Point2::new(x, y);
    let corners = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)];
    let square = Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    for (origin, normal, want) in
        [(p(4.0, 0.0), Vec2::new(1.0, 0.0), 40.0), (p(4.0, 0.0), Vec2::new(-1.0, 0.0), 60.0), (p(20.0, 0.0), Vec2::new(1.0, 0.0), 100.0)]
    {
        let c = clip_half_plane(&square, origin, normal).unwrap();
        assert!(c.is_closed(1e-9), "{c:?}");
        let s = area(&c);
        assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    }
    let none = clip_half_plane(&square, p(-1.0, 0.0), Vec2::new(1.0, 0.0)).unwrap();
    assert!(none.segs.is_empty(), "{none:?}");
    // Only the left edge, on the line, is left: no area, so nothing.
    let edge = clip_half_plane(&square, p(0.0, 0.0), Vec2::new(1.0, 0.0)).unwrap();
    assert!(edge.segs.is_empty(), "{edge:?}");
    assert!(clip_half_plane(&square, p(4.0, 0.0), Vec2::new(0.0, 0.0)).is_err());
    assert!(clip_half_plane(&square, p(f64::NAN, 0.0), Vec2::new(1.0, 0.0)).is_err());
}

#[test]
fn a_setback_that_would_swallow_the_plate_is_refused() {
    let with = |setback, cutback| OutlineSpec { setback, cutback, ..STRAIGHT };
    for spec in
        [with(50.0, 0.0), with(60.0, 0.0), with(-1.0, 0.0), with(f64::NAN, 0.0), with(0.0, -1.0), with(0.0, f64::NAN), with(0.0, f64::INFINITY)]
    {
        assert!(outline(&k(), &spec).is_err(), "{spec:?}");
    }
    assert!(outline(&k(), &with(49.0, 0.0)).is_ok());
}

#[test]
fn clip_half_plane_cuts_arcs_exactly() {
    let r = 260.0;
    let arc = |start: f64, sweep: f64| Seg2::Arc { center: Point2::new(0.0, 0.0), radius: r, start, sweep };
    let quarters = Loop2 { segs: (0..4).map(|i| arc(f64::from(i) * PI / 2.0, PI / 2.0)).collect() };
    let whole = Loop2 { segs: vec![arc(0.0, TAU)] };
    // Its midpoint (0, r) is where the tangent line below touches it.
    let from_below = Loop2 { segs: vec![arc(-PI / 2.0, TAU)] };
    let disc = PI * r * r;
    // The cap above y = 100: its chord subtends 2 acos(100 / r) at the centre.
    let theta = 2.0 * det::acos(100.0 / r);
    let cap = r * r / 2.0 * (theta - det::sin(theta));
    for circle in [&quarters, &whole, &from_below] {
        let up = Vec2::new(0.0, 1.0);
        let cut = clip_half_plane(circle, Point2::new(0.0, 100.0), up).unwrap();
        assert!(cut.is_closed(1e-9), "{cut:?}");
        let s = area(&cut);
        assert!((s - (disc - cap)).abs() < 1e-3, "{s} vs {}", disc - cap);
        // A line touching the circle at its top keeps all of it.
        let touch = clip_half_plane(circle, Point2::new(0.0, r), up).unwrap();
        assert!(touch.is_closed(1e-9), "{touch:?}");
        let s = area(&touch);
        assert!((s - disc).abs() < 1e-3, "{s} vs {disc}");
        // Kept above the same line: the circle only touches it, so nothing.
        let away = clip_half_plane(circle, Point2::new(0.0, r), -up).unwrap();
        assert!(away.segs.is_empty(), "{away:?}");
    }
}

const HOLES: HoleSpec = HoleSpec { d0: 22.0, member_d0: None, edge: 30.0, pitch: 60.0, end_clear: 30.0, lines: Lines::One, band: Band::Flat };

/// The holes of `spec` on `ms` laid out by `outline_spec`, as (member, along, across).
fn hole_list(ms: &[Member], outline_spec: &OutlineSpec, spec: &HoleSpec) -> Vec<(usize, f64, f64)> {
    let o = outline(ms, outline_spec).unwrap();
    holes(ms, &o.boundary, spec).unwrap().iter().map(|h| (h.member, h.along, h.across)).collect()
}

fn assert_holes(got: &[(usize, f64, f64)], want: &[(usize, f64, f64)]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-3 && (g.2 - w.2).abs() < 1e-3, "{got:?} vs {want:?}");
    }
}

/// `alongs` on `member`'s axis.
fn on_axis(member: usize, alongs: &[f64]) -> Vec<(usize, f64, f64)> {
    alongs.iter().map(|&a| (member, a, 0.0)).collect()
}

#[test]
fn k_one_line() {
    let ms = k();
    let got = hole_list(&ms, &STRAIGHT, &HOLES);
    let mut want = on_axis(0, &[-210.0, -150.0, -90.0, -30.0, 30.0, 90.0, 150.0, 210.0]);
    want.extend(on_axis(1, &[135.5, 195.5]));
    want.extend(on_axis(2, &[135.5, 195.5]));
    assert_holes(&got, &want);
    let o = outline(&ms, &STRAIGHT).unwrap();
    let hs = holes(&ms, &o.boundary, &HOLES).unwrap();
    let h = hs.iter().find(|h| h.member == 1).unwrap();
    assert!((h.at.x - 135.5 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{h:?}");
    assert!((h.at.y - 135.5 * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-3, "{h:?}");
}

#[test]
fn k_one_line_with_setback_and_cutback() {
    let spec = OutlineSpec { setback: 8.0, cutback: 15.0, ..STRAIGHT };
    let got = hole_list(&k(), &spec, &HOLES);
    let mut want = on_axis(0, &[-210.0, -150.0, -90.0, -30.0, 30.0, 90.0, 150.0, 210.0]);
    want.extend(on_axis(1, &[133.75, 193.75]));
    want.extend(on_axis(2, &[133.75, 193.75]));
    assert_holes(&got, &want);
}

fn two_lines(staggered: bool) -> HoleSpec {
    HoleSpec { lines: Lines::Two { gauge: 55.0, staggered }, ..HOLES }
}

#[test]
fn k_two_lines_staggered() {
    let got = hole_list(&k(), &STRAIGHT, &two_lines(true));
    let mut want: Vec<(usize, f64, f64)> = [-180.0, -120.0, -60.0, 0.0, 60.0, 120.0, 180.0].iter().map(|&a| (0, a, 27.5)).collect();
    want.extend([
        (1, 146.5, -27.5),
        (1, 206.5, -27.5),
        (1, 116.5, 27.5),
        (1, 176.5, 27.5),
        (2, 146.5, 27.5),
        (2, 206.5, 27.5),
        (2, 116.5, -27.5),
        (2, 176.5, -27.5),
    ]);
    assert_holes(&got, &want);
}

#[test]
fn k_two_lines_opposite() {
    let got = hole_list(&k(), &STRAIGHT, &two_lines(false));
    assert_holes(&got, &[(1, 105.5, 27.5), (1, 165.5, 27.5), (1, 165.5, -27.5), (2, 165.5, 27.5), (2, 105.5, -27.5), (2, 165.5, -27.5)]);
}

#[test]
fn a_band_narrower_than_the_hole_gives_no_holes() {
    let mut ms = k();
    ms[0].flat = 20.0;
    let got = hole_list(&ms, &STRAIGHT, &HOLES);
    assert!(got.iter().all(|h| h.0 != 0), "{got:?}");
}

#[test]
fn hostile_hole_numbers_are_refused() {
    let ms = k();
    let o = outline(&ms, &STRAIGHT).unwrap();
    for spec in [
        HoleSpec { pitch: 0.0, ..HOLES },
        HoleSpec { pitch: -1.0, ..HOLES },
        HoleSpec { pitch: f64::NAN, ..HOLES },
        HoleSpec { d0: f64::NAN, ..HOLES },
        HoleSpec { edge: f64::INFINITY, ..HOLES },
        HoleSpec { lines: Lines::Two { gauge: 0.0, staggered: true }, ..HOLES },
        HoleSpec { pitch: 5e-324, ..HOLES },
        HoleSpec { pitch: 10.0, ..HOLES },
        HoleSpec { d0: 0.5, ..HOLES },
    ] {
        assert!(holes(&ms, &o.boundary, &spec).is_err(), "{spec:?}");
    }
}

#[test]
fn holes_follow_a_sideways_axis() {
    let mut ms = k();
    ms[0].side = 10.0;
    let o = outline(&ms, &STRAIGHT).unwrap();
    let spec = HoleSpec { pitch: 50.0, ..HOLES };
    let hs = holes(&ms, &o.boundary, &spec).unwrap();
    // Clear of the chord moved 10 mm up, each brace's run starts past 117.5 (so a sign error
    // in the chord's side would add a hole there).
    for i in [1, 2] {
        let alongs: Vec<f64> = hs.iter().filter(|h| h.member == i).map(|h| h.along).collect();
        assert_reaches(&alongs, &[147.5, 197.5]);
    }
    let (chord, braces): (Vec<&Hole>, Vec<&Hole>) = hs.iter().partition(|h| h.member == 0);
    assert!(!chord.is_empty() && !braces.is_empty(), "{hs:?}");
    for h in chord {
        assert!(h.across.abs() < 1e-9 && (h.at.y - 10.0).abs() < 1e-9, "{h:?}");
    }
    // Clear of the moved chord's body: half its width plus end_clear.
    for h in braces {
        assert!((h.at.y - 10.0).abs() >= 80.0 - 1e-9, "{h:?}");
    }
}

#[test]
fn holes_keep_clear_of_an_arc_edge() {
    // A full r = 260 circle: on y = 0 the run is |x| <= 230 (edge 30) and |x| >= 80 (clear of
    // the other member's half width 50 by 30), so [80, 230] each side, 3 holes centred in each.
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let got = hole_list(&ms, &ARC, &HOLES);
    let alongs = [-215.0, -155.0, -95.0, 95.0, 155.0, 215.0];
    let mut want = on_axis(0, &alongs);
    want.extend(on_axis(1, &alongs));
    assert_holes(&got, &want);
}

#[test]
fn a_run_takes_at_most_its_cap() {
    let ms = [m(0.0, true, 0.0, 1500.0), m(90.0, false, 0.0, 260.0)];
    let spec = HoleSpec { d0: 1.0, member_d0: None, edge: 1.0, pitch: 1.0, end_clear: 1.0, ..HOLES };
    let got = hole_list(&ms, &STRAIGHT, &spec);
    let chord: Vec<f64> = got.iter().filter(|h| h.0 == 0).map(|h| h.1).collect();
    assert_eq!(chord.len(), MAX_HOLES_PER_RUN, "{chord:?}");
    assert!(chord.iter().all(|a| a.is_finite()), "{chord:?}");
    // The run is symmetric about J, and so are its capped holes.
    let (lo, hi) = (chord[0], chord[chord.len() - 1]);
    assert!((lo + hi).abs() < 1e-9, "{chord:?}");
}

#[test]
fn staggered_lines_on_a_cross_place_each_centre_once() {
    // Each line has a run either side of the other member, [-190, -80] and [80, 190]: every
    // source run's phase used to be applied to every run of the other line. At pitch 90 the
    // source holes are -180/-90 and 90/180, the two stagger bases -135 and 135 are three pitches
    // apart, and -135 and 135 came out twice; at pitch 60 the bases are half a pitch out of step,
    // and holes came out 30 mm apart.
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    for pitch in [90.0, 60.0] {
        let hs = holes(&ms, &o.boundary, &HoleSpec { pitch, ..two_lines(true) }).unwrap();
        assert!(hs.iter().any(|h| h.along < 0.0) && hs.iter().any(|h| h.along > 0.0), "{hs:?}");
        // Every centre distinct, and along one line a pitch or more from any other.
        for (i, a) in hs.iter().enumerate() {
            for b in &hs[i + 1..] {
                assert!(a.member != b.member || a.at.distance(b.at) > 1e-6, "{a:?} twice in {hs:?}");
                let same_line = a.member == b.member && (a.across - b.across).abs() < 1e-9;
                assert!(!same_line || (a.along - b.along).abs() >= pitch - 1e-9, "{a:?} and {b:?} in {hs:?}");
            }
        }
    }
}

#[test]
fn a_notch_across_one_staggered_line_keeps_the_other_line_out_of_step() {
    // A notch from the top across the upper line only: the upper line has two runs whose holes
    // are out of step (-30 and 40 apart from a pitch multiple), the lower line one run beside
    // both, taking the left run's phase. Beside the right run its holes would come 20 mm along
    // from the upper ones (and used to).
    let pts = [(-300.0, -60.0), (300.0, -60.0), (300.0, 60.0), (20.0, 60.0), (20.0, 10.0), (0.0, 10.0), (0.0, 60.0), (-300.0, 60.0)];
    let boundary = Loop2 {
        segs: pts
            .iter()
            .zip(pts.iter().cycle().skip(1))
            .map(|(&(ax, ay), &(bx, by))| Seg2::Line { a: Point2::new(ax, ay), b: Point2::new(bx, by) })
            .collect(),
    };
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let spec = HoleSpec { edge: 5.0, end_clear: 0.0, ..two_lines(true) };
    let hs = holes(&ms, &boundary, &spec).unwrap();
    let line = |across: f64| -> Vec<f64> { hs.iter().filter(|h| h.member == 0 && (h.across - across).abs() < 1e-9).map(|h| h.along).collect() };
    let (upper, lower) = (line(27.5), line(-27.5));
    assert!(upper.iter().any(|&a| a < 0.0) && upper.iter().any(|&a| a > 20.0), "{upper:?}");
    // The lower line keeps its holes beside the left run; beside the right one, out of step by
    // 10 mm, every one of them would come within half a pitch, so none is left there.
    assert!(lower.iter().any(|&a| a < 0.0), "{lower:?}");
    for b in &lower {
        for a in &upper {
            assert!((a - b).abs() >= 30.0 - 1e-9, "{b} beside {a}: {upper:?} {lower:?}");
        }
    }
}

#[test]
fn a_branch_starting_past_j_keeps_its_holes_on_its_body() {
    // The branch's body starts 250 mm up: its holes keep the edge distance from its end.
    let ms = [m(0.0, true, 0.0, 600.0), m(90.0, false, 250.0, 600.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let hs = holes(&ms, &o.boundary, &HOLES).unwrap();
    let branch: Vec<&Hole> = hs.iter().filter(|h| h.member == 1).collect();
    assert!(!branch.is_empty(), "{hs:?}");
    for h in branch {
        assert!(h.along >= 250.0 + HOLES.edge - 1e-9, "{h:?}");
    }
    // A branch starting past its search's far end gets no holes, and no huge loop.
    let far = [m(0.0, true, 0.0, 260.0), m(90.0, false, 1500.0, 260.0)];
    let o = outline(&t(260.0), &STRAIGHT).unwrap();
    assert!(holes(&far, &o.boundary, &HOLES).unwrap().iter().all(|h| h.member == 0));
}

#[test]
fn a_notch_between_two_samples_holds_no_hole() {
    // A 600 mm plate with a 0.3 mm notch from its top down across the chord's hole line, between
    // the samples at 150 and 150.5. The run on y = 0 is [-299.5, 300] and its centres sit at
    // 30.25 + 60 i: one at 150.25, in the notch.
    let p = |x, y| Point2::new(x, y);
    let (a, b) = (150.1, 150.4);
    let pts = [p(-299.75, -60.0), p(300.25, -60.0), p(300.25, 60.0), p(b, 60.0), p(b, -30.0), p(a, -30.0), p(a, 60.0), p(-299.75, 60.0)];
    let boundary = Loop2 { segs: pts.iter().zip(pts.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let spec = HoleSpec { edge: 0.05, end_clear: 0.0, ..HOLES };
    let hs = holes(&ms, &boundary, &spec).unwrap();
    let chord: Vec<&Hole> = hs.iter().filter(|h| h.member == 0).collect();
    assert_eq!(chord.len(), 9, "{chord:?}");
    // Every hole passes the containment and edge test (end_clear is 0), and none is in the notch.
    for h in &hs {
        assert!(!(a..=b).contains(&h.at.x), "{h:?} in the notch");
        let edge = boundary.segs.iter().map(|s| plate_layout::seg_distance(s, h.at)).fold(f64::INFINITY, f64::min);
        assert!(boundary.contains(h.at) && edge >= spec.edge - 1e-9, "{h:?}");
    }
}

fn poly_loop(pts: &[(f64, f64)]) -> Loop2 {
    let segs =
        pts.iter().zip(pts.iter().cycle().skip(1)).map(|(&(ax, ay), &(bx, by))| Seg2::Line { a: Vec2::new(ax, ay), b: Vec2::new(bx, by) }).collect();
    Loop2 { segs }
}

/// A 3-member corner with a coped 32.7° diagonal (40x40 tubes, reach 100, edge/end_clear 8,
/// pitch 20): using actual trimmed/coped faces, the diagonal no longer projects a phantom
/// rectangle across the bottom chord or vertical post, and the continuous chord takes holes
/// past J into the corner.
#[test]
fn coped_diagonal_face_does_not_block_corner_chord_or_post() {
    let tube = |deg: f64, start: f64| Member {
        dir: Vec2::new(det::cos(deg.to_radians()), det::sin(deg.to_radians())),
        side: 0.0,
        width: 40.0,
        flat: 28.0,
        through: false,
        start,
        reach: 100.0,
        ends: None,
    };
    let ang = det::atan2(300.0, 466.5).to_degrees();
    // Chord along +X running through to x = -20; post along +Y butted at y = +20; diagonal coped outside x >= 20, y >= 20.
    let ms = [tube(0.0, -20.0), tube(90.0, 20.0), tube(ang, 25.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let spec = HoleSpec { d0: 8.0, member_d0: None, edge: 8.0, pitch: 20.0, end_clear: 8.0, lines: Lines::One, band: Band::Flat };
    let d = ms[2].dir;
    let n = Vec2::new(-d.y, d.x);
    // Actual top flat faces (half-flat = 14) of the 3 trimmed/coped tubes:
    let chord_face = poly_loop(&[(-20.0, -14.0), (500.0, -14.0), (500.0, 14.0), (-20.0, 14.0)]);
    let post_face = poly_loop(&[(-14.0, 20.0), (14.0, 20.0), (14.0, 300.0), (-14.0, 300.0)]);
    // Diagonal face truncated by y >= 20 and x >= 20:
    let diag_at = |t: f64, s: f64| d * t + n * s;
    let far_lo = diag_at(400.0, -14.0);
    let far_hi = diag_at(400.0, 14.0);
    let t_bot = (20.0 + 14.0 * d.x) / d.y;
    let t_top = (20.0 + 14.0 * d.y) / d.x;
    let diag_face = poly_loop(&[
        (diag_at(t_bot, -14.0).x, diag_at(t_bot, -14.0).y),
        (far_lo.x, far_lo.y),
        (far_hi.x, far_hi.y),
        (diag_at(t_top, 14.0).x, diag_at(t_top, 14.0).y),
        (20.0, 20.0),
    ]);
    let faces = vec![vec![chord_face], vec![post_face], vec![diag_face]];
    let hs = holes_on_faces(&ms, &faces, &o.boundary, &spec).unwrap();
    let chord: Vec<f64> = hs.iter().filter(|h| h.member == 0).map(|h| h.along).collect();
    let post: Vec<f64> = hs.iter().filter(|h| h.member == 1).map(|h| h.along).collect();
    let diag: Vec<f64> = hs.iter().filter(|h| h.member == 2).map(|h| h.along).collect();
    // Chord runs all the way into the corner ([-12, 87.5] -> 5 holes, including t < 0!).
    assert_eq!(chord.len(), 5, "chord={chord:?}");
    assert!(chord[0] < 0.0, "expected a corner hole past J: {chord:?}");
    // Post starts right past chord's face (y >= 28 -> 3 holes).
    assert_eq!(post.len(), 3, "post={post:?}");
    assert!(post[0] < 40.0, "post={post:?}");
    // Diagonal is centred in its valid run, closer to the chord than packing at the outer edge.
    assert_eq!(diag.len(), 2, "diag={diag:?}");
    assert!(diag[0] < 65.0, "diag={diag:?}");
}

/// Two 40x40 tubes mitred at 45° clear the mitre seam at 8*sqrt(2) ≈ 11.3 mm instead of 28 mm.
#[test]
fn mitred_corner_clears_actual_mitre_seam() {
    let tube = |deg: f64| Member {
        dir: Vec2::new(det::cos(deg.to_radians()), det::sin(deg.to_radians())),
        side: 0.0,
        width: 40.0,
        flat: 28.0,
        through: false,
        start: -20.0,
        reach: 100.0,
        ends: None,
    };
    let ms = [tube(0.0), tube(90.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let spec = HoleSpec { d0: 8.0, member_d0: None, edge: 8.0, pitch: 20.0, end_clear: 8.0, lines: Lines::One, band: Band::Flat };
    // Mitre line x = y cuts both faces cleanly.
    let f0 = poly_loop(&[(-14.0, -14.0), (400.0, -14.0), (400.0, 14.0), (14.0, 14.0)]);
    let f1 = poly_loop(&[(-14.0, -14.0), (14.0, 14.0), (14.0, 400.0), (-14.0, 400.0)]);
    let hs = holes_on_faces(&ms, &[vec![f0], vec![f1]], &o.boundary, &spec).unwrap();
    let a: Vec<f64> = hs.iter().filter(|h| h.member == 0).map(|h| h.along).collect();
    let b: Vec<f64> = hs.iter().filter(|h| h.member == 1).map(|h| h.along).collect();
    // Run is [11.5, 68.5] (57 mm) -> 3 centred holes at [20.0, 40.0, 60.0] on each tube.
    assert_reaches(&a, &[20.0, 40.0, 60.0]);
    assert_reaches(&b, &[20.0, 40.0, 60.0]);
}

/// A tube's own cut end keeps `edge` from its holes even where `end_clear` is smaller: the mitre
/// line x = y of two mitred tubes, with edge 12 and end clearance 4.
#[test]
fn a_cut_end_keeps_the_edge_distance_when_end_clear_is_smaller() {
    let tube = |deg: f64| Member {
        dir: Vec2::new(det::cos(deg.to_radians()), det::sin(deg.to_radians())),
        side: 0.0,
        width: 40.0,
        flat: 28.0,
        through: false,
        start: -20.0,
        reach: 100.0,
        ends: None,
    };
    let ms = [tube(0.0), tube(90.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let spec = HoleSpec { d0: 8.0, member_d0: None, edge: 12.0, pitch: 20.0, end_clear: 4.0, lines: Lines::One, band: Band::Flat };
    let f0 = poly_loop(&[(-14.0, -14.0), (400.0, -14.0), (400.0, 14.0), (14.0, 14.0)]);
    let f1 = poly_loop(&[(-14.0, -14.0), (14.0, 14.0), (14.0, 400.0), (-14.0, 400.0)]);
    let hs = holes_on_faces(&ms, &[vec![f0], vec![f1]], &o.boundary, &spec).unwrap();
    assert!(!hs.is_empty(), "{hs:?}");
    for h in &hs {
        // Distance from the mitre line x = y.
        let d = (h.at.x - h.at.y).abs() / 2f64.sqrt();
        assert!(d >= spec.edge - 1e-6, "{h:?} is {d} from its cut end");
    }
}

/// Overlapping (untrimmed) member faces still enforce `end_clear` against each other.
#[test]
fn untrimmed_overlapping_faces_still_respect_end_clear() {
    let tube = |deg: f64| Member {
        dir: Vec2::new(det::cos(deg.to_radians()), det::sin(deg.to_radians())),
        side: 0.0,
        width: 40.0,
        flat: 28.0,
        through: false,
        start: -20.0,
        reach: 100.0,
        ends: None,
    };
    let ms = [tube(0.0), tube(90.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let spec = HoleSpec { d0: 8.0, member_d0: None, edge: 8.0, pitch: 20.0, end_clear: 8.0, lines: Lines::One, band: Band::Flat };
    let f0 = poly_loop(&[(-20.0, -14.0), (400.0, -14.0), (400.0, 14.0), (-20.0, 14.0)]);
    let f1 = poly_loop(&[(-14.0, -20.0), (14.0, -20.0), (14.0, 400.0), (-14.0, 400.0)]);
    let hs = holes_on_faces(&ms, &[vec![f0], vec![f1]], &o.boundary, &spec).unwrap();
    assert!(hs.iter().all(|h| h.along >= 28.0 - 1e-6), "{hs:?}");
}

const FIT_OUTLINE: OutlineSpec = OutlineSpec { setback: 8.0, cutback: 15.0, ..STRAIGHT };

fn assert_reaches(got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!((g - w).abs() < 1e-3, "{got:?} vs {want:?}");
    }
}

#[test]
fn k_fit_two_three_four() {
    for (n, want) in [(2, [100.0, 240.0, 240.0]), (3, [100.0, 320.0, 320.0]), (4, [105.0, 400.0, 400.0])] {
        let fit = fit_reaches(&k(), &FIT_OUTLINE, &HOLES, &[n; 3]).unwrap();
        assert_reaches(&fit.reaches, &want);
        assert!(fit.short.is_empty(), "{fit:?}");
    }
}

#[test]
fn an_impossible_count_is_reported_short() {
    // At 1500 mm the chord takes 3 holes at this pitch and each branch 2. (At pitch 600 the
    // chord gets its 4 at 925 mm once the branches reach 1500 mm, so only they'd be short.)
    let spec = HoleSpec { pitch: 1000.0, ..HOLES };
    let fit = fit_reaches(&k(), &FIT_OUTLINE, &spec, &[4; 3]).unwrap();
    assert_eq!(fit.short, [0, 1, 2]);
    assert_reaches(&fit.reaches, &[MAX_REACH; 3]);
}

#[test]
fn counts_must_match_members() {
    assert!(fit_reaches(&k(), &FIT_OUTLINE, &HOLES, &[2, 2]).is_err());
    assert!(fit_reaches(&k(), &FIT_OUTLINE, &HOLES, &[2; 4]).is_err());
    let over = MAX_HOLES_PER_RUN + 1;
    assert!(fit_reaches(&k(), &FIT_OUTLINE, &HOLES, &[2, over, 2]).is_err());
}

#[test]
fn every_member_not_short_has_its_count_on_the_fitted_plate() {
    // On a T at pitch 50, the branch's climb after the chord's moves the chord's edges: the chord
    // once kept its 3 holes on the climb but had 2 on the plate returned.
    let ms = t(260.0);
    let spec = HoleSpec { pitch: 50.0, ..HOLES };
    let counts = [3, 1];
    let fit = fit_reaches(&ms, &FIT_OUTLINE, &spec, &counts).unwrap();
    let mut fitted = ms.clone();
    for (m, &r) in fitted.iter_mut().zip(&fit.reaches) {
        m.reach = r;
    }
    let o = outline(&fitted, &FIT_OUTLINE).unwrap();
    let hs = holes(&fitted, &o.boundary, &spec).unwrap();
    for (i, &n) in counts.iter().enumerate() {
        let got = hs.iter().filter(|h| h.member == i).count();
        assert_eq!(got < n, fit.short.contains(&i), "member {i}: {got} of {n} in {fit:?}");
    }
    assert!(fit.short.is_empty(), "{fit:?}");
}

fn t(reach: f64) -> Vec<Member> {
    vec![m(0.0, true, 0.0, reach), m(90.0, false, 0.0, reach)]
}

#[test]
fn edge_runs_on_a_t_plate() {
    let r = 32500f64.sqrt();
    let ms = t(100.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(100.0, -50.0), (0.0, 100.0), (-100.0, -50.0)]);
    let e = edge_runs(&ms, &o.boundary).unwrap();
    assert_eq!(e.runs.len(), 1, "{e:?}");
    let run = &e.runs[0];
    assert!(run.closed, "{run:?}");
    let want = 200.0 + 2.0 * r;
    assert!((run.length - want).abs() < 1e-3, "{} vs {want}", run.length);
    assert!((want - 560.5551).abs() < 1e-4);
    let segs = Loop2 { segs: run.segs.clone() };
    assert!(segs.is_closed(1e-9), "{run:?}");
    let per = [200.0 + 4.0 / 3.0 * r, 2.0 / 3.0 * r];
    assert!((per[0] - 440.3701).abs() < 1e-4 && (per[1] - 120.1850).abs() < 1e-4);
    assert_reaches(&e.per_member, &per);
}

#[test]
fn overhang_runs_on_a_t_plate() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    let runs = overhang_runs(&ms, &o.boundary).unwrap();
    let of = |i: usize| -> Vec<&OverhangRun> { runs.iter().filter(|r| r.member == i).collect() };
    let chord: f64 = 260.0 * 210.0 / 310.0 - 50.0;
    let branch: f64 = 260.0 - 310.0 * 50.0 / 260.0 - 50.0;
    assert!((chord - 126.1290).abs() < 1e-4 && (branch - 150.3846).abs() < 1e-4);
    for (i, want) in [(0, chord), (1, branch)] {
        let got = of(i);
        assert_eq!(got.len(), 2, "{runs:?}");
        for r in got {
            let seg_len = r.seg.start().distance(r.seg.end());
            assert!((r.length - want).abs() < 1e-3, "{} vs {want}", r.length);
            assert!((seg_len - want).abs() < 1e-3, "{seg_len} vs {want}");
        }
    }
    // The chord's bottom side lies on the plate's edge.
    for r in of(0) {
        for p in [r.seg.start(), r.seg.end()] {
            assert!((p.y - 50.0).abs() < 1e-9, "{r:?}");
        }
    }
}

#[test]
fn contact_areas_on_a_t_plate() {
    let ms = t(100.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    for (i, want) in [(0, 13333.3333), (1, 6250.0)] {
        let s = contact_area(&ms, i, &o.boundary).unwrap();
        assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    }
    assert!(contact_area(&ms, 2, &o.boundary).is_err());
}

#[test]
fn contact_area_on_an_arc() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let o = outline(&ms, &ARC).unwrap();
    let r: f64 = 260.0;
    let want = 2.0 * (50.0 * (r * r - 2500.0).sqrt() + r * r * det::asin(50.0 / r));
    for i in 0..2 {
        let s = contact_area(&ms, i, &o.boundary).unwrap();
        assert!(((s - want) / want).abs() < 1e-6, "{s} vs {want}");
    }
}

#[test]
fn branch_packer_stops_at_the_chord() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    let y50: f64 = -50.0 + 310.0 * 210.0 / 260.0;
    assert!((y50 - 200.3846).abs() < 1e-4);
    let want = 100.0 * (y50 - 50.0) + 2.0 * (0.5 * 50.0 * (260.0 - y50));
    assert!((want - 18019.23).abs() < 1e-2);
    let ps = packer_region(&ms, 1, &[0.0, 10.0], &o.boundary).unwrap();
    assert_eq!(ps.len(), 1, "{ps:?}");
    let p = &ps[0];
    let s = area(p);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    for (x, y) in corners(p) {
        assert!(x.abs() <= 50.0 + 1e-9 && y >= 50.0 - 1e-9, "{p:?}");
    }
    let has = |cx: f64, cy: f64| corners(p).iter().any(|&(x, y)| (x - cx).abs() < 1e-3 && (y - cy).abs() < 1e-3);
    for (cx, cy) in [(50.0, 50.0), (50.0, y50), (0.0, 260.0), (-50.0, y50), (-50.0, 50.0)] {
        assert!(has(cx, cy), "{p:?}");
    }
    assert!(packer_region(&ms, 0, &[0.0, 10.0], &o.boundary).unwrap().is_empty());
}

#[test]
fn chord_packer_goes_round_a_deeper_branch() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    let band: f64 = 52000.0 - 2.0 * (260.0 / 310.0) * 5000.0;
    assert!((band - 43612.9032).abs() < 1e-4);
    let want = band - 5000.0;
    let ps = packer_region(&ms, 0, &[10.0, 0.0], &o.boundary).unwrap();
    assert_eq!(ps.len(), 3, "{ps:?}");
    let areas: Vec<f64> = ps.iter().map(area).collect();
    let total: f64 = areas.iter().sum();
    assert!((total - want).abs() < 1e-3, "{total} vs {want}");
    // Left of the branch, right of it, and its band behind its start.
    assert!((areas[0] - areas[1]).abs() < 1e-3, "{areas:?}");
    assert!((areas[2] - 5000.0).abs() < 1e-3, "{areas:?}");
    for (x, y) in corners(&ps[2]) {
        assert!(x.abs() <= 50.0 + 1e-9 && (-50.0 - 1e-9..=1e-9).contains(&y), "{ps:?}");
    }
}

#[test]
fn crossing_chords_split_into_two() {
    let ms = [m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    // The diamond's width at height y is 2 (260 - |y|).
    let want = 2.0 * 2.0 * (260.0 * 50.0 - 0.5 * 50.0 * 50.0) - 100.0 * 100.0;
    let ps = packer_region(&ms, 0, &[10.0, 0.0], &o.boundary).unwrap();
    assert_eq!(ps.len(), 2, "{ps:?}");
    let total: f64 = ps.iter().map(area).sum();
    assert!((total - want).abs() < 1e-3, "{total} vs {want}");
    let a = corners(&ps[0]);
    let b = corners(&ps[1]);
    assert_eq!(a.len(), b.len(), "{ps:?}");
    for &(x, y) in &a {
        let mirrored = b.iter().any(|&(bx, by)| (bx + x).abs() < 1e-3 && (by - y).abs() < 1e-3);
        assert!(mirrored, "{ps:?}");
    }
}

#[test]
fn equal_gaps_go_to_the_lower_member() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    // The chord keeps its whole band.
    let ps = packer_region(&ms, 0, &[10.0, 10.0], &o.boundary).unwrap();
    assert_eq!(ps.len(), 1, "{ps:?}");
    let want = contact_area(&ms, 0, &o.boundary).unwrap();
    let s = area(&ps[0]);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    // The branch loses the 100 x 50 of its band on the chord.
    let ps = packer_region(&ms, 1, &[10.0, 10.0], &o.boundary).unwrap();
    assert_eq!(ps.len(), 1, "{ps:?}");
    let want = contact_area(&ms, 1, &o.boundary).unwrap() - 5000.0;
    let s = area(&ps[0]);
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
    for (_, y) in corners(&ps[0]) {
        assert!(y >= 50.0 - 1e-9, "{ps:?}");
    }
}

#[test]
fn thin_gaps_get_no_packer() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert!(packer_region(&ms, 1, &[0.0, 0.4], &o.boundary).unwrap().is_empty());
}

#[test]
fn gaps_must_match_members() {
    let ms = t(260.0);
    let o = outline(&ms, &STRAIGHT).unwrap();
    for gaps in [&[10.0][..], &[0.0, 10.0, 10.0], &[-1.0, 10.0], &[0.0, f64::NAN], &[0.0, f64::INFINITY]] {
        assert!(packer_region(&ms, 1, gaps, &o.boundary).is_err(), "{gaps:?}");
    }
    assert!(packer_region(&ms, 2, &[0.0, 10.0], &o.boundary).is_err());
}

#[test]
fn plate_region_has_a_hole_per_hole() {
    let ms = k();
    let o = outline(&ms, &STRAIGHT).unwrap();
    let hs = holes(&ms, &o.boundary, &HOLES).unwrap();
    assert_eq!(hs.len(), 12);
    let r = plate_region(&o.boundary, &hs, 22.0).unwrap();
    assert_eq!(r.outer, o.boundary);
    assert_eq!(r.holes.len(), 12);
    for (l, h) in r.holes.iter().zip(&hs) {
        match l.segs[..] {
            [Seg2::Arc { center, radius, sweep, .. }] => {
                assert_eq!(center, h.at);
                assert!((radius - 11.0).abs() < 1e-12, "{l:?}");
                assert!((sweep + TAU).abs() < 1e-12, "{l:?}");
            }
            _ => panic!("{l:?}"),
        }
    }
    assert_eq!(hole_loops(&hs, 22.0).unwrap(), r.holes);
    let s = r.outer.signed_area() + r.holes.iter().map(|h| h.signed_area()).sum::<f64>();
    let want = 103792.8066 - 12.0 * PI * 11.0 * 11.0;
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
}

/// A hole at `(x, y)` on member 0.
fn hole_at(x: f64, y: f64) -> Hole {
    Hole { at: Vec2::new(x, y), member: 0, along: x, across: y }
}

/// The reason `plate_region` refuses `holes` on `boundary` with, at d0 22.
fn region_refusal(boundary: &Loop2, holes: &[Hole]) -> &'static str {
    match plate_region(boundary, holes, 22.0) {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_hole_off_the_edge_is_refused() {
    let o = outline(&k(), &STRAIGHT).unwrap();
    let edge = "edge distance must be more than half the hole";
    // 10 mm from the bottom edge, under the 11 mm radius.
    assert_eq!(region_refusal(&o.boundary, &[hole_at(0.0, -40.0)]), edge);
    // Exactly the radius from it: the circle touches the edge.
    assert_eq!(region_refusal(&o.boundary, &[hole_at(0.0, -39.0)]), edge);
    assert_eq!(region_refusal(&o.boundary, &[hole_at(0.0, -100.0)]), "a hole centre outside the plate");
    assert_eq!(region_refusal(&o.boundary.reversed(), &[]), "the plate outline must run counter-clockwise");
}

#[test]
fn an_outline_whose_area_overflows_is_refused() {
    // Finite corners whose area overflows to a NaN: refused, not taken as a plate.
    let c = 1e308;
    let corners = [Point2::new(-c, -c), Point2::new(c, -c), Point2::new(c, c), Point2::new(-c, c)];
    let square = Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    assert!(square.signed_area().is_nan());
    assert_eq!(region_refusal(&square, &[]), "the plate outline must run counter-clockwise");
}

/// A member laid along x, its body running `along`.
fn laid_along(through: bool, along: (f64, f64)) -> Laid {
    let member = Member { dir: Vec2::new(1.0, 0.0), side: 0.0, width: 100.0, flat: 80.0, through, start: along.0, reach: 260.0, ends: None };
    Laid { member, along, top: 0.0, bottom: -100.0 }
}

#[test]
fn a_packer_piece_stops_where_its_member_does() {
    let corners = [Point2::new(-300.0, -50.0), Point2::new(300.0, -50.0), Point2::new(300.0, 50.0), Point2::new(-300.0, 50.0)];
    let band = Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    let span = |l: &Loop2| {
        let xs: Vec<f64> = l
            .segs
            .iter()
            .flat_map(|s| match *s {
                Seg2::Line { a, b } => [a.x, b.x],
                _ => panic!("{s:?}"),
            })
            .collect();
        (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max))
    };
    // A branch whose body ends at 170: cut there. A through member ending either way: cut both.
    let piece = trim_packer(&band, &laid_along(false, (50.0, 170.0))).unwrap().unwrap();
    let (lo, hi) = span(&piece);
    assert!((lo + 300.0).abs() < 1e-9 && (hi - 170.0).abs() < 1e-9, "{piece:?}");
    let piece = trim_packer(&band, &laid_along(true, (-120.0, 170.0))).unwrap().unwrap();
    let (lo, hi) = span(&piece);
    assert!((lo + 120.0).abs() < 1e-9 && (hi - 170.0).abs() < 1e-9, "{piece:?}");
    assert_eq!(trim_packer(&band, &laid_along(false, (400.0, 500.0))).unwrap().map(|p| span(&p)), Some((-300.0, 300.0)));
    assert_eq!(trim_packer(&band, &laid_along(true, (400.0, 500.0))).unwrap(), None);
    // Two lobes meeting at a point: not one simple loop, so refused rather than extruded.
    let pts = [(0.0, 0.0), (-100.0, 50.0), (-100.0, -50.0), (0.0, 0.0), (100.0, -50.0), (100.0, 50.0)].map(|(x, y)| Point2::new(x, y));
    let lobes = Loop2 { segs: pts.iter().zip(pts.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    let e = trim_packer(&lobes, &laid_along(true, (-1000.0, 1000.0))).unwrap_err();
    assert_eq!(e.reason, "not supported yet: a packer in two parts");
}

#[test]
fn holes_that_touch_or_overlap_are_refused() {
    let ms = k();
    let o = outline(&ms, &STRAIGHT).unwrap();
    let touching = HoleSpec { pitch: 22.0, ..HOLES };
    let overlapping = HoleSpec { lines: Lines::Two { gauge: 10.0, staggered: false }, ..HOLES };
    for spec in [touching, overlapping] {
        let hs = holes(&ms, &o.boundary, &spec).unwrap();
        assert_eq!(region_refusal(&o.boundary, &hs), "holes that overlap or touch", "{spec:?}");
    }
}

#[test]
fn hole_numbers_past_1e6_are_refused() {
    let hs = [hole_at(0.0, 0.0)];
    assert!(hole_loops(&hs, 1e300).is_err());
    assert!(hole_loops(&[hole_at(1e7, 0.0)], 22.0).is_err());
    assert!(hole_loops(&[hole_at(0.0, -1e7)], 22.0).is_err());
    assert!(hole_loops(&hs, 22.0).is_ok());
}

#[test]
fn open_side_corners_slide_onto_the_arc_along_their_edge() {
    // Kåsa's circle sits 0.334 mm off these corners: the chord's corners keep to its bottom
    // edge, y = -50, so the whole bottom edge is an edge run on the chord.
    let mut ms = k();
    ms[1].reach = 261.0;
    let o = outline(&ms, &ARC).unwrap();
    assert!(o.notes.is_empty(), "{o:?}");
    let c = corners(&o.boundary);
    let (first, last) = (c[0], c[c.len() - 1]);
    assert!((first.1 + 50.0).abs() < 1e-9 && (last.1 + 50.0).abs() < 1e-9, "{c:?}");
    let bottom = o.boundary.segs.last().unwrap();
    assert!(matches!(bottom, Seg2::Line { .. }), "{bottom:?}");
    let bottom_len = first.0 - last.0;
    // Each chord corner's arc up to the chord's top side edge, y = 50.
    let (right, left) = match (o.boundary.segs.first(), o.boundary.segs.get(2)) {
        (Some(&Seg2::Arc { center, radius, start, .. }), Some(&Seg2::Arc { start: s2, sweep: w2, .. })) => {
            let a50 = det::asin((50.0 - center.y) / radius);
            (radius * (a50 - start), radius * (s2 + w2 - (PI - a50)))
        }
        other => panic!("{other:?}"),
    };
    let e = edge_runs(&ms, &o.boundary).unwrap();
    let want = bottom_len + right + left;
    let got = e.per_member[0];
    assert!((got - want).abs() < 1e-3, "{got} vs {want}");
}

#[test]
fn a_far_meeting_point_across_an_open_gap_is_a_straight_edge() {
    // The outside edges of the 0° and 179.9° members meet near (11459, -50): too far, so the
    // edge across the gap runs straight from one corner to the other.
    let mut ms = vec![m(0.0, false, 0.0, 260.0), m(90.0, false, 0.0, 260.0), m(179.9, false, 0.0, 260.0)];
    ms[2].width = 60.0;
    ms[2].flat = 40.0;
    let o = outline(&ms, &STRAIGHT).unwrap();
    for (x, y) in corners(&o.boundary) {
        assert!(det::hypot(x, y) <= MAX_REACH + 100.0, "{:?}", o.boundary);
    }
    assert_eq!(o.boundary.segs.len(), 3, "{:?}", o.boundary);
    let a = 179.9f64.to_radians();
    let b = Point2::new(260.0 * det::cos(a), 260.0 * det::sin(a)) + Vec2::new(-det::sin(a), det::cos(a)) * 30.0;
    match o.boundary.segs.last() {
        Some(&Seg2::Line { a: p, b: q }) => {
            assert!(p.distance(b) < 1e-9 && q.distance(Point2::new(260.0, -50.0)) < 1e-9);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hostile_boundaries_are_refused() {
    let ms = t(100.0);
    let good = outline(&ms, &STRAIGHT).unwrap().boundary;
    let mut nan_end = good.clone();
    nan_end.segs[0] = Seg2::Line { a: Point2::new(f64::NAN, -50.0), b: Point2::new(0.0, 100.0) };
    let arc = |radius: f64| Loop2 { segs: vec![Seg2::Arc { center: Point2::new(0.0, 0.0), radius, start: 0.0, sweep: TAU }] };
    let wide = Loop2 { segs: vec![Seg2::Arc { center: Point2::new(0.0, 0.0), radius: 100.0, start: 0.0, sweep: 2.0 * TAU }] };
    for b in [nan_end, arc(0.0), arc(-100.0), arc(f64::INFINITY), wide] {
        let up = Vec2::new(0.0, 1.0);
        assert!(clip_half_plane(&b, Point2::new(0.0, 0.0), up).is_err(), "{b:?}");
        assert!(edge_runs(&ms, &b).is_err(), "{b:?}");
        assert!(holes(&ms, &b, &HOLES).is_err(), "{b:?}");
    }
}

#[test]
fn a_sliver_along_the_clip_line_is_no_plate() {
    // Kept: x <= y · 1.5e-10 in the square, a 1.5e-9 mm wide sliver along its left edge.
    let p = |x, y| Point2::new(x, y);
    let corners = [p(0.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)];
    let square = Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| Seg2::Line { a, b }).collect() };
    let sliver = clip_half_plane(&square, p(0.0, 0.0), Vec2::new(1.0, -1.5e-10)).unwrap();
    assert!(sliver.segs.is_empty(), "{sliver:?}");
}

#[test]
fn a_capped_run_stays_centred() {
    let got = centred((-700.0, 300.0), 1.0);
    assert_eq!(got.len(), MAX_HOLES_PER_RUN, "{got:?}");
    let (lo, hi) = (got[0], got[got.len() - 1]);
    assert!((lo + hi + 400.0).abs() < 1e-9, "{lo} {hi}");
}

#[test]
fn contact_area_follows_a_sideways_axis() {
    // The triangle (100, -40), (0, 100), (-100, -40) is 200 (100 - y) / 140 wide at height y;
    // the chord's band is -40 <= y <= 60.
    let mut ms = t(100.0);
    ms[0].side = 10.0;
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(100.0, -40.0), (0.0, 100.0), (-100.0, -40.0)]);
    let want: f64 = 200.0 / 140.0 * 9000.0;
    assert!((want - 12857.1429).abs() < 1e-4);
    let s = contact_area(&ms, 0, &o.boundary).unwrap();
    assert!((s - want).abs() < 1e-3, "{s} vs {want}");
}

#[test]
fn cutback_cuts_an_arc_corner_along_the_arc() {
    let spec = OutlineSpec { cutback: 15.0, ..ARC };
    let o = outline(&l(), &spec).unwrap();
    assert!(o.notes.is_empty(), "{o:?}");
    assert!(o.boundary.is_closed(1e-9), "{:?}", o.boundary);
    let d = 15.0 * 2f64.sqrt();
    assert!((d - 21.2132).abs() < 1e-4);
    let a = d / 310.0;
    let on_arc = Point2::new(-50.0 + 310.0 * det::cos(a), -50.0 + 310.0 * det::sin(a));
    let cut = o.boundary.segs.iter().find_map(|s| match *s {
        Seg2::Line { a: p, b: q } if p.distance(Point2::new(260.0 - d, -50.0)) < 1e-3 => Some(q),
        _ => None,
    });
    let q = cut.unwrap_or_else(|| panic!("{:?}", o.boundary));
    assert!(q.distance(on_arc) < 1e-3, "{q:?} vs {on_arc:?}");
}

/// Whether `l` is simple: flattened to chords, no two that aren't neighbours touch or cross.
fn is_simple(l: &Loop2) -> bool {
    let pts: Vec<Point2> = l.segs.iter().flat_map(|s| s.polyline(1e-2).into_iter().skip(1)).collect();
    let n = pts.len();
    let chord = |i: usize| (pts[i], pts[(i + 1) % n]);
    let on = |p: Point2, (a, b): (Point2, Point2)| plate_layout::seg_distance(&Seg2::Line { a, b }, p) <= 1e-9;
    (0..n).all(|i| {
        (i + 2..n).filter(|&j| (j + 1) % n != i).all(|j| {
            let (a, b) = chord(i);
            let (c, d) = chord(j);
            let crossing = plate_layout::lines_meet(a, b - a, c, d - c).is_some_and(|x| {
                let inside = |(p, q): (Point2, Point2)| (x - p).dot(q - p) > 0.0 && (x - q).dot(p - q) > 0.0;
                inside((a, b)) && inside((c, d))
            });
            !crossing && !on(a, chord(j)) && !on(b, chord(j)) && !on(c, chord(i)) && !on(d, chord(i))
        })
    })
}

#[test]
fn a_cutback_under_the_crossing_tolerance_cuts_nothing() {
    let tiny = outline(&k(), &OutlineSpec { cutback: 1e-7, ..STRAIGHT }).unwrap();
    assert_eq!(tiny.boundary, outline(&k(), &STRAIGHT).unwrap().boundary);
    // The sharp-corner cut-back too, with every cut corner counted sharp.
    let sharp = outline(&k(), &OutlineSpec { sharp_angle: 3.0, sharp_cutback: 1e-7, ..STRAIGHT }).unwrap();
    assert_eq!(sharp.boundary, outline(&k(), &STRAIGHT).unwrap().boundary);
}

const CROSSES: &str = "members offset so far from J that the plate crosses itself";

#[test]
fn a_branch_far_off_j_is_refused_rather_than_crossing() {
    // The 45° branch's corner moves to (1032.5, -665): the edge from it to the 135° corner would
    // cross the chord's bottom edge near x = 152.
    let mut ms = k();
    ms[1].side = -1200.0;
    assert_eq!(refusal(&ms), CROSSES);
}

#[test]
fn outlines_are_simple_loops() {
    // Every layout and outline spec the outline tests build: the plate functions take a boundary
    // as `outline` gives it, and don't check it for self-crossing.
    let mut sideways = k();
    sideways[0].side = 10.0;
    let mut open_side = k();
    open_side[1].reach = 261.0;
    let mut far = vec![m(0.0, false, 0.0, 260.0), m(90.0, false, 0.0, 260.0), m(179.9, false, 0.0, 260.0)];
    far[2].width = 60.0;
    far[2].flat = 40.0;
    let mut t_sideways = t(100.0);
    t_sideways[0].side = 10.0;
    let mut layouts =
        vec![k(), l(), t(100.0), t(260.0), vec![m(0.0, true, 0.0, 260.0), m(90.0, true, 0.0, 260.0)], sideways, open_side, far, t_sideways];
    // Axes far off J, on the chord and on a branch: `outline` refuses those that would cross.
    for base in [k(), t(260.0)] {
        for i in [0, 1] {
            for side in [-1500.0, -1200.0, -600.0, 600.0, 1200.0, 1500.0] {
                let mut ms = base.clone();
                ms[i].side = side;
                layouts.push(ms);
            }
        }
    }
    let with = |setback, cutback| OutlineSpec { setback, cutback, ..STRAIGHT };
    let specs = [
        STRAIGHT,
        ARC,
        with(8.0, 15.0),
        with(0.0, 400.0),
        with(49.0, 0.0),
        OutlineSpec { setback: 8.0, ..ARC },
        OutlineSpec { cutback: 15.0, ..ARC },
        // The sharp-corner cut-back final's own test uses.
        OutlineSpec { setback: 5.0, cutback: 5.0, sharp_angle: 30f64.to_radians(), sharp_cutback: 100.0, ..STRAIGHT },
    ];
    let (mut checked, mut crossing) = (0, 0);
    for ms in &layouts {
        for spec in &specs {
            // Some combinations are refused (a set-back of half a member's width, an outline
            // that would cross itself).
            match outline(ms, spec) {
                Ok(o) => {
                    assert!(is_simple(&o.boundary), "{ms:?} {spec:?}: {:?}", o.boundary);
                    checked += 1;
                }
                Err(e) => crossing += usize::from(e.reason == CROSSES),
            }
        }
    }
    assert!(checked >= 100 && crossing >= 1, "{checked} {crossing}");
}

#[test]
fn edge_runs_wrap_past_the_loop_start() {
    let ms = l();
    let o = outline(&ms, &STRAIGHT).unwrap();
    let e = edge_runs(&ms, &o.boundary).unwrap();
    let h = 100.0 * 2f64.sqrt();
    assert_eq!(e.runs.len(), 1, "{e:?}");
    let run = &e.runs[0];
    assert!(!run.closed, "{run:?}");
    let want: f64 = 620.0 + 2.0 * h;
    assert!((want - 902.8427).abs() < 1e-4);
    assert!((run.length - want).abs() < 1e-3, "{} vs {want}", run.length);
    // The 100 x 100 square both members cover counts for member 0.
    assert_reaches(&e.per_member, &[410.0 + h, 210.0 + h]);
}

/// The plane z = 50, x = (1, 0, 0), y = (0, 1, 0).
fn face() -> Frame {
    Frame { origin: [0.0, 0.0, 50.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }
}

fn p3(x: f64, y: f64, z: f64) -> Point3 {
    Point3::new(x, y, z)
}

fn chord() -> (Point3, Point3) {
    (p3(-500.0, 0.0, 0.0), p3(500.0, 0.0, 0.0))
}

/// The chord and two braces from `(0, y0, 0)` at 45° and 135°.
fn k_lines(y0: f64) -> Vec<(Point3, Point3)> {
    vec![chord(), (p3(0.0, y0, 0.0), p3(300.0, y0 + 300.0, 0.0)), (p3(0.0, y0, 0.0), p3(-300.0, y0 + 300.0, 0.0))]
}

/// `p` through `m` as `transform_matrix` applies it: column-major, translation in `m[3]`.
fn apply(m: &[[f64; 4]; 4], p: Point3) -> Point3 {
    let r = |i: usize| m[0][i] * p.x + m[1][i] * p.y + m[2][i] * p.z + m[3][i];
    p3(r(0), r(1), r(2))
}

#[test]
fn joint_frame_meets_at_the_lines() {
    let j = joint_frame(&face(), &k_lines(0.0)).unwrap();
    assert_eq!(j.frame.origin, [0.0, 0.0, 50.0]);
    assert_eq!(j.frame.x_axis, [1.0, 0.0, 0.0]);
    assert_eq!(j.frame.y_axis, [0.0, 1.0, 0.0]);
    let z = j.frame.to_plane().normal();
    assert!(z.distance(Vec3::new(0.0, 0.0, 1.0)) < 1e-12, "{z:?}");
    // J would be the mean (0, 2/3), 0.67 off the chord.
    assert!(joint_frame(&face(), &k_lines(2.0)).is_err());
    let j = joint_frame(&face(), &k_lines(0.4)).unwrap();
    let o = Point3::from_array(j.frame.origin);
    assert!(o.distance(p3(0.0, 0.0, 50.0)) <= 0.4, "{o:?}");
    assert!((o.z - 50.0).abs() < 1e-12, "{o:?}");
}

#[test]
fn axes_tell_through_from_branch() {
    let lines = k_lines(0.0);
    let j = joint_frame(&face(), &lines).unwrap();
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let a: Vec<Axes> = lines.iter().map(|&l| axes(&j, l).unwrap()).collect();
    assert!(a[0].through);
    assert!((a[0].dir.x.abs() - 1.0).abs() < 1e-12 && a[0].dir.y.abs() < 1e-12);
    for (ax, want) in a[1..].iter().zip([Vec2::new(c, c), Vec2::new(-c, c)]) {
        assert!(!ax.through, "{ax:?}");
        assert!(ax.dir.distance(want) < 1e-12, "{ax:?}");
    }
    let p = p3(300.0 * c, 300.0 * c, 50.0);
    let q = apply(&a[1].to_local, p);
    assert!(q.distance(p3(300.0, 0.0, 0.0)) < 1e-9, "{q:?}");
    // Its y is the left normal in the plate, its z the plate normal.
    let q = apply(&a[1].to_local, p3(-c, c, 51.0));
    assert!(q.distance(p3(0.0, 1.0, 1.0)) < 1e-12, "{q:?}");
}

#[test]
fn laid_reads_the_body_bounds() {
    let j = joint_frame(&face(), &k_lines(0.0)).unwrap();
    let a = axes(&j, chord()).unwrap();
    let l = laid(&a, p3(-500.0, -50.0, -100.0), p3(500.0, 50.0, 0.0), [100.0, 100.0], 10.0, 260.0).unwrap();
    assert_eq!(l.member.side, 0.0);
    assert_eq!(l.member.width, 100.0);
    assert_eq!(l.member.flat, 80.0);
    assert_eq!(l.member.reach, 260.0);
    assert!(l.member.through);
    assert_eq!(l.member.dir, a.dir);
    assert_eq!((l.top, l.bottom), (0.0, -100.0));
    let l = laid(&a, p3(-500.0, -40.0, -100.0), p3(500.0, 60.0, 0.0), [100.0, 100.0], 10.0, 260.0).unwrap();
    assert_eq!(l.member.side, 10.0);
    // A branch starts where its body does.
    let b = axes(&j, k_lines(0.0)[1]).unwrap();
    let l = laid(&b, p3(-35.0, -50.0, -100.0), p3(420.0, 50.0, 0.0), [100.0, 100.0], 10.0, 260.0).unwrap();
    assert_eq!(l.member.start, -35.0);
    // Corners wider than the member, and numbers that are not finite.
    assert!(laid(&a, p3(-500.0, -50.0, -100.0), p3(500.0, 50.0, 0.0), [100.0, 100.0], 51.0, 260.0).is_err());
    assert!(laid(&a, p3(-500.0, f64::NAN, -100.0), p3(500.0, 50.0, 0.0), [100.0, 100.0], 10.0, 260.0).is_err());
}

#[test]
fn laid_refuses_a_member_turned_off_square() {
    let j = joint_frame(&face(), &k_lines(0.0)).unwrap();
    let a = axes(&j, chord()).unwrap();
    let at = |y: f64, z: f64, section: [f64; 2]| laid(&a, p3(-500.0, -0.5 * y, -z), p3(500.0, 0.5 * y, 0.0), section, 5.0, 260.0);
    // A 100 x 200 tube on its side, and spans off by bound noise, are square to the plate.
    let l = at(200.0, 100.0, [100.0, 200.0]).unwrap();
    assert_eq!((l.member.width, l.member.flat), (200.0, 190.0));
    assert!(at(100.0 * (1.0 + 1e-9), 100.0, [100.0, 100.0]).is_ok());
    // Turned 45° or 3° about its axis, its bounds are wider than the tube.
    let turned = "not supported yet: a member turned off square to the plate";
    for y in [141.42, 105.2, 100.001] {
        let e = at(y, y, [100.0, 100.0]).unwrap_err();
        assert!(e.to_string().contains(turned), "{y}: {e}");
    }
    // A section that is not a size.
    for bad in [[0.0, 100.0], [-100.0, 100.0], [f64::NAN, 100.0], [100.0, 2e6]] {
        assert!(at(100.0, 100.0, bad).is_err(), "{bad:?}");
    }
}

#[test]
fn thin_gaps_are_those_too_thin_for_a_packer() {
    let gaps = [0.0, 1e-9, 2e-6, 0.3, 0.4999, MIN_PACKER, 10.0];
    assert_eq!(thin_gaps(&gaps), [(2, 2e-6), (3, 0.3), (4, 0.4999)]);
    assert!(thin_gaps(&[]).is_empty());
}

#[test]
fn members_off_the_plate_or_the_joint_are_refused() {
    let j = joint_frame(&face(), &k_lines(0.0)).unwrap();
    // Rising 1 mm in z over its length.
    let rising = (p3(0.0, 0.0, 0.0), p3(300.0, 300.0, 1.0));
    assert!(joint_frame(&face(), &[chord(), rising]).is_err());
    assert!(axes(&j, rising).is_err());
    // Ending 5 mm short of J.
    let c = std::f64::consts::FRAC_1_SQRT_2;
    let short = (p3(5.0 * c, 5.0 * c, 0.0), p3(300.0, 300.0, 0.0));
    assert!(axes(&j, short).is_err());
    // Passing 5 mm beside J.
    assert!(axes(&j, (p3(-500.0, 5.0, 0.0), p3(500.0, 5.0, 0.0))).is_err());
    // A single line, too many, and numbers that are not finite.
    assert!(joint_frame(&face(), &[chord()]).is_err());
    assert!(joint_frame(&face(), &[chord(); MAX_MEMBERS + 1]).is_err());
    let nan = (p3(f64::NAN, 0.0, 0.0), p3(300.0, 300.0, 0.0));
    assert!(joint_frame(&face(), &[chord(), nan]).is_err());
}

#[test]
fn lifted_moves_the_frame_along_its_normal() {
    let up = lifted(&face(), 10.0).unwrap();
    assert_eq!(up.origin, [0.0, 0.0, 60.0]);
    assert_eq!((up.x_axis, up.y_axis), (face().x_axis, face().y_axis));
    // x × y = (0, -1, 0) here.
    let wall = Frame { y_axis: [0.0, 0.0, 1.0], ..face() };
    let out = lifted(&wall, -5.0).unwrap();
    assert!(Point3::from_array(out.origin).distance(p3(0.0, 5.0, 50.0)) < 1e-12, "{out:?}");
    assert!(lifted(&face(), f64::NAN).is_err());
    assert!(lifted(&face(), 2e6).is_err());
    let skew = Frame { y_axis: [1.0, 0.0, 0.0], ..face() };
    assert!(lifted(&skew, 1.0).is_err());
}

#[test]
fn levels_stack_the_plates_and_gaps() {
    let tb = [(0.0, -100.0), (-10.0, -90.0), (-10.0, -95.0)];
    let ls: Vec<Laid> = k().into_iter().zip(tb).map(|(member, (top, bottom))| Laid { member, along: (0.0, 0.0), top, bottom }).collect();
    let l = levels(&ls, 10.0).unwrap();
    assert_eq!((l.top, l.bottom), (0.0, -100.0));
    assert_eq!((l.near_plate, l.far_plate), ((0.0, 10.0), (-10.0, 0.0)));
    assert_eq!(l.near_gaps, [0.0, 10.0, 10.0]);
    assert_eq!(l.far_gaps, [0.0, 10.0, 5.0]);
    for t in [0.0, -1.0, f64::NAN, 2e6] {
        assert!(levels(&ls, t).is_err(), "{t}");
    }
    assert!(levels(&ls[..1], 10.0).is_err());
    let mut bad = ls.clone();
    bad[1].top = f64::INFINITY;
    assert!(levels(&bad, 10.0).is_err());
}

/// The plane z = 0 with normal +z: the members lie below it.
fn top_face() -> Frame {
    Frame { origin: [0.0, 0.0, 0.0], ..face() }
}

/// A line from `(ax, ay)` to `(bx, by)` at z = −50.
fn low(ax: f64, ay: f64, bx: f64, by: f64) -> (Point3, Point3) {
    (p3(ax, ay, -50.0), p3(bx, by, -50.0))
}

/// The chord, the braces from the origin at 45° and 135°, and a top line joining their far ends.
fn k_truss() -> Vec<(Point3, Point3)> {
    vec![low(-500.0, 0.0, 500.0, 0.0), low(0.0, 0.0, 300.0, 300.0), low(0.0, 0.0, -300.0, 300.0), low(-300.0, 300.0, 300.0, 300.0)]
}

#[test]
fn find_joints_finds_a_k_joint_and_the_corners() {
    let at_origin = find_joints(&top_face(), &k_truss(), 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(at_origin, [vec![0, 1, 2], vec![1, 3], vec![2, 3]]);
    let near_corner = find_joints(&top_face(), &k_truss(), 100.0, p3(290.0, 290.0, 0.0)).unwrap();
    assert_eq!(near_corner, [vec![1, 3], vec![0, 1, 2], vec![2, 3]]);
}

/// A set found at two points sorts by the nearer: the branch pair at J (found first at the end
/// 0.3 off it) before the crossing that is nearer that end than the pick is to J.
#[test]
fn find_joints_sorts_a_joint_by_its_nearest_point() {
    let lines = [low(-0.3, 0.0, -200.0, 0.0), low(0.0, 0.0, 100.0, 100.0), low(0.0, 100.0, 100.0, 0.0)];
    let got = find_joints(&top_face(), &lines, 100.0, p3(24.95, 24.95, 0.0)).unwrap();
    assert_eq!(got, [vec![0, 1], vec![1, 2]]);
}

/// Branches starting 0.4 mm short of where their lines meet, pointing away: a joint, as the
/// layout takes it.
#[test]
fn find_joints_finds_branches_starting_just_short_of_their_meet() {
    let lines = [low(0.4, 0.0, 300.0, 0.0), low(0.0, 0.4, 0.0, 300.0)];
    let got = find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(got, [vec![0, 1]]);
}

/// Near-collinear lines sharing an end meet far off, past the end of one: the layout refuses
/// them, so they are no joint. A true T at a shared end still is.
#[test]
fn find_joints_skips_sets_the_layout_refuses() {
    let lines = [low(-500.0, 0.0, 0.0, 0.0), low(0.0, 0.2, 500.0, 0.3)];
    assert!(find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap().is_empty());
    let t = [low(-500.0, 0.0, 0.0, 0.0), low(0.0, 0.0, 0.0, 300.0)];
    assert_eq!(find_joints(&top_face(), &t, 100.0, p3(0.0, 0.0, 0.0)).unwrap(), [vec![0, 1]]);
}

#[test]
fn find_joints_finds_a_cross_of_two_through_lines() {
    let lines = [low(-100.0, 0.0, 100.0, 0.0), low(0.0, -100.0, 0.0, 100.0)];
    let got = find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(got, [vec![0, 1]]);
}

#[test]
fn find_joints_skips_lines_off_the_plane_or_too_deep() {
    let mut lines = k_truss();
    // Through J, but rising out of the plane.
    lines.push((p3(0.0, 0.0, -50.0), p3(300.0, -300.0, 0.0)));
    // Through J in plan, but 200 deep with a 100 band.
    lines.push((p3(0.0, 0.0, -200.0), p3(0.0, -300.0, -200.0)));
    let got = find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(got, [vec![0, 1, 2], vec![1, 3], vec![2, 3]]);
}

#[test]
fn find_joints_caps_only_the_lines_in_the_plane() {
    // 600 lines, of which only the K truss's 4 lie in the plane: the rest are 500 deep.
    let mut lines: Vec<_> = (0..596)
        .map(|i| {
            let x = f64::from(i);
            (p3(x, 0.0, -500.0), p3(x, 100.0, -500.0))
        })
        .collect();
    lines.extend(k_truss());
    let got = find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert_eq!(got, [vec![596, 597, 598], vec![597, 599], vec![598, 599]]);
}

#[test]
fn find_joints_skips_a_point_where_seven_meet() {
    let lines: Vec<_> = (0..7)
        .map(|i| {
            let a = f64::from(i) * TAU / 7.0;
            low(0.0, 0.0, 300.0 * det::cos(a), 300.0 * det::sin(a))
        })
        .collect();
    let got = find_joints(&top_face(), &lines, 100.0, p3(0.0, 0.0, 0.0)).unwrap();
    assert!(got.is_empty(), "{got:?}");
}

#[test]
fn find_joints_refuses_bad_input() {
    let o = p3(0.0, 0.0, 0.0);
    let reason = |r: Result<Vec<Vec<usize>>>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    let k = k_truss();
    for band in [f64::NAN, 0.0, 2e6] {
        assert_eq!(reason(find_joints(&top_face(), &k, band, o)), "a band not finite or not in (0, 1e6] mm", "{band}");
    }
    assert_eq!(reason(find_joints(&top_face(), &k, 100.0, p3(f64::NAN, 0.0, 0.0))), "a near point not finite or past 1e6 mm");
    let in_plane = vec![low(-100.0, 0.0, 100.0, 0.0); MAX_FIND_LINES + 1];
    assert_eq!(reason(find_joints(&top_face(), &in_plane, 100.0, o)), "more than 512 lines in the face's plane to search for joints");
    let many = vec![(p3(0.0, 0.0, -500.0), p3(1.0, 0.0, -500.0)); MAX_FIND_INPUT + 1];
    assert_eq!(reason(find_joints(&top_face(), &many, 100.0, o)), "more than 8192 lines to search for joints");
    let skew = Frame { y_axis: [1.0, 0.0, 0.0], ..top_face() };
    assert_eq!(reason(find_joints(&skew, &k, 100.0, o)), "a face frame that is not orthonormal");
}

/// The K joint's members with each one's (top, bottom) in the joint frame, a 5 mm wall each, and
/// its one-line holes.
fn k_laid(tb: [(f64, f64); 3]) -> (Vec<Laid>, [f64; 3], Vec<Hole>) {
    let ms = k();
    let o = outline(&ms, &STRAIGHT).unwrap();
    let hs = holes(&ms, &o.boundary, &HOLES).unwrap();
    let ls = ms.into_iter().zip(tb).map(|(member, (top, bottom))| Laid { member, along: (0.0, 0.0), top, bottom }).collect();
    (ls, [5.0; 3], hs)
}

const FLUSH_K: [(f64, f64); 3] = [(0.0, -100.0); 3];

#[test]
fn hole_cuts_follow_the_hole_centres() {
    let (ls, walls, hs) = k_laid(FLUSH_K);
    assert_eq!(hs.len(), 12);
    let cuts = hole_cuts(&face(), &ls, &walls, &hs, 10.0, false, None).unwrap();
    assert_eq!(cuts.len(), hs.len());
    for (c, h) in cuts.iter().zip(&hs) {
        assert_eq!(c.member, h.member);
        // On the plate's outer face: the face's plane z = 50 plus the 10 mm plate.
        assert!(c.origin.distance(p3(h.at.x, h.at.y, 60.0)) < 1e-12, "{c:?}");
        assert!(c.dir.distance(Vec3::new(0.0, 0.0, -1.0)) < 1e-12, "{c:?}");
    }
}

#[test]
fn bore_points_lie_on_the_bore_within_the_wall() {
    let (ls, walls, hs) = k_laid(FLUSH_K);
    for c in hole_cuts(&face(), &ls, &walls, &hs, 10.0, false, None).unwrap() {
        let p = bore_point(c.origin, c.dir, 5.1, c.near_wall).unwrap();
        // 12.5 down the axis (the near wall's middle), 5.1 off it.
        let along = (p - c.origin).dot(c.dir);
        let off = (p - c.origin - c.dir * along).length();
        assert!((along - 12.5).abs() < 1e-12 && (off - 5.1).abs() < 1e-12, "{p:?}");
    }
    let reason = |r: Result<Point3>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    let (o, z) = (p3(0.0, 0.0, 60.0), Vec3::new(0.0, 0.0, -1.0));
    for r in [0.0, -1.0, f64::NAN, 2e6] {
        assert_eq!(reason(bore_point(o, z, r, (10.0, 15.0))), "a bore radius not positive and within 1e6 mm");
    }
    for (o, d) in [(p3(f64::NAN, 0.0, 0.0), (10.0, 15.0)), (o, (10.0, f64::INFINITY)), (o, (2e6, 15.0))] {
        assert_eq!(reason(bore_point(o, z, 5.0, d)), "a bore origin or depth not finite or past 1e6 mm");
    }
    for d in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, -2.0), Vec3::new(f64::NAN, 0.0, 1.0)] {
        assert_eq!(reason(bore_point(o, d, 5.0, (10.0, 15.0))), "a bore direction not of unit length");
    }
}

#[test]
fn wall_depths_come_from_the_member() {
    let (ls, walls, hs) = k_laid(FLUSH_K);
    for c in hole_cuts(&face(), &ls, &walls, &hs, 10.0, false, None).unwrap() {
        assert_eq!(c.plate, (0.0, 10.0));
        assert_eq!(c.far_plate, None);
        assert_eq!((c.near_wall, c.far_wall), ((10.0, 15.0), (105.0, 110.0)));
    }
    // 80 deep braces centred on the chord: 10 mm packers between them and the plate.
    let (ls, walls, hs) = k_laid([(0.0, -100.0), (-10.0, -90.0), (-10.0, -90.0)]);
    for c in hole_cuts(&face(), &ls, &walls, &hs, 10.0, false, None).unwrap() {
        let want = if c.member == 0 { ((10.0, 15.0), (105.0, 110.0)) } else { ((20.0, 25.0), (95.0, 100.0)) };
        assert_eq!((c.near_wall, c.far_wall), want, "{c:?}");
    }
    // Hostile walls, holes and frames.
    let reason = |r: Result<Vec<HoleCut>>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    let wall = "a wall not positive, finite and within half its member's depth or all of it";
    for w in [0.0, -5.0, f64::NAN, 50.5] {
        let walls = [5.0, w, 5.0];
        assert_eq!(reason(hole_cuts(&face(), &ls, &walls, &hs, 10.0, false, None)), wall, "{w}");
    }
    assert_eq!(reason(hole_cuts(&face(), &ls, &walls[..2], &hs, 10.0, false, None)), "one wall per member");
    let mut bad = hs.clone();
    bad[0].member = 3;
    assert_eq!(reason(hole_cuts(&face(), &ls, &walls, &bad, 10.0, false, None)), "a hole on no member");
    for x in [f64::NAN, 2e6] {
        let mut bad = hs.clone();
        bad[0].at.x = x;
        assert_eq!(reason(hole_cuts(&face(), &ls, &walls, &bad, 10.0, false, None)), "a hole centre not finite or past 1e6 mm");
    }
    let skew = Frame { y_axis: [1.0, 0.0, 0.0], ..face() };
    assert!(hole_cuts(&skew, &ls, &walls, &hs, 10.0, false, None).is_err());
    assert!(hole_cuts(&face(), &ls, &walls, &hs, f64::NAN, false, None).is_err());
}

#[test]
fn both_sides_give_the_far_plate() {
    let (ls, walls, hs) = k_laid(FLUSH_K);
    for c in hole_cuts(&face(), &ls, &walls, &hs, 10.0, true, None).unwrap() {
        assert_eq!(c.far_plate, Some((110.0, 120.0)));
        assert_eq!((c.near_wall, c.far_wall), ((10.0, 15.0), (105.0, 110.0)));
        assert_eq!((c.pilot, c.far_pilot), (None, None));
    }
}

/// A solid 100 x 100 bar chord with 80 x 80 bar braces centred on it, each wall its whole depth.
const BARS: [(f64, f64); 3] = [(0.0, -100.0), (-10.0, -90.0), (-10.0, -90.0)];
const BAR_WALLS: [f64; 3] = [100.0, 80.0, 80.0];

#[test]
fn solid_section_walls_span_the_depth() {
    let (ls, _, hs) = k_laid(BARS);
    for c in hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, true, None).unwrap() {
        // Under the 10 mm plate: the chord 10..110, the braces (under 10 mm packers) 20..100.
        let depth = if c.member == 0 { (10.0, 110.0) } else { (20.0, 100.0) };
        assert_eq!((c.near_wall, c.far_wall), (depth, depth), "{c:?}");
    }
    // Bound noise within 1e-6 under the depth is the depth, and so is any wall over it (a bar's
    // larger side, whichever way up it lies); under it, a wall neither half nor whole.
    for near in [[100.0 + 5e-5, 80.0 - 5e-5, 80.0], [100.0, 100.0, 1e6]] {
        for c in hole_cuts(&face(), &ls, &near, &hs, 10.0, false, None).unwrap() {
            let depth = if c.member == 0 { (10.0, 110.0) } else { (20.0, 100.0) };
            assert_eq!((c.near_wall, c.far_wall), (depth, depth), "{near:?}: {c:?}");
        }
    }
    let reason = |r: Result<Vec<HoleCut>>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    for w in [79.9, 60.0, 40.1] {
        assert_eq!(
            reason(hole_cuts(&face(), &ls, &[100.0, w, 80.0], &hs, 10.0, false, None)),
            "a wall not positive, finite and within half its member's depth or all of it",
            "{w}"
        );
    }
}

#[test]
fn pilot_ranges_follow_the_pilot_depth() {
    let (ls, _, hs) = k_laid(BARS);
    for both in [false, true] {
        for c in hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, both, Some(30.0)).unwrap() {
            // From the near wall's start down 30; with both sides, up 30 from the far wall's end.
            let (top, bottom) = if c.member == 0 { (10.0, 110.0) } else { (20.0, 100.0) };
            assert_eq!(c.pilot, Some((top, top + 30.0)), "{c:?}");
            let far = both.then_some((bottom - 30.0, bottom));
            assert_eq!(c.far_pilot, far, "{c:?}");
        }
    }
    // The chord's: near 10..40, far 80..110.
    let c = hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, true, Some(30.0)).unwrap()[0];
    assert_eq!(c.member, 0);
    assert_eq!((c.pilot, c.far_pilot), (Some((10.0, 40.0)), Some((80.0, 110.0))));
    // Hostile depths: not finite, not positive, or as deep as the 80 mm braces.
    let reason = |r: Result<Vec<HoleCut>>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    for p in [f64::NAN, f64::INFINITY, 0.0, -1.0, 80.0, 1e7] {
        assert_eq!(
            reason(hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, false, Some(p))),
            "a pilot depth not finite, not positive or not less than a member's depth",
            "{p}"
        );
    }
}

#[test]
fn pilots_that_meet_are_refused() {
    let (ls, _, hs) = k_laid(BARS);
    let meet = "pilots from both sides that would meet: a pilot depth of half a member's depth or more";
    let reason = |r: Result<Vec<HoleCut>>| match r {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    // 50 from each side of the 100 mm chord meet; 40 meet in the 80 mm braces.
    for p in [50.0, 40.0] {
        assert_eq!(reason(hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, true, Some(p))), meet, "{p}");
        // One side: a single pilot, shorter than every member.
        assert!(hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, false, Some(p)).is_ok());
    }
    assert!(hole_cuts(&face(), &ls, &BAR_WALLS, &hs, 10.0, true, Some(39.9)).is_ok());
    // The chord's own depth: with 120 mm braces, 50 a side meets in the 100 mm chord only.
    let (ls, _, hs) = k_laid([(0.0, -100.0), (0.0, -120.0), (0.0, -120.0)]);
    let walls = [100.0, 120.0, 120.0];
    assert_eq!(reason(hole_cuts(&face(), &ls, &walls, &hs, 10.0, true, Some(50.0))), meet);
    assert!(hole_cuts(&face(), &ls, &walls, &hs, 10.0, true, Some(49.9)).is_ok());
}

/// A frame whose normal is world x, so heights and in-plane axes can't be mixed up.
fn tilted() -> Frame {
    Frame { origin: [1.0, 2.0, 3.0], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] }
}

fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
    Seg2::Line { a: Point2::new(a.0, a.1), b: Point2::new(b.0, b.1) }
}

fn polygon(corners: &[(f64, f64)]) -> Loop2 {
    Loop2 { segs: corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| line(a, b)).collect() }
}

fn square_100() -> Loop2 {
    polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)])
}

/// The quarter disc of radius 50 about the origin, counter-clockwise: its arc is its second piece.
fn quarter_disc() -> Loop2 {
    Loop2 {
        segs: vec![
            line((0.0, 0.0), (50.0, 0.0)),
            Seg2::Arc { center: Point2::new(0.0, 0.0), radius: 50.0, start: 0.0, sweep: FRAC_PI_2 },
            line((0.0, 50.0), (0.0, 0.0)),
        ],
    }
}

fn open_run(segs: Vec<Seg2>) -> EdgeRun {
    EdgeRun { length: segs.iter().map(seg_length).sum(), segs, closed: false }
}

/// t 10, land 2, 45°: the triangle's legs are both 8 mm.
fn bevel(face: BevelFace) -> BevelSpec {
    BevelSpec { thickness: 10.0, land: 2.0, angle: FRAC_PI_4, face }
}

/// A section's corners in the world.
fn corners_3d(f: &Frame, l: &Loop2) -> Vec<Point3> {
    l.segs.iter().map(|s| plane_point(&f.to_plane(), s.start(), 0.0)).collect()
}

/// A tool's volume from its data: a loft whose side faces are planar as three tetrahedra, a
/// revolve by Pappus (the profile's area times its centroid's path about the axis).
fn tool_volume(t: &BevelTool) -> f64 {
    match t {
        BevelTool::Loft { ends: [(fa, la), (fb, lb)] } => {
            let (a, b) = (corners_3d(fa, la), corners_3d(fb, lb));
            let tet = |p: Point3, q: Point3, r: Point3, s: Point3| ((q - p).cross(r - p)).dot(s - p).abs() / 6.0;
            tet(a[0], a[1], a[2], b[2]) + tet(a[0], a[1], b[1], b[2]) + tet(a[0], b[0], b[1], b[2])
        }
        BevelTool::Revolve { profile: p, axis: (o, d), angle, .. } => {
            let sum = p.segs.iter().fold(Point2::new(0.0, 0.0), |s, q| s + q.start());
            let off = d.cross(sum / 3.0 - *o).abs() / d.length();
            area(p).abs() * off * angle
        }
    }
}

/// A point's coordinates in `tilted()`: in-plane x and y, then height.
fn plate_xyz(q: Point3) -> (f64, f64, f64) {
    let p = tilted().to_plane().to_local(q);
    (p.x, p.y, tilted().to_plane().height(q))
}

fn assert_section(f: &Frame, l: &Loop2, want: &[(f64, f64, f64)]) {
    let mut got: Vec<(f64, f64, f64)> = corners_3d(f, l).into_iter().map(plate_xyz).collect();
    got.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut want = want.to_vec();
    want.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(&want) {
        assert!((g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9 && (g.2 - w.2).abs() < 1e-9, "{got:?} vs {want:?}");
    }
}

#[test]
fn bevel_tools_cut_one_straight_stretch() {
    let run = open_run(vec![line((35.0, 0.0), (65.0, 0.0))]);
    let tools = bevel_tools(&tilted(), &square_100(), &[run], &bevel(BevelFace::Outer)).unwrap();
    assert_eq!(tools.len(), 1);
    // Half of 8 by 8, along 30 mm.
    let v = tool_volume(&tools[0]);
    assert!((v - 0.5 * 8.0 * 8.0 * 30.0).abs() < 1e-9, "{v}");
    let BevelTool::Loft { ends: [(fa, la), (fb, lb)] } = &tools[0] else {
        panic!("{tools:?}");
    };
    // Square ends: on the edge from the land up to the outer face, and 8 mm in on that face.
    assert_section(fa, la, &[(35.0, 0.0, -8.0), (35.0, 0.0, 0.0), (35.0, 8.0, 0.0)]);
    assert_section(fb, lb, &[(65.0, 0.0, -8.0), (65.0, 0.0, 0.0), (65.0, 8.0, 0.0)]);
    for (f, l) in [(fa, la), (fb, lb)] {
        assert!(plane_is_orthonormal(&f.to_plane()), "{f:?}");
        assert!(area(l) > 0.0, "{l:?}");
    }
}

#[test]
fn bevel_tools_mitre_round_a_convex_corner() {
    let run = open_run(vec![line((40.0, 0.0), (100.0, 0.0)), line((100.0, 0.0), (100.0, 30.0))]);
    let tools = bevel_tools(&tilted(), &square_100(), &[run], &bevel(BevelFace::Outer)).unwrap();
    assert_eq!(tools.len(), 2);
    // The cross-section A = h W / 2 (h = t - land = 8, W = h tan 45° = 8) along both pieces, less
    // what the 45° mitre takes off each: a mitred prism's volume is A times its length at the
    // section's centroid, which sits W/3 in from the edge, so
    // V = A (L1 - W/3) + A (L2 - W/3) = h W / 2 (L1 + L2 - 2W/3), with L1 = 60 and L2 = 30.
    let (h, w) = (8.0, 8.0);
    let want = 0.5 * h * w * (60.0 + 30.0 - 2.0 * w / 3.0);
    let v: f64 = tools.iter().map(tool_volume).sum();
    assert!((v - want).abs() < 1e-9, "{v} vs {want}");
    let BevelTool::Loft { ends: [_, (f, l)] } = &tools[0] else {
        panic!("{tools:?}");
    };
    // The first tool's far end is the mitre through the corner.
    assert_section(f, l, &[(100.0, 0.0, -8.0), (100.0, 0.0, 0.0), (92.0, 8.0, 0.0)]);
}

#[test]
fn bevel_tools_follow_an_arc() {
    let disc = quarter_disc();
    let run = open_run(vec![disc.segs[1]]);
    let tools = bevel_tools(&tilted(), &disc, &[run], &bevel(BevelFace::Outer)).unwrap();
    assert_eq!(tools.len(), 1);
    // Pappus: the triangle's area (8 by 8, halved) times its centroid's path, 8/3 in from the
    // arc's radius, over a quarter turn.
    let want = 0.5 * 8.0 * 8.0 * (50.0 - 8.0 / 3.0) * FRAC_PI_2;
    let v = tool_volume(&tools[0]);
    assert!((v - want).abs() < 1e-9, "{v} vs {want}");
    let BevelTool::Revolve { frame: f, profile: p, angle, .. } = &tools[0] else {
        panic!("{tools:?}");
    };
    assert!((angle - FRAC_PI_2).abs() < 1e-12, "{angle}");
    assert!(plane_is_orthonormal(&f.to_plane()), "{f:?}");
    assert!(area(p) > 0.0, "{p:?}");
    // It starts at the arc's end (0, 50) and turns toward its frame's normal, over the arc.
    assert_section(f, p, &[(0.0, 50.0, -8.0), (0.0, 50.0, 0.0), (0.0, 42.0, 0.0)]);
    let n = f.to_plane().normal();
    let mid = plane_point(&tilted().to_plane(), disc.segs[1].point_at(0.5), 0.0);
    assert!((mid - plane_point(&f.to_plane(), Point2::new(0.0, 0.0), 0.0)).dot(n) > 0.0);
}

#[test]
fn bevel_tools_end_square_at_a_convex_arc_corner() {
    let disc = quarter_disc();
    let run = open_run(vec![disc.segs[0], disc.segs[1]]);
    let tools = bevel_tools(&tilted(), &disc, &[run], &bevel(BevelFace::Outer)).unwrap();
    let BevelTool::Loft { ends: [_, (f, l)] } = &tools[0] else {
        panic!("{tools:?}");
    };
    // The line's tool ends square at the corner (50, 0).
    assert_section(f, l, &[(50.0, 0.0, -8.0), (50.0, 0.0, 0.0), (50.0, 8.0, 0.0)]);
    let BevelTool::Revolve { frame: f, profile: p, angle, .. } = &tools[1] else {
        panic!("{tools:?}");
    };
    // The arc's tool covers the arc alone: from its far end (0, 50), radial, a quarter turn back
    // to the corner.
    assert!((angle - FRAC_PI_2).abs() < 1e-12, "{angle}");
    assert_section(f, p, &[(0.0, 50.0, -8.0), (0.0, 50.0, 0.0), (0.0, 42.0, 0.0)]);
}

/// A line into an arc at a convex kink of 0.01 rad, the arc curving either way: each tool ends at
/// the corner, square on the line and radial on the arc, so neither cuts beside the other piece.
#[test]
fn bevel_tools_end_at_a_small_convex_kink_into_an_arc() {
    let (kink, radius, sweep) = (0.01_f64, 50.0, 0.5);
    for side in [1.0, -1.0] {
        // The arc leaves the corner (0, 0) heading 0.01 rad above +x, its centre to its left (the
        // plate inside the circle) or to its right (outside it).
        let center = Vec2::new(det::cos(kink), det::sin(kink)).perp() * (side * radius);
        let arc = Seg2::Arc { center, radius, start: det::atan2(-center.y, -center.x), sweep: side * sweep };
        let (from, to) = (arc.start(), arc.end());
        assert!(from.distance(Point2::new(0.0, 0.0)) < 1e-12, "{from:?}");
        let boundary =
            Loop2 { segs: vec![line((-50.0, 0.0), (0.0, 0.0)), arc, line((to.x, to.y), (-50.0, 100.0)), line((-50.0, 100.0), (-50.0, 0.0))] };
        let run = open_run(vec![boundary.segs[0], arc]);
        let tools = bevel_tools(&tilted(), &boundary, &[run], &bevel(BevelFace::Outer)).unwrap();
        let BevelTool::Loft { ends: [_, (f, l)] } = &tools[0] else {
            panic!("{tools:?}");
        };
        assert_section(f, l, &[(0.0, 0.0, -8.0), (0.0, 0.0, 0.0), (0.0, 8.0, 0.0)]);
        let BevelTool::Revolve { frame, angle, .. } = &tools[1] else {
            panic!("{tools:?}");
        };
        // It turns from the arc's higher angle over exactly the arc's sweep.
        assert!((angle - sweep).abs() < 1e-12, "{angle}");
        let Seg2::Arc { start, sweep: s, .. } = arc else {
            panic!("{arc:?}");
        };
        let hi = start + s.max(0.0);
        let x = frame.to_plane().x;
        let want = Vec3::new(0.0, det::cos(hi), det::sin(hi));
        assert!((x - want).length() < 1e-12, "{x:?} vs {want:?}");
    }
}

/// A reflex line-to-line corner mitres when its neighbour is longer than the mitre's reach past
/// the corner (here 8 tan 45° = 8 mm), and ends square when it is shorter.
#[test]
fn bevel_tools_end_square_at_a_reflex_corner_past_a_short_piece() {
    let ell = polygon(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (50.0, 50.0), (50.0, 100.0), (0.0, 100.0)]);
    let tools_to = |far: f64| {
        let run = open_run(vec![line((100.0, 50.0), (50.0, 50.0)), line((50.0, 50.0), (50.0, far))]);
        bevel_tools(&tilted(), &ell, &[run], &bevel(BevelFace::Outer)).unwrap()
    };
    let end_of_first = |tools: &[BevelTool]| match &tools[0] {
        BevelTool::Loft { ends: [_, e] } => e.clone(),
        other @ BevelTool::Revolve { .. } => panic!("{other:?}"),
    };
    let (f, l) = end_of_first(&tools_to(100.0));
    assert_section(&f, &l, &[(50.0, 50.0, -8.0), (50.0, 50.0, 0.0), (42.0, 42.0, 0.0)]);
    let short = tools_to(55.0);
    let (f, l) = end_of_first(&short);
    assert_section(&f, &l, &[(50.0, 50.0, -8.0), (50.0, 50.0, 0.0), (50.0, 42.0, 0.0)]);
    let BevelTool::Loft { ends: [(f, l), _] } = &short[1] else {
        panic!("{short:?}");
    };
    assert_section(f, l, &[(50.0, 50.0, -8.0), (50.0, 50.0, 0.0), (42.0, 50.0, 0.0)]);
}

#[test]
fn bevel_tools_inner_face_mirror_the_outer() {
    let disc = quarter_disc();
    let cases = [
        (square_100(), vec![line((35.0, 0.0), (65.0, 0.0))]),
        (square_100(), vec![line((40.0, 0.0), (100.0, 0.0)), line((100.0, 0.0), (100.0, 30.0))]),
        (disc.clone(), vec![disc.segs[1]]),
    ];
    for (boundary, segs) in cases {
        let runs = [open_run(segs)];
        let volume = |face| -> f64 { bevel_tools(&tilted(), &boundary, &runs, &bevel(face)).unwrap().iter().map(tool_volume).sum() };
        let (outer, inner) = (volume(BevelFace::Outer), volume(BevelFace::Inner));
        assert!((outer - inner).abs() < 1e-9, "{outer} vs {inner}");
    }
    let run = open_run(vec![line((35.0, 0.0), (65.0, 0.0))]);
    let tools = bevel_tools(&tilted(), &square_100(), &[run], &bevel(BevelFace::Inner)).unwrap();
    let BevelTool::Loft { ends: [(f, l), _] } = &tools[0] else {
        panic!("{tools:?}");
    };
    // The land at the outer face, the bevel opening onto the inner face 10 mm down.
    assert_section(f, l, &[(35.0, 0.0, -2.0), (35.0, 0.0, -10.0), (35.0, 8.0, -10.0)]);
    assert!(area(l) > 0.0, "{l:?}");
}

#[test]
fn bevel_tools_refuse_bad_specs() {
    let square = square_100();
    let runs = [open_run(vec![line((35.0, 0.0), (65.0, 0.0))])];
    let reason = |spec: BevelSpec| match bevel_tools(&tilted(), &square, &runs, &spec) {
        Err(Refused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    let ok = bevel(BevelFace::Outer);
    for land in [10.0, -1.0, f64::NAN] {
        assert_eq!(reason(BevelSpec { land, ..ok }), "a land not in [0, thickness)");
    }
    for angle in [0.0, 71f64.to_radians(), f64::NAN] {
        assert_eq!(reason(BevelSpec { angle, ..ok }), "a bevel angle not in (0°, 70°]");
    }
    for thickness in [f64::NAN, 0.0, f64::INFINITY] {
        assert_eq!(reason(BevelSpec { thickness, ..ok }), "a plate thickness not positive, finite and within 1e6 mm");
    }
    // 70° and no land are allowed, 70° rounded one step up too: the limit's tolerance.
    let steep = BevelSpec { land: 0.0, angle: f64::from_bits(70f64.to_radians().to_bits() + 1), ..ok };
    assert!(bevel_tools(&tilted(), &square, &runs, &steep).is_ok());
    let rounded = BevelSpec { angle: 70.0 * PI / 180.0, ..ok };
    assert!(bevel_tools(&tilted(), &square, &runs, &rounded).is_ok());
    let nan_run = [open_run(vec![line((35.0, 0.0), (f64::NAN, 0.0))])];
    assert!(bevel_tools(&tilted(), &square, &nan_run, &ok).is_err());
    let back = [open_run(vec![line((35.0, 0.0), (65.0, 0.0)), line((65.0, 0.0), (35.0, 0.0))])];
    assert!(bevel_tools(&tilted(), &square, &back, &ok).is_err());
}

#[test]
fn run_points_lift_lines_and_sample_arcs() {
    let center = Point2::new(10.0, 100.0);
    let arc = Seg2::Arc { center, radius: 100.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 };
    let segs = [line((0.0, 0.0), (10.0, 0.0)), arc];
    let pts = run_points(&tilted(), &segs, 7.0).unwrap();
    // Steps of at most 2 acos(1 - 0.5/100) = 0.2002 rad: 8 over the quarter turn.
    assert_eq!(pts.len(), 10, "{pts:?}");
    let lift = |x, y| plane_point(&tilted().to_plane(), Point2::new(x, y), 7.0);
    assert_eq!(pts[0], lift(0.0, 0.0));
    assert_eq!(pts[1], lift(10.0, 0.0));
    assert_eq!(pts[9], lift(110.0, 100.0));
    for q in &pts {
        let (_, _, h) = plate_xyz(*q);
        assert!((h - 7.0).abs() < 1e-12, "{h}");
    }
    let local = |q: Point3| tilted().to_plane().to_local(q);
    for w in pts[1..].windows(2) {
        let (a, b) = (local(w[0]), local(w[1]));
        assert!((a.distance(center) - 100.0).abs() < 1e-9);
        let sag = 100.0 - ((a + b) * 0.5).distance(center);
        assert!((0.0..=ARC_TOLERANCE).contains(&sag), "{sag}");
    }
    let huge = Seg2::Arc { center, radius: 1e9, start: 0.0, sweep: TAU };
    assert!(run_points(&tilted(), &[huge], 0.0).is_err());
    assert!(run_points(&tilted(), &segs, f64::NAN).is_err());
}

#[test]
fn edge_points_lie_on_each_piece() {
    let disc = quarter_disc();
    let pts = edge_points(&tilted(), &disc, -10.0).unwrap();
    assert_eq!(pts.len(), disc.segs.len());
    for (q, seg) in pts.iter().zip(&disc.segs) {
        let (x, y, h) = plate_xyz(*q);
        let p = Point2::new(x, y);
        assert!((h + 10.0).abs() < 1e-12, "{h}");
        assert!(seg_distance(seg, p) < 1e-9, "{p:?} off {seg:?}");
        assert!(p.distance(seg.start()) > 1.0 && p.distance(seg.end()) > 1.0, "{p:?}");
    }
    assert!(edge_points(&tilted(), &disc, f64::INFINITY).is_err());
}

/// Interior corner angles (radians) of a CCW line-only `Loop2`.
fn corner_angles(l: &Loop2) -> Vec<f64> {
    let n = l.segs.len();
    (0..n)
        .map(|i| {
            let prev = &l.segs[(i + n - 1) % n];
            let curr = &l.segs[i];
            let u = seg_tangent(prev, 1.0);
            let v = seg_tangent(curr, 0.0);
            let inner = det::acos((-u).dot(v).clamp(-1.0, 1.0));
            if u.cross(v) >= 0.0 { inner } else { TAU - inner }
        })
        .collect()
}

#[test]
fn collinear_beams_produce_a_straight_rectangular_connector() {
    let f = Frame { origin: [0.0, 0.0, 20.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let l1 = (p3(-500.0, 0.0, 0.0), p3(0.0, 0.0, 0.0));
    let l2 = (p3(500.0, 0.0, 0.0), p3(0.0, 0.0, 0.0));
    let jf = joint_frame(&f, &[l1, l2]).unwrap();
    assert_eq!(jf.frame.origin, [0.0, 0.0, 20.0]);
    let a1 = axes(&jf, l1).unwrap();
    let a2 = axes(&jf, l2).unwrap();
    assert!(!a1.through && !a2.through);
    assert!(a1.dir.distance(Vec2::new(-1.0, 0.0)) < 1e-12);
    assert!(a2.dir.distance(Vec2::new(1.0, 0.0)) < 1e-12);

    // Separated parallel beams or collinear beams with a gap are still refused.
    assert!(joint_frame(&f, &[l1, (p3(0.0, 50.0, 0.0), p3(500.0, 50.0, 0.0))]).is_err());
    assert!(joint_frame(&f, &[l1, (p3(10.0, 0.0, 0.0), p3(500.0, 0.0, 0.0))]).is_err());

    let ms = [
        Member { dir: Vec2::new(-1.0, 0.0), side: 0.0, width: 40.0, flat: 34.0, through: false, start: 0.0, reach: 150.0, ends: None },
        Member { dir: Vec2::new(1.0, 0.0), side: 0.0, width: 40.0, flat: 34.0, through: false, start: 0.0, reach: 150.0, ends: None },
    ];
    let o = outline(&ms, &STRAIGHT).unwrap();
    assert_corners(&o.boundary, &[(150.0, -20.0), (150.0, 20.0), (-150.0, 20.0), (-150.0, -20.0)]);
    assert!((area(&o.boundary) - 300.0 * 40.0).abs() < 1e-6);

    // Setback clips both long edges inward symmetrically, keeping square ends.
    let set = OutlineSpec { setback: 5.0, ..STRAIGHT };
    let os = outline(&ms, &set).unwrap();
    assert!((area(&os.boundary) - 300.0 * 30.0).abs() < 1e-6, "area={}", area(&os.boundary));
    for ang in corner_angles(&os.boundary) {
        assert!((ang - FRAC_PI_2).abs() < 1e-6, "expected 90 deg, got {}", ang.to_degrees());
    }

    // Arc edges fall back cleanly to straight with ArcRefused.
    let oa = outline(&ms, &ARC).unwrap();
    assert_eq!(oa.notes, [Note::ArcRefused]);
    assert!((area(&oa.boundary) - 300.0 * 40.0).abs() < 1e-6);

    // Symmetric bolt holes fit along both collinear beams.
    let hs = HoleSpec { d0: 8.0, member_d0: None, edge: 8.0, pitch: 20.0, end_clear: 8.0, lines: Lines::One, band: Band::Flat };
    let placed = holes(&ms, &os.boundary, &hs).unwrap();
    let c0 = placed.iter().filter(|h| h.member == 0).count();
    let c1 = placed.iter().filter(|h| h.member == 1).count();
    assert!(c0 >= 6 && c0 == c1, "expected symmetric bolt runs, got {c0} and {c1}");
}

#[test]
fn shallow_bend_and_straightconnector_frame_produce_clean_plates() {
    // Exact 4-line shallow triangle + collinear splice from straightconnector.sc.
    let f = Frame { origin: [0.0, 0.0, 20.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let p1 = p3(-479.6634230380417, -42.92536734275121, 0.0);
    let p2 = p3(20.336576961958297, -42.92536734275121, 0.0);
    let p3_pt = p3(520.3365769619583, -42.92536734275121, 0.0);
    let p4 = p3(25.999993886892774, -142.9253673427512, 0.0);
    let lines = [(p1, p2), (p3_pt, p2), (p1, p4), (p4, p3_pt)];

    let joints = find_joints(&f, &lines, 40.0, p2).unwrap();
    assert_eq!(joints.len(), 4, "all 4 joints including collinear splice must be found: {joints:?}");
    assert!(joints.contains(&vec![0, 1]), "collinear joint [l1, l2] missing: {joints:?}");
    assert!(joints.contains(&vec![2, 3]), "shallow bend [l3, l4] missing: {joints:?}");

    let spec = OutlineSpec { setback: 5.0, ..STRAIGHT };
    let hs = HoleSpec { d0: 8.0, member_d0: None, edge: 8.0, pitch: 20.0, end_clear: 8.0, lines: Lines::One, band: Band::Flat };
    for set in &joints {
        let jlines: Vec<_> = set.iter().map(|&i| lines[i]).collect();
        let jf = joint_frame(&f, &jlines).unwrap_or_else(|e| panic!("joint {set:?} failed joint_frame: {e:?}"));
        let ms: Vec<Member> = jlines
            .iter()
            .map(|&l| {
                let ax = axes(&jf, l).unwrap();
                Member { dir: ax.dir, side: 0.0, width: 40.0, flat: 34.0, through: ax.through, start: 0.0, reach: 150.0, ends: None }
            })
            .collect();
        let raw = outline(&ms, &STRAIGHT).unwrap_or_else(|e| panic!("joint {set:?} raw outline failed: {e:?}"));
        let o = outline(&ms, &spec).unwrap_or_else(|e| panic!("joint {set:?} setback outline failed: {e:?}"));
        let placed = holes(&ms, &o.boundary, &hs).unwrap_or_else(|e| panic!("joint {set:?} holes failed: {e:?}"));
        // For the shallow bend [2, 3] (~157.4 deg interior / 22.6 deg deflection), every corner must
        // be well above 30 deg, both ends square (90 deg), both tubes fully covered at reach, and
        // both members must get full bolt runs.
        if *set == vec![2, 3] {
            let degs: Vec<f64> = corner_angles(&raw.boundary).into_iter().map(f64::to_degrees).collect();
            assert_eq!(degs.len(), 5, "expected 5-sided square-ended bend plate, got {degs:?}");
            assert!(degs.iter().all(|&a| a >= 70.0), "shallow bend must have no sharp corners: {degs:?}");
            assert_eq!(degs.iter().filter(|&&a| (a - 90.0).abs() < 1e-3).count(), 2, "both ends must be 90 deg square: {degs:?}");
            // Every tube corner at reach must sit on or inside the default (0 setback) outline.
            for mem in &ms {
                let n = mem.dir.perp();
                for s in [-1.0, 1.0] {
                    let pt = mem.dir * mem.reach + n * (s * 0.5 * mem.width);
                    let dist = raw.boundary.segs.iter().map(|seg| seg_distance(seg, pt)).fold(f64::INFINITY, f64::min);
                    assert!(raw.boundary.contains(pt) || dist < 1e-6, "tube corner {pt:?} uncovered (dist={dist})");
                }
            }
            let c0 = placed.iter().filter(|h| h.member == 0).count();
            let c1 = placed.iter().filter(|h| h.member == 1).count();
            assert!(c0 >= 5 && c1 >= 5, "expected full bolt runs on shallow bend, got {c0} and {c1}");
        }
    }

    // Boundary check: 135 deg bend (chord angle 22.5 < 30) gets square ends; 120 deg bend (chord
    // angle 30 deg) keeps the standard 3-corner gusset triangle.
    let bend135 = [m(0.0, false, 0.0, 260.0), m(135.0, false, 0.0, 260.0)];
    let o135 = outline(&bend135, &STRAIGHT).unwrap();
    assert_eq!(o135.boundary.segs.len(), 5);
    assert!(corner_angles(&o135.boundary).iter().all(|&a| a.to_degrees() >= 60.0));

    let bend120 = [m(0.0, false, 0.0, 260.0), m(120.0, false, 0.0, 260.0)];
    let o120 = outline(&bend120, &STRAIGHT).unwrap();
    assert_eq!(o120.boundary.segs.len(), 3);

    // T-joint with a shallow 20 deg diagonal branch promotes the far chord end to a square end.
    let shallow_t = [
        Member { dir: Vec2::new(1.0, 0.0), side: 0.0, width: 40.0, flat: 34.0, through: true, start: 0.0, reach: 150.0, ends: None },
        Member {
            dir: Vec2::new(det::cos(20f64.to_radians()), det::sin(20f64.to_radians())),
            side: 0.0,
            width: 40.0,
            flat: 34.0,
            through: false,
            start: 0.0,
            reach: 150.0,
            ends: None,
        },
    ];
    let ot = outline(&shallow_t, &STRAIGHT).unwrap();
    assert!(corner_angles(&ot.boundary).iter().all(|&a| a.to_degrees() >= 30.0 - 1e-6), "{:?}", corner_angles(&ot.boundary));
}

#[test]
fn sharp_corner_cutback_trims_only_corners_below_threshold() {
    // 11.4 deg acute V-joint (like p3 in straightconnector.sc): apex at x ~ +201 mm behind J.
    let a = 11.4f64.to_radians();
    let ms = [
        Member { dir: Vec2::new(-1.0, 0.0), side: 0.0, width: 40.0, flat: 34.0, through: false, start: 0.0, reach: 220.0, ends: None },
        Member {
            dir: Vec2::new(-det::cos(a), -det::sin(a)),
            side: 0.0,
            width: 40.0,
            flat: 34.0,
            through: false,
            start: 0.0,
            reach: 220.0,
            ends: None,
        },
    ];
    let plain = outline(&ms, &OutlineSpec { setback: 5.0, ..STRAIGHT }).unwrap();
    let max_x = |l: &Loop2| l.segs.iter().map(|s| s.start().x).fold(f64::NEG_INFINITY, f64::max);
    let apex_x = max_x(&plain.boundary);

    // Disabled (sharp_angle = 0): sharp_cutback has no effect.
    let off = outline(&ms, &OutlineSpec { setback: 5.0, sharp_angle: 0.0, sharp_cutback: 100.0, ..STRAIGHT }).unwrap();
    assert!((max_x(&off.boundary) - apex_x).abs() < 1e-6);

    // Sharp corner only (cutback = 0, sharp_angle = 30 deg, sharp_cutback = 100 mm): only the
    // 11.4 deg apex is cut back by ~100 mm (3-sided triangle -> 4-sided trapezoid, all angles >= 80 deg).
    let sharp_only =
        outline(&ms, &OutlineSpec { setback: 5.0, cutback: 0.0, sharp_angle: 30f64.to_radians(), sharp_cutback: 100.0, ..STRAIGHT }).unwrap();
    assert_eq!(sharp_only.boundary.segs.len(), 4);
    assert!(sharp_only.notes.is_empty(), "{:?}", sharp_only.notes);
    assert!(corner_angles(&sharp_only.boundary).iter().all(|&ang| ang.to_degrees() >= 80.0), "{:?}", corner_angles(&sharp_only.boundary));
    // Tip shortened by ~100 mm along the bisector (bisector is nearly +X, cos(5.7 deg) ~ 0.995).
    let cut_len = apex_x - max_x(&sharp_only.boundary);
    assert!((cut_len - 100.0 * det::cos(0.5 * a)).abs() < 1.0, "cut_len={cut_len}");

    // Combined: Corner Cut-back = 5 mm on the two ~84 deg corners, Sharp corner Cut-back = 100 mm
    // on the 11.4 deg apex -> 6-sided polygon, no CutbackLimited.
    let both = outline(&ms, &OutlineSpec { setback: 5.0, cutback: 5.0, sharp_angle: 30f64.to_radians(), sharp_cutback: 100.0, ..STRAIGHT }).unwrap();
    assert_eq!(both.boundary.segs.len(), 6);
    assert!(both.notes.is_empty(), "{:?}", both.notes);
    assert!((max_x(&both.boundary) - max_x(&sharp_only.boundary)).abs() < 1e-6);

    // Out-of-range sharp angle or negative sharp cut-back is refused.
    assert!(outline(&ms, &OutlineSpec { sharp_angle: -0.1, ..STRAIGHT }).is_err());
    assert!(outline(&ms, &OutlineSpec { sharp_angle: PI, ..STRAIGHT }).is_err());
    assert!(outline(&ms, &OutlineSpec { sharp_angle: 0.5, sharp_cutback: -1.0, ..STRAIGHT }).is_err());
}

/// A member's holes keep `edge` from the far end of its own body, with or without faces: a splice
/// of two 100 mm tubes under a plate reaching 260 mm takes holes only up to 70 mm, where tubes
/// longer than the plate take the full row. A chord ends past J on both sides.
#[test]
fn holes_stop_at_a_members_own_end() {
    let splice = |length: f64| [m(0.0, false, 0.0, 260.0), m(180.0, false, 0.0, 260.0)].map(|x| Member { ends: Some((0.0, length)), ..x });
    let faces = |length: f64| {
        [1.0, -1.0].map(|s: f64| {
            let c = [(0.0, -40.0 * s), (s * length, -40.0 * s), (s * length, 40.0 * s), (0.0, 40.0 * s)];
            vec![poly_loop(&c)]
        })
    };
    let o = outline(&splice(100.0), &STRAIGHT).unwrap();
    let full = holes(&splice(1000.0), &o.boundary, &HOLES).unwrap();
    assert!(full.len() > 4 && full.iter().any(|h| h.along > 200.0), "{full:?}");
    assert_eq!(holes_on_faces(&splice(1000.0), &faces(1000.0), &o.boundary, &HOLES).unwrap().len(), full.len());
    for hs in [holes(&splice(100.0), &o.boundary, &HOLES).unwrap(), holes_on_faces(&splice(100.0), &faces(100.0), &o.boundary, &HOLES).unwrap()] {
        assert_eq!(hs.len(), 2, "one on each tube: {hs:?}");
        assert!(hs.iter().all(|h| h.along <= 70.0 + 1e-6), "{hs:?}");
    }
    let chord = [Member { ends: Some((-100.0, 1000.0)), ..m(0.0, true, 0.0, 260.0) }, m(90.0, false, 50.0, 260.0)];
    let o = outline(&chord, &STRAIGHT).unwrap();
    let hs = holes(&chord, &o.boundary, &HOLES).unwrap();
    let on_chord: Vec<f64> = hs.iter().filter(|h| h.member == 0).map(|h| h.along).collect();
    assert!(on_chord.iter().all(|a| *a >= -70.0 - 1e-6) && on_chord.iter().any(|a| *a > 100.0), "{on_chord:?}");
}

/// A member's holes under a plate reaching 260 mm, its far end cut at 45° from 200 mm along one
/// side to 100 mm along the other (so its body's box ends at 200 and its axis at 150), each with
/// its distance from the cut.
fn holes_by_a_slanted_end(member: usize) -> Vec<(f64, f64)> {
    let mut ms = [m(0.0, true, 0.0, 260.0), m(90.0, false, 50.0, 260.0)];
    let start = if member == 0 { -1000.0 } else { 50.0 };
    ms[member].ends = Some((start, 200.0));
    let along = |a: f64, c: f64| ms[member].dir * a + ms[member].dir.perp() * c;
    let cut = [(start, -40.0), (190.0, -40.0), (110.0, 40.0), (start, 40.0)].map(|(a, c)| along(a, c)).map(|p| (p.x, p.y));
    let mut faces = vec![
        vec![poly_loop(&[(-1000.0, -40.0), (1000.0, -40.0), (1000.0, 40.0), (-1000.0, 40.0)])],
        vec![poly_loop(&[(40.0, 50.0), (40.0, 1000.0), (-40.0, 1000.0), (-40.0, 50.0)])],
    ];
    faces[member] = vec![poly_loop(&cut)];
    let o = outline(&ms, &STRAIGHT).unwrap();
    let hs = holes_on_faces(&ms, &faces, &o.boundary, &HOLES).unwrap();
    // The cut's line: along + across = 150.
    hs.iter().filter(|h| h.member == member).map(|h| (h.along, (150.0 - h.along - h.across) / SQRT_2)).collect()
}

/// A branch's holes keep `edge` from its far end's own slanted cut, not its body's box.
#[test]
fn a_branchs_holes_keep_the_edge_from_a_slanted_end() {
    let hs = holes_by_a_slanted_end(1);
    assert!(!hs.is_empty() && hs.iter().all(|h| h.1 >= HOLES.edge - 1e-6), "{hs:?}");
}

/// A through member's too.
#[test]
fn a_through_members_holes_keep_the_edge_from_a_slanted_end() {
    let hs = holes_by_a_slanted_end(0);
    assert!(hs.iter().any(|h| h.0 > 0.0) && hs.iter().all(|h| h.1 >= HOLES.edge - 1e-6), "{hs:?}");
}

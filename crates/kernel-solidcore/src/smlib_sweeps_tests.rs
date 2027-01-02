//! The sweeps through SMLib ([`crate::smlib_sweeps`]): analytic volumes, and the history and
//! construction sources the builders' vocabulary gives each face.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::FaceSource;
use crate::body::Body;
use crate::history::{FaceOrigin, History};
use crate::numbered::number_regions;
use crate::smlib_sweeps::{self, Draft, Piece};

fn region(outer: Loop2) -> Region2 {
    Region2 { outer, holes: Vec::new() }
}

fn pieces_of(r: &Region2) -> Vec<Piece> {
    let n = number_regions(std::slice::from_ref(r)).pop().unwrap().oriented();
    smlib_sweeps::pieces(n.loops())
}

/// Measured on the body's mesh: curved faces come out within about 1e-3.
fn volume(b: &Body) -> f64 {
    crate::measure(b).unwrap().volume
}

fn close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: {got} vs analytic {want}");
}

/// Each face's origins, sorted by their debug text (the faces' order is SMLib's).
fn origins(b: &Body) -> Vec<String> {
    let h: &History = b.history().expect("a history");
    let mut v: Vec<String> = h.faces.iter().map(|f| format!("{:?}", f.origins)).collect();
    v.sort();
    v
}

fn profile(k: usize) -> String {
    format!("{:?}", vec![FaceOrigin::Profile { segment: k }])
}

fn cap(end: bool) -> String {
    format!("{:?}", vec![FaceOrigin::Cap { end }])
}

#[test]
fn an_extrusion_names_its_caps_and_walls_and_keeps_their_sources() {
    let r = region(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 6.0), Vec2::new(0.0, 6.0)]));
    let b = smlib_sweeps::extrude(&Plane::XY, &pieces_of(&r), Some(&r), 2.0, 5.0, 1.0, None).unwrap();
    close(volume(&b), 300.0, 1e-9, "prism");
    let mut want = vec![cap(false), cap(true), profile(0), profile(1), profile(2), profile(3)];
    want.sort();
    assert_eq!(origins(&b), want);
    let sources = b.face_sources().expect("sources");
    let caps = sources.iter().filter(|s| matches!(s, Some(FaceSource::ExtrudeCap { .. }))).count();
    let sides = sources.iter().filter(|s| matches!(s, Some(FaceSource::ExtrudeSide { plane: Some(_), .. }))).count();
    assert_eq!((caps, sides), (2, 4));
    // A drafted disc: a frustum, its wall the circle's.
    let disc = region(Loop2::circle(Vec2::ZERO, 5.0));
    let taper = -5f64.to_radians();
    let b = smlib_sweeps::extrude(
        &Plane::XY,
        &pieces_of(&disc),
        Some(&disc),
        0.0,
        4.0,
        1.0,
        Some(Draft { taper, foot: 0.0, corner: crate::DraftCorner::default() }),
    )
    .unwrap();
    let r2 = 5.0 + 4.0 * taper.det_tan();
    close(volume(&b), PI * 4.0 / 3.0 * (25.0 + r2 * r2 + 5.0 * r2), 1e-3, "drafted disc");
    assert!(origins(&b).iter().filter(|o| o.contains("Profile")).count() >= 1);
}

/// Saved designs hold these names: a wall beside a side shorter than twice the sweep's nearness
/// (1e-5 of the body's size) is swept from its own side and the short one, whose middle is that near.
#[test]
fn the_walls_beside_a_very_short_side_keep_the_names_saved_designs_hold() {
    let short = 2e-4;
    let r =
        region(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 8.0), Vec2::new(10.0 - short, 8.0), Vec2::new(0.0, 5.0)]));
    let b = crate::extrude(&Plane::XY, &[r], 0.0, 20.0).unwrap().remove(0);
    let walls = |s: &[usize]| format!("{:?}", s.iter().map(|&segment| FaceOrigin::Profile { segment }).collect::<Vec<_>>());
    let mut want = vec![cap(false), cap(true), walls(&[0]), walls(&[1, 2]), walls(&[2]), walls(&[2, 3]), walls(&[4])];
    want.sort();
    assert_eq!(origins(&b), want);
}

#[test]
fn a_screw_whose_turns_overlap_names_every_trimmed_wall_by_its_profile_segment() {
    // The issue's cut: a trapezoid 0.6 mm wide at radius 8 and 1.7 mm wide at radius 6, so its
    // turns (pitch 1.6, eight of them) overlap in the bore. The walls of the middle turns are
    // trimmed by their neighbours: each keeps the segment it comes from, and no wall is generated.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let section = region(Loop2::polygon(&[Vec2::new(8.0, -0.3), Vec2::new(8.0, 0.3), Vec2::new(6.0, 0.85), Vec2::new(6.0, -0.85)]));
    let b = smlib_sweeps::screw(&xz, &pieces_of(&section), Vec3::ZERO, Vec3::Z, 1.6, 8.0).unwrap();
    let mut want = vec![cap(false), cap(true)];
    want.extend((0..4).map(profile));
    want.sort();
    let mut got = origins(&b);
    got.dedup();
    assert_eq!(got, want);
}

#[test]
fn an_extrusion_of_one_curve_drawn_in_many_pieces_names_every_piece_on_its_wall() {
    // An ellipse in 256 cubic pieces, tangent through each joint, extruded as the one B-spline
    // they are: its one wall comes from every piece, each found on the wall's edge in the sketch
    // plane by its own middle (a search of that edge in too few places misses the last pieces).
    let (n, a, b) = (256usize, 20.0, 7.0);
    let h = TAU / n as f64;
    let at = |i: usize| {
        let t = (i % n) as f64 * h;
        (Vec2::new(a * t.det_cos(), b * t.det_sin()), Vec2::new(-a * t.det_sin(), b * t.det_cos()) * (h / 3.0))
    };
    let segs = (0..n)
        .map(|i| {
            let ((p0, d0), (p3, d3)) = (at(i), at(i + 1));
            Seg2::Cubic { p0, p1: p0 + d0, p2: p3 - d3, p3 }
        })
        .collect();
    let ellipse = region(Loop2 { segs });
    let mut pieces = pieces_of(&ellipse);
    pieces.iter_mut().skip(1).for_each(|x| x.joins_previous = true);
    let body = smlib_sweeps::extrude(&Plane::XY, &pieces, Some(&ellipse), 0.0, 3.0, 1.0, None).unwrap();
    let every = format!("{:?}", (0..n).map(|segment| FaceOrigin::Profile { segment }).collect::<Vec<_>>());
    let mut want = vec![cap(false), cap(true), every];
    want.sort();
    assert_eq!(origins(&body), want);
}

#[test]
fn a_revolution_names_its_walls_by_segment_and_skips_the_axis() {
    // A half disc on the y axis of the xy plane: a sphere, every wall from the arc.
    let half = Loop2 {
        segs: vec![
            Seg2::Line { a: Vec2::new(0.0, -5.0), b: Vec2::new(0.0, 5.0) },
            Seg2::Arc { center: Vec2::ZERO, radius: 5.0, start: PI / 2.0, sweep: -PI },
        ],
    };
    let r = region(half);
    let b = smlib_sweeps::revolve(&Plane::XY, &pieces_of(&r), Vec3::ZERO, Vec3::Y, TAU, false).unwrap();
    close(volume(&b), 4.0 / 3.0 * PI * 125.0, 1e-3, "sphere (measured on a mesh)");
    assert!(origins(&b).iter().all(|o| *o == profile(1)), "{:?}", origins(&b));
    // A quarter turn of a square off the axis: two caps and four walls.
    let sq = region(Loop2::polygon(&[Vec2::new(6.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(8.0, 2.0), Vec2::new(6.0, 2.0)]));
    let b = smlib_sweeps::revolve(&Plane::XY, &pieces_of(&sq), Vec3::ZERO, Vec3::Y, PI / 2.0, false).unwrap();
    close(volume(&b), PI / 2.0 * 7.0 * 4.0, 1e-3, "quarter ring");
    let mut want = vec![cap(false), cap(true), profile(0), profile(1), profile(2), profile(3)];
    want.sort();
    assert_eq!(origins(&b), want);
}

#[test]
fn a_loft_and_a_screw_sweep_name_their_ends() {
    let square = |z: f64| {
        let r = region(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]));
        (Plane::XY.offset(z), pieces_of(&r))
    };
    let b = smlib_sweeps::loft(&[square(0.0), square(8.0)], 0).unwrap();
    close(volume(&b), 800.0, 1e-6, "loft");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)) && o.iter().filter(|x| x.contains("Profile")).count() == 4, "{o:?}");
    // A 0.4 mm square tooth at radius 4 in the xz plane, three turns of pitch 1 about z.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let tooth = region(Loop2::polygon(&[Vec2::new(4.0, 0.0), Vec2::new(4.4, 0.0), Vec2::new(4.4, 0.4), Vec2::new(4.0, 0.4)]));
    let b = smlib_sweeps::screw(&xz, &pieces_of(&tooth), Vec3::ZERO, Vec3::Z, 1.0, 3.0).unwrap();
    close(volume(&b), 0.16 * TAU * 4.2 * 3.0, 1e-3, "screw");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)), "{o:?}");
}

#[test]
fn a_sweep_keeps_a_profile_off_its_path_where_it_lies() {
    // A disc 5 mm beside a quarter-arc path of radius 20 about (-20, 0, 0): Pappus at 25.
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
    let disc = region(Loop2::circle(Vec2::new(5.0, 0.0), 2.0));
    let path = [crate::PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(-20.0, 0.0, 0.0), axis: -Vec3::Y, angle: PI / 2.0 }];
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&disc), &path, false).unwrap();
    close(volume(&b), PI * 4.0 * (PI / 2.0 * 25.0), 1e-3, "bent tube");
}

fn numbered(r: &Region2) -> crate::numbered::NumberedRegion {
    number_regions(std::slice::from_ref(r)).pop().unwrap().oriented()
}

#[test]
fn a_sweep_twists_scales_and_follows_rails_through_stations() {
    let square = region(Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), Vec2::new(5.0, 5.0), Vec2::new(-5.0, 5.0)]));
    let up = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 40.0) }];
    // Turning about the section's centre keeps its area: V = 100 * 40, the caps and the four
    // walls named.
    let ctl = crate::SweepOptions { twist: PI / 2.0, ..Default::default() };
    let b = smlib_sweeps::sweep_controlled(&Plane::XY, &numbered(&square), &up, &ctl).unwrap();
    close(volume(&b), 4000.0, 1e-3, "twisted square");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)) && (0..4).all(|k| o.contains(&profile(k))), "{o:?}");
    // Scaled from 5 to 10 over 30, or between rails that widen as much: a cone frustum.
    let disc = region(Loop2::circle(Vec2::ZERO, 5.0));
    let frustum = |h: f64| h / 3.0 * PI * (25.0 + 100.0 + 50.0);
    let short = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 30.0) }];
    let ctl = crate::SweepOptions { scale: 2.0, ..Default::default() };
    close(volume(&smlib_sweeps::sweep_controlled(&Plane::XY, &numbered(&disc), &short, &ctl).unwrap()), frustum(30.0), 1e-3, "end scale");
    let rails = [vec![Vec3::new(5.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 30.0)], vec![Vec3::new(-5.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 30.0)]];
    for n in 1..=2 {
        let ctl = crate::SweepOptions { rails: rails[..n].to_vec(), ..Default::default() };
        close(volume(&smlib_sweeps::sweep_controlled(&Plane::XY, &numbered(&disc), &short, &ctl).unwrap()), frustum(30.0), 1e-3, "rails");
    }
}

/// A half turn carries the square's smooth knot across the side of the stock.
#[test]
fn a_twisted_sweep_cut_passes_the_decoded_body_check() {
    use solidcore_ops::sweep::{
        Curve,
        controlled::{ControlledSweep, Piece, sweep_controlled},
    };

    let stock = crate::box_solid(Vec3::new(-3.0, -3.0, 1.0), Vec3::new(0.0, 3.0, 9.0)).unwrap();
    let profile = [
        Curve::Nurbs {
            degree: 1,
            points: vec![[-1.0, -1.0, 0.0, 1.0], [-0.25, -1.0, 0.0, 1.0], [1.0, -1.0, 0.0, 1.0]],
            knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
        },
        Curve::Line { start: [1.0, -1.0, 0.0], end: [1.0, 1.0, 0.0] },
        Curve::Line { start: [1.0, 1.0, 0.0], end: [-1.0, 1.0, 0.0] },
        Curve::Line { start: [-1.0, 1.0, 0.0], end: [-1.0, -1.0, 0.0] },
    ];
    let path = [Piece::Line { a: [0.0; 3], b: [0.0, 0.0, 10.0] }];
    let (tool, _) = sweep_controlled(&profile, [0.0, 0.0, 1.0], &path, &ControlledSweep { twist: PI, ..Default::default() }).unwrap();
    let tool = Body::from_record(tool.to_record().unwrap().0).unwrap();

    let (cut, _) = crate::validating(crate::Validation::EachStep, || crate::boolean(&stock, &tool, crate::BoolOp::Cut));
    let cut = cut.unwrap().expect("the sweep leaves part of the stock");
    match crate::validation::check_decoded("twisted sweep cut", cut.record()).unwrap() {
        crate::validation::DecodedCheck::Valid => {}
        crate::validation::DecodedCheck::Refused(detail) => panic!("{detail}"),
    }
    assert_eq!(cut.shell_count(), 1);
    // At every z of the stock, its side x = 0 bisects the square by symmetry.
    let expected = 3.0 * 6.0 * 8.0 - 2.0 * 8.0;
    let measured = volume(&cut);
    assert!((measured - expected).abs() <= 1e-5, "volume {measured}, expected {expected}");
}

/// An 8 x 5 rectangle on the xy plane, centred on the path's start.
fn bar_section() -> Region2 {
    region(Loop2::polygon(&[Vec2::new(-4.0, -2.5), Vec2::new(4.0, -2.5), Vec2::new(4.0, 2.5), Vec2::new(-4.0, 2.5)]))
}

#[test]
fn a_sweep_round_a_corner_meets_in_a_mitre_and_names_every_wall() {
    // 30 up then 40 across: mitred, the outer side gains what the inner loses, V = A (l1 + l2).
    let path = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 30.0) },
        crate::PathSeg::Line { a: Vec3::new(0.0, 0.0, 30.0), b: Vec3::new(40.0, 0.0, 30.0) },
    ];
    let b = smlib_sweeps::sweep(&Plane::XY, &pieces_of(&bar_section()), &path, false).unwrap();
    close(volume(&b), 2800.0, 1e-9, "mitred bar");
    // Each leg's four walls (the side walls in the bend's plane are one face round the corner,
    // flat as they are) from the four segments; the start and the end cap.
    let o = origins(&b);
    assert_eq!(o.iter().filter(|x| **x == cap(false)).count(), 1, "{o:?}");
    assert_eq!(o.iter().filter(|x| **x == cap(true)).count(), 1, "{o:?}");
    assert!(o.iter().all(|x| x.contains("Profile") || x.contains("Cap")), "{o:?}");
    for k in 0..4 {
        assert!(o.contains(&profile(k)), "segment {k}: {o:?}");
    }
    // Every wall of a straight leg is a plane.
    assert!((0..b.face_count()).all(|i| b.planar_face(i).is_some()), "{o:?}");
}

#[test]
fn a_sweep_round_a_closed_path_has_no_caps() {
    // A square path of side 40 round the origin, the section in the plane square to its first
    // side at its middle: four mitred legs closing on themselves. Each leg's centre line is 40,
    // so V = A 4 40 (the mitres trade what they add and take).
    let c = [Vec3::new(20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), Vec3::new(-20.0, 20.0, 0.0), Vec3::new(-20.0, -20.0, 0.0)];
    let start = Vec3::new(20.0, 0.0, 0.0);
    let mut path = vec![crate::PathSeg::Line { a: start, b: c[1] }];
    for i in 1..4 {
        path.push(crate::PathSeg::Line { a: c[i], b: c[(i + 1) % 4] });
    }
    path.push(crate::PathSeg::Line { a: c[0], b: start });
    let plane = Plane { origin: start, x: Vec3::X, y: Vec3::Z };
    let sq = region(Loop2::polygon(&[Vec2::new(-2.0, -1.0), Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0), Vec2::new(-2.0, 1.0)]));
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&sq), &path, false).unwrap();
    close(volume(&b), 8.0 * 160.0, 1e-9, "square frame");
    let o = origins(&b);
    assert!(o.iter().all(|x| x.contains("Profile")), "no caps round a closed path: {o:?}");
}

/// #38472: a profile on a corner of a closed path gives one body, whichever side the path is given
/// from. A regular octagon of side 40, its first corner at 0 degrees: the outline `d` outside it
/// holds `320 d + S d^2` more than the octagon and the one `d` inside it `320 d - S d^2` less, with
/// `S = 8 tan(45/2) = 8 (sqrt 2 - 1)`, as each corner turns 45 degrees. A 4 wide, 3 high profile
/// - in the plane of the side it stands at an end of, outside, is `d = 4 sin 45 = 2 sqrt 2` from
///   the side it is drawn across: `V = 3 (640 sqrt 2 + 8 S) = 2112 sqrt 2 - 192`. Given from the
///   side's far end, that side last, it came out as 1045.18;
/// - square to the side that leaves its corner, inside, is `d = 4`: `V = 3 (1280 - 16 S) =
///   4224 - 384 sqrt 2`. It could come out as if drawn across the side that arrives.
///
/// One square to the side that arrives, the path given from its corner, is carried as before, as if
/// across the side that leaves, `d = 2 sqrt 2`: `V = 3 (640 sqrt 2 - 8 S) = 1728 sqrt 2 + 192`. So
/// is one 44 wide in the plane of a side of 40, over both its corners, from the one it is drawn
/// at, `d = 44 sin 45 = 22 sqrt 2` inside: `V = 3 (7040 sqrt 2 - 968 S) = 23232 - 2112 sqrt 2`.
#[test]
fn a_profile_on_a_corner_of_a_closed_path_sweeps_one_body_from_any_first_side() {
    let r = 20.0 / (PI / 8.0).det_sin();
    let corner = |i: usize| {
        let a = PI / 4.0 * (i % 8) as f64;
        Vec3::new(r * a.det_cos(), r * a.det_sin(), 0.0)
    };
    let from = |k: usize| -> Vec<crate::PathSeg> { (k..k + 8).map(|i| crate::PathSeg::Line { a: corner(i), b: corner(i + 1) }).collect() };
    let back = |k: usize| -> Vec<crate::PathSeg> { from(k).iter().rev().map(crate::PathSeg::reversed).collect() };
    let wide = |a: f64, b: f64| pieces_of(&region(Loop2::polygon(&[Vec2::new(a, 0.0), Vec2::new(b, 0.0), Vec2::new(b, 3.0), Vec2::new(a, 3.0)])));
    let side = |i: usize| (corner(i + 1) - corner(i)).normalized().unwrap();
    let at = |i: usize, x: Vec3| Plane { origin: corner(i), x, y: Vec3::Z };
    let swept = |plane: &Plane, pieces: &[Piece], path: &[crate::PathSeg], want: f64, what: &str| {
        let b = smlib_sweeps::sweep(plane, pieces, path, false).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(b.validity(), Vec::<String>::new(), "{what}");
        close(volume(&b), want, 1e-6, what);
    };
    let root = 2f64.sqrt();
    let outside = 2112.0 * root - 192.0;
    let inside = 4224.0 - 384.0 * root;
    for k in 0..8 {
        swept(&at(0, side(0)), &wide(-4.0, 0.0), &from(k), outside, &format!("beside the start of the first side, from {k}"));
        swept(&at(1, side(0)), &wide(0.0, 4.0), &from(k), outside, &format!("beside the end of the first side, from {k}"));
        swept(&at(0, side(0)), &wide(-4.0, 0.0), &back(k), outside, &format!("beside the first side, the other way round, from {k}"));
        swept(&at(0, Vec3::Z.cross(side(0))), &wide(0.0, 4.0), &from(k), inside, &format!("square to the first side, from {k}"));
    }
    let narrower = 1728.0 * root + 192.0;
    swept(&at(0, Vec3::Z.cross(side(7))), &wide(0.0, 4.0), &from(0), narrower, "square to the last side");
    swept(&at(1, side(0)), &wide(-44.0, 0.0), &from(1), 23232.0 - 2112.0 * root, "over the whole of the last side");
}

/// #38472: a profile clear of the path's corners is swept from the path's start, on its plane, as
/// before, though another corner on that plane is nearer. Round (0, 0), (100, 0), (100, 140) and
/// (0, 40), a profile 22 to 26 up the side x = 0, 3 high, is square to the first side and that far
/// inside it. The outline `d` inside holds `P d - S d^2` less than the path's, with the length
/// `P = 280 + 100 sqrt 2` and `S = 1 + 1 + tan 67.5 + tan 22.5 = 2 + 2 sqrt 2` (turns of 90, 90, 135
/// and 45 degrees), so `V = 3 (4 P - (26^2 - 22^2) S) = 2208 + 48 sqrt 2`. Taken as if it stood on
/// the corner (0, 40) it was about 2649.
#[test]
fn a_profile_clear_of_a_closed_paths_corners_is_swept_from_the_paths_start() {
    let c = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), Vec3::new(100.0, 140.0, 0.0), Vec3::new(0.0, 40.0, 0.0)];
    let path: Vec<crate::PathSeg> = (0..4).map(|i| crate::PathSeg::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let profile = region(Loop2::polygon(&[Vec2::new(22.0, 0.0), Vec2::new(26.0, 0.0), Vec2::new(26.0, 3.0), Vec2::new(22.0, 3.0)]));
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&profile), &path, false).unwrap();
    assert_eq!(b.validity(), Vec::<String>::new());
    close(volume(&b), 2208.0 + 48.0 * 2f64.sqrt(), 1e-6, "clear of the corners");
}

/// #43932 beside #38472: the same wherever the last corner lies, `e` past the profile's plane, on it or
/// short of it: the path crosses that plane just before the corner, at it, or only at its start. With
/// `a = atan(e / (40 - e))` the turns are `90 - a`, 90, 135 and `45 + a` degrees, and `V = 3 (4 P -
/// (26^2 - 22^2) S)` as above, `S` the sum of the tangents of half the turns.
#[test]
fn a_profile_clear_of_a_closed_paths_corner_stays_at_the_start_wherever_the_corner_is() {
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
    let profile = region(Loop2::polygon(&[Vec2::new(22.0, 0.0), Vec2::new(26.0, 0.0), Vec2::new(26.0, 3.0), Vec2::new(22.0, 3.0)]));
    for e in [-0.5, -0.01, -1e-5, 0.0, 1e-5, 0.01, 0.5] {
        let c = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), Vec3::new(100.0, 140.0, 0.0), Vec3::new(-e, 40.0 - e, 0.0)];
        let path: Vec<crate::PathSeg> = (0..4).map(|i| crate::PathSeg::Line { a: c[i], b: c[(i + 1) % 4] }).collect();
        let length: f64 = (0..4).map(|i| c[i].dist(c[(i + 1) % 4])).sum();
        let a = (e / (40.0 - e)).det_atan();
        let turns: f64 = [FRAC_PI_2 - a, FRAC_PI_2, 0.75 * PI, 0.25 * PI + a].iter().map(|t| (0.5 * t).det_tan()).sum();
        let b = smlib_sweeps::sweep(&plane, &pieces_of(&profile), &path, false).unwrap_or_else(|x| panic!("{e}: {x}"));
        assert_eq!(b.validity(), Vec::<String>::new(), "{e}");
        close(volume(&b), 3.0 * (4.0 * length - 192.0 * turns), 1e-6, &format!("corner {e} past the plane"));
    }
}

/// #43932 round a closed path: a frame of side 40 from the middle of its right side, the 4 x 3 profile
/// about the middle of the left one, on the plane the path starts on. It is swept as it stands across
/// the left side, so `V = 12 (160)`, 2 to each side of the path. Hollow, with a hole of 2 x 1 about the
/// path, it is a tube and `V = 10 (160)`.
#[test]
fn a_profile_on_the_far_side_of_a_closed_path_is_swept_as_it_stands() {
    let c = [(20.0, 0.0), (20.0, 20.0), (-20.0, 20.0), (-20.0, -20.0), (20.0, -20.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
    let path: Vec<crate::PathSeg> = (0..5).map(|i| crate::PathSeg::Line { a: c[i], b: c[(i + 1) % 5] }).collect();
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let ring =
        |x: f64, y: f64| Loop2::polygon(&[Vec2::new(-20.0 - x, -y), Vec2::new(-20.0 + x, -y), Vec2::new(-20.0 + x, y), Vec2::new(-20.0 - x, y)]);
    let hollow = Region2 { outer: ring(2.0, 1.5), holes: vec![ring(1.0, 0.5)] };
    for (what, profile, want) in [("frame", region(ring(2.0, 1.5)), 1920.0), ("tube", hollow, 1600.0)] {
        let b = smlib_sweeps::sweep(&plane, &pieces_of(&profile), &path, false).unwrap_or_else(|x| panic!("{what}: {x}"));
        assert_eq!(b.validity(), Vec::<String>::new(), "{what}");
        close(volume(&b), want, 1e-6, what);
        let m = crate::measure(&b).unwrap();
        assert!((m.bbox.min.x + 22.0).abs() < 1e-6 && (m.bbox.max.x - 22.0).abs() < 1e-6, "{what}: {:?}", m.bbox);
    }
}

/// #38472 with an arc for a side: a circle of radius 20 less the piece below y = -10, so 240
/// degrees of arc and a chord of `20 sqrt 3`, given in halves, that meet at 60 degree turns. From
/// each of the three starts, a 4 wide, 3 high profile outside:
/// - square to the arc where it leaves the chord. The chord's band is `4 (20 sqrt 3)`, the arc's
///   `(4 pi / 3) (20 (4) + 4^2 / 2)`, and each corner's mitre adds `4^2 tan 30`:
///   `V = 3 (80 sqrt 3 + 352 pi / 3 + 32 / sqrt 3) = 272 sqrt 3 + 352 pi`;
/// - in the chord's plane beside its start, so drawn across the arc that arrives there, at 60
///   degrees to it and `d = 4 sin 60 = 2 sqrt 3` wide. Its far end is `r` from the centre with
///   `r^2 = (10 sqrt 3 + 4)^2 + 10^2 = 416 + 80 sqrt 3`, so the arc's band is
///   `(4 pi / 3) (r^2 - 20^2) / 2`, the chord's `20 sqrt 3 d = 120` and the mitres `2 d^2 tan 30`:
///   `V = 3 ((4 pi / 3) (8 + 40 sqrt 3) + 120 + 8 sqrt 3)`.
#[test]
fn a_profile_on_a_corner_between_a_line_and_an_arc_sweeps_one_body_from_any_first_side() {
    let root = 3f64.sqrt();
    let (a, b) = (Vec3::new(-10.0 * root, -10.0, 0.0), Vec3::new(10.0 * root, -10.0, 0.0));
    let middle = Vec3::new(0.0, -10.0, 0.0);
    let path = [
        crate::PathSeg::Line { a: middle, b },
        crate::PathSeg::Arc { a: b, center: Vec3::ZERO, axis: Vec3::Z, angle: 4.0 * PI / 3.0 },
        crate::PathSeg::Line { a, b: middle },
    ];
    let wide = |from: f64| {
        let to = from + 4.0;
        pieces_of(&region(Loop2::polygon(&[Vec2::new(from, 0.0), Vec2::new(to, 0.0), Vec2::new(to, 3.0), Vec2::new(from, 3.0)])))
    };
    let square = Plane { origin: b, x: b * (1.0 / 20.0), y: Vec3::Z };
    let beside = Plane { origin: a, x: Vec3::X, y: Vec3::Z };
    for k in 0..3 {
        let mut path = path;
        path.rotate_left(k);
        for (what, plane, from, want) in [
            ("square to the arc", &square, 0.0, 272.0 * root + 352.0 * PI),
            ("beside the chord", &beside, -4.0, 3.0 * (4.0 * PI / 3.0 * (8.0 + 40.0 * root) + 120.0 + 8.0 * root)),
        ] {
            let body = smlib_sweeps::sweep(plane, &wide(from), &path, false).unwrap_or_else(|e| panic!("{what}, from {k}: {e}"));
            assert_eq!(body.validity(), Vec::<String>::new(), "{what}, from {k}");
            close(volume(&body), want, 1e-6, &format!("{what}, from {k}"));
        }
    }
}

/// #38472 with a twist: a 4 x 4 square centred on a corner of a regular octagon of side 40, square
/// to the side that leaves, turned a quarter (onto itself) on the way round, from each first side.
/// Its middle is on the path, so the twist and the mitres change nothing: `V = 16 (320) = 5120`.
#[test]
fn a_twisted_sweep_from_a_corner_of_a_closed_path_is_one_body_from_any_first_side() {
    let r = 20.0 / (PI / 8.0).det_sin();
    let corner = |i: usize| {
        let a = PI / 4.0 * (i % 8) as f64;
        Vec3::new(r * a.det_cos(), r * a.det_sin(), 0.0)
    };
    let along = (corner(1) - corner(0)).normalized().unwrap();
    let plane = Plane { origin: corner(0), x: Vec3::Z.cross(along), y: Vec3::Z };
    let square = numbered(&region(Loop2::polygon(&[Vec2::new(-2.0, -2.0), Vec2::new(2.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)])));
    let ctl = crate::SweepOptions { twist: PI / 2.0, ..Default::default() };
    for k in 0..8 {
        let path: Vec<crate::PathSeg> = (k..k + 8).map(|i| crate::PathSeg::Line { a: corner(i), b: corner(i + 1) }).collect();
        let b = smlib_sweeps::sweep_controlled(&plane, &square, &path, &ctl).unwrap_or_else(|e| panic!("from {k}: {e}"));
        close(volume(&b), 5120.0, 1e-6, &format!("twisted, from {k}"));
    }
}

/// #38472 with an angle to a flat face (#40204): a profile 4 across the path and 2 along Z, centred
/// on a corner of the same octagon, first turned a quarter about the path. From each first side it
/// stands 4 high and 2 across: `V = 8 (320) = 2560`, from z = -2 to 2.
#[test]
fn an_angle_to_the_faces_holds_from_a_corner_of_a_closed_path() {
    let r = 20.0 / (PI / 8.0).det_sin();
    let corner = |i: usize| {
        let a = PI / 4.0 * (i % 8) as f64;
        Vec3::new(r * a.det_cos(), r * a.det_sin(), 0.0)
    };
    let along = (corner(1) - corner(0)).normalized().unwrap();
    let plane = Plane { origin: corner(0), x: Vec3::Z.cross(along), y: Vec3::Z };
    let flat = numbered(&region(Loop2::polygon(&[Vec2::new(-2.0, -1.0), Vec2::new(2.0, -1.0), Vec2::new(2.0, 1.0), Vec2::new(-2.0, 1.0)])));
    let ctl = crate::SweepOptions { orientation: crate::SweepOrientation::Direction(Vec3::Z), lean: PI / 2.0, ..Default::default() };
    for k in 0..8 {
        let path: Vec<crate::PathSeg> = (k..k + 8).map(|i| crate::PathSeg::Line { a: corner(i), b: corner(i + 1) }).collect();
        let b = smlib_sweeps::sweep_controlled(&plane, &flat, &path, &ctl).unwrap_or_else(|e| panic!("from {k}: {e}"));
        close(volume(&b), 2560.0, 1e-6, &format!("leaned, from {k}"));
        let bb = b.exact_bounds().unwrap();
        close(bb.max.z, 2.0, 1e-6, &format!("top, from {k}"));
        close(bb.min.z, -2.0, 1e-6, &format!("bottom, from {k}"));
    }
}

/// #19621: a closed path of tangent arcs that turn both ways, a six-lobed flower round (60, 60)
/// in z = 0. Six lobes of radius 12 about the points 30 from the centre at 0°, 60°, ..., and six
/// valleys of radius d - 12 about the points 40 from it at 30°, 90°, ..., where d, the distance
/// between neighbouring lobe and valley centres, is sqrt(30² + 40² - 2·30·40·cos 30°), so each
/// valley touches its two lobes. A lobe turns left through 2π - 2α and a valley right through 2β,
/// with α and β the triangle's angles at the lobe and valley centres. The profile, 8 wide and 25
/// high, is square to the path and centred on it, and every radius is more than its half-width 4,
/// so the volume is the area times the path's length (Pappus): 200 · L, with
/// L = 6 (12 (2π - 2α) + 2 (d - 12) β) = 277.22588372877. The issue measured the closed path
/// 3e-5 too small (main at 32efab6cf), wherever it started, while the same arcs left open swept
/// exactly; both starts are held here. The measurement is within 2e-7 on these faces
/// (`solidcraft_smlib::MEASURE_ACCURACY`), hence 1e-6.
#[test]
fn a_sweep_round_a_closed_path_of_arcs_that_turn_both_ways_keeps_its_volume() {
    let centre = Vec3::new(60.0, 60.0, 0.0);
    let at = |r: f64, deg: f64| centre + Vec3::new(r * deg.to_radians().det_cos(), r * deg.to_radians().det_sin(), 0.0);
    let d = (2500.0 - 1200.0 * 3.0f64.sqrt()).sqrt();
    let alpha = ((900.0 + d * d - 1600.0) / (60.0 * d)).det_acos();
    let beta = ((1600.0 + d * d - 900.0) / (80.0 * d)).det_acos();
    let length = 6.0 * (12.0 * (TAU - 2.0 * alpha) + 2.0 * (d - 12.0) * beta);
    close(length, 277.22588372877, 1e-12, "the flower's length");
    let lobe = |k: usize| at(30.0, 60.0 * k as f64);
    let valley = |k: usize| at(40.0, 30.0 + 60.0 * k as f64);
    // Where lobe `k` touches valley `j`: 12 from the lobe's centre towards the valley's.
    let touch = |k: usize, j: usize| {
        let (p, q) = (lobe(k), valley(j));
        p + (q - p) * (12.0 / d)
    };
    // A lobe turns left (about +z), a valley right (about -z), each by a positive angle.
    let arc = |a: Vec3, center: Vec3, axis: Vec3, angle: f64| crate::PathSeg::Arc { a, center, axis, angle };
    // Lobe k from valley k - 1 to valley k, then valley k to lobe k + 1, round the six lobes.
    let round_from = |first: usize| -> Vec<crate::PathSeg> {
        let mut path = Vec::new();
        for i in 0..6 {
            let k = (first + i) % 6;
            path.push(arc(touch(k, (k + 5) % 6), lobe(k), Vec3::Z, TAU - 2.0 * alpha));
            path.push(arc(touch(k, k), valley(k), -Vec3::Z, 2.0 * beta));
        }
        path
    };
    let rect = region(Loop2::polygon(&[Vec2::new(-4.0, -12.5), Vec2::new(4.0, -12.5), Vec2::new(4.0, 12.5), Vec2::new(-4.0, 12.5)]));
    // The profile square to the path at `start`, heading along `along`: x to the left, y up.
    let swept = |path: &[crate::PathSeg], start: Vec3, along: Vec3| {
        let plane = Plane { origin: start, x: Vec3::Z.cross(along), y: Vec3::Z };
        volume(&smlib_sweeps::sweep(&plane, &pieces_of(&rect), path, false).unwrap())
    };
    // Starting where lobe 0 meets valley 5 (lobe 0 whole), heading along the lobe there.
    let from_a_join = round_from(0);
    let start = touch(0, 5);
    let along = Vec3::Z.cross(start - lobe(0)).normalized().unwrap();
    close(swept(&from_a_join, start, along), 200.0 * length, 1e-6, "closed flower, starting at a join");
    // Starting half way round lobe 0, at its outermost point (102, 60), heading +y: lobe 0 is
    // split there, its second half first and its first half last (13 arcs).
    let mid = at(42.0, 0.0);
    let mut from_mid = vec![arc(mid, lobe(0), Vec3::Z, PI - alpha)];
    from_mid.extend(round_from(0).into_iter().skip(1));
    from_mid.push(arc(touch(0, 5), lobe(0), Vec3::Z, PI - alpha));
    close(swept(&from_mid, mid, Vec3::Y), 200.0 * length, 1e-6, "closed flower, starting mid-lobe");
}

#[test]
fn a_loft_through_holed_sections_keeps_the_hole_and_names_its_walls() {
    let ring = |z: f64| {
        let r = Region2 { outer: Loop2::circle(Vec2::ZERO, 20.0), holes: vec![Loop2::circle(Vec2::ZERO, 12.0)] };
        (Plane::XY.offset(z), r)
    };
    let b = crate::loft_regions(&[ring(0.0), ring(20.0)]).unwrap();
    close(volume(&b), PI * (400.0 - 144.0) * 20.0, 1e-3, "tube");
    let o = origins(&b);
    assert_eq!(b.face_count(), 4, "{o:?}");
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)), "{o:?}");
    assert_eq!(o.iter().filter(|x| x.contains("Profile")).count(), 2, "outer wall and bore: {o:?}");
}

#[test]
fn a_loft_to_a_point_is_a_pyramid() {
    let sq = Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)]);
    let b = crate::loft_to_point(&Plane::XY, &sq, Vec3::new(0.0, 0.0, 15.0)).unwrap();
    close(volume(&b), 2000.0, 1e-9, "pyramid");
    let mut want = vec![cap(false), profile(0), profile(1), profile(2), profile(3)];
    want.sort();
    assert_eq!(origins(&b), want);
}

/// #12195: a loft to a point with a tangent tip is a dome. Over the square of half side 10 to
/// the point 15 above its centre, the wall on the edge y = -10 is
/// (x cos t, -10 cos t, 15 sin t), a quarter ellipse from each point of the edge, so the dome's
/// volume is 2/3 x 400 x 15 = 4000 and the wall's outward normal runs along
/// (0, -15 cos t, 10 sin t): square to the base's plane at the base, and along +z at the tip.
/// Its faces are named as the pyramid's. A circle of radius 10 to the point 10 above its centre
/// is the hemisphere: volume 2/3 pi 10^3, area 3 pi 10^2 with its base.
#[test]
fn a_loft_to_a_point_with_a_tangent_tip_is_a_dome() {
    let sq = Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)]);
    let b = crate::loft_to_point_tangent(&Plane::XY, &sq, Vec3::new(0.0, 0.0, 15.0)).unwrap();
    close(volume(&b), 4000.0, 1e-7, "dome");
    let mut want = vec![cap(false), profile(0), profile(1), profile(2), profile(3)];
    want.sort();
    assert_eq!(origins(&b), want);
    for t in [0.2, FRAC_PI_2 / 2.0, 1.5, FRAC_PI_2 - 1e-3] {
        let at = Vec3::new(3.0 * t.det_cos(), -10.0 * t.det_cos(), 15.0 * t.det_sin());
        let got = (0..b.face_count()).find_map(|f| b.face_normal_at(f, at).ok().flatten()).unwrap_or_else(|| panic!("no face at t = {t}"));
        let len = (15.0 * t.det_cos()).det_hypot(10.0 * t.det_sin());
        let want = Vec3::new(0.0, -15.0 * t.det_cos() / len, 10.0 * t.det_sin() / len);
        assert!((got - want).len() < 1e-9, "normal at t = {t}: {got:?} vs {want:?}");
    }
    // Below the base and off its centre: the same volume, the base's area times 2/3 of the height.
    let b = crate::loft_to_point_tangent(&Plane::XY, &sq, Vec3::new(4.0, -7.0, -15.0)).unwrap();
    close(volume(&b), 4000.0, 1e-7, "dome below, off centre");
    let b = crate::loft_to_point_tangent(&Plane::XY, &Loop2::circle(Vec2::ZERO, 10.0), Vec3::new(0.0, 0.0, 10.0)).unwrap();
    let m = crate::measure(&b).unwrap();
    close(m.volume, 2000.0 * PI / 3.0, 1e-7, "hemisphere");
    close(m.area, 300.0 * PI, 1e-7, "hemisphere and its base");
    assert!(crate::loft_to_point_tangent(&Plane::XY, &sq, Vec3::new(1.0, 1.0, 0.0)).is_err(), "a point in the base's plane");
}

#[test]
fn a_drafted_extrusion_stands_on_a_straight_foot() {
    // A 10 x 10 square, 1 straight, then sloping out 5 degrees (taken from the base) up to 10:
    // the prism 100 and the frustum from 10 to 10 + 2 x 10 tan 5 over 9.
    let sq = region(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]));
    let taper = 5f64.to_radians();
    let b = smlib_sweeps::extrude(
        &Plane::XY,
        &pieces_of(&sq),
        Some(&sq),
        0.0,
        10.0,
        1.0,
        Some(Draft { taper, foot: 1.0, corner: crate::DraftCorner::default() }),
    )
    .unwrap();
    let (a1, s2) = (100.0, 10.0 + 2.0 * 10.0 * taper.det_tan());
    let a2 = s2 * s2;
    close(volume(&b), 100.0 + 9.0 / 3.0 * (a1 + a2 + (a1 * a2).sqrt()), 1e-9, "footed draft");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)), "{o:?}");
    // Each segment's foot and sloping wall.
    for k in 0..4 {
        assert_eq!(o.iter().filter(|x| **x == profile(k)).count(), 2, "segment {k}: {o:?}");
    }
}

#[test]
fn a_drafted_extrusion_with_a_hole_names_each_side_on_its_foot_and_its_slope() {
    // A 20 x 20 square round a 6 x 6 hole, 2 straight, then sloping 3 degrees (taken from the
    // base) up to 10: the outer side grows to 20 + 2 x 10 tan 3, the hole's narrows to
    // 6 - 2 x 10 tan 3, and each of the eight sides gives a foot and a sloping wall.
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
    let hole = Loop2::polygon(&[Vec2::new(7.0, 7.0), Vec2::new(7.0, 13.0), Vec2::new(13.0, 13.0), Vec2::new(13.0, 7.0)]);
    let r = Region2 { outer, holes: vec![hole] };
    let taper = 3f64.to_radians();
    let b = crate::extrude_tapered_between(&Plane::XY, &r, 0.0, 10.0, 2.0, 1.0, taper, crate::DraftCorner::default()).unwrap();
    let frustum = |s1: f64, s2: f64| 8.0 / 3.0 * (s1 * s1 + s2 * s2 + s1 * s2);
    let grow = 2.0 * 10.0 * taper.det_tan();
    close(volume(&b), (400.0 - 36.0) * 2.0 + frustum(20.0, 20.0 + grow) - frustum(6.0, 6.0 - grow), 1e-9, "drafted ring");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)), "{o:?}");
    for k in 0..8 {
        assert_eq!(o.iter().filter(|x| **x == profile(k)).count(), 2, "segment {k}: {o:?}");
    }
}

/// A half disc: the arc of radius 10 round the origin over the top, closed by the diameter.
fn half_disc() -> Loop2 {
    Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    }
}

/// The section of a loop whose arc meets a line at a corner (#32786) has its corner where the
/// moved circle crosses the moved line: moved 1 out, the half disc's arc of radius 11 meets the
/// line y = -1 at x = -sqrt(11^2 - 1) and x = sqrt(11^2 - 1), and both pieces end there. The
/// walls themselves are still refused at such a corner (their meeting is a conic).
#[test]
fn a_section_of_an_arc_meeting_a_line_at_a_corner_meets_where_circle_and_line_cross() {
    let segs = crate::build::section_loop(&half_disc(), 1.0, crate::DraftCorner::PreserveCurvature).unwrap();
    let x = (121.0f64 - 1.0).sqrt();
    let (left, right) = (Vec2::new(-x, -1.0), Vec2::new(x, -1.0));
    let [arc, line] = segs.as_slice() else { panic!("{segs:?}") };
    assert!(arc.start().dist(right) < 1e-12 && arc.end().dist(left) < 1e-12, "{arc:?}");
    assert!(line.start().dist(left) < 1e-12 && line.end().dist(right) < 1e-12, "{line:?}");
    assert!(matches!(arc, Seg2::Arc { radius, .. } if (radius - 11.0).abs() < 1e-12), "{arc:?}");
    let refused = crate::offset_loop(&half_disc(), 1.0).unwrap_err();
    assert!(refused.to_string().contains("an arc meets another edge at a corner"), "{refused}");
}

/// A face with a hole whose outline has arc-line corners tapers (#32786): the half disc round a
/// 4 x 4 square hole, sloping 4 degrees up to 10. The hole's walls are planes apart from the
/// outer ones, so the body is the half disc tapered on its own less the hole's frustum
/// (4 - 2 x 10 tan 4 at the top): the outer wall comes from the same builder either way, and
/// the hole's from the frustum formula.
#[test]
fn a_tapered_face_with_a_hole_and_arc_line_corners_is_the_outline_less_the_hole() {
    let taper = 4f64.to_radians();
    let build = |holes: Vec<Loop2>| {
        crate::extrude_tapered_between(&Plane::XY, &Region2 { outer: half_disc(), holes }, 0.0, 10.0, 0.0, 1.0, taper, crate::DraftCorner::default())
    };
    let plain = volume(&build(Vec::new()).unwrap());
    let hole = Loop2::polygon(&[Vec2::new(-2.0, 3.0), Vec2::new(-2.0, 7.0), Vec2::new(2.0, 7.0), Vec2::new(2.0, 3.0)]);
    let holed = volume(&build(vec![hole]).unwrap());
    let (s1, s2) = (4.0, 4.0 - 2.0 * 10.0 * taper.det_tan());
    let frustum = 10.0 / 3.0 * (s1 * s1 + s2 * s2 + s1 * s2);
    close(holed, plain - frustum, 1e-9, "half disc less the hole");
}

/// The section follows the draft's corner mode where the walls open out (#32786, CodeRabbit's
/// finding on the hole check): moved 1 out, the half disc's two arc-line corners get an arc of
/// radius 1 about the old corner with Round, two tangent runs to the tangents' crossing with
/// Tangent, and the circle-line crossing with PreserveCurvature. Each section's farthest point
/// along the corner's bisector at (10, 0) tells the three apart: 10 + 1 (Round), 11 along x with
/// the tangent run down to y = -1 (Tangent), and sqrt(120) at y = -1 (PreserveCurvature).
#[test]
fn a_sections_open_corners_follow_the_drafts_corner_mode() {
    let section = |corner| crate::build::section_loop(&half_disc(), 1.0, corner).unwrap();
    let pts = |segs: &[Seg2]| segs.iter().flat_map(|s| s.polyline(1e-4)).collect::<Vec<Vec2>>();
    // The farthest point towards the lower right corner (1, -1)/sqrt 2.
    let reach = |segs: &[Seg2]| pts(segs).iter().map(|p| (p.x - p.y) / 2f64.sqrt()).fold(f64::MIN, f64::max);
    let round = section(crate::DraftCorner::Round);
    let tangent = section(crate::DraftCorner::Tangent);
    let carrier = section(crate::DraftCorner::PreserveCurvature);
    assert_eq!(round.len(), 4, "{round:?}");
    assert!(round.iter().filter(|s| matches!(s, Seg2::Arc { radius, center, .. } if (radius - 1.0).abs() < 1e-12 && center.y.abs() < 1e-12 && (center.x.abs() - 10.0).abs() < 1e-12)).count() == 2, "{round:?}");
    assert_eq!(tangent.len(), 6, "{tangent:?}");
    // Round: the arc about (10, 0) of radius 1 reaches 10/sqrt 2 + 1; Tangent: the corner (11, -1)
    // reaches 12/sqrt 2; PreserveCurvature: (sqrt 120, -1) reaches (sqrt 120 + 1)/sqrt 2.
    close(reach(&round), 10.0 / 2f64.sqrt() + 1.0, 1e-6, "round reach");
    close(reach(&tangent), 12.0 / 2f64.sqrt(), 1e-9, "tangent reach");
    close(reach(&carrier), (120f64.sqrt() + 1.0) / 2f64.sqrt(), 1e-9, "carrier reach");
    // Each is a closed loop.
    for segs in [&round, &tangent, &carrier] {
        for (a, b) in segs.iter().zip(segs.iter().cycle().skip(1)) {
            assert!(a.end().dist(b.start()) < 1e-9, "{segs:?}");
        }
    }
}

/// A circle is one arc and has no corner, so its section is the moved circle in every corner
/// mode (#32789 review): Round and Tangent sent it through the per-corner path, whose single kept
/// segment read as "the taper closes the profile", so a tapered profile with a round hole was
/// refused in those modes.
#[test]
fn a_circles_section_is_the_moved_circle_in_every_corner_mode() {
    let hole = Loop2::circle(Vec2::new(5.0, 5.0), 2.0);
    let carrier = crate::build::section_loop(&hole, 0.5, crate::DraftCorner::PreserveCurvature).unwrap();
    for corner in [crate::DraftCorner::Round, crate::DraftCorner::Tangent] {
        let section = crate::build::section_loop(&hole, 0.5, corner).unwrap_or_else(|e| panic!("{corner:?}: {e}"));
        assert_eq!(section, carrier, "{corner:?}");
    }
    assert!(matches!(carrier.as_slice(), [Seg2::Arc { radius, .. }] if (radius - 2.5).abs() < 1e-12), "{carrier:?}");
}

/// A notched square with a short chamfer at one corner, its walls moved 0.75 in (#32789 review):
/// the chamfer is taken away in the first round, so a second round works the corners out again.
/// Each of the notch's two inner corners gets one arc of radius 0.75, and the section closes.
/// Before, the first round's arcs were kept beside the second's: four arcs and a gap of 1.06.
#[test]
fn a_round_section_keeps_only_the_last_rounds_corner_arcs() {
    let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 9.8), (9.8, 10.0), (6.0, 10.0), (6.0, 6.0), (4.0, 6.0), (4.0, 10.0), (0.0, 10.0)];
    let notched = Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y)));
    let section = crate::build::section_loop(&notched, -0.75, crate::DraftCorner::Round).unwrap();
    let arcs: Vec<&Seg2> = section.iter().filter(|s| matches!(s, Seg2::Arc { .. })).collect();
    assert_eq!(arcs.len(), 2, "{section:?}");
    for (centre, arc) in [Vec2::new(6.0, 6.0), Vec2::new(4.0, 6.0)].into_iter().zip(&arcs) {
        assert!(matches!(arc, Seg2::Arc { center, radius, .. } if center.dist(centre) < 1e-12 && (radius - 0.75).abs() < 1e-12), "{arc:?}");
    }
    for (a, b) in section.iter().zip(section.iter().cycle().skip(1)) {
        assert!(a.end().dist(b.start()) < 1e-9, "{section:?}");
    }
}

#[test]
fn a_twisted_sweep_round_a_closed_path_joins_its_ends() {
    // An 8 x 8 square round a circle of radius 30, a quarter turn of twist (onto itself): Pappus.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let square = region(Loop2::polygon(&[Vec2::new(26.0, -4.0), Vec2::new(34.0, -4.0), Vec2::new(34.0, 4.0), Vec2::new(26.0, 4.0)]));
    let a = Vec3::new(30.0, 0.0, 0.0);
    let round = [
        crate::PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
        crate::PathSeg::Arc { a: -a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
    ];
    let ctl = crate::SweepOptions { twist: PI / 2.0, ..Default::default() };
    let b = smlib_sweeps::sweep_controlled(&xz, &numbered(&square), &round, &ctl).unwrap();
    close(volume(&b), 64.0 * TAU * 30.0, 1e-3, "twisted ring");
    assert!(origins(&b).iter().all(|o| o.contains("Profile")), "{:?}", origins(&b));
    // A twist that does not bring the square back onto itself cannot close.
    let ctl = crate::SweepOptions { twist: PI / 3.0, ..Default::default() };
    assert!(smlib_sweeps::sweep_controlled(&xz, &numbered(&square), &round, &ctl).is_err());
}

/// Turning with the path, a profile keeps its angle to the path all the way, so one whose
/// plane holds the path's direction where it starts sweeps no volume, round a circle in its own
/// plane or with a twist: SMLib can only make a flat solid, and the refusal says why. The same
/// square across the path sweeps A L (an 8 x 8 square round a circle of radius 30).
#[test]
fn a_profile_lying_along_the_path_is_refused_when_it_turns_with_it() {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let square = region(Loop2::polygon(&[Vec2::new(26.0, -4.0), Vec2::new(34.0, -4.0), Vec2::new(34.0, 4.0), Vec2::new(26.0, 4.0)]));
    let a = Vec3::new(30.0, 0.0, 0.0);
    // Round the Y axis: a circle in the XZ plane, the square's own.
    let flat = [
        crate::PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::Y, angle: PI },
        crate::PathSeg::Arc { a: -a, center: Vec3::ZERO, axis: Vec3::Y, angle: PI },
    ];
    let along = |e: crate::KernelError| assert!(e.to_string().contains("the profile lies along the path"), "{e}");
    along(smlib_sweeps::sweep(&xz, &pieces_of(&square), &flat, false).unwrap_err());
    let ctl = crate::SweepOptions { twist: PI / 2.0, ..Default::default() };
    along(smlib_sweeps::sweep_controlled(&xz, &numbered(&square), &flat, &ctl).unwrap_err());
    // Round the Z axis the path crosses the square's plane square to it.
    let round = [
        crate::PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
        crate::PathSeg::Arc { a: -a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
    ];
    close(volume(&smlib_sweeps::sweep(&xz, &pieces_of(&square), &round, false).unwrap()), 64.0 * TAU * 30.0, 1e-3, "ring");
}

/// A profile whose plane holds the path's direction at the start but that sits off the path still
/// sweeps a volume, and is not refused for it: a 2 x 2 rectangle in the plane x = 30 (spanning
/// y 10 to 12, z -1 to 1) turned once about the Z axis does not overlap itself (a point's radius
/// r satisfies r^2 = 900 + y^2, so each (r, z) comes from one point). Its volume is the integral
/// of 2 pi r dr dz over the region, and r dr = y dy, so V = 2 pi (2) (12^2 - 10^2) / 2 = 88 pi.
#[test]
fn a_profile_off_the_path_in_a_plane_holding_its_direction_still_sweeps() {
    let yz = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let rect = region(Loop2::polygon(&[Vec2::new(10.0, -1.0), Vec2::new(12.0, -1.0), Vec2::new(12.0, 1.0), Vec2::new(10.0, 1.0)]));
    let a = Vec3::new(30.0, 0.0, 0.0);
    let round = [
        crate::PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
        crate::PathSeg::Arc { a: -a, center: Vec3::ZERO, axis: Vec3::Z, angle: PI },
    ];
    let want = 88.0 * PI;
    close(volume(&smlib_sweeps::sweep(&yz, &pieces_of(&rect), &round, false).unwrap()), want, 1e-3, "ring");
    // A rectangle a thousandth off the path (its corner at local 0.001, 0.001) is off it too: its
    // points turn at radius sqrt(30^2 + y^2), so V = 2 pi h (b^2 - a^2) / 2 with h = 2, a = 0.001
    // and b = 2.001, which is 8.008 pi.
    let near = region(Loop2::polygon(&[Vec2::new(0.001, 0.001), Vec2::new(2.001, 0.001), Vec2::new(2.001, 2.001), Vec2::new(0.001, 2.001)]));
    close(volume(&smlib_sweeps::sweep(&yz, &pieces_of(&near), &round, false).unwrap()), 8.008 * PI, 1e-3, "near ring");
}

/// A profile off the path but in the path's own plane (a square in XZ beside a circle in XZ, and
/// one beside a straight line in XZ) stays in that plane at every station and sweeps no volume:
/// the refusal says so, where SMLib failed with a bare status (#29057). Its plane holding the
/// direction at the start alone is no reason (the profile off the path above still sweeps).
#[test]
fn a_profile_off_the_path_in_the_paths_own_plane_is_refused() {
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let square = region(Loop2::polygon(&[Vec2::new(50.0, -4.0), Vec2::new(58.0, -4.0), Vec2::new(58.0, 4.0), Vec2::new(50.0, 4.0)]));
    let a = Vec3::new(30.0, 0.0, 0.0);
    let flat = [
        crate::PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::Y, angle: PI },
        crate::PathSeg::Arc { a: -a, center: Vec3::ZERO, axis: Vec3::Y, angle: PI },
    ];
    let in_plane = |e: crate::KernelError| assert!(e.to_string().contains("the profile lies in the path's own plane"), "{e}");
    in_plane(smlib_sweeps::sweep(&xz, &pieces_of(&square), &flat, false).unwrap_err());
    let line = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 40.0) }];
    in_plane(smlib_sweeps::sweep(&xz, &pieces_of(&square), &line, false).unwrap_err());
}

/// A profile off the path whose plane holds the direction of a straight first line is carried along
/// that line within its own plane, so it sweeps no volume there, though the path then turns out of
/// the plane at a corner or round an arc: refused in words, where SMLib failed with a bare status.
#[test]
fn a_profile_off_the_path_in_the_plane_of_a_straight_side_is_refused() {
    let square = region(Loop2::polygon(&[Vec2::new(2.0, 2.0), Vec2::new(6.0, 2.0), Vec2::new(6.0, 5.0), Vec2::new(2.0, 5.0)]));
    let corner = Vec3::new(0.0, 20.0, 0.0);
    let first = crate::PathSeg::Line { a: Vec3::ZERO, b: corner };
    let across = crate::PathSeg::Line { a: corner, b: Vec3::new(-30.0, 20.0, 0.0) };
    let round = crate::PathSeg::Arc { a: corner, center: Vec3::new(-30.0, 20.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 };
    for next in [across, round] {
        let e = smlib_sweeps::sweep(&Plane::YZ, &pieces_of(&square), &[first, next], false).unwrap_err().to_string();
        assert!(e.contains("the profile lies along the path") && !e.contains("SMLib"), "{e}");
    }
}

#[test]
fn a_sweep_follows_a_free_form_path_as_a_curve() {
    // A 4 x 4 square along a planar S-shaped cubic Bézier (curvature radius above 20): V = A L.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let seg = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(0.0, 20.0), p2: Vec2::new(20.0, 20.0), p3: Vec2::new(20.0, 40.0) };
    let path = [crate::PathSeg::Curve { plane: xz, seg }];
    let sq = region(Loop2::polygon(&[Vec2::new(-2.0, -2.0), Vec2::new(2.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)]));
    let b = smlib_sweeps::sweep(&Plane::XY, &pieces_of(&sq), &path, false).unwrap();
    close(volume(&b), 16.0 * 46.220575543, 1e-3, "square along a Bézier");
    assert_eq!(b.face_count(), 6, "four smooth walls and two caps");
    // Twisted along it, through stations placed by length along the curve: the area is kept.
    let ctl = crate::SweepOptions { twist: PI / 2.0, ..Default::default() };
    let b = smlib_sweeps::sweep_controlled(&Plane::XY, &numbered(&sq), &path, &ctl).unwrap();
    close(volume(&b), 16.0 * 46.220575543, 1e-3, "twisted square along a Bézier");
}

#[test]
fn a_sweep_wider_than_a_free_form_bend_is_refused_with_the_place_and_sizes() {
    // #30862. The quadratic (-10, 10), (0, -10), (10, 10) is the parabola y = x² / 10, x from -10
    // to 10: its tightest bend is at the origin, radius 1 / y'' = 5. The profile's x is the
    // inside of the bend, square to the path's start direction (1, -2).
    let seg = Seg2::Conic { a: Vec2::new(-10.0, 10.0), apex: Vec2::new(0.0, -10.0), b: Vec2::new(10.0, 10.0), w: 1.0 };
    let path = [crate::PathSeg::Curve { plane: Plane::XY, seg }];
    let across = Vec3::new(2.0, 1.0, 0.0).normalized().unwrap();
    let plane = Plane { origin: Vec3::new(-10.0, 10.0, 0.0), x: across, y: Vec3::Z };
    let rect = |lo: f64, hi: f64| region(Loop2::polygon(&[Vec2::new(lo, -2.0), Vec2::new(hi, -2.0), Vec2::new(hi, 2.0), Vec2::new(lo, 2.0)]));
    let disc = |r: f64| region(Loop2::circle(Vec2::ZERO, r));
    for profile in [disc(6.0), rect(-2.0, 6.0)] {
        // As an evaluation runs it: the check is left to the feature's end.
        let (swept, _) = crate::validating(crate::Validation::EachFeature, || smlib_sweeps::sweep(&plane, &pieces_of(&profile), &path, false));
        let e = swept.and_then(|b| crate::check_kept(&b)).unwrap_err().to_string();
        assert!(e.contains("the path's radius is 5 mm and the profile reaches 6 mm towards the inside"), "{e}");
    }
    // The length is 10 (sqrt 5 + asinh(2) / 2) = 29.578857151. A disc 0.01 inside the bend's
    // radius, centred on the path: V = pi r² L (Pappus).
    let length = 29.578857151;
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&disc(4.99)), &path, false).unwrap();
    close(volume(&b), PI * 4.99 * 4.99 * length, 1e-3, "disc just inside the bend");
    // 6 to the outside of the bend and 2 inside: nothing folds. The centroid lies 2 outside, so
    // it travels L + 2 x the path's turn, 2 atan(2) = 2.214297435588; the area is 32.
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&rect(-6.0, 2.0)), &path, false).unwrap();
    close(volume(&b), 32.0 * (length + 2.0 * 2.214297435588), 1e-3, "rectangle reaching outwards");
}

/// #38767. The disc of radius 6 along the parabola above, still unchecked when it is moved and
/// joined: the notes of the tool give the reason its own check gives, and so does the check of
/// what a boolean made of it. A disc that fits has none.
#[test]
fn a_sweep_wider_than_a_bend_says_so_moved_and_in_a_boolean() {
    let seg = Seg2::Conic { a: Vec2::new(-10.0, 10.0), apex: Vec2::new(0.0, -10.0), b: Vec2::new(10.0, 10.0), w: 1.0 };
    let path = [crate::PathSeg::Curve { plane: Plane::XY, seg }];
    let plane = Plane { origin: Vec3::new(-10.0, 10.0, 0.0), x: Vec3::new(2.0, 1.0, 0.0).normalized().unwrap(), y: Vec3::Z };
    crate::validating(crate::Validation::EachFeature, || {
        let disc = |r: f64| smlib_sweeps::sweep(&plane, &pieces_of(&region(Loop2::circle(Vec2::ZERO, r))), &path, false).unwrap();
        let wide = disc(6.0);
        let far = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
        let moved = crate::transform_matrix(&wide, far).unwrap();
        // A block clear of the moved sweep: the two are one body of two pieces.
        let block = crate::box_solid(Vec3::new(-300.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let joined = crate::boolean(&block, &moved, crate::BoolOp::Union).unwrap().unwrap();
        let noted = |b: &Body| crate::noted_folds([b]).refusal().map(|e| e.to_string());
        let (from_moved, from_joined) = (noted(&moved).unwrap(), noted(&joined).unwrap());
        let (in_boolean, own) = (crate::check_kept(&joined).unwrap_err().to_string(), crate::check_kept(&wide).unwrap_err().to_string());
        assert!(own.contains("the path's radius is 5 mm and the profile reaches 6 mm towards the inside"), "{own}");
        assert_eq!([&from_moved, &from_joined, &in_boolean], [&own; 3]);
        // Once a check judged the body, later features are not told of the sweep.
        assert_eq!(noted(&joined), None);
        assert_eq!(noted(&disc(4.99)), None);
    });
}

/// #38767. A sweep that fails to build gives the reason where its work is certified. A fast run
/// keeps the failure's own kind, so the certified run after it still tries.
#[test]
fn a_fast_sweep_that_fails_is_left_to_its_certified_run() {
    let points = [[0.0, 0.0], [13.59, -20.33], [25.99, 13.92], [2.23, 6.13]].map(|[x, y]| Vec2::new(x, y));
    let seg = Seg2::Cubic { p0: points[0], p1: points[1], p2: points[2], p3: points[3] };
    let path = [crate::PathSeg::Curve { plane: Plane::XY, seg }];
    let x = Vec3::new(0.336_566_328_899_417_23, 0.941_659_761_405_981_1, 0.0);
    let profile = region(Loop2::circle(Vec2::ZERO, 7.837_326_267_686_239));
    let failure = |rigor| {
        crate::rigor::with_rigor(rigor, || smlib_sweeps::sweep(&Plane { origin: Vec3::ZERO, x, y: Vec3::Z }, &pieces_of(&profile), &path, false))
            .unwrap_err()
    };
    let (fast, certified) = (failure(crate::rigor::Rigor::Fast), failure(crate::rigor::Rigor::Certified));
    assert!(fast.failed_words().is_some(), "{fast}");
    assert!(certified.to_string().contains("the profile, tilted to the path as it is, reaches 6.29"), "{certified}");
}

/// A ring about the origin: `outer` radius with a hole of radius `bore`.
fn ring(outer: f64, bore: f64) -> Region2 {
    Region2 { outer: Loop2::circle(Vec2::ZERO, outer), holes: vec![Loop2::circle(Vec2::ZERO, bore)] }
}

/// The faces of `b` on a cylinder about the z axis of radius `r`.
fn z_cylinders(b: &Body, r: f64) -> usize {
    (0..b.face_count())
        .filter(|&f| match crate::face_surface(b, f) {
            Some(crate::FaceSurface::Cylinder { origin, axis, radius }) => {
                (radius - r).abs() <= 1e-9 && axis.cross(Vec3::Z).len() <= 1e-12 && origin.x.det_hypot(origin.y) <= 1e-9
            }
            _ => false,
        })
        .count()
}

#[test]
fn a_twisted_sweep_builds_circles_about_its_path_as_exact_cylinders() {
    // solidcore#2184: a tube r 2 / 1.5 extruded over z -2..3, joined with a tube r 2.5 / 1.5 swept
    // 1.25 up z with a twist. The twist turns each circle onto itself, so both of the swept tube's
    // walls are the exact cylinders, and its bore lies on the extruded tube's: one body,
    // pi (1.75 x 5 + 4 x 1.25 - 1.75 x 1.25) = 11.5625 pi. Skinned, the bore stayed within 4e-9
    // of the cylinder and the join failed at 16, 20 and 30 degrees.
    let a = crate::extrude(&Plane::XY, &[ring(2.0, 1.5)], -2.0, 3.0).unwrap().pop().unwrap();
    let up = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 1.25) }];
    let want = PI * (1.75 * 5.0 + 4.0 * 1.25 - 1.75 * 1.25);
    for deg in [10.0f64, 16.0, 18.0, 20.0, 30.0] {
        let ctl = crate::SweepOptions { twist: deg.to_radians(), ..Default::default() };
        let b = crate::sweep_with(&Plane::XY, &ring(2.5, 1.5), &up, &ctl).unwrap();
        assert_eq!((z_cylinders(&b, 1.5), z_cylinders(&b, 2.5)), (1, 1), "{deg} deg: the walls are cylinders");
        let mut want_b = vec![cap(false), cap(true), profile(0), profile(1)];
        want_b.sort();
        assert_eq!(origins(&b), want_b, "{deg} deg");
        let joined = crate::boolean(&a, &b, crate::BoolOp::Union).unwrap().unwrap();
        assert_eq!((joined.shell_count(), joined.validity()), (1, Vec::<String>::new()), "{deg} deg");
        close(volume(&joined), want, 1e-8, &format!("{deg} deg join"));
        assert!(z_cylinders(&joined, 1.5) >= 1, "{deg} deg: the bore is a cylinder");
    }
    // A hexagon (circumradius 2.5, across flats 4.33, clear of the extruded tube's r 2) with the
    // same bore, twisted 30 degrees: the hexagon's walls are skinned, the bore cut as the exact
    // cylinder and named by its circle. The join is A + B less A's ring over 1.25.
    let hex = Loop2::polygon(
        &(0..6).map(|i| Vec2::new(2.5 * (f64::from(i) * PI / 3.0).det_cos(), 2.5 * (f64::from(i) * PI / 3.0).det_sin())).collect::<Vec<_>>(),
    );
    let hexed = Region2 { outer: hex, holes: vec![Loop2::circle(Vec2::ZERO, 1.5)] };
    let ctl = crate::SweepOptions { twist: 30f64.to_radians(), ..Default::default() };
    let b = crate::sweep_with(&Plane::XY, &hexed, &up, &ctl).unwrap();
    let hex_area = 1.5 * 3f64.sqrt() * 6.25;
    close(volume(&b), (hex_area - PI * 2.25) * 1.25, 1e-5, "twisted hexagon");
    assert_eq!(z_cylinders(&b, 1.5), 1, "the bore is a cylinder");
    let o = origins(&b);
    assert!(o.contains(&cap(false)) && o.contains(&cap(true)) && (0..7).all(|k| o.contains(&profile(k))), "{o:?}");
    let joined = crate::boolean(&a, &b, crate::BoolOp::Union).unwrap().unwrap();
    assert_eq!((joined.shell_count(), joined.validity()), (1, Vec::<String>::new()));
    close(volume(&joined), PI * 1.75 * 5.0 + (hex_area - PI * 2.25) * 1.25 - PI * 1.75 * 1.25, 1e-5, "hexagon join");
    // A circle off the path's line is skinned as before.
    let off = region(Loop2::circle(Vec2::new(0.5, 0.0), 1.0));
    let b = crate::sweep_with(&Plane::XY, &off, &up, &ctl).unwrap();
    assert!((0..b.face_count()).all(|f| !matches!(crate::face_surface(&b, f), Some(crate::FaceSurface::Cylinder { .. }))));
    close(volume(&b), PI * 1.25, 1e-6, "twisted circle off the axis");
}

#[test]
fn a_sweep_follows_the_whole_path_from_a_profile_drawn_part_way_along_it() {
    // A line up the left side of a rounded rectangle, then its corner arc (radius 5), with a
    // triangle 2 mm off the line drawn at the start, half way up the line and half way round the
    // arc: each sweeps the whole path, the same body.
    let path = [
        crate::PathSeg::Line { a: Vec3::new(-20.0, -15.0, 0.0), b: Vec3::new(-20.0, 15.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(-20.0, 15.0, 0.0), center: Vec3::new(-15.0, 15.0, 0.0), axis: -Vec3::Z, angle: PI / 2.0 },
    ];
    let tri = pieces_of(&region(Loop2::polygon(&[Vec2::new(-22.0, 0.0), Vec2::new(-18.0, 0.0), Vec2::new(-22.0, 4.0)])));
    let at = |y: f64| Plane { origin: Vec3::new(0.0, y, 0.0), x: Vec3::X, y: Vec3::Z };
    let mid_arc = {
        let (c, k, a) = (Vec3::new(-15.0, 15.0, 0.0), -Vec3::Z, PI / 4.0);
        let pl = at(15.0);
        let turn = |v: Vec3| v * a.det_cos() + k.cross(v) * a.det_sin() + k * (k.dot(v) * (1.0 - a.det_cos()));
        Plane { origin: c + turn(pl.origin - c), x: turn(pl.x), y: turn(pl.y) }
    };
    let want = smlib_sweeps::sweep(&at(-15.0), &tri, &path, false).unwrap();
    let want_box = want.exact_bounds().unwrap();
    for (what, plane) in [("half way up the line", at(0.0)), ("half way round the arc", mid_arc)] {
        let got = smlib_sweeps::sweep(&plane, &tri, &path, false).unwrap();
        close(volume(&got), volume(&want), 1e-6, what);
        let b = got.exact_bounds().unwrap();
        assert!(b.min.dist(want_box.min) < 1e-6 && b.max.dist(want_box.max) < 1e-6, "{what}: {b:?} vs {want_box:?}");
    }
    // Moving without turning (along the line: the arc ends along the profile's plane), the
    // profile half way up is carried straight back to the start.
    let want = smlib_sweeps::sweep(&at(-15.0), &tri, &path[..1], true).unwrap().exact_bounds().unwrap();
    let b = smlib_sweeps::sweep(&at(0.0), &tri, &path[..1], true).unwrap().exact_bounds().unwrap();
    assert!(b.min.dist(want.min) < 1e-6 && b.max.dist(want.max) < 1e-6, "moved only: {b:?} vs {want:?}");
    // A profile whose plane never meets the path, 5 mm past the arc's end (on the plane x = -10)
    // and turned as the path is there: tied to the path's end, its nearest point, it travels 5 mm
    // ahead of the path all along, from y = -10 (5 past the start) to where it lies. Round the
    // arc a point (a, 5) from its centre (a from -7 to -3) turns to (a cos t + 5 sin t, 5 cos t -
    // a sin t): x reaches -15 + 5, y at most 15 + sqrt(7^2 + 5^2).
    let beside = Plane { origin: Vec3::new(-10.0, 0.0, 0.0), x: -Vec3::Y, y: Vec3::Z };
    let b = smlib_sweeps::sweep(&beside, &tri, &path, false).unwrap().exact_bounds().unwrap();
    let (min, max) = (Vec3::new(-22.0, -10.0, 0.0), Vec3::new(-10.0, 15.0 + 74f64.sqrt(), 4.0));
    assert!(b.min.dist(min) < 1e-3 && b.max.dist(max) < 1e-3, "beside the path: {b:?} vs {min:?}..{max:?}");
}

#[test]
fn a_controlled_sweep_takes_a_profile_drawn_part_way_along_its_path_as_its_start() {
    // Twisted, and scaled, along a line and an arc (smooth), and scaled along two lines meeting
    // square (a corner): a triangle drawn half way up the first line is carried back unchanged and
    // is the start section, the same body as the triangle drawn at the start.
    let tri = numbered(&region(Loop2::polygon(&[Vec2::new(-22.0, 0.0), Vec2::new(-18.0, 0.0), Vec2::new(-22.0, 4.0)])));
    let at = |y: f64| Plane { origin: Vec3::new(0.0, y, 0.0), x: Vec3::X, y: Vec3::Z };
    let line = crate::PathSeg::Line { a: Vec3::new(-20.0, -15.0, 0.0), b: Vec3::new(-20.0, 15.0, 0.0) };
    let smooth = [line, crate::PathSeg::Arc { a: Vec3::new(-20.0, 15.0, 0.0), center: Vec3::new(-15.0, 15.0, 0.0), axis: -Vec3::Z, angle: PI / 2.0 }];
    let cornered = [line, crate::PathSeg::Line { a: Vec3::new(-20.0, 15.0, 0.0), b: Vec3::new(10.0, 15.0, 0.0) }];
    let twist = crate::SweepOptions { twist: PI / 3.0, ..Default::default() };
    let scale = crate::SweepOptions { scale: 1.5, ..Default::default() };
    for (what, path, ctl) in [("twisted", &smooth[..], &twist), ("scaled", &smooth[..], &scale), ("scaled round a corner", &cornered[..], &scale)] {
        let want = smlib_sweeps::sweep_controlled(&at(-15.0), &tri, path, ctl).unwrap();
        let got = smlib_sweeps::sweep_controlled(&at(0.0), &tri, path, ctl).unwrap();
        close(volume(&got), volume(&want), 1e-6, what);
        let (b, w) = (got.exact_bounds().unwrap(), want.exact_bounds().unwrap());
        assert!(b.min.dist(w.min) < 1e-6 && b.max.dist(w.max) < 1e-6, "{what}: {b:?} vs {w:?}");
    }
}

#[test]
fn a_sweep_run_that_curls_back_behind_its_mitre_keeps_its_end() {
    // #13543: up 9, right 12, up 9, then half a turn of radius 10 back to the left, tangent to
    // the last line (one run with it). That run's mitre at (12, 9) is the plane x + y = 21; the
    // arc's last 49 degrees lie behind it and were cut away with the lead. A 1.5 x 1.5 square,
    // symmetric, so the mitres trade what they add and take: V = A (30 + 10 pi), and the tube
    // reaches x = 2 - 10.75 at the arc's far side, from the start cap at y = 0.
    let start_plane = Plane { origin: Vec3::ZERO, x: Vec3::Z, y: Vec3::X };
    let square = region(Loop2::polygon(&[Vec2::new(-0.75, -0.75), Vec2::new(0.75, -0.75), Vec2::new(0.75, 0.75), Vec2::new(-0.75, 0.75)]));
    let path = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 9.0, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(0.0, 9.0, 0.0), b: Vec3::new(12.0, 9.0, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(12.0, 9.0, 0.0), b: Vec3::new(12.0, 18.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(12.0, 18.0, 0.0), center: Vec3::new(2.0, 18.0, 0.0), axis: Vec3::Z, angle: PI },
    ];
    let want = 2.25 * (30.0 + 10.0 * PI);
    let (min, max) = (Vec3::new(-8.75, 0.0, -0.75), Vec3::new(12.75, 28.75, 0.75));
    let plain = smlib_sweeps::sweep(&start_plane, &pieces_of(&square), &path, false).unwrap();
    let ctl = crate::SweepOptions::default();
    let controlled = smlib_sweeps::sweep_controlled(&start_plane, &numbered(&square), &path, &ctl).unwrap();
    // The controlled sweep runs through stations along the path: within 1e-3, as elsewhere.
    for (what, b, tol) in [("plain", &plain, 1e-6), ("controlled", &controlled, 1e-3)] {
        close(volume(b), want, 1e-3, what);
        let bb = b.exact_bounds().unwrap();
        assert!(bb.min.dist(min) < tol && bb.max.dist(max) < tol, "{what}: {bb:?} vs {min:?}..{max:?}");
    }
}

#[test]
fn an_extrusion_of_a_cubic_whose_control_points_fold_back_passes_the_check() {
    // #13243, #12107: a smooth cubic whose control polygon runs 6 left, steps 0.02 back to the
    // right and runs 4 left again (the handles of an imported outline pulled past each other).
    // Its wall's control net turned back by 174 degrees and SMLib's check refused the extrusion
    // ("Bad NonMonotonic CPts"); the curve itself has no cusp.
    let top = Seg2::Cubic { p0: Vec2::new(10.0, 10.0), p1: Vec2::new(4.0, 10.0), p2: Vec2::new(4.02, 10.002), p3: Vec2::new(0.0, 10.0) };
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let segs = vec![
        line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)),
        line(Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0)),
        top,
        line(Vec2::new(0.0, 10.0), Vec2::new(0.0, 0.0)),
    ];
    let r = region(Loop2 { segs });
    let b = smlib_sweeps::extrude(&Plane::XY, &pieces_of(&r), Some(&r), 0.0, 3.0, 1.0, None).unwrap();
    assert_eq!(b.validity(), Vec::<String>::new());
    // The area under the cubic, by Green's theorem on a fine polyline of it.
    let at = |t: f64| {
        let s = 1.0 - t;
        Vec2::new(10.0, 10.0) * (s * s * s)
            + Vec2::new(4.0, 10.0) * (3.0 * s * s * t)
            + Vec2::new(4.02, 10.002) * (3.0 * s * t * t)
            + Vec2::new(0.0, 10.0) * (t * t * t)
    };
    let n = 20_000;
    let mut pts: Vec<Vec2> = (0..=n).map(|i| at(f64::from(i) / f64::from(n))).collect();
    pts.extend([Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)]);
    let area = 0.5 * pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f64>();
    close(volume(&b), 3.0 * area, 1e-3, "folded cubic prism");
    // One wall for the cubic, as for any other piece.
    let mut want = vec![cap(false), cap(true), profile(0), profile(1), profile(2), profile(3)];
    want.sort();
    assert_eq!(origins(&b), want);
}

/// A wedge section of chord c whose trailing edge at (c, 0) is `edge` radians: x = c u²,
/// y = c a u (1 - u²) with a = tan(edge / 2), from u = 1 round to u = -1, in `n` cubic pieces
/// which hold that cubic exactly; its area is 8 a c² / 15.
fn wedge_section(c: f64, edge: f64, n: usize) -> (Loop2, f64) {
    let a = (edge / 2.0).det_tan();
    let at = |i: usize| {
        let u = 1.0 - 2.0 * i as f64 / n as f64;
        (Vec2::new(c * u * u, c * a * u * (1.0 - u * u)), Vec2::new(2.0 * c * u, c * a * (1.0 - 3.0 * u * u)) * (-2.0 / n as f64 / 3.0))
    };
    let segs = (0..n)
        .map(|i| {
            let ((p0, d0), (p3, d3)) = (at(i), at(i + 1));
            Seg2::Cubic { p0, p1: p0 + d0, p2: p3 - d3, p3 }
        })
        .collect();
    (Loop2 { segs }, 8.0 * a * c * c / 15.0)
}

/// A section of chord c with a cusp (an edge of 0 degrees) at (c, 0), as the `n` cubic pieces of
/// one uniform cubic B-spline, curvature continuous through every joint as a fit-point spline
/// is: its control points on x = c u², y = 0.3 c u (1 - u²) from u = 1 round to u = -1, the two
/// beside the edge moved onto the chord line, and one mirrored past each end so the curve starts
/// and ends at the edge, leaving and coming back along the chord line.
fn cusp_section(c: f64, n: usize) -> Loop2 {
    let mut q: Vec<Vec2> = (0..=n)
        .map(|i| {
            let u = 1.0 - 2.0 * i as f64 / n as f64;
            Vec2::new(c * u * u, 0.3 * c * u * (1.0 - u * u))
        })
        .collect();
    q[1].y = 0.0;
    q[n - 1].y = 0.0;
    let edge = q[0];
    q.insert(0, edge * 2.0 - q[1]);
    q.push(edge * 2.0 - q[n]);
    let mut segs: Vec<Seg2> = q
        .windows(4)
        .map(|w| Seg2::Cubic {
            p0: (w[0] + w[1] * 4.0 + w[2]) * (1.0 / 6.0),
            p1: (w[1] * 2.0 + w[2]) * (1.0 / 3.0),
            p2: (w[1] + w[2] * 2.0) * (1.0 / 3.0),
            p3: (w[1] + w[2] * 4.0 + w[3]) * (1.0 / 6.0),
        })
        .collect();
    // On the edge exactly, not to rounding.
    if let Some(Seg2::Cubic { p0, .. }) = segs.first_mut() {
        *p0 = edge;
    }
    if let Some(Seg2::Cubic { p3, .. }) = segs.last_mut() {
        *p3 = edge;
    }
    Loop2 { segs }
}

#[test]
fn an_extrusion_of_one_closed_curve_with_a_sharp_seam_passes_the_check() {
    // A section with a sharp trailing edge drawn as one closed spline: cubic pieces tangent
    // through every joint but the one where the curve closes on itself, which the extrusion
    // takes as one curve. Its wall's control net turns back there by 180 degrees less the edge's
    // angle, and with the edge sharper than 10 degrees SMLib's check refused the extrusion ("Bad
    // NonMonotonic CPts", the fold #13243 unfolds within a piece). Such a curve goes in as two
    // walls, split half-way round; a blunter edge keeps its one wall. The pieces' area is exact
    // (Green's theorem on the cubics) and the volume is measured on the exact faces, so the two
    // agree to rounding: 1e-6.
    let (c, n, depth) = (100.0, 24usize, 10.0);
    let (wedge, wedge_area) = wedge_section(c, 6f64.to_radians(), n);
    let (blunt, blunt_area) = wedge_section(c, 10.5f64.to_radians(), n);
    for (what, section, analytic, walls) in
        [("6 degree wedge", wedge, Some(wedge_area), 2), ("cusp", cusp_section(c, n), None, 2), ("10.5 degree wedge", blunt, Some(blunt_area), 1)]
    {
        let area = section.signed_area();
        if let Some(want) = analytic {
            close(area, want, 1e-12, what);
        }
        let r = region(section);
        let body = crate::extrude_whole_sides(&Plane::XY, std::slice::from_ref(&r), 0.0, depth, &|_, _| true).unwrap().remove(0);
        assert_eq!(body.validity(), Vec::<String>::new(), "{what}");
        close(volume(&body), area * depth, 1e-6, what);
        assert_eq!(body.face_count(), 2 + walls, "{what}");
        let h = body.history().unwrap();
        crate::history::BodyHistory::check(h, &body, &[]).unwrap();
        let mut named: Vec<usize> = h
            .faces
            .iter()
            .flat_map(|f| f.origins.iter().filter_map(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }))
            .collect();
        named.sort();
        assert_eq!(named, (0..n).collect::<Vec<_>>(), "{what}: each piece names one wall");
        // Each wall named as the extrusion's side by the first piece of its run.
        let sides = body.face_sources().expect("sources").iter().filter(|s| matches!(s, Some(FaceSource::ExtrudeSide { .. }))).count();
        assert_eq!(sides, walls, "{what}");
    }
}

#[test]
fn an_extrusion_of_one_closed_curve_turning_back_mid_run_passes_the_check_as_it_is() {
    // The same sharp section with its pieces starting a third of the way round, so the curve
    // closes where it is smooth and turns back at the trailing edge between two of its pieces.
    // SMLib takes that turn (only the one across a closed wall's seam is refused), so the run is
    // not broken (half-way round would not be at the edge): the extrusion is valid as it is,
    // its walls meeting at the edge.
    let (c, n, depth) = (100.0, 24usize, 10.0);
    let (wedge, area) = wedge_section(c, 6f64.to_radians(), n);
    let mut segs = wedge.segs;
    segs.rotate_left(n / 3);
    let section = Loop2 { segs };
    close(section.signed_area(), area, 1e-12, "rotated wedge");
    let r = region(section);
    let body = crate::extrude_whole_sides(&Plane::XY, std::slice::from_ref(&r), 0.0, depth, &|_, _| true).unwrap().remove(0);
    assert_eq!(body.validity(), Vec::<String>::new());
    close(volume(&body), area * depth, 1e-6, "rotated wedge");
    assert_eq!(body.face_count(), 2 + 2);
    let h = body.history().unwrap();
    crate::history::BodyHistory::check(h, &body, &[]).unwrap();
    // One wall runs from the leading edge to the trailing edge, the other back: the trailing
    // edge, at (c, 0), is a vertex of the body.
    let edge = Vec3::new(c, 0.0, 0.0);
    let vertices = crate::native::brep_record(&body).unwrap().vertices;
    assert!(vertices.iter().any(|v| Vec3::new(v.point[0], v.point[1], v.point[2]).dist(edge) < 1e-9), "the trailing edge is where the walls meet");
}

#[test]
fn a_ring_swept_round_a_cylinders_rim_edge_keeps_its_hole_empty() {
    // The rim of a cylinder r10 is a closed path of rational Bézier spans, so the sweep goes
    // through SMLib's curve sweep. A ring (outer radius 2, bore 1) square to the rim where it
    // starts: Pappus, V = 2π·10·π(2² − 1²). The hole's tube is taken away, not added
    // (986.96 before), and the solid ring stays 2π·10·π·2².
    let cyl = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 5.0).unwrap();
    let (e, _) = cyl.nearest_edge(Vec3::new(10.0, 0.0, 5.0), 1e-3).unwrap().unwrap();
    let path = crate::point_path::edge_path(&cyl, e).unwrap();
    assert!(path.iter().all(|s| matches!(s, crate::PathSeg::Bezier(_))), "the rim is Bézier spans");
    let start = path[0].start();
    let (t, _) = path[0].tangents().unwrap();
    let plane = Plane::from_normal(start, t).unwrap();
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&ring(2.0, 1.0)), &path, false).unwrap();
    close(volume(&b), 2.0 * PI * PI * 10.0 * 3.0, 1e-6, "ring round the rim");
    let o = origins(&b);
    assert!(o.contains(&profile(0)) && o.contains(&profile(1)) && o.iter().all(|x| x.contains("Profile")), "{o:?}");
    let disc = smlib_sweeps::sweep(&plane, &pieces_of(&region(Loop2::circle(Vec2::ZERO, 2.0))), &path, false).unwrap();
    close(volume(&disc), 2.0 * PI * PI * 10.0 * 4.0, 1e-6, "solid ring round the rim");
}

#[test]
fn fast_cylinder_matches_extrude_geometry_seam_and_roles() {
    use solidcore_record::brep::Surface;
    let cases = [
        ("positive Z", Vec3::ZERO, Vec3::Z, 5.0, 12.0),
        ("negative Z", Vec3::new(3.0, -4.0, 7.0), Vec3::Z, 6.0, -15.0),
        ("tilted positive", Vec3::new(10.0, -20.0, 30.0), Vec3::new(1.0, 2.0, 3.0), 4.5, 18.0),
        ("tilted negative", Vec3::new(-8.0, 12.0, -5.0), Vec3::new(-2.0, 1.0, 0.5), 3.25, -9.5),
    ];
    let face_key = |body: &Body, plane: &Plane, lo: f64, hi: f64, i: usize| -> &'static str {
        match &body.record().faces[i].surface {
            Surface::Cylinder { .. } => "wall",
            Surface::Plane { origin, .. } | Surface::PlaneThrough { origin, .. } => {
                let h = plane.height(crate::body::v3(*origin));
                if (h - lo).abs() < (h - hi).abs() { "low" } else { "high" }
            }
            other => panic!("unexpected cylinder surface: {other:?}"),
        }
    };
    for (name, base, axis, radius, height) in cases {
        let plane = Plane::from_normal(base, axis).unwrap();
        let (lo, hi) = if height >= 0.0 { (0.0, height) } else { (height, 0.0) };
        let abs_h = hi - lo;
        let r = region(Loop2::circle_from(Vec2::ZERO, radius, crate::build::SEAM_ANGLE));
        let cyl = crate::cylinder(base, axis, radius, height).unwrap();
        let ext = crate::extrude(&plane, &[r], 0.0, height).unwrap().pop().unwrap();

        assert_eq!(cyl.validity(), Vec::<String>::new(), "{name}: validity");
        assert_eq!(cyl.face_count(), 3, "{name}: 3 faces");
        assert_eq!(cyl.edge_count(), 3, "{name}: 3 edges");
        assert_eq!(cyl.record().vertices.len(), 2, "{name}: 2 vertices");

        let cm = crate::measure(&cyl).unwrap();
        let em = crate::measure(&ext).unwrap();
        close(cm.volume, PI * radius * radius * abs_h, 1e-8, name);
        close(cm.area, 2.0 * PI * radius * (radius + abs_h), 1e-8, name);
        assert!(cm.bbox.min.dist(em.bbox.min) < 1e-6 && cm.bbox.max.dist(em.bbox.max) < 1e-6, "{name}: bbox {:?} vs {:?}", cm.bbox, em.bbox);

        // Seam direction lies at SEAM_ANGLE in `plane` on both the cylindrical surface and its vertices.
        let seam_dir = plane.x * crate::build::SEAM_ANGLE.det_cos() + plane.y * crate::build::SEAM_ANGLE.det_sin();
        let cyl_faces: Vec<_> = cyl
            .record()
            .faces
            .iter()
            .filter_map(|f| match &f.surface {
                Surface::Cylinder { frame, radius: sr } => Some((frame, *sr)),
                _ => None,
            })
            .collect();
        assert_eq!(cyl_faces.len(), 1, "{name}: 1 cylindrical face");
        let (frame, sr) = cyl_faces[0];
        assert!((sr - radius).abs() < 1e-9, "{name}: surface radius {sr} vs {radius}");
        assert!(crate::body::v3(frame.x_axis).dot(seam_dir) > 1.0 - 1e-9, "{name}: seam x_axis");
        let want_v0 = plane.offset(lo).origin + seam_dir * radius;
        let want_v1 = plane.offset(hi).origin + seam_dir * radius;
        for want in [want_v0, want_v1] {
            assert!(
                cyl.record().vertices.iter().any(|v| crate::body::v3(v.point).dist(want) < 1e-7),
                "{name}: seam vertex {want:?} missing from {:?}",
                cyl.record().vertices
            );
        }

        // Exact history and FaceSource parity with `extrude`.
        let ch = cyl.history().expect("cylinder history");
        let eh = ext.history().expect("extrude history");
        crate::history::BodyHistory::check(ch, &cyl, &[]).unwrap();
        assert_eq!(origins(&cyl), origins(&ext), "{name}: sorted origins");
        let cs = cyl.face_sources().expect("cylinder sources");
        let es = ext.face_sources().expect("extrude sources");
        for (ci, c_source) in cs.iter().enumerate() {
            let key = face_key(&cyl, &plane, lo, hi, ci);
            let ei = (0..ext.face_count()).find(|&j| face_key(&ext, &plane, lo, hi, j) == key).expect("matching extrude face");
            assert_eq!(ch.faces[ci], eh.faces[ei], "{name}: face {key} history");
            assert_eq!(c_source, &es[ei], "{name}: face {key} source");
        }

        // Certificate upgrade succeeds and certifies both caps with outward normals.
        let certified = cyl.with_cylinder_certificate(42).unwrap();
        let cert_sources = certified.face_sources().expect("certified sources");
        let caps: Vec<(bool, Plane)> = cert_sources
            .iter()
            .filter_map(|s| match s {
                Some(FaceSource::CylinderCap { producer: 42, high, plane }) => Some((*high, *plane)),
                _ => None,
            })
            .collect();
        assert_eq!(caps.len(), 2, "{name}: 2 certified caps");
        for (high, cap_plane) in caps {
            let want_normal = if high { plane.normal() } else { -plane.normal() };
            assert!(cap_plane.normal().dot(want_normal) > 1.0 - 1e-9, "{name}: cap {high} normal");
        }
    }
}

#[test]
fn fast_cylinder_rejects_invalid_inputs() {
    assert!(crate::cylinder(Vec3::ZERO, Vec3::ZERO, 5.0, 10.0).is_err());
    assert!(crate::cylinder(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 1.0), 5.0, 10.0).is_err());
    assert!(crate::cylinder(Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::Z, 5.0, 10.0).is_err());
    // 5e-6: a disc the zone tolerance across, no area the kernel can tell from a point (#32258).
    for bad_r in [0.0, -2.0, 1e-6, 5e-6, f64::NAN, f64::INFINITY, 1e7] {
        assert!(crate::cylinder(Vec3::ZERO, Vec3::Z, bad_r, 10.0).is_err(), "radius {bad_r}");
    }
    for bad_h in [0.0, 5e-7, -5e-7, f64::NAN, f64::INFINITY, 1e7, -1e7] {
        assert!(crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, bad_h).is_err(), "height {bad_h}");
    }
}

#[test]
fn fast_cylinder_supports_booleans_fillet_display_plan_and_validation() {
    let block = crate::box_solid(Vec3::new(-15.0, -15.0, 0.0), Vec3::new(15.0, 15.0, 10.0)).unwrap();
    let bore = crate::cylinder(Vec3::new(0.0, 0.0, -2.0), Vec3::Z, 4.0, 14.0).unwrap();
    let drilled = crate::boolean(&block, &bore, crate::BoolOp::Cut).unwrap().unwrap();
    close(volume(&drilled), 30.0 * 30.0 * 10.0 - PI * 16.0 * 10.0, 1e-6, "cut bore");

    let boss = crate::cylinder(Vec3::new(8.0, 0.0, 10.0), Vec3::Z, 3.0, 8.0).unwrap();
    let joined = crate::boolean(&block, &boss, crate::BoolOp::Union).unwrap().unwrap();
    close(volume(&joined), 30.0 * 30.0 * 10.0 + PI * 9.0 * 8.0, 1e-6, "union boss");

    let (big, h, r) = (10.0, 12.0, 2.0);
    let puck = crate::cylinder(Vec3::ZERO, Vec3::Z, big, h).unwrap();
    let rounded = crate::fillet(&puck, &[Vec3::new(0.0, big, h)], r).unwrap();
    let pappus = PI * big * big * h - 2.0 * PI * (big - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) * (1.0 - PI / 4.0) * r * r;
    close(volume(&rounded), pappus, 1e-6, "fillet rim");

    let plan = puck.mesh_plan(&crate::display_tolerance(puck.size())).unwrap();
    let mesh = puck.mesh_of(&plan).unwrap();
    assert!(!mesh.triangles.is_empty(), "display plan produces triangles");
    close(mesh.measure().volume, PI * big * big * h, 1e-2, "display mesh volume");

    for test_h in [10.0, -10.0] {
        let (res, deferred) = crate::validating(crate::Validation::EachStep, || crate::cylinder(Vec3::ZERO, Vec3::new(1.0, 1.0, 2.0), 5.0, test_h));
        assert!(!deferred);
        assert!(res.is_ok(), "EachStep h={test_h}: {:?}", res.err());

        let (res, deferred) =
            crate::validating(crate::Validation::EachFeature, || crate::cylinder(Vec3::ZERO, Vec3::new(1.0, 1.0, 2.0), 5.0, test_h));
        assert!(deferred);
        let body = res.unwrap();
        crate::check_kept(&body).unwrap();
    }
}

/// A loft through sections whose spline spans are joined into one curve is the body the spans
/// alone give (#22319): the same faces, volume, area and centre of mass, through two sections
/// (ruled), three and four. Each section is one arch, a cubic from (20, 0) to (-20, 0) closed by
/// the line back, 30 mm above the one before, in two pieces: the first quarter of its parameter
/// and the rest, which meet at speeds of 1 to 3 whatever the arch's shape, joined as the one
/// curve they are drawn as. In the first family the arch (control points (20, 30) and (-20, 30) between) is at 1,
/// 0.8, 0.6 and 0.4 of its size: one outline at different sizes. In the second its control
/// points lean further over from one section to the next: sections of different shapes that
/// divide their curves alike, which the loft joins as well.
#[test]
fn a_loft_through_joined_spans_is_the_body_its_spans_alone_give() {
    let section = |k: usize, arch: [Vec2; 4]| {
        let [p0, p1, p2, p3] = arch;
        let (head, tail) = Seg2::Cubic { p0, p1, p2, p3 }.split_at(0.25);
        let pieces = pieces_of(&region(Loop2 { segs: vec![head, tail, Seg2::Line { a: p3, b: p0 }] }));
        // The two pieces of the cubic are one drawn curve: the second of them joins the first.
        let cubic: Vec<bool> = pieces.iter().map(|x| matches!(x.seg, Seg2::Cubic { .. })).collect();
        let joins = |i: usize| i > 0 && cubic[i] && cubic[i - 1];
        (Plane::XY.offset(30.0 * k as f64), pieces.iter().enumerate().map(|(i, x)| Piece { joins_previous: joins(i), ..x.clone() }).collect())
    };
    let scaled = |k: usize| {
        let p = |x: f64, y: f64| Vec2::new(x, y) * (1.0 - 0.2 * k as f64);
        section(k, [p(20.0, 0.0), p(20.0, 30.0), p(-20.0, 30.0), p(-20.0, 0.0)])
    };
    let leaning = |k: usize| {
        let lean = 4.0 * k as f64;
        section(k, [Vec2::new(20.0, 0.0), Vec2::new(20.0 + lean, 30.0 - lean), Vec2::new(-20.0 + lean, 30.0), Vec2::new(-20.0, 0.0)])
    };
    let families: [(&str, &dyn Fn(usize) -> (Plane, Vec<Piece>)); 2] = [("one outline at different sizes", &scaled), ("different shapes", &leaning)];
    for (family, at) in families {
        for count in 2..=4 {
            let what = format!("{family}, {count} sections");
            let sections: Vec<(Plane, Vec<Piece>)> = (0..count).map(at).collect();
            let joined =
                smlib_sweeps::loft_joined(&sections, 0, [Default::default(); 2], [Default::default(); 2], false, Default::default()).unwrap();
            let alone = smlib_sweeps::loft_piece_by_piece(&sections, 0).unwrap();
            assert_eq!(joined.face_count(), alone.face_count(), "{what}");
            let (a, b) = (crate::measure(&joined).unwrap(), crate::measure(&alone).unwrap());
            close(a.volume, b.volume, 1e-9, &format!("volume: {what}"));
            close(a.area, b.area, 1e-9, &format!("area: {what}"));
            assert!(a.centroid.dist(b.centroid) < 1e-9 * 30.0, "{what}: {:?} against {:?}", a.centroid, b.centroid);
        }
    }
}

/// (#34991 review) A loft through sections to a point places its rows by its drawn curves, not
/// by how they are split. Three sections of the arch above (a cubic arch closed by a line, at
/// 1, 0.8 and 0.6 of its size, 30 mm apart) lofted to the point (0, 5, 100), once with each arch
/// one cubic and once split at a quarter into two pieces joined as the one curve they are
/// drawn as, give one body: the same faces, volume, area and centroid. Each row is the same
/// curve either way, so only where the rows lie along the loft could tell the two apart; before,
/// every piece's start counted towards its row's centre, so the split moved each centre about
/// 7 mm (at full size) towards the arch, and the rows' places along the loft with it.
#[test]
fn a_loft_to_a_point_places_its_rows_by_the_drawn_curves() {
    let section = |k: usize, split: bool| {
        let p = |x: f64, y: f64| Vec2::new(x, y) * (1.0 - 0.2 * k as f64);
        let (p0, p1, p2, p3) = (p(20.0, 0.0), p(20.0, 30.0), p(-20.0, 30.0), p(-20.0, 0.0));
        let cubic = Seg2::Cubic { p0, p1, p2, p3 };
        let mut segs = if split {
            let (head, tail) = cubic.split_at(0.25);
            vec![head, tail]
        } else {
            vec![cubic]
        };
        segs.push(Seg2::Line { a: p3, b: p0 });
        let pieces = pieces_of(&region(Loop2 { segs }));
        let cubic: Vec<bool> = pieces.iter().map(|x| matches!(x.seg, Seg2::Cubic { .. })).collect();
        let joins = |i: usize| i > 0 && cubic[i] && cubic[i - 1];
        let pieces: Vec<Piece> = pieces.iter().enumerate().map(|(i, x)| Piece { joins_previous: joins(i), ..x.clone() }).collect();
        (Plane::XY.offset(30.0 * k as f64), pieces)
    };
    let apex = Vec3::new(0.0, 5.0, 100.0);
    let loft = |split: bool| {
        let sections: Vec<(Plane, Vec<Piece>)> = (0..3).map(|k| section(k, split)).collect();
        assert_eq!(sections[0].1.iter().filter(|x| x.joins_previous).count(), usize::from(split), "the split arch is one drawn curve");
        smlib_sweeps::loft_sections_to_point(&sections, apex).unwrap()
    };
    let (whole, split) = (loft(false), loft(true));
    assert_eq!(whole.face_count(), split.face_count());
    let (a, b) = (crate::measure(&whole).unwrap(), crate::measure(&split).unwrap());
    close(a.volume, b.volume, 1e-9, "volume");
    close(a.area, b.area, 1e-9, "area");
    assert!(a.centroid.dist(b.centroid) < 1e-9 * 100.0, "{:?} against {:?}", a.centroid, b.centroid);
}

/// A piece that goes to SMLib in halves keeps them where its tangent joint is matched. Each
/// section is a rectangle whose bottom steps up by 0.2 mm along an S cubic, (0, 0), (10, 0),
/// (0, 0.2), (10, 0.2), after a line tangent to it, 10 mm long in the first section and 20 mm in
/// the second, and before a corner. The cubic's control polygon turns back by 178.9°, past 160°,
/// so it goes in as its halves. Its speed ratio to the line (30 to 10, then 30 to 20) differs, so
/// the joint is matched and the cubic recomposed with its far end free: one Bézier at degree 6.
/// In the second section that is the cubic raised to degree 6, control points (0, 0), (5, 0),
/// (6, 0.04), (5, 0.1), (4, 0.16), (5, 0.2), (10, 0.2), whose polygon turns back by 174.3°, past
/// SMLib's 170°. The column goes in as given instead: no curve turns back past 160°, and the loft
/// is the one its pieces alone give.
#[test]
fn a_piece_in_halves_stays_in_halves_at_a_matched_tangent_joint() {
    let section = |k: usize, lead: f64| {
        let p = Vec2::new;
        let segs = vec![
            Seg2::Line { a: p(-lead, 0.0), b: p(0.0, 0.0) },
            Seg2::Cubic { p0: p(0.0, 0.0), p1: p(10.0, 0.0), p2: p(0.0, 0.2), p3: p(10.0, 0.2) },
            Seg2::Line { a: p(10.0, 0.2), b: p(10.0, 5.0) },
            Seg2::Line { a: p(10.0, 5.0), b: p(-lead, 5.0) },
            Seg2::Line { a: p(-lead, 5.0), b: p(-lead, 0.0) },
        ];
        (Plane::XY.offset(10.0 * k as f64), pieces_of(&region(Loop2 { segs })))
    };
    let sections = [section(0, 10.0), section(1, 20.0)];
    assert!(!smlib_sweeps::loft_joined_turns_back(&sections).unwrap(), "a curve for the skin turns back past 160°");
    let joined = smlib_sweeps::loft_joined(&sections, 0, [Default::default(); 2], [Default::default(); 2], false, Default::default()).unwrap();
    let alone = smlib_sweeps::loft_piece_by_piece(&sections, 0).unwrap();
    assert!(joined.validity().is_empty(), "{:?}", joined.validity());
    assert_eq!(joined.face_count(), alone.face_count());
    let (a, b) = (crate::measure(&joined).unwrap(), crate::measure(&alone).unwrap());
    close(a.volume, b.volume, 1e-9, "volume");
    close(a.area, b.area, 1e-9, "area");
}

#[test]
fn fast_torus_matches_revolve_geometry_and_history() {
    for (name, center, major, minor) in
        [("origin", Vec3::ZERO, 20.0, 4.0), ("offset", Vec3::new(12.5, -7.25, 3.5), 15.0, 3.0), ("thin", Vec3::new(-4.0, 2.0, 9.0), 30.0, 1.5)]
    {
        let fast = crate::torus(center, major, minor).unwrap();
        let plane = Plane { origin: center, ..Plane::XZ };
        let r = Region2 { outer: Loop2::circle(Vec2::new(major, 0.0), minor), holes: vec![] };
        let rev = crate::revolve(&plane, &[r], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();

        assert_eq!(fast.validity(), Vec::<String>::new(), "{name}: valid");
        let expected_vol = 2.0 * PI * PI * major * minor * minor;
        let expected_area = 4.0 * PI * PI * major * minor;
        let fm = crate::measure(&fast).unwrap();
        let rm = crate::measure(&rev).unwrap();
        close(fm.volume, expected_vol, 1e-6, &format!("{name}: analytic volume"));
        close(fm.volume, rm.volume, 1e-6, &format!("{name}: revolve volume parity"));
        close(fm.area, expected_area, 1e-5, &format!("{name}: analytic area"));
        close(fm.area, rm.area, 1e-5, &format!("{name}: revolve area parity"));
        assert!(fm.centroid.dist(center) < 1e-6, "{name}: centroid {:?}", fm.centroid);
        let fb = fast.exact_bounds().unwrap();
        let rb = rev.exact_bounds().unwrap();
        assert!(fb.min.dist(rb.min) < 1e-6 && fb.max.dist(rb.max) < 1e-6, "{name}: bounds {fb:?} vs {rb:?}");

        let h = fast.history().expect("torus history");
        crate::history::BodyHistory::check(h, &fast, &[]).unwrap();
        assert_eq!(fast.face_count(), 1, "{name}: single torus face");
        assert_eq!(origins(&fast), vec![profile(0)], "{name}: profile origin");
    }
}

#[test]
fn fast_torus_rejects_invalid_inputs() {
    assert!(crate::torus(Vec3::ZERO, 10.0, 0.0).is_err());
    assert!(crate::torus(Vec3::ZERO, 10.0, -1.0).is_err());
    assert!(crate::torus(Vec3::ZERO, 5.0, 5.0).is_err());
    assert!(crate::torus(Vec3::ZERO, 4.0, 5.0).is_err());
    assert!(crate::torus(Vec3::ZERO, f64::NAN, 1.0).is_err());
    assert!(crate::torus(Vec3::ZERO, 10.0, f64::INFINITY).is_err());
    assert!(crate::torus(Vec3::new(f64::NAN, 0.0, 0.0), 10.0, 2.0).is_err());
}

#[test]
fn fast_torus_supports_booleans_and_display_plan() {
    let ring = crate::torus(Vec3::ZERO, 20.0, 4.0).unwrap();
    let cutter = crate::box_solid(Vec3::new(-40.0, -40.0, 0.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let half = crate::boolean(&ring, &cutter, crate::BoolOp::Cut).unwrap().unwrap();
    assert_eq!(half.validity(), Vec::<String>::new());
    close(volume(&half), PI * PI * 20.0 * 16.0, 1e-5, "half torus volume");

    let plan = ring.mesh_plan(&crate::display_tolerance(ring.size())).unwrap();
    let mesh = ring.mesh_of(&plan).unwrap();
    assert!(!mesh.triangles.is_empty(), "torus display plan produces triangles");

    let (res, deferred) = crate::validating(crate::Validation::EachStep, || crate::torus(Vec3::ZERO, 15.0, 3.0));
    assert!(!deferred);
    assert!(res.is_ok());

    let (res, deferred) = crate::validating(crate::Validation::EachFeature, || crate::torus(Vec3::ZERO, 15.0, 3.0));
    assert!(deferred);
    let body = res.unwrap();
    crate::check_kept(&body).unwrap();
}

#[test]
fn closed_path_with_arcs_and_corners_and_out_of_plane_profile_keeps_whole_body() {
    // #23185: a closed planar path in XY with two R4.5 arcs and two sharp 90-degree corners,
    // swept with an eave profile offset 489 mm out of the path plane along Z. Previously the
    // corner mitre lead and cutter used the 3D reach from the path (489 mm), turning the cutter
    // at (-169.5, -141.5) into a 2 m cube that sliced off the +X wall, first arc, and part of
    // the top straight segment (~15% of the volume, COM x = -30.13 instead of 0).
    let path = [
        crate::PathSeg::Line { a: Vec3::new(169.5, 0.0, 0.0), b: Vec3::new(169.5, 165.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(169.5, 165.0, 0.0), center: Vec3::new(165.0, 165.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 },
        crate::PathSeg::Line { a: Vec3::new(165.0, 169.5, 0.0), b: Vec3::new(-165.0, 169.5, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(-165.0, 169.5, 0.0), center: Vec3::new(-165.0, 165.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 },
        crate::PathSeg::Line { a: Vec3::new(-169.5, 165.0, 0.0), b: Vec3::new(-169.5, -141.5, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(-169.5, -141.5, 0.0), b: Vec3::new(169.5, -141.5, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(169.5, -141.5, 0.0), b: Vec3::new(169.5, 0.0, 0.0) },
    ];
    let profile_plane = Plane::XZ;
    let profile = region(Loop2::polygon(&[Vec2::new(169.5, -488.5), Vec2::new(169.5, -489.0), Vec2::new(176.0, -489.0), Vec2::new(176.0, -482.0)]));
    // Exact analytic volume by Pappus:
    // trapezoid h(u) = 0.5 + u over u in [0, 6.5] => A = 24.375, I_1 = integral u*h(u) du = 102.1041666667.
    let area = 24.375;
    let first_moment = 0.25 * 6.5_f64.det_powi(2) + 6.5_f64.det_powi(3) / 3.0;
    let straight_len = 165.0 + 330.0 + 306.5 + 339.0 + 141.5;
    let want_vol = area * straight_len + PI * (4.5 * area + first_moment) + 4.0 * first_moment;

    let plain = smlib_sweeps::sweep(&profile_plane, &pieces_of(&profile), &path, false).unwrap();
    let ctl = crate::SweepOptions::default();
    let controlled = smlib_sweeps::sweep_controlled(&profile_plane, &numbered(&profile), &path, &ctl).unwrap();

    for (what, body, vol_tol, sym_tol, bb_tol) in [("plain", &plain, 1e-3, 1e-5, 1e-2), ("controlled", &controlled, 5e-2, 5e-2, 0.25)] {
        assert_eq!(body.validity(), Vec::<String>::new(), "{what}: valid solid");
        let m = crate::measure(body).unwrap();
        close(m.volume, want_vol, vol_tol, what);
        assert!(m.centroid.x.abs() < sym_tol, "{what}: centroid x should be 0 by symmetry, got {}", m.centroid.x);
        let bb = body.exact_bounds().unwrap();
        assert!((bb.min.x - -176.0).abs() < bb_tol && (bb.max.x - 176.0).abs() < bb_tol, "{what}: x bounds {bb:?}");
        assert!((bb.min.y - -148.0).abs() < bb_tol && (bb.max.y - 176.0).abs() < bb_tol, "{what}: y bounds {bb:?}");
    }
}

#[test]
fn closed_path_with_inside_offset_and_out_of_plane_profile_mitres_cleanly() {
    // Companion to #23185: a profile sitting on the INSIDE of the path (crossing the mitre plane
    // before the corner point, so the cutter must cover both the forward lead and the inner-side
    // crossing) and offset 200 mm along Z.
    let path = [
        crate::PathSeg::Line { a: Vec3::new(30.0, 0.0, 0.0), b: Vec3::new(30.0, 20.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(30.0, 20.0, 0.0), center: Vec3::new(20.0, 20.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 },
        crate::PathSeg::Line { a: Vec3::new(20.0, 30.0, 0.0), b: Vec3::new(-20.0, 30.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(-20.0, 30.0, 0.0), center: Vec3::new(-20.0, 20.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 },
        crate::PathSeg::Line { a: Vec3::new(-30.0, 20.0, 0.0), b: Vec3::new(-30.0, -30.0, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(-30.0, -30.0, 0.0), b: Vec3::new(30.0, -30.0, 0.0) },
        crate::PathSeg::Line { a: Vec3::new(30.0, -30.0, 0.0), b: Vec3::new(30.0, 0.0, 0.0) },
    ];
    // 4 x 4 square shifted 200 mm in Z and lying strictly inside x in [26, 30] (radius 10 > 4).
    let profile_plane = Plane::XZ;
    let profile = region(Loop2::polygon(&[Vec2::new(26.0, 200.0), Vec2::new(30.0, 200.0), Vec2::new(30.0, 204.0), Vec2::new(26.0, 204.0)]));
    // Centroid sits 2 mm inside the path: straight lengths 20 + 40 + 50 + 60 + 30 = 200,
    // 2 quarter arcs of centroid radius (10 - 2) = 8, 2 sharp 90-deg inner corners remove 2*2 each.
    let area = 16.0;
    let want_vol = area * (200.0 + PI * 8.0 - 8.0);

    let plain = smlib_sweeps::sweep(&profile_plane, &pieces_of(&profile), &path, false).unwrap();
    assert_eq!(plain.validity(), Vec::<String>::new());
    let m = crate::measure(&plain).unwrap();
    close(m.volume, want_vol, 1e-3, "inside-offset closed sweep");
    assert!(m.centroid.x.abs() < 1e-5, "centroid x should be 0 by symmetry, got {}", m.centroid.x);
}

#[test]
fn non_coplanar_arc_corner_trims_cleanly_along_corner_axis() {
    // An incoming +Y line ending at the origin meets an R10 quarter arc curving down into -Z
    // (out of the XY corner plane, so the arc bends along the corner axis -Z). The entry mitre
    // cutter must bound the arc's displacement along the corner axis so no discarded sliver
    // protrudes past the mitre plane x + y = 0 below z = -0.1.
    let path = [
        crate::PathSeg::Line { a: Vec3::new(0.0, -20.0, 0.0), b: Vec3::ZERO },
        crate::PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(0.0, 0.0, -10.0), axis: Vec3::Y, angle: FRAC_PI_2 },
    ];
    let profile_plane = Plane { origin: Vec3::new(0.0, -20.0, 0.0), x: Vec3::X, y: -Vec3::Z };
    let profile = region(Loop2::polygon(&[Vec2::new(-4.0, -0.1), Vec2::new(4.0, -0.1), Vec2::new(4.0, 0.1), Vec2::new(-4.0, 0.1)]));
    // Cross-section area 8 * 0.2 = 1.6 centered on the path; both the mitre cut y = -x on the
    // straight leg and theta = arcsin(-y/R) on the arc are odd over [-4, 4], so the analytic
    // volume equals 1.6 * (20 + 10 * PI / 2).
    let want_vol = 1.6 * (20.0 + 5.0 * PI);

    let body = smlib_sweeps::sweep(&profile_plane, &pieces_of(&profile), &path, false).unwrap();
    assert_eq!(body.validity(), Vec::<String>::new());
    let m = crate::measure(&body).unwrap();
    close(m.volume, want_vol, 1e-3, "non-coplanar arc corner volume");

    // Verify no tessellated vertex on the discarded side of the mitre (x + y < -0.05) dips
    // below the incoming straight leg's bottom face (z = -0.1).
    let plan = body.mesh_plan(&crate::display_tolerance(body.size())).unwrap();
    let mesh = body.mesh_of(&plan).unwrap();
    for p in &mesh.positions {
        if p.x + p.y < -0.05 {
            assert!(p.z >= -0.12, "discarded arc sliver escaped entry mitre cutter at {p:?}");
        }
    }
}

/// The profile's plane at the origin across a path that leaves along +x: x to the path's left, y up.
const ACROSS_X: Plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };

/// The same loop from each of its corners and from the middle of each of its sides. It has a short
/// side of 5 between two opposite turns, and the profile lies on the loop's inner side, `w` wide.
///
/// The body's area is the loop's less its inner offset's, both by the shoelace formula. Past
/// w = 5 / (2 - sqrt 2) = 8.54 the short side is gone from the offset, and the bottom, y = w, meets
/// the slant, x - y = 35 - sqrt(2) w, directly.
#[test]
fn a_wide_sweep_round_a_closed_path_is_the_same_wherever_the_path_starts() {
    let root = 2.0_f64.sqrt();
    let shoelace = |p: &[[f64; 2]]| -> f64 {
        let next = p.iter().skip(1).chain(p.first());
        0.5 * p.iter().zip(next).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>()
    };
    let corners = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0], [70.0, 90.0], [0.0, 90.0]];
    let height = 10.0;
    for w in [5.0, 12.0, 20.0] {
        let mut inner = vec![[w, w]];
        if w < 5.0 / (2.0 - root) {
            inner.extend([[40.0 - w, w], [40.0 - w, 5.0 + (root - 1.0) * w]]);
        } else {
            inner.push([35.0 + (1.0 - root) * w, w]);
        }
        inner.extend([[70.0 - w, 35.0 + (root - 1.0) * w], [70.0 - w, 90.0 - w], [w, 90.0 - w]]);
        let want = (shoelace(&corners) - shoelace(&inner)) * height;
        for mirror in [1.0, -1.0] {
            let at = |[x, y]: [f64; 2]| Vec3::new(x, mirror * y, 0.0);
            for from in 0..corners.len() {
                for middle in [false, true] {
                    let mut points: Vec<Vec3> = corners.iter().cycle().skip(from).take(corners.len()).copied().map(at).collect();
                    let (first, second) = (points[0], points[1]);
                    if middle {
                        points.remove(0);
                        points.insert(0, (first + second) * 0.5);
                        points.push(first);
                    }
                    points.push(points[0]);
                    let path: Vec<_> = points.windows(2).map(|p| crate::PathSeg::Line { a: p[0], b: p[1] }).collect();
                    let row = format!("width {w}, mirror {mirror}, from corner {from}, middle {middle}");
                    let along = (second - first).normalized().unwrap();
                    let plane = Plane { origin: points[0], x: Vec3::Z.cross(along) * mirror, y: Vec3::Z };
                    let profile = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, height), Vec2::new(0.0, height)]));
                    let b = crate::sweep(&plane, &profile, &path).unwrap_or_else(|e| panic!("{row}: {e}"));
                    let measured = crate::measure_mass(&b).unwrap_or_else(|e| panic!("{row}: {e}"));
                    close(measured.volume, want, 1e-8, &row);
                    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{row}");
                }
            }
        }
    }
}

/// Three short pieces in a zigzag between two long ones. Only the first of them, 0.4798 long, is
/// lost from the offset within the profile's reach, at 1.1353 on the left. A run beside it that is
/// gone by the time its neighbour collapses says nothing about the cut there.
///
/// The offset at the distance `d` to the left is `len - 2 d t` long, `t` the sum of the tangents of
/// half of each left turn, and `len + 2 d t` to the right. Without the lost piece its two corners
/// are one, which turns by the sum of both. The area is the integral of that length over `d`, and
/// the volume is the height times as much: 1329.478448.
#[test]
fn a_sweep_past_three_short_pieces_loses_only_the_first() {
    let points = [[0.0, 0.0], [20.0, 0.0], [20.239_913, -0.415_541], [20.846_481, -0.065_338], [21.761_821, -0.310_603], [35.720_901, 3.429_721]];
    let (right, left, height) = (4.573_63, 1.741_147, 5.633_601);
    let ways: Vec<Vec2> = points.windows(2).map(|p| Vec2::new(p[1][0] - p[0][0], p[1][1] - p[0][1])).collect();
    let len: f64 = ways.iter().map(|w| w.len()).sum();
    let turns: Vec<f64> = ways.windows(2).map(|w| w[0].cross(w[1]).det_atan2(w[0].dot(w[1]))).collect();
    let tangents = |turns: &[f64]| turns.iter().map(|a| (a / 2.0).det_tan()).sum::<f64>();
    let whole = tangents(&turns);
    let without = tangents(&[&[turns[0] + turns[1]], &turns[2..]].concat());
    // the first short piece has lost all of its length on the left
    let lost = ways[1].len() / tangents(&turns[..2]);
    assert!((lost - 1.135_277).abs() < 1e-6, "{lost}");
    let (past, there) = (left - lost, len - 2.0 * lost * whole);
    let area = len * right + whole * right * right + (len * lost - whole * lost * lost) + (there * past - without * past * past);
    let want = area * height;
    assert!((want - 1_329.478_448).abs() < 1e-6, "{want}");
    for mirror in [1.0, -1.0] {
        let row = format!("mirror {mirror}");
        let path: Vec<_> = points
            .windows(2)
            .map(|p| crate::PathSeg::Line { a: Vec3::new(p[0][0], mirror * p[0][1], 0.0), b: Vec3::new(p[1][0], mirror * p[1][1], 0.0) })
            .collect();
        let plane = Plane { x: Vec3::Y * mirror, ..ACROSS_X };
        let profile = region(Loop2::polygon(&[Vec2::new(-right, 0.0), Vec2::new(left, 0.0), Vec2::new(left, height), Vec2::new(-right, height)]));
        let b = crate::sweep(&plane, &profile, &path).unwrap_or_else(|e| panic!("{row}: {e}"));
        let measured = crate::measure_mass(&b).unwrap_or_else(|e| panic!("{row}: {e}"));
        close(measured.volume, want, 1e-6, &row);
        assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{row}");
    }
}

/// The volume of a sweep along `points` whose section is `height(d)` high at the distance `d` to the
/// left of the path, up to `width`, where the runs `order` lose their length one after another at
/// `levels`.
///
/// By hand: at the distance `d` the body is as long as the path moved `d` to the left, so its volume
/// is the integral of that length times `height(d)`. With `a` and `b` the turns at its ends (0 at a
/// free end), positive to the left, a moved run is `tan(a/2) + tan(b/2)` shorter for each unit of
/// `d`. A run that has come to nothing is left out, and its neighbours meet in a corner that turns
/// by `a + b`, so the length is linear between two losses and Simpson's rule is exact for a height
/// that is linear too. The order is given, and checked: no run is ever shorter than nothing.
fn volume_past_lost_runs(points: &[[f64; 2]], closed: bool, order: &[usize], levels: &[f64], width: f64, height: impl Fn(f64) -> f64) -> f64 {
    let mut corners = points.to_vec();
    if closed {
        corners.push(points[0]);
    }
    let ways: Vec<Vec2> = corners.windows(2).map(|p| Vec2::new(p[1][0] - p[0][0], p[1][1] - p[0][1])).collect();
    let mut lengths: Vec<f64> = ways.iter().map(|w| w.len()).collect();
    // The turn at the end of each run.
    let mut turns: Vec<f64> = ways.iter().zip(ways.iter().cycle().skip(1)).map(|(v, w)| v.cross(*w).det_atan2(v.dot(*w))).collect();
    if !closed {
        *turns.last_mut().unwrap() = 0.0;
    }
    let mut left: Vec<usize> = (0..ways.len()).collect();
    let (mut from, mut volume) = (0.0, 0.0);
    for lost in order.iter().map(Some).chain([None]) {
        let shorter: Vec<f64> = (0..left.len())
            .map(|k| {
                let before = left[(k + left.len() - 1) % left.len()];
                (turns[before] / 2.0).det_tan() + (turns[left[k]] / 2.0).det_tan()
            })
            .collect();
        let place = lost.map(|run| left.iter().position(|i| i == run).unwrap());
        let gone = place.map_or(f64::INFINITY, |k| from + lengths[left[k]] / shorter[k]);
        if let Some(k) = place {
            let level = levels[order.iter().position(|i| *i == left[k]).unwrap()];
            assert!((gone - level).abs() < 1e-6, "{points:?}: run {} is lost at {gone}", left[k]);
        }
        let to = gone.min(width);
        let length = |d: f64| left.iter().zip(&shorter).map(|(i, s)| lengths[*i] - s * (d - from)).sum::<f64>();
        let middle = 0.5 * (from + to);
        volume += (to - from) / 6.0 * (length(from) * height(from) + 4.0 * length(middle) * height(middle) + length(to) * height(to));
        for (i, s) in left.iter().zip(&shorter) {
            lengths[*i] -= s * (to - from);
            assert!(lengths[*i] > -1e-9, "{points:?}: run {i} is {} long at {to}", lengths[*i]);
        }
        let Some(k) = place.filter(|_| gone < width) else { break };
        let before = left[(k + left.len() - 1) % left.len()];
        turns[before] += turns[left[k]];
        left.remove(k);
        from = to;
    }
    volume
}

/// Paths whose three middle runs are lost beside each other, one path for each order they can go in.
type ThreeLost = ([[f64; 2]; 6], [usize; 3], [f64; 3]);

#[rustfmt::skip]
const THREE_LOST: [ThreeLost; 6] = [
    ([[0.0, 0.0], [30.0, 0.0], [33.0, -1.0], [31.0, 3.0], [31.0, 9.0], [42.0, 40.0]], [1, 2, 3], [1.404_249, 2.427_051, 10.871_676]),
    ([[0.0, 0.0], [30.0, 0.0], [29.0, -4.0], [35.0, 1.0], [36.0, 1.0], [54.0, 35.0]], [1, 3, 2], [2.313_087, 4.166_120, 6.959_871]),
    ([[0.0, 0.0], [30.0, 0.0], [36.0, 3.0], [34.0, 5.0], [35.0, 8.0], [40.0, 39.0]], [2, 1, 3], [3.676_185, 4.814_061, 10.516_540]),
    ([[0.0, 0.0], [30.0, 0.0], [35.0, 2.0], [39.0, 1.0], [37.0, 6.0], [52.0, 36.0]], [2, 3, 1], [2.525_791, 5.392_889, 9.401_775]),
    ([[0.0, 0.0], [30.0, 0.0], [32.0, 1.0], [35.0, 3.0], [36.0, 3.0], [42.0, 39.0]], [3, 1, 2], [1.837_048, 7.495_391, 9.185_242]),
    ([[0.0, 0.0], [30.0, 0.0], [33.0, -2.0], [34.0, -6.0], [39.0, -9.0], [45.0, 21.0]], [3, 2, 1], [3.180_718, 4.174_516, 9.620_699]),
];

/// What is wrong with the sweep of `outline` (x to the left of the path, y up) along `points` from
/// the first of them, mirrored where `mirror` is -1: `None` where its volume is `want` and it is one
/// valid body.
fn wrong_along(points: &[Vec2], mirror: f64, outline: &[Vec2], want: f64) -> Option<String> {
    let at = |p: Vec2| Vec3::new(p.x, mirror * p.y, 0.0);
    let path: Vec<_> = points.windows(2).map(|p| crate::PathSeg::Line { a: at(p[0]), b: at(p[1]) }).collect();
    let along = (path[0].end() - path[0].start()).normalized().unwrap();
    let plane = Plane { origin: path[0].start(), x: Vec3::Z.cross(along) * mirror, y: Vec3::Z };
    let b = match crate::sweep(&plane, &region(Loop2::polygon(outline)), &path) {
        Ok(b) => b,
        Err(e) => return Some(e.to_string()),
    };
    let found = match crate::measure_mass(&b) {
        Ok(m) => m.volume,
        Err(e) => return Some(e.to_string()),
    };
    let whole = (b.shell_count(), b.validity()) == (1, Vec::<String>::new());
    ((found - want).abs() > 1e-8 * want || !whole).then(|| format!("{found} vs analytic {want}, {} shells, {:?}", b.shell_count(), b.validity()))
}

/// Two and three runs lost beside each other, in every order, for a block that also reaches 2 to the
/// right of the path (no run is lost there, so the path mirrored gives that part) and for a wedge
/// whose top falls to the path's height at its left side. The volumes are
/// [`volume_past_lost_runs`]'s.
#[test]
fn a_sweep_past_two_or_three_lost_runs_meets_the_runs_that_are_left() {
    let (right, height) = (2.0, 5.0);
    let mut wrong = Vec::new();
    for (points, order, levels) in &THREE_LOST {
        let mirrored = points.map(|[x, y]| [x, -y]);
        let two = 0.5 * (levels[1] + levels[2]);
        for (what, width) in [("two lost", two), ("three lost", 12.0)] {
            let block = [Vec2::new(-right, 0.0), Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(-right, height)];
            let wedge = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(0.0, height)];
            let beside = volume_past_lost_runs(&mirrored, false, &[], &[], right, |_| height);
            let of_block = beside + volume_past_lost_runs(points, false, order, levels, width, |_| height);
            let of_wedge = volume_past_lost_runs(points, false, order, levels, width, |d| height * (1.0 - d / width));
            for mirror in [1.0, -1.0] {
                for (section, outline, want) in [("block", &block[..], of_block), ("wedge", &wedge[..], of_wedge)] {
                    let path = points.map(Vec2::from);
                    let row = wrong_along(&path, mirror, outline, want);
                    wrong.extend(row.map(|w| format!("order {order:?}, {what}, mirror {mirror}, {section}: {w}")));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Two or more short runs lost in one place at one level, as the two sides of an even V in the path
/// are. All their lines pass 6 to the right of the origin, so each is `6 (tan(a/2) + tan(b/2))` long
/// between its turns `a` and `b`, and the offset 6 to the left has them all in the origin.
///
/// The body is as long at the distance `d` as the path moved by `d`: `len - 2 d t` up to 6, `t` the
/// sum of the tangents of half of each turn, and from there on `len - 12 t - 2 (d - 6) u`, `u` the
/// tangent of half of all the turns together, which is 0 where the two long runs are in line. The
/// area is the integral of that over `d`.
#[test]
fn a_sweep_past_short_runs_lost_in_one_place_keeps_the_runs_beside_them_together() {
    let (spot, height) = (6.0_f64, 5.0);
    // The headings of the runs, degrees.
    let rows: [&[f64]; 6] = [
        &[0.0, -50.0, 50.0, 0.0],
        &[17.0, -33.0, 67.0, 17.0],
        &[15.0, -50.0, 50.0, -15.0],
        &[-15.0, -50.0, 50.0, 15.0],
        &[0.0, -60.0, 20.0, -30.0, 30.0],
        &[0.0, -60.0, 20.0, -30.0, 40.0, 0.0],
    ];
    let mut wrong = Vec::new();
    for headings in rows {
        let ways: Vec<Vec2> = headings.iter().map(|h| Vec2::from_angle(h.to_radians())).collect();
        let last = ways.len() - 1;
        let mut path: Vec<Vec2> = ways.windows(2).map(|w| (w[0].perp() + w[1].perp()) * (-spot / (1.0 + w[0].dot(w[1])))).collect();
        path.insert(0, path[0] - ways[0] * 30.0);
        path.push(path[last] + ways[last] * 30.0);
        let len: f64 = path.windows(2).map(|p| p[0].dist(p[1])).sum();
        let half = |turn: f64| (turn.to_radians() / 2.0).det_tan();
        let each: f64 = headings.windows(2).map(|h| half(h[1] - h[0])).sum();
        let all = half(headings[last] - headings[0]);
        for width in [4.0_f64, 10.0] {
            let (to, past) = (spot.min(width), (width - spot).max(0.0));
            let area = len * to - each * to * to + (len - 2.0 * spot * each) * past - all * past * past;
            let outline = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)];
            for mirror in [1.0, -1.0] {
                let row = wrong_along(&path, mirror, &outline, area * height);
                wrong.extend(row.map(|w| format!("headings {headings:?}, width {width}, mirror {mirror}: {w}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A V of two sides at 50 degrees, as in the first row of
/// [`a_sweep_past_short_runs_lost_in_one_place_keeps_the_runs_beside_them_together`], with its tip
/// cut off by a level piece at y = -8. That piece goes where it meets the V's tip,
/// `8 - d = (6 - d) / cos(50)`, so at 2.4011; then the V's sides go together at 6, and the two long
/// runs are in line.
///
/// The four corners of the path turn by -50, 50, 50 and -50 degrees, so the moved path keeps its
/// length up to 2.4011. From there it is `2 tan(50) - 4 tan(25)` shorter for each unit, and from 6 on
/// it keeps its length again.
#[test]
fn a_sweep_past_three_lost_runs_may_leave_the_long_runs_in_line() {
    let (spot, height, tilt) = (6.0_f64, 5.0, 50.0_f64.to_radians());
    let top = spot * (tilt / 2.0).det_tan();
    let low = (spot / tilt.det_cos() - 8.0) / tilt.det_tan();
    let path = [[-top - 30.0, -6.0], [-top, -6.0], [-low, -8.0], [low, -8.0], [top, -6.0], [top + 30.0, -6.0]].map(Vec2::from);
    let len: f64 = path.windows(2).map(|p| p[0].dist(p[1])).sum();
    let tip = (spot - 8.0 * tilt.det_cos()) / (1.0 - tilt.det_cos());
    assert!((tip - 2.4011).abs() < 1e-4, "{tip}");
    let shorter = 2.0 * tilt.det_tan() - 4.0 * (tilt / 2.0).det_tan();
    let mut wrong = Vec::new();
    for width in [4.0_f64, 10.0] {
        let (between, past) = (spot.min(width) - tip, (width - spot).max(0.0));
        let area = len * width - shorter * between * (0.5 * between + past);
        let outline = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)];
        for mirror in [1.0, -1.0] {
            let row = wrong_along(&path, mirror, &outline, area * height);
            wrong.extend(row.map(|w| format!("width {width}, mirror {mirror}: {w}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The first and the fourth of [`THREE_LOST`] closed round a block's inner side, from each corner and
/// from the middle of each side. A path that starts halfway along a run that is lost has that run in
/// two parts, each with an end of its own there; the body is the same.
#[test]
fn a_closed_sweep_past_three_lost_runs_is_the_same_wherever_the_path_starts() {
    let (width, height) = (12.0, 5.0);
    let outline = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)];
    let mut wrong = Vec::new();
    for ((points, order, levels), mirror) in [(&THREE_LOST[0], 1.0), (&THREE_LOST[3], -1.0)] {
        let mut corners = points.to_vec();
        corners.extend([[points[5][0], 60.0], [0.0, 60.0]]);
        let want = volume_past_lost_runs(&corners, true, order, levels, width, |_| height);
        for from in 0..corners.len() {
            for middle in [false, true] {
                let mut path: Vec<Vec2> = corners.iter().cycle().skip(from).take(corners.len() + 1).copied().map(Vec2::from).collect();
                if middle {
                    let half = (path[0] + path[1]) * 0.5;
                    path[0] = half;
                    path.push(half);
                }
                let row = wrong_along(&path, mirror, &outline, want);
                wrong.extend(row.map(|w| format!("order {order:?}, from corner {from}, middle {middle}: {w}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The path (0, 0), (40, 0), (40, 5), (70, 35) with its last run going on into an arc of radius 30
/// that turns 45 degrees to the left or to the right, from both ends. The 5 mm piece is lost at
/// 8.54 on the left, far from the arc. The line before the arc is drawn as one, and in two with a
/// point close to the corner.
///
/// The straight part's area is that of
/// [`a_wide_sweep_meets_the_surviving_runs_after_a_short_offset_run_disappears`]; the arc adds its
/// sector of the ring between the radii 30 and 30 - w, or 30 + w to the right.
#[test]
fn a_wide_sweep_past_a_short_run_meets_a_run_that_bends_further_on() {
    let (root, height, radius) = (2.0_f64.sqrt(), 10.0, 30.0);
    let turn = 0.5 * FRAC_PI_2;
    for width in [8.0, 20.0] {
        let straight = if width < 5.0 / (2.0 - root) {
            (45.0 + root * 30.0) * width - (2.0 - root) * width * width
        } else {
            12.5 + (35.0 + root * 35.0) * width - (root - 1.0) * width * width
        };
        for left in [1.0, -1.0] {
            // Across the last line to its left, and across the arc's end.
            let across = Vec2::new(-1.0, 1.0) * (left * radius / root);
            let center = Vec2::new(70.0, 35.0) + across;
            let (end, side) = if left > 0.0 {
                (center + Vec2::new(radius, 0.0), Vec2::new(-1.0, 0.0))
            } else {
                (center + Vec2::new(0.0, radius), Vec2::new(0.0, 1.0))
            };
            let ring = 0.5 * turn * (radius * radius - (radius - left * width) * (radius - left * width)) * left;
            let want = (straight + ring) * height;
            let one = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0]];
            let two = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [42.0, 7.0], [70.0, 35.0]];
            for (mirror, drawn) in [(1.0, &one[..]), (-1.0, &one[..]), (1.0, &two[..]), (-1.0, &two[..])] {
                let at = |q: Vec2| Vec3::new(q.x, mirror * q.y, 0.0);
                let corners: Vec<Vec3> = drawn.iter().map(|q| at(Vec2::from(*q))).collect();
                let angle = mirror * left * turn;
                let arc = |a: Vec3, angle: f64| crate::PathSeg::Arc { a, center: at(center), axis: Vec3::Z, angle };
                let mut on: Vec<_> = corners.windows(2).map(|p| crate::PathSeg::Line { a: p[0], b: p[1] }).collect();
                on.push(arc(at(Vec2::new(70.0, 35.0)), angle));
                let mut back = vec![arc(at(end), -angle)];
                back.extend(corners.windows(2).rev().map(|p| crate::PathSeg::Line { a: p[1], b: p[0] }));
                let profile = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)]));
                for (way, path, origin, x) in [("on", on, corners[0], Vec3::Y * mirror), ("back", back, at(end), at(side))] {
                    let row = format!("width {width}, left {left}, mirror {mirror}, {} lines, {way}", corners.len() - 1);
                    let b = crate::sweep(&Plane { origin, x, y: Vec3::Z }, &profile, &path).unwrap_or_else(|e| panic!("{row}: {e}"));
                    let measured = crate::measure_mass(&b).unwrap_or_else(|e| panic!("{row}: {e}"));
                    close(measured.volume, want, 1e-6, &row);
                    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{row}");
                }
            }
        }
    }
}

/// The runs beside a lost one drawn in several lines each, one after another: the body is that of
/// the path without the points between. The first run ends at x = 26.7 on the left, past its point at
/// 30, and round the closed path past its start at 36.
#[test]
fn a_wide_sweep_past_a_short_run_does_not_depend_on_points_along_the_runs() {
    let (width, height, level) = (20.0, 5.0, 8.535_534);
    let outline = [Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)];
    let open = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0]];
    let of_open = volume_past_lost_runs(&open, false, &[1], &[level], width, |_| height);
    let round = [[0.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0], [70.0, 90.0], [0.0, 90.0]];
    let of_round = volume_past_lost_runs(&round, true, &[1], &[level], width, |_| height);
    let drawn_open = [[0.0, 0.0], [30.0, 0.0], [40.0, 0.0], [40.0, 5.0], [50.0, 15.0], [70.0, 35.0]].map(Vec2::from);
    let drawn_round =
        [[36.0, 0.0], [40.0, 0.0], [40.0, 5.0], [70.0, 35.0], [70.0, 90.0], [0.0, 90.0], [0.0, 0.0], [20.0, 0.0], [36.0, 0.0]].map(Vec2::from);
    let mut wrong = Vec::new();
    for mirror in [1.0, -1.0] {
        for (what, path, want) in [("open", &drawn_open[..], of_open), ("closed", &drawn_round[..], of_round)] {
            let row = wrong_along(path, mirror, &outline, want);
            wrong.extend(row.map(|w| format!("{what}, mirror {mirror}: {w}")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_wide_sweep_meets_the_surviving_runs_after_a_short_offset_run_disappears() {
    // For (0,0)->(L,0)->(L,s)->(L+t,s+t), at width w the offset
    // corners are (L-w,w), (L-w,s+(sqrt(2)-1)w). Their order reverses
    // at w=s/(2-sqrt(2)). The surviving offset lines meet at
    // (L-s+(1-sqrt(2))w,w). Shoelace on the resulting seven corners gives
    // A=s^2/2 + (L-s+sqrt(2)(s+t))w - (sqrt(2)-1)w^2.
    // Before collapse, A=(L+s+sqrt(2)t)w-(2-sqrt(2))w^2. Multiply by h.
    // The issue's w=20, h=10 gives 15367.6406871193 mm^3.
    let root = 2.0_f64.sqrt();
    for (what, length, short, tail, height, widths) in
        [("report", 40.0, 5.0, 30.0, 10.0, vec![5.0, 8.0, 10.0, 15.0, 20.0, 25.0]), ("comment", 50.0, 6.0, 25.0, 8.0, vec![6.0, 12.0, 18.0])]
    {
        for mirror in [1.0, -1.0] {
            let at = |x: f64, y: f64| Vec3::new(x, mirror * y, 0.0);
            let path = [
                crate::PathSeg::Line { a: at(0.0, 0.0), b: at(length, 0.0) },
                crate::PathSeg::Line { a: at(length, 0.0), b: at(length, short) },
                crate::PathSeg::Line { a: at(length, short), b: at(length + tail, short + tail) },
            ];
            let plane = Plane { x: Vec3::Y * mirror, ..ACROSS_X };
            for &width in &widths {
                let row = format!("{what}, mirror {mirror}, width {width}");
                let profile = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(width, 0.0), Vec2::new(width, height), Vec2::new(0.0, height)]));
                let b = crate::sweep(&plane, &profile, &path).unwrap_or_else(|e| panic!("{row}: {e}"));
                let area = if width <= short / (2.0 - root) {
                    (length + short + root * tail) * width - (2.0 - root) * width * width
                } else {
                    short * short / 2.0 + (length - short + root * (short + tail)) * width - (root - 1.0) * width * width
                };
                let measured = crate::measure_mass(&b).unwrap_or_else(|e| panic!("{row}: {e}"));
                close(measured.volume, area * height, 1e-8, &row);
                assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{row}");
                if what == "report" && width == 20.0 {
                    let class = b.classify_point(at(24.0, 19.5) + Vec3::Z * 5.0).unwrap_or_else(|e| panic!("{row}: {e}"));
                    assert_eq!(class, crate::PointClass::Inside, "{row}");
                    let class = b.classify_point(at(24.0, 20.5) + Vec3::Z * 5.0).unwrap_or_else(|e| panic!("{row}: {e}"));
                    assert_eq!(class, crate::PointClass::Outside, "{row}");
                }
            }
        }
    }
}

/// The integral of `f` from `a` to `b` by Simpson's rule on `t` in `a + (b - a) sin^2 t`, which
/// takes the square root at a round profile's sides away.
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 400;
    let h = FRAC_PI_2 / f64::from(n);
    let g = |t: f64| f(a + (b - a) * t.det_sin().det_powi(2)) * (b - a) * (2.0 * t).det_sin();
    (0..=n).map(|i| f64::from(if i == 0 || i == n { 1 } else { 2 + 2 * (i % 2) }) * g(f64::from(i) * h)).sum::<f64>() * h / 3.0
}

#[test]
fn a_sweep_round_a_half_disc_keeps_the_corners_between_the_line_and_the_arc() {
    // #40574: a half circle of radius R closed by its diameter. A profile point d inside the path
    // runs round the outline moved d in: the line y = d and the arc of radius r = R - d, which
    // cross at x = +-sqrt(r^2 - d^2). The moved outline is L(d) long and holds the area A(d).
    let big = 41.52f64;
    let across = |d: f64| ((big - d).det_powi(2) - d * d).sqrt();
    let length = |d: f64| 2.0 * across(d) + 2.0 * (big - d) * (d / (big - d)).det_acos();
    let area = |d: f64| (big - d).det_powi(2) * (d / (big - d)).det_acos() - d * across(d);
    let half = FRAC_PI_2 * big * big;
    let path = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(2.0 * big, 0.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(2.0 * big, 0.0, 0.0), center: Vec3::new(big, 0.0, 0.0), axis: Vec3::Z, angle: PI },
    ];
    let bar = |from: f64, to: f64| region(Loop2::polygon(&[Vec2::new(from, 0.0), Vec2::new(to, 0.0), Vec2::new(to, 4.093), Vec2::new(from, 4.093)]));
    // Outside, 3 wide: a strip along the line, a half ring, and at each corner the two 3 x 3
    // halves up to the mitre.
    let outside = 6.0 * big + FRAC_PI_2 * ((big + 3.0).det_powi(2) - big * big) + 2.0 * 9.0;
    let chord = |d: f64| 2.0 * (16.0 - (d - 9.0).det_powi(2)).max(0.0).sqrt();
    let cases = [
        ("the issue's bar", bar(0.0, 18.668), 4.093 * (half - area(18.668)), 6),
        ("a bar on both sides", bar(-3.0, 18.668), 4.093 * (half - area(18.668) + outside), 8),
        ("a bar away from the path", bar(5.0, 12.0), 4.093 * (area(5.0) - area(12.0)), 6),
        ("a round bar", region(Loop2::circle(Vec2::new(9.0, 0.0), 4.0)), integral(5.0, 13.0, |d| chord(d) * length(d)), 0),
        // The line and the arc are at most R / 2 from both: wider, the bar fills the half disc.
        ("a bar that fills it", bar(0.0, 0.7 * big), 4.093 * half, 0),
    ];
    for (what, section, want, faces) in cases {
        let b = smlib_sweeps::sweep(&ACROSS_X, &pieces_of(&section), &path, false).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{what}");
        close(volume(&b), want, 1e-6, what);
        if faces > 0 {
            // Top and bottom, and each side a flat wall and a round one: nothing of the mitres.
            // Outside, the round wall goes straight on to each of the two mitres.
            assert_eq!(b.face_count(), faces, "{what}");
            let named: Vec<String> = origins(&b).into_iter().filter(|o| o.contains("Profile")).collect();
            assert_eq!(named, [0, 1, 1, 2, 3, 3].map(profile), "{what}");
        }
    }
}

#[test]
fn a_sweep_meets_beside_an_arc_that_bends_away_and_between_two_arcs() {
    // Along x to (20, 0), then a quarter turn of radius 30 that leaves along +y and bends away to
    // the right (centre (50, 0)). Moved d in, the line y = d and the arc of radius 30 + d cross
    // where sin(turned) = d / (30 + d).
    let line = crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(20.0, 0.0, 0.0) };
    let away = crate::PathSeg::Arc { a: Vec3::new(20.0, 0.0, 0.0), center: Vec3::new(50.0, 0.0, 0.0), axis: Vec3::Z, angle: -FRAC_PI_2 };
    let bar = region(Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(8.0, 5.0), Vec2::new(0.0, 5.0)]));
    let moved = |d: f64| {
        let r = 30.0 + d;
        50.0 - (r * r - d * d).sqrt() + r * (FRAC_PI_2 - (d / r).det_asin())
    };
    let b = smlib_sweeps::sweep(&ACROSS_X, &pieces_of(&bar), &[line, away], false).unwrap();
    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()));
    close(volume(&b), 5.0 * integral(0.0, 8.0, moved), 1e-6, "an arc that bends away");
    // A quarter turn of radius 30 to (30, 30) going up, then one of radius 50 about (30, -20)
    // back to the left: moved d in, circles of radius 30 - d about (0, 30) and 50 - d about
    // (30, -20) cross. Their centres lie D apart, and the law of cosines gives the angle at each
    // centre between the other centre and the crossing; the corner itself is the one at d = 0.
    let first = crate::PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(0.0, 30.0, 0.0), axis: Vec3::Z, angle: FRAC_PI_2 };
    let second = crate::PathSeg::Arc { a: Vec3::new(30.0, 30.0, 0.0), center: Vec3::new(30.0, -20.0, 0.0), axis: Vec3::Z, angle: 1.0 };
    let apart = 3400f64.sqrt();
    let angles = |d: f64| {
        let (r, q) = (30.0 - d, 50.0 - d);
        [((apart * apart + r * r - q * q) / (2.0 * apart * r)).det_acos(), ((apart * apart + q * q - r * r) / (2.0 * apart * q)).det_acos()]
    };
    let [r0, q0] = angles(0.0);
    let moved = |d: f64| {
        let [r1, q1] = angles(d);
        (30.0 - d) * (FRAC_PI_2 - (r0 - r1)) + (50.0 - d) * (1.0 - (q0 - q1))
    };
    let b = smlib_sweeps::sweep(&ACROSS_X, &pieces_of(&bar), &[first, second], false).unwrap();
    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()));
    close(volume(&b), 5.0 * integral(0.0, 8.0, moved), 1e-6, "two arcs");
}

/// The path's second run disappears within the profile's width, 29.7315 inward, after the two beside
/// it did before the profile starts. By hand the sweep has 21,797.295 mm^3. One path past the lost
/// runs gave 22,688.884, so the sweep stays refused.
#[test]
fn a_sweep_past_consumed_runs_stays_refused_where_another_is_consumed_within_the_profile() {
    let points = [(0.0, 0.0), (86.173, 0.0), (109.5397, -7.6815), (115.7723, -13.8328), (116.0042, -35.7935), (62.5072, -95.0043)];
    for mirror in [1.0, -1.0] {
        let at = |(x, y): (f64, f64)| Vec3::new(x, mirror * y, 0.0);
        let path: Vec<_> = points.iter().zip(points.iter().skip(1)).map(|(a, b)| crate::PathSeg::Line { a: at(*a), b: at(*b) }).collect();
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y * mirror, y: Vec3::Z };
        let (far, near, height) = (-44.3573, -29.1717, 12.95);
        let bar = region(Loop2::polygon(&[Vec2::new(far, 0.0), Vec2::new(near, 0.0), Vec2::new(near, height), Vec2::new(far, height)]));
        let made = smlib_sweeps::sweep(&plane, &pieces_of(&bar), &path, false).map(|b| volume(&b));
        assert!(made.is_err(), "mirror {mirror}: {made:?}");
    }
}

#[test]
fn a_sweep_wholly_inside_a_consumed_run_joins_its_surviving_neighbours() {
    // #43056. The 3-4-5 run survives at inward distance u with length 5 - 5u/6,
    // until u = 6. Before that the offset path is 65 - 5u/3 long; afterwards the
    // first and last lines meet directly and it is (33-u) + (34-u) = 67 - 2u.
    // Thus 10 * integral(7..10, 67-2u) = 1500 mm^3. Neighbours:
    // 10 * integral(0..5, 65-5u/3) = 9125/3, and the integral split at 6
    // for 0..10 gives 5640. All bounds come from those offset supporting lines.
    for mirror in [1.0, -1.0] {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y * mirror, y: Vec3::Z };
        let at = |x: f64, y: f64| Vec3::new(x, mirror * y, 0.0);
        let path = [
            crate::PathSeg::Line { a: at(0.0, 0.0), b: at(30.0, 0.0) },
            crate::PathSeg::Line { a: at(30.0, 0.0), b: at(33.0, 4.0) },
            crate::PathSeg::Line { a: at(33.0, 4.0), b: at(33.0, 34.0) },
        ];
        for (lo, hi, want) in [(7.0, 10.0, 1500.0), (0.0, 5.0, 9125.0 / 3.0), (0.0, 10.0, 5640.0)] {
            let label = format!("offset {lo}..{hi}, mirror {mirror}");
            let bar = region(Loop2::polygon(&[Vec2::new(lo, 0.0), Vec2::new(hi, 0.0), Vec2::new(hi, 10.0), Vec2::new(lo, 10.0)]));
            let b = smlib_sweeps::sweep(&plane, &pieces_of(&bar), &path, false).unwrap_or_else(|e| panic!("{label}: {e}"));
            assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "{label}");
            close(volume(&b), want, 1e-9, &label);
            if lo == 7.0 {
                // Volume alone could hide material in the wrong place. The exact footprint
                // is this six-sided L, extruded from z = 0 to z = 10.
                let footprint = [(0.0, 7.0), (26.0, 7.0), (26.0, 34.0), (23.0, 34.0), (23.0, 10.0), (0.0, 10.0)];
                for (x, y) in footprint {
                    for z in [0.0, 10.0] {
                        let expected = Vec3::new(x, mirror * y, z);
                        assert!(b.record().vertices.iter().any(|v| crate::body::v3(v.point).dist(expected) < 1e-8), "{label}: missing {expected:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_sweep_meets_over_a_short_side_that_turns_the_other_way() {
    // An arc of radius R, 30 long, into (0, 0) along +x, 90 degrees left, a line 5 long, 90 degrees
    // right and a line 30 long. A profile point d to the left is inside the first corner and
    // outside the second: the arc moved in meets x = -d at height R - sqrt((R - d)^2 - d^2), and
    // that line goes on to y = 5 + d. One d to the right turns the other way at both corners, where
    // the straight parts gain and lose d alike: only the arc is longer, by 30 d / R.
    let path = |big: f64| {
        let turn = 30.0 / big;
        let start = Vec3::new(-big * turn.det_sin(), big * (1.0 - turn.det_cos()), 0.0);
        let mut plane = Plane { origin: start, x: Vec3::ZERO, y: Vec3::Z };
        let first = crate::PathSeg::Arc { a: start, center: Vec3::new(0.0, big, 0.0), axis: Vec3::Z, angle: turn };
        plane.x = Vec3::Z.cross(first.tangents().unwrap().0);
        let line = |a: [f64; 2], b: [f64; 2]| crate::PathSeg::Line { a: Vec3::new(a[0], a[1], 0.0), b: Vec3::new(b[0], b[1], 0.0) };
        (plane, [first, line([0.0, 0.0], [0.0, 5.0]), line([0.0, 5.0], [30.0, 5.0])])
    };
    let length = |big: f64, d: f64| {
        if d < 0.0 {
            return 65.0 - 30.0 * d / big;
        }
        let r = big - d;
        let foot = big - (r * r - d * d).sqrt();
        r * (30.0 / big - (d / r).det_asin()) + (5.0 + d - foot) + 30.0 + d
    };
    let bar = region(Loop2::polygon(&[Vec2::new(6.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 3.0), Vec2::new(6.0, 3.0)]));
    for big in [100.0, 1e5] {
        let (plane, path) = path(big);
        let b = smlib_sweeps::sweep(&plane, &pieces_of(&bar), &path, false).unwrap();
        assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "a bar, R {big}");
        close(volume(&b), 3.0 * integral(6.0, 10.0, |d| length(big, d)), 1e-6, &format!("a bar, R {big}"));
    }
    // A tube of 20 / 16 on the path.
    let tube = Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![Loop2::circle(Vec2::ZERO, 8.0)] };
    let disc = |r: f64| {
        let across = |d: f64| 2.0 * (r * r - d * d).max(0.0).sqrt() * length(100.0, d);
        integral(-r, 0.0, across) + integral(0.0, r, across)
    };
    let (plane, path) = path(100.0);
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&tube), &path, false).unwrap();
    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "a tube");
    close(volume(&b), disc(10.0) - disc(8.0), 1e-6, "a tube");
}

#[test]
fn a_sweep_joins_where_its_mitre_is_a_hair_off_the_plane() {
    // A line and two arcs with a corner on either side of the short middle one: inside the second
    // corner the mitre is 6e-5 off the plane halving it, too near for the runs cut along it to
    // join: they are cut on the plane there. The volume is the profile's height times
    // the length of the path moved d sideways, integrated over the profile's width.
    let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let arc = |a: Vec3, center: Vec3, angle: f64| crate::PathSeg::Arc { a, center, axis: Vec3::Z, angle };
    let path = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: at(43.11207200628277, 0.0) },
        arc(at(43.11207200628277, 0.0), at(143.12661789411942, 63.39227964356694), 0.04201121004217786),
        arc(at(45.862722000169356, -4.144562621149724), at(26.198716414694008, 108.06098120842037), 0.250984348303625),
    ];
    let (from, to, up) = (-1.5636406017023763, 0.8560846131843904, 4.082567013570767);
    let bar = region(Loop2::polygon(&[Vec2::new(from, 0.0), Vec2::new(to, 0.0), Vec2::new(to, up), Vec2::new(from, up)]));
    let b = smlib_sweeps::sweep(&ACROSS_X, &pieces_of(&bar), &path, false).unwrap();
    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()));
    close(volume(&b), 759.1232960058, 1e-6, "a mitre a hair off the plane");
}

#[test]
fn a_sweep_round_a_circle_closed_by_a_short_chord_keeps_both_its_ends() {
    // A circle of radius 20 closed by a chord 1 long, a bar from the path to 15 inside, 4 high:
    // the whole outline less the same outline moved 15 in, a circle of radius 5 less what the
    // chord cuts off it.
    let up = (400.0f64 - 0.25).sqrt();
    let area = |r: f64, k: f64| r * r * (PI - (k / r).det_acos()) + k * (r * r - k * k).sqrt();
    let path = [
        crate::PathSeg::Line { a: Vec3::new(-0.5, 0.0, 0.0), b: Vec3::new(0.5, 0.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(0.5, 0.0, 0.0), center: Vec3::new(0.0, up, 0.0), axis: Vec3::Z, angle: TAU - 2.0 * 0.025f64.det_asin() },
    ];
    let plane = Plane { origin: Vec3::new(-0.5, 0.0, 0.0), ..ACROSS_X };
    let bar = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(15.0, 0.0), Vec2::new(15.0, 4.0), Vec2::new(0.0, 4.0)]));
    let b = smlib_sweeps::sweep(&plane, &pieces_of(&bar), &path, false).unwrap();
    assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()));
    close(volume(&b), 4.0 * (area(20.0, up) - area(5.0, up - 15.0)), 1e-6, "a bar round a circle with a short chord");
}

#[test]
fn a_sweep_fills_an_outline_whose_sides_end_facing_each_other() {
    // A quarter arc that ends over the other end of the line it starts from (a quarter disc), or
    // part of the way back over it (a tombstone), and a bar more than half as wide as it is high:
    // it fills the outline, 3 high.
    let quarter = |r: f64, x: f64, y: f64, base: f64, round: bool| {
        let (a, b) = (Vec2::new(x + base + r, y), Vec2::new(x + base, y + r));
        let mut m = Vec2::new(x + base + r * 0.5f64.sqrt(), y + r * 0.5f64.sqrt());
        if round {
            m = Vec2::new((m.x * 1e3).round() / 1e3, (m.y * 1e3).round() / 1e3);
        }
        // the circle through the three
        let (u, v) = (b - a, m - a);
        let k = 1.0 / (2.0 * u.cross(v));
        let c = a + Vec2::new(v.y * u.dot(u) - u.y * v.dot(v), u.x * v.dot(v) - v.x * u.dot(u)) * k;
        let turn = 2.0 * (m - a).cross(b - m).det_atan2((m - a).dot(b - m));
        let mut points = vec![Vec2::new(x, y), a, b];
        if base > 0.0 {
            points.push(Vec2::new(x, y + r));
        }
        let at = |p: Vec2| Vec3::new(p.x, p.y, 0.0);
        let mut path =
            vec![crate::PathSeg::Line { a: at(points[0]), b: at(a) }, crate::PathSeg::Arc { a: at(a), center: at(c), axis: Vec3::Z, angle: turn }];
        path.extend((2..points.len()).map(|i| crate::PathSeg::Line { a: at(points[i]), b: at(points[(i + 1) % points.len()]) }));
        let straight: f64 = (0..points.len()).map(|i| 0.5 * points[i].cross(points[(i + 1) % points.len()])).sum();
        (path, straight + 0.5 * (a - c).dot(a - c) * (turn - turn.det_sin()))
    };
    for (r, x, y, base, round, area) in [
        (8.0, 10.0, 20.0, 0.0, false, 150.79644737 / 3.0),
        (6.0, 10.0, 20.0, 0.0, false, 84.82300165 / 3.0),
        (10.0, 0.0, 0.0, 0.0, true, 235.61646790 / 3.0),
        (10.0, 0.0, 0.0, 20.0, false, 835.61944902 / 3.0),
        // The arc runs into the top line 1e-5 out of tangent.
        (10.0, 0.0, 0.0, 20.0, true, 835.61646790 / 3.0),
    ] {
        let (path, exact) = quarter(r, x, y, base, round);
        close(exact, area, 1e-9, "the outline");
        let plane = Plane { origin: Vec3::new(x, y, 0.0), ..ACROSS_X };
        let bar = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(0.6 * r, 0.0), Vec2::new(0.6 * r, 3.0), Vec2::new(0.0, 3.0)]));
        let b = smlib_sweeps::sweep(&plane, &pieces_of(&bar), &path, false).unwrap();
        assert_eq!((b.shell_count(), b.validity()), (1, Vec::<String>::new()), "R {r}, base {base}");
        close(volume(&b), 3.0 * exact, 1e-6, &format!("R {r}, base {base}"));
    }
}

/// A sweep one of whose mitres lies near the plane halving its corner is checked where it is made,
/// so that one the check refuses is made with the flat cut; the check at the feature's end takes
/// that verdict. Any other sweep is checked at the feature's end only.
#[test]
fn a_sweep_with_a_mitre_near_the_plane_is_checked_where_it_is_made() {
    let bar = region(Loop2::polygon(&[Vec2::ZERO, Vec2::new(8.0, 0.0), Vec2::new(8.0, 3.0), Vec2::new(0.0, 3.0)]));
    for (radius, near) in [(2e4, true), (100.0, false)] {
        let corner = Vec3::new(40.0, 0.0, 0.0);
        let path = [
            crate::PathSeg::Line { a: Vec3::ZERO, b: corner },
            crate::PathSeg::Arc { a: corner, center: Vec3::new(40.0 - radius, 0.0, 0.0), axis: Vec3::Z, angle: 40.0 / radius },
        ];
        // As an evaluation runs it.
        let (b, left) = crate::validating(crate::Validation::EachFeature, || smlib_sweeps::sweep(&ACROSS_X, &pieces_of(&bar), &path, false).unwrap());
        assert!(left);
        assert_eq!(crate::validation::known_now(&b).map(|c| c.is_valid()), near.then_some(true), "radius {radius}");
        crate::check_kept(&b).unwrap();
        // d in from both: the line less x(d), the arc less the angle to where it is d high.
        let side = |d: f64| {
            let r = radius - d;
            r * (40.0 / radius - (d / r).det_asin()) + 40.0 - radius + (r * r - d * d).sqrt()
        };
        // (Simpson's rule on 100 pairs of steps of 0.04)
        let area: f64 = (0..100).map(|i| 0.08 * f64::from(i)).map(|d| 0.04 / 3.0 * (side(d) + 4.0 * side(d + 0.04) + side(d + 0.08))).sum();
        close(volume(&b), 3.0 * area, 1e-6, "a bar round the corner");
    }
}

/// The fit points of #17014's circle of radius 15 about (0, 20) and its ellipse of half-axes 20
/// and 18, 12 each, starting at the bottom and running counter-clockwise.
const ROUND: [[f64; 2]; 12] = [
    [0.0, 5.0],
    [7.5, 7.009618943],
    [12.990381057, 12.5],
    [15.0, 20.0],
    [12.990381057, 27.5],
    [7.5, 32.990381057],
    [0.0, 35.0],
    [-7.5, 32.990381057],
    [-12.990381057, 27.5],
    [-15.0, 20.0],
    [-12.990381057, 12.5],
    [-7.5, 7.009618943],
];
const OVAL: [[f64; 2]; 12] = [
    [0.0, 2.0],
    [10.0, 4.411542732],
    [17.320508076, 11.0],
    [20.0, 20.0],
    [17.320508076, 29.0],
    [10.0, 35.588457268],
    [0.0, 38.0],
    [-10.0, 35.588457268],
    [-17.320508076, 29.0],
    [-20.0, 20.0],
    [-17.320508076, 11.0],
    [-10.0, 4.411542732],
];

/// A closed fit point spline through `points` from the one at `start` on, on the plane x = `x`
/// (y and z its axes), as a region.
fn spline_section(x: f64, points: &[[f64; 2]], start: usize) -> (Plane, Region2) {
    let mut pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    pts.rotate_left(start);
    let plane = Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    (plane, region(Loop2 { segs: crate::loft_rails_tests::fit_cubics(&pts, true) }))
}

/// Every segment of every section joins the one before it in its loop: one drawn curve each.
fn all_joined(sections: &[(Plane, Region2)]) -> Vec<bool> {
    sections.iter().flat_map(|(_, r)| std::iter::once(&r.outer).chain(&r.holes)).flat_map(|l| vec![true; l.segs.len()]).collect()
}

/// #17014: a loft from a circle to an ellipse, each one closed fit point spline of 12 points, has
/// one side face without a crease (each section one curve for the loft, its spans joined at the
/// speed they meet with), and the same volume whichever fit point the ellipse's spline starts at
/// (the ellipse starts at its point nearest the circle's start). The volume is the one the
/// design review's independent computation gives, 54 635.92 mm³: the volume of the ruled loft
/// between the two exact sections, by Simpson's rule (exact for a section area quadratic along
/// the loft) on each section sampled at 20 000 points (to about 1e-7). Before, fit point paired
/// with fit point: 8 side faces meeting in creases and 2 caps, 54 650.98 mm³ (the issue).
#[test]
fn a_loft_from_a_spline_circle_to_a_spline_ellipse_is_one_smooth_face_from_any_start() {
    for start in [0, 1, 3, 7] {
        let sections = [spline_section(-30.0, &ROUND, 0), spline_section(30.0, &OVAL, start)];
        let b = crate::loft_regions_joined(&sections, &all_joined(&sections)).unwrap();
        assert_eq!(b.face_count(), 3, "start {start}: one side face and the caps");
        let crease = crate::loft_rails_tests::knot_crease(&b);
        assert!(crease < 1e-3, "start {start}: the side creases by {crease}°");
        close(volume(&b), 54_635.92, 1e-6, &format!("start {start}: volume"));
    }
    let sections = [spline_section(-30.0, &ROUND, 0), spline_section(30.0, &OVAL, 0)];
    // The surface loft through the same closed sections: one wall.
    let chains: Vec<(Plane, Vec<Seg2>)> = sections.iter().map(|(p, r)| (*p, r.outer.segs.clone())).collect();
    let joins: Vec<Vec<bool>> = chains.iter().map(|(_, c)| vec![true; c.len()]).collect();
    assert_eq!(crate::loft_sheet_with_rails_joined(&chains, &joins, &[], crate::RailFit::Scale).unwrap().face_count(), 1);
}

/// T-4813's first section: a closed fit point spline of 8 points, a blob with one dent.
const BLOB: [[f64; 2]; 8] =
    [[178.0, 89.0], [178.0, -5.0], [324.0, -18.0], [404.0, 53.0], [328.0, 62.0], [363.0, 137.0], [280.0, 160.0], [188.0, 118.0]];

/// T-4813's second section: a closed fit point spline of 25 points, folded deeply in and out.
const FOLDED: [[f64; 2]; 25] = [
    [244.0, 236.0],
    [172.0, 168.0],
    [230.0, 76.0],
    [186.0, 14.0],
    [156.0, -44.0],
    [264.0, -112.0],
    [426.0, -62.0],
    [464.0, 28.0],
    [394.0, 44.0],
    [354.0, 28.0],
    [324.0, 44.0],
    [390.0, 72.0],
    [438.0, 96.0],
    [468.0, 158.0],
    [426.0, 214.0],
    [386.0, 206.0],
    [386.0, 164.0],
    [364.0, 108.0],
    [332.0, 108.0],
    [326.0, 172.0],
    [356.0, 226.0],
    [356.0, 274.0],
    [294.0, 258.0],
    [264.0, 244.0],
    [250.0, 232.0],
];

/// A closed fit point spline through `points` on the plane z = `z` (x and y its axes), as a
/// region.
fn xy_spline_section(z: f64, points: &[[f64; 2]]) -> (Plane, Region2) {
    let pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
    (plane, region(Loop2 { segs: crate::loft_rails_tests::fit_cubics(&pts, true) }))
}

/// How many times the closed polygon `p` crosses itself (pairs of its edges that cross properly).
fn self_crossings(p: &[Vec2]) -> usize {
    let n = p.len();
    let o = |a: Vec2, b: Vec2, c: Vec2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let mut count = 0;
    for i in 0..n {
        for j in i + 2..n {
            if (j + 1) % n == i {
                continue;
            }
            let (a, b, c, d) = (p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]);
            if o(c, d, a) * o(c, d, b) < 0.0 && o(a, b, c) * o(a, b, d) < 0.0 {
                count += 1;
            }
        }
    }
    count
}

/// T-4813: a loft from a blob (one closed fit point spline of 8 points) to an outline folded deeply
/// in and out (one of 25 points), 250 mm above it, built a side wall that passed through itself:
/// the folded section started at its point nearest the blob's start, and from there the two
/// pair points where their outlines run opposite ways (the walls' normal vanishes there and turns
/// over), so the wall's sections between 60 and 100 mm up crossed themselves. The folded section
/// now starts where the walls turn least, and they fold nowhere: every section of the side wall
/// across the loft is a simple loop (the wall is ruled, so its section at height `250 u` is the
/// wall's line `u` across, sampled at 1500 points round).
#[test]
fn a_loft_from_a_blob_to_a_folded_outline_does_not_pass_through_itself() {
    use solidcore_record::brep as rb;
    let sections = [xy_spline_section(0.0, &BLOB), xy_spline_section(250.0, &FOLDED)];
    let b = crate::loft_regions_joined(&sections, &all_joined(&sections)).unwrap();
    assert_eq!(b.face_count(), 3, "one side face and the caps");
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let side = b
        .record()
        .faces
        .iter()
        .map(|f| f.nurbs.as_deref().unwrap_or(&f.surface))
        .find(|s| !matches!(s, rb::Surface::Plane { .. } | rb::Surface::PlaneThrough { .. }))
        .unwrap();
    let rb::Surface::Spline { points, .. } = side else { panic!("a side wall that is not a spline: {side:?}") };
    assert_eq!(points.len(), 2, "the side wall is ruled from the first section to the second");
    let e = solidcore_ops::eval_surface::ExactSurface::new(side).unwrap();
    for k in 1..50 {
        let u = f64::from(k) / 50.0;
        let ring: Vec<Vec2> = (0..1500)
            .map(|j| {
                let p = e.point([u, f64::from(j) / 1500.0]).unwrap();
                Vec2::new(p.x, p.y)
            })
            .collect();
        assert_eq!(self_crossings(&ring), 0, "the side wall's section {:.1} mm up crosses itself", 250.0 * u);
    }
}

/// A circle (a closed fit point spline of 24 points, radius 100) lofted 100 mm up to an outline
/// with a slot that spirals 1¼ turns into it: going in along the slot the outline turns back by
/// 450°, which a circle's steady turn cannot follow within half a turn wherever it starts (the
/// circle's tangent would have to stay within 180° of both ends of that 450° swing), so the
/// walls fold through themselves for every pairing. The loft is refused, saying so.
#[test]
fn a_loft_whose_walls_fold_for_every_start_is_refused() {
    let circle: Vec<[f64; 2]> = (0..24).map(|k| f64::from(k) * TAU / 24.0).map(|a| [100.0 * a.det_cos(), 100.0 * a.det_sin()]).collect();
    // The outline: an arc from 40° to 320°, then into the slot along its outer wall and back out
    // along its inner one, 7 mm either side of a centre line from radius 80 at 0° to radius 25
    // at -450°.
    let mut spiral: Vec<[f64; 2]> = (4..=32).map(|k| f64::from(k * 10).to_radians()).map(|a| [100.0 * a.det_cos(), 100.0 * a.det_sin()]).collect();
    let wall = |s: f64, side: f64| {
        let (r, a) = (80.0 - 55.0 * s + side, (360.0 - 450.0 * s).to_radians());
        [r * a.det_cos(), r * a.det_sin()]
    };
    spiral.extend((0..=46).map(|i| wall(f64::from(i) / 46.0, 7.0)));
    spiral.extend((0..=46).rev().map(|i| wall(f64::from(i) / 46.0, -7.0)));
    let sections = [xy_spline_section(0.0, &circle), xy_spline_section(100.0, &spiral)];
    let e = crate::loft_regions_joined(&sections, &all_joined(&sections)).unwrap_err().to_string();
    assert!(e.contains("would fold through themselves between sections 1 and 2"), "{e}");
}

/// A square against a closed spline ellipse: the square's corners cut the ellipse's one run where
/// they land on it (at their share of its length from the paired starts), and the loft has an
/// edge at each corner and nowhere else: four side faces and the caps.
#[test]
fn a_smooth_closed_section_against_a_square_has_edges_at_the_corners_only() {
    let square = Loop2::polygon(&[Vec2::new(-15.0, 5.0), Vec2::new(15.0, 5.0), Vec2::new(15.0, 35.0), Vec2::new(-15.0, 35.0)]);
    let plane = Plane { origin: Vec3::new(-30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    // Either way round: a smooth section first is started where the square's corner puts it.
    let mut volumes = Vec::new();
    let square = (plane, region(square));
    let oval = spline_section(30.0, &OVAL, 3);
    for (sections, joins) in [
        ([square.clone(), oval.clone()], [vec![false; 4], vec![true; 12]].concat()),
        (
            [
                (Plane { origin: Vec3::new(-30.0, 0.0, 0.0), ..oval.0 }, oval.1.clone()),
                (Plane { origin: Vec3::new(30.0, 0.0, 0.0), ..square.0 }, square.1.clone()),
            ],
            [vec![true; 12], vec![false; 4]].concat(),
        ),
    ] {
        let b = crate::loft_regions_joined(&sections, &joins).unwrap();
        assert_eq!(b.face_count(), 6, "four sides and the caps");
        assert!(b.validity().is_empty(), "{:?}", b.validity());
        volumes.push(volume(&b));
    }
    // The two are mirror images in x = 0, the oval started at the square's corner either way.
    close(volumes[0], volumes[1], 1e-9, "the mirrored loft's volume");
}

/// A circle drawn as a closed fit point spline, an ellipse (four rational quarters of one
/// drawn curve) and an ellipse-like closed spline: the ellipse's quarters meet C1 in space but
/// their weights change at different rates either side of each joint, so its run's homogeneous
/// form, which the skin blends, has a kink there and the side creased between the sections. Its
/// weights are made stationary at each joint: one side face, no crease.
#[test]
fn a_loft_through_a_spline_an_ellipse_and_a_spline_is_one_smooth_face() {
    let quarter = |a: Vec2, apex: Vec2, b: Vec2| Seg2::Conic { a, apex, b, w: std::f64::consts::FRAC_1_SQRT_2 };
    let (rx, ry, c) = (18.0, 14.0, Vec2::new(0.0, 20.0));
    let p = |x: f64, y: f64| c + Vec2::new(x, y);
    let ellipse = Loop2 {
        segs: vec![
            quarter(p(0.0, -ry), p(rx, -ry), p(rx, 0.0)),
            quarter(p(rx, 0.0), p(rx, ry), p(0.0, ry)),
            quarter(p(0.0, ry), p(-rx, ry), p(-rx, 0.0)),
            quarter(p(-rx, 0.0), p(-rx, -ry), p(0.0, -ry)),
        ],
    };
    let mid = (Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z }, region(ellipse));
    let sections = [spline_section(-30.0, &ROUND, 0), mid, spline_section(30.0, &OVAL, 0)];
    let b = crate::loft_regions_joined(&sections, &all_joined(&sections)).unwrap();
    assert_eq!(b.face_count(), 3, "one side face and the caps");
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    // Its seam included.
    let crease = crate::loft_rails_tests::knot_crease(&b);
    assert!(crease < 1e-3, "the side creases by {crease}°");
    // Each section is still its own curve: the side wall passes through its points (the caps,
    // which hold the end sections, left out).
    for (plane, r) in &sections {
        for seg in &r.outer.segs {
            for j in 0..=8 {
                let p = plane.to_world(seg.point_at(f64::from(j) / 8.0));
                let d = crate::loft_rails_tests::off_walls(&b, p);
                assert!(d < 1e-6, "{d} mm off at {p:?}");
            }
        }
    }
}

/// A strip 0.17 wide between two curves of two half circles each: radius 1.25 about the origin
/// then 1.14 about (0, -0.11) outside, 1.08 and 0.97 inside, closed by two short lines on
/// x = 0, from z = -12 to z = 12.
fn spiral_strip() -> Body {
    let outer = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 1.25, start: FRAC_PI_2, sweep: PI },
            Seg2::Arc { center: Vec2::new(0.0, -0.11), radius: 1.14, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(0.0, 1.03), b: Vec2::new(0.0, 0.86) },
            Seg2::Arc { center: Vec2::new(0.0, -0.11), radius: 0.97, start: FRAC_PI_2, sweep: -PI },
            Seg2::Arc { center: Vec2::ZERO, radius: 1.08, start: -FRAC_PI_2, sweep: -PI },
            Seg2::Line { a: Vec2::new(0.0, 1.08), b: Vec2::new(0.0, 1.25) },
        ],
    };
    crate::extrude(&Plane::XY, &[region(outer)], -12.0, 12.0).unwrap().pop().unwrap()
}

/// A triangle at the strip's top outer corner, in the plane x = 0 (`leg` in from the outer
/// curve, 0.7 down from the top), swept along the strip's outer curve at z = 12, drawn as its
/// two half circles or as `arcs` equal arcs of each. The path comes back onto x = 0 heading the
/// way it set out, 0.22 nearer the origin than it started: the end section lies in the start
/// section's plane. With a leg of 0.3 they share the triangle between y = 0.95 and y = 1.03;
/// with a leg of 0.2 they lie 0.02 apart.
fn corner_swept_round_the_strip(arcs: u32, leg: f64) -> Result<Body, crate::KernelError> {
    let tri = region(Loop2::polygon(&[Vec2::new(-12.0, 1.25), Vec2::new(-12.0, 1.25 - leg), Vec2::new(-11.3, 1.25)]));
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 0.0, -1.0), y: Vec3::Y };
    let turn = PI / f64::from(arcs);
    let half = |from: Vec3, center: Vec3| {
        (0..arcs).map(move |i| crate::PathSeg::Arc {
            a: crate::build::rotate_about(from, center, Vec3::Z, turn * f64::from(i)),
            center,
            axis: Vec3::Z,
            angle: turn,
        })
    };
    let path: Vec<crate::PathSeg> =
        half(Vec3::new(0.0, 1.25, 12.0), Vec3::new(0.0, 0.0, 12.0)).chain(half(Vec3::new(0.0, -1.25, 12.0), Vec3::new(0.0, -0.11, 12.0))).collect();
    smlib_sweeps::sweep(&plane, &pieces_of(&tri), &path, false)
}

#[test]
fn a_sweep_ending_back_to_back_on_its_start_bounds_one_solid() {
    // Swept in one piece, the two caps lay on x = 0 facing opposite ways and both covered the
    // triangle they share, though the solid goes on through it: two faces bounding nothing
    // (#24777). With each half circle of the path in two arcs the sweep failed outright (status
    // 1005). The solid's boundary has each cap less that triangle.
    // Pappus about each arc's centre: the triangle's area times half a turn at its centroid, a
    // third of the short leg in from the path.
    let section = 0.5 * 0.3 * 0.7;
    let volume = PI * section * ((1.25 - 0.1) + (1.14 - 0.1));
    // Round an arc of radius r, half a turn each: the flat ring under the short leg, the
    // cylinder under the long one, the cone under the slant (at its middle radius).
    let slant = (0.3f64 * 0.3 + 0.7 * 0.7).sqrt();
    let walls = |r: f64| PI * (0.5 * (r * r - (r - 0.3) * (r - 0.3)) + r * 0.7 + (r - 0.15) * slant);
    // The caps share what of the start triangle lies within 0.3 - 0.22 of its inner corner.
    let shared = 0.5 * 0.08 * (0.08 * 0.7 / 0.3);
    let area = walls(1.25) + walls(1.14) + 2.0 * (section - shared);
    for arcs in [1, 2] {
        let b = corner_swept_round_the_strip(arcs, 0.3).unwrap();
        assert_eq!(crate::validation::failing_check(&b).unwrap(), crate::validation::Checked::Passed, "{arcs}");
        let m = crate::measure_mass(&b).unwrap();
        close(m.volume, volume, 1e-7, "volume");
        close(m.area, area, 1e-7, "area");
        let o = origins(&b);
        assert!(o.contains(&cap(false)) && o.contains(&cap(true)), "what is left of each cap is named: {o:?}");
    }
}

#[test]
fn a_sweep_whose_ends_lie_apart_in_one_plane_is_swept_in_one_piece() {
    // The same path with the triangle 0.2 across: the ends lie in one plane 0.02 apart and
    // share nothing, so nothing is joined and each wall keeps its two faces, one along each
    // half circle: six walls and two caps.
    let b = corner_swept_round_the_strip(1, 0.2).unwrap();
    assert_eq!(b.face_count(), 8);
    assert_eq!(crate::validation::failing_check(&b).unwrap(), crate::validation::Checked::Passed);
    // Pappus: the triangle's centroid lies a third of the leg in from the path.
    let m = crate::measure_mass(&b).unwrap();
    close(m.volume, PI * (0.5 * 0.2 * 0.7) * ((1.25 - 0.2 / 3.0) + (1.14 - 0.2 / 3.0)), 1e-7, "volume");
}

#[test]
fn a_cut_swept_back_onto_its_start_cuts_the_whole_curve() {
    // #24777: the cut failed in the boolean ("relating the operands' entities failed"), which
    // found two edges of the tool on the strip's edge from (0, 1.03, 12) to (0, 0.95, 12): one
    // of each cap.
    // The strip: 24 high over the area between its curves. Round each arc of outer radius r the
    // cut takes what of the triangle lies in the strip's 0.17: at radius x, 0.7 (x - (r - 0.3)) / 0.3
    // deep, so (Pappus, half a turn) pi times the integral of x times that depth from r - 0.17 to r.
    let whole = 24.0 * FRAC_PI_2 * ((1.25 * 1.25 - 1.08 * 1.08) + (1.14 * 1.14 - 0.97 * 0.97));
    let taken = |r: f64| {
        let (a, c) = (r - 0.17, r - 0.3);
        PI * 0.7 / 0.3 * ((r.det_powi(3) - a.det_powi(3)) / 3.0 - c * (r * r - a * a) / 2.0)
    };
    let want = whole - taken(1.25) - taken(1.14);
    assert!((want - 27.854492662).abs() < 1e-8, "the closed form of the issue: {want}");
    let strip = spiral_strip();
    for arcs in [1, 2] {
        let cut = crate::boolean(&strip, &corner_swept_round_the_strip(arcs, 0.3).unwrap(), crate::BoolOp::Cut).unwrap().unwrap();
        assert_eq!(crate::validation::failing_check(&cut).unwrap(), crate::validation::Checked::Passed, "{arcs}");
        close(crate::measure_mass(&cut).unwrap().volume, want, 1e-7, "the strip less the swept corner");
    }
}

/// A sweep of a profile whose top is one curve held as three Bézier spans (a line closing it)
/// along a straight path: with whole sides one wall over the spans, named by all three, as the
/// extrusion's (a wall per span without); the same volume either way.
#[test]
fn a_sweep_with_whole_sides_makes_one_wall_over_the_spans_of_one_curve() {
    let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(8.0, 12.0), p2: Vec2::new(22.0, 12.0), p3: Vec2::new(30.0, 0.0) };
    let (first, rest) = cubic.split_at(1.0 / 3.0);
    let (second, third) = rest.split_at(0.5);
    let r = region(Loop2 { segs: vec![first, second, third, Seg2::Line { a: Vec2::new(30.0, 0.0), b: Vec2::new(0.0, 0.0) }] });
    let path = [crate::PathSeg::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(0.0, 0.0, 20.0) }];
    let ctl = crate::SweepOptions::default();
    let apart = crate::build::sweep_with(&Plane::XY, &r, &path, &ctl).unwrap();
    let whole = crate::build::sweep_whole_sides(&Plane::XY, &r, &path, &ctl, &|_, _| true).unwrap();
    assert_eq!((apart.face_count(), whole.face_count()), (3 + 1 + 2, 1 + 1 + 2));
    assert_eq!(whole.validity(), Vec::<String>::new());
    close(volume(&whole), volume(&apart), 1e-6, "the same solid");
    let walls: Vec<Vec<usize>> = whole
        .history()
        .unwrap()
        .faces
        .iter()
        .map(|f| f.origins.iter().filter_map(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect::<Vec<_>>())
        .filter(|w| !w.is_empty())
        .collect();
    assert!(walls.iter().any(|w| w.len() == 3), "one wall named by the three spans: {walls:?}");
}

/// An `a` x `b` rectangle with corners of radius `r`, centred on the origin.
fn rounded_rectangle(a: f64, b: f64, r: f64) -> Loop2 {
    let (x, y) = (a / 2.0, b / 2.0);
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let arc = |cx: f64, cy: f64, start: f64| Seg2::Arc { center: Vec2::new(cx, cy), radius: r, start, sweep: PI / 2.0 };
    Loop2 {
        segs: vec![
            line([-x + r, -y], [x - r, -y]),
            arc(x - r, -y + r, -PI / 2.0),
            line([x, -y + r], [x, y - r]),
            arc(x - r, y - r, 0.0),
            line([x - r, y], [-x + r, y]),
            arc(-x + r, y - r, PI / 2.0),
            line([-x, y - r], [-x, -y + r]),
            arc(-x + r, -y + r, PI),
        ],
    }
}

/// The kinds of a body's face surfaces, sorted ("plane", "cone", ...).
fn surface_kinds(b: &Body) -> Vec<String> {
    let mut k: Vec<String> = b
        .record()
        .faces
        .iter()
        .map(|f| serde_json::to_value(&f.surface).ok().and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_owned)).unwrap_or_default())
        .collect();
    k.sort();
    k
}

/// A rounded rectangle drafted 2 deg on a sketch plane a hair off XY, as a plane fitted to a
/// scan is: its walls are the planes and cones they are on XY, it measures the same, and it
/// shells. SMLib's draft extrusion fitted B-splines to the walls of a profile not square to z:
/// 1e-6 to 1e-5 rad off, the shell's trims stalled (SMLib's check refused it), and from 1e-4 rad
/// the extrusion itself failed the check (vertex gaps of 8.4e-5 against 2e-5).
#[test]
fn a_drafted_rounded_rectangle_a_hair_off_xy_has_cone_corners_and_shells() {
    let r = region(rounded_rectangle(80.0, 60.0, 6.0));
    let taper = -2f64.to_radians();
    let corner = crate::DraftCorner::PreserveCurvature;
    let xy = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
    let square = crate::extrude_tapered(&xy, &r, 30.0, 1.0, taper, corner).unwrap();
    let kinds = surface_kinds(&square);
    assert_eq!(kinds.iter().filter(|k| *k == "cone").count(), 4, "{kinds:?}");
    let shelled = volume(&crate::shell(&square, &[Vec3::ZERO], 2.0).unwrap());
    for eps in [1e-6, 1e-5, 1e-4, 1e-2] {
        // Turned eps about x and moved off the origin.
        let (c, s) = (eps.det_cos(), eps.det_sin());
        let plane = Plane { origin: Vec3::new(5.0, -3.0, 2.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, c, s) };
        let b = crate::extrude_tapered(&plane, &r, 30.0, 1.0, taper, corner).unwrap();
        assert_eq!(surface_kinds(&b), kinds, "eps {eps}");
        close(volume(&b), volume(&square), 1e-9, "drafted housing");
        // Standing on the sketch plane, 30 up its normal, within the 40 x 30 of the profile.
        let n = plane.x.cross(plane.y);
        for v in &b.record().vertices {
            let d = Vec3::new(v.point[0], v.point[1], v.point[2]) - plane.origin;
            let (along, x, y) = (d.dot(n), d.dot(plane.x), d.dot(plane.y));
            assert!((-1e-6..=30.0 + 1e-6).contains(&along) && x.abs() <= 40.0 + 1e-6 && y.abs() <= 30.0 + 1e-6, "eps {eps}: {v:?}");
        }
        close(volume(&crate::shell(&b, &[Vec3::new(5.0, -3.0, 2.0)], 2.0).unwrap()), shelled, 1e-6, "shelled housing");
    }
    // With a straight foot, and with a hole drafted the other way, on a plane 1e-5 off XY.
    let plane = Plane { origin: Vec3::ZERO, x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1e-5.det_cos(), 1e-5.det_sin()) };
    let footed = crate::extrude_tapered_between(&plane, &r, 0.0, 30.0, 4.0, 1.0, taper, corner).unwrap();
    let footed_xy = crate::extrude_tapered_between(&xy, &r, 0.0, 30.0, 4.0, 1.0, taper, corner).unwrap();
    assert_eq!(surface_kinds(&footed), surface_kinds(&footed_xy));
    close(volume(&footed), volume(&footed_xy), 1e-9, "footed housing");
    let holed = Region2 { outer: rounded_rectangle(80.0, 60.0, 6.0), holes: vec![Loop2::circle(Vec2::ZERO, 8.0)] };
    let b = crate::extrude_tapered(&plane, &holed, 30.0, 1.0, taper, corner).unwrap();
    let b_xy = crate::extrude_tapered(&xy, &holed, 30.0, 1.0, taper, corner).unwrap();
    assert_eq!(surface_kinds(&b), surface_kinds(&b_xy));
    close(volume(&b), volume(&b_xy), 1e-9, "holed housing");
}

/// #43932: a path whose start lies in the profile's plane may still cross that plane nearer the
/// profile (on the leg listed last, on a longer leg extending past the profile, or on the middle
/// leg of a three-leg S-path). `at_path_start` must carry the profile back from the nearest
/// crossing (including segment endpoints within tolerance even without a sign change), and leave
/// `plane` unchanged when `start` itself is nearest.
#[test]
fn a_sweep_whose_path_starts_in_the_profile_plane_starts_at_the_nearest_crossing() {
    let disc = region(Loop2::circle(Vec2::ZERO, 6.0));
    let pieces = pieces_of(&disc);
    let area = PI * 36.0;
    let profile_plane = |y: f64| Plane { origin: Vec3::new(65.0, y, 0.0), x: Vec3::Y, y: Vec3::Z };
    let u_path = |x_first: f64, x_last: f64| {
        vec![
            crate::PathSeg::Line { a: Vec3::new(x_first, 20.0, 0.0), b: Vec3::new(50.0, 20.0, 0.0) },
            crate::PathSeg::Arc { a: Vec3::new(50.0, 20.0, 0.0), center: Vec3::new(50.0, 0.0, 0.0), axis: Vec3::Z, angle: PI },
            crate::PathSeg::Line { a: Vec3::new(50.0, -20.0, 0.0), b: Vec3::new(x_last, -20.0, 0.0) },
        ]
    };
    let rev_path = |path: &[crate::PathSeg]| path.iter().rev().map(crate::PathSeg::reversed).collect::<Vec<_>>();

    // Equal-leg U (both ends at x = 65), checked from either leg and in either path order.
    let eq_u = u_path(65.0, 65.0);
    let eq_vol = area * (30.0 + 20.0 * PI);
    for (label, path, y) in [
        ("equal U, profile on first leg", eq_u.clone(), 20.0),
        ("equal U, profile on last leg", eq_u.clone(), -20.0),
        ("reversed equal U, profile on last leg", rev_path(&eq_u), 20.0),
        ("reversed equal U, profile on first leg", rev_path(&eq_u), -20.0),
    ] {
        let b = smlib_sweeps::sweep(&profile_plane(y), &pieces, &path, false).unwrap();
        let m = crate::measure(&b).unwrap();
        close(m.volume, eq_vol, 1e-3, label);
        assert!((m.bbox.min.x - 24.0).abs() < 0.05 && (m.bbox.max.x - 65.0).abs() < 0.05, "{label}: x bounds {:?}", m.bbox);
    }

    // Profile at start stays bit-for-bit unchanged (no round-trip through carried_through).
    let start_plane = profile_plane(20.0);
    let kept = smlib_sweeps::at_path_start(&start_plane, pieces.iter().map(|p| &p.seg), &eq_u, false).unwrap();
    assert_eq!(kept, start_plane);

    // Second leg extended to x = 80 and x = 250; profile stays at x = 65 on that leg.
    for x_last in [80.0, 250.0] {
        let path = u_path(65.0, x_last);
        let want = area * (15.0 + 20.0 * PI + (x_last - 50.0));
        for (label, p) in [("forward", path.clone()), ("reversed", rev_path(&path))] {
            let b = smlib_sweeps::sweep(&profile_plane(-20.0), &pieces, &p, false).unwrap();
            let m = crate::measure(&b).unwrap();
            close(m.volume, want, 1e-3, &format!("x={x_last} {label}"));
            assert!((m.bbox.min.x - 24.0).abs() < 0.05 && (m.bbox.max.x - x_last).abs() < 0.05, "x={x_last} {label}: {:?}", m.bbox);
        }
    }

    // Endpoint slightly short of x = 65 within tolerance (no sign change on leg 2).
    let rounded_u = u_path(65.0 + 1e-12, 65.0 - 1e-12);
    let b = smlib_sweeps::sweep(&profile_plane(-20.0), &pieces, &rounded_u, false).unwrap();
    let m = crate::measure(&b).unwrap();
    close(m.volume, eq_vol, 1e-3, "rounded endpoint U");
    assert!((m.bbox.min.x - 24.0).abs() < 0.05 && (m.bbox.max.x - 65.0).abs() < 0.05, "rounded endpoint U: {:?}", m.bbox);

    // Three legs at y = 60, 20 and -20 with both ends at x = 65; profile on the middle leg.
    let s_path = [
        crate::PathSeg::Line { a: Vec3::new(65.0, 60.0, 0.0), b: Vec3::new(50.0, 60.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(50.0, 60.0, 0.0), center: Vec3::new(50.0, 40.0, 0.0), axis: Vec3::Z, angle: PI },
        crate::PathSeg::Line { a: Vec3::new(50.0, 20.0, 0.0), b: Vec3::new(80.0, 20.0, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(80.0, 20.0, 0.0), center: Vec3::new(80.0, 0.0, 0.0), axis: -Vec3::Z, angle: PI },
        crate::PathSeg::Line { a: Vec3::new(80.0, -20.0, 0.0), b: Vec3::new(65.0, -20.0, 0.0) },
    ];
    let b = smlib_sweeps::sweep(&profile_plane(20.0), &pieces, &s_path, false).unwrap();
    let m = crate::measure(&b).unwrap();
    close(m.volume, 2.0 * eq_vol, 1e-3, "three-leg path, profile on middle leg");
    assert!((m.bbox.min.x - 24.0).abs() < 0.05 && (m.bbox.max.x - 106.0).abs() < 0.05, "three-leg path: {:?}", m.bbox);

    // Controlled sweep (parallel/twist caller) on equal-leg U with profile on the last leg.
    let ctl = crate::SweepOptions::default();
    let b = smlib_sweeps::sweep_controlled(&profile_plane(-20.0), &numbered(&disc), &eq_u, &ctl).unwrap();
    let m = crate::measure(&b).unwrap();
    close(m.volume, eq_vol, 1e-3, "controlled sweep, profile on last leg");
    assert!((m.bbox.min.x - 24.0).abs() < 0.05 && (m.bbox.max.x - 65.0).abs() < 0.05, "controlled sweep: {:?}", m.bbox);

    // Surface sweep on equal-leg U with profile on the last leg (area matches by chance; check X bounds).
    let chains = vec![disc.outer.segs.clone()];
    let sheet = crate::surfaces::sweep_sheet_with(&profile_plane(-20.0), &chains, &eq_u, &ctl).unwrap();
    let sm = crate::measure(&sheet).unwrap();
    close(sm.area, TAU * 6.0 * (30.0 + 20.0 * PI), 1e-3, "surface sweep area");
    assert!((sm.bbox.min.x - 24.0).abs() < 0.05 && (sm.bbox.max.x - 65.0).abs() < 0.05, "surface sweep: {:?}", sm.bbox);

    // An endpoint within tolerance of the profile plane must not skip a sign-changing crossing
    // inside the last sample interval (100 mm arc crosses at y ≈ -3.9989 and ends at y ≈ +3.9989).
    let small_disc = region(Loop2::circle(Vec2::ZERO, 0.1));
    let small_pieces = pieces_of(&small_disc);
    let arc_start = Vec3::new(-100.0, 0.0, 0.0);
    let near_end_arc = [crate::PathSeg::Arc { a: arc_start, center: Vec3::ZERO, axis: Vec3::Z, angle: PI + 0.04 - 1e-8 }];
    let near_plane = Plane { origin: Vec3::new(100.0 * 0.04_f64.det_cos(), -100.0 * 0.04_f64.det_sin(), 0.0), x: Vec3::Y, y: Vec3::Z };
    let moved = smlib_sweeps::at_path_start(&near_plane, small_pieces.iter().map(|p| &p.seg), &near_end_arc, true).unwrap();
    assert!(moved.origin.dist(arc_start) < 1e-3, "expected crossing at y ≈ -3.9989 (moved origin {arc_start:?}), got {:?}", moved.origin);

    // A path leaving its start along the profile's plane keeps the profile's plane unchanged even
    // when a later joint in the same plane is nearer the profile (l1.start is ~9.68 mm away,
    // a1.start is ~4.91 mm away).
    let in_plane_disc = region(Loop2::circle(Vec2::ZERO, 2.464));
    let in_plane_pieces = pieces_of(&in_plane_disc);
    let in_plane_profile = Plane { origin: Vec3::new(0.0, 9.699, 7.309), x: Vec3::Y, y: Vec3::Z };
    let in_plane_start_path = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 10.647, 0.0) },
        crate::PathSeg::Arc { a: Vec3::new(0.0, 10.647, 0.0), center: Vec3::new(39.578, 10.647, 0.0), axis: -Vec3::Z, angle: FRAC_PI_2 },
        crate::PathSeg::Line { a: Vec3::new(39.578, 50.225, 0.0), b: Vec3::new(53.835, 50.225, 0.0) },
    ];
    let kept_in_plane = smlib_sweeps::at_path_start(&in_plane_profile, in_plane_pieces.iter().map(|p| &p.seg), &in_plane_start_path, false).unwrap();
    assert_eq!(kept_in_plane, in_plane_profile);
}

//! The member and gusset tests that came with them from the kernel's prism tests.

use solidcraft_kernel::Solidcore;
use solidcraft_kernel_api::{Affine, Loop2, Seg2, Vec2};

/// The closed polygon through `pts` (the kernel prism tests' helper, which their other tests keep).
fn polygon(pts: &[Vec2]) -> Loop2 {
    Loop2 { segs: pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect() }
}

/// The kernel's signed area of `region` (outer and holes), as the kernel's prism tests read it.
fn region_area(region: &solidcraft_kernel_api::Region2) -> f64 {
    region.loops().map(|lp| Solidcore.loop_signed_area(lp).unwrap().value).sum()
}

/// Straight members (`member`): closed forms for the middle line, the extrusion range, trims to
/// planes and butt joints, and the refusals.
mod member {
    use std::f64::consts::FRAC_1_SQRT_2;

    use crate::prism_member::{End, Member, Refusal, Side, axis, butt, extent, gap_moves, run_on, to_line, to_plane, to_point};
    use crate::vec::{Frame, Point3, Vec2, Vec3};
    use solidcraft_kernel::Solidcore;

    fn frame(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Frame {
        Frame { origin: o, x_axis: x, y_axis: y }
    }

    /// The plane through `o` with unit normal `n`: its x the unit vector square to `n` in the
    /// plane of `n` and world y, or world x when `n` is along y; y = n × x.
    fn plane(o: [f64; 3], n: [f64; 3]) -> Frame {
        let n = Vec3::new(n[0], n[1], n[2]);
        let up = if n.y.abs() > 0.9 { Vec3::new(1.0, 0.0, 0.0) } else { Vec3::new(0.0, 1.0, 0.0) };
        let x = (up - n * up.dot(n)).unitize().unwrap();
        let y = n.cross(x);
        frame(o, [x.x, x.y, x.z], [y.x, y.y, y.z])
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// A `w` × `w` bar centred on the line from `a` to `b` along +x, its section in y and z.
    fn bar_along_x(a: f64, b: f64, w: f64) -> Member {
        let h = w / 2.0;
        Member::along(
            frame([a, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            Point3::new(a, 0.0, 0.0),
            Point3::new(b, 0.0, 0.0),
            Vec2::new(-h, -h),
            Vec2::new(h, h),
        )
        .unwrap()
    }

    #[test]
    fn a_line_without_length_or_a_section_without_area_is_degenerate() {
        let f = frame([0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let p = Point3::new(0.0, 0.0, 0.0);
        let r = Member::along(f.clone(), p, p, Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0));
        assert_eq!(r.unwrap_err(), Refusal::Degenerate);
        let r = Member::along(f, p, Point3::new(1.0, 0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, -1.0));
        assert_eq!(r.unwrap_err(), Refusal::Degenerate);
    }

    #[test]
    fn a_members_own_fields_make_it_again_and_others_are_degenerate() {
        let m = bar_along_x(-20.0, 80.0, 45.0);
        let again = Member::from_parts(m.frame.clone(), m.dir, m.length, m.lo, m.hi);
        assert_eq!(again, Ok(m.clone()));
        let frame_of = |x: [f64; 3], y: [f64; 3]| frame([-20.0, 0.0, 0.0], x, y);
        let parts = |dir: Vec3, length: f64, lo: Vec2| Member::from_parts(m.frame.clone(), dir, length, lo, m.hi);
        assert_eq!(parts(m.dir * 2.0, m.length, m.lo), Err(Refusal::Degenerate));
        let nan = Vec3::new(f64::NAN, 0.0, 0.0);
        assert_eq!(parts(nan, m.length, m.lo), Err(Refusal::Degenerate));
        assert_eq!(parts(m.dir, 0.0, m.lo), Err(Refusal::Degenerate));
        assert_eq!(parts(m.dir, f64::NAN, m.lo), Err(Refusal::Degenerate));
        assert_eq!(parts(m.dir, m.length, Vec2::new(30.0, 0.0)), Err(Refusal::Degenerate));
        assert_eq!(parts(m.dir, f64::INFINITY, m.lo), Err(Refusal::Degenerate));
        let far = Vec2::new(f64::NEG_INFINITY, m.lo.y);
        assert_eq!(parts(m.dir, m.length, far), Err(Refusal::Degenerate));
        let mut frame = m.frame.clone();
        frame.origin[1] = f64::NAN;
        let r = Member::from_parts(frame, m.dir, m.length, m.lo, m.hi);
        assert_eq!(r, Err(Refusal::Degenerate));
        // a collapsed or skew section frame is refused, by along as by from_parts
        let mut flat = m.frame.clone();
        flat.x_axis = [0.0; 3];
        flat.y_axis = [0.0; 3];
        let r = Member::from_parts(flat.clone(), m.dir, m.length, m.lo, m.hi);
        assert_eq!(r, Err(Refusal::Degenerate));
        let (a, b) = (Point3::new(-20.0, 0.0, 0.0), Point3::new(80.0, 0.0, 0.0));
        let r = Member::along(flat, a, b, m.lo, m.hi);
        assert_eq!(r.unwrap_err(), Refusal::Degenerate);
        let skew = frame_of([0.0, 1.0, 0.0], [0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2]);
        let r = Member::along(skew, a, b, m.lo, m.hi);
        assert_eq!(r.unwrap_err(), Refusal::Degenerate);
        let open = Vec2::new(f64::INFINITY, m.hi.y);
        let r = Member::along(m.frame.clone(), a, b, m.lo, open);
        assert_eq!(r.unwrap_err(), Refusal::Degenerate);
    }

    /// The plane x + z = 150 cuts a 10 × 10 bar along x: its middle line at 150, its corners at
    /// 145 and 155, so the section runs past 155 by the slant and 1 more before the cut.
    #[test]
    fn a_slanted_end_crosses_the_middle_line_where_the_plane_does() {
        let m = bar_along_x(0.0, 100.0, 10.0);
        let ends = [None, Some(plane([150.0, 0.0, 0.0], [FRAC_1_SQRT_2, 0.0, FRAC_1_SQRT_2]))];
        let a = axis(&Solidcore, &m, &ends).unwrap();
        assert!(near(a.t0, 0.0) && near(a.t1, 150.0) && near(a.length, 150.0), "{a:?}");
        let e = extent(&Solidcore, &m, &ends).unwrap();
        assert!(near(e.from, 0.0) && near(e.to, 155.0 + 10.0 + 1.0) && e.cut == [false, true], "{e:?}");
        // Square ends: the line's own ends, nothing cut.
        let e = extent(&Solidcore, &m, &[None, None]).unwrap();
        assert!(near(e.from, 0.0) && near(e.to, 100.0) && e.cut == [false, false], "{e:?}");
    }

    /// Ends x + y = 0 and x + y = 30 are parallel: every line through the 45 × 45 section keeps
    /// 30 between them, though their extents along the line overlap. Ends x + y = 0 and
    /// x − y = 30 cross inside the section.
    #[test]
    fn parallel_slanted_ends_leave_a_short_member_and_crossing_ends_are_refused() {
        let m = bar_along_x(0.0, 30.0, 45.0);
        let start = Some(plane([0.0; 3], [-FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0]));
        let parallel = [start.clone(), Some(plane([30.0, 0.0, 0.0], [FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0]))];
        let e = extent(&Solidcore, &m, &parallel).unwrap();
        assert!(e.cut == [true, true], "{e:?}");
        assert!(near(axis(&Solidcore, &m, &parallel).unwrap().length, 30.0));
        let crossing = [start, Some(plane([30.0, 0.0, 0.0], [FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0]))];
        assert_eq!(extent(&Solidcore, &m, &crossing).unwrap_err(), Refusal::EndsCross);
    }

    #[test]
    fn end_planes_facing_into_the_member_running_along_it_or_too_far_are_refused() {
        let m = bar_along_x(0.0, 100.0, 10.0);
        let into = [None, Some(plane([90.0, 0.0, 0.0], [-1.0, 0.0, 0.0]))];
        assert_eq!(extent(&Solidcore, &m, &into).unwrap_err(), Refusal::WrongWay);
        let along = [None, Some(plane([0.0, 50.0, 0.0], [0.0, 1.0, 0.0]))];
        assert_eq!(extent(&Solidcore, &m, &along).unwrap_err(), Refusal::WrongWay);
        assert_eq!(axis(&Solidcore, &m, &along).unwrap_err(), Refusal::RunsAlong);
        let far = [None, Some(plane([2e6, 0.0, 0.0], [1.0, 0.0, 0.0]))];
        assert_eq!(extent(&Solidcore, &m, &far).unwrap_err(), Refusal::TooFar);
    }

    /// A bar from 0 to 100 trimmed to x = 150 with a gap of 2: its end moves, to the plane
    /// x = 148 facing on along the line. The start, asked for, moves there instead.
    #[test]
    fn a_trim_to_a_plane_moves_the_nearer_end_short_of_it_by_the_gap() {
        let m = bar_along_x(0.0, 100.0, 10.0);
        let a = axis(&Solidcore, &m, &[None, None]).unwrap();
        let target = plane([150.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        let (which, cut) = to_plane(&Solidcore, &m, &a, End::Nearer, &target, 2.0).unwrap();
        assert_eq!(which, 1);
        assert!(near(cut.origin.x, 148.0) && near(cut.normal.dot(Vec3::new(1.0, 0.0, 0.0)), 1.0), "{cut:?}");
        let (which, cut) = to_plane(&Solidcore, &m, &a, End::Start, &target, 0.0).unwrap();
        assert_eq!(which, 0);
        assert!(near(cut.origin.x, 150.0) && near(cut.normal.dot(Vec3::new(-1.0, 0.0, 0.0)), 1.0), "{cut:?}");
        // A plane along the bar doesn't trim it.
        assert!(to_plane(&Solidcore, &m, &a, End::Nearer, &plane([0.0, 30.0, 0.0], [0.0, 1.0, 0.0]), 0.0).is_none());
    }

    /// A bar from 0 to 100 along x. A point at (150, 30, 7): its end moves to the plane square to
    /// it there, x = 150 (148 with a gap of 2). A line through (150, −50) and (250, 50) in z = 0:
    /// the plane through it nearest square to the bar has normal x less its part along the line,
    /// (1, −1, 0) / √2, so the cut crosses the bar's middle line at x = 200. A line along the bar
    /// gives no end; one with no direction is refused.
    #[test]
    fn a_trim_to_a_point_or_a_line_cuts_square_or_through_the_line() {
        let m = bar_along_x(0.0, 100.0, 10.0);
        let a = axis(&Solidcore, &m, &[None, None]).unwrap();
        let (which, cut) = to_point(&Solidcore, &m, &a, End::Nearer, Point3::new(150.0, 30.0, 7.0), 2.0).unwrap();
        assert_eq!(which, 1);
        assert!(near(cut.origin.x, 148.0) && near(cut.normal.dot(Vec3::new(1.0, 0.0, 0.0)), 1.0), "{cut:?}");
        let along = Vec3::new(1.0, 1.0, 0.0);
        let (which, cut) = to_line(&Solidcore, &m, &a, End::Nearer, Point3::new(150.0, -50.0, 0.0), along, 0.0).unwrap().unwrap();
        assert_eq!(which, 1);
        let n = Vec3::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0);
        assert!(near(cut.normal.dot(n), 1.0), "{cut:?}");
        // On the cut plane, where it crosses the middle line: (200, 0, 0).
        assert!(near((Point3::new(200.0, 0.0, 0.0) - cut.origin).dot(n), 0.0), "{cut:?}");
        assert_eq!(
            to_line(&Solidcore, &m, &a, End::Nearer, Point3::new(0.0, 30.0, 0.0), Vec3::new(2.0, 0.0, 0.0), 0.0).unwrap_err(),
            Refusal::RunsAlong
        );
        assert_eq!(
            to_line(&Solidcore, &m, &a, End::Nearer, Point3::new(0.0, 30.0, 0.0), Vec3::new(0.0, 0.0, 0.0), 0.0).unwrap_err(),
            Refusal::Degenerate
        );
    }

    /// A box's six faces (repeats among them): a move of 2 along each of the six, and for each of
    /// the twelve square corners 2 along both of its faces' normals; opposite faces pair up for
    /// none. Two faces 60° apart (a 120° corner) meet at 2 along each: 2 (a + b) / 1.5.
    #[test]
    fn gap_moves_stand_off_each_flat_face_and_fill_the_corners_between_them() {
        let axes = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]];
        let moves = gap_moves(&axes, 2.0);
        assert_eq!(moves.len(), 6 + 12, "{moves:?}");
        assert!(moves.contains(&[2.0, 0.0, 0.0]) && moves.contains(&[0.0, -2.0, 2.0]), "{moves:?}");
        assert!(!moves.contains(&[0.0, 0.0, 0.0]), "{moves:?}");
        let (s, c) = (0.75f64.sqrt(), 0.5); // 60°
        let moves = gap_moves(&[[1.0, 0.0, 0.0], [c, s, 0.0]], 2.0);
        let m = moves[2];
        assert!(near(m[0] * 1.0, 2.0) && near(m[0] * c + m[1] * s, 2.0), "{moves:?}");
        assert!(gap_moves(&[[f64::NAN, 0.0, 0.0]], 2.0).is_empty());
    }

    /// A 10 × 10 bar from 0 to 100 along x run on to a box x 200…210: its end, nearer the box,
    /// runs a section's reach (the diagonal, 10√2) past the box's far side, square; the point
    /// kept is a reach in from the start, the one the cope must leave out half a reach short of
    /// the cut. A box behind the start runs the start on, a reach before the box.
    #[test]
    fn a_run_on_goes_a_sections_reach_past_the_box() {
        let m = bar_along_x(0.0, 100.0, 10.0);
        let a = axis(&Solidcore, &m, &[None, None]).unwrap();
        let reach = 10.0 * std::f64::consts::SQRT_2;
        let lo = Point3::new(200.0, -50.0, -50.0);
        let hi = Point3::new(210.0, 50.0, 50.0);
        let r = run_on(&m, &a, End::Nearer, lo, hi, Vec2::new(0.0, 0.0));
        assert_eq!(r.which, 1);
        assert!(near(r.cut.origin.x, 210.0 + reach) && near(r.cut.normal.x, 1.0), "{r:?}");
        assert!(near(r.keep.x, reach) && near(r.past.x, 210.0 + reach * 0.5), "{r:?}");
        let r = run_on(&m, &a, End::Nearer, Point3::new(-60.0, -5.0, -5.0), Point3::new(-50.0, 5.0, 5.0), Vec2::new(0.0, 0.0));
        assert_eq!(r.which, 0);
        assert!(near(r.cut.origin.x, -60.0 - reach) && near(r.cut.normal.x, -1.0), "{r:?}");
        assert!(near(r.keep.x, 100.0 - reach), "{r:?}");
    }

    /// A 45 × 45 post along +y at x = 0 (its section's x is world −x, y up) and a rail along +x
    /// from 100: the rail's start butts against the post's side facing it, x = 22.5, which is
    /// the post's left (−x of its section). Its right faces away; a parallel rail misses.
    #[test]
    fn a_butt_joint_cuts_the_nearer_end_on_the_targets_side_facing_it() {
        let post = Member::along(
            frame([0.0, -100.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            Point3::new(0.0, -100.0, 0.0),
            Point3::new(0.0, 100.0, 0.0),
            Vec2::new(-22.5, -22.5),
            Vec2::new(22.5, 22.5),
        )
        .unwrap();
        let post_axis = axis(&Solidcore, &post, &[None, None]).unwrap();
        let rail = bar_along_x(100.0, 300.0, 45.0);
        let rail_axis = axis(&Solidcore, &rail, &[None, None]).unwrap();
        let (which, cut) = butt(&Solidcore, &rail, &rail_axis, End::Nearer, &post, &post_axis, None, 0.0).unwrap().unwrap();
        assert_eq!(which, 0);
        assert!(near(cut.origin.x, 22.5) && near(cut.normal.dot(Vec3::new(-1.0, 0.0, 0.0)), 1.0), "{cut:?}");
        let left = butt(&Solidcore, &rail, &rail_axis, End::Nearer, &post, &post_axis, Some(Side::Left), 0.0).unwrap().unwrap();
        assert_eq!(left, (which, cut));
        let away = butt(&Solidcore, &rail, &rail_axis, End::Nearer, &post, &post_axis, Some(Side::Right), 0.0);
        assert_eq!(away.unwrap_err(), Refusal::FacesAway);
        let beside = Member::along(
            frame([100.0, 200.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            Point3::new(100.0, 200.0, 0.0),
            Point3::new(300.0, 200.0, 0.0),
            Vec2::new(-22.5, -22.5),
            Vec2::new(22.5, 22.5),
        )
        .unwrap();
        let beside_axis = axis(&Solidcore, &beside, &[None, None]).unwrap();
        assert!(butt(&Solidcore, &beside, &beside_axis, End::Nearer, &post, &post_axis, None, 0.0).unwrap().is_none());
        assert!(butt(&Solidcore, &rail, &rail_axis, End::Nearer, &beside, &beside_axis, None, 0.0).unwrap().is_none());
    }
}

#[test]
/// Curved face boundaries contribute their actual area and projected extent to contact checks.
fn gusset_face_boundaries_are_measured_on_their_exact_curves() {
    use crate::gusset::{counter_clockwise, scalar_extent, seg_extent};
    use crate::vec::Vec2 as V;
    use solidcraft_kernel_api::Vec2 as P;
    let loop_signed_area = |lp: &Loop2| crate::gusset::loop_signed_area(&Solidcore, lp);
    use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};
    // A clockwise circle is turned counter-clockwise and encloses exactly pi.
    let circle = Loop2 { segs: vec![Seg2::Arc { center: P::new(2., 0.), radius: 1., start: 0., sweep: -TAU }] };
    assert!((loop_signed_area(&circle).unwrap() + PI).abs() < 1e-12);
    assert!((loop_signed_area(&counter_clockwise(&Solidcore, circle).unwrap()).unwrap() - PI).abs() < 1e-12);
    // A quarter arc reaches its extreme between its ends, not at them.
    let quarter = Seg2::Arc { center: P::new(0., 0.), radius: 1., start: -0.25 * PI, sweep: 0.5 * PI };
    let (lo, hi) = seg_extent(&quarter, V::new(1., 0.)).unwrap();
    assert!((hi - 1.).abs() < 1e-12 && (lo - FRAC_1_SQRT_2).abs() < 1e-12, "{lo} {hi}");
    // A cubic's bulge counts: (0,0)-(0,1)-(1,1)-(1,0) peaks at y = 3/4 and encloses 3/5 with its chord.
    let cubic = Seg2::Cubic { p0: P::new(0., 0.), p1: P::new(0., 1.), p2: P::new(1., 1.), p3: P::new(1., 0.) };
    let (_, top) = seg_extent(&cubic, V::new(0., 1.)).unwrap();
    assert!((top - 0.75).abs() < 1e-9, "{top}");
    let closed = Loop2 { segs: vec![cubic, Seg2::Line { a: P::new(1., 0.), b: P::new(0., 0.) }] };
    assert!((loop_signed_area(&closed).unwrap().abs() - 0.6).abs() < 1e-12);
    // An extent that can't be resolved in the halvings allowed is an error, never the hull.
    assert!(scalar_extent(vec![(0., 1.), (1., 1.), (1., 1.), (0., 1.)], 0).is_err());

    // Conics: a quarter circle as a rational quadratic (w = cos 45°) closed through the centre
    // encloses pi/4 exactly, and reaches 1 along the diagonal.
    let arc = Seg2::Conic { a: P::new(1., 0.), apex: P::new(1., 1.), b: P::new(0., 1.), w: FRAC_1_SQRT_2 };
    let sector = Loop2 { segs: vec![arc, Seg2::Line { a: P::new(0., 1.), b: P::new(0., 0.) }, Seg2::Line { a: P::new(0., 0.), b: P::new(1., 0.) }] };
    assert!((loop_signed_area(&sector).unwrap() - PI / 4.).abs() < 1e-12);
    let (_, far) = seg_extent(&arc, V::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2)).unwrap();
    assert!((far - 1.).abs() < 1e-9, "{far}");
    // A parabola (w = 1) takes 2/3 of its control triangle (the kernel's conic share, tested
    // with the kernel's profile: `conic_shares_are_the_closed_forms`).
    let parabola = Seg2::Conic { a: P::new(-1., 0.), apex: P::new(0., 2.), b: P::new(1., 0.), w: 1. };
    let cap = Loop2 { segs: vec![parabola, Seg2::Line { a: P::new(1., 0.), b: P::new(-1., 0.) }] };
    assert!((loop_signed_area(&cap).unwrap().abs() - 4. / 3.).abs() < 1e-12);
    // A weight that isn't positive is refused, not measured.
    for w in [0., -0.5, f64::NAN] {
        let bad = Seg2::Conic { a: P::new(1., 0.), apex: P::new(1., 1.), b: P::new(0., 1.), w };
        assert!(seg_extent(&bad, V::new(1., 0.)).is_err(), "{w}");
    }
}

#[test]
fn gusset_plan_keeps_the_joint_offset_contacts_and_fabrication_cuts() {
    use crate::gusset::{self, Dimensions, Face, Placement};
    use crate::vec::{Frame, Transform};
    use solidcraft_kernel_api::Region2;

    let rectangle =
        |x0, x1, y0, y1| Region2 { outer: polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]), holes: Vec::new() };
    let support = |plane: Frame, region| Face {
        source: plane.clone(),
        plane,
        regions: vec![region],
        to_source: Transform::IDENTITY,
        to_author: Transform::IDENTITY,
        tolerance: 1e-7,
    };
    // x = 0 faces +X; z = 0 faces +Z. Their joint runs along -Y.
    let a = support(Frame { origin: [0.0; 3], x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] }, rectangle(-20.0, 20.0, 0.0, 200.0));
    let b = support(Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, rectangle(0.0, 200.0, -20.0, 20.0));
    let dimensions = Dimensions { leg1: 100.0, leg2: 100.0, thickness: 6.0, relief: 0.0, clip: 0.0, offset: 5.0 };
    let plan = gusset::plan(&Solidcore, [&a, &b], dimensions, Placement::Center).unwrap();
    assert_eq!(plan.plane.origin, [0.0, -5.0, 0.0]);
    assert_eq!((plan.start, plan.end), (-3.0, 3.0));
    // A right triangle of legs 100 has area 5000; each contact is 100 x 6.
    assert!((region_area(&plan.profile) - 5000.0).abs() < 1e-9);
    for contact in &plan.contacts {
        assert!((region_area(&contact.region) - 600.0).abs() < 1e-9);
    }
    let cut = gusset::plan(&Solidcore, [&a, &b], Dimensions { relief: 10.0, clip: 10.0, ..dimensions }, Placement::Positive).unwrap();
    assert_eq!((cut.start, cut.end), (0.0, 6.0));
    // Relief removes 10*10/2. Each tip removes 10*10/(2*sqrt(2)).
    let expected_area = 5000.0 - 50.0 - 100.0 / 2.0_f64.sqrt();
    assert!((region_area(&cut.profile) - expected_area).abs() < 1e-9);
    for contact in &cut.contacts {
        assert!((region_area(&contact.region) - 480.0).abs() < 1e-9);
    }
    let negative = gusset::plan(&Solidcore, [&a, &b], dimensions, Placement::Negative).unwrap();
    assert_eq!((negative.start, negative.end), (-6.0, 0.0));
}

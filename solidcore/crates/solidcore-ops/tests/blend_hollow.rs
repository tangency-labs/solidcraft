//! Rounds that would open into a hollow behind them (SolidCraft's `rounds_into_hollow` cases:
//! #1668's thin wall, #2852's U shell), run through [`blend`] with every fix on: the kernel's
//! `NoRoomReason::BreaksThrough` refuses them as [`Error::TooLarge`] with
//! [`RoomReason::BreaksThrough`].
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers
use solidcore::math::det;

mod common;

use solidcore::boolean::api_brep::boolean_difference;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::Vec3;

use common::*;
use solidcore_ops::*;

/// The box `[lo, hi]` less the box `[cut_lo, cut_hi]`.
fn box_less_box(lo: [f64; 3], hi: [f64; 3], cut_lo: [f64; 3], cut_hi: [f64; 3]) -> Body {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    built(|k| {
        let outer = create_box(k, v(lo), hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2])?;
        let inner = create_box(
            k,
            v(cut_lo),
            cut_hi[0] - cut_lo[0],
            cut_hi[1] - cut_lo[1],
            cut_hi[2] - cut_lo[2],
        )?;
        boolean_difference(k, outer, inner)
    })
}

/// #1668: a 104 x 64 x 42 box hollowed 2 mm from the inside, open at the bottom.
fn thin_walled() -> Body {
    box_less_box(
        [-52.0, -32.0, 0.0],
        [52.0, 32.0, 42.0],
        [-50.0, -30.0, -1.0],
        [50.0, 30.0, 40.0],
    )
}

/// #2852: a 3 mm upside-down U, 60 x 20 x 50, its inside top edges rounded 15.
fn u_shell() -> Body {
    let b = box_less_box(
        [0.0, 0.0, 0.0],
        [60.0, 20.0, 50.0],
        [3.0, -1.0, -1.0],
        [57.0, 21.0, 47.0],
    );
    let inside = [
        edge_at(&b, [3.0, 10.0, 47.0]),
        edge_at(&b, [57.0, 10.0, 47.0]),
    ];
    blend(&b, Blend::Round, &inside, &[15.0], &[], Corners::Filled).unwrap();
    b
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

const QUARTER: f64 = 1.0 - std::f64::consts::FRAC_PI_4;

/// The round of `edges` at `sizes` on a copy of `b`: the copy's volume, or the refusal.
fn round(b: &Body, edges: &[usize], sizes: &[f64]) -> Result<f64> {
    let c = b.copy().unwrap();
    blend(&c, Blend::Round, edges, sizes, &[], Corners::Filled).map(|_| volume(&c))
}

/// A refusal for breaking through, its fit within 0.011 below `limit` (the kernel's fit
/// margin, 0.01, under its bound), at the middle of the edge `mid`.
fn breaks_through(r: Result<f64>, limit: f64, mid: [f64; 3]) {
    match r {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            at: Some(at),
            why: Some(RoomReason::BreaksThrough),
            ..
        }) => {
            assert!(size < limit && limit - size < 0.011, "{size} vs {limit}");
            assert!(
                at.iter().zip(mid).all(|(a, m)| (a - m).abs() < 1e-9),
                "{at:?}"
            );
        }
        other => panic!("{other:?}"),
    }
}

fn close(v: f64, want: f64) {
    assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
}

/// #1668: the outer top edge's round, centre (32 - r, 42 - r) in (y, z), uncovers the hollow's
/// corner (30, 40) at sqrt2 (r - 2) = r, r = 4 + 2 sqrt2: R7 is refused for breaking through,
/// naming a radius just under it; R5 and R6.8 build, taking (1 - pi/4) r^2 along 104 off
/// 104 64 42 - 100 60 40 = 39552. With the inside edge rounded R5 too, which adds
/// (1 - pi/4) 25 along 100.
#[test]
fn a_round_through_a_thin_wall_is_refused_as_breaking_through() {
    all_fixes();
    let wall = thin_walled();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    let limit = 4.0 + 2.0 * std::f64::consts::SQRT_2;
    breaks_through(round(&wall, &[top], &[7.0]), limit, [0.0, 32.0, 42.0]);
    for r in [5.0, 6.8] {
        close(
            round(&wall, &[top], &[r]).unwrap(),
            39552.0 - QUARTER * r * r * 104.0,
        );
    }
    close(
        round(&wall, &[top, inside], &[5.0]).unwrap(),
        39552.0 - QUARTER * 25.0 * 4.0,
    );
}

/// #2852: a 3 mm U whose inside top edges are rounded R15 (centres (18, 32), (42, 32) in
/// (x, z)): its outside rounds' arcs reach the inside rounds' at R = (18 sqrt2 - 15) /
/// (sqrt2 - 1) = 25.2426. R30 is refused for breaking through, naming a radius just under
/// it; R18 (concentric) and R25 build, each taking (1 - pi/4) R^2 along 20 at both edges
/// off 60 20 50 - 54 20 47 + 2 (1 - pi/4) 225 20.
#[test]
fn a_round_past_an_inside_round_is_refused_as_breaking_through() {
    all_fixes();
    let u = u_shell();
    let base = 60.0 * 20.0 * 50.0 - 54.0 * 20.0 * 47.0 + 2.0 * QUARTER * 225.0 * 20.0;
    close(volume(&u), base);
    let outer = [
        edge_at(&u, [0.0, 10.0, 50.0]),
        edge_at(&u, [60.0, 10.0, 50.0]),
    ];
    let s2 = std::f64::consts::SQRT_2;
    let limit = (18.0 * s2 - 15.0) / (s2 - 1.0);
    match round(&u, &outer, &[30.0]) {
        Err(Error::TooLarge {
            size,
            why: Some(RoomReason::BreaksThrough),
            ..
        }) => assert!(size < limit && limit - size < 0.011, "{size} vs {limit}"),
        other => panic!("{other:?}"),
    }
    for r in [18.0, 25.0] {
        close(
            round(&u, &outer, &[r]).unwrap(),
            base - 2.0 * QUARTER * r * r * 20.0,
        );
    }
}

/// The inside edge's concave round, made in the same fillet, fills the hollow's corner the
/// outer round runs over, so `BreaksThrough` counts it as material and both build (the rig's
/// 1668-fillet-both-sides-of-thin-wall-r7). Closed form: the outer round takes the corner
/// square less the quarter disc, (1 - pi/4) 49, along 104, and the inside round adds it
/// along 100, all of what the outer one takes inside the hollow lying in what the inside one
/// adds: 39552 - 4 (1 - pi/4) 49.
#[test]
fn an_inside_round_holds_the_wall_an_outer_round_runs_over() {
    all_fixes();
    let wall = thin_walled();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    for (sizes, want) in [
        (&[7.0, 7.0], 39_509.938_040_025_9),
        // the outer arc's closest approach to the inside round's centre (23, 33) is
        // 13.8 - 4.8 sqrt2 = 7.0118: 0.012 of wall between the two rounds, and the same
        // closed form, 39552 - (1 - pi/4) (13.8^2 104 - 49 100)
        (&[13.8, 7.0], 36_353.196_528_043),
    ] {
        let c = wall.copy().unwrap();
        blend(
            &c,
            Blend::Round,
            &[top, inside],
            sizes,
            &[],
            Corners::Filled,
        )
        .unwrap();
        close(volume(&c), want);
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "{sizes:?}");
    }
}

/// A concave round of the same fillet too small to fill what the outer round takes inside
/// the hollow is no fill: R8 outside with R1 inside is still refused for breaking through.
/// The outer arc (centre (24, 34)) runs through the hollow at 41.4 to 48.6 degrees; at 45
/// it is (29.657, 39.657), 0.929 from the inside round's centre (29, 39), inside its ball
/// and so not in what that round adds. The fit is where the outer arc's closest approach
/// to (29, 39), r - sqrt2 (r - 3), is 1: r = (3 sqrt2 - 1) / (sqrt2 - 1) = 7.828, above the
/// 6.828 of the outer round alone (the fit counts the fill).
#[test]
fn an_inside_round_too_small_to_fill_the_hollow_is_still_refused() {
    all_fixes();
    let wall = thin_walled();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    let s2 = std::f64::consts::SQRT_2;
    breaks_through(
        round(&wall, &[top, inside], &[8.0, 1.0]),
        (3.0 * s2 - 1.0) / (s2 - 1.0),
        [0.0, 32.0, 42.0],
    );
}

/// The inside round counts as a fill only where it ends alone: with the inside roof edge
/// at the end (x = 50) rounded in the same fillet, a corner patch replaces the inside round
/// at their shared vertex, so the R7 outer round is judged against the part alone and
/// refused with the fit of the outer round alone, 4 + 2 sqrt2.
#[test]
fn an_inside_round_meeting_another_round_is_no_fill() {
    all_fixes();
    let wall = thin_walled();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    let end = edge_at(&wall, [50.0, 0.0, 40.0]);
    breaks_through(
        round(&wall, &[top, inside, end], &[7.0]),
        4.0 + 2.0 * std::f64::consts::SQRT_2,
        [0.0, 32.0, 42.0],
    );
}

/// #1668's box with its hollow stepped short of the end: [-50, 48.6] as before, and
/// [48.6, 50] with the +y wall 1.5 thick (its inside face at y = 30.5).
fn stepped_hollow() -> Body {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    built(|k| {
        let outer = create_box(k, v([-52.0, -32.0, 0.0]), 104.0, 64.0, 42.0)?;
        let a = create_box(k, v([-50.0, -30.0, -1.0]), 98.6, 60.0, 41.0)?;
        let b = create_box(k, v([48.6, -30.0, -1.0]), 1.4, 60.5, 41.0)?;
        let part = boolean_difference(k, outer, a)?;
        boolean_difference(k, part, b)
    })
}

/// The inside round counts as a fill only where both ends of its edge are closed square. With
/// the hollow stepped short of its end (`stepped_hollow`), the inside corner edge (30, 40)
/// stops at x = 48.6, on a step face 0.5 wide that does not close the round's corner, and
/// the hollow runs on past it to x = 50 with its corner at (30.5, 40). There, between the
/// 32 steps (47.125 and 50.375), the outer round's arc (centre (32 - r, 42 - r)) uncovers
/// that corner at (r - 1.5)^2 + (r - 2)^2 = r^2: r = 3.5 + sqrt6 = 5.949. The outer round
/// is judged in every stretch where the section meets the part alike, so R7 (with the
/// inside round R7, or alone) is refused with that fit, not the 6.828 of the steps only.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_hollow_running_on_past_the_inside_round_is_refused() {
    all_fixes();
    let wall = stepped_hollow();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    let limit = 3.5 + 6.0_f64.sqrt();
    breaks_through(
        round(&wall, &[top, inside], &[7.0]),
        limit,
        [0.0, 32.0, 42.0],
    );
    breaks_through(round(&wall, &[top], &[7.0]), limit, [0.0, 32.0, 42.0]);
}

/// `stepped_hollow` with a blind hole r1 drilled up into its roof from the hollow, at
/// (0, 20), z 39 to 40.5: a cylinder face 5.5 from the outer round's arc, which changes no
/// section's meets.
fn stepped_hollow_with_a_blind_hole() -> Body {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    built(|k| {
        let outer = create_box(k, v([-52.0, -32.0, 0.0]), 104.0, 64.0, 42.0)?;
        let a = create_box(k, v([-50.0, -30.0, -1.0]), 98.6, 60.0, 41.0)?;
        let b = create_box(k, v([48.6, -30.0, -1.0]), 1.4, 60.5, 41.0)?;
        let hole = create_cylinder(k, v([0.0, 20.0, 39.0]), 1.0, 1.5)?;
        let part = boolean_difference(k, outer, a)?;
        let part = boolean_difference(k, part, b)?;
        boolean_difference(k, part, hole)
    })
}

/// A curved face near the band leaves its events unknown in closed form only where it
/// meets the band itself. On `stepped_hollow` the outer round R6.5 alone keeps hollow A's
/// corner (30, 40) inside its ball (6.364 from the centre (25.5, 35.5)) but uncovers hollow
/// B's (30.5, 40) (6.727), between the 32 steps; a blind hole in the roof 5.5 from the arc
/// does not change that: refused with the fit against B's corner, 3.5 + sqrt6.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_curved_face_clear_of_the_band_leaves_its_stretches_judged() {
    all_fixes();
    let limit = 3.5 + 6.0_f64.sqrt();
    for wall in [stepped_hollow(), stepped_hollow_with_a_blind_hole()] {
        let top = edge_at(&wall, [0.0, 32.0, 42.0]);
        breaks_through(round(&wall, &[top], &[6.5]), limit, [0.0, 32.0, 42.0]);
    }
}

/// #1668's box with its hollow turned 0.02 rad (as its tangent) about z: the inside corner
/// edge runs skew to the outer top edge, the wall thinning from 3 to 1 along it, and the
/// hollow's ends stay square to that edge.
#[allow(clippy::disallowed_methods)] // the test's own placement, not ops computing geometry
fn tapered_hollow() -> Body {
    use solidcore_ops::boolean::boolean;
    let hollow = make_box([-50.0, -30.0, -1.0], [100.0, 60.0, 41.0]).unwrap();
    let a = det::atan(0.02_f64);
    let (c, s) = (det::cos(a), det::sin(a));
    hollow
        .transform(&[
            [c, s, 0.0, 0.0],
            [-s, c, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    let outer = make_box([-52.0, -32.0, 0.0], [104.0, 64.0, 42.0]).unwrap();
    boolean(outer, hollow, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// An inside round counts as a fill only along the band it runs beside: on `tapered_hollow`
/// its edge is skew to the outer round's, so it is no fill and the R7 pair is refused for
/// breaking through, as the outer round alone is.
#[test]
#[allow(clippy::disallowed_methods)] // the test's own placement, not ops computing geometry
fn an_inside_round_skew_to_the_outer_one_is_no_fill() {
    all_fixes();
    let wall = tapered_hollow();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    // the turned wall y = 30 meets x = 0 at y = 30 / cos a = 30 sqrt(1 + 0.02^2)
    let inside = edge_at(&wall, [0.0, 30.0 * 1.0004_f64.sqrt(), 40.0]);
    for edges in [&[top][..], &[top, inside][..]] {
        match round(&wall, edges, &[7.0]) {
            Err(Error::TooLarge {
                why: Some(RoomReason::BreaksThrough),
                ..
            }) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// #1668's box with the hollow's +x end cut oblique, on the plane x - 0.1 y = 46 (square to
/// neither wall's corner edge).
#[allow(clippy::disallowed_methods)] // the test's own placement, not ops computing geometry
fn oblique_end() -> Body {
    use solidcore_ops::boolean::boolean;
    let hollow = make_box([-50.0, -30.0, -1.0], [110.0, 60.0, 41.0]).unwrap();
    let cut = make_box([0.0, -100.0, -10.0], [100.0, 200.0, 70.0]).unwrap();
    // turned about z so that its x = 0 face has normal (1, -0.1, 0), then moved to x = 46
    let a = det::atan(-0.1_f64);
    let (c, s) = (det::cos(a), det::sin(a));
    // (rows are the images of x, y, z and the move, as `Body::transform` reads them)
    cut.transform(&[
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [46.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let hollow = boolean(hollow, cut, BooleanOp::Subtract).unwrap().unwrap();
    let outer = make_box([-52.0, -32.0, 0.0], [104.0, 64.0, 42.0]).unwrap();
    boolean(outer, hollow, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The inside round counts as a fill only where both ends of its edge are closed by a plane
/// square to it. On `oblique_end` the inside corner edge (30, 40) ends at x = 49 on the
/// oblique end face, so the inside round is no fill and the R7 outer round is refused with the
/// fit of the outer round alone, 4 + 2 sqrt2.
#[test]
fn an_inside_round_ending_on_an_oblique_face_is_no_fill() {
    all_fixes();
    let wall = oblique_end();
    // 104 64 42 less the hollow's 40 high (96 + 0.1 y) over y in [-30, 30]
    close(volume(&wall), 279_552.0 - 40.0 * 96.0 * 60.0);
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    breaks_through(
        round(&wall, &[top, inside], &[7.0]),
        4.0 + 2.0 * std::f64::consts::SQRT_2,
        [0.0, 32.0, 42.0],
    );
}

/// What a session on #1668's box with the top and inside edges rounded R7 says, with `setup`
/// run on it first: whether it built, the error code it noted, and its no-room reason.
fn session_on_thin_wall(
    setup: impl FnOnce(
        &mut solidcore::blend::fillet_executive::session::FilletSession,
        solidcore::topology::VertexId,
    ),
) -> (
    bool,
    i32,
    Option<solidcore::blend::fillet_executive::p3::NoRoomReason>,
) {
    use solidcore::blend::fillet_executive::session::FilletSession;
    let wall = thin_walled();
    let picks = [
        edge_at(&wall, [0.0, 32.0, 42.0]),
        edge_at(&wall, [0.0, 30.0, 40.0]),
    ];
    let end = vertex_at(&wall, [50.0, 30.0, 40.0]);
    let (mut k, mut brep) = kernel_copy(&wall);
    let edges: Vec<solidcore::EdgeId> = picks.iter().map(|&i| brep.edge_list()[i]).collect();
    let end = brep.vertex_list()[end];
    let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &edges, 7.0, 1, 1, 1.0)
        .unwrap();
    setup(&mut session, end);
    let done = session.do_fillet(&mut k);
    let info = session.error_info();
    (done.is_ok(), info.code, info.no_room_reason())
}

/// The inside round counts as a fill neither in the Roll-over's second pass (whose concave
/// overflow across a cliff is accepted and trimmed, so its rounds need not add their whole
/// section) nor where an end of its edge is a set-back vertex (a set-back patch replaces the
/// round there). On the session that builds #1668's R7 pair, each refuses it for breaking
/// through. The set-back's other door, a set-back fill asked at that end, never reaches the
/// judgement: the corners step refuses a fill asked at a vertex with one blend first, so the
/// pair is refused, but not for breaking through.
#[test]
fn an_inside_round_is_no_fill_in_a_roll_over_pass_or_at_a_set_back_end() {
    use solidcore::blend::fillet_executive::p3::NoRoomReason;
    use solidcore::blend::fillet_geom::p1::FilletErrorType;
    all_fixes();
    let no_room = FilletErrorType::NoRoom as i32;
    assert_eq!(session_on_thin_wall(|_, _| {}), (true, 0, None));
    assert_eq!(
        session_on_thin_wall(|s, end| s.set_roll_over_pass(vec![end])),
        (false, no_room, Some(NoRoomReason::BreaksThrough))
    );
    assert_eq!(
        session_on_thin_wall(|s, end| {
            s.add_set_back_vertex(end);
        }),
        (false, no_room, Some(NoRoomReason::BreaksThrough))
    );
    assert_eq!(
        session_on_thin_wall(|s, end| s.set_set_back_fill(end, 3.0, 0.0, false)),
        (false, FilletErrorType::CornerUnsupported as i32, None)
    );
}

/// A round whose solver the session allocated (offsets and a circular generator) but never
/// loaded is never built, so it fills nothing: #1668's R7 on the top edge alone, with such a
/// solver R7 on the inside edge, is refused for breaking through, as without it.
#[test]
fn an_inside_round_never_loaded_is_no_fill() {
    use solidcore::blend::fillet_executive::p3::NoRoomReason;
    use solidcore::blend::fillet_executive::session::FilletSession;
    use solidcore::blend::fillet_solver::p1::FilletSurfaceGenerator;
    all_fixes();
    let wall = thin_walled();
    let top = edge_at(&wall, [0.0, 32.0, 42.0]);
    let inside = edge_at(&wall, [0.0, 30.0, 40.0]);
    let (mut k, mut brep) = kernel_copy(&wall);
    let (top, inside) = (brep.edge_list()[top], brep.edge_list()[inside]);
    let mut session = FilletSession::new(&mut k, &mut brep).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &[top], 7.0, 1, 1, 1.0)
        .unwrap();
    let generator = session
        .add_surface_generator(FilletSurfaceGenerator::circular(
            false, 1.0e-3, false, false,
        ))
        .unwrap();
    let edgeuse = session.blend_edgeuse(&k, inside).unwrap().unwrap();
    let tol = session.target().tolerance();
    let degree = std::f64::consts::PI / 180.0;
    let solver = session
        .new_constant_radius_solver(&k, edgeuse, 7.0, tol, 30.0 * degree, 2.0 * degree)
        .unwrap();
    session.set_solver_generator(solver, generator).unwrap();
    assert!(session.do_fillet(&mut k).is_err());
    assert_eq!(
        session.error_info().no_room_reason(),
        Some(NoRoomReason::BreaksThrough)
    );
}

/// A box `size` at `lo` hollowed `wall` to a closed void (no face open), less the box `notch`
/// (its corner and size): S8496's plate and #19696's block.
fn hollowed_and_notched(lo: [f64; 3], size: [f64; 3], wall: f64, notch: [[f64; 3]; 2]) -> Body {
    let outer = make_box(lo, size).unwrap();
    let order = outer.own_order();
    shell(&outer, &order, &[], -wall).unwrap();
    let notch = make_box(notch[0], notch[1]).unwrap();
    boolean::boolean(outer, notch, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The volume a mitred round `r` of a top face's outline takes off past its faces where the
/// top is a slab `d` < r thick over the hollow, along a run of length `a` (the notch's back
/// edge) and its two inner corners. Over a top point at plan distance t from the outline the
/// round drops the top by g(t) = r - sqrt(r^2 - (r - t)^2), the slab's depth `d` where
/// g(t) > d, t < t0 = r - u0, u0 = sqrt(r^2 - c^2), c = r - d. The level sets there have
/// length a + 4t (the back edge and, at each inner corner, the max-norm square's two sides),
/// so the round's own integral takes E = integral of (g - d)(a + 4t) over [0, t0] more than
/// the slab holds: with u = r - t and A = a + 4r,
/// E = c A (r - u0) - 2 c^3 - A (r^2 asin(c / r) - u0 c) / 2 + 4 c^3 / 3.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn past_the_slab(r: f64, d: f64, a: f64) -> f64 {
    let c = r - d;
    let u0 = (r * r - c * c).sqrt();
    let big_a = a + 4.0 * r;
    c * big_a * (r - u0) - 2.0 * c.powi(3) - big_a * (r * r * (c / r).asin() - u0 * c) / 2.0
        + 4.0 * c.powi(3) / 3.0
}

/// The volume a mitred round `r` takes off a top face's outline of length `l0` with six
/// convex and two reflex right-angled corners, every wall under it upright and deep
/// (s3267's): L(t) = l0 - 8t, so L0 r^2 (1 - pi/4) - 8 r^3 (5/6 - pi/4).
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn mitred_outline(r: f64, l0: f64) -> f64 {
    l0 * r * r * QUARTER - 8.0 * r.powi(3) * (5.0 / 6.0 - std::f64::consts::FRAC_PI_4)
}

/// The top loop's eight edges by their middles, rounded `r` with mitred turns: the volume,
/// and the face count.
fn round_top_loop(b: &Body, middles: &[[f64; 3]; 8], r: f64) -> (f64, usize) {
    let edges: Vec<usize> = middles.iter().map(|&p| edge_at(b, p)).collect();
    let options = BlendOptions {
        turn: Turn::Mitre,
        ..BlendOptions::default()
    };
    blend_with(b, Blend::Round, &edges, &[r], &[], Corners::Filled, options).unwrap();
    (volume(b), b.counts().unwrap()[0])
}

fn within(v: f64, want: f64, rel: f64) {
    assert!((v - want).abs() <= rel * want, "{v} vs {want}");
}

/// #19696: a 60 x 40 x 25 block hollowed to 2.4 mm walls, a 4.8 x 4.8 notch 12.5 deep
/// centred on its top's +Y edge (through the wall into the hollow), the top's outer loop
/// rounded 2.8 with mitred turns, scaled by s. The notch's back edge and its two inner
/// corners lie over the hollow, under a 2.4 slab: the round runs past the slab's underside
/// there and its pieces past it are trimmed off at the creases. The shape is the same at
/// every scale, so it builds at every scale: at half size and below a piece's probe point
/// came within the trim's tolerance of the piece's own crease and was refused as lying on
/// the body's boundary away from its creases. V0 = 60 40 25 - 55.2 35.2 20.2 - 4.8 2.4 12.5
/// (the notch takes only the wall), less s3267's mitred outline (L0 = 204.8), plus what
/// the slab does not hold ([`past_the_slab`]); each scaled by s^3. Faces: bottom, top, five
/// outer sides, the notch's sides and floor (its back is rounded away), eight rounds, the
/// hollow's six = 23.
#[test]
fn a_round_past_a_slab_over_a_hollow_builds_at_every_scale() {
    all_fixes();
    let v0 = 60.0 * 40.0 * 25.0 - 55.2 * 35.2 * 20.2 - 4.8 * 2.4 * 12.5;
    let want = v0 - mitred_outline(2.8, 204.8) + past_the_slab(2.8, 2.4, 4.8);
    for s in [2.0, 1.0, 0.75, 0.7, 0.5, 0.1] {
        let b = hollowed_and_notched(
            [-30.0 * s, -20.0 * s, 0.0],
            [60.0 * s, 40.0 * s, 25.0 * s],
            2.4 * s,
            [[-2.4 * s, 17.6 * s, 12.5 * s], [4.8 * s, 4.8 * s, 12.5 * s]],
        );
        let top = 25.0 * s;
        let middles = [
            [0.0, -20.0 * s, top],
            [30.0 * s, 0.0, top],
            [-30.0 * s, 0.0, top],
            [-16.2 * s, 20.0 * s, top],
            [16.2 * s, 20.0 * s, top],
            [0.0, 17.6 * s, top],
            [-2.4 * s, 18.8 * s, top],
            [2.4 * s, 18.8 * s, top],
        ];
        let (v, faces) = round_top_loop(&b, &middles, 2.8 * s);
        within(v, want * s * s * s, 1e-9);
        assert_eq!(faces, 23, "scale {s}");
    }
}

/// #19696, S8496: a 1000 x 200 x 1 plate hollowed to 0.24 mm walls, a 0.48 x 0.48 notch
/// 0.5 deep centred on its top's +Y edge, the top's outer loop rounded 0.28 with mitred
/// turns: the block's corner at a tenth of its size (the slab 0.24, the notch reaching 0.24
/// into the top, r 0.28) on a part 1000 long. V0 = 1000 200 1 - 999.52 199.52 0.52 - 0.48
/// 0.24 0.5, less the mitred outline (L0 = 2400.48), plus [`past_the_slab`]. Faces as the
/// block's: 23.
#[test]
fn a_round_past_a_slab_over_a_hollow_builds_on_a_long_thin_plate() {
    all_fixes();
    let b = hollowed_and_notched(
        [-500.0, -100.0, 0.0],
        [1000.0, 200.0, 1.0],
        0.24,
        [[-0.24, 99.76, 0.5], [0.48, 0.48, 0.5]],
    );
    let middles = [
        [0.0, -100.0, 1.0],
        [500.0, 0.0, 1.0],
        [-500.0, 0.0, 1.0],
        [-250.0, 100.0, 1.0],
        [250.0, 100.0, 1.0],
        [0.0, 99.76, 1.0],
        [-0.24, 99.88, 1.0],
        [0.24, 99.88, 1.0],
    ];
    let v0 = 1000.0 * 200.0 * 1.0 - 999.52 * 199.52 * 0.52 - 0.48 * 0.24 * 0.5;
    let want = v0 - mitred_outline(0.28, 2400.48) + past_the_slab(0.28, 0.24, 0.48);
    let (v, faces) = round_top_loop(&b, &middles, 0.28);
    within(v, want, 1e-9);
    assert_eq!(faces, 23);
}

/// #34666: a 40 x 30 x 20 box with its four upright edges rounded R5 and an internal spherical
/// void of radius 1.9 at (20, 1.91, 18.09) (0.01 below z = 20 and 0.01 behind y = 0): rounding
/// the top rim at r = 2 reaches 0.027 mm into the void over |x - 20| < 0.3208 mm, which sits
/// strictly between the 32 uniform stations along the 30 mm y = 0 edge. The break-through check
/// finds it (past the exact tangency limit r = (1.91 sqrt(2) - 1.9) / (sqrt(2) - 1) = 1.934144
/// mm), and the round is then built past the void (`blend::past_voids`): the void opens into the round's face, and the round takes the
/// unvoided closed form less the ball's piece beyond the round's surface, which the void had
/// already taken. That piece, across each section of the round normal to the edge at distance
/// s from the ball's centre: the ball's disc of radius rho = sqrt(R^2 - s^2), its centre
/// d = 0.09 sqrt(2) off the round's axis, outside the round's circle of radius r, all of it in
/// the round's corner; pi rho^2 less the two circles' overlap, integrated over s (Simpson).
#[test]
#[allow(clippy::disallowed_methods)] // a closed-form oracle, not ops geometry
fn a_round_into_an_internal_void_sphere_opens_into_it() {
    all_fixes();
    // volumes to well under the ball's piece (a few thousandths), the part being some 23500
    let fine = |b: &Body| b.volume(1e-12).unwrap();
    let rounded = |b: &Body, edges: &[usize], r: f64| {
        let c = b.copy().unwrap();
        blend(&c, Blend::Round, edges, &[r], &[], Corners::Filled).unwrap();
        assert!(c.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        fine(&c)
    };
    let rounded_box = || {
        let b = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap();
        let verticals = [
            edge_at(&b, [0.0, 0.0, 10.0]),
            edge_at(&b, [40.0, 0.0, 10.0]),
            edge_at(&b, [40.0, 30.0, 10.0]),
            edge_at(&b, [0.0, 30.0, 10.0]),
        ];
        blend(&b, Blend::Round, &verticals, &[5.0], &[], Corners::Filled).unwrap();
        b
    };
    let b = rounded_box();
    let void = make_sphere([20.0, 1.91, 18.09], 1.9).unwrap();
    let b = boolean::boolean(b, void, BooleanOp::Subtract)
        .unwrap()
        .unwrap();

    let c = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let top_edges: Vec<usize> = [
        [20.0, 0.0, 20.0],
        [40.0, 15.0, 20.0],
        [20.0, 30.0, 20.0],
        [0.0, 15.0, 20.0],
        [c, c, 20.0],
        [40.0 - c, c, 20.0],
        [40.0 - c, 30.0 - c, 20.0],
        [c, 30.0 - c, 20.0],
    ]
    .into_iter()
    .map(|p| edge_at(&b, p))
    .collect();

    // the unvoided round's closed form: a quarter's corner along the four straight runs, and
    // the four torus corners round the R5 arcs
    let taken_clear = |r: f64| {
        let straight_len = 2.0 * (30.0 + 20.0);
        let corner_torus_taken = 2.0
            * std::f64::consts::PI
            * r
            * r
            * (5.0 * QUARTER - (5.0 / 6.0 - std::f64::consts::FRAC_PI_4) * r);
        QUARTER * r * r * straight_len + corner_torus_taken
    };
    // the ball's piece beyond the round's circle of radius `r`, its centre `d` off the axis
    let beyond = |r: f64, d: f64, big: f64| {
        let outside = |rho: f64| {
            if d + rho <= r {
                return 0.0;
            }
            let overlap = if d + r <= rho {
                std::f64::consts::PI * r * r
            } else {
                let a = ((d * d + rho * rho - r * r) / (2.0 * d * rho)).clamp(-1.0, 1.0);
                let b = ((d * d + r * r - rho * rho) / (2.0 * d * r)).clamp(-1.0, 1.0);
                let k = (-d + rho + r) * (d + rho - r) * (d - rho + r) * (d + rho + r);
                rho * rho * det::acos(a) + r * r * det::acos(b) - 0.5 * det::sqrt(k.max(0.0))
            };
            std::f64::consts::PI * rho * rho - overlap
        };
        // where rho = r - d, the disc first reaches past the circle
        let s0 = det::sqrt(big * big - (r - d) * (r - d));
        let n = 200_000;
        let h = 2.0 * s0 / f64::from(n);
        let mut sum = 0.0;
        for i in 0..=n {
            let s = -s0 + f64::from(i) * h;
            let w = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            sum += w * outside(det::sqrt((big * big - s * s).max(0.0)));
        }
        sum * h / 3.0
    };

    let s2 = std::f64::consts::SQRT_2;
    let v_before = fine(&b);
    let lens = beyond(2.0, 0.09 * s2, 1.9);
    assert!(lens > 1e-3, "{lens}");
    let v_after = rounded(&b, &top_edges, 2.0);
    let want = taken_clear(2.0) - lens;
    assert!(
        ((v_before - v_after) - want).abs() < 1e-6,
        "r=2: taken={} want={want} (lens {lens})",
        v_before - v_after
    );

    // Just below the exact tangency limit (1.934144 mm), the round stays strictly inside the solid
    // and takes the unvoided round's closed form.
    let r_ok = 1.92;
    let v_after = rounded(&b, &top_edges, r_ok);
    assert!(
        ((v_before - v_after) - taken_clear(r_ok)).abs() < 1e-6,
        "r={r_ok}: taken={} want={}",
        v_before - v_after,
        taken_clear(r_ok)
    );

    // A narrow internal spherical void tucked behind one of the R5 curved corner arcs (at 45 deg
    // on the (5, 5) corner, 0.01 inside the cylinder and 0.01 below z = 20), its arc rounded 2:
    // the round opens into it there too. The ball's piece beyond the round is measured
    // independently: what the round takes off the part without the void, intersected with the
    // ball.
    let rad_from_corner = 5.0 - 1.91;
    let cx = 5.0 - rad_from_corner * std::f64::consts::FRAC_1_SQRT_2;
    let corner_mid = [c, c, 20.0];
    let clear = rounded_box();
    let clear_edge = edge_at(&clear, corner_mid);
    let clear_before = fine(&clear);
    let rounded_clear = clear.copy().unwrap();
    blend(
        &rounded_clear,
        Blend::Round,
        &[clear_edge],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let clear_taken = clear_before - fine(&rounded_clear);
    let removed = boolean::boolean(clear, rounded_clear, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let in_ball = boolean::boolean(
        removed,
        make_sphere([cx, cx, 18.09], 1.9).unwrap(),
        BooleanOp::Intersect,
    )
    .unwrap()
    .unwrap();
    let corner_lens = fine(&in_ball);
    assert!(corner_lens > 1e-4, "{corner_lens}");

    let b_corner = rounded_box();
    let void_corner = make_sphere([cx, cx, 18.09], 1.9).unwrap();
    let b_corner = boolean::boolean(b_corner, void_corner, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let corner_edge = edge_at(&b_corner, corner_mid);
    let corner_before = fine(&b_corner);
    let built = b_corner.copy().unwrap();
    blend(
        &built,
        Blend::Round,
        &[corner_edge],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(built.check(CheckLevel::All).unwrap().is_valid());
    let got = corner_before - fine(&built);
    assert!(
        (got - (clear_taken - corner_lens)).abs() < 1e-6,
        "corner: taken={got} want={} (lens {corner_lens})",
        clear_taken - corner_lens
    );
    let ok_corner = b_corner.copy().unwrap();
    blend(
        &ok_corner,
        Blend::Round,
        &[corner_edge],
        &[1.8],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(ok_corner.check(CheckLevel::All).unwrap().is_valid());
}

/// The #34666 part with a ball void tucked behind its (5, 5) corner arc, as in
/// [`a_round_into_an_internal_void_sphere_opens_into_it`]: the box 40 x 30 x 20, its four
/// upright edges rounded 5, less the ball of radius 1.9 at (cx, cx, 18.09), 0.01 inside the
/// corner's cylinder and 0.01 below z = 20, so a round of 2 on the corner's top arc reaches
/// into it. With the arc's middle.
fn box_with_a_void_behind_its_corner() -> (Body, [f64; 3]) {
    let b = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap();
    let verticals = [
        edge_at(&b, [0.0, 0.0, 10.0]),
        edge_at(&b, [40.0, 0.0, 10.0]),
        edge_at(&b, [40.0, 30.0, 10.0]),
        edge_at(&b, [0.0, 30.0, 10.0]),
    ];
    blend(&b, Blend::Round, &verticals, &[5.0], &[], Corners::Filled).unwrap();
    let cx = 5.0 - (5.0 - 1.91) * std::f64::consts::FRAC_1_SQRT_2;
    let b = boolean::boolean(
        b,
        make_sphere([cx, cx, 18.09], 1.9).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let c = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    (b, [c, c, 20.0])
}

/// tangency-labs/solidcraft#34856 review: a void that holds material (a hollow of radius 4 at
/// (20, 15, 10) with a ball of radius 2 floating in it, so the hollow's region has two shells,
/// its own and the ball's) beside the void the corner's round reaches into. Filling the hollow
/// by its outer shell alone and cutting it again would take the floating ball away with it, so
/// the retry past the voids is not made: the round is refused as breaking through, as it was
/// before the retry, and the part keeps every bit of its material (its volume unchanged to the
/// bit, the ball's 32 pi / 3 still in it). The same part without the floating ball builds.
#[test]
fn a_round_into_a_void_beside_a_hollow_holding_a_ball_keeps_the_ball() {
    all_fixes();
    let (b, corner_mid) = box_with_a_void_behind_its_corner();
    let hollow = make_sphere([20.0, 15.0, 10.0], 4.0).unwrap();
    let b = boolean::boolean(b, hollow, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    // without the floating ball the retry builds the round
    let open = b.copy().unwrap();
    let open_edge = edge_at(&open, corner_mid);
    blend(
        &open,
        Blend::Round,
        &[open_edge],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(open.check(CheckLevel::All).unwrap().is_valid());

    let ball = make_sphere([20.0, 15.0, 10.0], 2.0).unwrap();
    let without_ball = b.volume(1e-12).unwrap();
    let b = boolean::boolean(b, ball, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let before = b.volume(1e-12).unwrap();
    let ball_volume = 32.0 * std::f64::consts::PI / 3.0;
    assert!(
        ((before - without_ball) - ball_volume).abs() < 1e-6,
        "{before} {without_ball}"
    );
    // the premise: a void region of two shells (the hollow's and the floating ball's)
    let (record, _) = b.to_record().unwrap();
    assert!(
        record.regions.iter().any(|r| r.void && r.shells.len() == 2),
        "{:?}",
        record.regions
    );
    let edge = edge_at(&b, corner_mid);
    let bits = before.to_bits();
    let counts = b.counts().unwrap();
    match blend(&b, Blend::Round, &[edge], &[2.0], &[], Corners::Filled) {
        Err(Error::TooLarge {
            why: Some(RoomReason::BreaksThrough),
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), bits);
    assert_eq!(b.counts().unwrap(), counts);
}

/// tangency-labs/solidcraft#34856 review: a round into a void that is stopped is a stop
/// wherever the retry past the voids is when it stops (the copies, the void's solid read back,
/// the booleans, the blend on the filled part, the checks), never the refusal the retry gives
/// back: cancelled at eight polls spread over the whole call, it answers `Cancelled` or, where
/// the cancel lands in a last poll nothing stops at, the round; on a call's fuel of 1000 units,
/// `OutOfFuel` or the round. The part is unchanged by every stop. (The void's solid read back
/// alone, stopped: `blend::past_voids`' own test.)
#[test]
fn a_stopped_round_into_a_void_is_a_stop() {
    use solidcore_ops::cancel::{self, CancelToken};
    use solidcore_ops::fuel::{self, Fuel};
    all_fixes();
    let (b, corner_mid) = box_with_a_void_behind_its_corner();
    let edge = edge_at(&b, corner_mid);
    let before = b.volume(1e-12).unwrap().to_bits();
    // the copy and the volume taken under the stop too: either may be what stops
    let round = || {
        let c = b.copy()?;
        blend(&c, Blend::Round, &[edge], &[2.0], &[], Corners::Filled)?;
        c.volume(1e-12)
    };
    // unstopped, counted: it builds, and spends this many polls
    let counted = CancelToken::after_polls(u64::MAX);
    let want = cancel::within(&counted, round).unwrap_or_else(|e| panic!("{e} {e:?}"));
    let polls = counted.polls().unwrap();
    assert!(polls >= 64, "{polls}");
    let mut cancelled = 0;
    for k in 1..=8 {
        let n = (polls * k / 8).clamp(1, polls);
        let token = CancelToken::after_polls(n);
        match cancel::within(&token, round) {
            Err(Error::Cancelled) => cancelled += 1,
            Ok(v) => assert_eq!(v.to_bits(), want.to_bits(), "poll {n}"),
            other => panic!("cancelled at poll {n} of {polls}: {other:?}"),
        }
        assert_eq!(b.volume(1e-12).unwrap().to_bits(), before, "poll {n}");
    }
    assert!(cancelled >= 7, "{cancelled} of 8 cancelled");
    match fuel::within(Fuel::Limit(1000), round) {
        Ok(v) => assert_eq!(v.to_bits(), want.to_bits()),
        Err(Error::OutOfFuel { .. }) => {}
        Err(other) => panic!("{other} {other:?}"),
    }
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before);
}

/// A plate 60 x 45 x 5 with a rim 6 wide along x = 0 and y = 0, up to z = 17: the rim's outer
/// corner is the upright edge at the origin, its inner corner stands at (6, 6).
fn rimmed_plate() -> Body {
    box_less_box(
        [0.0, 0.0, 0.0],
        [60.0, 45.0, 17.0],
        [6.0, 6.0, 5.0],
        [61.0, 46.0, 18.0],
    )
}

/// [`rimmed_plate`]'s volume: the plate, and the rim's 60 x 6 + 39 x 6 above it, 12 high.
const RIMMED_PLATE: f64 = 60.0 * 45.0 * 5.0 + (60.0 * 6.0 + 39.0 * 6.0) * 12.0;

/// What an equal chamfer `d` of its outer corner takes: the corner's triangle, less above the
/// plate the smaller one past the inner corner, its legs d - 12.
fn off_the_corner(d: f64) -> f64 {
    let past = (d - 12.0).max(0.0);
    0.5 * d * d * 17.0 - 0.5 * past * past * 12.0
}

/// The upright outer corner of a rim on a plate, chamfered past the rim's inner corner: the corner
/// goes, the rim is left as two walls on the plate, and the chamfer's face is one with a notch
/// down to the plate. Both ways of asking for an equal chamfer take the same. Up to the inner
/// corner (12) the chamfer is the blend executives' as before.
#[test]
fn a_chamfer_past_a_rims_inner_corner_leaves_two_walls() {
    all_fixes();
    for d in [11.0, 13.0, 18.0, 30.0] {
        let want = RIMMED_PLATE - off_the_corner(d);
        for sides in [false, true] {
            let b = rimmed_plate();
            close(volume(&b), RIMMED_PLATE);
            let e = edge_at(&b, [0.0, 0.0, 8.5]);
            if sides {
                let [(face, _), _] = edge_faces_along(&b, e, [1.0, 0.0, 0.0]).unwrap();
                chamfer_sides(&b, &[e], &[face], d, ChamferSecond::Distance(d)).unwrap();
            } else {
                let made = blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled).unwrap();
                assert_eq!(made.made.len(), 1, "{d}: {:?}", made.made);
            }
            close(volume(&b), want);
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{d}");
            assert_eq!(b.solid_count().unwrap(), 1, "{d}");
        }
    }
}

/// Four upright corners of a frame on a plate, chamfered in one go past its inner corners.
#[test]
fn a_frames_four_corners_chamfered_past_its_inner_corners_leave_four_walls() {
    all_fixes();
    let b = box_less_box(
        [0.0, 0.0, 0.0],
        [80.0, 70.0, 17.0],
        [6.0, 6.0, 5.0],
        [74.0, 64.0, 18.0],
    );
    let whole = 80.0 * 70.0 * 17.0 - 68.0 * 58.0 * 12.0;
    close(volume(&b), whole);
    let corners = [[0.0, 0.0], [80.0, 0.0], [80.0, 70.0], [0.0, 70.0]];
    let edges = corners.map(|[x, y]| edge_at(&b, [x, y, 8.5]));
    let made = blend(&b, Blend::Chamfer, &edges, &[18.0], &[], Corners::Filled).unwrap();
    assert_eq!(made.made.len(), 4, "{:?}", made.made);
    close(volume(&b), whole - 4.0 * off_the_corner(18.0));
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// The rim alone would fall in two, so that chamfer is refused still, the body as it was, and
/// so is a round of the rimmed plate's corner past the inner one.
#[test]
fn a_rim_that_would_fall_in_two_keeps_its_corner() {
    all_fixes();
    let rim = box_less_box(
        [0.0, 0.0, 0.0],
        [60.0, 45.0, 17.0],
        [6.0, 6.0, -1.0],
        [61.0, 46.0, 18.0],
    );
    let before = volume(&rim);
    let e = edge_at(&rim, [0.0, 0.0, 8.5]);
    let r = blend(&rim, Blend::Chamfer, &[e], &[18.0], &[], Corners::Filled);
    assert!(matches!(r, Err(Error::TooLarge { .. })), "{r:?}");
    close(volume(&rim), before);
    let plate = rimmed_plate();
    let e = edge_at(&plate, [0.0, 0.0, 8.5]);
    let r = blend(&plate, Blend::Round, &[e], &[30.0], &[], Corners::Filled);
    assert!(matches!(r, Err(Error::TooLarge { .. })), "{r:?}");
    close(volume(&plate), RIMMED_PLATE);
}

/// [`rimmed_plate`] with a post joined to it.
fn rimmed_plate_with(corner: [f64; 3], size: [f64; 3]) -> Body {
    let post = make_box(corner, size).unwrap();
    solidcore_ops::boolean::boolean(rimmed_plate(), post, BooleanOp::Union)
        .unwrap()
        .unwrap()
}

/// A post on the plate within the chamfer is no wall of the corner: it would be cut away with it,
/// so the chamfer is refused still, the body as it was. One the chamfer does not reach stays.
#[test]
fn a_post_behind_the_rims_corner_is_not_cut_away_with_it() {
    all_fixes();
    for (corner, d) in [([9.0, 9.0, 5.0], 30.0), ([14.0, 14.0, 5.0], 30.0)] {
        let b = rimmed_plate_with(corner, [3.0, 3.0, 7.0]);
        close(volume(&b), RIMMED_PLATE + 63.0);
        let e = edge_at(&b, [0.0, 0.0, 8.5]);
        let r = blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled);
        assert!(
            matches!(r, Err(Error::TooLarge { .. })),
            "{corner:?}: {r:?}"
        );
        close(volume(&b), RIMMED_PLATE + 63.0);
    }
    let b = rimmed_plate_with([20.0, 20.0, 5.0], [3.0, 3.0, 7.0]);
    let e = edge_at(&b, [0.0, 0.0, 8.5]);
    blend(&b, Blend::Chamfer, &[e], &[18.0], &[], Corners::Filled).unwrap();
    close(volume(&b), RIMMED_PLATE + 63.0 - off_the_corner(18.0));
}

/// The rim's inner corner rounded 4: all the round holds beside the sharp corner,
/// (1 - pi / 4) 16 over its height 12, lies within the chamfer of 18 (its ends stand at
/// x + y = 16), so what is left is what is left of the sharp one.
#[test]
fn a_chamfer_past_a_rims_rounded_inner_corner_leaves_the_same_walls() {
    all_fixes();
    let b = rimmed_plate();
    let inner = edge_at(&b, [6.0, 6.0, 11.0]);
    blend(&b, Blend::Round, &[inner], &[4.0], &[], Corners::Filled).unwrap();
    close(
        volume(&b),
        RIMMED_PLATE + (1.0 - std::f64::consts::FRAC_PI_4) * 16.0 * 12.0,
    );
    let e = edge_at(&b, [0.0, 0.0, 8.5]);
    blend(&b, Blend::Chamfer, &[e], &[18.0], &[], Corners::Filled).unwrap();
    close(volume(&b), RIMMED_PLATE - off_the_corner(18.0));
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

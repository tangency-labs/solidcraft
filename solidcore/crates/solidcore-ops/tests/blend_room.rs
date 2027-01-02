//! The band's room through ops (SolidCraft's taper cases): a wedge whose top face closes to a
//! point, from either end; the kernel's refusals as [`Error`]s; a radius law wider than its
//! band's room built over the face's far edge, and one whose balls fold refused, alike by each
//! variable-round call; rounds on a slot's walls in a revolved body refused where they would run
//! off the wall (#18506); a chain round that would roll onto a round its end face misses refused,
//! naming the size that builds (T-4583); a crease round too large for the narrow strip of an
//! earlier round refused naming the size that builds, its sizing's work bounded
//! (solidcore#3553); a boss's foot round running past the block's rim, trimmed by the block's
//! side continued (owner 2026-12-06: overflow builds), and past a leaning round wall's rim, by that
//! wall continued (SolidCraft #31899), or past a notch's floor, along its round wall (#36046); a
//! concave chamfer at least as wide as
//! the floor it runs along, built flush with the continued outer wall (#24779); a chamfer or
//! round at a flush tab's foot built beside a rounded boss with chamfered feet (solidcore#3741);
//! a blend that leaves a flat ring a hair wide beside a hole's rim or another blend, whichever
//! way round the seams stand (SolidCraft #32350, #32351).
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)] // test helpers

mod common;
#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore::curve::curve::Curve;
use solidcore::math::det;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;

use common::*;
use solidcore_ops::*;

/// The prism of the polygon `pts` (in xy, counter-clockwise) from z = 0 to `h`.
fn prism(pts: &[(f64, f64)], h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let n = pts.len();
        let mut curves = Vec::new();
        for i in 0..n {
            let (a, c) = (pts[i], pts[(i + 1) % n]);
            curves.push(Curve::from(create_line_segment(
                Vec3::new(a.0, a.1, 0.0),
                Vec3::new(c.0, c.1, 0.0),
            )?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

fn wedge() -> Body {
    prism(&[(0.0, 0.0), (40.0, 0.0), (0.0, 20.0)], 15.0)
}

fn holds(r: Room, exact: f64) {
    assert!(
        r.lower <= exact && exact <= r.upper && r.upper - r.lower < 1e-11,
        "{r:?} vs {exact}"
    );
}

/// The wedge's top front edge: the top face 20 (1 - x / 40) wide, the front 15 high, at
/// right angles: the room min(20 (1 - x / 40), 15), square (15) at x = 0, closing at x = 40;
/// the same from either end.
#[test]
fn the_room_along_a_wedge_from_either_end() {
    all_fixes();
    let b = wedge();
    let e = edge_at(&b, [20.0, 0.0, 15.0]);
    let (origin, tip) = (
        vertex_at(&b, [0.0, 0.0, 15.0]),
        vertex_at(&b, [40.0, 0.0, 15.0]),
    );
    let r = band_room(&b, e, origin, &[0.25, 0.5, 0.75]).unwrap();
    assert_eq!(r.at_end, EndRoom::ClosesToPoint);
    let EndRoom::Square(s) = r.at_start else {
        panic!("{r:?}")
    };
    holds(s, 15.0);
    for (room, x) in r.stations.iter().zip([10.0_f64, 20.0, 30.0]) {
        holds(*room, (20.0 * (1.0 - x / 40.0)).min(15.0));
    }
    let back = band_room(&b, e, tip, &[0.25, 0.5, 0.75]).unwrap();
    assert_eq!(back.at_start, EndRoom::ClosesToPoint);
    assert_eq!(back.at_end, r.at_start);
    for (room, x) in back.stations.iter().zip([30.0_f64, 20.0, 10.0]) {
        holds(*room, (20.0 * (1.0 - x / 40.0)).min(15.0));
    }
    assert_eq!(band_room(&b, e, origin, &[0.0]), Err(Error::Argument));
    assert_eq!(band_room(&b, 999, origin, &[0.5]), Err(Error::Argument));
}

/// The wedge's slanted top edge closes at both ends; a trapezoid's top back edge leans out
/// 10 past both its ends (refused at the vertex named as the start).
#[test]
fn rooms_the_kernel_refuses() {
    all_fixes();
    let b = wedge();
    let e = edge_at(&b, [20.0, 10.0, 15.0]);
    let v = vertex_at(&b, [40.0, 0.0, 15.0]);
    assert_eq!(
        band_room(&b, e, v, &[0.5]),
        Err(Error::FacesCloseAtBothEnds)
    );
    let t = prism(&[(0.0, 0.0), (40.0, 0.0), (30.0, 20.0), (10.0, 20.0)], 15.0);
    let e = edge_at(&t, [20.0, 20.0, 15.0]);
    let ends = [
        vertex_at(&t, [10.0, 20.0, 15.0]),
        vertex_at(&t, [30.0, 20.0, 15.0]),
    ];
    match band_room(&t, e, ends[0], &[0.5]) {
        Err(Error::TaperEndUnsupported {
            vertex,
            lean: Some(lean),
        }) => {
            assert!(ends.contains(&vertex), "{vertex}");
            assert!((lean - 10.0).abs() < 1e-12, "{lean}");
        }
        other => panic!("{other:?}"),
    }
}

/// The wedge's top front edge, from (0, 0, 15) to (40, 0, 15), as an index of the record's order,
/// with that order.
fn record_top_front(b: &Body) -> (Order, usize) {
    let (record, order) = b.to_record().unwrap();
    let at = |i: u32, x: f64| {
        let p = record.vertices[i as usize].point;
        (p[0] - x).abs() + p[1].abs() + (p[2] - 15.0).abs() < 1e-9
    };
    let e = record
        .edges
        .iter()
        .position(|e| {
            let [s, t] = e.vertices;
            (at(s, 0.0) && at(t, 40.0)) || (at(s, 40.0) && at(t, 0.0))
        })
        .unwrap();
    (order, e)
}

/// The three variable-round calls on the wedge's top front edge, the law running from its end at
/// (0, 0, 15): from that vertex, through the record's order, and from the end nearest a point.
fn each_call(degree: usize, knots: &[f64], radii: &[f64]) -> [(&'static str, Body, Result<()>); 3] {
    let origin = [0.0, 0.0, 15.0];
    let middle = [20.0, 0.0, 15.0];
    let by_vertex = wedge();
    let (e, start) = (edge_at(&by_vertex, middle), vertex_at(&by_vertex, origin));
    let r = fillet_variable(&by_vertex, e, start, degree, knots, radii);
    let ordered = wedge();
    let (order, i) = record_top_front(&ordered);
    let o = fillet_variable_ordered(&ordered, &order, i, origin, degree, knots, radii);
    let from = wedge();
    let e = edge_at(&from, middle);
    let f = fillet_variable_from(&from, e, origin, degree, knots, radii);
    [
        ("fillet_variable", by_vertex, r),
        ("fillet_variable_ordered", ordered, o),
        ("fillet_variable_from", from, f),
    ]
}

/// A round of 12 all along the wedge's top front edge is wider than the top face past x = 16
/// (20 (1 - x / 40) < 12). Each of the three variable-round calls builds it, the same body: it
/// is carried over the top face's far edge, as the kernel builds any round that overflows
/// across a cliff (none checks the law against its band's room first). Where the top is at
/// least 12 wide (x up to 16) it takes the spandrel (1 - pi/4) r^2 per unit length; past it,
/// where the top is w = 20 (1 - x / 40) wide, it takes what lies of the spandrel within w: the
/// strip of width w and height r less the part of the ball's disc over it,
/// `A(w) = r w - integral over u in [0, w] of sqrt(r^2 - (u - r)^2)`, whose integral over w in
/// [0, r] is r^3 / 6. With dx = 2 dw: 16 (1 - pi/4) r^2 + r^3 / 3 = 1070.4426315 removed, and
/// the result is a valid solid facing out. Its topology: the wedge's 5 faces, 9 edges and 6
/// vertices; the round's face added; the top front edge gone and its two vertices with it; the
/// front rail, the end curve on x = 0, the top rail up to the far edge at x = 16 and the crease
/// with the far face from there down to the tip's vertical edge added, with their vertices
/// (0, 0, 3), (0, 12, 15), (16, 12, 15) and (40, 0, 3): 6 faces, 12 edges, 8 vertices. A law
/// from 9 down to 0 at the tip, inside the room all along (9 (1 - x / 40) < 20 (1 - x / 40)),
/// builds alike by each call too.
#[test]
fn a_variable_round_wider_than_its_face_is_built_over_the_far_edge_by_each_call() {
    all_fixes();
    let r = 12.0_f64;
    let before = wedge().volume(1e-10).unwrap();
    let want = 16.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r + r * r * r / 3.0;
    let [first, rest @ ..] = each_call(1, &[0.0, 0.0, 1.0, 1.0], &[r, r]);
    let (_, b, built) = first;
    built.unwrap();
    let removed = before - b.volume(1e-10).unwrap();
    assert!(rel(removed, want) < 1e-8, "{removed} vs {want}");
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.check_solid(), Ok(()));
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    let (_, made) = kernel_copy(&b);
    let rounds = made
        .face_list()
        .iter()
        .filter(|&&f| {
            let s = made.face(f).unwrap().surface.as_ref().unwrap();
            s.procedural_blend().is_some()
        })
        .count();
    assert_eq!(rounds, 1);
    let want = b.to_record().unwrap().0;
    for (call, b, built) in rest {
        built.unwrap();
        assert_eq!(b.to_record().unwrap().0, want, "{call}");
    }
    let before = wedge().to_record().unwrap().0;
    let [first, rest @ ..] = each_call(1, &[0.0, 0.0, 1.0, 1.0], &[9.0, 0.0]);
    let (_, b, built) = first;
    built.unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let want = b.to_record().unwrap().0;
    assert_ne!(want, before);
    for (call, b, built) in rest {
        built.unwrap();
        assert_eq!(b.to_record().unwrap().0, want, "{call}");
    }
}

/// A law the construction itself refuses: a cubic from 1 to 4 within the first 4 % of the
/// wedge's top front edge (x up to 1.6), which then stops climbing at once and stays 4 to the
/// tip. Where it climbs, the room (15, the front's height, up to x = 10) holds its balls; past
/// x = 32 it is wider than the top, as the round of 12 is past x = 16. The construction's fold
/// checks (docs/generic-blend.md §3.3) refuse it as balls that
/// fold, alike for each of the three calls, the body untouched.
#[test]
fn a_variable_round_whose_balls_fold_is_refused_by_each_call() {
    all_fixes();
    let before = wedge().to_record().unwrap().0;
    let steep = [0.0, 0.0, 0.0, 0.0, 0.02, 0.04, 1.0, 1.0, 1.0, 1.0];
    for (call, b, refused) in each_call(3, &steep, &[1.0, 1.0, 4.0, 4.0, 4.0, 4.0]) {
        assert!(
            matches!(
                refused,
                Err(Error::NoRoomBecause {
                    why: RoomReason::BallsFold,
                    ..
                })
            ),
            "{call}: {refused:?}"
        );
        assert_eq!(b.to_record().unwrap().0, before, "{call}");
    }
}

/// tangency-labs/solidcraft#3462's part: a 16 x 5 x 8 box with a 3 x 5 x 2.5 riser on its top,
/// the riser's foot facing -x rounded 2 (concave, from x = -10), then a slot cut open to the
/// front face (y = 48) whose wall x = -10.4505 leaves a flat strip of top 0.4505 wide before
/// that round. With `square_foot` the foot is left sharp, so the strip runs on flat to x = -8.
fn slot_beside_a_rounded_riser(square_foot: bool) -> Body {
    let b = make_box([-16.0, 43.0, 0.0], [16.0, 5.0, 8.0]).unwrap();
    let riser = make_box([-8.0, 43.0, 8.0], [3.0, 5.0, 2.5]).unwrap();
    let b = boolean::boolean(b, riser, BooleanOp::Union)
        .unwrap()
        .unwrap();
    if !square_foot {
        let foot = edge_at(&b, [-8.0, 45.5, 8.0]);
        blend(&b, Blend::Round, &[foot], &[2.0], &[], Corners::Filled).unwrap();
    }
    let slot = make_box([-12.4505, 45.5, -1.0], [2.0, 3.5, 10.0]).unwrap();
    boolean::boolean(b, slot, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The slot wall's front edge (x = -10.4505, y = 48, z 0 to 8) rounded `r`.
fn round_slot_front_edge(b: &Body, r: f64) -> Result<Blended> {
    let e = edge_at(b, [-10.4505, 48.0, 4.0]);
    blend(b, Blend::Round, &[e], &[r], &[], Corners::Filled)
}

/// tangency-labs/solidcraft#3462: the round's top End sits on the strip of flat top, whose
/// edge on the front face is 0.4505 long and ends where the strip runs on smoothly into the
/// concave round rising over it. Past a radius of 0.4505 the front rail passes that end and
/// stops on the edge's line continued, inside the front face, short of the round's arc; the
/// global merge used to leave the front face uncut (status 1001, `trim_leaks`), so the round
/// was refused by size. The End now ends that rail on the edge between the front face and the
/// rising round (#23834), so 0.5 and 1 build with or without the app's fixes, to the same body.
///
/// Removed volume, closed form: the round's section (1 - pi/4) r^2 along the edge's height 8,
/// plus the sliver of the foot's round of 2 (centre x = -10, z = 10) above the top z = 8 that
/// the round's cylinder (axis x = -10.4505 + r, y = 48 - r) cuts off where it overlaps it,
/// for x from -10 to -10.4505 + r: the round's depth into the front face at x,
/// d(x) = r - sqrt(r^2 - (r - (x + 10.4505))^2), times the foot round's height there,
/// h(x) = 2 - sqrt(4 - (x + 10)^2). Both factors are smooth on that span (d and h vanish to
/// second order at its ends), so a midpoint sum is exact to far below the 1e-9 asked.
/// 0.45 stays short of the rising round (no sliver), and with the riser's foot left square
/// (no rising face) 0.5 and 1 build to the convex round's volume alone.
#[test]
fn a_round_whose_end_rail_stops_short_of_its_face_cuts_the_rising_round() {
    let removed = |r: f64| (1.0 - std::f64::consts::FRAC_PI_4) * r * r * 8.0;
    let sliver = |r: f64| {
        let (x0, lo) = (-10.4505_f64, -10.0_f64);
        let hi = x0 + r;
        if hi <= lo {
            return 0.0;
        }
        let n = 200_000;
        let step = (hi - lo) / f64::from(n);
        (0..n)
            .map(|i| {
                let x = lo + (f64::from(i) + 0.5) * step;
                let t = r - (x - x0);
                let d = r - det::sqrt((r * r - t * t).max(0.0));
                let u = x + 10.0;
                let h = 2.0 - det::sqrt((4.0 - u * u).max(0.0));
                d * h * step
            })
            .sum::<f64>()
    };
    for rig in [false, true] {
        if rig {
            session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
        } else {
            session::set_thread_fixes([]).unwrap();
        }
        for (square_foot, rs) in [(false, &[0.45, 0.5, 1.0][..]), (true, &[0.5, 1.0][..])] {
            for &r in rs {
                let b = slot_beside_a_rounded_riser(square_foot);
                let before = b.volume(1e-12).unwrap();
                round_slot_front_edge(&b, r).unwrap();
                let at = format!("rig {rig} square foot {square_foot} r {r}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{at}");
                assert_eq!(b.solid_count().unwrap(), 1, "{at}");
                let cut = removed(r) + if square_foot { 0.0 } else { sliver(r) };
                let v = b.volume(1e-12).unwrap();
                assert!(rel(v, before - cut) < 1e-9, "{at}: {v}");
            }
        }
    }
}

/// #18506's design, the body as the app hands it to the kernel (`tests/data`): a body revolved
/// about z from an arc through (0, 0), (t, 12.5) and (0, 25) in xz (t = 13.312991699359163),
/// so its circle is centred at (m, 12.5) with m = (t^2 - 12.5^2) / (2 t) and radius R = t - m,
/// with a slot |x| <= 7, z <= 4.5 cut through it along y. The rounds are on the three edges
/// where the slot's walls meet the revolved face: the x = -7 wall's in one piece, the x = 7
/// wall's in two halves (split at the revolve's seam). In the section y = 0, square to the
/// edges, the ball of radius r touches the wall x = 7 and the circle from inside: its centre
/// (7 + r, zc) with (7 + r - m)^2 + (zc - 12.5)^2 = (R - r)^2, and its contact on the wall at
/// height zc. That contact reaches the slot's ceiling z = 4.5 at
/// r = (R^2 - 8^2 - (7 - m)^2) / (2 (R + 7 - m)) = (43.25 + 14 m) / (2 (R + 7 - m)) = 1.44861369;
/// zc is 4.4799 at r = 1.44, 4.5032 at 1.45 and 5.9169 at 2 (the report's size).
/// A round of 1.44 builds. One of 1.45 or 2 would run off the wall over the ceiling all along
/// the edge: it is refused as too large, naming the largest size that builds, that limit less
/// the kernel's fit margin (a thousand of the edge's tolerance, 1e-5: 0.01), with the body
/// untouched, and a round of that size builds. Before, the one-piece edge's trace found no point to start from
/// (status 1001), its ends' sections both off the wall.
#[test]
fn rounds_on_a_slots_walls_in_a_revolved_body_stop_at_its_ceiling() {
    all_fixes();
    let load = || {
        Body::from_smb(
            include_bytes!("data/issue_18506_slot_in_revolved_body_from_the_app.smb").to_vec(),
            false,
        )
        .unwrap()
    };
    let t: f64 = 13.312_991_699_359_163;
    let m = (t * t - 12.5 * 12.5) / (2.0 * t);
    let big_r = t - m;
    let limit = (43.25 + 14.0 * m) / (2.0 * (big_r + 7.0 - m));
    assert!((limit - 1.448_613_690_711_697).abs() < 1e-12, "{limit}");
    // the three edges at points on them: the x = -7 wall's at y = 0, the x = 7 wall's halves
    // at y = -+4.13
    let picks = [
        [-7.0, 0.0, 1.624_141_863_614_358_5],
        [7.0, -4.129_249_983_479_100_5, 2.350_600_328_901_952],
        [7.0, 4.129_249_983_479_099, 2.350_600_328_901_951],
    ];
    let round = |b: &Body, picked: &[[f64; 3]], r: f64| {
        let edges = pick::edges(b, picked, 1e-3).unwrap().unwrap();
        assert_eq!(edges.len(), picked.len(), "r {r}");
        blend_with(
            b,
            Blend::Round,
            &edges,
            &vec![r; edges.len()],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
    };
    let builds = |picked: &[[f64; 3]], r: f64| {
        let b = load();
        let before = b.volume(1e-12).unwrap();
        round(&b, picked, r).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
        assert!(b.volume(1e-12).unwrap() < before, "r {r}");
    };
    builds(&picks, 1.44);
    let mut named = Vec::new();
    // the three edges, and the one-piece edge alone at the report's size
    for (picked, r) in [(&picks[..], 1.45), (&picks[..], 2.0), (&picks[..1], 2.0)] {
        let b = load();
        let before = b.volume(1e-12).unwrap();
        let size = match round(&b, picked, r) {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                why: Some(RoomReason::RailLeavesFace),
                ..
            }) => size,
            other => panic!("r {r}: not the sized refusal: {other:?}"),
        };
        assert!((size - (limit - 0.01)).abs() < 1e-9, "r {r}: {size}");
        assert_eq!(
            b.volume(1e-12).unwrap().to_bits(),
            before.to_bits(),
            "r {r}"
        );
        named.push(size);
    }
    builds(&picks, named[0]);
}

/// The part of T-4583 (tickets.solidcraft.io/t/4583): the prism of (0, 0), (200, 0), (100, 100),
/// (0, 100), 100 tall, its top front edge (y = 0, z = 100) rounded 90. That round leaves a strip
/// of top 10 wide (90 <= y <= 100), and the slanted face x + y = 200 meets, in one smooth chain,
/// the front face below the round (a vertical edge, z 0 to 10), the round (an arc of plane and
/// cylinder) and the strip (the top edge from (110, 90, 100) to (100, 100, 100)).
fn slanted_block_after_a_big_round() -> Body {
    let b = prism(
        &[(0.0, 0.0), (200.0, 0.0), (100.0, 100.0), (0.0, 100.0)],
        100.0,
    );
    let e = edge_at(&b, [100.0, 0.0, 100.0]);
    blend(&b, Blend::Round, &[e], &[90.0], &[], Corners::Filled).unwrap();
    b
}

/// T-4583: the chain of the slanted face's three edges rounded `r`.
fn round_the_slanted_chain(b: &Body, r: f64) -> Result<Blended> {
    let h = 45.0 * std::f64::consts::SQRT_2;
    let picked = [
        [110.0 + h, 90.0 - h, 10.0 + h],
        [200.0, 0.0, 5.0],
        [105.0, 95.0, 100.0],
    ];
    let edges = pick::edges(b, &picked, 1e-3).unwrap().unwrap();
    assert_eq!(edges.len(), 3, "r {r}");
    blend(b, Blend::Round, &edges, &[r; 3], &[], Corners::Filled)
}

/// T-4583: the ball of radius r on the top edge, at its point with y = `y_e`, touches the strip's
/// plane at `y_e` - r / sqrt 2 (its section square to the edge, which runs along (-1, 1, 0), is
/// the right-angle corner of the slanted face and the strip). It touches the strip itself
/// (y >= 90) somewhere along the edge only while 100 - r / sqrt 2 >= 90: r <= 10 sqrt 2. Past
/// that the round's rail lies past the strip's smooth edge with the 90 round all along, over the
/// 90 round; but the round's end at (100, 100, 100) is cut off by the back face y = 100, which
/// does not meet the 90 round (the strip lies between them), so the round has no face to end on
/// there. It is refused as too large, naming a size under that limit by less than the kernel's
/// fit margin (a thousand of the edge's tolerance, 1e-5: 0.01), the one a search for the largest
/// takes next under the limit, with the body untouched, and a round of that size
/// builds. The limit is found by bisection on the ball's radius, a contact counting as off the
/// strip once it lies past the strip's edge by more than the body's tolerance (at most 1e-4), so
/// it is 10 sqrt 2 or up to sqrt 2 times that tolerance more. Before, 14.2 to 30 failed in the
/// corner at that end with status 1001 ("Corner Edge Computation Failure"), and 35 and up were
/// refused as cutting the part in pieces, naming 34.4 to 35.4, which failed too.
#[test]
fn a_chain_round_that_rolls_onto_a_round_its_end_face_misses_names_the_size_that_builds() {
    all_fixes();
    let limit = 10.0 * std::f64::consts::SQRT_2;
    let builds = |r: f64| {
        let b = slanted_block_after_a_big_round();
        let before = b.volume(1e-12).unwrap();
        round_the_slanted_chain(&b, r).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
        assert!(b.volume(1e-12).unwrap() < before, "r {r}");
    };
    builds(14.0);
    let mut named = Vec::new();
    for r in [15.0, 30.0, 60.0] {
        let b = slanted_block_after_a_big_round();
        let before = b.volume(1e-12).unwrap();
        let size = match round_the_slanted_chain(&b, r) {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                why: Some(RoomReason::RailLeavesFace),
                ..
            }) => size,
            other => panic!("r {r}: not the sized refusal: {other:?}"),
        };
        // the size next under the limit that a search for the largest takes (its steps are
        // 0.01 for these rounds): 14.14, within the margin of the limit (#27832: the refusal
        // named the limit less the margin, 14.13, and the search then built 14.14)
        assert!(limit - 0.01 < size && size < limit, "r {r}: {size}");
        assert!((size - 14.14).abs() < 1e-9, "r {r}: {size}");
        assert_eq!(
            b.volume(1e-12).unwrap().to_bits(),
            before.to_bits(),
            "r {r}"
        );
        named.push(size);
    }
    builds(named[0]);
}

/// solidcore#3553 (the shape of #26589): a 20 x 40 x 3 plate with 2 mm plan corners, its top
/// edge rounded 1 (cylinders along the sides, tori at the corners), then cut flat at z 2.4; with
/// `holes`, fifteen holes of radius 1 through it, x = -3, 0, 3 and y = -12 to 12 by 6. The
/// crease between the flat top and the narrow strip of the r 1 round left below it (z 2.0 to
/// 2.4) lies 9 + sqrt(1 - 0.4^2) = 9.9165 from the plate's middle along the long sides. Along
/// those sides its round fits only while the ball touching the top at z 2.4 touches the strip
/// above its lower edge: r <= 0.4. The holes' rims are edges of the top face at least 5 from
/// the crease.
fn plate_with_cut_round_top(holes: bool) -> Body {
    let b = make_box([-10.0, -20.0, 0.0], [20.0, 40.0, 3.0]).unwrap();
    let uprights = [
        [10.0, 20.0, 1.5],
        [-10.0, 20.0, 1.5],
        [-10.0, -20.0, 1.5],
        [10.0, -20.0, 1.5],
    ];
    let edges = pick::edges(&b, &uprights, 1e-3).unwrap().unwrap();
    blend(&b, Blend::Round, &edges, &[2.0; 4], &[], Corners::Filled).unwrap();
    let d = std::f64::consts::SQRT_2;
    let top = [
        [0.0, 20.0, 3.0],
        [0.0, -20.0, 3.0],
        [10.0, 0.0, 3.0],
        [-10.0, 0.0, 3.0],
        [8.0 + d, 18.0 + d, 3.0],
        [-8.0 - d, 18.0 + d, 3.0],
        [-8.0 - d, -18.0 - d, 3.0],
        [8.0 + d, -18.0 - d, 3.0],
    ];
    let edges = pick::edges(&b, &top, 1e-3).unwrap().unwrap();
    blend(&b, Blend::Round, &edges, &[1.0; 8], &[], Corners::Filled).unwrap();
    let cut = make_box([-15.0, -25.0, 0.0], [30.0, 50.0, 2.4]).unwrap();
    let mut b = boolean::boolean(b, cut, BooleanOp::Intersect)
        .unwrap()
        .unwrap();
    if holes {
        for x in [-3.0, 0.0, 3.0] {
            for y in [-12.0, -6.0, 0.0, 6.0, 12.0] {
                let hole = make_cylinder([x, y, -1.0], 1.0, 5.0).unwrap();
                b = boolean::boolean(b, hole, BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
            }
        }
    }
    b
}

/// The crease's loop (its four straight edges and four arcs) on [`plate_with_cut_round_top`]
/// rounded `r`.
fn round_the_crease(b: &Body, r: f64) -> Result<Blended> {
    let x = 9.0 + det::sqrt(1.0 - 0.16);
    let d = (1.0 + det::sqrt(1.0 - 0.16)) * std::f64::consts::FRAC_1_SQRT_2;
    let picked = [
        [x, 0.0, 2.4],
        [-x, 0.0, 2.4],
        [0.0, x + 10.0, 2.4],
        [0.0, -x - 10.0, 2.4],
        [8.0 + d, 18.0 + d, 2.4],
        [-8.0 - d, 18.0 + d, 2.4],
        [-8.0 - d, -18.0 - d, 2.4],
        [8.0 + d, -18.0 - d, 2.4],
    ];
    let edges = pick::edges(b, &picked, 1e-3).unwrap().unwrap();
    assert_eq!(edges.len(), 8, "r {r}");
    blend(b, Blend::Round, &edges, &[r; 8], &[], Corners::Filled)
}

/// The crease round of `r` on [`plate_with_cut_round_top`] (with or without `holes`), refused
/// as larger than its faces, its rail leaving the face it rolls on: the size it names and the
/// polls the refusal made (counted by its token), after checking it left the body untouched.
fn crease_refused(holes: bool, r: f64) -> (f64, u64) {
    let b = plate_with_cut_round_top(holes);
    let before = b.volume(1e-12).unwrap();
    let counted = cancel::CancelToken::after_polls(u64::MAX);
    // the kernel's refusal alone: the one blend of its estimate a refusal then builds is not
    // the search this counts
    let refused = cancel::within(&counted, || {
        with_estimated_sizes(|| round_the_crease(&b, r))
    });
    let size = match refused {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why: Some(RoomReason::RailLeavesFace),
            ..
        }) => size,
        other => panic!("holes {holes}: not the sized refusal: {other:?}"),
    };
    assert_eq!(b.volume(1e-12).unwrap().to_bits(), before.to_bits());
    (size, counted.polls().unwrap())
}

/// solidcore#3553: the crease round too large for the strip is refused as larger than its
/// faces, naming a size below the sides' 0.4 at which the round builds. Sizing it looks, at
/// points along each edge of the faces the rounds roll on, for the ball through each that
/// touches the other face, each step of that search a drop polling the kernel. The holes' rims
/// lie further from the strip than any ball up to twice the radius reaches: at their points the
/// search stops after one drop, where it made 34 (on a free-form part each a global solve: the
/// refusal of T-5013 spent 25 s in them). The holes are the same
/// refusal with fifteen more rims on the face the rounds roll on; the polls they add, counted
/// (never timed), are bounded at about twice what they add now, 107 a hole; they added 573 a
/// hole before.
#[test]
fn a_crease_round_too_large_for_a_narrow_strip_is_refused_with_few_polls() {
    all_fixes();
    let (size, plain) = crease_refused(false, 0.5);
    let (on_perforated, polls) = crease_refused(true, 0.5);
    assert!(size > 0.0 && size < 0.4, "{size}");
    assert_eq!(on_perforated.to_bits(), size.to_bits());
    assert!(
        polls <= plain + 15 * 250,
        "the holes added {} polls to the refusal",
        polls.saturating_sub(plain)
    );
    for holes in [false, true] {
        let b = plate_with_cut_round_top(holes);
        let before = b.volume(1e-12).unwrap();
        round_the_crease(&b, size).unwrap();
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "holes {holes}"
        );
        assert_eq!(b.solid_count().unwrap(), 1, "holes {holes}");
        assert!(b.volume(1e-12).unwrap() < before, "holes {holes}");
    }
}

/// A 40 x 60 x 20 block with a boss of radius 2.5 and height 10 on its top, centred 4 in from
/// its +x side and 4.5 from its -y side (SolidCraft T-823's part).
fn boss_near_the_rim() -> Body {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    built(|k| {
        let block = create_box(k, Vec3::new(0.0, 0.0, 0.0), 40.0, 60.0, 20.0)?;
        let boss = create_cylinder(k, Vec3::new(36.0, 4.5, 20.0), 2.5, 10.0)?;
        boolean_union(k, block, boss)
    })
}

/// Owner 2026-12-06 (overflow builds): the boss's foot round rolls on the top out
/// to 2.5 + r from the axis, past the +x side's rim (4 from the axis) and, at r 4, past the -y
/// side's too (4.5 from it). The round keeps its surface, and each side, a plane, is continued
/// up into the void to trim it: the whole ring less what lies past the sides. Pappus: the ring
/// adds 2 pi A (2.5 + c r), A = (1 - pi/4) r^2 its section, c = (10 - 3 pi) / (3 (4 - pi)) its
/// centroid's offset from the foot over r. What lies past the sides is the integral over rho of
/// the section's height at rho, r - sqrt(r^2 - (rho - 2.5 - r)^2), times rho and the angle of
/// the circle of radius rho past them, 2 acos(4 / rho) + 2 acos(4.5 / rho) less the arc past
/// both, by quadrature (4e5 midpoints): 0.019653711339 at r 2 (past x = 40 only) and
/// 4.564410213605 at r 4. Before, the kernel refused both as a concave overflow.
#[test]
fn a_boss_foot_round_past_the_blocks_rim_is_trimmed_by_its_sides() {
    all_fixes();
    let pi = std::f64::consts::PI;
    for (r, past_the_sides) in [(2.0, 0.019_653_711_339), (4.0, 4.564_410_213_605)] {
        let b = boss_near_the_rim();
        let base = volume(&b);
        assert!(rel(base, 48_000.0 + pi * 2.5 * 2.5 * 10.0) < 1e-9, "{base}");
        let foot = edge_at(&b, [33.5, 4.5, 20.0]);
        let ring = 2.0
            * pi
            * (1.0 - pi / 4.0)
            * r
            * r
            * (2.5 + (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi)) * r);
        let want = base + ring - past_the_sides;
        blend(&b, Blend::Round, &[foot], &[r], &[], Corners::Filled).unwrap();
        let v = volume(&b);
        assert!((v - want).abs() < 1e-6, "r {r}: {v} vs {want}");
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "r {r}: the rounded body is valid"
        );
    }
}

/// SolidCraft #32172: a boss of radius 5 hangs 0.5 over one side of a plate and stands 0.5 from
/// the side beside it, which its foot's blend runs past. Where the boss's seam (at +x) splits
/// what is left of the foot, the blend was refused; over +x, where the seam is off the plate, it
/// was built. The blend is cut off at both sides: what it adds is the integral, over the distance
/// rho from the boss's axis, of the section's height times rho and the angle of the circle of
/// radius rho over the plate, by midpoints. The two sides' parts of that circle do not meet
/// below rho = 7.1. The boss flush with the side (`over` 0) is refused in pieces only at +x,
/// where its seam ends on that side.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_boss_foot_blend_past_two_sides_builds_whichever_side_the_boss_hangs_over() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    const N: u32 = 100_000;
    all_fixes();
    let pi = std::f64::consts::PI;
    let past = |side: f64, rho: f64| {
        if rho > side {
            2.0 * det::acos(side / rho)
        } else {
            0.0
        }
    };
    // how far the blend reaches along the plate and up the boss
    for (kind, size, up) in [
        (Blend::Round, 1.0, 1.0),
        (Blend::Round, 2.0, 2.0),
        (Blend::Round, 0.8, 0.8),
        (Blend::Round, 1.5, 1.5),
        (Blend::Chamfer, 0.8, 0.8),
        (Blend::Chamfer, 1.5, 1.5),
        (Blend::Chamfer, 1.0, 1.5),
    ] {
        for over in [0.5, 0.0] {
            let step = size / f64::from(N);
            let want: f64 = (0..N)
                .map(|i| {
                    let d = (f64::from(i) + 0.5) * step;
                    let height = if kind == Blend::Round {
                        size - det::sqrt(size * size - (size - d) * (size - d))
                    } else {
                        up * (1.0 - d / size)
                    };
                    let rho = 5.0 + d;
                    height * rho * (2.0 * pi - past(5.0 - over, rho) - past(5.5, rho)) * step
                })
                .sum();
            let out = 25.0 + over;
            for (x, y) in [(out, -24.5), (-out, -24.5), (24.5, out), (24.5, -out)] {
                let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 20.0]).unwrap();
                let boss = make_cylinder([x, y, 20.0], 5.0, 10.0).unwrap();
                let b = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
                // the foot over the plate: one edge, or the seam's two pieces
                let mut foot: Vec<usize> = [(0.8, 0.6), (-0.8, 0.6), (0.8, -0.6), (-0.8, -0.6)]
                    .into_iter()
                    .map(|(c, s)| [x + 5.0 * c, y + 5.0 * s, 20.0])
                    .filter(|p| p[0].abs() < 30.0 && p[1].abs() < 30.0)
                    .map(|p| edge_at(&b, p))
                    .collect();
                foot.sort_unstable();
                foot.dedup();
                let before = volume(&b);
                let case = format!("{kind:?} {size} x {up} at {x}, {y}");
                if size == up {
                    let sizes = vec![size; foot.len()];
                    blend(&b, kind, &foot, &sizes, &[], Corners::Filled).map(|_| ())
                } else {
                    let up = ChamferSecond::Distance(up);
                    chamfer_sides_facing(&b, &foot, size, up, [0.0, 0.0, 1.0])
                }
                .unwrap_or_else(|e| panic!("{case}: {e:?}"));
                let added = volume(&b) - before;
                assert!((added - want).abs() < 1e-5, "{case}: {added} vs {want}");
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case}");
            }
        }
    }
}

/// SolidCraft #32172's cone boss: radius 5 at its foot to 3 at its top, 10 high, in the same four
/// places, its foot rounded at 1.5. The wall leans in by `lean` = 0.2 per unit of height, so the
/// round's centre is r (sqrt(1 + lean^2) - lean) out from the foot and it leaves the wall inside
/// the foot's circle, r / sqrt(1 + lean^2) in from its centre. What it adds is the same integral
/// with the section's height taken between the round and the wall or the plate, whichever is
/// higher. The section starts 4.76 from the axis and ends 6.23 from it, so it is past the near
/// side (4.5) throughout and the two sides' parts of the circle do not meet (below 7.1).
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_cone_boss_foot_round_past_two_sides_builds_whichever_side_the_boss_hangs_over() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    const N: u32 = 100_000;
    all_fixes();
    let pi = std::f64::consts::PI;
    let past = |side: f64, rho: f64| {
        if rho > side {
            2.0 * det::acos(side / rho)
        } else {
            0.0
        }
    };
    let (r, lean) = (1.5, (5.0 - 3.0) / 10.0);
    let slant = det::sqrt(1.0 + lean * lean);
    let centre = 5.0 + r * (slant - lean);
    let start = centre - r / slant;
    let step = (centre - start) / f64::from(N);
    let want: f64 = (0..N)
        .map(|i| {
            let rho = start + (f64::from(i) + 0.5) * step;
            let round = r - det::sqrt(r * r - (centre - rho) * (centre - rho));
            let height = round - ((5.0 - rho) / lean).max(0.0);
            height * rho * (2.0 * pi - past(4.5, rho) - past(5.5, rho)) * step
        })
        .sum();
    for (x, y) in [(25.5, -24.5), (-25.5, -24.5), (24.5, 25.5), (24.5, -25.5)] {
        let plate = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, 20.0]).unwrap();
        let boss = make_cone([x, y, 20.0], 5.0, 3.0, 10.0).unwrap();
        let b = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
        // the foot over the plate: one edge, or the seam's two pieces
        let mut foot: Vec<usize> = [(0.8, 0.6), (-0.8, 0.6), (0.8, -0.6), (-0.8, -0.6)]
            .into_iter()
            .map(|(c, s)| [x + 5.0 * c, y + 5.0 * s, 20.0])
            .filter(|p| p[0].abs() < 30.0 && p[1].abs() < 30.0)
            .map(|p| edge_at(&b, p))
            .collect();
        foot.sort_unstable();
        foot.dedup();
        let before = volume(&b);
        let case = format!("cone boss, round {r} at {x}, {y}");
        let sizes = vec![r; foot.len()];
        blend(&b, Blend::Round, &foot, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        let added = volume(&b) - before;
        assert!((added - want).abs() < 1e-5, "{case}: {added} vs {want}");
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{case}");
    }
}

/// The area two circles of radii `a` and `b`, their centres `d` apart, have in common, the
/// first not round the second.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn common_area(a: f64, b: f64, d: f64) -> f64 {
    if d + a <= b {
        return std::f64::consts::PI * a * a;
    }
    if a + b <= d {
        return 0.0;
    }
    let half_angle = |a: f64, b: f64| det::acos((d * d + a * a - b * b) / (2.0 * d * a));
    let kite = (a + b - d) * (d + a - b) * (d - a + b) * (a + b + d);
    a * a * half_angle(a, b) + b * b * half_angle(b, a) - 0.5 * det::sqrt(kite)
}

/// SolidCraft #31899: the foot of a boss on the top of a part whose round wall leans, chamfered
/// and rounded wider than the room to the rim: a truncated cone narrower or wider at its top
/// than at its base, and a tapered hole. The wall, a cone, is continued up into the void as an
/// upright one is (#31695) and trims the blend. What the blend adds is the integral over the
/// height `u` of the circle about the boss's axis that its section reaches to, as far as it
/// lies over the part, less the boss's own; by midpoints over `s`, `u = size s^2`. Before, a
/// wall that leans was refused; then still one that leans in over the top, by a blend that passes
/// its rim by little.
#[test]
fn a_boss_foot_blend_past_a_leaning_walls_rim_is_trimmed_by_that_wall() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    const N: u32 = 100_000;
    all_fixes();
    let pi = std::f64::consts::PI;
    let cone = |base, top| make_cone([0.0; 3], base, top, 15.0).unwrap();
    let cut = |a, b| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let plate = || make_cylinder([0.0; 3], 40.0, 15.0).unwrap();
    // the part, its wall's radius at the top and what that gains per height, whether the part
    // lies inside the wall, the boss's radius and its axis's distance from the wall's
    let parts = [
        (
            "narrowing",
            cone(30.0, 25.0),
            25.0,
            -1.0 / 3.0,
            true,
            17.5,
            6.5,
        ),
        ("widening", cone(22.0, 25.0), 25.0, 0.2, true, 17.5, 6.5),
        ("near a point", cone(1.0, 25.0), 25.0, 1.6, true, 17.5, 6.5),
        (
            "hole widening",
            cut(plate(), cone(7.0, 10.0)),
            10.0,
            0.2,
            false,
            8.0,
            19.0,
        ),
        (
            "hole narrowing",
            cut(plate(), cone(13.0, 10.0)),
            10.0,
            -0.2,
            false,
            8.0,
            19.0,
        ),
    ];
    let mut wrong = Vec::new();
    for (name, part, rim, lean, inside, radius, off) in parts {
        let over = |rho: f64, u: f64| {
            let common = common_area(rho, rim + lean * u, off);
            if inside {
                common
            } else {
                pi * rho * rho - common
            }
        };
        // the boss along x and along y: its seam over the rim, and clear of it
        for at in [[off, 0.0, 15.0], [0.0, off, 15.0]] {
            let boss = make_cylinder(at, radius, 25.0).unwrap();
            let body = boolean(part.copy().unwrap(), boss, BooleanOp::Union)
                .unwrap()
                .unwrap();
            let base = volume(&part) + pi * radius * radius * 25.0;
            let foot = edge_at(&body, [at[0], at[1] - radius, 15.0]);
            for size in [1.1, 1.2, 1.5, 1.9, 2.0, 3.0] {
                for kind in [Blend::Chamfer, Blend::Round] {
                    let b = body.copy().unwrap();
                    let case = format!("{name} {at:?} {kind:?} {size}");
                    if let Err(e) = blend(&b, kind, &[foot], &[size], &[], Corners::Filled) {
                        wrong.push(format!("{case}: {e}"));
                        continue;
                    }
                    let added: f64 = (0..N)
                        .map(|i| {
                            let s = (f64::from(i) + 0.5) / f64::from(N);
                            let u = size * s * s;
                            let in_from_the_rail = match kind {
                                Blend::Chamfer => u,
                                _ => det::sqrt(u * (2.0 * size - u)),
                            };
                            let rho = radius + size - in_from_the_rail;
                            (over(rho, u) - over(radius, u)) * 2.0 * size * s
                        })
                        .sum();
                    let want = base + added / f64::from(N);
                    let v = volume(&b);
                    if rel(v, want) > 1e-8 || !b.check(CheckLevel::All).unwrap().is_valid() {
                        wrong.push(format!("{case}: {v} vs {want}, or not valid"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// An 80 x 60 x 30 block with a 50 x 30 pocket 18 deep in its top, the pocket's four upright
/// edges rounded to `corner`.
fn pocket_with_round_corners(corner: f64) -> Body {
    pocket_with_round_corners_at(1.0, corner)
}

/// [`pocket_with_round_corners`] with every length times `scale`, the corners rounded to
/// `corner` (not scaled).
fn pocket_with_round_corners_at(scale: f64, corner: f64) -> Body {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::create_box;
    let s = scale;
    let b = built(|k| {
        let block = create_box(k, Vec3::new(0.0, 0.0, 0.0), 80.0 * s, 60.0 * s, 30.0 * s)?;
        let pocket = create_box(
            k,
            Vec3::new(15.0 * s, 15.0 * s, 12.0 * s),
            50.0 * s,
            30.0 * s,
            18.0 * s,
        )?;
        boolean_difference(k, block, pocket)
    });
    let uprights: Vec<usize> = [[15.0, 15.0], [65.0, 15.0], [15.0, 45.0], [65.0, 45.0]]
        .iter()
        .map(|&[x, y]| edge_at(&b, [x * s, y * s, 21.0 * s]))
        .collect();
    blend(&b, Blend::Round, &uprights, &[corner], &[], Corners::Filled).unwrap();
    b
}

/// The pocket's floor rounded to 4 all round, its corners rounded to `corner` >= 4 first
/// (#29989). Around each corner the floor round is a quarter of a torus about the corner's
/// axis whose ball centre runs at `corner - 4` from it, so its rail on the floor is an arc of
/// that radius: at 4.00002 its ends are 2.83e-5 apart, more than the part's resolution of two
/// tolerances (2e-5). By hand, with k = 1 - pi/4 the round's section over r^2: the block less
/// the pocket; 4 corner rounds of k c^2 x 18; the floor round k r^2 along the straight floor
/// edges (2 (50 - 2c) + 2 (30 - 2c)); and per corner, Pappus over a quarter turn, the section
/// k r^2 at its centroid c - r (5/6 - pi/4) / k from the axis. That formula gives the volumes
/// the release builds for corners 4, 4.0001, 4.001 and 4.01 to within 5e-10. The same part
/// at a tenth and a hundredth of the size (floor round 0.4 and 0.04, every length scaled,
/// the tolerance not) has corner tori of the same 2e-5 to 5e-5 major radius at smaller
/// coordinates: corners 0.40002 and 0.04002, 0.04003, 0.04005 are in the same band.
#[test]
fn a_pocket_floor_round_meets_corner_rounds_a_hair_wider_than_it() {
    all_fixes();
    let rows: [(f64, &[f64]); 3] = [
        (1.0, &[4.0, 4.00002, 4.00005, 4.0001]),
        (0.1, &[0.4, 0.40002, 0.4001]),
        (0.01, &[0.04, 0.04002, 0.04003, 0.04005, 0.0401]),
    ];
    for (s, corners) in rows {
        for &corner in corners {
            assert_floor_round_builds(s, corner, 0.0);
        }
    }
}

/// The floor round of `4 scale` on the pocket with its corners rounded to `corner` builds, is
/// valid and has the volume by hand of
/// [`a_pocket_floor_round_meets_corner_rounds_a_hair_wider_than_it`], to 1e-6 scale^3 and
/// `closed`.
fn assert_floor_round_builds(s: f64, corner: f64, closed: f64) {
    let pi = std::f64::consts::PI;
    let k = 1.0 - pi / 4.0;
    let r = 4.0 * s;
    let b = pocket_with_round_corners_at(s, corner);
    let d = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let floor: Vec<usize> = [
        [40.0 * s, 15.0 * s],
        [40.0 * s, 45.0 * s],
        [15.0 * s, 30.0 * s],
        [65.0 * s, 30.0 * s],
        [15.0 * s + d, 15.0 * s + d],
        [15.0 * s + d, 45.0 * s - d],
        [65.0 * s - d, 15.0 * s + d],
        [65.0 * s - d, 45.0 * s - d],
    ]
    .iter()
    .map(|&[x, y]| {
        // the corner arcs' middles lie at corner (1 - 1/sqrt 2) in from both walls
        let (x, y) = if (x - 40.0 * s).abs() < s || (y - 30.0 * s).abs() < s {
            (x, y)
        } else {
            let e = corner * (1.0 - std::f64::consts::FRAC_1_SQRT_2) - d;
            (
                x + if x < 40.0 * s { e } else { -e },
                y + if y < 30.0 * s { e } else { -e },
            )
        };
        edge_at(&b, [x, y, 12.0 * s])
    })
    .collect();
    blend(&b, Blend::Round, &floor, &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("scale {s} corner {corner}: {e}"));
    let want = (80.0 * 60.0 * 30.0 - 50.0 * 30.0 * 18.0) * s * s * s
        + 4.0 * k * corner * corner * 18.0 * s
        + k * r * r * (2.0 * (50.0 * s - 2.0 * corner) + 2.0 * (30.0 * s - 2.0 * corner))
        + 4.0 * (pi / 2.0) * r * r * (k * corner - r * (5.0 / 6.0 - pi / 4.0));
    let v = volume(&b);
    assert!(
        (v - want).abs() < 1e-6 * s * s * s + closed,
        "scale {s} corner {corner}: {v} vs {want}"
    );
    assert!(
        b.check(CheckLevel::All).unwrap().is_valid(),
        "scale {s} corner {corner}: the rounded body is valid"
    );
}

/// The floor edges of [`pocket_with_round_corners`]: its four sides and four corner arcs.
fn floor_edges(b: &Body, corner: f64) -> Vec<usize> {
    let d = corner * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    [
        [40.0, 15.0],
        [40.0, 45.0],
        [15.0, 30.0],
        [65.0, 30.0],
        [15.0 + d, 15.0 + d],
        [15.0 + d, 45.0 - d],
        [65.0 - d, 15.0 + d],
        [65.0 - d, 45.0 - d],
    ]
    .iter()
    .map(|&[x, y]| edge_at(b, [x, y, 12.0]))
    .collect()
}

/// #29989: the floor round that builds only once its refusal is held back, cancelled at
/// nineteen points spread over its work: each stops there, as `Cancelled`, with the body as it
/// was. The token is polled once more, by the session as the call returns; a cancel taken for
/// the held refusal went on to search for a size that builds.
///
/// The work is counted on a warmed run. Work kept between calls in one process makes the first
/// round of a process longer than the ones after it (about a tenth more polls), so a count taken
/// on it would put the late cancels past the end of the later rounds' work. Two warmed rounds
/// must poll alike, or the points would not be where they are meant to be.
#[test]
fn a_pocket_floor_round_cancelled_while_its_refusal_is_held_is_cancelled() {
    all_fixes();
    let corner = 4.00002;
    let round = |token: &cancel::CancelToken| {
        let b = pocket_with_round_corners(corner);
        let before = volume(&b);
        let floor = floor_edges(&b, corner);
        let made = cancel::within(token, || {
            blend(&b, Blend::Round, &floor, &[4.0], &[], Corners::Filled)
        });
        (made, volume(&b).to_bits() == before.to_bits())
    };
    let count = || {
        let counted = cancel::CancelToken::after_polls(u64::MAX);
        let (built, unchanged) = round(&counted);
        built.unwrap();
        assert!(!unchanged, "the round is in the body");
        counted.polls().unwrap()
    };
    count();
    let polls = count();
    assert_eq!(count(), polls, "two warmed rounds poll alike");
    let mut late = false;
    for part in 1..20 {
        let at = polls * part / 20;
        let token = cancel::CancelToken::after_polls(at);
        let (made, unchanged) = round(&token);
        assert!(
            matches!(made, Err(Error::Cancelled)),
            "cancelled at poll {at} of {polls}: {made:?}"
        );
        assert!(
            unchanged,
            "cancelled at poll {at} of {polls}: the body changed"
        );
        assert_eq!(token.polls(), Some(at + 1), "work after the cancel");
        late |= at * 10 > polls * 9;
    }
    assert!(
        late,
        "a cancel in the last tenth of the work, of {polls} polls"
    );
}

/// #31946: closer still, the floor round's rail round a corner of radius c has its ends
/// sqrt(2) (c - r) apart, within the part's resolution of two tolerances (2e-5) once c - r is
/// under 1.4e-5: its two end vertices are one, the rail the point on the corner's axis, and
/// the round builds there as it does at c = r. It was refused as too large. Rows on both sides
/// of that limit, at seven sizes of the part. Wanted: the volume of
/// [`a_pocket_floor_round_meets_corner_rounds_a_hair_wider_than_it`], within its bound and what
/// closing the rail moves: the arc's centre by e^2 / 2r, e = c - r, over the corners' four
/// quarter-ball patches of 2 pi r^2 in all.
#[test]
fn a_pocket_floor_round_whose_corner_rail_is_a_point_to_the_part_builds() {
    all_fixes();
    for s in [0.005, 0.01, 0.05, 0.1, 0.5, 1.0, 10.0] {
        for e in [1e-7, 3e-7, 1e-6, 5e-6, 1e-5, 1.4e-5, 1.5e-5, 1.8e-5, 2e-5] {
            assert_floor_round_builds(s, 4.0 * s + e, std::f64::consts::PI * e * e * 4.0 * s);
        }
    }
}

/// SolidCraft #31107: an oversize concave round (`r = 50`) on a stepped cylinder pair whose
/// vertical wall is 40 mm tall rolls its wall rail onto the sharp top circular rim (an edge
/// support: a torus offset inward by its minor radius, collapsing onto the rim circle).
/// Sizing the refused round through `fit_size::ball_touching` previously ran 2D global drops
/// on the singular collapsed offset surface (~100+ s in `ci`, ~8-10 s in `--release` and
/// thousands of polls). With the edge support's spine and normal fan evaluated in closed form:
/// - the two-cylinder case is refused as `TooLarge` (`RailLeavesFace`) naming the exact
///   farthest rim point `(12, 14) + 20 * (1, -14) / sqrt(197)` with few polls;
/// - the box + two-cylinder case is refused as `TooLarge` (`CornerNotBuilt`) with few polls;
/// - both leave the body unchanged.
#[test]
fn an_oversize_round_rolled_onto_a_sharp_rim_is_refused_with_few_polls() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    all_fixes();

    let smooth = 0.5 * std::f64::consts::PI / 180.0;

    // 1. Two joined cylinders (short wide r=20 h=20, tall narrow r=10 h=60), fillet r=50.
    {
        let c1 = make_cylinder([12.0, 14.0, 0.0], 20.0, 20.0).unwrap();
        let c2 = make_cylinder([11.0, 28.0, 0.0], 10.0, 60.0).unwrap();
        let body = boolean(c1, c2, BooleanOp::Union).unwrap().unwrap();
        let before = body.volume(1e-12).unwrap();
        let picked = pick::edges(&body, &[[10.0, 20.0, 20.0]], 5.0)
            .unwrap()
            .unwrap();
        let chain = tangent_chain(&body, None, &picked, &[], smooth).unwrap();
        // Measure the pre-session seam cleanup (`chain_off_short_seam_pieces`, run by
        // `solidcore_ops::blend` before constructing `FilletSession`) separately so the
        // poll budget bounds the oversize-round refusal (`FilletSession` + `fit_size`)
        // rather than unrelated seam-join work on `c1`'s cylinder wall.
        let seam_polls = {
            let (mut k, mut copy) = kernel_copy(&body);
            let picked_ids: Vec<_> = chain.members.iter().map(|&i| copy.edge_list()[i]).collect();
            let seam_tok = cancel::CancelToken::after_polls(u64::MAX);
            k.set_cancel_token(seam_tok.clone());
            let sizes = vec![50.0; picked_ids.len()];
            let _ = solidcore::blend::seam_pieces::chain_off_short_seam_pieces(
                &mut k,
                &mut copy,
                &picked_ids,
                &sizes,
                &[],
                solidcore::blend::seam_pieces::PieceLength::Short,
            )
            .unwrap();
            seam_tok.polls().unwrap()
        };
        let counted = cancel::CancelToken::after_polls(u64::MAX);
        let refused = cancel::within(&counted, || {
            with_estimated_sizes(|| {
                blend(
                    &body,
                    Blend::Round,
                    &chain.members,
                    &[50.0],
                    &[],
                    Corners::Filled,
                )
            })
        });
        let face_pt = match refused {
            Err(Error::TooLarge {
                why: Some(RoomReason::RailLeavesFace),
                face: Some(pt),
                ..
            }) => pt,
            other => panic!("cyl+cyl: expected TooLarge(RailLeavesFace), got {other:?}"),
        };
        // Farthest point on c1's top rim (centre (12, 14), r = 20) from c2's axis (11, 28).
        let d = det::sqrt(1.0 + 14.0 * 14.0);
        let want = [12.0 + 20.0 / d, 14.0 - 280.0 / d, 20.0];
        let err = det::sqrt(
            (face_pt[0] - want[0]) * (face_pt[0] - want[0])
                + (face_pt[1] - want[1]) * (face_pt[1] - want[1])
                + (face_pt[2] - want[2]) * (face_pt[2] - want[2]),
        );
        assert!(
            err < 1e-4,
            "cyl+cyl rim point {face_pt:?} vs {want:?} (err {err})"
        );
        let polls = counted.polls().unwrap();
        let refusal_polls = polls.saturating_sub(seam_polls);
        // (refused twice: once as asked, once with the cylinders' seams turned, #41231)
        assert!(
            refusal_polls < 10_000,
            "cyl+cyl refusal made {refusal_polls} polls beyond seam cleanup ({polls} total, {seam_polls} seam)"
        );
        assert_eq!(body.volume(1e-12).unwrap().to_bits(), before.to_bits());
    }

    // 2. Box + both cylinders joined (SolidCraft #31107 case 1), fillet r=50.
    {
        let bx = make_box([0.0, 0.0, 0.0], [20.0, 20.0, 20.0]).unwrap();
        let c1 = make_cylinder([12.0, 14.0, 0.0], 20.0, 20.0).unwrap();
        let c2 = make_cylinder([11.0, 28.0, 0.0], 10.0, 60.0).unwrap();
        let u1 = boolean(bx, c2, BooleanOp::Union).unwrap().unwrap();
        let body = boolean(u1, c1, BooleanOp::Union).unwrap().unwrap();
        let before = body.volume(1e-12).unwrap();
        let picked = pick::edges(&body, &[[10.0, 20.0, 20.0]], 5.0)
            .unwrap()
            .unwrap();
        let chain = tangent_chain(&body, None, &picked, &[], smooth).unwrap();
        let counted = cancel::CancelToken::after_polls(u64::MAX);
        let refused = cancel::within(&counted, || {
            with_estimated_sizes(|| {
                blend(
                    &body,
                    Blend::Round,
                    &chain.members,
                    &[50.0],
                    &[],
                    Corners::Filled,
                )
            })
        });
        assert!(
            matches!(
                refused,
                Err(Error::TooLarge {
                    why: Some(RoomReason::CornerNotBuilt),
                    ..
                })
            ),
            "box+cyl1+cyl2: expected TooLarge(CornerNotBuilt), got {refused:?}"
        );
        let polls = counted.polls().unwrap();
        assert!(polls < 15_000, "box+cyl1+cyl2 refusal made {polls} polls");
        assert_eq!(body.volume(1e-12).unwrap().to_bits(), before.to_bits());
    }
}

/// A tube (radii 3 and 6, z from -10 to 0, revolved so its seam is away from the slot) with a
/// slot x in [5, 7], z in [-4, 0] cut across it: the slot's floor z = -4 is the circle's
/// segment past x = 5, 1 wide at y = 0, closing at |y| = sqrt(11).
fn slotted_revolved_tube() -> Body {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    use solidcore_ops::sweep::{revolve, Curve as Seg};
    let pts = [
        [0.0, 3.0, 0.0],
        [0.0, 6.0, 0.0],
        [0.0, 6.0, -10.0],
        [0.0, 3.0, -10.0],
    ];
    let profile: Vec<Seg> = (0..4)
        .map(|i| Seg::Line {
            start: pts[i],
            end: pts[(i + 1) % 4],
        })
        .collect();
    let tube = revolve(
        &profile,
        [0.0; 3],
        [0.0, 0.0, -1.0],
        std::f64::consts::TAU,
        true,
    )
    .unwrap();
    let slot = make_box([5.0, -8.0, -4.0], [2.0, 16.0, 5.0]).unwrap();
    boolean(tube, slot, BooleanOp::Subtract).unwrap().unwrap()
}

/// #24779: the slot's inner wall x = 5 meets its floor z = -4 in a concave edge; chamfered C
/// at 45 degrees, the section at y adds C w - w^2 / 2 (the triangle of legs C, cut at the
/// floor's width w = sqrt(36 - y^2) - 5 by the outer wall), so the chamfer adds
/// int over |y| <= sqrt(11) of C min(C, w) - min(C, w)^2 / 2. With s = sqrt(36 - y^2), the
/// antiderivative of (C + 5) s - 5 C - 30.5 + y^2 / 2 (that is C w - w^2 / 2) is
/// F(y) = (C + 5) (y s + 36 asin(y / 6)) / 2 - (5 C + 30.5) y + y^3 / 6; for C >= 1 (w <= C
/// everywhere: the floor is consumed) the chamfer adds 2 F(sqrt(11)), and for C < 1 it adds
/// 2 (C^2 yc / 2 + F(sqrt(11)) - F(yc)), yc = sqrt(36 - (5 + C)^2) where w = C. The body is
/// 270 pi less 4 (36 acos(5 / 6) - 5 sqrt(11)), the slot's cut. Before, every C from the
/// floor's width (1) up was refused as a concave overflow; now the chamfer face runs out to
/// the outer wall, continued, and replaces the floor (6 faces). Below the width it is built as
/// before (7 faces). A hair under (0.99999) the floor left beside the chamfer is under 1e-5
/// wide (|y| < yc = 0.011): the chamfer takes the floor's place as from 1 up (6 faces), its edge
/// on the outer wall split where that sliver's two ends meet the floor's rim (14 edges and 10
/// vertices, two more of each than from 1 up), its volume still the C < 1 form (the sliver's
/// share is about 1e-12).
#[test]
#[allow(clippy::disallowed_methods)] // the closed form the test checks against
fn a_concave_chamfer_as_wide_as_its_floor_ends_flush_with_the_outer_wall() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let a = det::sqrt(11.0);
    let base = 270.0 * pi - 4.0 * (36.0 * det::acos(5.0 / 6.0) - 5.0 * a);
    let f = |y: f64, c: f64| {
        let s = det::sqrt(36.0 - y * y);
        (c + 5.0) * (y * s + 36.0 * det::asin(y / 6.0)) / 2.0 - (5.0 * c + 30.5) * y
            + y * y * y / 6.0
    };
    let want = |c: f64| {
        if c >= 1.0 {
            base + 2.0 * f(a, c)
        } else {
            let yc = det::sqrt(36.0 - (5.0 + c) * (5.0 + c));
            base + 2.0 * (c * c * yc / 2.0 + f(a, c) - f(yc, c))
        }
    };
    let up = [0.0, 0.0, 1.0];
    let at_45 = ChamferSecond::Angle(std::f64::consts::FRAC_PI_4);
    for (c, faces) in [(0.5, 7), (0.9999, 7), (1.0, 6), (1.2, 6), (1.5, 6)] {
        let b = slotted_revolved_tube();
        let v0 = b.volume(1e-12).unwrap();
        assert!((v0 - base).abs() < 1e-9, "{v0} vs {base}");
        let e = edge_at(&b, [5.0, 0.0, -4.0]);
        chamfer_sides_facing(&b, &[e], c, at_45, up).unwrap_or_else(|e| panic!("C {c}: {e:?}"));
        let v = b.volume(1e-12).unwrap();
        assert!((v - want(c)).abs() < 1e-9, "C {c}: {v} vs {}", want(c));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "C {c}: valid");
        assert_eq!(b.counts().unwrap()[0], faces, "C {c}: faces");
    }
    // The equal-distance chamfer is the same face.
    let b = slotted_revolved_tube();
    let e = edge_at(&b, [5.0, 0.0, -4.0]);
    blend(&b, Blend::Chamfer, &[e], &[1.2], &[], Corners::Filled).unwrap();
    let v = b.volume(1e-12).unwrap();
    assert!(
        (v - want(1.2)).abs() < 1e-9,
        "blend C 1.2: {v} vs {}",
        want(1.2)
    );
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // A hair under the floor's width: the sliver of floor left is under 1e-5 wide, and the
    // chamfer takes its place, its edge on the outer wall split at the sliver's two ends.
    let c = 0.99999;
    let b = slotted_revolved_tube();
    let e = edge_at(&b, [5.0, 0.0, -4.0]);
    chamfer_sides_facing(&b, &[e], c, at_45, up).unwrap_or_else(|e| panic!("C {c}: {e:?}"));
    let v = b.volume(1e-12).unwrap();
    assert!((v - want(c)).abs() < 1e-9, "C {c}: {v} vs {}", want(c));
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "C {c}: valid");
    assert_eq!(b.counts().unwrap(), [6, 14, 10], "C {c}: counts");
    let yc = det::sqrt(36.0 - (5.0 + c) * (5.0 + c));
    for y in [-yc, yc] {
        vertex_at(&b, [5.0 + c, y, -4.0]);
    }
}

/// The area a chamfer of the upright edge at corner `i` of the counter-clockwise outline `pts`
/// adds, its flat run on: the flat through the points `a` from the corner along the side to the
/// corner before and `b` along the side to the corner after, each side carried on past its far
/// end where it is shorter, run on until it meets the side beyond each short side. The polygon of
/// the corner, the flat's ends and the short sides' far ends (the shoelace formula). Each meeting
/// point is checked to lie on its side, past the short side's end.
#[allow(clippy::disallowed_methods)] // the closed form the tests check against
fn flat_run_on(pts: &[(f64, f64)], i: usize, a: f64, b: f64) -> f64 {
    let n = pts.len();
    let at = |j: usize| pts[(i + n + j - 2) % n];
    let (before, w, e, s, after) = (at(0), at(1), at(2), at(3), at(4));
    let length = |p: (f64, f64)| det::sqrt((p.0 - e.0) * (p.0 - e.0) + (p.1 - e.1) * (p.1 - e.1));
    let towards = |p: (f64, f64), d: f64| {
        let l = length(p);
        (e.0 + (p.0 - e.0) * d / l, e.1 + (p.1 - e.1) * d / l)
    };
    let (p, q) = (towards(w, a), towards(s, b));
    // where the flat p + t (q - p) meets the side from `end` to `far`, at u along it
    let meet = |end: (f64, f64), far: (f64, f64)| {
        let (dx, dy, ex, ey) = (q.0 - p.0, q.1 - p.1, far.0 - end.0, far.1 - end.1);
        let den = dx * ey - dy * ex;
        let (gx, gy) = (end.0 - p.0, end.1 - p.1);
        let (t, u) = ((gx * ey - gy * ex) / den, (gx * dy - gy * dx) / den);
        assert!(u > 0.0 && u < 1.0, "the flat meets the side beyond at {u}");
        (p.0 + dx * t, p.1 + dy * t)
    };
    let mut poly = vec![e];
    if a <= length(w) {
        poly.push(p);
    } else {
        poly.extend([w, meet(w, before)]);
    }
    if b <= length(s) {
        poly.push(q);
    } else {
        poly.extend([meet(s, after), s]);
    }
    let twice: f64 = (0..poly.len())
        .map(|j| {
            let (u, v) = (poly[j], poly[(j + 1) % poly.len()]);
            u.0 * v.1 - v.0 * u.1
        })
        .sum();
    twice.abs() / 2.0
}

/// tangency-labs/solidcraft#42206: a chamfer that adds material, wider than the flat side beside
/// its edge, where the next side turns from that side by a slight convex crease (under the
/// tangency tolerance, 10 degrees). Its flat runs through the two points the chamfer's distances
/// from the edge, the short side carried on, and runs on until it meets the next side, which bends
/// into the material ([`flat_run_on`]): the chamfer is rolled onto the next side with the offsets
/// that put its feet there. Rolled as a ball, it kept the ball's offset from the next side and was
/// set back less along the other face, with no message.
///
/// - The issue's block, 12 high: its edge in an inside corner of 138.53 degrees between a wall
///   20.22 long and a side 1.5 long, the next side turning 5 degrees. 1.5 is the triangle,
///   8.93994; 2 adds 16.06391 (it was 12.11532), 2.5 adds 25.51588; 2 along the wall and 2.5 along
///   the side 20.57989; 2 along the wall at 20 degrees to it 14.94376 (the side's leg is
///   2 sin 20 / sin(138.53 + 20) by the triangle's sines).
/// - An inside corner of 90 degrees, a side of 1.5 and a chamfer of 3, the next side turning by
///   0.05, 1 and 5 degrees: 4.50098, 4.51998 and 4.60786 over the height 12 (it was 4.493, 4.365
///   and 3.863).
/// - Short sides on both sides of the edge, each next side turning 0.3 degrees: a corner of 165
///   degrees between sides of 3.58 and 3.26, chamfered 4.5, over the height 21.72: 57.06004.
/// - A sharp corner, 45 degrees, a side of 1.984 and the next side turning 0.3 degrees, chamfered
///   2.768 along the side and 5.367 along the wall: 5.25395 over the height 6 (it was 5.195). The
///   side's leg is shorter than the wall's times the corner's cosine (3.795), so the faces'
///   normals at the flat's feet meet outside the corner and one offset is negative: the wedge
///   is still the corner's 45 degrees, not its supplement.
/// - A corner of 160 degrees, a side of 15 and the next side turning 9 degrees, chamfered 24 over
///   the height 50: 161.53982 (8076.99090 in all).
///
/// None of them notes a width short of the setbacks asked (`take_narrow_rim_chamfer`): each is
/// the flat asked for. The note had compared the rails with the setbacks of the definition on the
/// faces rolled onto, which count from where those faces cross: the issue's block at 2 noted
/// 2.151 where 2.324 was "asked".
#[test]
#[allow(clippy::disallowed_methods)] // the closed form the test checks against
fn an_added_chamfer_wider_than_a_short_side_keeps_its_flat_past_a_slight_crease() {
    use solidcore_ops::blend::take_narrow_rim_chamfer;
    all_fixes();
    let chamfered = |pts: &[(f64, f64)],
                     i: usize,
                     h: f64,
                     sizes: (f64, Option<ChamferSecond>),
                     first: [f64; 3]| {
        let b = prism(pts, h);
        let v0 = b.volume(1e-12).unwrap();
        let (e, (d, second)) = (pts[i], sizes);
        let edge = edge_at(&b, [e.0, e.1, h / 2.0]);
        let _ = take_narrow_rim_chamfer();
        match second {
            None => blend(&b, Blend::Chamfer, &[edge], &[d], &[], Corners::Filled).map(|_| ()),
            Some(second) => chamfer_sides_facing(&b, &[edge], d, second, first),
        }
        .unwrap_or_else(|err| panic!("{sizes:?}: {err:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{sizes:?}");
        // the flat asked for, it notes no width short of the setbacks asked
        let note = take_narrow_rim_chamfer();
        assert_eq!(
            note, None,
            "{sizes:?}: a chamfer as asked says it is narrower"
        );
        b.volume(1e-12).unwrap() - v0
    };
    // the issue's block, its edge at corner 5; along the wall's outward normal it is the first face
    let (w, e) = (
        (-21.954130908190976, 5.139016158339634),
        (-1.9541309081909755, 2.1390161583396337),
    );
    let block = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 30.0),
        (w.0, 30.0),
        w,
        e,
        (-0.9899494936611664, 0.9899494936611666),
    ];
    let wall = {
        let (x, y) = (e.0 - w.0, e.1 - w.1);
        let l = det::sqrt(x * x + y * y);
        [y / l, -x / l, 0.0]
    };
    let twenty = 20_f64.to_radians();
    let corner = 138.530_765_609_948_13_f64.to_radians();
    let at_20 = 2.0 * det::sin(twenty) / det::sin(corner + twenty);
    for (sizes, (a, b), want) in [
        ((1.5, None), (1.5, 1.5), 8.939_940),
        ((2.0, None), (2.0, 2.0), 16.063_905),
        ((2.5, None), (2.5, 2.5), 25.515_881),
        (
            (2.0, Some(ChamferSecond::Distance(2.5))),
            (2.0, 2.5),
            20.579_891,
        ),
        (
            (2.0, Some(ChamferSecond::Angle(twenty))),
            (2.0, at_20),
            14.943_760,
        ),
    ] {
        let exact = 12.0 * flat_run_on(&block, 5, a, b);
        assert!((exact - want).abs() < 1e-6, "{sizes:?}: {exact}");
        let got = chamfered(&block, 5, 12.0, sizes, wall);
        assert!(
            (got - exact).abs() < 1e-6,
            "{sizes:?}: {got}, expected {exact}"
        );
    }
    // the corner of 90 degrees at the origin, its short side up the y axis
    for (turn, want) in [(0.05_f64, 4.500_982), (1.0, 4.519_986), (5.0, 4.607_861)] {
        let x = -10.0 * det::tan(turn.to_radians());
        let pts = [
            (20.0, -20.0),
            (20.0, 0.0),
            (0.0, 0.0),
            (0.0, 1.5),
            (x, 11.5),
            (-20.0, 11.5),
            (-20.0, -20.0),
        ];
        let exact = flat_run_on(&pts, 2, 3.0, 3.0);
        assert!((exact - want).abs() < 1e-6, "{turn}: {exact}");
        let got = chamfered(&pts, 2, 12.0, (3.0, None), [0.0, -1.0, 0.0]);
        assert!(
            (got - 12.0 * exact).abs() < 1e-6,
            "{turn}: {got}, expected {}",
            12.0 * exact
        );
    }
    // short sides on both sides of the edge at the origin (corner 2), counter-clockwise
    let both = [
        (21.270258, -0.092624),
        (3.5805, 0.0),
        (0.0, 0.0),
        (-3.144089, 0.842456),
        (-18.407574, 4.846756),
        (-18.731292, -3.38673),
        (-14.751287, -12.03041),
        (-7.084648, -17.667456),
        (2.352583, -18.88906),
        (11.201857, -15.38992),
        (17.251569, -8.044539),
    ];
    let exact = 21.72 * flat_run_on(&both, 2, 4.5, 4.5);
    assert!((exact - 57.060_041).abs() < 1e-5, "{exact}");
    let got = chamfered(&both, 2, 21.72, (4.5, None), [0.0, 1.0, 0.0]);
    assert!((got - exact).abs() < 1e-6, "both: {got}, expected {exact}");
    // the sharp corner at the origin (corner 1), counter-clockwise; the side is the first face,
    // along its outward normal
    let sharp = [
        (20.0, 0.0),
        (0.0, 0.0),
        (1.4029, 1.4029),
        (9.843636, 9.932494),
        (3.137607, 35.863009),
        (-36.0, 0.0),
        (-12.312725, -33.828934),
        (31.176915, -18.0),
    ];
    let exact = 6.0 * flat_run_on(&sharp, 1, 5.367, 2.768);
    assert!((exact - 31.523_671).abs() < 1e-6, "{exact}");
    let side = std::f64::consts::FRAC_1_SQRT_2;
    let sizes = (2.768, Some(ChamferSecond::Distance(5.367)));
    let got = chamfered(&sharp, 1, 6.0, sizes, [side, -side, 0.0]);
    assert!((got - exact).abs() < 1e-6, "sharp: {got}, expected {exact}");
    // a corner of 160 degrees, a side of 15 then a crease of 9 degrees, chamfered 24 (corner 6)
    let wide = [
        (-93.969262, 34.202014),
        (-200.0, 34.202014),
        (-200.0, -150.0),
        (113.768834, -150.0),
        (113.768834, -15.643447),
        (15.0, 0.0),
        (0.0, 0.0),
    ];
    let exact = 50.0 * flat_run_on(&wide, 6, 24.0, 24.0);
    assert!((exact - 8_076.990_897).abs() < 1e-5, "{exact}");
    let got = chamfered(&wide, 6, 50.0, (24.0, None), [0.0, 1.0, 0.0]);
    assert!((got - exact).abs() < 1e-5, "wide: {got}, expected {exact}");
}

/// A chamfer or round at the foot of a tab flush with the plate's side builds while a boss
/// elsewhere on the plate's top has rounded upright edges and chamfered feet (solidcore#3741).
/// Plate x 0..60, y 0..40, z -3..0; tab x 20..30, y 32..40, z 0..10, its back flush with the
/// plate's side y = 40; boss x 5..15, y 5..15, z 0..10, its upright edges rounded 4 and the
/// four flat runs of its foot chamfered 1. Each foot chamfer ends at a round in a small triangle on a plane
/// across the boss (x or y = 9 or 11). The blended edge is the tab's side x = 30 or x = 20 on
/// the plate's top, 8 long.
///
/// The body before: 7200 + 800 of plate and tab, the boss 1000 less four corners of
/// 10 (16 - 4 pi), plus four foot chamfers of 2 x 1/2: 8364 + 160 pi. A chamfer of `d` adds the
/// prism d^2 / 2 x 8 and meets the plate's top and the tab's side at 45 degrees; a round of `r`
/// adds r^2 (1 - pi / 4) x 8 and is tangent to both. Either one's ends lie on the tab's front
/// y = 32 and the shared side y = 40, square to them, so it adds one face, three edges (two
/// rails and the old edge's two ends less the edge) and two vertices. Before the fix each was
/// refused (status 1001): keeping the boss in the blend's band looked for a point inside its
/// first wall, one of the small triangles, and the interior point sampler found none.
#[test]
fn a_blend_at_a_flush_tab_s_foot_builds_beside_a_rounded_boss_with_chamfered_feet() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    all_fixes();
    let pi = std::f64::consts::PI;
    let body = || {
        let plate = make_box([0.0, 0.0, -3.0], [60.0, 40.0, 3.0]).unwrap();
        let tab = make_box([20.0, 32.0, 0.0], [10.0, 8.0, 10.0]).unwrap();
        let b = boolean(plate, tab, BooleanOp::Union).unwrap().unwrap();
        let boss = make_box([5.0, 5.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
        let b = boolean(b, boss, BooleanOp::Union).unwrap().unwrap();
        let upright: Vec<usize> = [[5.0, 5.0], [15.0, 5.0], [5.0, 15.0], [15.0, 15.0]]
            .iter()
            .map(|&[x, y]| edge_at(&b, [x, y, 5.0]))
            .collect();
        blend(&b, Blend::Round, &upright, &[4.0; 4], &[], Corners::Filled).unwrap();
        let feet: Vec<usize> = [[10.0, 5.0], [10.0, 15.0], [5.0, 10.0], [15.0, 10.0]]
            .iter()
            .map(|&[x, y]| edge_at(&b, [x, y, 0.0]))
            .collect();
        blend(&b, Blend::Chamfer, &feet, &[1.0; 4], &[], Corners::Filled).unwrap();
        b
    };
    let base = 8364.0 + 160.0 * pi;
    let (quarter, root_half) = (std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_1_SQRT_2);
    // (the tab side's x, the side the blend lies to, the blend, its size)
    for (x, s, kind, d) in [
        (30.0, 1.0, Blend::Chamfer, 1.0),
        (30.0, 1.0, Blend::Chamfer, 4.0),
        (30.0, 1.0, Blend::Round, 4.0),
        (20.0, -1.0, Blend::Chamfer, 4.0),
    ] {
        let case = format!("{kind:?} {d} at x = {x}");
        let b = body();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "valid before");
        let v0 = b.volume(1e-12).unwrap();
        assert!((v0 - base).abs() < 1e-9, "{v0} vs {base}");
        assert_eq!(b.counts().unwrap(), [31, 76, 48], "counts before");
        let e = edge_at(&b, [x, 36.0, 0.0]);
        blend(&b, kind, &[e], &[d], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{case}: {e:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "{case}: valid"
        );
        let (added, rail_angle, end_mid) = if kind == Blend::Chamfer {
            (d * d / 2.0 * 8.0, quarter, d / 2.0)
        } else {
            (d * d * (1.0 - quarter) * 8.0, 0.0, d * (1.0 - root_half))
        };
        let want = base + added;
        let v = b.volume(1e-12).unwrap();
        assert!((v - want).abs() < 1e-9, "{case}: {v} vs {want}");
        assert_eq!(b.counts().unwrap(), [32, 79, 50], "{case}: counts");
        let (k, brep) = kernel_copy(&b);
        let angle = |p: [f64; 3]| {
            let e = brep.edge_list()[edge_at(&b, p)];
            wall_angle(&k, &brep, e, Vec3::new(p[0], p[1], p[2]))
        };
        // its rails: 45 degrees to the plate's top and the tab's side for a chamfer, tangent
        // for a round
        for p in [[x + s * d, 36.0, 0.0], [x, 36.0, d]] {
            let a = angle(p);
            assert!((a - rail_angle).abs() < 1e-9, "{case}: rail at {p:?}: {a}");
        }
        // its ends: on the shared side y = 40 and on the tab's front y = 32, square to them; an
        // end's middle is (x + s m, m), m = d / 2 on a chamfer's line, d (1 - 1 / sqrt 2) on a
        // round's quarter circle about (x + s d, d)
        for y in [40.0, 32.0] {
            vertex_at(&b, [x + s * d, y, 0.0]);
            vertex_at(&b, [x, y, d]);
            let p = [x + s * end_mid, y, end_mid];
            let a = angle(p);
            assert!(
                (a - std::f64::consts::FRAC_PI_2).abs() < 1e-9,
                "{case}: end at {p:?}: {a}"
            );
        }
    }
}

/// Issue #32352: rounding two sets of edges meeting at a corner to the same radius (a block's
/// upright then top edges, or a pocket's upright then floor edges) must succeed far from the
/// origin (at `(100000, -200000, 50000)` and `(30000, -60000, 15000)`) across scales 0.01 and
/// 1, producing a valid solid with exact closed-form volume.
#[test]
fn issue_32352_equal_radius_corner_rounds_far_from_origin() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    type CrownCase<'a> = (&'a str, [f64; 3], [f64; 3], f64, Option<f64>);
    all_fixes();

    let pi = std::f64::consts::PI;
    let rounded_crown_vol = |a: f64, b: f64, c: f64, r: f64| -> f64 {
        let lower = (a * b - (4.0 - pi) * r * r) * (c - r);
        let upper = (a - 2.0 * r) * (b - 2.0 * r) * r
            + (a + b - 4.0 * r) * (0.5 * pi) * r * r
            + (2.0 * pi / 3.0) * r * r * r;
        lower + upper
    };

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let mut failures = Vec::new();
    let check_upright_cyls = |label: &str, body: &Body, r: f64, failures: &mut Vec<String>| {
        let (_, brep) = kernel_copy(body);
        let mut cyl_count = 0usize;
        for &fid in brep.face_list() {
            if let Ok(Some(surf)) = solidcore::topology::face::surface(&brep, fid) {
                if let solidcore::surface::surface::SurfaceKind::Cone(c) = surf.kind() {
                    cyl_count += 1;
                    if (c.radius(0.0) - r).abs() > 1e-15 || (c.radius(1.0) - r).abs() > 1e-15 {
                        failures.push(format!(
                            "{label}: upright cylinder radius drifted: r0={:.17e}, r1={:.17e} vs r={:.17e}",
                            c.radius(0.0),
                            c.radius(1.0),
                            r
                        ));
                    }
                }
            }
        }
        assert_eq!(cyl_count, 4, "{label}: expected 4 upright cylinder faces");
    };

    // 1. Crown cases: uprights rounded r, then top 8 edges rounded r (and optionally shelled
    //    from the bottom to wall thickness t).
    let crown_cases: &[CrownCase<'_>] = &[
        (
            "crown s=1 origin",
            [0.0, 0.0, 0.0],
            [60.0, 40.0, 25.0],
            5.0,
            Some(5.0),
        ),
        (
            "crown s=1 o=30k",
            [30_000.0, -60_000.0, 15_000.0],
            [60.0, 40.0, 25.0],
            5.0,
            Some(5.0),
        ),
        (
            "crown s=1 far",
            [100_000.0, -200_000.0, 50_000.0],
            [60.0, 40.0, 25.0],
            5.0,
            Some(5.0),
        ),
        (
            "crown s=1 non-integer far",
            [100_000.3, -200_000.7, 50_000.1],
            [60.0, 40.0, 25.0],
            5.1,
            None,
        ),
        (
            "crown s=1 r=8 far",
            [100_000.0, -200_000.0, 50_000.0],
            [60.0, 40.0, 25.0],
            8.0,
            None,
        ),
        (
            "crown s=1 30-cube r=10 far",
            [100_000.0, -200_000.0, 50_000.0],
            [30.0, 30.0, 30.0],
            10.0,
            None,
        ),
        (
            "crown s=0.01 origin",
            [0.0, 0.0, 0.0],
            [0.6, 0.4, 0.25],
            0.05,
            Some(0.05),
        ),
        (
            "crown s=0.01 far",
            [100_000.0, -200_000.0, 50_000.0],
            [0.6, 0.4, 0.25],
            0.05,
            Some(0.05),
        ),
        (
            "crown s=0.01 30-cube r=0.05 far",
            [100_000.0, -200_000.0, 50_000.0],
            [0.3, 0.3, 0.3],
            0.05,
            None,
        ),
    ];
    for &(label, [x, y, z], [a, b, c], r, shell_t) in crown_cases {
        let want_solid = rounded_crown_vol(a, b, c, r);
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        let uprights = [
            [x, y, z + 0.5 * c],
            [x + a, y, z + 0.5 * c],
            [x, y + b, z + 0.5 * c],
            [x + a, y + b, z + 0.5 * c],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &u_edges, &[r; 4], &[], Corners::Filled).unwrap();
        check_upright_cyls(label, &body, r, &mut failures);
        let body = rt(&body);
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let tops = [
            [x + 0.5 * a, y, z + c],
            [x + 0.5 * a, y + b, z + c],
            [x, y + 0.5 * b, z + c],
            [x + a, y + 0.5 * b, z + c],
            [x + k, y + k, z + c],
            [x + a - k, y + k, z + c],
            [x + k, y + b - k, z + c],
            [x + a - k, y + b - k, z + c],
        ];
        let t_edges = pick::edges(&body, &tops, 1e-3 * r).unwrap().unwrap();
        match blend(&body, Blend::Round, &t_edges, &[r; 8], &[], Corners::Filled) {
            Ok(_) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    let removed = a * b * c - want_solid;
                    if !got.is_finite() || (got - want_solid).abs() > 1e-6 * removed {
                        failures.push(format!("{label}: vol={got:.9} vs want={want_solid:.9}"));
                    }
                    if let Some(t) = shell_t {
                        let bottom = pick::faces(&body, &[[x + 0.5 * a, y + 0.5 * b, z]], 1e-3 * r)
                            .unwrap()
                            .unwrap();
                        let order = body.own_order();
                        match shell(&body, &order, &bottom, -t) {
                            Ok(()) => {
                                let body = rt(&body);
                                let report = body.check(CheckLevel::All).unwrap();
                                if report.is_valid() {
                                    let want_shell =
                                        want_solid - (a - 2.0 * t) * (b - 2.0 * t) * (c - t);
                                    let got = body.volume(1e-7).unwrap();
                                    if !got.is_finite()
                                        || (got - want_shell).abs() > 1e-6 * want_shell
                                    {
                                        failures.push(format!(
                                            "{label} shell: vol={got:.9} vs want={want_shell:.9}"
                                        ));
                                    }
                                } else {
                                    failures
                                        .push(format!("{label} shell: invalid: {}", report.text));
                                }
                            }
                            Err(e) => failures.push(format!("{label} shell failed: {e:?}")),
                        }
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: second fillet failed: {e:?}")),
        }
    }

    // 2. Shell-then-round crown far from origin (s = 0.01).
    {
        let label = "crown s=0.01 shell_round far";
        let ([x, y, z], a, b, c, r) = ([100_000.0, -200_000.0, 50_000.0], 0.6, 0.4, 0.25, 0.05);
        let want_shell = rounded_crown_vol(a, b, c, r) - (a - 2.0 * r) * (b - 2.0 * r) * (c - r);
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        let bottom = pick::faces(&body, &[[x + 0.5 * a, y + 0.5 * b, z]], 1e-3 * r)
            .unwrap()
            .unwrap();
        let order = body.own_order();
        shell(&body, &order, &bottom, -r).unwrap();
        let body = rt(&body);
        let uprights = [
            [x, y, z + 0.5 * c],
            [x + a, y, z + 0.5 * c],
            [x, y + b, z + 0.5 * c],
            [x + a, y + b, z + 0.5 * c],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &u_edges, &[r; 4], &[], Corners::Filled).unwrap();
        check_upright_cyls(label, &body, r, &mut failures);
        let body = rt(&body);
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let tops = [
            [x + 0.5 * a, y, z + c],
            [x + 0.5 * a, y + b, z + c],
            [x, y + 0.5 * b, z + c],
            [x + a, y + 0.5 * b, z + c],
            [x + k, y + k, z + c],
            [x + a - k, y + k, z + c],
            [x + k, y + b - k, z + c],
            [x + a - k, y + b - k, z + c],
        ];
        let t_edges = pick::edges(&body, &tops, 1e-3 * r).unwrap().unwrap();
        match blend(&body, Blend::Round, &t_edges, &[r; 8], &[], Corners::Filled) {
            Ok(_) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want_shell).abs() > 1e-6 * want_shell {
                        failures.push(format!("{label}: vol={got:.9} vs want={want_shell:.9}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: second fillet failed: {e:?}")),
        }
    }

    // 3. Pocket cases: uprights rounded r, then floor 8 edges rounded r.
    let pocket_cases = [
        ("pocket s=1 origin", [0.0, 0.0, 0.0], 1.0, 4.0),
        (
            "pocket s=1 r=4 far",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            4.0,
        ),
        (
            "pocket s=1 non-integer far",
            [100_000.3, -200_000.7, 50_000.1],
            1.0,
            4.1,
        ),
        (
            "pocket s=1 r=6 far",
            [100_000.0, -200_000.0, 50_000.0],
            1.0,
            6.0,
        ),
        ("pocket s=0.01 origin", [0.0, 0.0, 0.0], 0.01, 0.04),
        (
            "pocket s=0.01 r=0.04 far",
            [100_000.0, -200_000.0, 50_000.0],
            0.01,
            0.04,
        ),
        (
            "pocket s=0.01 r=0.06 far",
            [100_000.0, -200_000.0, 50_000.0],
            0.01,
            0.06,
        ),
    ];
    for (label, [x, y, z], s, r) in pocket_cases {
        let (a, b, c) = (80.0 * s, 60.0 * s, 30.0 * s);
        let (wx, wy, p) = (50.0 * s, 30.0 * s, 18.0 * s);
        let (px, py, pz) = (x + 0.5 * (a - wx), y + 0.5 * (b - wy), z + c - p);
        let want = a * b * c - rounded_crown_vol(wx, wy, p, r);
        let outer = make_box([x, y, z], [a, b, c]).unwrap();
        let cut = make_box([px, py, pz], [wx, wy, p + s]).unwrap();
        let body = rt(&boolean(outer, cut, BooleanOp::Subtract).unwrap().unwrap());
        let uprights = [
            [px, py, pz + 0.5 * p],
            [px + wx, py, pz + 0.5 * p],
            [px, py + wy, pz + 0.5 * p],
            [px + wx, py + wy, pz + 0.5 * p],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &u_edges, &[r; 4], &[], Corners::Filled).unwrap();
        check_upright_cyls(label, &body, r, &mut failures);
        let body = rt(&body);
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let floors = [
            [px + 0.5 * wx, py, pz],
            [px + 0.5 * wx, py + wy, pz],
            [px, py + 0.5 * wy, pz],
            [px + wx, py + 0.5 * wy, pz],
            [px + k, py + k, pz],
            [px + wx - k, py + k, pz],
            [px + k, py + wy - k, pz],
            [px + wx - k, py + wy - k, pz],
        ];
        let f_edges = pick::edges(&body, &floors, 1e-3 * r).unwrap().unwrap();
        match blend(&body, Blend::Round, &f_edges, &[r; 8], &[], Corners::Filled) {
            Ok(_) => {
                let body = rt(&body);
                let report = body.check(CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = body.volume(1e-7).unwrap();
                    let added = wx * wy * p - rounded_crown_vol(wx, wy, p, r);
                    if !got.is_finite() || (got - want).abs() > 1e-6 * added {
                        failures.push(format!("{label}: vol={got:.9} vs want={want:.9}"));
                    }
                } else {
                    failures.push(format!("{label}: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("{label}: second fillet failed: {e:?}")),
        }
    }

    // 4. A second-stage round a hair under the uprights' radius (r_top = 0.04999 on
    //    r_upright = 0.05): each upright's rail is a circle of radius 0.00001, inside the
    //    part's resolution, and the round builds, far from the origin and at it. A top round
    //    wider than the 0.4 side allows with the uprights (r_top = 0.2) is refused at both.
    //    Top rounds just past the uprights' radius are
    //    `issue_33211_over_radius_crown_rounds_far_from_origin`.
    let pi4 = 1.0 - 0.25 * pi;
    let far = [100_000.0, -200_000.0, 50_000.0];
    let origin = [0.0, 0.0, 0.0];
    for ([x, y, z], r_top) in [(far, 0.04999), (far, 0.2), (origin, 0.04999), (origin, 0.2)] {
        let (a, b, c, r) = (0.6, 0.4, 0.25, 0.05);
        let label = format!("top rounds r_top={r_top} on r={r} at ({x}, {y}, {z})");
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        let uprights = [
            [x, y, z + 0.5 * c],
            [x + a, y, z + 0.5 * c],
            [x, y + b, z + 0.5 * c],
            [x + a, y + b, z + 0.5 * c],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &u_edges, &[r; 4], &[], Corners::Filled).unwrap();
        let body = rt(&body);
        let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let tops = [
            [x + 0.5 * a, y, z + c],
            [x + 0.5 * a, y + b, z + c],
            [x, y + 0.5 * b, z + c],
            [x + a, y + 0.5 * b, z + c],
            [x + k, y + k, z + c],
            [x + a - k, y + k, z + c],
            [x + k, y + b - k, z + c],
            [x + a - k, y + b - k, z + c],
        ];
        let t_edges = pick::edges(&body, &tops, 1e-3 * r).unwrap().unwrap();
        let made = blend(
            &body,
            Blend::Round,
            &t_edges,
            &[r_top; 8],
            &[],
            Corners::Filled,
        );
        if r_top > r {
            if !matches!(made, Err(Error::TooLarge { .. })) {
                failures.push(format!("{label}: expected TooLarge, got {made:?}"));
            }
            continue;
        }
        if let Err(e) = made {
            failures.push(format!("{label}: expected a body, got {e:?}"));
            continue;
        }
        let body = rt(&body);
        let report = body.check(CheckLevel::All).unwrap();
        if !report.is_valid() {
            failures.push(format!("{label}: invalid: {}", report.text));
            continue;
        }
        // By hand: the block, less the uprights' rounds, less the top round along the
        // eight edges: its straight runs (2(a + b) - 8r long) and the four quarter turns
        // round the uprights, a whole turn of the same section about an axis r - r_top
        // from its corner (Pappus: its area times the turn of its centroid).
        let t = r_top;
        let straight = pi4 * t * t * (2.0 * (a + b) - 8.0 * r);
        let turned = 2.0 * pi * ((r - t) * pi4 * t * t + t * t * t / 6.0);
        let want = a * b * c - c * (4.0 - pi) * r * r - straight - turned;
        let got = body.volume(1e-7).unwrap();
        if !got.is_finite() || (got - want).abs() > 1e-6 * (straight + turned) {
            failures.push(format!("{label}: vol={got:.12} vs want={want:.12}"));
        }
    }

    assert!(
        failures.is_empty(),
        "#32352 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// #35336: a block's uprights rounded a few units in the last place of its coordinates off 5
/// (as a round's cylinder read back from its NURBS form far from the origin comes back), then
/// its top edges 5. Each top round's rail on the top closes to the upright's axis to within that
/// rounding, on either side of it, and builds as a point there, at (30000, -60000, 15000) and
/// (100000, -200000, 50000), with the crown's volume. A rail past the axis by more than the
/// rounding (uprights 5 - 1e-6) is still refused, as before.
#[test]
fn an_equal_round_whose_rail_closes_within_the_rounding_far_from_the_origin_builds() {
    use std::f64::consts::{FRAC_1_SQRT_2, PI};
    all_fixes();
    let (a, b, c, r) = (60.0, 40.0, 25.0, 5.0);
    let crown = (a * b - (4.0 - PI) * r * r) * (c - r)
        + (a - 2.0 * r) * (b - 2.0 * r) * r
        + (a + b - 4.0 * r) * 0.5 * PI * r * r
        + 2.0 * PI / 3.0 * r * r * r;
    // uprights `upright`, then the eight top edges `r`
    let round = |[x, y, z]: [f64; 3], upright: f64| -> Result<Body> {
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        let uprights = [
            [x, y, z + 0.5 * c],
            [x + a, y, z + 0.5 * c],
            [x, y + b, z + 0.5 * c],
            [x + a, y + b, z + 0.5 * c],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r).unwrap().unwrap();
        blend(
            &body,
            Blend::Round,
            &u_edges,
            &[upright; 4],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let k = upright * (1.0 - FRAC_1_SQRT_2);
        let tops = [
            [x + 0.5 * a, y, z + c],
            [x + 0.5 * a, y + b, z + c],
            [x, y + 0.5 * b, z + c],
            [x + a, y + 0.5 * b, z + c],
            [x + k, y + k, z + c],
            [x + a - k, y + k, z + c],
            [x + k, y + b - k, z + c],
            [x + a - k, y + b - k, z + c],
        ];
        let t_edges = pick::edges(&body, &tops, 1e-3 * r).unwrap().unwrap();
        blend(&body, Blend::Round, &t_edges, &[r; 8], &[], Corners::Filled)?;
        Ok(body)
    };
    // two units in the last place of 2.2e5, either side of the ball's radius
    let ulps = 2.910_383_045_673_370_4e-11; // 2^-35
    for o in [
        [30_000.0, -60_000.0, 15_000.0],
        [100_000.0, -200_000.0, 50_000.0],
    ] {
        for upright in [r - ulps, r - 0.5 * ulps, r + 0.5 * ulps, r + ulps] {
            let body = round(o, upright)
                .unwrap_or_else(|e| panic!("uprights {upright:.17} at {o:?}: {e:?}"));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(
                report.is_valid(),
                "uprights {upright:.17} at {o:?}: {}",
                report.text
            );
            let got = body.volume(1e-7).unwrap();
            assert!(
                (got - crown).abs() < 1e-6 * crown,
                "uprights {upright:.17} at {o:?}: volume {got}, expected {crown}"
            );
        }
        let upright = r - 1e-6;
        assert!(
            round(o, upright).is_err(),
            "uprights {upright} at {o:?}: a rail past the axis built"
        );
    }
}

/// Issue #33211: rounding the eight top edges of a 0.6 x 0.4 x 0.25 block to a radius larger
/// than its 0.05 upright corner rounds (`r_top = 0.0505, 0.051, 0.06, 0.1`) builds a valid
/// tight-corner solid at every translation from the origin out to `(100000, -200000, 50000)`,
/// matching the origin volume (and 1e-6 times the 100x scaled part's volume), while genuinely
/// oversize rounds (`r_top = 0.2`) stay refused at every position.
#[test]
fn issue_33211_over_radius_crown_rounds_far_from_origin() {
    all_fixes();

    let rt = |b: &Body| -> Body {
        let (rec, _) = b.to_record().unwrap();
        Body::from_record(&rec, true).unwrap().0
    };

    let build_crown = |o: f64, scale: f64, r_up: f64, r_top: f64| -> Result<Body> {
        let [x, y, z] = [o, -2.0 * o, 0.5 * o];
        let [a, b, c] = [0.6 * scale, 0.4 * scale, 0.25 * scale];
        let body = make_box([x, y, z], [a, b, c]).unwrap();
        let uprights = [
            [x, y, z + 0.5 * c],
            [x + a, y, z + 0.5 * c],
            [x, y + b, z + 0.5 * c],
            [x + a, y + b, z + 0.5 * c],
        ];
        let u_edges = pick::edges(&body, &uprights, 1e-3 * r_up).unwrap().unwrap();
        blend(
            &body,
            Blend::Round,
            &u_edges,
            &[r_up; 4],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let body = rt(&body);
        let k = r_up * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
        let tops = [
            [x + 0.5 * a, y, z + c],
            [x + 0.5 * a, y + b, z + c],
            [x, y + 0.5 * b, z + c],
            [x + a, y + 0.5 * b, z + c],
            [x + k, y + k, z + c],
            [x + a - k, y + k, z + c],
            [x + k, y + b - k, z + c],
            [x + a - k, y + b - k, z + c],
        ];
        let t_edges = pick::edges(&body, &tops, 1e-3 * r_up).unwrap().unwrap();
        blend(
            &body,
            Blend::Round,
            &t_edges,
            &[r_top; 8],
            &[],
            Corners::Filled,
        )?;
        Ok(rt(&body))
    };

    let mut failures = Vec::new();
    for &r_top in &[0.0505, 0.051, 0.06, 0.1] {
        let origin_body = build_crown(0.0, 1.0, 0.05, r_top)
            .unwrap_or_else(|e| panic!("origin r_top={r_top} failed: {e:?}"));
        assert!(origin_body.check(CheckLevel::All).unwrap().is_valid());
        let origin_vol = volume(&origin_body);

        for &o in &[1000.0, 2000.0, 3000.0, 5000.0, 7000.0, 10_000.0, 100_000.0] {
            match build_crown(o, 1.0, 0.05, r_top) {
                Ok(body) => {
                    let report = body.check(CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let got = volume(&body);
                        if !got.is_finite() || rel(got, origin_vol) > 1e-6 {
                            failures.push(format!(
                                "o={o} r_top={r_top}: vol={got:.12} vs origin={origin_vol:.12}"
                            ));
                        }
                    } else {
                        failures.push(format!("o={o} r_top={r_top}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("o={o} r_top={r_top}: refused: {e:?}")),
            }
        }
    }

    // 100x scaled part at the origin and far from it agrees with 10^6 * small origin volume.
    let small_origin_vol = volume(&build_crown(0.0, 1.0, 0.05, 0.051).unwrap());
    for &o in &[0.0, 100_000.0] {
        let big =
            build_crown(o, 100.0, 5.0, 5.1).unwrap_or_else(|e| panic!("100x o={o} failed: {e:?}"));
        assert!(big.check(CheckLevel::All).unwrap().is_valid());
        let got = volume(&big);
        assert!(
            rel(got, small_origin_vol * 1e6) < 1e-6,
            "100x o={o}: vol={got} vs {}",
            small_origin_vol * 1e6
        );
    }

    // Genuinely oversize round (r_top = 0.2, wider than the 0.4 block) stays refused everywhere.
    for &o in &[0.0, 100_000.0] {
        assert!(
            matches!(build_crown(o, 1.0, 0.05, 0.2), Err(Error::TooLarge { .. })),
            "o={o} r_top=0.2 should be refused as TooLarge"
        );
    }

    assert!(
        failures.is_empty(),
        "#33211 failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The volume a mitred chain of rounds (or with `chamfer`, chamfers) of size `r` takes off the
/// top of an `l` cube (z 0..l) whose front-right upright edge is cut by a vertical face `c` back
/// along both sides, the chain the top's front, cut and right edges. Each blended edge has a
/// vertical face square to the top, so the part at height `l - r + u` is the top's outline
/// moved in by `d(u)` square to each picked side (`r - sqrt(r^2 - u^2)` for the round, `u` for
/// the chamfer): `l - d` by `l - d` less the corner the cut takes, a right isosceles triangle
/// with legs `c - k d` (`k = 2 - sqrt 2`) while that is positive. The cut's side swallows when
/// `d` reaches `c / k`, past which the front and right sides meet. What is taken is the
/// integral over `u` of the top's area less that area: `(2 l - c k) d + (k^2 / 2 - 1) d^2`
/// below the swallow and `2 l d - d^2 - c^2 / 2` past it, each term integrated in closed form.
/// A definite integral over `[a, b]`, as [`mitred_chain_taken`]'s pieces.
type Integral<'a> = Box<dyn Fn(f64, f64) -> f64 + 'a>;

#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn mitred_chain_taken(l: f64, c: f64, r: f64, chamfer: bool) -> f64 {
    let k = 2.0 - 2.0_f64.sqrt();
    let swallow = c / k;
    // the antiderivative of sqrt(r^2 - u^2)
    let s = |u: f64| 0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).min(1.0).asin());
    let (u_star, i1, i2): (f64, Integral<'_>, Integral<'_>) = if chamfer {
        (
            swallow.min(r),
            Box::new(|a: f64, b: f64| 0.5 * (b * b - a * a)),
            Box::new(|a: f64, b: f64| (b * b * b - a * a * a) / 3.0),
        )
    } else {
        (
            if swallow >= r {
                r
            } else {
                (r * r - (r - swallow) * (r - swallow)).sqrt()
            },
            Box::new(move |a: f64, b: f64| r * (b - a) - (s(b) - s(a))),
            Box::new(move |a: f64, b: f64| {
                2.0 * r * r * (b - a) - 2.0 * r * (s(b) - s(a)) - (b * b * b - a * a * a) / 3.0
            }),
        )
    };
    (2.0 * l - c * k) * i1(0.0, u_star)
        + (k * k / 2.0 - 1.0) * i2(0.0, u_star)
        + 2.0 * l * i1(u_star, r)
        - i2(u_star, r)
        - 0.5 * c * c * (r - u_star)
}

/// A 20 cube's top front, cut and right edges blended `r`, its front-right upright edge cut `c`
/// back along both sides by a vertical face. The vertical faces under every picked edge make the
/// mitred result the top's outline moved in ([`mitred_chain_taken`]). Where the blend is wider
/// than the cut allows (`c < (2 - sqrt 2) r`: on the top, the cut's band crossed whole by the
/// front's and right's), the cut's band is swallowed: the front and right blends meet each other
/// in a crease above the cut's, which ends in a three-sided face under the point where all three
/// meet. Each was refused before (`BandsOverlap` for the round, `NoRoom` for the chamfer); a cut
/// wide enough to keep its band (`c = 2`) is the executives' mitre, the same closed form.
#[test]
fn a_short_edge_between_two_mitred_blends_is_swallowed_by_their_bands() {
    all_fixes();
    let l = 20.0;
    for (c, r, chamfer) in [
        (0.2, 1.0, false),
        (0.2, 1.0, true),
        (0.5, 2.0, false),
        (0.5, 2.0, true),
        (2.0, 1.0, false),
        (2.0, 1.0, true),
    ] {
        let b = prism(&[(0.0, 0.0), (l - c, 0.0), (l, c), (l, l), (0.0, l)], l);
        let edges = [
            edge_at(&b, [0.5 * l, 0.0, l]),
            edge_at(&b, [l - 0.5 * c, 0.5 * c, l]),
            edge_at(&b, [l, 0.5 * l, l]),
        ];
        let kind = if chamfer {
            Blend::Chamfer
        } else {
            Blend::Round
        };
        let label = format!("{kind:?} {r} on a cut of {c}");
        blend(&b, kind, &edges, &[r; 3], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        let want = l * l * l - 0.5 * c * c * l - mitred_chain_taken(l, c, r, chamfer);
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{label}: volume {got} vs {want}"
        );
    }
}

/// The swallowed chain of [`a_short_edge_between_two_mitred_blends_is_swallowed_by_their_bands`]
/// asked with swept turns is not the mitre: the prisms cut together are what a mitre takes off,
/// so rounds asked to sweep through their turns are the executives' to build or refuse, as on
/// main. Whatever they give, it is not the mitre's volume.
#[test]
fn a_swallowed_chain_asked_with_swept_turns_is_not_built_as_the_mitre() {
    all_fixes();
    let l = 20.0;
    let (c, r) = (0.2, 1.0);
    let b = prism(&[(0.0, 0.0), (l - c, 0.0), (l, c), (l, l), (0.0, l)], l);
    let edges = [
        edge_at(&b, [0.5 * l, 0.0, l]),
        edge_at(&b, [l - 0.5 * c, 0.5 * c, l]),
        edge_at(&b, [l, 0.5 * l, l]),
    ];
    let options = BlendOptions {
        turn: Turn::Swept,
        ..BlendOptions::default()
    };
    let mitre = l * l * l - 0.5 * c * c * l - mitred_chain_taken(l, c, r, false);
    if blend_with(
        &b,
        Blend::Round,
        &edges,
        &[r; 3],
        &[],
        Corners::Filled,
        options,
    )
    .is_ok()
    {
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - mitre).abs() > 1e-6 * mitre,
            "swept turns built the mitre: {got}"
        );
    }
}

/// The cross-section a round of radius `r` takes off the top edge of a step `h` high (`h < r`)
/// standing on a floor, the step's top and side square to each other and the floor parallel to
/// the top. With `s = sqrt(r^2 - (r - h)^2)`, `S(u) = (u sqrt(r^2 - u^2) + r^2 asin(u / r)) / 2`
/// the area under a circle of radius r, and `u` along the top from where the round leaves it:
///
/// - keeping the step's foot, the round's centre `r` under the top and `r` from the foot, so it
///   leaves the top `s` back from the edge and meets the side at the foot: it takes the top's
///   corner over the arc, `int_0^s (r - sqrt(r^2 - u^2)) du = r s - S(s)`;
/// - rolled past the foot, the round tangent to the top and the side carried on, its centre `r`
///   from each, trimmed at the floor's plane `s` along from where it leaves the top (where the
///   arc has dropped `h`): the same `r s - S(s)` above the arc up to there, and the strip
///   `(r - s) h` from there to the side, between the floor's plane and the top.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn step_round_taken(r: f64, h: f64, keep: bool) -> f64 {
    let s = (r * r - (r - h) * (r - h)).sqrt();
    let area = |u: f64| 0.5 * (u * (r * r - u * u).sqrt() + r * r * (u / r).asin());
    let corner = r * s - area(s);
    if keep {
        corner
    } else {
        corner + (r - s) * h
    }
}

/// A round of a low step's top edge wider than the step is high: refused before as running off
/// the step's side into the material. It is built as a round asked wider than its wall is: by
/// default it keeps the step's foot, the ball touching the foot and tangent to the top; rolled
/// past (`EdgeOverflow::RollPast`) it is tangent to the side carried on and trimmed by the floor
/// carried on under the step. Either way the side face is swallowed: the round replaces it (8
/// faces, as before), its rail on the top replaces the edge, and it meets the floor along the
/// foot (kept) or along its crease with the floor, the floor running on to it (18 edges, 12
/// vertices, as before). The volume taken is [`step_round_taken`] along the step's 20.
#[test]
fn a_round_wider_than_a_low_step_keeps_its_foot_or_rolls_past_it_onto_the_floor() {
    all_fixes();
    for (h, r) in [(0.2, 1.0), (0.5, 2.0), (1.0, 1.5)] {
        for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
            // the section in xy (x across the step, y up), extruded 20 along z
            let b = prism(
                &[
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 10.0),
                    (10.0, 10.0),
                    (10.0, 10.0 + h),
                    (0.0, 10.0 + h),
                ],
                20.0,
            );
            let before = b.volume(1e-12).unwrap();
            let e = edge_at(&b, [10.0, 10.0 + h, 10.0]);
            let label = format!("h {h} r {r} {overflow:?}");
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, options)
                .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            assert_eq!(b.counts().unwrap(), [8, 18, 12], "{label}");
            let keep = overflow == EdgeOverflow::KeepEdges;
            let want = before - 20.0 * step_round_taken(r, h, keep);
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// The volume a round `r` of the arc round the top of a round boss (radius `rho`, its axis `d`
/// behind the flat wall it sticks out of, so its top is `rho - d < r` wide) takes off in front
/// of the wall. The ball's centre runs round the circle of radius `rho - r`, `r` under the top, so
/// `h` above it the boss is left within `p(h) = rho - r + sqrt(r^2 - h^2)` of its axis. In front
/// of the wall that is the circular segment `A(p) = p^2 acos(d / p) - d sqrt(p^2 - d^2)`, nothing
/// once `p <= d`, from `H = sqrt(r^2 - (r - (rho - d))^2)` on. So `r A(rho)` less the integral of
/// `A(p(h))` over 0 to `H`: the midpoint rule in `t`, `h = H sin(t)`, on 20000 points.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn boss_round_taken(d: f64, rho: f64, r: f64) -> f64 {
    let segment = |p: f64| {
        if p <= d {
            0.0
        } else {
            p * p * det::acos(d / p) - d * (p * p - d * d).sqrt()
        }
    };
    let top = (r * r - (r - (rho - d)) * (r - (rho - d))).sqrt();
    let n = 20_000_u32;
    let step = std::f64::consts::FRAC_PI_2 / f64::from(n);
    let left: f64 = (0..n)
        .map(|i| {
            let (sin, cos) = det::sin_cos((f64::from(i) + 0.5) * step);
            let h = top * sin;
            segment(rho - r + (r * r - h * h).sqrt()) * top * cos * step
        })
        .sum();
    r * segment(rho) - left
}

/// Every edge of `b` through one of `points`, each once.
fn edges_at(b: &Body, points: &[[f64; 3]]) -> Vec<usize> {
    let mut edges: Vec<usize> = points.iter().map(|&p| edge_at(b, p)).collect();
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// A round past the far edge of a face it is wider than ([`EdgeOverflow::RollPast`]).
fn roll_past() -> BlendOptions {
    BlendOptions {
        edge_overflow: EdgeOverflow::RollPast,
        ..BlendOptions::default()
    }
}

/// solidcraft#22150: a round boss sticks 2 out of a block's side (radius 10, its axis 8 behind the
/// side, 8 tall beside a block 20 tall), and the arc round its top is rounded by more than that 2.
/// It was refused as larger than the faces beside the edge. The ball touches the top's plane
/// behind the block's side, so the round takes the whole top and ends on that side: the top's face
/// goes and the round's comes (8 faces, as before), and it takes off [`boss_round_taken`]. The
/// same turned in space.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn an_arc_round_wider_than_the_face_beside_it_takes_a_boss_top_and_ends_on_the_wall() {
    all_fixes();
    let third = 1.0 / 3.0;
    let turned = [
        [2.0 * third, 2.0 * third, third],
        [-2.0 * third, third, 2.0 * third],
        [third, -2.0 * third, 2.0 * third],
    ];
    let square = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for (r, frame) in [(2.2, square), (3.0, square), (5.0, square), (3.0, turned)] {
        let label = format!("r {r} {frame:?}");
        let boss = make_cylinder([0.0; 3], 10.0, 8.0).unwrap();
        let block = make_box([-22.0, -15.0, 0.0], [30.0, 30.0, 20.0]).unwrap();
        let b = boolean::boolean(boss, block, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let [x, y, z] = frame;
        b.transform(&[
            [x[0], x[1], x[2], 0.0],
            [y[0], y[1], y[2], 0.0],
            [z[0], z[1], z[2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        let place = |p: [f64; 3]| [0, 1, 2].map(|i| p[0] * x[i] + p[1] * y[i] + p[2] * z[i]);
        let (sin, cos) = det::sin_cos(0.3);
        let rim = edges_at(
            &b,
            &[
                place([10.0 * cos, 10.0 * sin, 8.0]),
                place([10.0 * cos, -10.0 * sin, 8.0]),
            ],
        );
        let before = b.volume(1e-12).unwrap();
        let faces = b.counts().unwrap()[0];
        let sizes = vec![r; rim.len()];
        blend_with(
            &b,
            Blend::Round,
            &rim,
            &sizes,
            &[],
            Corners::Filled,
            roll_past(),
        )
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        assert_eq!(b.solid_count().unwrap(), 1, "{label}");
        assert_eq!(b.counts().unwrap()[0], faces, "{label}");
        let (got, want) = (
            before - b.volume(1e-12).unwrap(),
            boss_round_taken(8.0, 10.0, r),
        );
        assert!(
            (got - want).abs() < 1e-7 * want,
            "{label}: took {got}, expected {want}"
        );
    }
}

/// The boss of [`an_arc_round_wider_than_the_face_beside_it_takes_a_boss_top_and_ends_on_the_wall`]
/// with a ball as wide as the boss, which has no circle to run round: refused, the part left as it
/// was.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn an_arc_round_wider_than_the_face_beside_it_and_as_wide_as_the_boss_is_still_refused() {
    all_fixes();
    let boss = make_cylinder([0.0; 3], 10.0, 12.0).unwrap();
    let block = make_box([-22.0, -15.0, 0.0], [30.0, 30.0, 20.0]).unwrap();
    let b = boolean::boolean(boss, block, BooleanOp::Union)
        .unwrap()
        .unwrap();
    let (sin, cos) = det::sin_cos(0.3);
    let rim = edges_at(
        &b,
        &[
            [10.0 * cos, 10.0 * sin, 12.0],
            [10.0 * cos, -10.0 * sin, 12.0],
        ],
    );
    let before = b.volume(1e-12).unwrap();
    let sizes = vec![10.0; rim.len()];
    let refused = blend_with(
        &b,
        Blend::Round,
        &rim,
        &sizes,
        &[],
        Corners::Filled,
        roll_past(),
    );
    assert!(refused.is_err());
    assert_eq!(b.volume(1e-12).unwrap(), before);
}

/// What a round `r` of a rim in a bore of radius `bore`, `s < r` above the bore's floor, takes off
/// down to that floor: the closed form of
/// [`a_bore_round_wider_than_the_face_beside_it_ends_on_the_bore_floor`].
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn bore_round_taken(bore: f64, s: f64, r: f64) -> f64 {
    let a = bore + r;
    let upto = |u: f64| {
        (a * a - bore * bore + r * r) * u
            - u * u * u / 3.0
            - a * (u * (r * r - u * u).max(0.0).sqrt() + r * r * det::asin((u / r).min(1.0)))
    };
    std::f64::consts::PI * (upto(r) - upto(r - s))
}

/// solidcraft#22150: a blind bore (radius `R = 10`) with a groove round it, `s = 0.5` above its
/// floor, and the groove's lower rim rounded `r` wider than the strip of the bore between them. It
/// was refused as running into the material. The bore's wall carried on below the floor holds the
/// ball's contact, `r - s` under the floor, and the round ends on the floor. At the height `z` over
/// the floor it takes the ring from `R` to `R + r - sqrt(r^2 - u^2)`, `u = z - s + r`, so with
/// `A = R + r` it takes `pi` times the integral over `u` from `r - s` to `r` of
/// `A^2 - R^2 + r^2 - u^2 - 2 A sqrt(r^2 - u^2)`.
///
/// The groove is 4 deep, so its side is a wall 4 from the rim on the flat face the round runs
/// along: too far to be planned as one the round of 1 can run into, near enough for the round of
/// 2, which stays 2 clear of it and still ends on the bore's floor.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn a_bore_round_wider_than_the_face_beside_it_ends_on_the_bore_floor() {
    all_fixes();
    let (bore, s) = (10.0_f64, 0.5_f64);
    for r in [1.0_f64, 2.0] {
        let cut = |from: Body, at: f64, radius: f64, height: f64| {
            let tool = make_cylinder([0.0, 0.0, at], radius, height).unwrap();
            boolean::boolean(from, tool, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let block = make_cylinder([0.0, 0.0, -10.0], 20.0, 22.0).unwrap();
        let b = cut(cut(block, 0.0, bore, 12.0), s, 14.0, 4.5);
        let rim = edges_at(&b, &[[0.0, bore, s], [0.0, -bore, s]]);
        let before = b.volume(1e-12).unwrap();
        let sizes = vec![r; rim.len()];
        blend_with(
            &b,
            Blend::Round,
            &rim,
            &sizes,
            &[],
            Corners::Filled,
            roll_past(),
        )
        .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let want = bore_round_taken(bore, s, r);
        let got = before - b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-7 * want,
            "r {r}: took {got}, expected {want}"
        );
    }
}

/// solidcraft#22150: a thin cup (outer radius 14, bore radius 10, its floor 2 thick) whose bore
/// widens to 12 from 0.5 above the floor. One round of 1.5 on the step's rim, which runs into the
/// bore's floor, and on the cup's outer bottom rim. The material below the floor given back to end
/// the first round reaches out past the cup, so a round of the outer rim made before that came back
/// sharp, and nothing said so. Both are taken: the step's as
/// [`a_bore_round_wider_than_the_face_beside_it_ends_on_the_bore_floor`] derives it, and the outer
/// rim's by Pappus' theorem, the square of side `r` in the corner less the quarter disc about
/// `c = 14 - r`: `2 pi (r^2 (c + r / 2) - (c pi r^2 / 4 + r^3 / 3))`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops geometry
fn a_bore_round_past_its_floor_keeps_the_round_of_the_cup_s_outer_edge() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let (outer, bore, s, r) = (14.0_f64, 10.0_f64, 0.5_f64, 1.5_f64);
    let mut b = make_cylinder([0.0, 0.0, -2.0], outer, 12.0).unwrap();
    for (at, radius) in [(0.0, bore), (s, 12.0)] {
        let tool = make_cylinder([0.0, 0.0, at], radius, 12.0).unwrap();
        b = boolean::boolean(b, tool, BooleanOp::Subtract)
            .unwrap()
            .unwrap();
    }
    let rims = edges_at(
        &b,
        &[
            [0.0, bore, s],
            [0.0, -bore, s],
            [0.0, outer, -2.0],
            [0.0, -outer, -2.0],
        ],
    );
    let before = b.volume(1e-12).unwrap();
    let sizes = vec![r; rims.len()];
    blend_with(
        &b,
        Blend::Round,
        &rims,
        &sizes,
        &[],
        Corners::Filled,
        roll_past(),
    )
    .unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.solid_count().unwrap(), 1);
    let c = outer - r;
    let rim = 2.0 * pi * (r * r * (c + r / 2.0) - (c * pi * r * r / 4.0 + r * r * r / 3.0));
    let want = bore_round_taken(bore, s, r) + rim;
    let got = before - b.volume(1e-12).unwrap();
    assert!(
        (got - want).abs() < 1e-7 * want,
        "took {got}, expected {want}"
    );
}

/// SolidCraft #36045: a round on a block's upright edge, wide enough to reach over a boss that
/// stands on the block's end face across its front edge. The boss's opening splits that front
/// edge into edges on one line, and the round's rail ends on the line in the gap between them,
/// past the boss's near side: refused before as an end on the lines of two side edges. Just past
/// that side the strip of the boss's top the round lays bare is a thin sliver, tapering along
/// the rail (0.1 wide at most here for 2.6).
///
/// The block is 12.5 x 15 x 40 and the boss 15 high under it, so the round takes the corner's
/// `(1 - pi / 4) r^2` over the block's 40 and nothing off the boss, whichever boss: a pin of
/// radius 2.5 (as the issue has it, and off the front's plane), a square one, or two square ones
/// side by side (three edges on the one line).
#[test]
fn a_round_reaching_over_a_boss_across_the_front_edge_builds() {
    use solidcore_ops::boolean::boolean;
    use std::f64::consts::PI;
    type Case = (&'static str, Vec<Body>, f64, Vec<f64>);
    all_fixes();
    let pin = |x: f64, y: f64| make_cylinder([x, y, -15.0], 2.5, 15.0).unwrap();
    let square = |x: f64, w: f64| make_box([x, -2.5, -15.0], [w, 5.0, 15.0]).unwrap();
    let pin_volume = PI * 2.5 * 2.5 * 15.0;
    let cases: [Case; 5] = [
        ("pin", vec![pin(5.0, 0.0)], pin_volume, vec![2.6, 3.0, 5.0]),
        ("pin nearer", vec![pin(4.0, 0.0)], pin_volume, vec![3.0]),
        ("pin inside", vec![pin(5.0, 0.5)], pin_volume, vec![3.0]),
        (
            "square",
            vec![square(2.5, 5.0)],
            375.0,
            vec![2.6, 3.0, 5.0, 7.0],
        ),
        (
            "two squares",
            vec![square(2.5, 4.0), square(8.0, 3.0)],
            525.0,
            vec![3.0, 5.0],
        ),
    ];
    for (name, bosses, added, radii) in cases {
        let mut part = make_box([0.0; 3], [12.5, 15.0, 40.0]).unwrap();
        for boss in bosses {
            part = boolean(part, boss, BooleanOp::Union).unwrap().unwrap();
        }
        for r in radii {
            let b = part.copy().unwrap();
            let e = edge_at(&b, [0.0, 0.0, 20.0]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{name}, round {r}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{name}, round {r}: {report}");
            let want = 7500.0 + added - (1.0 - PI / 4.0) * r * r * 40.0;
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{name}, round {r}: volume {got} vs {want}"
            );
        }
    }
}

/// #36291: a 0.4 x 0.4 pin on a step 0.2 high, 0.5 to 0.9 from the step's top edge, inside the
/// strip a round of 1 rolled past the step's foot takes off, and a 0.5 x 2 block on a step 0.5
/// high, 0.75 to 1.25 from the edge, inside the strip a chamfer of 2 keeping the foot takes off.
/// Both were left hanging in the air, a second solid. What stands there keeps the material
/// under it: the part stays one solid, less what the blend takes off a bare step but for the
/// column under the footprint, the pin's in the middle of the step or flush with its end. At
/// `u` past where it leaves the top (1 from the edge) the round has dropped
/// `1 - sqrt(1 - u^2)`, less than the step's height under all of the pin (`u` from 0.1 to 0.5);
/// at `x` from the edge the chamfer has dropped `h (1 - x / d)`. A pocket 0.1 deep beside the
/// pin, as far from the edge, is cut through as before: of its 0.4 x 0.4 only what the round
/// takes under the pocket's floor goes, the drop less 0.1 where that is over 0 (from
/// `u = sqrt(0.19)`). A peg on the step's side wall alone loses all that holds it to the round
/// and comes loose, two pieces: the pin beside it stays joined all the same, and the peg keeps
/// all of itself past the wall (#36434). A pin
/// 0.2 to 0.6 from the edge at its middle stands over the point the blend's piece is found by:
/// `u` from 0.4 to 0.8, the drop the step's whole height from 0.6. A block 0.4 to 0.9 from the
/// edge there, under the chamfer, keeps `2 int 0.5 (1 - x / 2) = 0.3375`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#[test]
fn what_stands_on_a_low_step_within_a_wide_blend_stays_joined() {
    all_fixes();
    // the area under a circle of radius 1 from its top's height: the integral of the drop
    let dropped = |u: f64| u - 0.5 * (u * (1.0 - u * u).sqrt() + u.asin());
    let step = |h: f64| {
        prism(
            &[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 10.0),
                (10.0, 10.0),
                (10.0, 10.0 + h),
                (0.0, 10.0 + h),
            ],
            20.0,
        )
    };
    let block = |x: (f64, f64), y: (f64, f64), z: (f64, f64)| {
        let line = |a: (f64, f64), b: (f64, f64)| sweep::Curve::Line {
            start: [a.0, a.1, z.0],
            end: [b.0, b.1, z.0],
        };
        let ring = [(x.0, y.0), (x.1, y.0), (x.1, y.1), (x.0, y.1)];
        let sides: Vec<_> = (0..4).map(|i| line(ring[i], ring[(i + 1) % 4])).collect();
        sweep::extrude(
            &sides,
            [0.0, 0.0, 1.0],
            z.1 - z.0,
            0.0,
            sweep::DraftCorner::default(),
            true,
        )
        .unwrap()
    };
    let joined = |a: Body, b: Body, op| boolean::boolean(a, b, op).unwrap().unwrap();
    let union = BooleanOp::Union;
    let round = step_round_taken(1.0, 0.2, false) * 20.0;
    let pin_column = 0.4 * (dropped(0.5) - dropped(0.1));
    let u = 0.19_f64.sqrt();
    let under_pocket = 0.4 * ((dropped(0.5) - dropped(u)) - 0.1 * (0.5 - u));
    let pocket_strip = 0.4 * (dropped(0.5) - dropped(0.1));
    let middle_column = 0.4 * (dropped(0.6) - dropped(0.4) + 0.2 * 0.2);
    for (label, kind, h, size, overflow, stands, pocket, solids, want_taken) in [
        (
            "pin, round",
            Blend::Round,
            0.2,
            1.0,
            EdgeOverflow::RollPast,
            ((9.1, 9.5), (5.0, 5.4)),
            false,
            1,
            round - pin_column,
        ),
        (
            "pin flush with the end, round",
            Blend::Round,
            0.2,
            1.0,
            EdgeOverflow::RollPast,
            ((9.1, 9.5), (0.0, 0.4)),
            false,
            1,
            round - pin_column,
        ),
        (
            "pin and pocket, round",
            Blend::Round,
            0.2,
            1.0,
            EdgeOverflow::RollPast,
            ((9.1, 9.5), (5.0, 5.4)),
            true,
            1,
            round - pin_column - pocket_strip + under_pocket,
        ),
        (
            "pin, and a peg nothing holds, round",
            Blend::Round,
            0.2,
            1.0,
            EdgeOverflow::RollPast,
            ((9.1, 9.5), (5.0, 5.4)),
            false,
            2,
            round - pin_column,
        ),
        (
            "pin at the middle of the edge, round",
            Blend::Round,
            0.2,
            1.0,
            EdgeOverflow::RollPast,
            ((9.4, 9.8), (9.8, 10.2)),
            false,
            1,
            round - middle_column,
        ),
        (
            "block at the middle of the edge, chamfer",
            Blend::Chamfer,
            0.5,
            2.0,
            EdgeOverflow::KeepEdges,
            ((9.1, 9.6), (9.0, 11.0)),
            false,
            1,
            20.0 * 0.5 * 2.0 * 0.5 - 0.3375,
        ),
        (
            "block, chamfer",
            Blend::Chamfer,
            0.5,
            2.0,
            EdgeOverflow::KeepEdges,
            ((8.75, 9.25), (5.0, 7.0)),
            false,
            1,
            20.0 * 0.5 * 2.0 * 0.5 - 0.25,
        ),
    ] {
        let top = 10.0 + h;
        // (the section is in xy, extruded along z: what stands is along y from the step's top)
        let mut b = joined(
            step(h),
            block(stands.0, (top - 0.05, top + 3.0), stands.1),
            union,
        );
        if pocket {
            b = joined(
                b,
                block((9.1, 9.5), (top - 0.1, top + 1.0), (12.0, 12.4)),
                BooleanOp::Subtract,
            );
        }
        if solids == 2 {
            // on the step's side wall alone, clear of the floor and the top
            b = joined(b, block((9.9, 10.5), (10.05, 10.15), (14.0, 15.0)), union);
        }
        let before = b.volume(1e-12).unwrap();
        let e = edge_at(&b, [10.0, top, 10.0]);
        let options = BlendOptions {
            edge_overflow: overflow,
            ..BlendOptions::default()
        };
        blend_with(&b, kind, &[e], &[size], &[], Corners::Filled, options)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        assert_eq!(b.solid_count().unwrap(), solids, "{label}");
        let taken = before - b.volume(1e-12).unwrap();
        assert!(
            (taken - want_taken).abs() < 1e-8 * before,
            "{label}: took {taken}, not {want_taken}"
        );
    }
}

/// A case of the test below: its name, the pin upright at the origin, where its foot goes and which
/// way it leans, the blend, the step's height and the blend's size, what the blend does at the step's
/// foot, and how many solids the part is.
type LeaningPin<'a> = (
    &'a str,
    &'a dyn Fn() -> Body,
    [[f64; 3]; 2],
    Blend,
    [f64; 2],
    EdgeOverflow,
    usize,
);

/// What stands on a low step within the band and leans is carried on along its own lean: the part is
/// the step blended first with the whole pin joined after. It stood on a post square to the step's top
/// (tangency-labs/solidcraft#41690). The first pin goes in through the step's side wall and out of its
/// top, clear of the round: it is a solid of its own, whole.
#[test]
fn what_leans_on_a_low_step_within_a_wide_blend_goes_on_along_its_lean() {
    all_fixes();
    let step = |h: f64| {
        prism(
            &[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 10.0),
                (10.0, 10.0),
                (10.0, 10.0 + h),
                (0.0, 10.0 + h),
            ],
            20.0,
        )
    };
    let round_pin = |r: f64, h: f64| make_cylinder([0.0; 3], r, h).unwrap();
    let square_pin = |a: f64, h: f64| make_box([-a, -a, 0.0], [2.0 * a, 2.0 * a, h]).unwrap();
    let (keep, past) = (EdgeOverflow::KeepEdges, EdgeOverflow::RollPast);
    let (round, chamfer) = (Blend::Round, Blend::Chamfer);
    // the middle of its corners lies in its notch
    let u_pin = |a: f64, h: f64| {
        let b = a / 3.0;
        let ring = [
            (-a, -a),
            (a, -a),
            (a, a),
            (b, a),
            (b, -b),
            (-b, -b),
            (-b, a),
            (-a, a),
        ];
        prism(&ring, h)
    };
    let cases: [LeaningPin; 8] = [
        (
            "through the wall and the top",
            &|| round_pin(0.114, 7.8),
            [[10.35, 11.0, 6.5], [-0.96, 0.2, 0.17]],
            round,
            [1.25, 1.8],
            keep,
            2,
        ),
        (
            "round pin, away from the edge",
            &|| round_pin(0.2, 8.0),
            [[10.0, 8.0, 9.0], [-0.3, 1.0, 0.1]],
            round,
            [1.0, 2.0],
            keep,
            1,
        ),
        (
            "round pin, over the edge",
            &|| round_pin(0.2, 8.0),
            [[7.0, 8.0, 9.0], [0.6, 1.0, -0.2]],
            round,
            [1.0, 2.0],
            past,
            1,
        ),
        (
            "square pin",
            &|| square_pin(0.2, 8.0),
            [[9.5, 8.0, 9.0], [-0.2, 1.0, 0.3]],
            round,
            [1.0, 2.0],
            past,
            1,
        ),
        (
            "tube",
            &|| {
                with_tool(
                    round_pin(0.3, 8.0),
                    round_pin(0.15, 8.0),
                    BooleanOp::Subtract,
                )
            },
            [[10.0, 8.0, 9.0], [-0.3, 1.0, 0.1]],
            round,
            [1.0, 2.0],
            past,
            1,
        ),
        (
            "U-shaped pin",
            &|| u_pin(0.3, 8.0),
            [[9.5, 8.0, 9.0], [-0.2, 1.0, 0.3]],
            round,
            [1.0, 2.0],
            past,
            1,
        ),
        (
            "U-shaped pin, chamfer",
            &|| u_pin(0.3, 8.0),
            [[10.0, 8.0, 9.0], [-0.3, 1.0, 0.1]],
            chamfer,
            [1.0, 2.0],
            keep,
            1,
        ),
        (
            "round pin, chamfer",
            &|| round_pin(0.2, 8.0),
            [[10.0, 8.0, 9.0], [-0.3, 1.0, 0.1]],
            chamfer,
            [1.0, 2.0],
            keep,
            1,
        ),
    ];
    for (label, pin, [at, axis], kind, [h, size], overflow, solids) in cases {
        let blended = |b: Body| {
            let e = edge_at(&b, [10.0, 10.0 + h, 19.0]);
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            blend_with(&b, kind, &[e], &[size], &[], Corners::Filled, options)
                .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            b
        };
        let way = Vec3::new(axis[0], axis[1], axis[2]);
        let (_, way) = way.length_and_unit().unwrap();
        let pin = || placed(pin(), at, [way.x, way.y, way.z]);
        let got = blended(with_tool(step(h), pin(), BooleanOp::Union));
        let want = with_tool(blended(step(h)), pin(), BooleanOp::Union);
        assert_eq!(got.solid_count().unwrap(), solids, "{label}");
        let [got, want] = [got, want].map(|b| b.volume(1e-12).unwrap());
        assert!(
            (got - want).abs() < 1e-7 * want,
            "{label}: {got}, not {want}"
        );
    }
}

/// The block x in [-30, 30], y in [-10, 10], z in [0, 20] with a groove along z in its top: the
/// floor y = 0 from x = -1 to 1, both sides rising at 45 degrees to y = 10.
fn vee_groove() -> Body {
    vee_groove_of(20.0)
}

/// [`vee_groove`] `length` long.
fn vee_groove_of(length: f64) -> Body {
    prism(
        &[
            (-30.0, -10.0),
            (30.0, -10.0),
            (30.0, 10.0),
            (11.0, 10.0),
            (1.0, 0.0),
            (-1.0, 0.0),
            (-11.0, 10.0),
            (-30.0, 10.0),
        ],
        length,
    )
}

/// Both floor edges of [`vee_groove`] rounded (SolidCraft #22150). Above the radius where the
/// two rounds' bands on the floor meet (each r tan 22.5, so r = 1 + sqrt 2 = 2.414) one ball
/// touches both sides and the floor is gone: the sides' planes meet at y = -1, the groove cut
/// down to there leaves a section of 1200 - 121 = 1079, and the right angle there rounded r
/// adds r^2 (1 - pi / 4). The faces are the part's ten (eight along the groove, two ends) less
/// the floor, and the round: 10. Below that radius each edge keeps its own round on the floor,
/// which turns 45 degrees and adds r^2 (tan 22.5 - pi / 8), on the section 1200 - 120 = 1080:
/// the part's ten faces and two rounds, 12.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_round_over_both_floor_edges_of_a_vee_groove_uses_the_floor_up() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let one = |r: f64| (1079.0 + r * r * (1.0 - pi / 4.0)) * 20.0;
    let two = |r: f64| (1080.0 + 2.0 * r * r * (det::tan(pi / 8.0) - pi / 8.0)) * 20.0;
    for (r, want, faces) in [
        (10.0, one(10.0), 10),
        (3.0, one(3.0), 10),
        (2.0, two(2.0), 12),
    ] {
        let b = vee_groove();
        let edges = [
            edge_at(&b, [1.0, 0.0, 10.0]),
            edge_at(&b, [-1.0, 0.0, 10.0]),
        ];
        blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "r {r}: {report}");
        let got = b.volume(1e-12).unwrap();
        assert!(rel(got, want) < 1e-9, "r {r}: volume {got} vs {want}");
        assert_eq!(b.counts().unwrap()[0], faces, "r {r}: faces");
    }
}

/// [`vee_groove`] with a 0.6 mm hole along y through its right side, 1 mm from the end z = 0. A
/// round of r = 3 over both floor edges would touch that side 3 - sqrt 2 = 1.586 up from the
/// floor's edge, at x = 1 + 1.586 / sqrt 2 = 2.121, across the hole's mouth: refused, the part
/// kept, though the mouth is nearer the end than the contact line is to the floor.
#[test]
fn a_round_over_a_groove_floor_stops_at_an_opening_near_the_groove_s_end() {
    all_fixes();
    let hole = make_cylinder([0.0; 3], 0.3, 24.0).unwrap();
    // rows: the images of x, y and z, then the move
    hole.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [2.12, -12.0, 1.0, 1.0],
    ])
    .unwrap();
    let b = boolean::boolean(vee_groove(), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [1.0, 0.0, 10.0]),
        edge_at(&b, [-1.0, 0.0, 10.0]),
    ];
    let built = blend(&b, Blend::Round, &edges, &[3.0, 3.0], &[], Corners::Filled);
    assert!(built.is_err(), "{built:?}");
    assert!(rel(b.volume(1e-12).unwrap(), before) < 1e-12, "kept");
}

/// [`vee_groove`] only 3 long, shorter than twice the reach of an r = 3 round (3 - sqrt 2 =
/// 1.586 up each side from the floor's edge, so 3.172), with a 0.6 mm hole along y through its
/// right side at z = 0.6, off the groove's middle z = 1.5. The round's contact line on that side
/// is at x = 1 + 1.586 / sqrt 2 = 2.121 along the whole of z = 0 to 3, so it crosses the hole's
/// mouth (z = 0.3 to 0.9): one ball cannot touch that side along the groove. Refused, the part
/// kept: a check of the groove's middle alone would miss the hole.
#[test]
fn a_round_over_a_short_groove_floor_stops_at_an_opening_off_its_middle() {
    all_fixes();
    let hole = make_cylinder([0.0; 3], 0.3, 24.0).unwrap();
    // rows: the images of x, y and z, then the move
    hole.transform(&[
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [2.12, -12.0, 0.6, 1.0],
    ])
    .unwrap();
    let b = boolean::boolean(vee_groove_of(3.0), hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = b.volume(1e-12).unwrap();
    let edges = [edge_at(&b, [1.0, 0.0, 1.5]), edge_at(&b, [-1.0, 0.0, 1.5])];
    let built = blend(&b, Blend::Round, &edges, &[3.0, 3.0], &[], Corners::Filled);
    assert!(built.is_err(), "{built:?}");
    assert!(rel(b.volume(1e-12).unwrap(), before) < 1e-12, "kept");
}

/// The groove of bherbruck's part: the block x in [-25, 25], y in [-10, 12], z in [0, 30], the
/// floor y = 0 from x = -1 to 1, both sides rising at 45 degrees to y = 12.
fn deep_vee_groove() -> Body {
    prism(
        &[
            (-25.0, -10.0),
            (25.0, -10.0),
            (25.0, 12.0),
            (13.0, 12.0),
            (1.0, 0.0),
            (-1.0, 0.0),
            (-13.0, 12.0),
            (-25.0, 12.0),
        ],
        30.0,
    )
}

/// A cylinder of radius 0.8 square to the groove's right side, from `base`, `height` along the
/// side's outward normal (-1, 1, 0) / sqrt 2.
fn square_to_the_right_side(base: [f64; 2], height: f64) -> Body {
    let c = det::sqrt(0.5);
    let pin = make_cylinder([0.0; 3], 0.8, height).unwrap();
    // rows: the images of x, y and z, then the move
    pin.transform(&[
        [0.0, 0.0, 1.0, 0.0],
        [c, c, 0.0, 0.0],
        [-c, c, 0.0, 0.0],
        [base[0], base[1], 15.0, 1.0],
    ])
    .unwrap();
    pin
}

/// A round of 6 over both floor edges of [`deep_vee_groove`] touches each side 6 - sqrt 2 =
/// 4.586 up from its floor edge: the sides' planes meet square at (0, -1), the tangent length
/// there is the radius, and the floor edge is sqrt 2 from there. A hole 1.6 across and 2 deep
/// whose middle is 3.70 up the right side (2.90 to 4.50) lies under the round, past the 2.73
/// that a round of one floor edge reaches: the round is refused naming it, the part kept. So is
/// a boss there, a hole in the floor, and a half hole in the end face whose rim cuts the side
/// below the contact line.
#[test]
fn a_round_over_a_groove_floor_refuses_to_cover_what_stands_below_its_contact_lines() {
    all_fixes();
    let c = det::sqrt(0.5);
    let cut = |tool: Body| {
        boolean::boolean(deep_vee_groove(), tool, BooleanOp::Subtract)
            .unwrap()
            .unwrap()
    };
    let hole = cut(square_to_the_right_side([5.0341, 1.2056], 5.0));
    // 1 into the side and 1 out of it, 3.7 up
    let boss = boolean::boolean(
        deep_vee_groove(),
        square_to_the_right_side([1.0 + 4.7 * c, 2.7 * c], 2.0),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let floor = {
        let tool = make_cylinder([0.0; 3], 0.5, 3.0).unwrap();
        tool.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, -2.0, 15.0, 1.0],
        ])
        .unwrap();
        cut(tool)
    };
    // the same pin as the hole's, moved along the groove to the end z = 0, 3 up the side
    let end = {
        let tool = square_to_the_right_side([1.0 + 5.0 * c, c], 5.0);
        tool.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, -15.0, 1.0],
        ])
        .unwrap();
        cut(tool)
    };
    for (label, b, want) in [
        ("a hole in a side", hole, Some(RoomReason::HoleInBand)),
        ("a boss on a side", boss, Some(RoomReason::BossInBand)),
        ("a hole in the floor", floor, Some(RoomReason::HoleInBand)),
        ("a half hole at an end", end, None),
    ] {
        let before = b.volume(1e-12).unwrap();
        let edges = [
            edge_at(&b, [1.0, 0.0, 10.0]),
            edge_at(&b, [-1.0, 0.0, 10.0]),
        ];
        let built = blend(&b, Blend::Round, &edges, &[6.0, 6.0], &[], Corners::Filled);
        match want {
            Some(reason) => assert!(
                matches!(built, Err(Error::TooLarge { why: Some(why), .. }) if why == reason),
                "{label}: {built:?}"
            ),
            None => assert!(built.is_err(), "{label}: {built:?}"),
        }
        assert!(
            rel(b.volume(1e-12).unwrap(), before) < 1e-12,
            "{label}: kept"
        );
    }
}

/// The hole of the test above moved to 7 up the side (6.2 to 7.8), past the round's contact
/// line at 4.586: the round builds and the hole stays. The round fills what lies between the
/// sides down to the crossing of their planes and the arc, 36 (1 - pi / 4), less the triangle
/// of area 1 between that crossing and the floor: 6.7257 along the 30, 201.770.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_round_over_a_groove_floor_keeps_a_hole_past_its_contact_line() {
    all_fixes();
    let c = det::sqrt(0.5);
    let tool = square_to_the_right_side([1.0 + 9.0 * c, 5.0 * c], 5.0);
    let b = boolean::boolean(deep_vee_groove(), tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [1.0, 0.0, 10.0]),
        edge_at(&b, [-1.0, 0.0, 10.0]),
    ];
    blend(&b, Blend::Round, &edges, &[6.0, 6.0], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let want = before + 30.0 * (36.0 * (1.0 - std::f64::consts::PI / 4.0) - 1.0);
    let got = b.volume(1e-12).unwrap();
    assert!(rel(got, want) < 1e-9, "volume {got} vs {want}");
}

/// A groove with unequal sides: the floor y = 0 from x = -1 to 1, the left side upright, the
/// right at 45 degrees. The sides' planes meet at (-1, -2) at 45 degrees; a ball of radius r
/// touches them 1 + sqrt 2 times r from there, on the upright side (12 long to its top) up to
/// r = 4.97. It clears the floor from r = sqrt 2. The groove cut down to the planes' crossing
/// leaves 1200 - 72 = 1128, and the round adds r^2 (tan 67.5 - 3 pi / 8), tan 67.5 = 1 +
/// sqrt 2. At r = 6 the contact line is past the upright side's top: refused, the part kept.
/// The same part turned 30 degrees about z and moved gives the same volume.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_round_over_a_groove_floor_with_unequal_sides_builds_turned_and_stops_at_the_sides_top() {
    all_fixes();
    let pi = std::f64::consts::PI;
    let k = 1.0 + det::sqrt(2.0) - 3.0 * pi / 8.0;
    let (cos, sin) = (det::cos(pi / 6.0), det::sin(pi / 6.0));
    let section = [
        (-30.0, -10.0),
        (30.0, -10.0),
        (30.0, 10.0),
        (11.0, 10.0),
        (1.0, 0.0),
        (-1.0, 0.0),
        (-1.0, 10.0),
        (-30.0, 10.0),
    ];
    let put = |(x, y): (f64, f64), turned: bool| {
        if turned {
            (cos * x - sin * y + 70.0, sin * x + cos * y - 40.0)
        } else {
            (x, y)
        }
    };
    for turned in [false, true] {
        for r in [3.0, 4.0, 6.0] {
            let b = prism(&section.map(|p| put(p, turned)), 20.0);
            let before = b.volume(1e-12).unwrap();
            let edges = [(1.0, 0.0), (-1.0, 0.0)].map(|p| {
                let (x, y) = put(p, turned);
                edge_at(&b, [x, y, 10.0])
            });
            let built = blend(&b, Blend::Round, &edges, &[r, r], &[], Corners::Filled);
            let got = b.volume(1e-12).unwrap();
            if r > 5.0 {
                assert!(built.is_err(), "r {r} turned {turned}: {built:?}");
                assert!(rel(got, before) < 1e-12, "r {r} turned {turned}: kept");
                continue;
            }
            built.unwrap_or_else(|e| panic!("r {r} turned {turned}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "r {r} turned {turned}: {report}");
            let want = (1128.0 + r * r * k) * 20.0;
            assert!(
                rel(got, want) < 1e-9,
                "r {r} turned {turned}: volume {got} vs {want}"
            );
        }
    }
}

/// The section a round (or with `chamfer`, a chamfer) of size `r` on both edges of a 45 degree
/// strip takes off, the strip cut `c` back along both sides of the corner of a top (y = 20) and
/// a front (x = 0), the bands into the strip together wider than it.
///
/// - The round's ball rolls off the strip onto the top and the front: it is the round of their
///   corner, as if the strip were not there, `(1 - pi/4) r^2` off the square corner, less the
///   strip's triangle `c^2 / 2` already gone. Its ball, centre `(r, 20 - r)`, stays clear of the
///   strip (`(2 r - c) / sqrt 2 >= r` for `r >= c / (2 - sqrt 2)`, which is where the bands meet).
/// - The chamfers meet each other in a crease, what their two prisms take off together: the
///   polygon of the part's outline from the first chamfer's contact on the top `(c + r, 20)` to
///   the strip's edges and on down the front to the second's `(0, 20 - c - r)`, and back along
///   the second chamfer to where the chamfers' lines cross and along the first, its area by the
///   shoelace formula. Each chamfer's other contact lies `r` along the strip from its edge.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn strip_blends_taken(c: f64, r: f64, chamfer: bool) -> f64 {
    if !chamfer {
        return (1.0 - std::f64::consts::FRAC_PI_4) * r * r - 0.5 * c * c;
    }
    let line = |p: (f64, f64), q: (f64, f64)| p.0 * q.1 - q.0 * p.1;
    let (e1, e2) = ((c, 20.0), (0.0, 20.0 - c));
    let s = std::f64::consts::FRAC_1_SQRT_2 * r;
    let (t1, u1) = ((c + r, 20.0), (c - s, 20.0 - s));
    let (t2, u2) = ((0.0, 20.0 - c - r), (s, 20.0 - c + s));
    // the chamfers' lines t1-u1 and t2-u2 crossing
    let (dx1, dy1, dx2, dy2) = (u1.0 - t1.0, u1.1 - t1.1, u2.0 - t2.0, u2.1 - t2.1);
    let den = dx1 * dy2 - dy1 * dx2;
    let t = ((t2.0 - t1.0) * dy2 - (t2.1 - t1.1) * dx2) / den;
    let x = (t1.0 + dx1 * t, t1.1 + dy1 * t);
    let ring = [t1, e1, e2, t2, x];
    let twice: f64 = (0..5).map(|i| line(ring[i], ring[(i + 1) % 5])).sum();
    0.5 * twice.abs()
}

/// Both edges of a narrow strip blended wider than it is (a 20 cube's corner cut `c` at 45
/// degrees, both the strip's edges rounded or chamfered `r`): the two bands together cover the
/// strip, and it is swallowed. Refused before: the chamfers as their bands overlap (naming
/// `c / sqrt 2`), the rounds failing to sew. The rounds' ball rolls off the strip onto the top
/// and the front, one round of their corner: the strip and its two edges go and the round and
/// its two rails come, the strip's ends on the end faces becoming the round's (7 faces, 15
/// edges, 10 vertices, as before). The chamfers meet each other in a crease: the strip goes and
/// the two chamfers come (8 faces); the strip's two edges go and each chamfer's edge on its other
/// face and the crease come, and each end face gets the two chamfers' ends for the strip's one
/// (18 edges); the strip's 4 vertices go and the 6 ends of those three edges come (12
/// vertices). The volume taken is [`strip_blends_taken`] along the 20.
#[test]
fn both_edges_of_a_strip_blended_wider_than_it_swallow_it() {
    all_fixes();
    for (c, r) in [(0.2, 1.0), (0.5, 2.0)] {
        for (kind, counts) in [(Blend::Round, [7, 15, 10]), (Blend::Chamfer, [8, 18, 12])] {
            let b = prism(
                &[
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 20.0),
                    (c, 20.0),
                    (0.0, 20.0 - c),
                ],
                20.0,
            );
            let before = b.volume(1e-12).unwrap();
            let edges = [
                edge_at(&b, [c, 20.0, 10.0]),
                edge_at(&b, [0.0, 20.0 - c, 10.0]),
            ];
            let label = format!("{kind:?} {r} on a strip cut {c}");
            blend(&b, kind, &edges, &[r, r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            assert_eq!(b.counts().unwrap(), counts, "{label}");
            let want = before - 20.0 * strip_blends_taken(c, r, kind == Blend::Chamfer);
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// A 20 cube with its x = 0, y = 20 upright corner cut 3 x 3: a strip 3 sqrt 2 = 4.243 wide
/// between two 135 degree edges (SolidCraft #36478).
fn strip_part() -> Body {
    let cut = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (3.0, 20.0),
        (0.0, 17.0),
    ];
    prism(&cut, 20.0)
}

/// `b` with `tool` cut out of it, or joined to it.
fn with_tool(b: Body, tool: Body, op: BooleanOp) -> Body {
    boolean::boolean(b, tool, op).unwrap().unwrap()
}

/// `b` turned from the z axis to the unit `axis` and moved from the origin to `at`.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn placed(b: Body, at: [f64; 3], axis: [f64; 3]) -> Body {
    let z = Vec3::new(axis[0], axis[1], axis[2]);
    let off = if z.x.abs() < 0.5 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let (_, x) = off.cross(z).length_and_unit().unwrap();
    let y = z.cross(x);
    b.transform(&[
        [x.x, x.y, x.z, 0.0],
        [y.x, y.y, y.z, 0.0],
        [z.x, z.y, z.z, 0.0],
        [at[0], at[1], at[2], 1.0],
    ])
    .unwrap();
    b
}

/// [`strip_part`] with its top the plane `z = 20 + (p x + q y + o) / 4`.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn slanted_strip_part(p: f64, q: f64, o: f64) -> Body {
    let tall = prism(
        &[
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (3.0, 20.0),
            (0.0, 17.0),
        ],
        40.0,
    );
    let (_, up) = Vec3::new(-0.25 * p, -0.25 * q, 1.0)
        .length_and_unit()
        .unwrap();
    // a block standing on that plane over the whole part
    let over = make_box([-100.0, -100.0, 0.0], [200.0, 200.0, 60.0]).unwrap();
    let over = placed(over, [0.0, 0.0, 20.0 + 0.25 * o], [up.x, up.y, up.z]);
    with_tool(tall, over, BooleanOp::Subtract)
}

/// The strip's two edges only where they do not face each other: a notch 0.5 deep in the y = 20
/// face from z = 8 up leaves that edge from 0 to 8, one in the x = 0 face up to z = 12 leaves the
/// other from 12 to 20 (#36478). Each blend stops at its edge's ends, as before the strip was
/// planned. A chamfer `d` of a 135 degree edge takes `d^2 sin(135) / 2` a length, a round `r`
/// `r^2 (tan(pi/8) - pi/8)`, along 8 and 8.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_strip_s_edges_that_do_not_face_each_other_are_blended_each_to_its_own_ends() {
    all_fixes();
    let eighth = std::f64::consts::FRAC_PI_8;
    for (kind, size, each) in [
        (
            Blend::Chamfer,
            2.2,
            0.5 * 2.2 * 2.2 * std::f64::consts::FRAC_1_SQRT_2,
        ),
        (Blend::Round, 5.2, 5.2 * 5.2 * (eighth.tan() - eighth)),
    ] {
        let high = make_box([-1.0, 19.5, 8.0], [30.0, 5.0, 30.0]).unwrap();
        let low = make_box([-1.0, -1.0, -1.0], [1.5, 30.0, 13.0]).unwrap();
        let b = with_tool(strip_part(), high, BooleanOp::Subtract);
        let b = with_tool(b, low, BooleanOp::Subtract);
        let before = b.volume(1e-12).unwrap();
        assert!((before - 7703.0).abs() < 1e-6, "{before}");
        let edges = [
            edge_at(&b, [3.0, 20.0, 4.0]),
            edge_at(&b, [0.0, 17.0, 16.0]),
        ];
        blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{kind:?}");
        let (got, want) = (b.volume(1e-12).unwrap(), before - 16.0 * each);
        assert!((got - want).abs() < 1e-6, "{kind:?}: {got} vs {want}");
    }
}

/// The parts of [`a_strip_with_something_beside_it_is_not_cut_through_that`], made on `part`: what
/// stands in the way, the part with it, and the edges picked besides the strip's.
fn strip_obstacles(part: impl Fn() -> Body) -> Vec<(&'static str, Body, Vec<[f64; 3]>)> {
    let bar = |base: [f64; 3], axis: [f64; 3], r: f64, h: f64| {
        placed(make_cylinder([0.0; 3], r, h).unwrap(), base, axis)
    };
    let up = [0.0, 0.0, 1.0];
    let cut = |tool| with_tool(part(), tool, BooleanOp::Subtract);
    let join = |tool| with_tool(part(), tool, BooleanOp::Union);
    vec![
        (
            "bore under the strip",
            cut(bar([3.5, 19.5, -1.0], up, 0.2, 30.0)),
            vec![],
        ),
        (
            "bore across a band",
            cut(bar([3.5, 18.8, -1.0], up, 0.4, 30.0)),
            vec![],
        ),
        (
            "boss beside the strip",
            join(bar([4.5, 19.0, 10.0], [0.0, 1.0, 0.0], 0.8, 5.0)),
            vec![],
        ),
        (
            "pocket beside the strip",
            cut(make_box([4.0, 19.0, 9.0], [1.0, 5.0, 2.0]).unwrap()),
            vec![],
        ),
        (
            "boss on an end face",
            join(bar([3.5, 19.4, 19.0], up, 0.4, 5.0)),
            vec![],
        ),
        ("a third edge apart", part(), vec![[20.0, 0.0, 10.0]]),
        ("a third edge at its end", part(), vec![[10.0, 20.0, 20.0]]),
    ]
}

/// What is beside a strip (a bore along the part, a boss or a pocket in the band on the face
/// beyond, a boss on an end face over the section, a third edge picked) is not cut through or
/// left floating by blends wider than the strip (#36478):
///
/// - two chamfers take their own bars of the part, a bore or a pocket left as it was beside them,
///   and a third edge gets its own; a boss in the band stays standing on the part (#36570), and
///   with one on an end face they are refused, the part untouched;
/// - two rounds of 6, whose ball stays clear of the strip (`r >= c / (2 - sqrt 2)`), are the round
///   of the part's corner as if it were never cut: the same volume as that round on the same part
///   with its corner whole, or refused where that is; with a bore or a pocket, the volume of the
///   whole cube rounded first and opened after.
#[test]
fn a_strip_with_something_beside_it_is_not_cut_through_that() {
    all_fixes();
    let whole = || make_box([0.0; 3], [20.0, 20.0, 20.0]).unwrap();
    let at = |b: &Body, picks: &[[f64; 3]]| -> Vec<usize> {
        picks.iter().map(|&p| edge_at(b, p)).collect()
    };
    let rounded_whole = || {
        let b = whole();
        let edge = edge_at(&b, [0.0, 20.0, 10.0]);
        blend(&b, Blend::Round, &[edge], &[6.0], &[], Corners::Filled).unwrap();
        b
    };
    let strip = [[3.0, 20.0, 10.0], [0.0, 17.0, 10.0]];
    let mut rounded = 0;
    for (((what, part, more), (_, uncut, _)), (_, opened, _)) in strip_obstacles(strip_part)
        .into_iter()
        .zip(strip_obstacles(whole))
        .zip(strip_obstacles(rounded_whole))
    {
        let picks = [&strip[..], &more].concat();
        let b = part.copy().unwrap();
        let before = b.volume(1e-12).unwrap();
        let sizes = vec![3.0; picks.len()];
        let made = blend(
            &b,
            Blend::Chamfer,
            &at(&b, &picks),
            &sizes,
            &[],
            Corners::Filled,
        );
        if what == "boss beside the strip" {
            assert!(made.is_ok(), "{what}, chamfers: {made:?}");
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            assert_eq!(b.solid_count().unwrap(), 1, "{what}");
            let plain = strip_chamfer_bars()
                .into_iter()
                .fold(strip_part(), |p, bar| {
                    with_tool(p, bar, BooleanOp::Subtract)
                });
            // 4 of the boss outside, and under it down to a plane tan(pi/8) deep each mm in from
            // x = 6: at the disc's middle, 1.5 in
            let boss = std::f64::consts::PI * 0.64 * (4.0 + 1.5 * (std::f64::consts::SQRT_2 - 1.0));
            let (got, want) = (
                b.volume(1e-12).unwrap(),
                plain.volume(1e-12).unwrap() + boss,
            );
            assert!((got - want).abs() < 1e-6, "{what}: {got} vs {want}");
        } else if what.starts_with("boss") {
            assert!(made.is_err(), "{what}, chamfers: {made:?}");
            assert_eq!(b.volume(1e-12).unwrap(), before, "{what}, chamfers");
        } else {
            assert!(made.is_ok(), "{what}, chamfers: {made:?}");
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{what}, chamfers"
            );
            let left = strip_chamfer_bars()
                .into_iter()
                .fold(part.copy().unwrap(), |p, bar| {
                    with_tool(p, bar, BooleanOp::Subtract)
                });
            let want = left.volume(1e-12).unwrap()
                - match what {
                    "a third edge apart" => 20.0 * 4.5,
                    "a third edge at its end" => third_chamfer_at_the_end(),
                    _ => 0.0,
                };
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{what}, chamfers: {got} vs {want}"
            );
        }

        let b = part;
        let sizes = vec![6.0; picks.len()];
        let made = blend(
            &b,
            Blend::Round,
            &at(&b, &picks),
            &sizes,
            &[],
            Corners::Filled,
        );
        let corner = [&[[0.0, 20.0, 10.0]][..], &more].concat();
        let sizes = vec![6.0; corner.len()];
        let opening = what.starts_with("bore") || what.starts_with("pocket");
        let (uncut, want) = if opening {
            (opened, Ok(()))
        } else {
            let made = blend(
                &uncut,
                Blend::Round,
                &at(&uncut, &corner),
                &sizes,
                &[],
                Corners::Filled,
            );
            (uncut, made.map(|_| ()))
        };
        assert_eq!(
            made.is_ok(),
            want.is_ok(),
            "{what}, rounds: {made:?} vs {want:?}"
        );
        if want.is_ok() {
            rounded += 1;
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{what}, rounds"
            );
            let (got, want) = (b.volume(1e-12).unwrap(), uncut.volume(1e-12).unwrap());
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{what}, rounds: {got} vs {want}"
            );
        } else {
            assert_eq!(b.volume(1e-12).unwrap(), before, "{what}, rounds");
        }
    }
    assert!(rounded >= 5, "{rounded} parts rounded");
}

/// Both edges of an uneven corner cut (`x` along one side of a 20 cube's corner, `y` along the
/// other) rounded wider than the cut (#36478). The ball rolls off the cut onto the faces beyond,
/// so the round is the whole corner's, `(1 - pi/4) r^2` a length, whichever side is the longer;
/// the executives rounded one of the edges and left the other. With a boss on the cut they still
/// did so, saying nothing, where the ball rolls under the boss: that is refused, the part as it was.
#[test]
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn both_edges_of_an_uneven_strip_are_rounded_and_with_a_boss_on_it_refused() {
    all_fixes();
    for (x, y, r) in [
        (1.0_f64, 3.0_f64, 5.0),
        (3.0, 1.0, 5.0),
        (0.5, 2.0, 5.0),
        (0.2, 0.6, 1.5),
        (0.2, 0.6, 2.5),
    ] {
        let part = || {
            let cut = [
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 20.0),
                (x, 20.0),
                (0.0, 20.0 - y),
            ];
            prism(&cut, 20.0)
        };
        let round = |b: &Body| {
            let edges = [edge_at(b, [x, 20.0, 5.0]), edge_at(b, [0.0, 20.0 - y, 5.0])];
            blend(b, Blend::Round, &edges, &[r; 2], &[], Corners::Filled)
        };
        let b = part();
        round(&b).unwrap_or_else(|e| panic!("{x} x {y}, {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let want = 8000.0 - 20.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{x} x {y}, {r}: {got} vs {want}"
        );

        // the boss square to the cut at its middle, rooted 1 into the part
        let n = (x * x + y * y).sqrt();
        let out = [-y / n, x / n, 0.0];
        let base = [0.5 * x - out[0], 20.0 - 0.5 * y - out[1], 10.0];
        let boss = make_cylinder([0.0; 3], 0.3 * n, 4.0).unwrap();
        let b = with_tool(part(), placed(boss, base, out), BooleanOp::Union);
        let before = b.volume(1e-12).unwrap();
        assert!(round(&b).is_err(), "{x} x {y}, {r}: a boss on the cut");
        assert_eq!(b.volume(1e-12).unwrap(), before, "{x} x {y}, {r}");
    }
}

/// What the two chamfers of 3 of [`strip_part`]'s strip take, each a bar past the part all round:
/// the half-space past the line of its two contact points, on the strip and on the face beyond.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn strip_chamfer_bars() -> [Body; 2] {
    let back = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let bar = |[p, q]: [(f64, f64); 2]| {
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let l = (dx * dx + dy * dy).sqrt();
        let (dx, dy) = (dx / l, dy / l);
        // from 3 before the first point to 3 past the second, 6 deep on the left of that
        let at = |(x, y): (f64, f64), a: f64, o: f64| (x + dx * a - dy * o, y + dy * a + dx * o);
        let ring = [
            at(p, -3.0, 0.0),
            at(q, 3.0, 0.0),
            at(q, 3.0, 6.0),
            at(p, -3.0, 6.0),
        ];
        let bar = prism(&ring, 22.0);
        bar.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, -1.0, 1.0],
        ])
        .unwrap();
        bar
    };
    [
        bar([(3.0 - back, 20.0 - back), (6.0, 20.0)]),
        bar([(0.0, 14.0), (back, 17.0 + back)]),
    ]
}

/// What a third chamfer of 3, of the edge the top (z = 20) and the face y = 20 meet in, takes off
/// what the two of the strip left: over the depth `u` from y = 20, `3 - u` high, from the strip's
/// chamfers to x = 20. They leave the part from x = 6 - (1 + sqrt 2) u, to their crease, which is
/// where x = u, and from there on x = (6 - u) / (1 + sqrt 2).
fn third_chamfer_at_the_end() -> f64 {
    let slope = 1.0 + std::f64::consts::SQRT_2;
    let crease = 6.0 / (1.0 + slope);
    // Simpson's rule, exact for these quadratics
    let over = |from: f64, to: f64, x: &dyn Fn(f64) -> f64| {
        let f = |u: f64| (20.0 - x(u)) * (3.0 - u);
        (to - from) / 6.0 * (f(from) + 4.0 * f(0.5 * (from + to)) + f(to))
    };
    over(0.0, crease, &|u| 6.0 - slope * u) + over(crease, 3.0, &|u| (6.0 - u) / slope)
}

/// A 20 cube's corner cut 3 along one side and 2 along the other, both edges of the cut rounded
/// (#36478): at each of these radii the ball rolls off the cut, so the round is the whole
/// corner's. From 7.2111 on the executives round one edge only (7894.469 and 7840.192).
#[test]
fn an_uneven_strip_is_rounded_as_the_corner_beyond_at_every_radius_past_it() {
    all_fixes();
    let cut = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (3.0, 20.0),
        (0.0, 18.0),
    ];
    for r in [6.49_f64, 7.2111, 10.8167] {
        let b = prism(&cut, 20.0);
        let edges = [
            edge_at(&b, [3.0, 20.0, 10.0]),
            edge_at(&b, [0.0, 18.0, 10.0]),
        ];
        blend(&b, Blend::Round, &edges, &[r; 2], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{r}");
        let want = 8000.0 - 20.0 * (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
        let got = b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-9 * want, "{r}: {got} vs {want}");
    }
}

/// Two rounds of different radii on a strip's two edges, together wider than it (#36478): each
/// edge's round is the one it has alone, the two meeting in a crease, so what they take is what
/// the two alone take together. `(x, y)` is the cut, `r` the radius at the edge on y = 20 and at
/// the one on x = 0. The executives refuse some of these and leave one edge sharp in others.
#[test]
fn a_strip_s_edges_rounded_at_two_radii_each_get_their_own_round() {
    all_fixes();
    for (x, y, r) in [
        (3.0, 3.0, [6.0, 8.0]),
        (3.0, 3.0, [8.0, 12.0]),
        (3.0, 2.0, [6.0, 8.0]),
        (3.0, 2.0, [4.0, 4.5]),
        (3.0, 2.0, [2.0, 9.0]),
        (1.0, 3.0, [5.0, 3.0]),
    ] {
        let cut = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (x, 20.0),
            (0.0, 20.0 - y),
        ];
        let b = prism(&cut, 20.0);
        let edges = [
            edge_at(&b, [x, 20.0, 10.0]),
            edge_at(&b, [0.0, 20.0 - y, 10.0]),
        ];
        let what = format!("{x} x {y}, {r:?}");
        blend(&b, Blend::Round, &edges, &r, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        let want = 8000.0 - 20.0 * (0.5 * x * y + two_rounds_take([x, y], r));
        let got = b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-3, "{what}: {got} vs {want}");
    }
}

/// The area of the corner `cut` that the rounds of radii `r` of its two edges take, either or
/// both: counted over the depth from y = 20 in thin slices, each round's part of a slice an
/// interval.
#[allow(clippy::disallowed_methods)] // a test's measure, not ops geometry
fn two_rounds_take([x, y]: [f64; 2], r: [f64; 2]) -> f64 {
    let c = (x * x + y * y).sqrt();
    // each edge's point, the direction into the strip and the direction into the face beyond
    let edges = [
        ((x, 20.0), (-x / c, -y / c), (1.0, 0.0)),
        ((0.0, 20.0 - y), (x / c, y / c), (0.0, -1.0)),
    ];
    let taken = |(px, py): (f64, f64)| {
        edges.iter().zip(r).any(|(&(v, s, f), r)| {
            let half = 0.5 * (s.0 * f.0 + s.1 * f.1).acos();
            let (sum, reach) = ((s.0 + f.0, s.1 + f.1), r / half.tan());
            let l = (sum.0 * sum.0 + sum.1 * sum.1).sqrt();
            let k = r / half.sin() / l;
            let centre = (v.0 + sum.0 * k, v.1 + sum.1 * k);
            let (dx, dy) = (px - centre.0, py - centre.1);
            let along = |d: (f64, f64)| (px - v.0) * d.0 + (py - v.1) * d.1;
            dx * dx + dy * dy > r * r && along(s) < reach && along(f) < reach
        })
    };
    // slices in y; in each, the ends of what is taken found by bisection from a coarse walk
    let (deep, wide) = (14.0, 14.0);
    let (slices, steps) = (4000_u32, 200_u32);
    let mut area = 0.0;
    for i in 0..slices {
        let py = 20.0 - deep * (f64::from(i) + 0.5) / f64::from(slices);
        let from = ((py - (20.0 - y)) * x / y).max(0.0);
        let hit = |px: f64| taken((px, py));
        let step = wide / f64::from(steps);
        for n in 0..steps {
            let (lo, hi) = (from + step * f64::from(n), from + step * f64::from(n + 1));
            let (at_lo, at_hi) = (hit(lo + 1e-9), hit(hi + 1e-9));
            let share = if at_lo == at_hi {
                f64::from(u8::from(at_lo))
            } else {
                let (mut a, mut b) = (lo, hi);
                for _ in 0..30 {
                    let m = 0.5 * (a + b);
                    if hit(m + 1e-9) == at_lo {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                let first = (a - lo) / step;
                if at_lo {
                    first
                } else {
                    1.0 - first
                }
            };
            area += share * step * deep / f64::from(slices);
        }
    }
    area
}

/// A strip's two edges chamfered with the part's other three uprights (#36478, found in review):
/// each chamfer takes its own corner, wherever the picks come in the list.
#[test]
fn a_strip_s_edges_and_the_other_uprights_are_all_chamfered() {
    all_fixes();
    let picks = [
        [0.0, 0.0, 10.0],
        [3.0, 20.0, 10.0],
        [20.0, 0.0, 10.0],
        [0.0, 17.0, 10.0],
        [20.0, 20.0, 10.0],
    ];
    let b = strip_part();
    let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
    blend(&b, Blend::Chamfer, &edges, &[3.0; 5], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let left = strip_chamfer_bars()
        .into_iter()
        .fold(strip_part(), |p, bar| {
            with_tool(p, bar, BooleanOp::Subtract)
        });
    let want = left.volume(1e-12).unwrap() - 3.0 * 20.0 * 4.5;
    let got = b.volume(1e-12).unwrap();
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// The part of the polygon `ring` where `side` is not negative, `side` being linear.
fn kept(ring: &[[f64; 2]], side: impl Fn([f64; 2]) -> f64) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for (i, &p) in ring.iter().enumerate() {
        let q = ring[(i + 1) % ring.len()];
        let (a, b) = (side(p), side(q));
        if a >= 0.0 {
            out.push(p);
        }
        if a * b < 0.0 {
            let t = a / (a - b);
            out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
        }
    }
    out
}

/// A third upright whose chamfer meets the strip's own across the wider face between them (#36478,
/// found in review): that face is a strip to its two edges too, but the narrow one's pair goes
/// first and the third is still blended, whatever order they are picked in. The volume is the
/// section's area, cut by each chamfer's line through its two contact points, times the height;
/// 4203.438259 is the review's for 5.1.
#[test]
fn an_edge_between_two_narrow_faces_is_chamfered_with_the_edges_beyond_both() {
    all_fixes();
    let uneven = [
        [0.0, 0.0],
        [17.0, 0.0],
        [20.0, 2.0],
        [20.0, 12.0],
        [0.0, 12.0],
    ];
    // the chamfers of the strip's edge and of the third overlap across the face between them
    let left = [
        [0.0, 0.0],
        [12.1, 0.0],
        [12.1, 9.0],
        [1.13, 9.0],
        [0.0, 5.77],
    ];
    let below = [
        [0.0, 0.0],
        [6.93, 0.0],
        [10.3, 1.13],
        [10.3, 13.1],
        [0.0, 13.1],
    ];
    for (outline, picked, d, named) in [
        (uneven, [1, 2, 3], 4.9, None),
        (uneven, [1, 2, 3], 5.1, Some(4203.438259)),
        (uneven, [1, 2, 3], 6.0, None),
        (left, [3, 4, 0], 3.7714, None),
        (below, [1, 2, 0], 3.6588, None),
    ] {
        let part = || prism(&outline.map(|[x, y]| (x, y)), 20.0);
        let mut ring = outline.to_vec();
        for i in picked {
            let v = outline[i];
            let [a, c] = [outline[(i + 4) % 5], outline[(i + 1) % 5]].map(|to| {
                let (x, y) = (to[0] - v[0], to[1] - v[1]);
                let l = det::sqrt(x * x + y * y);
                [v[0] + x / l * d, v[1] + y / l * d]
            });
            let side = |p: [f64; 2]| (c[0] - a[0]) * (p[1] - a[1]) - (c[1] - a[1]) * (p[0] - a[0]);
            ring = kept(&ring, |p| -side(p) * side(v).signum());
        }
        let twice: f64 = (0..ring.len())
            .map(|i| (ring[i], ring[(i + 1) % ring.len()]))
            .map(|(p, q)| p[0] * q[1] - q[0] * p[1])
            .sum();
        let want = 10.0 * twice;
        let [p, q, s] = picked;
        for order in [[p, q, s], [s, q, p], [q, s, p]] {
            let b = part();
            let edges = order.map(|i: usize| edge_at(&b, [outline[i][0], outline[i][1], 10.0]));
            blend(&b, Blend::Chamfer, &edges, &[d; 3], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let got = b.volume(1e-12).unwrap();
            assert!((got - want).abs() < 1e-9 * want, "{d}: {got} vs {want}");
            if let Some(named) = named {
                assert!((got - named).abs() < 1e-5, "{got} vs {named}");
            }
        }
    }
}

/// A wedge 30 long whose sharp edge is cut by a flat, a long edge of it, the other and one or both
/// of its end edges rounded at once (tangency-labs/solidcraft#39091). One ball rolls off the flat on
/// to the two long faces, so the part is the wedge those faces make, its one edge rounded: from the
/// section goes `r^2 (1 / tan(t/2) - (pi - t) / 2)`, less the tip the flat had already taken, `t` the
/// angle between the faces. The round takes all of the end edges, so nothing picked is left out.
/// Where it is so small that some of what an end edge's own round takes is still there, the round is
/// refused, not built with that pick left out unsaid.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form the test checks against
fn a_round_that_takes_a_flat_with_its_end_edges_is_the_round_of_the_wedge() {
    all_fixes();
    let length = 30.0;
    // the flat's width, the far end's top and bottom, the radius, which ends are picked
    let long = [0.0, length];
    for (w, top, bottom, r, ends) in [
        (9.0, -3.0, -11.0, 1.0, &long[..]),
        (3.0, -3.0, -11.0, 1.0, &long[..]),
        (3.0, -3.0, -11.0, 1.0, &long[..1]),
    ] {
        let part = || prism(&[(60.0, bottom), (60.0, top), (w, 0.0), (0.0, 0.0)], length);
        let mut picks = vec![[0.0, 0.0, 15.0], [w, 0.0, 15.0]];
        picks.extend(ends.iter().map(|&z| [0.5 * w, 0.0, z]));
        let b = part();
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        let sizes = vec![r; edges.len()];
        blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{w} {ends:?}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        // the two long faces fall by `low` and `high` a unit and meet `tip` above the flat
        let (low, high) = (-bottom / 60.0, -top / (60.0 - w));
        let tip = w * low * high / (low - high);
        let cos = (1.0 + low * high) / det::sqrt((1.0 + low * low) * (1.0 + high * high));
        let half = 0.5 * (std::f64::consts::PI - det::acos(cos));
        let round = r * r * (det::sqrt((1.0 + cos) / (1.0 - cos)) - half);
        let want = part().volume(1e-12).unwrap() - length * (round - 0.5 * w * tip);
        let got = b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-7, "{w} {ends:?}: {got} vs {want}");
        if w > 8.0 {
            assert!((got - 7266.594273).abs() < 1e-6, "{got}");
        }
    }
    let b = prism(
        &[(10.0, -17.0), (10.0, -2.0), (1.2, 0.0), (0.0, 0.0)],
        length,
    );
    let picks = [
        [0.0, 0.0, 15.0],
        [1.2, 0.0, 15.0],
        [0.6, 0.0, 0.0],
        [0.6, 0.0, length],
    ];
    let edges = picks.map(|p| edge_at(&b, p));
    let before = b.volume(1e-12).unwrap();
    assert!(blend(&b, Blend::Round, &edges, &[1.0; 4], &[], Corners::Filled).is_err());
    assert!((b.volume(1e-12).unwrap() - before).abs() < 1e-12);
}

/// A strip's top edge picked with its two long ones, a small boss on the top in the band's way
/// (#36478, #36570): 0.69.0 cut the boss loose and took its foot. It stands on the blends, whole
/// above the top, in one solid with the part.
///
/// The volume is the part's without the boss, the `3 pi r^2` of the boss above the top and the
/// column kept under it. The section `h` below the top is the block's less what the two long
/// blends take and what lies nearer the strip than the top blend's section there. Under the round
/// the column reaches down to the blends' faces: 7760.264135 + 1.026358 + 0.284740. Under the
/// chamfer that is 7967.968603, but the long chamfers' planes miss 0.0126 mm2 of the boss's foot,
/// and that sliver goes on down as far as the kept layer does, four times the chamfer.
#[test]
fn a_strip_with_its_end_edge_beside_a_boss_keeps_the_boss() {
    all_fixes();
    for (c, size, kind, [x, y], r, want, sliver) in [
        (
            1.0,
            1.309,
            Blend::Chamfer,
            [2.12, 19.89],
            0.11,
            7967.968603,
            0.0126378 * 4.0 * 1.309,
        ),
        (
            3.0,
            8.087,
            Blend::Round,
            [9.06, 19.67],
            0.33,
            7761.575233,
            0.0,
        ),
    ] {
        let cut = [
            (0.0, 0.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (c, 20.0),
            (0.0, 20.0 - c),
        ];
        let boss = placed(
            make_cylinder([0.0; 3], r, 4.0).unwrap(),
            [x, y, 19.0],
            [0.0, 0.0, 1.0],
        );
        let b = with_tool(prism(&cut, 20.0), boss, BooleanOp::Union);
        let edges = [
            edge_at(&b, [c, 20.0, 5.0]),
            edge_at(&b, [0.0, 20.0 - c, 5.0]),
            edge_at(&b, [c / 2.0, 20.0 - c / 2.0, 20.0]),
        ];
        blend(&b, kind, &edges, &[size; 3], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let got = b.volume(1e-12).unwrap();
        assert!(
            got > want - 2e-5 && got < want + sliver + 2e-5,
            "{kind:?}: {got} vs {want}"
        );
        assert_eq!(b.solid_count().unwrap(), 1, "{kind:?}");
        let over = make_box([-1.0, -1.0, 20.0], [22.0, 22.0, 9.0]).unwrap();
        let above = with_tool(b, over, BooleanOp::Intersect)
            .volume(1e-12)
            .unwrap();
        let whole = 3.0 * std::f64::consts::PI * r * r;
        assert!((above - whole).abs() < 1e-6, "{kind:?}: {above} vs {whole}");
    }
}

/// A boss square on the strip whose chamfers swallow it (#36570): the strip's own constructions
/// cut it loose too, and keep it standing instead of refusing the part. With the strip's end edge
/// and without it, the boss adds what stands outside the strip, `pi r^2 4.963`, and the column
/// under it down to the chamfers' planes, 0.078741 (from the disc's chords, each times the depth
/// of the nearer chamfer there, `(d - e) tan(pi/8)` at `e` in from the strip's edge).
#[test]
fn a_boss_on_a_strip_its_chamfers_swallow_stays_joined() {
    all_fixes();
    let (c, d, r) = (0.8, 0.721, 0.4223);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let outline = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (c, 20.0),
        (0.0, 20.0 - c),
    ];
    for ends in [0, 1] {
        let [plain, with_boss] = [false, true].map(|boss| {
            let mut b = prism(&outline, 30.0);
            if boss {
                let boss = placed(
                    make_cylinder([0.0; 3], r, 5.363).unwrap(),
                    [0.6431033113719351, 19.2774178864227, 6.889],
                    [-s, s, 0.0],
                );
                b = with_tool(b, boss, BooleanOp::Union);
            }
            let edges = [
                edge_at(&b, [c, 20.0, 28.5]),
                edge_at(&b, [0.0, 20.0 - c, 28.5]),
                edge_at(&b, [c / 2.0, 20.0 - c / 2.0, 30.0]),
            ];
            let edges = &edges[..2 + ends];
            let sizes = [d; 3];
            blend(
                &b,
                Blend::Chamfer,
                edges,
                &sizes[..2 + ends],
                &[],
                Corners::Filled,
            )
            .unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            assert_eq!(b.solid_count().unwrap(), 1, "ends {ends}, boss {boss}");
            b.volume(1e-12).unwrap()
        });
        let added = with_boss - plain;
        assert!((added - 2.859326).abs() < 2e-6, "ends {ends}: {added}");
    }
}

/// The same with one end edge, on wedges where the long edges' rounds were built only with one of
/// them left sharp (tangency-labs/solidcraft#39091, found in review): refused, though the two long
/// edges alone give the wedge rounded by one ball and leave nothing of the end edge. The volume is
/// that of the test above, worked out from the wedge.
#[test]
#[allow(clippy::disallowed_methods)] // the closed form the test checks against
fn a_strip_whose_end_edge_goes_with_it_is_rounded_as_its_long_edges_alone() {
    all_fixes();
    // the flat's width, the far end's distance, top and bottom, the length, the radius
    for (w, far, top, bottom, length, r) in [
        (
            10.843871816,
            81.262395433,
            -13.165393246,
            -26.523382404,
            50.030593416,
            2.0,
        ),
        (
            5.779859305,
            47.244218584,
            -7.607427794,
            -14.89968355,
            24.874689722,
            1.0,
        ),
        (
            2.075702174,
            51.810571904,
            -9.576084017,
            -36.75759945,
            8.149831223,
            1.0,
        ),
    ] {
        let part = prism(&[(far, bottom), (far, top), (w, 0.0), (0.0, 0.0)], length);
        let (low, high) = (-bottom / far, -top / (far - w));
        let tip = w * low * high / (low - high);
        let cos = (1.0 + low * high) / det::sqrt((1.0 + low * low) * (1.0 + high * high));
        let half = 0.5 * (std::f64::consts::PI - det::acos(cos));
        let round = r * r * (det::sqrt((1.0 + cos) / (1.0 - cos)) - half);
        let want = part.volume(1e-12).unwrap() - length * (round - 0.5 * w * tip);
        let sides = vec![[0.0, 0.0, 0.5 * length], [w, 0.0, 0.5 * length]];
        for end in [None, Some(0.0), Some(length)] {
            let mut picks = sides.clone();
            picks.extend(end.map(|z| [0.5 * w, 0.0, z]));
            let b = part.copy().unwrap();
            let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
            let sizes = vec![r; edges.len()];
            blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{w} {end:?}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{w} {end:?}: {got} vs {want}"
            );
            // the far edge, away from the flat, picked besides, last and first: its round takes
            // its own off, `r^2 (1 / tan(a/2) - (pi - a) / 2)` of the section, `a` its angle
            let cos = -high / det::sqrt(1.0 + high * high);
            let half = 0.5 * (std::f64::consts::PI - det::acos(cos));
            let round = r * r * (det::sqrt((1.0 + cos) / (1.0 - cos)) - half);
            let want = want - length * round;
            let far = [far, top, 0.5 * length];
            for first in [false, true] {
                let mut picks = picks.clone();
                picks.insert(if first { 0 } else { picks.len() }, far);
                let b = part.copy().unwrap();
                let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
                let sizes = vec![r; edges.len()];
                blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{w} {end:?} far {first}: {e:?}"));
                assert!(b.check(CheckLevel::All).unwrap().is_valid());
                let got = b.volume(1e-12).unwrap();
                assert!(
                    (got - want).abs() < 1e-9 * want,
                    "{w} {end:?} far {first}: {got} vs {want}"
                );
            }
        }
    }
    // steeper below, the long edges' rounds leave a piece of the end edge's own: that edge is
    // the one to leave out, and the refusal names it
    let (w, length) = (4.77376124, 44.216319778);
    let b = prism(
        &[
            (81.411399035, -75.560037756),
            (81.411399035, -14.903077364),
            (w, 0.0),
            (0.0, 0.0),
        ],
        length,
    );
    let end = [0.5 * w, 0.0, length];
    let edges = [[0.0, 0.0, 22.0], [w, 0.0, 22.0], end].map(|p| edge_at(&b, p));
    let made = blend(&b, Blend::Round, &edges, &[2.0; 3], &[], Corners::Filled);
    let Err(Error::StripEndLeftOver { at: Some(at) }) = made else {
        panic!("{made:?}");
    };
    assert_eq!(edge_at(&b, at), edges[2], "{at:?}");
    // the same with an edge far from the flat picked besides, last and first
    let far = edge_at(&b, [81.411399035, -14.903077364, 22.0]);
    for picks in [
        [edges[0], edges[1], edges[2], far],
        [far, edges[0], edges[1], edges[2]],
    ] {
        let made = blend(&b, Blend::Round, &picks, &[2.0; 4], &[], Corners::Filled);
        let Err(Error::StripEndLeftOver { at: Some(at) }) = made else {
            panic!("{made:?}");
        };
        assert_eq!(edge_at(&b, at), edges[2], "{at:?}");
    }
}

/// The strip's end edges chamfered with its two long edges, the chamfers wider than the strip
/// (#36478, found in review): the two long ones take the end edges away, so all are cut from the
/// part as it was. The volume is the section's area summed over the height: the square less the
/// corner cut (`y <= x + 17`), less each long chamfer's corner, and `h` below an end less what lies
/// within `d - h` of the strip. The volumes named are the review's, summed so by hand.
#[test]
fn a_strip_s_end_edges_are_chamfered_with_its_sides() {
    all_fixes();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let square = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
    for (d, one_end) in [
        (4.2469, 7662.5641),
        (4.4548, 7641.3454),
        (5.5154, 7521.3707),
    ] {
        let section = |from_strip: f64| {
            let ring = kept(&square, |[x, y]| (x + 17.0 - y) * s - from_strip);
            // each long chamfer's line through its two contact points, the part's side kept
            let beside = |a: [f64; 2], b: [f64; 2]| {
                move |[x, y]: [f64; 2]| {
                    let at =
                        |p: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
                    at([x, y]) * at([10.0, 5.0]).signum()
                }
            };
            let ring = kept(&ring, beside([3.0 + d, 20.0], [3.0 - d * s, 20.0 - d * s]));
            let ring = kept(&ring, beside([0.0, 17.0 - d], [d * s, 17.0 + d * s]));
            let twice: f64 = ring
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let q = ring[(i + 1) % ring.len()];
                    p[0] * q[1] - q[0] * p[1]
                })
                .sum();
            0.5 * twice
        };
        let steps = 20_000;
        let end: f64 = (0..steps)
            .map(|i| section(d - d * (f64::from(i) + 0.5) / f64::from(steps)) * d)
            .sum::<f64>()
            / f64::from(steps);
        for ends in [1.0, 2.0] {
            let mut picks = vec![[3.0, 20.0, 10.0], [0.0, 17.0, 10.0], [1.5, 18.5, 20.0]];
            if ends > 1.0 {
                picks.insert(0, [1.5, 18.5, 0.0]);
            }
            let b = strip_part();
            let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
            let sizes = vec![d; edges.len()];
            let made = blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).unwrap();
            assert_eq!(made.dropped, vec![false; edges.len()]);
            assert_eq!(made.made.len(), edges.len(), "{d}: a face for each edge");
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let want = section(0.0) * (20.0 - ends * d) + ends * end;
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-5,
                "{d}, {ends} ends: {got} vs {want}"
            );
            if ends < 2.0 {
                assert!((got - one_end).abs() < 1e-4, "{d}: {got} vs {one_end}");
            }
        }
    }
}

/// A plane: its origin, x and y directions.
type Plane = [[f64; 3]; 3];

/// The prism of the polygon `pts` drawn in `plane`, `from` to `from + h` along the plane's normal.
fn prism_in(plane: Plane, pts: &[(f64, f64)], from: f64, h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let [o, x, y] = plane.map(|v| Vec3::new(v[0], v[1], v[2]));
        let up = Vec3::new(
            x.y * y.z - x.z * y.y,
            x.z * y.x - x.x * y.z,
            x.x * y.y - x.y * y.x,
        );
        let o = o + up * from;
        let at = |(u, v): (f64, f64)| o + x * u + y * v;
        let mut curves = Vec::new();
        for (i, &p) in pts.iter().enumerate() {
            let q = pts[(i + 1) % pts.len()];
            curves.push(Curve::from(create_line_segment(at(p), at(q))?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

/// Strips so thin that what the kernel rounds off shows in the cut (#36478, found in review): two
/// of the chamfers are as wide as the strip to a ten-thousandth, on a part a millimetre across with
/// a slanted top, so that two corners of the second cut are welded; two are on strips 0.17 and
/// 0.003 wide, far from the origin. All are chamfered. The volumes are the review's: the part cut
/// by each chamfer's plane, worked out from its corners without a kernel.
#[test]
#[allow(clippy::type_complexity)] // the parts, as the review wrote them
fn the_edges_of_a_strip_a_few_thousandths_wide_are_chamfered() {
    all_fixes();
    let parts: [(
        Plane,
        &[(f64, f64)],
        f64,
        Option<(Plane, &[(f64, f64)])>,
        [[f64; 3]; 2],
        f64,
        f64,
    ); 4] = [
        (
            [
                [4.894068947769208, 3.4102232774480457, -2.5318511715657013],
                [0.7326751192373795, 0.645502060130519, 0.21567164861832785],
                [0.6532630199835447, -0.7559005697492334, 0.04314806339528303],
            ],
            &[
                (0.0, 0.17814742665770852),
                (0.15000000000000002, 0.0),
                (1.0, 0.0),
                (1.0708632804600213, 1.08804254353579),
                (0.0, 1.0),
            ],
            1.0,
            Some((
                [
                    [4.894068947769208, 3.4102232774480457, -2.5318511715657013],
                    [0.7326751192373795, 0.645502060130519, 0.21567164861832785],
                    [0.1908784858816479, 0.10927680000823775, -0.9755121652790852],
                ],
                &[
                    (-3.0, 0.4781799643856102),
                    (3.0, 1.12182003561439),
                    (3.0, 3.0),
                    (-3.0, 3.0),
                ],
            )),
            [
                [5.049464016557923, 3.2978990767867744, -2.723571306730444],
                [5.106029613019937, 3.5654769855787993, -3.021089765527787],
            ],
            0.2329106,
            0.887013979123,
        ),
        (
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[
                (0.0, 0.00978092710516497),
                (0.015, 0.0),
                (1.0, 0.0),
                (0.8304324759973245, 0.9167442503352454),
                (0.0, 1.0),
            ],
            1.0,
            Some((
                [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
                &[
                    (-3.0, 1.0230448399492553),
                    (3.0, 0.5769551600507449),
                    (3.0, 3.0),
                    (-3.0, 3.0),
                ],
            )),
            [
                [0.0, 0.00978092710516497, 0.20332619773176966],
                [0.015, 0.0, 0.20332619773176966],
            ],
            0.01790535,
            0.669320775358,
        ),
        (
            [
                [142901.5634430359, 92031.85029684892, 52100.38813502367],
                [
                    0.43994573960085326,
                    0.12081457774490506,
                    -0.8898604295120548,
                ],
                [0.6820687000193777, -0.6895230186700225, 0.24359863541911772],
            ],
            &[
                (0.0, 0.14065357488206706),
                (0.1, 0.0),
                (1000.0, 0.0),
                (834.0380568764951, 1012.2282700401042),
                (0.0, 1000.0),
            ],
            1000.0,
            None,
            [
                [142743.57839435726, 91838.50093468743, 51996.029892367005],
                [142782.2575469711, 91885.95836367669, 52021.48363420878],
            ],
            0.09625,
            923133150.006,
        ),
        (
            [
                [-2488.9107621979947, 2376.155016086641, -1570.4261471245218],
                [0.37790606408379124, 0.3890109478628677, 0.8401532533838874],
                [
                    0.8074437740165797,
                    -0.5824902251744177,
                    -0.09348630583201917,
                ],
            ],
            &[
                (0.0, 0.002),
                (0.002, 0.0),
                (20.0, 0.0),
                (19.697905008340094, 18.948738312317616),
                (0.0, 20.0),
            ],
            20.0,
            None,
            [
                [-2487.5434312555017, 2378.3087795819033, -1572.0360441618707],
                [-2487.542572180082, 2378.306836579557, -1572.037911440989],
            ],
            0.003999,
            7729.32845332,
        ),
    ];
    for (plane, outline, h, above, picks, d, want) in parts {
        let mut b = prism_in(plane, outline, 0.0, h);
        if let Some((plane, outline)) = above {
            b = with_tool(b, prism_in(plane, outline, -5.0, 10.0), BooleanOp::Subtract);
        }
        let whole = b.volume(1e-12).unwrap();
        let edges = picks.map(|p| pick::edges(&b, &[p], 1e-4).unwrap().unwrap()[0]);
        blend(&b, Blend::Chamfer, &edges, &[d; 2], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let taken = whole - b.volume(1e-12).unwrap();
        assert!(
            (taken - (whole - want)).abs() < 1e-3 * taken,
            "{d}: {taken} vs {}",
            whole - want
        );
    }
}

/// A closed void (a cylinder of 0.5, 6 long) that a strip's blends open (#36478, found in review):
/// the part is one shell less, not refused. The shape is the solid part's blended first and hollowed
/// after, whichever comes first. The volumes named are the review's, of the part less exact bars.
#[test]
fn a_closed_void_a_strip_s_blends_reach_is_opened() {
    all_fixes();
    for (x, y, kind, size, named) in [
        (3.0, 3.0, Blend::Chamfer, 3.0, 7784.7445),
        (3.0, 3.0, Blend::Chamfer, 4.0, 7710.6546),
        (3.0, 2.0, Blend::Round, 7.2111, 7772.4753),
    ] {
        let part = || {
            prism(
                &[
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 20.0),
                    (x, 20.0),
                    (0.0, 20.0 - y),
                ],
                20.0,
            )
        };
        let void = || {
            placed(
                make_cylinder([0.0; 3], 0.5, 6.0).unwrap(),
                [3.6, 18.6, 7.0],
                [0.0, 0.0, 1.0],
            )
        };
        let blended = |b: Body| {
            let edges = [
                edge_at(&b, [x, 20.0, 10.0]),
                edge_at(&b, [0.0, 20.0 - y, 10.0]),
            ];
            blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            b
        };
        let hollow = with_tool(part(), void(), BooleanOp::Subtract);
        let got = blended(hollow).volume(1e-12).unwrap();
        let after = with_tool(blended(part()), void(), BooleanOp::Subtract);
        let want = after.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{x} x {y}, {kind:?} {size}: {got} vs {want}"
        );
        assert!((got - named).abs() < 1e-3, "{got} vs {named}");
    }
}

/// A boss on the strip itself leaves the round of the corner refused, the part untouched, as before
/// the strip was planned (#36478): the boss was left floating. Two chamfers keep it standing on
/// the part (#36570). A notch refuses that round too where it splits one of the strip's edges
/// with one part of it picked, for two rounds of one radius: they are one round of the corner, and
/// it cannot take the whole of the other edge without the part not picked. Two chamfers each take
/// their own edge as far as it was picked.
#[test]
fn a_strip_with_something_on_it_is_not_left_with_it_loose() {
    all_fixes();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let bar = |base: [f64; 3], h: f64| {
        placed(make_cylinder([0.0; 3], 0.8, h).unwrap(), base, [-s, s, 0.0])
    };
    let notch = make_box([-1.0, 19.5, 9.0], [30.0, 5.0, 3.0]).unwrap();
    for (what, b, z) in [
        (
            "boss",
            with_tool(strip_part(), bar([1.5, 18.5, 10.0], 5.0), BooleanOp::Union),
            10.0,
        ),
        (
            "notch",
            with_tool(strip_part(), notch, BooleanOp::Subtract),
            4.0,
        ),
    ] {
        let before = b.volume(1e-12).unwrap();
        for (kind, size) in [(Blend::Chamfer, 3.0), (Blend::Round, 6.0)] {
            let b = b.copy().unwrap();
            let edges = [edge_at(&b, [3.0, 20.0, z]), edge_at(&b, [0.0, 17.0, z])];
            let made = blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled);
            if what == "boss" && kind == Blend::Chamfer {
                made.unwrap();
                assert!(b.check(CheckLevel::All).unwrap().is_valid());
                assert_eq!(b.solid_count().unwrap(), 1);
                // the boss's 5 outside the strip, and under it down to the nearer chamfer's plane,
                // tan(pi/8) deep each mm out from the line its band ends on: 3 - 3 / sqrt(2) + |u|
                // at u across from the strip's middle, and |u| over the disc sums to 4 r^3 / 3
                let disc = std::f64::consts::PI * 0.64;
                let under = (3.0 - 3.0 * s) * disc + 4.0 * 0.8 * 0.64 / 3.0;
                let boss = 5.0 * disc + (std::f64::consts::SQRT_2 - 1.0) * under;
                let plain = strip_chamfer_bars()
                    .into_iter()
                    .fold(strip_part(), |p, bar| {
                        with_tool(p, bar, BooleanOp::Subtract)
                    });
                let want = plain.volume(1e-12).unwrap() + boss;
                let got = b.volume(1e-12).unwrap();
                assert!((got - want).abs() < 1e-6, "{got} vs {want}");
                continue;
            }
            if what == "notch" && kind == Blend::Chamfer {
                made.unwrap();
                assert!(b.check(CheckLevel::All).unwrap().is_valid());
                // both chamfers up to the notch at z = 9; past it only the edge picked whole,
                // whose section, 3 back along faces 135 degrees apart, stays clear of the notch
                let one = 0.5 * 3.0 * 3.0 * s;
                let want = before - 9.0 * strip_blends_taken(3.0, 3.0, true) - 11.0 * one;
                let got = b.volume(1e-12).unwrap();
                assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
                // the part of the other edge that was not picked is as sharp as it was
                let edge = b.classify_point([3.001, 19.998, 16.0]).unwrap();
                assert_eq!(edge, PointClass::Inside);
                continue;
            }
            assert!(made.is_err(), "{what}, {kind:?}: {made:?}");
            assert_eq!(b.volume(1e-12).unwrap(), before, "{what}, {kind:?}");
        }
    }
}

/// A hole through the strip, a pit in it, or a slot across it cutting both its edges in two, one
/// part of each picked (#36478): the blends take what they take of the part without the opening,
/// less what the opening had taken.
#[test]
fn a_strip_with_an_opening_in_it_is_blended_round_the_opening() {
    all_fixes();
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let bar = |base: [f64; 3], h: f64| {
        placed(make_cylinder([0.0; 3], 0.8, h).unwrap(), base, [-s, s, 0.0])
    };
    let hole = || bar([5.0, 15.0, 10.0], 20.0);
    let pit = || bar([1.7, 18.3, 10.0], 20.0);
    let slot = || make_box([-1.0, 6.0, 9.0], [30.0, 20.0, 2.0]).unwrap();
    // across the line the round ends on, where two rounds meeting in a crease end short of it
    let pocket = || make_box([5.0, 19.0, 9.0], [2.0, 5.0, 1.0]).unwrap();
    for (what, tool, z, height) in [
        ("hole", &hole as &dyn Fn() -> Body, 10.0, 20.0),
        ("pit", &pit, 10.0, 20.0),
        ("slot", &slot, 4.0, 9.0),
        ("pocket", &pocket, 4.0, 20.0),
    ] {
        for (kind, size) in [(Blend::Chamfer, 3.0), (Blend::Round, 6.0)] {
            // a chamfer whose contact line a pocket cuts is refused, as in 0.69.0
            if what == "pocket" && kind == Blend::Chamfer {
                continue;
            }
            let b = with_tool(strip_part(), tool(), BooleanOp::Subtract);
            let before = b.volume(1e-12).unwrap();
            let edges = [edge_at(&b, [3.0, 20.0, z]), edge_at(&b, [0.0, 17.0, z])];
            blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{what}, {kind:?}: {e:?}"));
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{what}, {kind:?}"
            );
            let got = b.volume(1e-12).unwrap();
            let want = if what == "slot" {
                before - height * strip_blends_taken(3.0, size, kind == Blend::Chamfer)
            } else {
                let whole = strip_part();
                let edges = [
                    edge_at(&whole, [3.0, 20.0, z]),
                    edge_at(&whole, [0.0, 17.0, z]),
                ];
                blend(&whole, kind, &edges, &[size; 2], &[], Corners::Filled).unwrap();
                let left = with_tool(whole, tool(), BooleanOp::Subtract);
                left.volume(1e-12).unwrap()
            };
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{what}, {kind:?}: {got} vs {want}"
            );
        }
    }
}

/// A round hole from the side that cuts both edges of a strip in two, the parts above it chamfered
/// (tangency-labs/solidcraft#36568): each flat runs on past its edge's end to the hole's wall. So
/// the part is, above the hole's middle, the strip chamfered whole and then drilled, and below it
/// the strip only drilled. 0.70.0 built these.
#[test]
fn a_strip_s_edges_that_end_at_a_side_hole_are_chamfered_to_its_wall() {
    all_fixes();
    let side = |x: f64, r: f64| {
        let hole = make_cylinder([0.0; 3], r, 20.0).unwrap();
        placed(hole, [x, 10.0, 9.0], [0.0, 1.0, 0.0])
    };
    let half = |from: f64| make_box([-5.0, -5.0, from], [40.0, 40.0, 30.0]).unwrap();
    for (x, r, size) in [(3.8, 4.2, 2.68), (3.7, 4.1, 4.14), (3.4, 5.3, 3.58)] {
        let b = with_tool(strip_part(), side(x, r), BooleanOp::Subtract);
        let edges = [
            edge_at(&b, [3.0, 20.0, 17.0]),
            edge_at(&b, [0.0, 17.0, 17.0]),
        ];
        let label = format!("hole {r} at {x}, chamfer {size}");
        let blended = blend(&b, Blend::Chamfer, &edges, &[size; 2], &[], Corners::Filled);
        blended.unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{label}");
        let whole = strip_part();
        let edges = [
            edge_at(&whole, [3.0, 20.0, 10.0]),
            edge_at(&whole, [0.0, 17.0, 10.0]),
        ];
        blend(
            &whole,
            Blend::Chamfer,
            &edges,
            &[size; 2],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let above = with_tool(
            with_tool(whole, side(x, r), BooleanOp::Subtract),
            half(9.0),
            BooleanOp::Intersect,
        );
        let below = with_tool(
            with_tool(strip_part(), side(x, r), BooleanOp::Subtract),
            half(-21.0),
            BooleanOp::Intersect,
        );
        let want = above.volume(1e-12).unwrap() + below.volume(1e-12).unwrap();
        let got = b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-9 * want, "{label}: {got} vs {want}");
    }
}

/// Both edges of a strip chamfered, every piece of them picked, with a side hole through one edge
/// that is narrower than the chamfer (tangency-labs/solidcraft#36568, found in review): the flat
/// goes on beside the hole from one piece to the other, so the part is the strip chamfered whole
/// and then drilled, as a plain edge with such a hole is. 0.70.0 built it with this volume.
#[test]
fn a_strip_s_edges_picked_on_both_sides_of_a_narrow_hole_are_chamfered_past_it() {
    all_fixes();
    // the strip's plane goes through (6.96, -4.9) and (-5.8, 5.88)
    let slope = (5.88 + 4.9) / (6.96 + 5.8);
    let (a, c) = (6.96 - 4.9 / slope, 6.96 * slope - 4.9);
    let ring = [(a, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, c)];
    let drilled = |b: Body| {
        let hole = make_cylinder([0.0; 3], 0.52, 6.72).unwrap();
        let hole = placed(hole, [1.3, -1.0, 10.06], [0.0, 1.0, 0.0]);
        with_tool(b, hole, BooleanOp::Subtract)
    };
    let chamfered = |b: Body, picks: &[[f64; 3]]| {
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        let sizes = vec![0.802; edges.len()];
        blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{picks:?}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{picks:?}");
        b
    };
    let middle = [0.0, c, 10.0];
    let part = drilled(prism(&ring, 20.0));
    let part = chamfered(part, &[[a, 0.0, 18.0], middle, [a, 0.0, 1.0]]);
    let whole = drilled(chamfered(prism(&ring, 20.0), &[[a, 0.0, 10.0], middle]));
    let (got, want) = (part.volume(1e-12).unwrap(), whole.volume(1e-12).unwrap());
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
    assert!((got - 7974.929356).abs() < 1e-5, "{got}");
}

/// A 20 cube with the corner cut (`a`, 0) to (0, `b`) off its upright edge at the origin, drilled
/// along Y with radius `r` at (`x`, `z`) through both edges of that strip.
fn strip_drilled_across([a, b]: [f64; 2], [r, x, z]: [f64; 3], drilled: bool) -> Body {
    let cut = [(a, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, b)];
    let part = prism(&cut, 20.0);
    if !drilled {
        return part;
    }
    let hole = make_cylinder([0.0; 3], r, 24.0).unwrap();
    with_tool(
        part,
        placed(hole, [x, -2.0, z], [0.0, 1.0, 0.0]),
        BooleanOp::Subtract,
    )
}

/// Both edges of a strip rounded only above a side hole that cuts through them
/// (tangency-labs/solidcraft#36568): the one ball of the corner beyond runs on to the hole's wall,
/// and the pieces below the hole, which nobody picked, stay sharp. So the part is, above the
/// hole's middle, the strip rounded whole and then drilled, and below it the strip only drilled.
/// The last hole is narrower than the round: its band passes beside the hole, so it stops at the
/// height the longer picked edge ends at, and only the pieces below are checked there.
#[test]
fn a_strip_s_edges_picked_above_a_side_hole_are_rounded_to_its_wall_and_not_below_it() {
    all_fixes();
    let half = |from: f64| make_box([-5.0, -5.0, from], [40.0, 40.0, 30.0]).unwrap();
    for (strip, hole, radius, exact) in [
        ([2.26, 1.61], [4.85, 3.98, 6.3], 3.633, true),
        ([2.9, 1.06], [4.31, 4.15, 10.58], 4.056, true),
        ([0.7, 1.83], [4.55, 1.62, 11.01], 3.122, true),
        ([1.85, 2.93], [2.77, 1.27, 6.44], 4.445, false),
    ] {
        let label = format!("strip {strip:?}, hole {hole:?}, round {radius}");
        let ([a, b], z) = (strip, hole[2]);
        let part = strip_drilled_across(strip, hole, true);
        let low = [[a, 0.0, 0.5], [0.0, b, 0.5]];
        let edges = [
            edge_at(&part, [a, 0.0, 18.0]),
            edge_at(&part, [0.0, b, 18.0]),
        ];
        blend(
            &part,
            Blend::Round,
            &edges,
            &[radius; 2],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert!(part.check(CheckLevel::All).unwrap().is_valid(), "{label}");
        // still there, both of them
        for p in low {
            edge_at(&part, p);
        }
        let below = |b: Body| with_tool(b, half(z - 30.0), BooleanOp::Intersect);
        let volume = |b: &Body| b.volume(1e-12).unwrap();
        if !exact {
            // from under the hole down nothing is taken
            let foot = |b: Body| with_tool(b, half(z - hole[0] - 30.0), BooleanOp::Intersect);
            let want = volume(&foot(strip_drilled_across(strip, hole, true)));
            let got = volume(&foot(part));
            assert!((got - want).abs() < 1e-9 * want, "{label}: {got} vs {want}");
            continue;
        }
        let whole = strip_drilled_across(strip, hole, false);
        let edges = [
            edge_at(&whole, [a, 0.0, 10.0]),
            edge_at(&whole, [0.0, b, 10.0]),
        ];
        blend(
            &whole,
            Blend::Round,
            &edges,
            &[radius; 2],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let bore = make_cylinder([0.0; 3], hole[0], 24.0).unwrap();
        let bore = placed(bore, [hole[1], -2.0, z], [0.0, 1.0, 0.0]);
        let above = with_tool(
            with_tool(whole, bore, BooleanOp::Subtract),
            half(z),
            BooleanOp::Intersect,
        );
        let want = volume(&above) + volume(&below(strip_drilled_across(strip, hole, true)));
        let got = volume(&part);
        assert!((got - want).abs() < 1e-9 * want, "{label}: {got} vs {want}");
    }
}

/// A side hole narrower than the chamfer that ends at it (tangency-labs/solidcraft#36568): the
/// flat's bar would get past the hole to the part of the edge that was not picked, so the flat
/// stops at the picked edge's end and that part stays sharp. Above that height the part is the
/// strip chamfered on both edges and drilled, below it the strip chamfered on the other edge only.
#[test]
fn a_strip_s_chamfer_wider_than_the_side_hole_it_ends_at_stops_at_the_edge_s_end() {
    all_fixes();
    let drilled = |b: Body| {
        let hole = make_cylinder([0.0; 3], 0.6, 20.0).unwrap();
        let hole = placed(hole, [3.2, 10.0, 9.0], [0.0, 1.0, 0.0]);
        with_tool(b, hole, BooleanOp::Subtract)
    };
    let chamfered = |b: Body, picks: &[[f64; 3]]| {
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        let sizes = vec![3.0; edges.len()];
        blend(&b, Blend::Chamfer, &edges, &sizes, &[], Corners::Filled).unwrap();
        b
    };
    let (one, other) = ([3.0, 20.0, 17.0], [0.0, 17.0, 17.0]);
    let b = chamfered(drilled(strip_part()), &[one, other]);
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let sharp = b.classify_point([3.001, 19.998, 4.0]).unwrap();
    assert_eq!(sharp, PointClass::Inside);
    // the edge x = 3 meets the hole 0.2 beside its axis
    let end = 9.0 + det::sqrt(0.6 * 0.6 - 0.2 * 0.2);
    let slab = |b: Body, from: f64| {
        let half = make_box([-5.0, -5.0, from], [40.0, 40.0, 30.0]).unwrap();
        let left = with_tool(b, half, BooleanOp::Intersect);
        left.volume(1e-12).unwrap()
    };
    let want = slab(drilled(chamfered(strip_part(), &[one, other])), end)
        + slab(drilled(chamfered(strip_part(), &[other])), end - 30.0);
    let got = b.volume(1e-12).unwrap();
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// Two chamfers of a strip's edges that take all that a boss on the end face stands on are refused
/// with that reason, the part as it was (tangency-labs/solidcraft#36568); 0.70.0 took the boss away
/// without a word. A boss with part of its foot left stays whole, overhanging the flat.
#[test]
fn a_strip_s_chamfers_under_a_whole_boss_are_refused_and_say_so() {
    all_fixes();
    let on = |[x, y]: [f64; 2], r: f64| {
        let boss = make_cylinder([x, y, 19.5], r, 3.0).unwrap();
        with_tool(strip_part(), boss, BooleanOp::Union)
    };
    let chamfer = |b: &Body| {
        let edges = [[3.0, 20.0, 10.0], [0.0, 17.0, 10.0]].map(|p| edge_at(b, p));
        blend(b, Blend::Chamfer, &edges, &[3.0; 2], &[], Corners::Filled)
    };
    let b = on([3.5, 19.4], 0.4);
    let before = b.volume(1e-12).unwrap();
    let refused = chamfer(&b).unwrap_err();
    assert!(
        matches!(refused, Error::ChamferUnderBoss { at: Some(_) }),
        "{refused:?}"
    );
    assert_eq!(b.volume(1e-12).unwrap(), before);
    let b = on([4.5, 18.5], 1.0);
    chamfer(&b).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let left = 20.0 * (400.0 - 4.5 - strip_blends_taken(3.0, 3.0, true));
    let want = left + 2.5 * std::f64::consts::PI;
    let got = b.volume(1e-12).unwrap();
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// An edge or a hole near the strip but past its blends' bands leaves the strip to be swallowed,
/// and is left as it is: a pocket in the y = 20 face 1 mm past the chamfer's edge at x = 6, as
/// the round's is.
#[test]
fn a_strip_with_something_past_its_bands_is_swallowed_and_that_is_left() {
    all_fixes();
    for (kind, size) in [(Blend::Chamfer, 3.0), (Blend::Round, 6.0)] {
        let pocket = make_box([7.0, 18.0, 9.0], [2.0, 5.0, 2.0]).unwrap();
        let b = with_tool(strip_part(), pocket, BooleanOp::Subtract);
        let before = b.volume(1e-12).unwrap();
        let edges = [
            edge_at(&b, [3.0, 20.0, 10.0]),
            edge_at(&b, [0.0, 17.0, 10.0]),
        ];
        blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{kind:?}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{kind:?}");
        let want = before - 20.0 * strip_blends_taken(3.0, size, kind == Blend::Chamfer);
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{kind:?}: {got} vs {want}"
        );
    }
}

/// The strip between a square end and a slanted one, the plane leaning along the strip's width
/// (`z = 20 + (x + y - 20) / 4`) or into the part (`z = 20 + (x - y + 17) / 4`): the blends run to
/// that end, and what they take is the part's length summed over their section, here by the
/// midpoint rule on a grid of 0.004, within 2e-3 of itself.
#[test]
fn a_strip_with_a_slanted_end_is_swallowed_to_that_end() {
    all_fixes();
    let across = [[1.0, 1.0, -20.0], [1.0, -1.0, 17.0]];
    for [p, q, o] in across {
        for (kind, size) in [(Blend::Chamfer, 3.0), (Blend::Round, 6.0)] {
            let top = |x: f64, y: f64| 20.0 + 0.25 * (p * x + q * y + o);
            let b = slanted_strip_part(p, q, o);
            let before = b.volume(1e-12).unwrap();
            let middle = |x: f64, y: f64| [x, y, 0.5 * top(x, y)];
            let edges = [
                edge_at(&b, middle(3.0, 20.0)),
                edge_at(&b, middle(0.0, 17.0)),
            ];
            blend(&b, kind, &edges, &[size; 2], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{kind:?} {p} {q}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{kind:?}");
            // over the 8 x 8 about the corner, which holds the section
            let (n, h) = (2000_i32, 8.0 / 2000.0);
            let mut taken = 0.0;
            for i in 0..n {
                for j in 0..n {
                    let x = (f64::from(i) + 0.5) * h;
                    let y = 20.0 - (f64::from(j) + 0.5) * h;
                    if y - x < 17.0 && strip_section_holds(x, y, size, kind == Blend::Chamfer) {
                        taken += top(x, y) * h * h;
                    }
                }
            }
            let got = before - b.volume(1e-12).unwrap();
            assert!(
                (got - taken).abs() < 2e-3 * taken,
                "{kind:?} {p} {q}: {got} vs {taken}"
            );
        }
    }
}

/// Whether the blends of [`strip_part`]'s strip take the point `(x, y)` of the part: for the round
/// of `r`, outside its circle in the corner square of it; for the chamfers, past either's line,
/// `size` back on the strip and on the face beyond.
fn strip_section_holds(x: f64, y: f64, size: f64, chamfer: bool) -> bool {
    if !chamfer {
        let (dx, dy) = (size - x, y - (20.0 - size));
        return dx > 0.0 && dy > 0.0 && dx * dx + dy * dy > size * size;
    }
    let s = std::f64::consts::FRAC_1_SQRT_2 * size;
    // the line from (3 + size, 20) to (3 - s, 20 - s), its side towards the corner, and its mirror
    let past = |x: f64, y: f64| {
        let (dx, dy) = (-size - s, -s);
        dx * (y - 20.0) - dy * (x - 3.0 - size) < 0.0
    };
    past(x, y) || past(20.0 - y, 20.0 - x)
}

/// Both vertical edges of a box's 15 wide end rounded 10 (SolidCraft #4782, the rig's
/// `4782-fillet-two-end-verticals-past-a-full-round`): their bands into the end overlap (twice
/// 10 is more than 15), but the faces beyond it, the box's sides, are parallel, so no corner lies past the end
/// for a ball to roll onto and nothing is swallowed. Past the full round (7.5, half the width)
/// the rounds are the executives' to refuse, as on main, naming the full round's radius, which
/// builds.
#[test]
fn both_edges_of_a_box_end_past_its_full_round_are_still_refused() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [80.0, 15.0, 20.0]).unwrap();
    let edges = [
        edge_at(&b, [80.0, 0.0, 10.0]),
        edge_at(&b, [80.0, 15.0, 10.0]),
    ];
    let refused = blend(
        &b,
        Blend::Round,
        &edges,
        &[10.0, 10.0],
        &[],
        Corners::Filled,
    );
    let Err(Error::TooLarge { size, .. }) = refused else {
        panic!("{refused:?}");
    };
    assert!(size > 7.4 && size <= 7.5, "{size}");
    blend(
        &b,
        Blend::Round,
        &edges,
        &[size, size],
        &[],
        Corners::Filled,
    )
    .unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
}

/// brep-bench `fillet/round-swallowing-a-tiny-face`: a 10 x 10 x 5 block whose x = 10, y = 10
/// upright edge is broken by a 45 degree flat 0.0001 back along each side, the flat's two edges
/// rounded 1 together. The flat is swallowed and the ball rolls onto the block's sides: one
/// quarter cylinder about (9, 9), as on the block whose edge is not broken. Volume
/// `5 (100 - (1 - pi/4))` = 498.9269908169872 (the flat's triangle, 5e-9 x 5, is within what the
/// round takes off); the block's 7 faces less the flat plus the round (7), 15 edges, 10 vertices.
#[test]
fn a_round_of_a_tiny_flat_s_edges_swallows_it() {
    all_fixes();
    let b = prism(
        &[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 9.9999),
            (9.9999, 10.0),
            (0.0, 10.0),
        ],
        5.0,
    );
    let edges = [
        edge_at(&b, [10.0, 9.9999, 2.5]),
        edge_at(&b, [9.9999, 10.0, 2.5]),
    ];
    blend(&b, Blend::Round, &edges, &[1.0, 1.0], &[], Corners::Filled).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    assert_eq!(b.counts().unwrap(), [7, 15, 10]);
    let want = 5.0 * (100.0 - (1.0 - std::f64::consts::FRAC_PI_4));
    let got = b.volume(1e-12).unwrap();
    assert!((got - want).abs() < 1e-9 * want, "volume {got} vs {want}");
}

/// #10843: the slab 40 x 3 x 10 at the origin with `end` united at its +x end.
fn slab_ending_in(
    end: impl FnOnce(&mut solidcore::Kernel) -> solidcore::Result<solidcore::Brep>,
) -> Body {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::primitive::api_primitives::create_box;
    built(|k| {
        let slab = create_box(k, Vec3::new(0.0, 0.0, 0.0), 40.0, 3.0, 10.0)?;
        let end = end(k)?;
        boolean_union(k, slab, end)
    })
}

/// #10843: the slab's front top edge rounded `r` with its failures given a size
/// ([`with_failures_sized`]), refused as too large: the size it names, which ops built at, and why.
fn round_front_top_refused(b: &Body, r: f64) -> (f64, Option<RoomReason>) {
    let e = edge_at(b, [10.0, 0.0, 10.0]);
    match with_failures_sized(|| blend(b, Blend::Round, &[e], &[r], &[], Corners::Filled)) {
        Err(Error::TooLarge {
            size,
            kind: FitKind::Radius,
            why,
            builds: true,
            ..
        }) => (size, why),
        other => panic!("r {r}: not refused with a size that builds: {other:?}"),
    }
}

/// #10843: the slab ending in a round end of radius 1.5, as wide as the strip and tangent to
/// its front and back, standing 16 high, above the slab's top. The front face runs on smoothly
/// into the end, and past 3 (the strip's width) the round's top rail leaves the top face. At
/// 3.5 and 5 the End's rail runs on past its side edge onto the face the end runs into, which
/// was refused naming no size; it now names the size under 3, which builds (2.99 builds,
/// 2.995 does not). On the old code both are refused with no size.
#[test]
fn a_round_into_a_tall_round_end_names_where_it_stays_on_its_faces() {
    use solidcore::primitive::api_primitives::create_cylinder;
    all_fixes();
    for r in [3.5, 5.0] {
        let b = slab_ending_in(|k| create_cylinder(k, Vec3::new(40.0, 1.5, 0.0), 1.5, 16.0));
        let (size, why) = round_front_top_refused(&b, r);
        assert_eq!(why, Some(RoomReason::RailLeavesFaceAtEnd), "r {r}");
        assert!(2.98 < size && size < 3.0, "r {r}: {size}");
    }
}

/// #10843: the slab ending in a ball of radius 3 about (40, 1.5, 7), whose top just touches
/// the slab's top. The ball meets the front face y = 0 in a circle up to z = 7 + sqrt(6.75),
/// so the round's front rail, at z = 10 - r, stays off the ball only while
/// r <= 3 - sqrt(6.75) = 0.4019. At 6 the rail runs past the sphere, a face that is not
/// planar, into the material, which the trim refused naming no size (5 already names one).
/// It now names the size under that bound, which builds. On the old code: "not refused with a
/// size that builds".
#[test]
fn a_round_past_a_ball_at_its_end_names_where_it_stays_on_its_faces() {
    use solidcore::primitive::api_primitives::create_sphere;
    all_fixes();
    let limit = 3.0 - det::sqrt(6.75);
    let b = slab_ending_in(|k| create_sphere(k, Vec3::new(40.0, 1.5, 7.0), 3.0));
    let (size, why) = round_front_top_refused(&b, 6.0);
    assert_eq!(why, Some(RoomReason::PastFaces));
    assert!(limit - 0.011 < size && size < limit, "{size} vs {limit}");
}

/// #10843: the overflow of a round past its faces whose trim fails names the size at which the
/// round stays on them, which builds: a box whose end a ball hollows out and a box cut by a cone.
/// Each round is wider than the part, so its rail leaves the top face at the far side, and its size
/// there is the part's width, less the fit margin. On the old
/// code each is a failure with no size ("a blend past its faces would take off part of the body
/// beyond its sheet"), as it still is to a caller that does not ask ([`with_failures_sized`]).
#[test]
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn an_overflow_that_does_not_trim_names_where_it_stays_on_its_faces() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::{create_box, create_cone, create_sphere};
    all_fixes();
    let hollowed = built(|k| {
        let block = create_box(k, Vec3::new(0.0, 0.0, 0.0), 39.0, 8.0, 12.0)?;
        let ball = create_sphere(k, Vec3::new(39.0, 0.0, 4.0), 11.0)?;
        boolean_difference(k, block, ball)
    });
    let coned = built(|k| {
        let block = create_box(k, Vec3::new(0.0, 0.0, 0.0), 33.0, 9.0, 7.0)?;
        let cone = create_cone(k, Vec3::new(35.0, 1.0, -1.0), 12.0, 4.0, 9.0)?;
        boolean_difference(k, block, cone)
    });
    for (what, b, at, r, width) in [
        ("hollowed", hollowed, [12.0, 0.0, 12.0], 16.0, 8.0),
        ("coned", coned, [10.0, 0.0, 7.0], 24.0, 9.0),
    ] {
        let e = edge_at(&b, at);
        let round = || blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled);
        let plain = round();
        assert!(
            matches!(plain, Err(Error::BlendFailed { .. })),
            "{what}, not asked for a size: {plain:?}"
        );
        match with_failures_sized(round) {
            Err(Error::TooLarge {
                size,
                kind: FitKind::Radius,
                why: Some(RoomReason::PastFacesNotBuilt),
                builds: true,
                ..
            }) => assert!(size > 0.5 * width && size < width, "{what}: {size}"),
            other => panic!("{what}: not refused with a size that builds: {other:?}"),
        }
    }
}

/// A bar 5 wide and 25 high whose end is a leaning arc, rounded wider than its top at the front:
/// the round rolls past the top and takes all of it. The bar is `x(y) = 28.25 + sqrt(8.125 - (y -
/// 2.25)^2)` long at `y`, and what is left under the ball is `h(y) = 25 - r + sqrt(r^2 - (r - y)^2)`
/// high, so its volume is the integral of `h(y) x(y)` over `y` from 0 to 5. With `y = t^2` that is
/// smooth at the front too, where the round stands upright.
#[test]
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn a_round_wider_than_a_bars_top_builds_to_its_end_that_is_a_leaning_arc() {
    use solidcore::primitive::api_curves::create_arc;
    use solidcore::sweep::api_brep::create_linear_sweep;
    all_fixes();
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let bar = built(|k| {
        // through (30, 0), (31, 3) and (29, 5)
        let from = det::atan2(-2.25, 1.75).to_degrees();
        let to = det::atan2(2.75, 0.75).to_degrees();
        let line = |a, b| create_line_segment(a, b).map(Curve::from);
        let sides = [
            line(p(0.0, 0.0), p(30.0, 0.0))?,
            Curve::from(create_arc(p(28.25, 2.25), det::sqrt(8.125), from, to)?),
            line(p(29.0, 5.0), p(0.0, 5.0))?,
            line(p(0.0, 5.0), p(0.0, 0.0))?,
        ];
        let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        create_linear_sweep(k, &sides, Vec3::new(0.0, 0.0, 1.0), 25.0, true)
    });
    for r in [5.1, 7.5, 10.0, 24.0] {
        let slice = |t: f64| {
            let y = t * t;
            let long = 28.25 + det::sqrt(8.125 - (y - 2.25) * (y - 2.25));
            let high = 25.0 - r + det::sqrt(y * (2.0 * r - y));
            2.0 * t * high * long
        };
        // Simpson's rule
        let steps = 4000;
        let step = det::sqrt(5.0) / f64::from(steps);
        let inner: f64 = (1..steps)
            .map(|i| f64::from(2 + 2 * (i % 2)) * slice(f64::from(i) * step))
            .sum();
        let want = step / 3.0 * (slice(0.0) + inner + slice(f64::from(steps) * step));
        let b = bar.copy().unwrap();
        let e = edge_at(&b, [9.0, 0.0, 25.0]);
        if let Err(e) = blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled) {
            panic!("r {r}: {e:?}");
        }
        let left = b.volume(1e-12).unwrap();
        assert!(
            (left - want).abs() < 1e-9 * want,
            "r {r}: {left}, want {want}"
        );
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// #36093: a chamfer wider than the top of a block whose end wall is an arc drawn into it, from one
/// side to the other. The chamfer runs past the top's far side, and the arc's wall ends exactly at
/// both sides. It built up to 0.71.0 and then gave a body that does not close, so the chamfer was
/// refused. The volumes are worked out by hand: with the wall at x(y), a chamfer of `d` leaves the
/// block's height times the area under x(y), less the integral of (d - y) x(y) over its width.
#[test]
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn a_chamfer_past_its_face_builds_on_a_block_whose_end_is_an_arc_drawn_in() {
    use solidcore::primitive::api_curves::create_arc;
    use solidcore::sweep::api_brep::create_linear_sweep;
    all_fixes();
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    // the wall's x at the front, at the back, its arc's centre and radius, the width and the height
    for (front, back, centre, r, width, height, sizes) in [
        (
            41.0,
            40.3,
            (41.05577319587626, 2.4591752577319426),
            2.4598076342712694,
            4.8,
            15.4,
            [
                (4.9, 2419.929887, 2420.759919),
                (6.2, 2176.019161, 2176.849193),
                (8.0, 1838.296616, 1839.126648),
            ],
        ),
        (
            41.4,
            37.3,
            (43.362213740457996, 5.884732824427473),
            6.203254240971935,
            7.2,
            14.0,
            [
                (7.5, 2755.651896, 2785.349628),
                (7.8, 2673.359794, 2703.057526),
                (10.0, 2069.884380, 2099.582113),
            ],
        ),
    ] {
        let block = built(|k| {
            let angle = |x: f64, y: f64| det::atan2(y - centre.1, x - centre.0).to_degrees();
            // counterclockwise from the back to the front, then turned round to follow the outline
            let (from, to) = (angle(back, width), angle(front, 0.0) + 360.0);
            let mut wall = Curve::from(create_arc(p(centre.0, centre.1), r, from, to)?);
            let along = wall.natural_interval();
            wall.reverse_parameterization(k, &along)?;
            let line = |a, b| create_line_segment(a, b).map(Curve::from);
            let sides = [
                line(p(0.0, 0.0), p(front, 0.0))?,
                wall,
                line(p(back, width), p(0.0, width))?,
                line(p(0.0, width), p(0.0, 0.0))?,
            ];
            let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
            create_linear_sweep(k, &sides, Vec3::new(0.0, 0.0, 1.0), height, true)
        });
        for (d, near, far) in sizes {
            for (y, want) in [(0.0, near), (width, far)] {
                let e = edge_at(&block, [8.0, y, height]);
                let b = block.copy().unwrap();
                if let Err(e) = blend(&b, Blend::Chamfer, &[e], &[d], &[], Corners::Filled) {
                    panic!("{width} wide, {d} at y = {y}: {e:?}");
                }
                let left = volume(&b);
                assert!(
                    (left - want).abs() < 1e-6 * want,
                    "{width} wide, {d} at y = {y}: {left}, want {want}"
                );
                assert!(b.check(CheckLevel::All).unwrap().is_valid());
            }
        }
    }
}

/// #10843: a strip 40 x 6 x 10 whose end is a wall drawn with a spline. The round's end there has
/// no flat face to be cut by, one of the two open ends the issue names; past the strip's width it
/// is refused, naming the size under that width, which builds.
#[test]
fn a_round_past_a_spline_wall_at_its_end_names_where_it_stays_on_its_faces() {
    use solidcore::primitive::api_curves::create_curve;
    use solidcore::sweep::api_brep::create_linear_sweep;
    all_fixes();
    let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
    let b = built(|k| {
        let line = |a, b| create_line_segment(a, b).map(Curve::from);
        let wall = [
            (40.0, 0.0),
            (41.5, 1.5),
            (38.5, 3.0),
            (41.0, 4.5),
            (40.0, 6.0),
        ];
        let wall: Vec<Vec3> = wall.iter().map(|&(x, y)| p(x, y)).collect();
        let sides = [
            line(p(0.0, 0.0), p(40.0, 0.0))?,
            Curve::from(create_curve(&wall)?),
            line(p(40.0, 6.0), p(0.0, 6.0))?,
            line(p(0.0, 6.0), p(0.0, 0.0))?,
        ];
        let sides: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
        create_linear_sweep(k, &sides, Vec3::new(0.0, 0.0, 1.0), 10.0, true)
    });
    for r in [6.5, 8.0, 9.5] {
        let (size, _) = round_front_top_refused(&b, r);
        assert!(5.9 < size && size < 6.0, "r {r}: {size}");
    }
}

/// #36093 review: the edge of a 32.3 x 2.24 x 9 box whose end a ball of radius 1.9936 hollows out,
/// rounded 1.792. Past 1.6493, the hollow's depth on the front face, the front rail runs on under
/// the hollow to the box's end. The ball's round builds there; the curvature-continuous one is
/// refused, for its end and not for its size: its rails stay on their faces up to the box's
/// thickness, 2.24, and the size under that was named as the largest that fits, to a round
/// smaller than it. Whatever the refusal says, it names no size the round is already within. On
/// the old code: "a round of 1.792 is told 2.2".
#[test]
fn a_round_within_the_size_its_rails_allow_is_not_told_that_size() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::primitive::api_primitives::{create_box, create_sphere};
    all_fixes();
    let body = || {
        built(|k| {
            let block = create_box(k, Vec3::new(0.0, 0.0, 0.0), 32.3, 2.24, 9.0)?;
            let ball = create_sphere(k, Vec3::new(32.3, 1.12, 9.0), 1.9936)?;
            boolean_difference(k, block, ball)
        })
    };
    let round = |b: &Body, kind: Blend, r: f64| {
        let e = edge_at(b, [9.69, 0.0, 9.0]);
        with_failures_sized(|| blend(b, kind, &[e], &[r], &[], Corners::Filled))
    };
    for r in [1.7, 1.792, 2.2] {
        let b = body();
        round(&b, Blend::Round, r).unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let b = body();
        match round(&b, Blend::Curvature, r) {
            Ok(_) => assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}"),
            Err(Error::TooLarge { size, below, .. }) => {
                let told = below.unwrap_or(size).max(size);
                assert!(told < r, "a round of {r} is told {told}");
            }
            Err(_) => {}
        }
    }
    // past the thickness the size is the cause: the thickness is still named as its bound, though
    // the round is refused right under it too, so no size is named as one that builds
    match round(&body(), Blend::Curvature, 2.5) {
        Err(Error::TooLarge {
            size: 0.0,
            below: Some(bound),
            ..
        }) => assert!((bound - 2.24).abs() < 1e-6, "{bound}"),
        other => panic!("2.5 on a 2.24 strip: {other:?}"),
    }
}

/// A 20 cube's top front and right edges and its front-right upright edge, that upright edge cut
/// `c` back along both sides by a vertical face, rounded `r` all five (the top's three, the cut's
/// two uprights): the corner of three rounds the executives refused (the corner not built, or
/// the bands overlapping). The ball rolls off the cut face onto the front and the right: the cut
/// is swallowed, and the part is the cube's corner rounded as if it were not there, the rounds
/// of the three edges meeting in a ball. Each round takes `(1 - pi/4) r^2` per length over the
/// `l - r` outside the corner's cube, the corner's cube `r^3` less its ball's eighth
/// `(pi/6) r^3`, and the cut's prism `c^2 l / 2` was gone already; its ball, `r` in from both
/// faces, is clear of the cut for `r >= c / (2 - sqrt 2)`. The cube's 6 faces, the three rounds
/// and the ball (10); its 12 edges less the three rounded, each round's two rails and its arc on
/// the face it ends on, and the ball's three edges with the rounds (21); its 8 vertices less the
/// corner and the rounded edges' far ends, the rails' ends (13).
#[test]
fn a_corner_of_rounds_swallows_a_small_cut_of_its_upright_edge() {
    all_fixes();
    let l = 20.0;
    for (c, r) in [(0.2, 1.0), (0.5, 2.0)] {
        let b = prism(&[(0.0, 0.0), (l - c, 0.0), (l, c), (l, l), (0.0, l)], l);
        let before = b.volume(1e-12).unwrap();
        let edges = [
            edge_at(&b, [0.5 * l, 0.0, l]),
            edge_at(&b, [l - 0.5 * c, 0.5 * c, l]),
            edge_at(&b, [l, 0.5 * l, l]),
            edge_at(&b, [l - c, 0.0, 0.5 * l]),
            edge_at(&b, [l, c, 0.5 * l]),
        ];
        let label = format!("r {r} on a cut of {c}");
        blend(&b, Blend::Round, &edges, &[r; 5], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{label}: {report}");
        let got = b.volume(1e-12).unwrap();
        let pi = std::f64::consts::PI;
        let taken = 3.0 * (1.0 - pi / 4.0) * r * r * (l - r) + r * r * r * (1.0 - pi / 6.0)
            - 0.5 * c * c * l;
        let want = before - taken;
        assert_eq!(b.counts().unwrap(), [10, 21, 13], "{label}");
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{label}: volume {got} vs {want}"
        );
    }
}

/// The corner of [`a_corner_of_rounds_swallows_a_small_cut_of_its_upright_edge`] with a cut too
/// wide for the rounds to swallow (c = 1, r = 1): the corner's ball, `r` in from both faces, would
/// reach the cut (`(2 r - c) / sqrt 2 < r` for `r < c / (2 - sqrt 2) = 1.707`), and the uprights'
/// bands into the cut, `r tan(22.5 deg) = 0.414` each, leave a strip of its `sqrt 2` width. So the
/// cut is not taken out: whatever the executives make of the corner (they build it here, as on
/// main), the cut's face is still there at its middle, and the result is not the cube corner's
/// round of the swallowing case.
#[test]
fn a_corner_of_rounds_does_not_swallow_a_cut_its_ball_would_reach() {
    all_fixes();
    let (l, c, r) = (20.0, 1.0, 1.0);
    let b = prism(&[(0.0, 0.0), (l - c, 0.0), (l, c), (l, l), (0.0, l)], l);
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [0.5 * l, 0.0, l]),
        edge_at(&b, [l - 0.5 * c, 0.5 * c, l]),
        edge_at(&b, [l, 0.5 * l, l]),
        edge_at(&b, [l - c, 0.0, 0.5 * l]),
        edge_at(&b, [l, c, 0.5 * l]),
    ];
    if blend(&b, Blend::Round, &edges, &[r; 5], &[], Corners::Filled).is_ok() {
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let middle = [l - 0.5 * c, 0.5 * c, 0.5 * l];
        assert_eq!(b.classify_point(middle).unwrap(), PointClass::OnBoundary);
        let pi = std::f64::consts::PI;
        let swallowed =
            l * l * l - 3.0 * (1.0 - pi / 4.0) * r * r * (l - r) - r * r * r * (1.0 - pi / 6.0);
        let got = b.volume(1e-12).unwrap();
        assert!((got - swallowed).abs() > 1e-6 * got, "{got}");
    } else {
        assert!((b.volume(1e-12).unwrap() - before).abs() < 1e-9 * before);
    }
}

/// A short diagonal is swallowed by its two neighbours. The first band's
/// prism passes under the bore. The far span stays sharp or gets its own
/// smaller radius, including when a neighbouring cut has trimmed its end.
#[test]
fn a_swallowed_chain_stops_at_the_bore_in_either_order() {
    use solidcore_ops::{
        boolean::boolean,
        BooleanOp::Subtract,
        PointClass::{Inside, OnBoundary, Outside},
    };
    all_fixes();
    // A common radius cuts through the bore. Otherwise the upper
    // span stops at the bore and its flat end contributes a face.
    for (other, lower, before, faces) in [
        (None, [Inside, Inside], Inside, 6),
        (Some(1.0), [OnBoundary, Inside], Inside, 7),
        (Some(1.5), [Outside, OnBoundary], Outside, 5),
    ] {
        for reverse in [false, true] {
            let block = prism(
                &[(0., 0.), (60., 0.), (60., 40.), (0.2, 40.), (0., 39.8)],
                30.,
            );
            let bore = make_cylinder([0.; 3], 3., 75.).unwrap();
            let (s, c) = (0.5, det::sqrt(0.75));
            let x = 1.35 - 3. / c;
            bore.transform(&[
                [-c, 0., -s, 0.],
                [0., 1., 0., 0.],
                [s, 0., -c, 0.],
                [x - 6. * s / c, 20., 36., 1.],
            ])
            .unwrap();
            let b = boolean(block, bore, Subtract).unwrap().unwrap();
            let mut edges = vec![
                [0., 34., 30.],
                [0.1, 39.9, 30.],
                [30., 40., 30.],
                [60., 20., 30.],
                [30., 0., 30.],
            ];
            let mut sizes = vec![1.5; edges.len()];
            if let Some(radius) = other {
                edges.push([0., 6., 30.]);
                sizes.push(radius);
            }
            if reverse {
                edges.reverse();
                sizes.reverse();
            }
            let edges = edges
                .into_iter()
                .map(|pt| edge_at(&b, pt))
                .collect::<Vec<_>>();
            let made = blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
                .unwrap()
                .made;
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            // On the bisector a quarter round of radius r removes r(1 - cos 45°).
            let band = |y, r: f64| {
                let d = r * (1. - std::f64::consts::FRAC_1_SQRT_2);
                b.classify_point([d, y, 30. - d]).unwrap()
            };
            assert_eq!(band(34., 1.5), OnBoundary);
            assert_eq!([band(6., 1.0), band(6., 1.5)], lower);
            let at = |y| b.classify_point([0.2, y, 29.8]).unwrap();
            let offset = 1. - 0.45 * c;
            let stop = 20. + 3. * det::sqrt(1. - offset * offset);
            assert_eq!([at(stop - 0.001), at(stop + 0.001)], [before, Outside]);
            assert_eq!(made.len(), faces);
        }
    }
}

// A shallow notch leaves material below it connecting the two spans.
// A round wider than the step must still stop at the end of the pick.
#[test]
fn a_low_step_split_by_a_notch_keeps_the_unselected_span() {
    use solidcore_ops::{
        boolean::boolean,
        BooleanOp::Subtract,
        PointClass::{Inside, Outside},
    };
    all_fixes();
    for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
        for (pick, island) in [(5., false), (15., false), (5., true), (15., true)] {
            let step = prism(
                &[
                    (0., 0.),
                    (20., 0.),
                    (20., 10.),
                    (10., 10.),
                    (10., 10.5),
                    (0., 10.5),
                ],
                20.,
            );
            let notch = make_box([9.75, 10.25, 8.], [1., 1., 4.]).unwrap();
            let b = boolean(step, notch, Subtract).unwrap().unwrap();
            // A loose piece in the notch has the nearest unpicked edge,
            // but only the farther one belongs to the picked component.
            let b = if island {
                let piece = make_box([9.9, 10.4, 9.], [0.1, 0.1, 2.]).unwrap();
                boolean::union_all_with(vec![b, piece], Contract::Proved).unwrap()
            } else {
                b
            };
            let edge = edge_at(&b, [10., 10.5, pick]);
            let at = |z| b.classify_point([9.95, 10.45, z]).unwrap();
            let before = b.volume(1e-12).unwrap();
            assert_eq!([at(5.), at(15.)], [Inside; 2]);
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            blend_with(
                &b,
                Blend::Round,
                &[edge],
                &[2.],
                &[],
                Corners::Filled,
                options,
            )
            .unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            assert_eq!(
                [at(pick), at(20. - pick)],
                [Outside, Inside],
                "pick {pick} {overflow:?} island {island}"
            );
            assert_eq!(at(10.), if island { Inside } else { Outside });
            let want = 8. * step_round_taken(2., 0.5, overflow == EdgeOverflow::KeepEdges);
            let got = before - b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "pick {pick} {overflow:?} island {island} removed {got} vs {want}"
            );
        }
    }
}

/// The same strip as `both_edges_of_a_strip_blended_wider_than_it_swallow_it`,
/// with shallow notches across both edges. The strip stays connected by
/// the material between the notches.
fn split_strip() -> Body {
    use solidcore_ops::{boolean::boolean, BooleanOp::Subtract};
    let block = prism(
        &[(0., 0.), (20., 0.), (20., 20.), (0.2, 20.), (0., 19.8)],
        20.,
    );
    let top = make_box([0.16, 19.91, 8.], [0.3, 0.2, 4.]).unwrap();
    let side = make_box([-0.08, 19.70, 8.], [0.16, 0.2, 4.]).unwrap();
    let b = boolean(block, top, Subtract).unwrap().unwrap();
    boolean(b, side, Subtract).unwrap().unwrap()
}

/// The ball rolls on the two outer faces. The one cut it makes must still
/// stop at the notches, whichever end or edge is picked first. The removed
/// volume is exactly eight times the section of the round beyond the strip.
#[test]
fn a_round_swallowing_a_split_strip_stops_at_the_picked_spans() {
    use solidcore_ops::PointClass::{Inside, Outside};
    all_fixes();
    for (pick, islands) in [(5., false), (15., false), (5., true), (15., true)] {
        for reverse in [false, true] {
            let b = split_strip();
            // Both nearest edges can be on loose pieces, even when the
            // two limits must be measured along opposite directions.
            let b = if islands {
                let top = make_box([0.2, 19.98, 9.], [0.02, 0.02, 2.]).unwrap();
                let side = make_box([0., 19.78, 9.], [0.02, 0.02, 2.]).unwrap();
                boolean::union_all_with(vec![b, top, side], Contract::Proved).unwrap()
            } else {
                b
            };
            let before = b.volume(1e-12).unwrap();
            let mut edges = [edge_at(&b, [0.2, 20., pick]), edge_at(&b, [0., 19.8, pick])];
            if reverse {
                edges.reverse();
            }
            let at = |z| b.classify_point([0.2, 19.8, z]).unwrap();
            assert_eq!([at(5.), at(15.)], [Inside; 2]);
            blend(&b, Blend::Round, &edges, &[1., 1.], &[], Corners::Filled).unwrap();
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let label = format!("pick {pick} islands {islands} reversed {reverse}");
            assert_eq!([at(pick), at(20. - pick)], [Outside, Inside], "{label}");
            let want = 8. * strip_blends_taken(0.2, 1., false);
            let got = before - b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{label} removed {got} vs {want}"
            );
        }
    }
}

/// The two notches end at different heights, so one pick is longer. The cut
/// takes all of the longer one, less what the other notch already took of
/// its section, and the spans past the notches stay sharp.
#[test]
fn a_round_swallowing_a_strip_notched_unevenly_takes_the_longer_pick() {
    use solidcore_ops::PointClass::{Inside, Outside};
    use solidcore_ops::{boolean::boolean, BooleanOp::Subtract};
    all_fixes();
    // The areas of the side and the top notch in the block's section, both
    // wholly within the part the round takes.
    let notched = [0.0112, 0.0262];
    for (longer, pick, reverse) in [
        (0, 5., false),
        (0, 5., true),
        (1, 5., false),
        (1, 5., true),
        (0, 15., false),
        (1, 15., true),
    ] {
        let mut z = [[8., 12.]; 2];
        z[longer][usize::from(pick > 10.)] += if pick > 10. { -0.2 } else { 0.2 };
        let [top, side] = z;
        let b = prism(
            &[(0., 0.), (20., 0.), (20., 20.), (0.2, 20.), (0., 19.8)],
            20.,
        );
        let top = make_box([0.16, 19.91, top[0]], [0.3, 0.2, top[1] - top[0]]).unwrap();
        let side = make_box([-0.08, 19.70, side[0]], [0.16, 0.2, side[1] - side[0]]).unwrap();
        let b = boolean(b, top, Subtract).unwrap().unwrap();
        let b = boolean(b, side, Subtract).unwrap().unwrap();
        let before = b.volume(1e-12).unwrap();
        let mut edges = [edge_at(&b, [0.2, 20., pick]), edge_at(&b, [0., 19.8, pick])];
        if reverse {
            edges.reverse();
        }
        let label = format!("longer {longer} pick {pick} reversed {reverse}");
        blend(&b, Blend::Round, &edges, &[1., 1.], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{label}");
        let at = |z| b.classify_point([0.2, 19.8, z]).unwrap();
        assert_eq!([at(pick), at(20. - pick)], [Outside, Inside], "{label}");
        let section = strip_blends_taken(0.2, 1., false);
        let want = 8. * section + 0.2 * (section - notched[longer]);
        let got = before - b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{label} removed {got} vs {want}"
        );
    }
}

/// One cut over opposite picks would also take both unpicked spans, and no
/// cut can take one pick without the other's strip. The round is refused
/// and the solid kept.
#[test]
fn a_strip_with_opposite_spans_picked_is_refused_whole() {
    all_fixes();
    let b = split_strip();
    let before = b.volume(1e-12).unwrap();
    let mut edges = [edge_at(&b, [0.2, 20., 5.]), edge_at(&b, [0., 19.8, 15.])];
    for _ in 0..2 {
        let refused = blend(&b, Blend::Round, &edges, &[1., 1.], &[], Corners::Filled);
        assert!(
            matches!(
                refused,
                Err(Error::NoRoomBecause {
                    why: RoomReason::RunsIntoMaterial,
                    ..
                })
            ),
            "{refused:?}"
        );
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(b.volume(1e-12).unwrap(), before);
        edges.reverse();
    }
}

/// The part of tangency-labs/solidcraft#36506 and #36778: a block 50 x 30 x 10 with a step
/// 25 x 30 x 4 on it, its top edge at x = 25 blended 6. What stands on the strip that takes off
/// was left loose in the air. It keeps the material under it. A chamfer keeping the step's foot is
/// the plane z = 10 + (25 - x) 4 / 6, so at x = 21 it has dropped 4 / 3 on average under a pin of
/// radius 1, and under a foot 2 x 2, a post's at the strip's end or a bridge's whose other foot
/// is on the top (whole in one piece either way, the foot was cut short). A hole or a pin beside
/// the strip changes nothing but the hole's share. A pocket 4 x 4 from x = 19.5, 1 deep, takes
/// 80 / 3 of the strip and leaves 12 under its floor, 2 / 3 deep on average under a pin at 21.5.
/// A peg on the step's side cannot be held: the chamfer goes the way of one rolled past, the same
/// answer and body. Under the pin a round has dropped `6 - sqrt(36 - u^2)`, `u` from where it
/// leaves the top: 6 from the edge rolled past, `sqrt(36 - 4)` keeping the foot.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#[test]
fn a_blend_wider_than_a_step_never_cuts_loose_what_stands_on_it() {
    use solidcore_ops::boolean::boolean;
    use std::f64::consts::PI;
    all_fixes();
    let union = |a: Body, b: Body| boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let step = || {
        let block = make_box([0.0; 3], [50.0, 30.0, 10.0]).unwrap();
        union(
            block,
            make_box([0.0, 0.0, 10.0], [25.0, 30.0, 4.0]).unwrap(),
        )
    };
    let pin = |x: f64, z: f64| make_cylinder([x, 10.0, z], 1.0, 18.0 - z).unwrap();
    let bar = |x: f64, y: f64, z: f64, l: f64| make_box([x, y, z], [l, 2.0, 18.0 - z]).unwrap();
    let blended = |b: &Body, kind: Blend, edge_overflow: EdgeOverflow| {
        let b = b.copy().unwrap();
        let options = BlendOptions {
            edge_overflow,
            ..BlendOptions::default()
        };
        let e = edge_at(&b, [25.0, 15.0, 14.0]);
        let r = blend_with(&b, kind, &[e], &[6.0], &[], Corners::Filled, options);
        (r.map(|_| ()).map_err(|e| format!("{e:?}")), b)
    };
    let took = |what: &str, b: &Body, kind: Blend, overflow: EdgeOverflow| {
        let (r, made) = blended(b, kind, overflow);
        assert_eq!(r, Ok(()), "{what}");
        assert!(made.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        assert_eq!(made.solid_count().unwrap(), 1, "{what}");
        b.volume(1e-12).unwrap() - made.volume(1e-12).unwrap()
    };
    let bridge = union(
        union(
            union(step(), bar(20.0, 9.0, 13.0, 2.0)),
            bar(10.0, 9.0, 13.0, 2.0),
        ),
        bar(10.0, 9.0, 17.0, 12.0),
    );
    let hole = make_cylinder([21.0, 10.0, 11.0], 1.0, 5.0).unwrap();
    let pocket = make_box([19.5, 8.0, 13.0], [4.0, 4.0, 3.0]).unwrap();
    let full = 0.5 * 6.0 * 4.0 * 30.0;
    for (what, b, want) in [
        ("plain", step(), full),
        ("pin", union(step(), pin(21.0, 13.0)), full - PI * 4.0 / 3.0),
        (
            "post at the strip's end",
            union(step(), bar(20.0, 0.0, 13.0, 2.0)),
            full - 4.0 * 4.0 / 3.0,
        ),
        ("bridge", bridge, full - 4.0 * 4.0 / 3.0),
        ("hole", less(step(), hole), full - PI * 4.0 / 3.0),
        ("pin beside", union(step(), pin(17.5, 13.0)), full),
        (
            "pin in a pocket",
            union(less(step(), pocket), pin(21.5, 12.5)),
            full - 80.0 / 3.0 + 12.0 - PI * 2.0 / 3.0,
        ),
    ] {
        let got = took(what, &b, Blend::Chamfer, EdgeOverflow::KeepEdges);
        assert!((got - want).abs() < 1e-6, "{what}: {got} vs {want}");
    }
    // held by the step's side alone, which the chamfer takes whole
    let peg = union(
        step(),
        make_box([24.0, 9.0, 11.0], [4.0, 2.0, 1.0]).unwrap(),
    );
    let (past, past_body) = blended(&peg, Blend::Chamfer, EdgeOverflow::RollPast);
    let (kept, kept_body) = blended(&peg, Blend::Chamfer, EdgeOverflow::KeepEdges);
    assert_eq!(kept, past, "peg");
    assert!(
        kept_body.to_record().unwrap().0 == past_body.to_record().unwrap().0,
        "peg: not the body rolled past gives"
    );
    for (overflow, reach) in [
        (EdgeOverflow::RollPast, 6.0),
        (EdgeOverflow::KeepEdges, 32.0_f64.sqrt()),
    ] {
        // over the pin's disc, x = 21 + sin(a): chords 2 cos(a) long, by the midpoint rule
        // (exact to rounding here: the integrand is smooth and periodic)
        let n = 400_u32;
        let h = PI / f64::from(n);
        let column: f64 = (0..n)
            .map(|i| {
                let a = -0.5 * PI + (f64::from(i) + 0.5) * h;
                let u = 21.0 + a.sin() - (25.0 - reach);
                2.0 * a.cos() * a.cos() * (6.0 - (36.0 - u * u).sqrt()) * h
            })
            .sum();
        let what = format!("round, {overflow:?}");
        let bare = took(&what, &step(), Blend::Round, overflow);
        let stood = took(
            &what,
            &union(step(), pin(21.0, 13.0)),
            Blend::Round,
            overflow,
        );
        assert!(
            (bare - stood - column).abs() < 1e-6,
            "{what}: {bare} less {stood}, not {column}"
        );
    }
}

/// #36434: a peg 1 long and 0.1 high stands 0.5 off the side wall of a step 0.2 high, from
/// 0.05 to 0.15 over the floor, and 0.1 into the step. A round of 1 takes the wall whole, so
/// the peg comes loose, but all of it past the wall stays: the round takes
/// [`step_round_taken`] along the step's 10 and nothing more. Of the body's
/// `20 x 10 x 20 + 10 x 10 x 0.2 + 0.5 x 1 x 0.1 = 4020.05` that leaves `4019.667506` keeping
/// the foot and `4018.867506` rolled past it. The round's tool closed through the air past the
/// wall, 0.1 out from the foot, and took 0.007678 of the peg's foot.
#[test]
fn a_round_wider_than_a_low_step_takes_nothing_off_a_peg_on_its_side() {
    all_fixes();
    let step = || {
        prism(
            &[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 20.0),
                (10.0, 20.0),
                (10.0, 20.2),
                (0.0, 20.2),
            ],
            10.0,
        )
    };
    for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
        for (peg, solids) in [(false, 1), (true, 2)] {
            let mut b = step();
            if peg {
                let p = make_box([9.9, 20.05, 5.0], [0.6, 0.1, 1.0]).unwrap();
                b = boolean::boolean(b, p, BooleanOp::Union).unwrap().unwrap();
            }
            let before = b.volume(1e-12).unwrap();
            let e = edge_at(&b, [10.0, 20.2, 2.0]);
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            let label = format!("peg {peg}, {overflow:?}");
            blend_with(
                &b,
                Blend::Round,
                &[e],
                &[1.0],
                &[],
                Corners::Filled,
                options,
            )
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            assert_eq!(b.solid_count().unwrap(), solids, "{label}");
            let keep = overflow == EdgeOverflow::KeepEdges;
            let want = before - 10.0 * step_round_taken(1.0, 0.2, keep);
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// A chamfer of a low step's top edge wider than the step is high, both ways a blend wider than
/// its wall is asked to go. Keeping edges, it runs from its distance `d` back on the step's top to
/// the step's foot: the side face is swallowed, the triangle of the edge, that contact and the
/// foot is taken off, `d h / 2` per length, and the chamfer meets the floor along the foot (8
/// faces, 18 edges, 12 vertices, as before). Rolled past, it is main's (`docs/generic-blend.md`
/// section 3.4, #27668): the step's side carried on under it, `d^2 / 2` per length taken, the
/// block beyond keeping a shelf at the floor's height (9 faces, 21 edges, 14 vertices).
#[test]
fn a_chamfer_wider_than_a_low_step_keeps_its_foot_or_keeps_main_s_shelf_rolled_past() {
    all_fixes();
    for (h, d) in [(0.2, 1.0), (0.5, 2.0)] {
        for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
            let b = prism(
                &[
                    (0.0, 0.0),
                    (20.0, 0.0),
                    (20.0, 10.0),
                    (10.0, 10.0),
                    (10.0, 10.0 + h),
                    (0.0, 10.0 + h),
                ],
                20.0,
            );
            let before = b.volume(1e-12).unwrap();
            let e = edge_at(&b, [10.0, 10.0 + h, 10.0]);
            let label = format!("h {h} d {d} {overflow:?}");
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            blend_with(
                &b,
                Blend::Chamfer,
                &[e],
                &[d],
                &[],
                Corners::Filled,
                options,
            )
            .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            let (counts, taken) = if overflow == EdgeOverflow::KeepEdges {
                ([8, 18, 12], 0.5 * d * h)
            } else {
                ([9, 21, 14], 0.5 * d * d)
            };
            assert_eq!(b.counts().unwrap(), counts, "{label}");
            let want = before - 20.0 * taken;
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-9 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// [`solidcore_ops::chamfers_cut_past`] counts a chamfer of one edge asked to keep edges that is
/// wider than a face beside it and cuts past it all the same: here a rail 1 wide and 0.5 high,
/// chamfered 2, both its faces narrower. A chamfer that fits them (0.25, and 0.5, the side face's
/// whole height), one asked to roll past, and one ending on a low step's foot are not counted.
#[test]
fn chamfers_cut_past_counts_the_chamfers_that_cannot_keep_an_edge() {
    all_fixes();
    let cut = |top_from: f64, h: f64, d: f64, overflow: EdgeOverflow| {
        let b = prism(
            &[
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 10.0),
                (10.0, 10.0),
                (10.0, 10.0 + h),
                (top_from, 10.0 + h),
                (top_from, 10.0),
                (0.0, 10.0),
            ],
            20.0,
        );
        let e = edge_at(&b, [10.0, 10.0 + h, 10.0]);
        let options = BlendOptions {
            edge_overflow: overflow,
            ..BlendOptions::default()
        };
        let before = chamfers_cut_past();
        blend_with(
            &b,
            Blend::Chamfer,
            &[e],
            &[d],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap_or_else(|e| panic!("rail from {top_from}, h {h}, d {d}: {e:?}"));
        chamfers_cut_past() - before
    };
    assert_eq!(cut(9.0, 0.5, 2.0, EdgeOverflow::KeepEdges), 1);
    assert_eq!(cut(9.0, 0.5, 2.0, EdgeOverflow::RollPast), 0);
    assert_eq!(cut(9.0, 0.5, 0.25, EdgeOverflow::KeepEdges), 0);
    assert_eq!(cut(9.0, 0.5, 0.5, EdgeOverflow::KeepEdges), 0);
    // the top 5 wide: only the side is narrower, and the chamfer ends on its foot
    assert_eq!(cut(5.0, 0.5, 2.0, EdgeOverflow::KeepEdges), 0);
}

/// The same chamfer keeping the foot of a low step, where a notch splits the
/// step's top edge. It takes `d h / 2` along the picked span only, and the
/// span past the notch stays sharp.
#[test]
fn a_chamfer_keeping_a_low_step_s_foot_stops_at_a_notch() {
    use solidcore_ops::PointClass::{Inside, Outside};
    use solidcore_ops::{boolean::boolean, BooleanOp::Subtract};
    all_fixes();
    let (h, d) = (0.2, 1.0);
    for pick in [4., 16.] {
        let b = prism(
            &[
                (0., 0.),
                (20., 0.),
                (20., 10.),
                (10., 10.),
                (10., 10. + h),
                (0., 10. + h),
            ],
            20.,
        );
        let notch = make_box([9.5, 9.5, 8.], [1., 1., 4.]).unwrap();
        let b = boolean(b, notch, Subtract).unwrap().unwrap();
        let before = b.volume(1e-12).unwrap();
        let e = edge_at(&b, [10., 10. + h, pick]);
        let options = BlendOptions {
            edge_overflow: EdgeOverflow::KeepEdges,
            ..BlendOptions::default()
        };
        blend_with(
            &b,
            Blend::Chamfer,
            &[e],
            &[d],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap_or_else(|e| panic!("pick {pick}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "pick {pick}");
        let at = |z| b.classify_point([9.9, 10.15, z]).unwrap();
        assert_eq!([at(pick), at(20. - pick)], [Outside, Inside], "pick {pick}");
        let want = 8. * 0.5 * d * h;
        let got = before - b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * before,
            "pick {pick} removed {got} vs {want}"
        );
    }
}

/// All the uprights of a prism of n sides, its corners on a circle of radius R, rounded so wide
/// that the rounds meet across every side: each edge is in two strips. What is left is n arcs of
/// radius r about points d = R - r / cos t from the middle (t = pi / n), each from its corner's
/// axis to the middle of the side: with the arc turning p = t + asin(d sin t / r) from the one to
/// the other, the section is n (r^2 p + d r sin p). `want` is that times the height.
#[test]
fn every_upright_of_a_prism_is_rounded_so_wide_that_the_rounds_meet() {
    all_fixes();
    // the cosine and sine of a turn from one corner to the next
    let root5 = det::sqrt(5.0);
    let five = [(root5 - 1.0) / 4.0, det::sqrt(10.0 + 2.0 * root5) / 4.0];
    let six = [0.5, det::sqrt(0.75)];
    for (n, [c, s], circle, r, h, want) in [
        (6, six, 10.0, 9.0, 40.0, 9347.442900254855),
        (5, five, 7.7, 6.3, 31.0, 3765.81290120631),
        (5, five, 7.7, 6.9, 20.0, 2352.321664715352),
    ] {
        let mut pts: Vec<(f64, f64)> = vec![(circle, 0.0)];
        for i in 1..n {
            let (x, y) = pts[i - 1];
            pts.push((x * c - y * s, x * s + y * c));
        }
        let b = prism(&pts, h);
        let edges: Vec<usize> = pts
            .iter()
            .map(|&(x, y)| edge_at(&b, [x, y, h / 2.0]))
            .collect();
        blend(
            &b,
            Blend::Round,
            &edges,
            &vec![r; edges.len()],
            &[],
            Corners::Filled,
        )
        .unwrap_or_else(|e| panic!("{n} sides, {r}: {e:?}"));
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-9 * want,
            "{n} sides, {r}: {got} vs {want}"
        );
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
    }
}

/// What is left of the convex polygon `ring` (counter-clockwise) with its corner at `v` blended:
/// clipped by the chamfer's line, or by the round's tangents, so many that the polygon they leave
/// is the arc to a few millionths of its area.
fn corner_blended(ring: &[[f64; 2]], v: usize, size: f64, chamfer: bool) -> Vec<[f64; 2]> {
    let n = ring.len();
    let (p, at, q) = (ring[(v + n - 1) % n], ring[v], ring[(v + 1) % n]);
    let unit = |a: [f64; 2], b: [f64; 2]| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = det::sqrt(d[0] * d[0] + d[1] * d[1]);
        [d[0] / l, d[1] / l]
    };
    let (back, on) = (unit(at, p), unit(at, q));
    if chamfer {
        let (a, b) = (
            [at[0] + back[0] * size, at[1] + back[1] * size],
            [at[0] + on[0] * size, at[1] + on[1] * size],
        );
        let left = |c: [f64; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        return kept(ring, left);
    }
    // the outward normals of the two sides, and the ball's centre `size` inside both
    let (m, k) = ([-back[1], back[0]], [on[1], -on[0]]);
    let det = m[0] * k[1] - m[1] * k[0];
    let centre = [
        at[0] - size * (k[1] - m[1]) / det,
        at[1] - size * (m[0] - k[0]) / det,
    ];
    let tangents = 2000_u32;
    (0..=tangents).fold(ring.to_vec(), |left, i| {
        let t = f64::from(i) / f64::from(tangents);
        let d = [m[0] + (k[0] - m[0]) * t, m[1] + (k[1] - m[1]) * t];
        let l = det::sqrt(d[0] * d[0] + d[1] * d[1]);
        kept(&left, |c| {
            size - ((c[0] - centre[0]) * d[0] + (c[1] - centre[1]) * d[1]) / l
        })
    })
}

/// The part of the polygon `ring` inside the convex polygon `other`, both counter-clockwise.
fn within_ring(ring: &[[f64; 2]], other: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let next = other.iter().cycle().skip(1);
    other.iter().zip(next).fold(ring.to_vec(), |left, (a, b)| {
        kept(&left, |c| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        })
    })
}

/// The area of the polygon `ring`.
fn area_of(ring: &[[f64; 2]]) -> f64 {
    let next = ring.iter().cycle().skip(1);
    let twice: f64 = ring
        .iter()
        .zip(next)
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum();
    twice / 2.0
}

/// Two narrow strips side by side, all three of their edges blended, and a notch that takes the
/// first edge away over part of its length, both of its pieces picked (tangency-labs/solidcraft#36478,
/// found in review). A piece's blend runs on under the notch, mostly through what the middle edge's
/// and the third edge's blends take there. It ends with the piece, as a plain notched edge's does:
/// the three over the height clear of the notch, the other two beside it.
#[test]
fn strips_side_by_side_are_blended_past_a_notch_in_an_outer_edge() {
    all_fixes();
    // the strips' three edges, the notch in x, how deep it is in y and its height, the blend
    #[allow(clippy::type_complexity)] // a table of cases
    let cases: [([[f64; 2]; 3], [f64; 2], f64, [f64; 2], f64, bool); 3] = [
        (
            [
                [1.0, 0.0],
                [0.5031559439664747, 0.39769179354354006],
                [0.0, 1.313],
            ],
            [0.637, 5.339],
            0.536,
            [11.13, 15.06],
            0.812,
            true,
        ),
        (
            [
                [3.0, 0.0],
                [0.922476580205172, 1.2422500076175615],
                [0.0, 3.0],
            ],
            [2.07, 5.616],
            1.115,
            [7.63, 9.24],
            7.337,
            false,
        ),
        (
            [
                [2.0, 0.0],
                [0.5361866949283259, 0.7116451649656779],
                [0.0, 2.539],
            ],
            [1.29, 6.149],
            1.123,
            [7.85, 9.45],
            5.692,
            false,
        ),
    ];
    for ([p, q, r], across, deep, tall, size, chamfer) in cases {
        let ring = [p, [20.0, 0.0], [20.0, 20.0], [0.0, 20.0], r, q];
        let part = prism(&ring.map(|c| (c[0], c[1])), 20.0);
        let notch = [across[1] - across[0], deep + 1.0, tall[1] - tall[0]];
        let notch = make_box([across[0], -1.0, tall[0]], notch).unwrap();
        let part = with_tool(part, notch, BooleanOp::Subtract);
        let picks = [
            [r[0], r[1], 10.0],
            [p[0], p[1], (tall[1] + 20.0) / 2.0],
            [p[0], p[1], tall[0] / 2.0],
            [q[0], q[1], 10.0],
        ];
        // each blend is that of its own corner of the ring, whatever the others leave
        let both =
            |c: &[[f64; 2]], v: usize| within_ring(c, &corner_blended(&ring, v, size, chamfer));
        let beside = both(&both(&ring, 5), 4);
        let clear = both(&beside, 0);
        let [from, to] = across;
        let mouth = [[from, -1.0], [to, -1.0], [to, deep], [from, deep]];
        let notched = within_ring(&beside, &mouth);
        let high = tall[1] - tall[0];
        let want = (20.0 - high) * area_of(&clear) + high * (area_of(&beside) - area_of(&notched));
        let kind = if chamfer {
            Blend::Chamfer
        } else {
            Blend::Round
        };
        for turned in 0..picks.len() {
            let b = part.copy().unwrap();
            let mut edges: Vec<usize> = picks.iter().map(|&at| edge_at(&b, at)).collect();
            edges.rotate_left(turned);
            blend(&b, kind, &edges, &[size; 4], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{size}, from {turned}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid());
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 5e-5,
                "{size}, from {turned}: {got} vs {want}"
            );
        }
    }
}

/// A strip's two edges rounded with a pocket in the floor of one of the faces beyond it, under the
/// round's contact line (tangency-labs/solidcraft#36478, found in review): the ball has no face to
/// roll on there. The round of one edge alone was built and the other left sharp; it is refused,
/// the part as it was.
#[test]
fn a_strip_with_a_pocket_under_its_round_s_contact_is_refused_not_left_sharp() {
    all_fixes();
    let block = [
        (1.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 1.168),
    ];
    let pocket = make_box([3.188, -1.0, 4.86], [3.188, 3.168, 3.47]).unwrap();
    let b = with_tool(prism(&block, 20.0), pocket, BooleanOp::Subtract);
    let before = b.volume(1e-12).unwrap();
    let mut edges = [
        edge_at(&b, [1.0, 0.0, 10.0]),
        edge_at(&b, [0.0, 1.168, 10.0]),
    ];
    for _ in 0..2 {
        let made = blend(&b, Blend::Round, &edges, &[3.507; 2], &[], Corners::Filled);
        // the edge is named, and without it the other is rounded, as the refusal says
        let Err(Error::StripEdgeLeftSharp { at: Some(at) }) = made else {
            panic!("{made:?}");
        };
        let sharp = edge_at(&b, at);
        let other: Vec<_> = edges.iter().copied().filter(|&e| e != sharp).collect();
        assert_eq!(other.len(), 1, "{at:?}");
        let alone = b.copy().unwrap();
        blend(&alone, Blend::Round, &other, &[3.507], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        assert_eq!(b.volume(1e-12).unwrap(), before);
        edges.reverse();
    }
}

/// Three uprights in a row chamfered, the bands of the first two together wider than the face
/// between them and the third's reaching the second's across the next (tangency-labs/solidcraft#36478, found
/// in review): each takes its own corner off the part as it was.
#[test]
fn three_uprights_in_a_row_are_chamfered_wider_than_the_faces_between_them() {
    all_fixes();
    let ring = [
        [0.0, 0.0],
        [15.0, 0.0],
        [16.0, 4.0],
        [16.0, 9.0],
        [0.0, 9.0],
    ];
    for d in [2.6, 3.0, 4.0] {
        let b = prism(&ring.map(|c| (c[0], c[1])), 20.0);
        let edges = [1, 2, 3].map(|i| edge_at(&b, [ring[i][0], ring[i][1], 10.0]));
        blend(&b, Blend::Chamfer, &edges, &[d; 3], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{d}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid());
        let left = [1, 2, 3].iter().fold(ring.to_vec(), |c, &v| {
            within_ring(&c, &corner_blended(&ring, v, d, true))
        });
        let (got, want) = (b.volume(1e-12).unwrap(), 20.0 * area_of(&left));
        assert!((got - want).abs() < 1e-9 * want, "{d}: {got} vs {want}");
    }
}

/// Two strips side by side, the three edges rounded as far up as a gap across the corner and one
/// of them past it too (tangency-labs/solidcraft#36478): below the gap one ball rolls off both strips onto the
/// block's sides, above it the one edge has its own round. The executives refuse this for its size,
/// and the refusal has to stay that one for the construction that builds it to be tried.
#[test]
fn a_ball_rolls_off_two_strips_below_a_gap_and_one_edge_is_rounded_above_it() {
    all_fixes();
    let q = [0.30254803928044516, 0.26398788185197364];
    let ring = [
        [1.0, 0.0],
        [20.0, 0.0],
        [20.0, 20.0],
        [0.0, 20.0],
        [0.0, 1.0],
        q,
    ];
    let gap = make_box([-1.0, -1.0, 12.26], [5.0, 5.0, 2.23]).unwrap();
    let part = with_tool(
        prism(&ring.map(|c| (c[0], c[1])), 20.0),
        gap,
        BooleanOp::Subtract,
    );
    let r = 1.845;
    let picks = [
        [0.0, 1.0, 6.13],
        [1.0, 0.0, 6.13],
        [q[0], q[1], 6.13],
        [1.0, 0.0, 17.245],
    ];
    let below = 400.0 - (1.0 - std::f64::consts::FRAC_PI_4) * r * r;
    let above = area_of(&corner_blended(&ring, 0, r, false));
    let want = 12.26 * below + 2.23 * (400.0 - 16.0) + 5.51 * above;
    let edges = picks.map(|at| edge_at(&part, at));
    blend(&part, Blend::Round, &edges, &[r; 4], &[], Corners::Filled).unwrap();
    assert!(part.check(CheckLevel::All).unwrap().is_valid());
    let got = part.volume(1e-12).unwrap();
    assert!((got - want).abs() < 5e-5, "{got} vs {want}");
}

/// A corner cut 3 x 4.673 with a pocket across each of the strip's long edges, one edge picked above
/// the pockets and the other below them, both chamfered 3.97: wide enough together to swallow the
/// strip, but at no height do both run (tangency-labs/solidcraft#36478, found in review). Each takes its corner off
/// the part over its own edge's length and no more.
#[allow(clippy::disallowed_methods)] // derives the expected volume, not ops geometry
#[test]
fn strip_edges_at_different_heights_are_each_chamfered_over_their_own_length() {
    all_fixes();
    let block = [
        (3.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 4.673),
    ];
    let one = make_box([1.95, -1.0, 4.57], [4.029, 2.868, 3.41]).unwrap();
    let other = make_box([-1.0, 3.037, 4.57], [2.193, 6.753, 3.41]).unwrap();
    let b = with_tool(prism(&block, 20.0), one, BooleanOp::Subtract);
    let b = with_tool(b, other, BooleanOp::Subtract);
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [0.0, 4.673, 13.99]),
        edge_at(&b, [3.0, 0.0, 2.285]),
    ];
    blend(&b, Blend::Chamfer, &edges, &[3.97; 2], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // the triangle between the edge and the contacts 3.97 along each face, twice its area
    // d^2 sin(angle), the angle's sine a leg of the cut over its hypotenuse
    let long = Vec3::new(3.0, 4.673, 0.0).length();
    let corner = |sine: f64, length: f64| 0.5 * 3.97 * 3.97 * sine * length;
    let taken = corner(3.0 / long, 20.0 - 7.98) + corner(4.673 / long, 4.57);
    let left = b.volume(1e-12).unwrap();
    assert!(
        (left - (before - taken)).abs() < 1e-9 * before,
        "{left} vs {}",
        before - taken
    );
}

/// Two strips side by side, 2.231 and 2.584 wide, the edge between them and the far edge of the wider
/// one chamfered 4.136 (tangency-labs/solidcraft#36478, found in review). The first chamfer runs past the end of the
/// narrower strip, over an edge not picked, which is not built. Taking the wider strip out gives one
/// flat on the corner of the faces beside it, 7807.838703, where the two chamfers asked leave
/// 7807.841838 (the section clipped by both): that is refused, the part as it was.
#[test]
fn chamfers_past_a_second_strip_are_not_made_one_flat() {
    all_fixes();
    let block = [
        (3.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 3.216),
        (0.9172712183041608, 0.7998594619294236),
    ];
    let b = prism(&block, 20.0);
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [block[5].0, block[5].1, 10.0]),
        edge_at(&b, [0.0, 3.216, 10.0]),
    ];
    let made = blend(
        &b,
        Blend::Chamfer,
        &edges,
        &[4.136; 2],
        &[],
        Corners::Filled,
    );
    let left = b.volume(1e-12).unwrap();
    let want = if made.is_ok() {
        7_807.841_837_903_571
    } else {
        before
    };
    assert!((left - want).abs() < 1e-6, "{left} vs {want}: {made:?}");
}

/// Two chamfers whose bands overlap on one narrow flat strip and one of which runs past a second
/// narrow convex strip onto a wider flat face beyond it build both flats with the exact volume of
/// the section clipped by both chamfers (tangency-labs/solidcraft#37478).
#[test]
fn chamfers_past_a_second_strip_build_both_flats() {
    all_fixes();
    let block = [
        (3.0, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 3.216),
        (0.9172712183041608, 0.7998594619294236),
    ];
    let b = prism(&block, 20.0);
    let edges = [
        edge_at(&b, [block[5].0, block[5].1, 10.0]),
        edge_at(&b, [0.0, 3.216, 10.0]),
    ];
    blend(
        &b,
        Blend::Chamfer,
        &edges,
        &[4.136; 2],
        &[],
        Corners::Filled,
    )
    .expect("two chamfers running past a second narrow convex strip should build");
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let left = b.volume(1e-12).unwrap();
    let want = 7_807.841_837_903_571;
    assert!((left - want).abs() < 1e-6, "{left} vs {want}");
}

/// A chamfer beside a swallowed strip may step across multiple consecutive narrow convex strips
/// until its chamfer plane lands on a flat face beyond them.
#[test]
fn chamfers_past_two_narrow_convex_strips_build_both_flats() {
    all_fixes();
    let block = [
        (3.2, 0.0),
        (20.0, 0.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 3.216),
        (0.9172712183041608, 0.7998594619294236),
        (2.0, 0.25),
    ];
    let b = prism(&block, 20.0);
    let edges = [
        edge_at(&b, [block[5].0, block[5].1, 10.0]),
        edge_at(&b, [0.0, 3.216, 10.0]),
    ];
    blend(
        &b,
        Blend::Chamfer,
        &edges,
        &[4.136; 2],
        &[],
        Corners::Filled,
    )
    .expect("two chamfers running past two narrow convex strips should build");
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let left = b.volume(1e-12).unwrap();
    let want = 7_827.324_865_041_077;
    assert!((left - want).abs() < 1e-6, "{left} vs {want}");
}

/// When the second narrow face ends at a concave corner (a wall rising outward), the chamfer
/// beside the swallowed strip does not cross the concave far edge into the wall.
#[test]
fn chamfers_past_a_second_strip_do_not_cross_a_concave_far_edge() {
    all_fixes();
    let block = [
        (3.0, -6.0),
        (20.0, -6.0),
        (20.0, 20.0),
        (0.0, 20.0),
        (0.0, 3.216),
        (0.9172712183041608, 0.7998594619294236),
        (3.0, 0.0),
    ];
    let b = prism(&block, 20.0);
    let before = b.volume(1e-12).unwrap();
    let edges = [
        edge_at(&b, [block[5].0, block[5].1, 10.0]),
        edge_at(&b, [0.0, 3.216, 10.0]),
    ];
    let made = blend(
        &b,
        Blend::Chamfer,
        &edges,
        &[4.136; 2],
        &[],
        Corners::Filled,
    );
    assert!(
        made.is_err(),
        "chamfer should not cross a concave far edge into a standing wall"
    );
    assert!((b.volume(1e-12).unwrap() - before).abs() < 1e-9);
}

/// The cylinder of radius `r` about the z axis from height `z` along `up` for `h`, its seam
/// at the angle `seam`.
#[allow(clippy::disallowed_methods)] // the test's shape, not ops computing geometry
fn seamed_cylinder(r: f64, z: f64, up: f64, h: f64, seam: f64) -> Body {
    let arc = sweep::Curve::Arc {
        center: [0.0, 0.0, z],
        axis: [0.0, 0.0, up],
        reference: [det::cos(seam), det::sin(seam), 0.0],
        radius: r,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    sweep::extrude(
        &[arc],
        [0.0, 0.0, up],
        h,
        0.0,
        sweep::DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// Issue #32350: a bored boss on a plate, its top rounded outside and chamfered inside so that
/// a flat ring `gap` wide is left between the two blends. The blend cut second ran along the
/// first one's edge up to 8e-5 off it, but met that edge's vertex only within 2e-5, so a ring
/// between those widths was refused (the trim leaks) in either order wherever the bore's seam
/// was not in line with the boss's. Now a ring wider than the two edges' own tolerance (4e-5)
/// is kept, a circle on each side of it; a narrower one closes up onto one circle, which has a
/// vertex at each seam. With the seams in line both blends start at one point, and there the
/// ring closes up below 8e-5.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn issue_32350_a_round_and_a_chamfer_leave_a_ring_a_hair_wide() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    all_fixes();
    let pi = std::f64::consts::PI;
    // (the scale, the bore's seam from the boss's, the ring's width, the faces, edges and
    // vertices); a ring that closes up takes seconds to check, so each width has few seams
    let (kept, closed) = ([9, 15, 9], [8, 15, 9]);
    let cases = [
        (1.0, 0.7, 2e-5, closed),
        (1.0, 1e-4, 3e-5, closed),
        (1.0, 0.7, 4.1e-5, kept),
        (1.0, 2.5, 7.9e-5, kept),
        // at the two tolerances' sum rounding breaks the run along the rim up, and with these
        // seams no piece of it ends at the rim's vertex
        (1.0, 0.5, 8e-5, kept),
        (1.0, 4.7, 8e-5, kept),
        (1.0, 0.0, 3e-5, [8, 14, 8]),
        (1000.0, 1e-4, 2e-5, closed),
        (1000.0, 0.7, 7.9e-5, kept),
        (1000.0, 3.1, 8e-5, kept),
    ];
    for (s, seam, gap, counts) in cases {
        for bore_first in [true, false] {
            let label = format!("scale {s} seam {seam} gap {gap} bore first {bore_first}");
            let (plate_r, plate_h, boss_r, boss_h) = (30.0 * s, 8.0 * s, 14.0 * s, 20.0 * s);
            let (chamfer, round, foot) = (s, 3.0 * s, 4.0 * s);
            let bore_r = boss_r - round - gap - chamfer;
            let top = plate_h + boss_h;
            let plate = seamed_cylinder(plate_r, 0.0, 1.0, plate_h, 0.6131);
            let boss = seamed_cylinder(boss_r, plate_h, 1.0, boss_h, 0.6131);
            let mut b = boolean(plate, boss, BooleanOp::Union).unwrap().unwrap();
            let blended = |b: &Body, kind, r: f64, z: f64, size: f64| {
                let e = edge_at(b, [0.6 * r, 0.8 * r, z]);
                blend(b, kind, &[e], &[size], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{label}: {kind:?} {size}: {e:?}"));
            };
            for bore in [bore_first, !bore_first] {
                if bore {
                    let tool = seamed_cylinder(bore_r, top + s, -1.0, top + 2.0 * s, 0.6131 + seam);
                    b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
                    blended(&b, Blend::Chamfer, bore_r, top, chamfer);
                } else {
                    blended(&b, Blend::Round, boss_r, top, round);
                    blended(&b, Blend::Round, boss_r, plate_h, foot);
                }
            }
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            assert_eq!(b.counts().unwrap(), counts, "{label}: counts");
            // the plate, the boss and the bore; the chamfer's triangle and the two
            // rounds' spandrels by Pappus, a spandrel of radius r having the area
            // (1 - pi / 4) r^2 and its centroid (10 - 3 pi) / (3 (4 - pi)) r from the
            // corner's two sides
            let area = 1.0 - pi / 4.0;
            let centroid = (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi));
            let want = pi * plate_r * plate_r * plate_h + pi * boss_r * boss_r * boss_h
                - pi * bore_r * bore_r * top
                - pi * (bore_r + chamfer / 3.0) * chamfer * chamfer
                - 2.0 * pi * (boss_r - centroid * round) * area * round * round
                + 2.0 * pi * (boss_r + centroid * foot) * area * foot * foot;
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-12 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// Issue #32351: a tapered boss bored so that the bore's rim lies `gap` inside the edge the
/// boss's top round leaves on the top. Rounded after the bore, the round's edge ran along the
/// rim up to 5e-5 off it but met the rim's vertex only within 2e-5, and a ring between those
/// widths was refused. Now it builds whichever way round the bore's seam stands.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn issue_32351_a_top_round_ends_a_hair_from_a_bores_rim() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    all_fixes();
    let pi = std::f64::consts::PI;
    let (base_r, top_r, h, round) = (20.0, 14.6, 24.0, 3.0);
    // The round's circle touches the top and the flank, which leans in by 9 / 40: with the
    // flank's unit normal (40, 9) / 41 its centre is at the height h - round and at the radius
    // where its distance to the flank is `round`, which is 12.2; its edge on the top is there.
    let center = 12.2;
    let volume = |bore_r: f64| {
        // the frustum less what the round takes off it, by Pappus: the quadrilateral of the
        // corner, the two contact points and the centre, less the circle's sector
        let frustum = pi * h * (base_r * base_r + base_r * top_r + top_r * top_r) / 3.0;
        let flank = (center + round * 40.0 / 41.0, h - round + round * 9.0 / 41.0);
        let (corner, top, mid) = ((top_r, h), (center, h), (center, h - round));
        let triangle = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
            let area = 0.5 * ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs();
            2.0 * pi * area * (a.0 + b.0 + c.0) / 3.0
        };
        // the sector from the flank's normal, at atan(9 / 40), up to the top's, at pi / 2: its
        // area times its centroid's radius
        let from = det::atan2(9.0, 40.0);
        let sector = 0.5 * round * round * (pi / 2.0 - from) * center
            + round.powi(3) / 3.0 * (1.0 - det::sin(from));
        let removed = triangle(corner, top, mid) + triangle(corner, mid, flank) - 2.0 * pi * sector;
        frustum - removed - pi * bore_r * bore_r * h
    };
    for (seam, gap) in [
        (1e-4, 2e-5),
        (2.4, 2e-5),
        (0.7, 3e-5),
        (0.7, 4.1e-5),
        (2.4, 4.9e-5),
        (0.7, 5.1e-5),
    ] {
        for bore_first in [true, false] {
            let label = format!("seam {seam} gap {gap} bore first {bore_first}");
            let mut b = make_cone([0.0; 3], base_r, top_r, h).unwrap();
            let (s, c) = (det::sin(0.6131), det::cos(0.6131));
            b.transform(&[
                [c, -s, 0.0, 0.0],
                [s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
            let bore_r = center - gap;
            for bore in [bore_first, !bore_first] {
                if bore {
                    let tool = seamed_cylinder(bore_r, h + 1.0, -1.0, h + 2.0, 0.6131 + seam);
                    b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
                } else {
                    let e = edge_at(&b, [0.6 * top_r, 0.8 * top_r, h]);
                    blend(&b, Blend::Round, &[e], &[round], &[], Corners::Filled)
                        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                }
            }
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            let (got, want) = (b.volume(1e-12).unwrap(), volume(bore_r));
            assert!(
                (got - want).abs() < 1e-12 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// Issue #32350, a rim with corners: a boss with a D-shaped bore, its top round ending `gap`
/// outside the bore's arc. Where the round's edge passes the arc's corners within the two
/// tolerances' larger (4e-5) it meets them, farther than the body's own 2e-5; the full check
/// holds the corners to their faces there. A round's edge that starts at one of the corners
/// (the boss's seam) and passes the other is read as before, and still builds.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn issue_32350_a_round_passes_the_corners_of_a_d_shaped_bore() {
    use solidcore_ops::boolean::{boolean, BooleanOp};
    all_fixes();
    let pi = std::f64::consts::PI;
    let (boss_r, h, round, seam) = (14.0, 20.0, 3.0, 0.6131);
    // (half the angle the flat side spans, the direction it faces, the ring's width)
    let cases = [
        (0.6, 0.3, 2.1e-5),
        (0.6, 0.3, 3e-5),
        (0.6, 0.3, 3.9e-5),
        (0.6, 0.3, 4.5e-5),
        (1.3, 2.0, 4.9e-5),
        (2.4, seam - 2.4, 3e-5),
        (2.4, seam - 2.4, 4.5e-5),
        (2.4, seam - 2.4, 4.9e-5),
    ];
    for (half, facing, gap) in cases {
        for bore_first in [true, false] {
            let label = format!("half {half} facing {facing} gap {gap} bore first {bore_first}");
            let r = boss_r - round - gap;
            let (from, to) = (facing + half, facing + 2.0 * pi - half);
            let at = |a: f64| [r * det::cos(a), r * det::sin(a), -1.0];
            let mut b = seamed_cylinder(boss_r, 0.0, 1.0, h, seam);
            for bore in [bore_first, !bore_first] {
                if bore {
                    let arc = sweep::Curve::Arc {
                        center: [0.0, 0.0, -1.0],
                        axis: [0.0, 0.0, 1.0],
                        reference: [det::cos(from), det::sin(from), 0.0],
                        radius: r,
                        start: 0.0,
                        end: to - from,
                    };
                    let flat = sweep::Curve::Line {
                        start: at(to),
                        end: at(from),
                    };
                    let up = [0.0, 0.0, 1.0];
                    let corner = sweep::DraftCorner::default();
                    let tool = sweep::extrude(&[arc, flat], up, h + 2.0, 0.0, corner, true);
                    b = boolean(b, tool.unwrap(), BooleanOp::Subtract)
                        .unwrap()
                        .unwrap();
                } else {
                    let a = facing + pi + 0.1;
                    let e = edge_at(&b, [boss_r * det::cos(a), boss_r * det::sin(a), h]);
                    blend(&b, Blend::Round, &[e], &[round], &[], Corners::Filled)
                        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                }
            }
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            // the boss, less the round's spandrel (as in the test above), less the bore: the
            // arc's sector and the triangle on the flat side
            let area = 1.0 - pi / 4.0;
            let centroid = (10.0 - 3.0 * pi) / (3.0 * (4.0 - pi));
            let bore = r * r * (pi - half + det::sin(half) * det::cos(half));
            let want = pi * boss_r * boss_r * h
                - 2.0 * pi * (boss_r - centroid * round) * area * round * round
                - bore * h;
            let got = b.volume(1e-12).unwrap();
            assert!(
                (got - want).abs() < 1e-12 * want,
                "{label}: volume {got} vs {want}"
            );
        }
    }
}

/// The volume a blend of a whole circular rim of radius `rim` takes off, past a face `h` wide
/// beside it (Pappus: `2 pi` times the section's first moment about the axis, `int rho dA`).
/// In the rim's half plane the faces are lines and the section is the straight edge's of
/// [`step_round_taken`] and its chamfer's, mirrored to put the kept face along the radius
/// (`out`: the kept face runs outward from the rim, a counterbore's top; otherwise inward, a
/// boss's top). With `s = sqrt(r^2 - (r - h)^2)`, `S` the area under a circle of radius r and
/// `M = r s^2 / 2 - (r^3 - (r - h)^3) / 3` (`int_0^s u (r - sqrt(r^2 - u^2)) du`):
///
/// - a round keeping the far edge: its contact on the kept face `s` from the rim, the area
///   `A = r s - S(s)` at distance `u` in from the contact, `rho = c -+ u`, c the contact's radius:
///   `int rho dA = c A -+ M`;
/// - a round rolled past: the contact `r` from the rim, the same corner piece and the strip `h`
///   high between `s` from the contact and the rim;
/// - a chamfer keeping the far edge: the triangle `d h / 2` at its centroid's radius, a third of
///   the way from the rim to the contact;
/// - a chamfer rolled past: the trapezoid between the rim, the kept face, the chamfer's line and
///   the floor's, `h` from the kept face: at depth y below the kept face it runs `d - y` in.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn rim_taken(rim: f64, h: f64, size: f64, round: bool, keep: bool, out: bool) -> f64 {
    let sign = if out { 1.0 } else { -1.0 };
    let tau = 2.0 * std::f64::consts::PI;
    if !round {
        let d = size;
        if keep {
            return tau * (rim + sign * d / 3.0) * d * h / 2.0;
        }
        // int_0^h int over rho from the rim to rim +- (d - y) of rho, both ways an antiderivative
        let moment = if out {
            (((rim + d) * (rim + d) * (rim + d) - (rim + d - h) * (rim + d - h) * (rim + d - h))
                / 3.0
                - rim * rim * h)
                / 2.0
        } else {
            (rim * rim * h
                - ((rim - d + h) * (rim - d + h) * (rim - d + h)
                    - (rim - d) * (rim - d) * (rim - d))
                    / 3.0)
                / 2.0
        };
        return tau * moment;
    }
    let r = size;
    let s = (r * r - (r - h) * (r - h)).sqrt();
    let area = |u: f64| 0.5 * (u * (r * r - u * u).sqrt() + r * r * (u / r).asin());
    let corner = r * s - area(s);
    let m = r * s * s / 2.0 - (r * r * r - (r - h) * (r - h) * (r - h)) / 3.0;
    if keep {
        let c = rim + sign * s;
        return tau * (c * corner - sign * m);
    }
    let c = rim + sign * r;
    let edge = rim + sign * (r - s);
    let strip = sign * h * (edge * edge - rim * rim) / 2.0;
    tau * (c * corner - sign * m + strip)
}

/// A whole circular rim blended wider than a short face beside it, the far side of which is a
/// concave circle: a disc boss 5 in radius and `h` high on a block, its top rim; a counterbore 5
/// in radius and `h` deep in the block's top, its rim. Refused before as running off the face
/// into the material (rounds) or failing to sew (chamfers). Built as the straight edge's
/// sections past a narrow side turned about the rim's axis: kept at the far edge, or rolled
/// past it and trimmed by the floor. The volume taken is [`rim_taken`] to 1e-9. The short face
/// is swallowed either way and the blend's face takes its place (8 faces). Kept at the far
/// edge, the blend's two rims are the rail on the kept face and the far circle, which stays
/// (16 edges, 11 vertices); rolled past, the blend meets the floor carried on in a circle of
/// its own, and the far circle, where the floor and the swallowed face met, goes with that
/// face (15 edges, 10 vertices).
#[test]
fn a_rim_blended_wider_than_a_short_face_beside_it_keeps_or_rolls_past_its_far_edge() {
    all_fixes();
    for (h, size) in [(0.2, 1.0), (0.5, 2.0)] {
        for kind in [Blend::Round, Blend::Chamfer] {
            for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
                let options = BlendOptions {
                    edge_overflow: overflow,
                    ..BlendOptions::default()
                };
                let keep = overflow == EdgeOverflow::KeepEdges;
                for out in [false, true] {
                    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
                    let (b, pick) = if out {
                        let bore = make_cylinder([0.0, 0.0, 10.0 - h], 5.0, h + 1.0).unwrap();
                        let b = boolean::boolean(block, bore, BooleanOp::Subtract)
                            .unwrap()
                            .unwrap();
                        (b, [0.0, 5.0, 10.0])
                    } else {
                        let boss = make_cylinder([0.0, 0.0, 10.0], 5.0, h).unwrap();
                        let b = boolean::boolean(block, boss, BooleanOp::Union)
                            .unwrap()
                            .unwrap();
                        (b, [0.0, 5.0, 10.0 + h])
                    };
                    let before = b.volume(1e-12).unwrap();
                    let e = edge_at(&b, pick);
                    let label = format!(
                        "{kind:?} {size} h {h} {overflow:?} {}",
                        if out { "counterbore" } else { "boss" }
                    );
                    blend_with(&b, kind, &[e], &[size], &[], Corners::Filled, options)
                        .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{label}: {report}");
                    let want = before - rim_taken(5.0, h, size, kind == Blend::Round, keep, out);
                    let got = b.volume(1e-12).unwrap();
                    let counts = if keep { [8, 16, 11] } else { [8, 15, 10] };
                    assert_eq!(b.counts().unwrap(), counts, "{label}");
                    assert!(
                        (got - want).abs() < 1e-9 * want,
                        "{label}: volume {got} vs {want}"
                    );
                }
            }
        }
    }
}

/// A rim's chamfer either side of the height of the short face beside it, keeping edges (the
/// default) or rolled past: the executives' chamfer where it fits on that face, the rim's plan
/// only where they refuse it. The rim's plan is tried for a lone chamfer keeping edges only
/// after the executives (before them it is a straight edge's alone), so a chamfer of `d` at 0.99
/// of the boss's height or the counterbore's depth `h` is the executives' ordinary one: the
/// triangle `d^2 / 2` turned about the axis at its centroid's radius, `5 -+ d / 3` (Pappus), a
/// new face for the chamfer beside the short face (9 faces, 17 edges, 11 vertices). At 1.01 `h`
/// the executives refuse it, and the rim's plan takes off [`rim_taken`] (8 faces), as in
/// [`a_rim_blended_wider_than_a_short_face_beside_it_keeps_or_rolls_past_its_far_edge`].
#[test]
fn a_rim_chamfer_near_the_short_face_s_height_is_the_executives_until_they_refuse_it() {
    all_fixes();
    let tau = 2.0 * std::f64::consts::PI;
    for h in [0.2, 1.0] {
        for (f, executives) in [(0.99, true), (1.01, false)] {
            let d = f * h;
            for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
                let options = BlendOptions {
                    edge_overflow: overflow,
                    ..BlendOptions::default()
                };
                let keep = overflow == EdgeOverflow::KeepEdges;
                for out in [false, true] {
                    let block = make_box([-10.0, -10.0, 0.0], [20.0, 20.0, 10.0]).unwrap();
                    let (b, pick) = if out {
                        let bore = make_cylinder([0.0, 0.0, 10.0 - h], 5.0, h + 1.0).unwrap();
                        let b = boolean::boolean(block, bore, BooleanOp::Subtract)
                            .unwrap()
                            .unwrap();
                        (b, [0.0, 5.0, 10.0])
                    } else {
                        let boss = make_cylinder([0.0, 0.0, 10.0], 5.0, h).unwrap();
                        let b = boolean::boolean(block, boss, BooleanOp::Union)
                            .unwrap()
                            .unwrap();
                        (b, [0.0, 5.0, 10.0 + h])
                    };
                    let before = b.volume(1e-12).unwrap();
                    let e = edge_at(&b, pick);
                    let label = format!(
                        "chamfer {d} h {h} {overflow:?} {}",
                        if out { "counterbore" } else { "boss" }
                    );
                    blend_with(
                        &b,
                        Blend::Chamfer,
                        &[e],
                        &[d],
                        &[],
                        Corners::Filled,
                        options,
                    )
                    .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                    let report = b.check(CheckLevel::All).unwrap();
                    assert!(report.is_valid(), "{label}: {report}");
                    let sign = if out { 1.0 } else { -1.0 };
                    let (want, counts) = if executives {
                        (
                            before - tau * (5.0 + sign * d / 3.0) * d * d / 2.0,
                            [9, 17, 11],
                        )
                    } else if keep {
                        (before - rim_taken(5.0, h, d, false, true, out), [8, 16, 11])
                    } else {
                        (
                            before - rim_taken(5.0, h, d, false, false, out),
                            [8, 15, 10],
                        )
                    };
                    let got = b.volume(1e-12).unwrap();
                    assert_eq!(b.counts().unwrap(), counts, "{label}");
                    assert!(
                        (got - want).abs() < 1e-9 * want,
                        "{label}: volume {got} vs {want}"
                    );
                }
            }
        }
    }
}

/// A slab stands on part of a block's top and reaches less past the block's upright edge than the
/// edge's round is wide, so the round ends partly under the slab and partly on the block's top.
/// The round takes `(1 - pi / 4) r^2` per length of its edge and no more. The same solid made with
/// the round first has the same volume and faces. A slab that covers the whole end, and a round no
/// wider than the slab reaches, built before and still do.
#[allow(clippy::disallowed_methods)] // the closed form the test checks against
#[test]
fn a_round_ends_partly_under_a_slab_and_partly_on_the_top_beside_it() {
    use solidcore_ops::boolean::boolean;
    use std::f64::consts::PI;
    all_fixes();
    let union = |a: Body, b: Body| boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let less = |a: Body, b: Body| boolean(a, b, BooleanOp::Subtract).unwrap().unwrap();
    let block = || make_box([0.0; 3], [16.0, 19.0, 20.0]).unwrap();
    let slab = |x: f64| make_box([x, -6.0, 20.0], [20.0, 30.0, 2.0]).unwrap();
    let round = |b: &Body, at: &[[f64; 3]], r: f64| {
        let picked: Vec<usize> = at.iter().map(|&p| edge_at(b, p)).collect();
        let each = vec![r; picked.len()];
        blend(b, Blend::Round, &picked, &each, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        assert_eq!(b.solid_count().unwrap(), 1, "r {r}");
    };
    let faces = |b: &Body| kernel_copy(b).1.face_list().len();
    let upright = [16.0, 0.0, 10.0];
    for (x, r) in [
        (15.0, 0.9),
        (15.0, 1.1),
        (15.0, 2.5),
        (13.6, 2.5),
        (15.99, 2.5),
        (12.0, 2.5),
    ] {
        let b = union(block(), slab(x));
        round(&b, &[upright], r);
        let first = block();
        round(&first, &[upright], r);
        let first = union(first, slab(x));
        let want = 16.0 * 19.0 * 20.0 + 20.0 * 30.0 * 2.0 - (1.0 - PI / 4.0) * r * r * 20.0;
        for (what, made) in [("round last", &b), ("round first", &first)] {
            let got = volume(made);
            assert!(
                (got - want).abs() < 1e-6,
                "{what}, slab from {x}, r {r}: {got} vs {want}"
            );
        }
        assert_eq!(faces(&b), faces(&first), "slab from {x}, r {r}");
    }
    // corners of 60 and 120 degrees: the round takes `r t - (pi / 2 - half) r^2` per length, `t`
    // the reach along each face
    for (degrees, r) in [(60.0_f64, 1.0), (120.0, 3.0)] {
        let half = degrees.to_radians() / 2.0;
        let (sin, cos) = (det::sin(2.0 * half), det::cos(2.0 * half));
        let corner = prism(&[(0.0, 0.0), (20.0, 0.0), (20.0 * cos, 20.0 * sin)], 10.0);
        let b = union(
            corner,
            make_box([-20.0, -10.0, 10.0], [21.0, 40.0, 2.0]).unwrap(),
        );
        round(&b, &[[0.0, 0.0, 5.0]], r);
        let taken = r * r / det::tan(half) - (PI / 2.0 - half) * r * r;
        let want = 200.0 * sin * 10.0 + 21.0 * 40.0 * 2.0 - taken * 10.0;
        let got = volume(&b);
        assert!(
            (got - want).abs() < 1e-6,
            "{degrees} degrees: {got} vs {want}"
        );
    }
    // a slab whose side lies a hair from where the round meets the block's face: the right solid
    // or a refusal that leaves the body as it was, never another solid
    for off in [-1e-4, -1e-7, 0.0, 1e-7, 1e-5, 1e-4] {
        let b = union(block(), slab(13.5 + off));
        let sharp = volume(&b);
        let e = edge_at(&b, upright);
        let made = blend(&b, Blend::Round, &[e], &[2.5], &[], Corners::Filled);
        let taken = if made.is_ok() {
            (1.0 - PI / 4.0) * 6.25 * 20.0
        } else {
            0.0
        };
        let got = volume(&b);
        assert!(
            (got - (sharp - taken)).abs() < 1e-6,
            "off {off}: {got}, {made:?}"
        );
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "off {off}");
    }
    // a plate with an opening over the middle of a block: all four uprights end so
    let plate = less(
        make_box([-5.0, -5.0, 20.0], [50.0, 40.0, 2.0]).unwrap(),
        make_box([2.0, -1.0, 19.0], [36.0, 32.0, 4.0]).unwrap(),
    );
    let b = union(make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap(), plate);
    let uprights = [
        [0.0, 0.0, 10.0],
        [40.0, 0.0, 10.0],
        [40.0, 30.0, 10.0],
        [0.0, 30.0, 10.0],
    ];
    round(&b, &uprights, 3.0);
    let want = 25_696.0 - 4.0 * (1.0 - PI / 4.0) * 9.0 * 20.0;
    let got = volume(&b);
    assert!((got - want).abs() < 1e-6, "four uprights: {got} vs {want}");
}

/// A strip with a notch in one of its long edges, that edge's upper piece and the whole other edge
/// rounded at one radius (tangency-labs/solidcraft#36568, found in review): the two do not run over
/// one length, so each gets its own round and they meet in a crease, as where all three pieces are
/// picked. Above the notch's middle the part is the one with all three rounded, below it the one
/// with the whole edge alone.
#[test]
fn a_notched_strip_s_edges_are_rounded_with_one_piece_left_out() {
    all_fixes();
    let part = || {
        let ring = [
            (1.0, 0.0),
            (20.0, 0.0),
            (20.0, 20.0),
            (0.0, 20.0),
            (0.0, 1.0),
        ];
        let notch = make_box([-1.0, 0.642, 11.1], [1.46, 5.734, 3.55]).unwrap();
        with_tool(prism(&ring, 20.0), notch, BooleanOp::Subtract)
    };
    let whole = [1.0, 0.0, 10.0];
    let (upper, lower) = ([0.0, 1.0, 17.0], [0.0, 1.0, 5.0]);
    let rounded = |picks: &[[f64; 3]]| {
        let b = part();
        let edges: Vec<usize> = picks.iter().map(|&p| edge_at(&b, p)).collect();
        let sizes = vec![3.55; edges.len()];
        blend(&b, Blend::Round, &edges, &sizes, &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{picks:?}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{picks:?}");
        b
    };
    let half = |b: Body, from: f64| {
        let slab = make_box([-5.0, -5.0, from], [40.0, 40.0, 30.0]).unwrap();
        let cut = with_tool(b, slab, BooleanOp::Intersect);
        cut.volume(1e-12).unwrap()
    };
    let got = rounded(&[whole, upper]).volume(1e-12).unwrap();
    let above = half(rounded(&[whole, upper, lower]), 12.875);
    let below = half(rounded(&[whole]), 12.875 - 30.0);
    let want = above + below;
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
}

/// SolidCraft #36046: a blend ending on the round wall of a notch shallower than itself follows
/// that wall past the notch's floor. A 47.5 x 17.5 x 17.5 bar, with and without a block joined
/// over its left end flush with its front, a notch of radius 5 about (40, 0) cut into its top,
/// and the front top edge blended up to the notch. The section of the blend at depth `y` behind
/// the front is `h(y)` high (`r - sqrt(y (2 r - y))` for a round, `r - y` for a chamfer) and runs
/// to the wall at `40 - sqrt(25 - y^2)`, however deep the notch: the blend takes off
/// `int_0^r h(y) (40 - sqrt(25 - y^2) - x0) dy`, by Simpson's rule in `t`, `y = r t^2`, where the
/// integrand is smooth. A notch deeper than the blend (4) leaves its floor clear of it.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_blend_ending_on_a_notch_s_round_wall_follows_it_below_the_notch_s_floor() {
    let taken = |r: f64, kind: Blend, x0: f64| {
        let f = |t: f64| {
            let y = r * t * t;
            let h = if kind == Blend::Round {
                r - r * t * (2.0 - t * t).sqrt()
            } else {
                r - y
            };
            h * (40.0 - (25.0 - y * y).sqrt() - x0) * 2.0 * r * t
        };
        let n = 2000;
        let step = 1.0 / f64::from(n);
        let inner: f64 = (1..n)
            .map(|i| f(f64::from(i) * step) * if i % 2 == 1 { 4.0 } else { 2.0 })
            .sum();
        (f(0.0) + inner + f(1.0)) * step / 3.0
    };
    all_fixes();
    for (joined, x0) in [(true, 20.0), (false, 0.0)] {
        for kind in [Blend::Round, Blend::Chamfer] {
            for (r, depth) in [(3.0, 4.0), (3.0, 2.5), (3.0, 1.0), (4.0, 2.5)] {
                let label = format!("{kind:?} {r}, notch {depth} deep, joined {joined}");
                let mut b = make_box([0.0; 3], [47.5, 17.5, 17.5]).unwrap();
                if joined {
                    let block = make_box([2.5, 0.0, 12.5], [17.5, 15.0, 17.5]).unwrap();
                    b = boolean::boolean(b, block, BooleanOp::Union)
                        .unwrap()
                        .unwrap();
                }
                let notch = make_cylinder([40.0, 0.0, 17.5 - depth], 5.0, 5.0).unwrap();
                let b = boolean::boolean(b, notch, BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
                let before = b.volume(1e-12).unwrap();
                let e = edge_at(&b, [27.5, 0.0, 17.5]);
                blend(&b, kind, &[e], &[r], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{label}: {e:?}"));
                let report = b.check(CheckLevel::All).unwrap();
                assert!(report.is_valid(), "{label}: {report}");
                let (got, want) = (before - b.volume(1e-12).unwrap(), taken(r, kind, x0));
                assert!(
                    (got - want).abs() < 1e-6 * want,
                    "{label}: took off {got}, not {want}"
                );
            }
        }
    }
}

/// Found in review of SolidCraft #39628: a blend ending on a conical notch shallower than itself
/// follows the cone past the notch's floor, whichever way the notch narrows. On one that narrows
/// downwards the wall was not continued below the floor: the blend ended flat, or ran on past the
/// notch. A bar with a notch about `(at, 0)` of radius `top` at its top, `taper` narrower per
/// length down. As on a round wall, but the cone's radius `a` at depth `u` is `top - taper u`, so
/// the blend takes off `int_0^r (at h(y) - int_0^h(y) sqrt(a(u)^2 - y^2) du) dy`. The inner
/// integral is `(F(top) - F(top - taper h)) / taper` with
/// `F(a) = (a sqrt(a^2 - y^2) - y^2 ln(a + sqrt(a^2 - y^2))) / 2`; the outer one is Simpson's in
/// `t`, `y = r t^2`.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_blend_ending_on_a_conical_notch_follows_it_below_the_notch_s_floor() {
    let taken = |r: f64, kind: Blend, at: f64, top: f64, taper: f64| {
        let f = |t: f64| {
            let y = r * t * t;
            let h = if kind == Blend::Round {
                r - r * t * (2.0 - t * t).sqrt()
            } else {
                r - y
            };
            let area = |a: f64| {
                let x = (a * a - y * y).sqrt();
                (a * x - y * y * (a + x).ln()) / 2.0
            };
            (at * h - (area(top) - area(top - taper * h)) / taper) * 2.0 * r * t
        };
        let n = 2000;
        let step = 1.0 / f64::from(n);
        let inner: f64 = (1..n)
            .map(|i| f(f64::from(i) * step) * if i % 2 == 1 { 4.0 } else { 2.0 })
            .sum();
        (f(0.0) + inner + f(1.0)) * step / 3.0
    };
    all_fixes();
    for kind in [Blend::Round, Blend::Chamfer] {
        for ([length, side], at, top, depth, taper, r) in [
            ([30.0, 10.0], 22.0, 4.285, 1.1, 0.394, 1.23),
            ([47.5, 17.5], 40.0, 5.0, 2.5, 0.1, 3.0),
            ([47.5, 17.5], 40.0, 5.0, 2.5, 0.394, 3.0),
            ([47.5, 17.5], 40.0, 5.0, 1.0, 0.394, 3.0),
            ([47.5, 17.5], 40.0, 5.0, 2.5, -0.394, 3.0),
        ] {
            let label = format!("{kind:?} {r}, notch {top} by {depth}, taper {taper}");
            // a millimetre of the tool stands above the top
            let notch = make_cone(
                [at, 0.0, side - depth],
                top - taper * depth,
                top + taper,
                depth + 1.0,
            )
            .unwrap();
            let bar = make_box([0.0; 3], [length, side, side]).unwrap();
            let b = boolean::boolean(bar, notch, BooleanOp::Subtract)
                .unwrap()
                .unwrap();
            let before = b.volume(1e-12).unwrap();
            let e = edge_at(&b, [at / 4.0, 0.0, side]);
            blend(&b, kind, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            let got = before - b.volume(1e-12).unwrap();
            let want = taken(r, kind, at, top, taper);
            assert!(
                (got - want).abs() < 1e-6 * want,
                "{label}: took off {got}, not {want}"
            );
        }
    }
}

/// SolidCraft #36046: beside a second notch narrower than the blend, the blend follows no wall and
/// ends flat at both notches, instead of running on past the narrow one along an edge nobody
/// picked. A 60 x 20 x 20 bar with a wide shallow notch of radius 6.65 about (12, 0) and a narrow
/// one about (48, 0), the front top edge between them blended at 5.44. The section of the blend,
/// `(1 - pi / 4) r^2` for a round and `r^2 / 2` for a chamfer, runs between the notches' openings
/// in the front, at `x = 18.65` and at 48 less the narrow notch's radius at the top. The narrow
/// notch is deeper or shallower than the blend, with a round or a conical wall.
#[test]
fn a_blend_beside_a_notch_narrower_than_itself_does_not_run_on_past_it() {
    all_fixes();
    let r = 5.44;
    for (kind, section) in [
        (Blend::Round, (1.0 - std::f64::consts::FRAC_PI_4) * r * r),
        (Blend::Chamfer, r * r / 2.0),
    ] {
        for (radius, depth, taper) in [
            (3.53, 5.49, 0.0),
            (2.0, 8.0, 0.0),
            (3.53, 4.0, 0.0),
            (3.53, 4.0, 1.0),
            (2.0, 5.49, 1.0),
        ] {
            let label = format!("{kind:?}, narrow notch {radius} by {depth}, taper {taper}");
            let height = depth + 5.0;
            let wide = make_cylinder([12.0, 0.0, 17.39], 6.65, 7.61).unwrap();
            let at = [48.0, 0.0, 20.0 - depth];
            let narrow = if taper > 0.0 {
                make_cone(at, radius, radius + taper, height).unwrap()
            } else {
                make_cylinder(at, radius, height).unwrap()
            };
            let mut b = make_box([0.0; 3], [60.0, 20.0, 20.0]).unwrap();
            for notch in [wide, narrow] {
                b = boolean::boolean(b, notch, BooleanOp::Subtract)
                    .unwrap()
                    .unwrap();
            }
            let before = b.volume(1e-12).unwrap();
            let e = edge_at(&b, [30.0, 0.0, 20.0]);
            blend(&b, kind, &[e], &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{label}: {e:?}"));
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label}: {report}");
            let got = before - b.volume(1e-12).unwrap();
            let want = section * (48.0 - radius - taper * depth / height - 18.65);
            assert!(
                (got - want).abs() < 1e-6 * want,
                "{label}: took off {got}, not {want}"
            );
        }
    }
}

/// What a blend of size `s` of an upright right-angled edge takes off for each unit of slope of
/// the end past a fold square to one of the walls, `c` from the blend's foot on that wall: beyond
/// the fold (towards the edge) and before it. The depth it takes at `u` from the foot is `u` for a
/// chamfer and `s - sqrt(s^2 - u^2)` for a round; the first is the integral of the depth times
/// `u - c` from `c` to `s`, the second that of the depth times `c - u` from 0 to `c`.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn taken_past_fold(s: f64, c: f64, chamfer: bool) -> [f64; 2] {
    use std::f64::consts::PI;
    // the depth's integral and that of the depth times u, over the whole width
    let (area, moment) = if chamfer {
        (s * s / 2.0, s * s * s / 3.0)
    } else {
        (s * s * (1.0 - PI / 4.0), s * s * s / 6.0)
    };
    let beyond = if chamfer {
        s * s * s / 3.0 - c * s * s / 2.0 + c * c * c / 6.0
    } else {
        let at_fold = det::sqrt(s * s - c * c);
        s * (s - c) * (s - c) / 2.0 - at_fold * at_fold * at_fold / 3.0
            + c * (PI * s * s / 4.0 - c * at_fold / 2.0 - s * s / 2.0 * det::asin(c / s))
    };
    [beyond, beyond + c * area - moment]
}

/// An upright edge's blend whose end folds under it, square to one wall
/// (tangency-labs/solidcraft#39951): past a valley the end face continued lies in the body, and the
/// blend stopped there left the material between it and the face beyond. It ends on both faces, as
/// it does past a ridge: at one end or at both, on an edge shorter than the face beyond rises under
/// the blend, and however steep that face is.
#[test]
fn an_upright_edge_s_blend_ends_on_both_faces_of_a_fold_under_it() {
    use std::f64::consts::PI;
    all_fixes();
    // the slopes away from the fold: towards the wall's far end, and towards the edge
    let slopes = [
        (0.0, 0.5),
        (1.0, 0.0),
        (1.0, 0.5),
        (0.5, -0.2),
        (3.0, -0.2),
        (6.0, 0.0),
        (20.0, 0.0),
        (0.5, 0.0),
        (-0.5, 0.0),
        (0.3, -0.5),
    ];
    for (kind, s) in [
        (Blend::Round, 5.0),
        (Blend::Round, 10.0),
        (Blend::Chamfer, 5.0),
    ] {
        for (left, right) in slopes {
            for (half, both) in [(30.0, false), (30.0, true), (1.5, false), (1.5, true)] {
                if left < 0.0 && half < 30.0 {
                    continue; // no wall is left at its far end
                }
                let what =
                    format!("{kind:?} {s}, slopes {left} and {right}, half {half}, both {both}");
                let fold = 38.0;
                let (far, near) = (left * fold, right * (40.0 - fold));
                let mut side = vec![(40.0, half + near), (fold, half), (0.0, half + far)];
                if both {
                    side.extend([(0.0, -half - far), (fold, -half), (40.0, -half - near)]);
                } else {
                    side.extend([(0.0, -half), (40.0, -half)]);
                }
                let xz = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
                let b = prism_in(xz, &side, -40.0, 40.0);
                let ends = if both { 2.0 } else { 1.0 };
                let whole = 40.0 * (80.0 * half + ends * (far * fold + near * (40.0 - fold)) / 2.0);
                let within = 1e-5_f64.max(1e-9 * whole);
                let near_enough = |got: f64, want: f64| (got - want).abs() < within;
                assert!(near_enough(volume(&b), whole), "{what}: the part");
                let edge = edge_at(&b, [40.0, 0.0, 0.0]);
                blend(&b, kind, &[edge], &[s], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
                let chamfer = kind == Blend::Chamfer;
                let [beyond, before] = taken_past_fold(s, fold - 40.0 + s, chamfer);
                let area = if chamfer { 0.5 } else { 1.0 - PI / 4.0 } * s * s;
                let want = whole - 2.0 * half * area - ends * (right * beyond + left * before);
                let got = volume(&b);
                assert!(near_enough(got, want), "{what}: {got} vs {want}");
            }
        }
    }
}

/// The fold across the corner, so that both contact lines pass it and the face at the corner goes
/// whole with the chamfer. With `t` the distances from the two walls added up, the chamfer of 5
/// takes `t dt` between `t` and `t + dt`, up to `t = 5`, and the top is flat up to `t = m` and rises
/// by `slope` for each unit of `t` past it.
#[test]
fn an_upright_edge_s_chamfer_takes_a_corner_face_smaller_than_itself() {
    all_fixes();
    for (slope, m) in [(0.4, 2.0), (-0.3, 2.0), (0.4, 4.0)] {
        // across the corner of the block at (40, 0), `t` = u sqrt(2)
        let h = det::sqrt(0.5);
        let across = [[40.0, 0.0, 0.0], [-h, h, 0.0], [0.0, 0.0, 1.0]];
        let far = 60.0;
        let top = 30.0 + slope * (far / h - m);
        let roof = [
            (-1.0, -1.0),
            (far, -1.0),
            (far, top),
            (m * h, 30.0),
            (-1.0, 30.0),
        ];
        let block = make_box([0.0; 3], [40.0, 40.0, 100.0]).unwrap();
        let tool = prism_in(across, &roof, -60.0, 120.0);
        let b = with_tool(block, tool, BooleanOp::Intersect);
        let whole = volume(&b);
        let edge = edge_at(&b, [40.0, 0.0, 15.0]);
        blend(&b, Blend::Chamfer, &[edge], &[5.0], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("slope {slope} from {m}: {e:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "slope {slope} from {m}"
        );
        let want = 12.5 * 30.0 + slope * (125.0 / 3.0 - m * 12.5 + m * m * m / 6.0);
        let got = whole - volume(&b);
        assert!(
            (got - want).abs() < 1e-5,
            "slope {slope} from {m}: {got} vs {want}"
        );
    }
}

/// A step in the top 2 from the corner. Upright, it is a wall that stands on the blended edge's
/// end: the round stops at the top it stands on, under it. With a draft, here of 3 degrees, the
/// edge's direction leaves the body through it, and it is a steep part of the end as any other:
/// the round runs up it, to the flat on its top 1.5 further in.
#[test]
fn an_upright_edge_s_round_stops_under_an_upright_step_and_runs_up_a_drafted_one() {
    use std::f64::consts::PI;
    all_fixes();
    for lean in [0.0, 1.5] {
        let side = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 30.0),
            (38.0, 30.0),
            (38.0 - lean, 60.0),
            (0.0, 60.0),
        ];
        let xz = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
        let b = prism_in(xz, &side, -40.0, 40.0);
        let whole = volume(&b);
        let edge = edge_at(&b, [40.0, 0.0, 15.0]);
        blend(&b, Blend::Round, &[edge], &[5.0], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("lean {lean}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "lean {lean}");
        // the slope of 20 up from the fold at 38, less the same from 36.5, where it ends
        let step = if lean > 0.0 {
            20.0 * (taken_past_fold(5.0, 3.0, false)[1] - taken_past_fold(5.0, 1.5, false)[1])
        } else {
            0.0
        };
        let want = whole - 25.0 * (1.0 - PI / 4.0) * 30.0 - step;
        let got = volume(&b);
        assert!((got - want).abs() < 1e-5, "lean {lean}: {got} vs {want}");
    }
}

/// The top flat for 2 from the corner and then rising on a round of 20 that runs on smoothly from
/// it: the chamfer of 5 ends on both. At `t` past the flat it takes `3 - t` for each unit of width,
/// and the top there is `20 - sqrt(400 - t^2)` higher.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn an_upright_edge_s_chamfer_runs_up_a_round_rise_beside_the_corner() {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    all_fixes();
    let h = det::sqrt(0.5);
    let end = [38.0 - 20.0 * h, 0.0, 50.0 - 20.0 * h];
    let points = [
        end,
        [0.0, 0.0, end[2]],
        [0.0, 0.0, 0.0],
        [40.0, 0.0, 0.0],
        [40.0, 0.0, 30.0],
        [38.0, 0.0, 30.0],
    ];
    let mut side = vec![Curve::Arc {
        center: [38.0, 0.0, 50.0],
        axis: [0.0, 1.0, 0.0],
        reference: [0.0, 0.0, -1.0],
        radius: 20.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_4,
    }];
    side.extend(points.windows(2).map(|p| Curve::Line {
        start: p[0],
        end: p[1],
    }));
    let y = [0.0, 1.0, 0.0];
    let b = extrude(&side, y, 40.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let whole = volume(&b);
    let edge = edge_at(&b, [40.0, 0.0, 15.0]);
    blend(&b, Blend::Chamfer, &[edge], &[5.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    // the integrals of sqrt(400 - t^2) and of t times it, from 0 to 3
    let root = det::sqrt(391.0);
    let arc = (3.0 * root + 400.0 * det::asin(0.15)) / 2.0;
    let moment = (8000.0 - 391.0 * root) / 3.0;
    let want = 12.5 * 30.0 + (20.0 * 4.5 - 3.0 * arc + moment);
    let got = whole - volume(&b);
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
}

/// The corner face of the last test rising from the edge to a ridge across the corner, inside the
/// chamfer: the ridge goes with the chamfer, and it is higher than the edge and than the chamfer's
/// sides. With `t` as there, the top rises by `up` for each unit up to `t = m` and by `past` after.
/// The edge upright, and the whole turned, where the way out along the edge is no axis.
#[test]
fn a_corner_face_s_ridge_higher_than_the_edge_goes_with_the_chamfer() {
    all_fixes();
    let h = det::sqrt(0.5);
    // across the corner at the z axis, 60 before it
    let across = [[-60.0 * h, 60.0 * h, 0.0], [h, h, 0.0], [0.0, 0.0, 1.0]];
    for (up, past, m) in [(0.4, -0.3, 2.0), (1.5, -1.5, 3.0)] {
        let far = 80.0;
        let roof = [
            (-2.0, 30.0 - 2.0 * up / h),
            (m * h, 30.0 + up * m),
            (far * h, 30.0 + up * m + past * (far - m)),
            (far * h, 200.0),
            (-2.0, 200.0),
        ];
        let block = make_box([0.0; 3], [40.0, 40.0, 100.0]).unwrap();
        let b = with_tool(
            block,
            prism_in(across, &roof, 0.0, 130.0),
            BooleanOp::Subtract,
        );
        for axis in [[0.0, 0.0, 1.0], [0.48, 0.6, 0.64]] {
            let what = format!("{up} up to {m}, the edge along {axis:?}");
            let b = placed(b.copy().unwrap(), [0.0; 3], axis);
            let whole = volume(&b);
            let edge = edge_at(&b, axis.map(|a| 15.0 * a));
            blend(&b, Blend::Chamfer, &[edge], &[5.0], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let want = 12.5 * 30.0 + up * 125.0 / 3.0
                - (up - past) * (125.0 / 3.0 - m * 12.5 + m * m * m / 6.0);
            let got = whole - volume(&b);
            assert!((got - want).abs() < 1e-5, "{what}: {got} vs {want}");
        }
    }
}

/// The chamfer of 5 on one of the two straight edges a leaning cut leaves on a cylinder
/// (tangency-labs/solidcraft#42168). On the edge beside the cylinder's seam the retry with one
/// offset traced a band whose side on the flat turns back to the foot below the top: the trim took
/// off all of the body over it, 1366 of 1782 mm3, without a word. That band is refused; the same
/// chamfer on the other edge builds.
#[test]
fn a_chamfer_whose_band_never_comes_to_its_end_does_not_take_the_end_off() {
    all_fixes();
    let yz = [[0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    // the radius, the height, how far the flat leans in at the top, the chamfer, and what is left
    // with either edge chamfered
    for (r, height, lean, size, want) in [
        (10.0, 14.0, 3.0, 5.0, 1_657.675_096),
        (20.0, 30.0, 6.0, 10.0, 14_213.693_316),
    ] {
        // the flat from the axis at the foot, a height more at each end
        let cut = [
            (-lean, -height),
            (2.0 * lean, 2.0 * height),
            (-2.0 * r, 2.0 * height),
            (-2.0 * r, -height),
        ];
        let part = with_tool(
            seamed_cylinder(r, 0.0, 1.0, height, 0.6131),
            prism_in(yz, &cut, -2.0 * r, 4.0 * r),
            BooleanOp::Subtract,
        );
        let x = det::sqrt(r * r - lean * lean / 4.0);
        for (x, by_seam) in [(x, true), (-x, false)] {
            let what = format!("radius {r}, the edge at x = {x}");
            let b = part.copy().unwrap();
            let whole = volume(&b);
            let edge = edge_at(&b, [x, lean / 2.0, height / 2.0]);
            let made = blend(&b, Blend::Chamfer, &[edge], &[size], &[], Corners::Filled);
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            // refused, or built as on the other edge: never the piece under the band alone
            let want = match made {
                Ok(_) => want,
                Err(Error::TooLarge { .. }) if by_seam => whole,
                Err(e) if by_seam && format!("{e:?}").contains("beyond its sheet") => whole,
                Err(e) => panic!("{what}: {e:?}"),
            };
            let got = volume(&b);
            assert!((got / want - 1.0).abs() < 1e-7, "{what}: {got} vs {want}");
        }
    }
}

/// The same where the band goes round so much of the cylinder that its box holds the end it never
/// comes to (tangency-labs/solidcraft#39951). On the edge at +x, at the cylinder's seam, the retry
/// with one offset traced a band from the top round to the top again: the trim took the foot off
/// with most of the part, 158,908 of 263,448 mm3 for the chamfer. That band is refused, with the
/// kernel's own choices and with every fix on (which refuse the chamfer sooner).
///
/// What may come off, by sections square to the edge. The chamfer takes the triangle of its two
/// sides s at the angle there, 7,670 summed over the edge's 73.08, and the cylinder's bulge past
/// the side on it, s^3 / (12 r) or 8.5 a section, 620 in all: together less than the s^2 / 2 of
/// each section, 9,076, that is allowed. For the rounds the cylinder's section is taken as the circle of
/// its curvature there, of the radius rho = r / (1 - d^2) for an edge that leans d along the axis
/// across itself: the four-sided figure of the edge, the ball's foot on the flat, its centre and
/// its foot on the circle, with the circle's segment and without the ball's sector. Its sum over
/// 2,000 slices is 2,496 for 13.73 and 3,686 for 15.26, near but not exact; a tenth more is
/// allowed. The round of 8.57 fits nowhere at the foot (no ball inside the cylinder touches it
/// and the flat beside the edge there).
#[test]
fn a_blend_whose_band_goes_round_the_part_does_not_take_the_end_off_it_never_comes_to() {
    // the radius, the height, the flat's y at the foot and at the top, the size, the most it takes
    for (r, height, foot, top, kind, size, most) in [
        (
            38.4270,
            69.6298,
            -11.1720,
            -29.3432,
            Blend::Chamfer,
            15.7600,
            9_076.0,
        ),
        (
            25.6883,
            17.5253,
            9.3395,
            -4.7532,
            Blend::Round,
            13.7343,
            2_746.0,
        ),
        (
            25.6883,
            17.5253,
            9.3395,
            -4.7532,
            Blend::Round,
            15.2603,
            4_055.0,
        ),
        (15.8819, 14.3993, 7.0674, -0.5755, Blend::Round, 8.5742, 0.0),
    ] {
        // the flat a height more at each end; what lies before it goes
        let cut = [
            [2.0 * foot - top, -height],
            [2.0 * top - foot, 2.0 * height],
            [-9.0 * (r + height), 2.0 * height],
            [-9.0 * (r + height), -height],
        ];
        let sides: Vec<sweep::Curve> = (0..4)
            .map(|i| {
                let [start, end] = [cut[i], cut[(i + 1) % 4]].map(|[y, z]| [-2.0 * r, y, z]);
                sweep::Curve::Line { start, end }
            })
            .collect();
        let middle = f64::midpoint(foot, top);
        let x = det::sqrt(r * r - middle * middle);
        for (x, fixed) in [(x, false), (-x, false), (x, true), (-x, true)] {
            if fixed {
                all_fixes();
            } else {
                session::set_thread_fixes([]).unwrap();
            }
            let what = format!("radius {r}, {kind:?} {size}, the edge at x = {x}, fixed {fixed}");
            let corner = sweep::DraftCorner::default();
            let tool = sweep::extrude(&sides, [1.0, 0.0, 0.0], 4.0 * r, 0.0, corner, true);
            let b = with_tool(
                make_cylinder([0.0; 3], r, height).unwrap(),
                tool.unwrap(),
                BooleanOp::Subtract,
            );
            let whole = volume(&b);
            let edge = edge_at(&b, [x, middle, height / 2.0]);
            let made = blend(&b, kind, &[edge], &[size], &[], Corners::Filled);
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let off = whole - volume(&b);
            if let Err(e) = &made {
                assert!(off.abs() < 1e-9 * whole, "{what}: refused, {off} off");
                let known = matches!(e, Error::TooLarge { .. } | Error::ContinuesInto { .. })
                    || format!("{e:?}").contains("beyond its sheet");
                assert!(known, "{what}: {e:?}");
                // the chamfer on the edge away from the seam builds
                let builds = x < 0.0 && !fixed && kind == Blend::Chamfer;
                assert!(!builds, "{what}: {e:?}");
            } else {
                assert!(off > 0.0 && off <= most, "{what}: {off} came off");
            }
        }
    }
}

/// An end face that folds to a ridge inside the blend, across the corner between the blended
/// edge's faces, beside a varying round and beside a curved edge. Past the ridge the end's faces
/// lie deeper in the body, where the round is wider and the edge has moved sideways: the blend's
/// section at the edge's end does not hold them, and they are its own.
///
/// The parts, `w` the depth from the edge square to the fold: a half disc of the radius r, 20 high,
/// the end at y = 0 up to `w0` and rising to `y1` at `w1`, its rim chamfered by s (what is left of
/// a level is the disc of the radius r - s - z there); and a block's upright edge, the top falling
/// from 0 at `w0` to -16 at `w1`, rounded by 2 at the end and 10 more over its length of 50 (the
/// ball's hull is the cone round the line of its centres). The volumes are those bodies'
/// integrals, evaluated apart from the kernel.
#[test]
#[allow(clippy::disallowed_methods)] // places the test's own picks, not ops geometry
fn a_varying_round_and_a_curved_edge_s_chamfer_end_past_a_ridge_inside_them() {
    let h = det::sqrt(0.5);
    for (r, s, w0, w1, y1, want) in [
        (20.0, 3.0, 1.0, 3.4, 5.0, 8_385.369_496),
        (20.0, 2.0, 0.8, 2.55, 5.0, 8_507.192_374),
        (12.0, 2.0, 0.8, 2.4, 4.0, 2_585.211_516),
    ] {
        for fixed in [false, true] {
            if fixed {
                all_fixes();
            } else {
                session::set_thread_fixes([]).unwrap();
            }
            let what = format!("radius {r}, chamfer {s}, fixed {fixed}");
            // what goes: y < 0 to w0 h, then under the slope to y1 at w1 h
            let across = [[r, 0.0, 0.0], [-h, 0.0, -h], [0.0, 1.0, 0.0]];
            let cut = [
                (-90.0, -90.0),
                (90.0, -90.0),
                (90.0, y1),
                (w1 * h, y1),
                (w0 * h, 0.0),
                (-90.0, 0.0),
            ];
            let b = with_tool(
                make_cylinder([0.0, 0.0, -20.0], r, 20.0).unwrap(),
                prism_in(across, &cut, -200.0, 400.0),
                BooleanOp::Subtract,
            );
            let rim = edge_at(&b, [r * det::cos(1.2), r * det::sin(1.2), 0.0]);
            blend(&b, Blend::Chamfer, &[rim], &[s], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let got = volume(&b);
            assert!((got - want).abs() < 1e-3, "{what}: {got} vs {want}");
        }
    }
    let block = prism(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)], 50.0);
    // what goes: over 0 to w0 h, then over the slope to -16 at w1 h; the block's top at 50
    let across = [[0.0, 0.0, 50.0], [h, h, 0.0], [0.0, 0.0, 1.0]];
    let cut = [
        (-90.0, 0.0),
        (0.5 * h, 0.0),
        (2.34 * h, -16.0),
        (90.0, -16.0),
        (90.0, 5.0),
        (-90.0, 5.0),
    ];
    let b = with_tool(
        block,
        prism_in(across, &cut, -200.0, 400.0),
        BooleanOp::Subtract,
    );
    all_fixes();
    let edge = edge_at(&b, [0.0, 0.0, 25.0]);
    let end = vertex_at(&b, [0.0, 0.0, 50.0]);
    fillet_variable(&b, edge, end, 1, &[0.0, 0.0, 1.0, 1.0], &[2.0, 12.0]).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (got, want) = (volume(&b), 53_839.579_278);
    assert!((got - want).abs() < 1e-3, "varying: {got} vs {want}");
}

/// Blends whose section grows on past their end, up to the far side of a fold there: varying rounds,
/// the first three gaining more than they climb, so that their lines on the faces lean over 45
/// degrees, and a chamfer on a small disc's rim beside a slope of 45 degrees. Each part is made in both orders, the fold cut
/// before the blend and after it, where the blend has no fold to come to. Some of these were
/// refused, and the others left a ledge under the fold.
#[test]
#[allow(clippy::disallowed_methods)] // places the test's own picks, not ops geometry
fn a_blend_that_grows_past_its_end_takes_as_much_as_before_the_fold_is_cut() {
    all_fixes();
    let h = det::sqrt(0.5);
    let both_orders = |what: &str,
                       whole: &dyn Fn() -> Body,
                       tool: &dyn Fn() -> Body,
                       blended: &dyn Fn(&Body, bool)| {
        let fold = |b| with_tool(b, tool(), BooleanOp::Subtract);
        let first = fold(whole());
        blended(&first, true);
        let last = whole();
        blended(&last, false);
        let last = fold(last);
        for b in [&first, &last] {
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
        }
        let (got, want) = (volume(&first), volume(&last));
        assert!((got - want).abs() < 1e-5, "{what}: {got} vs {want}");
    };
    // the round's radii at the foot and at z = 10, where the edge ends; the fold's distance from
    // the edge and the slope past it, up to the top at 14
    for (r0, r1, w, slope) in [
        (2.0, 14.0, 1.0, 0.5),
        (2.0, 14.0, 6.0, 1.0),
        (2.0, 14.0, 6.0, 3.0),
        (2.0, 9.0, 3.0, 1.0),
        (2.0, 6.0, 1.0, 1.0),
    ] {
        let what = format!("round {r0} to {r1}, fold {w}, slope {slope}");
        let across = [[0.0, 0.0, 10.0], [h, h, 0.0], [0.0, 0.0, 1.0]];
        let cut = [
            (-90.0, 0.0),
            (w, 0.0),
            (w + 4.0 / slope, 4.0),
            (90.0, 4.0),
            (90.0, 9.0),
            (-90.0, 9.0),
        ];
        both_orders(
            &what,
            &|| prism(&[(0.0, 0.0), (40.0, 0.0), (40.0, 40.0), (0.0, 40.0)], 14.0),
            &|| prism_in(across, &cut, -200.0, 400.0),
            &|b, folded| {
                let top = if folded { 10.0 } else { 14.0 };
                let edge = edge_at(b, [0.0, 0.0, 5.0]);
                let foot = vertex_at(b, [0.0, 0.0, 0.0]);
                let radii = [r0, r0 + (r1 - r0) / 10.0 * top];
                fillet_variable(b, edge, foot, 1, &[0.0, 0.0, 1.0, 1.0], &radii)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            },
        );
    }
    // the chamfer on the disc of the radius 5; the fold's distance and what rises past it
    let r = 5.0;
    for (s, w, y) in [
        (2.0, 0.5, 4.0),
        (2.0, 0.5, 3.0),
        (1.0, 0.3, 3.0),
        (2.5, 0.8, 3.5),
    ] {
        let what = format!("chamfer {s}, fold {w}, rise {y}");
        let across = [[r, 0.0, 0.0], [-h, 0.0, -h], [0.0, 1.0, 0.0]];
        let cut = [
            (-90.0, -90.0),
            (90.0, -90.0),
            (90.0, y),
            (w + y, y),
            (w, 0.0),
            (-90.0, 0.0),
        ];
        both_orders(
            &what,
            &|| make_cylinder([0.0, 0.0, -20.0], r, 20.0).unwrap(),
            &|| prism_in(across, &cut, -200.0, 400.0),
            &|b, _| {
                let rim = edge_at(b, [r * det::cos(1.2), r * det::sin(1.2), 0.0]);
                blend(b, Blend::Chamfer, &[rim], &[s], &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            },
        );
    }
}

/// A separate ring round the part is no hollow in it: a blend that ends under a fold takes as much
/// off with it as without. (What it takes without is worked out in
/// [`an_upright_edge_s_blend_ends_on_both_faces_of_a_fold_under_it`].)
#[test]
fn a_ring_round_the_part_does_not_stop_a_blend_under_a_fold() {
    all_fixes();
    let side = [
        (40.0, 31.0),
        (38.0, 30.0),
        (0.0, 68.0),
        (0.0, -30.0),
        (40.0, -30.0),
    ];
    let xz = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    for kind in [Blend::Round, Blend::Chamfer] {
        let taken = |ring: bool| {
            let mut b = prism_in(xz, &side, -40.0, 40.0);
            if ring {
                let hole = make_cylinder([0.0, 0.0, -90.0], 70.0, 200.0).unwrap();
                let disc = make_cylinder([0.0, 0.0, -80.0], 80.0, 180.0).unwrap();
                b = with_tool(
                    with_tool(disc, hole, BooleanOp::Subtract),
                    b,
                    BooleanOp::Union,
                );
            }
            let whole = volume(&b);
            let edge = edge_at(&b, [40.0, 0.0, 0.0]);
            blend(&b, kind, &[edge], &[5.0], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{kind:?}, ring {ring}: {e:?}"));
            assert!(
                b.check(CheckLevel::All).unwrap().is_valid(),
                "{kind:?}, ring {ring}"
            );
            whole - volume(&b)
        };
        let (with, without) = (taken(true), taken(false));
        assert!(
            (with - without).abs() < 1e-5,
            "{kind:?}: {with} vs {without}"
        );
    }
}

/// `b` turned by `turn` about the unit axis (2, 3, 6) / 7 through the origin.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn turned(b: &Body, turn: f64) {
    let [x, y, z] = [2.0 / 7.0, 3.0 / 7.0, 6.0 / 7.0];
    let (s, c) = (det::sin(turn), det::cos(turn));
    let d = 1.0 - c;
    if turn != 0.0 {
        b.transform(&[
            [c + x * x * d, x * y * d - z * s, x * z * d + y * s, 0.0],
            [y * x * d + z * s, c + y * y * d, y * z * d - x * s, 0.0],
            [z * x * d - y * s, z * y * d + x * s, c + z * z * d, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
    }
}

/// A block and an arm that leaves its side `lean` short of square, their tops level at 6: the
/// arm's top rises by `slope` from `bend` along its side off the inner corner between them, and
/// with `both` its underside falls alike. Turned by `turn` about an axis through the origin; the
/// corner's upright edge as an index.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn arm_that_rises(bend: f64, slope: f64, lean: f64, both: bool, turn: f64) -> (Body, usize) {
    let block = make_box([-10.0, 0.0, -40.0], [10.0, 6.0, 80.0]).unwrap();
    let (run, rise) = (12.0, 12.0 * slope);
    let fall = if both { -rise } else { 0.0 };
    let mut outline = vec![(-3.0, 0.0), (bend, 0.0), (bend + run, fall)];
    if !both {
        outline.remove(1);
    }
    outline.extend([(bend + run, 6.0 + rise), (bend, 6.0), (-3.0, 6.0)]);
    let arm = prism(&outline, 6.0);
    // about the height's axis, the arm's side through the corner's edge as before
    let (s, c) = (det::sin(lean), det::cos(lean));
    arm.transform(&[
        [c, 0.0, -s, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [s, 0.0, c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let b = boolean::boolean(block, arm, BooleanOp::Union)
        .unwrap()
        .unwrap();
    // the edges keep their order as the body is turned
    let e = edge_at(&b, [0.0, 3.0, 0.0]);
    turned(&b, turn);
    (b, e)
}

/// The arm's top rises within the width of the round or chamfer of the inner corner's edge
/// (#41953): the fill runs on up to it. With `phi` the open angle between the two walls the
/// contact lies `l` along the arm's side from the corner, `l = r / tan(phi / 2)` for a round `r`
/// and `r` for a chamfer. At `x` along that side past the bend the fill reaches
/// `r - sqrt(r^2 - (l - x)^2)` out square to it, or `(l - x) sin(phi) / (1 - cos(phi))` for a
/// chamfer, and up to `6 + slope (x - bend)`. So over the level part, `6` times the section
/// (`r l - r^2 (pi - phi) / 2`, or `r^2 sin(phi) / 2`), it adds that reach times
/// `slope (x - bend)` integrated from the bend to `l`: by Simpson's rule in
/// `x = bend + (l - bend) (1 - t^2)`. It adds
/// one face and no other: it ended on the level top carried on, with a ledge beside the slope.
#[allow(clippy::disallowed_methods)] // the expected volume, not ops geometry
#[test]
fn a_blend_of_an_inner_corner_runs_up_a_top_that_rises_within_it() {
    all_fixes();
    let mut wrong = Vec::new();
    for kind in [Blend::Round, Blend::Chamfer] {
        for (bend, slope, r, lean, both, turn) in [
            (6.0, 1.0, 5.0, 0.0, false, 0.0),
            (3.0, 1.0, 5.0, 0.0, false, 0.0),
            (3.0, 1.0, 5.0, 0.0, true, 1.0),
            (3.0, 0.02, 5.0, 0.0, false, 0.0),
            (3.0, 0.3, 5.0, 0.4, false, 0.0),
            (3.0, 0.3, 5.0, -0.4, false, 0.0),
            (3.0, 0.3, 5.0, -0.4, true, 0.7),
            (3.0, 6.0, 5.0, 0.0, false, 0.0),
            (1.0, 0.5, 5.0, 0.0, false, 0.0),
            (0.2, 0.5, 5.0, 0.0, false, 0.0),
            (4.9, 1.0, 5.0, 0.0, false, 0.0),
            (0.5, 1.0, 1.0, 0.0, false, 0.7),
        ] {
            let phi = std::f64::consts::FRAC_PI_2 - lean;
            let (sin, cos) = (det::sin(phi), det::cos(phi));
            let round = kind == Blend::Round;
            let l = if round { r * sin / (1.0 - cos) } else { r };
            let depth = |x: f64| {
                if round {
                    r - (r * r - (l - x) * (l - x)).max(0.0).sqrt()
                } else {
                    (l - x) * sin / (1.0 - cos)
                }
            };
            let level = if round {
                r * l - r * r * (std::f64::consts::PI - phi) / 2.0
            } else {
                r * r * sin / 2.0
            };
            let wide = l - bend;
            let mut more = 0.0;
            if wide > 0.0 {
                let n = 2000;
                for i in 0..=n {
                    let t = f64::from(i) / f64::from(n);
                    let up = wide * (1.0 - t * t);
                    let f = depth(bend + up) * slope * up * 2.0 * wide * t;
                    let weight = match i {
                        0 => 1.0,
                        i if i == n => 1.0,
                        i if i % 2 == 1 => 4.0,
                        _ => 2.0,
                    };
                    more += weight * f / (3.0 * f64::from(n));
                }
            }
            let want = 6.0 * level + if both { 2.0 * more } else { more };
            let (b, e) = arm_that_rises(bend, slope, lean, both, turn);
            let faces = b.to_record().unwrap().0.faces.len();
            let before = b.volume(1e-11).unwrap();
            let case = format!(
                "{kind:?} {r}, bend {bend}, slope {slope}, lean {lean}, both {both}, turned {turn}"
            );
            if let Err(e) = blend(&b, kind, &[e], &[r], &[], Corners::Filled) {
                wrong.push(format!("{case}: refused, {e:?}"));
                continue;
            }
            let report = b.check(CheckLevel::All).unwrap();
            let added = b.volume(1e-11).unwrap() - before;
            let now = b.to_record().unwrap().0.faces.len();
            if !report.is_valid() || (added - want).abs() > 1e-6 || now != faces + 1 {
                wrong.push(format!(
                    "{case}: {added}, expected {want}, {now} faces from {faces}, valid {}",
                    report.is_valid()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Both upright inner corners of an arm that rises, picked together (#41953): each fill runs up
/// the slope, however the part is turned and also where the arm is narrower than the round. The
/// arm is 6 wide; what one corner gets is what it gets alone.
#[test]
fn blends_of_both_inner_corners_of_an_arm_run_up_its_rising_top() {
    all_fixes();
    for (kind, turn) in [
        (Blend::Round, 0.0),
        (Blend::Round, std::f64::consts::FRAC_PI_4),
        (Blend::Chamfer, 1.0),
    ] {
        let added = |both: bool| {
            let (b, _) = arm_that_rises(3.0, 1.0, 0.0, false, 0.0);
            let mut edges = vec![edge_at(&b, [0.0, 3.0, 0.0])];
            if both {
                edges.push(edge_at(&b, [0.0, 3.0, 6.0]));
            }
            turned(&b, turn);
            let before = b.volume(1e-11).unwrap();
            blend(&b, kind, &edges, &[5.0], &[], Corners::Filled).unwrap();
            let report = b.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{kind:?} turned {turn}: {report}");
            b.volume(1e-11).unwrap() - before
        };
        let (one, two) = (added(false), added(true));
        assert!(
            (two - 2.0 * one).abs() < 1e-6,
            "{kind:?} turned {turn}: {two}, one alone {one}"
        );
    }
}

/// A hole through the arm's side under the slope, within the round's width (#41953): the fill
/// would close it, so the round ends on the level top as before.
#[test]
fn a_round_of_an_inner_corner_stays_level_where_a_hole_opens_under_the_slope() {
    all_fixes();
    let (b, _) = arm_that_rises(3.0, 1.0, 0.0, false, 0.0);
    let hole = make_cylinder([4.3, 6.6, -1.0], 0.25, 10.0).unwrap();
    let b = boolean::boolean(b, hole, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = b.volume(1e-11).unwrap();
    let e = edge_at(&b, [0.0, 3.0, 0.0]);
    blend(&b, Blend::Round, &[e], &[5.0], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let (added, want) = (
        b.volume(1e-11).unwrap() - before,
        150.0 * (1.0 - std::f64::consts::FRAC_PI_4),
    );
    assert!((added - want).abs() < 1e-6, "{added}, expected {want}");
}

/// A block 40 x 20 x 25 whose side at x = 0 is 4 wide and runs on, 2 back over 16, to the far side
/// y = 20. Below z = 20 both of these faces lean in by 1 in 10, so its edge at the front leans too.
#[allow(clippy::disallowed_methods)] // places a test part, not ops geometry
fn block_with_a_narrow_side_over_a_leaning_one() -> Body {
    use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
    let outline = [
        (0.0, 0.0),
        (40.0, 0.0),
        (40.0, 20.0),
        (2.0, 20.0),
        (0.0, 4.0),
    ];
    let mut b = prism(&outline, 25.0);
    // what lies outside the leaning faces, past the block's bottom, front and far side
    let wedge = |y: f64, along: [f64; 3], length: f64| {
        let corners = [
            [0.0, y, 20.0],
            [2.2, y, -2.0],
            [-3.0, y, -2.0],
            [-3.0, y, 20.0],
        ];
        let sides: Vec<Curve> = (0..4)
            .map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        extrude(&sides, along, length, 0.0, DraftCorner::default(), true).unwrap()
    };
    let back = 1.0 / 65.0_f64.sqrt();
    b = with_tool(b, wedge(-1.0, [0.0, 1.0, 0.0], 5.0), BooleanOp::Subtract);
    let slope = wedge(4.0, [back, 8.0 * back, 0.0], 18.0);
    with_tool(b, slope, BooleanOp::Subtract)
}

/// The volume of [`block_with_a_narrow_side_over_a_leaning_one`] with both front edges rounded
/// `r > 4`. The balls pass the faces 4 wide and touch the faces beyond, `x = y/8 - 1/2` and, below,
/// `x = 3/2 + y/8 - z/10`. Both also touch `y = 0`, so their axes lie in `y = r`. In the slice at
/// `y` each round is then a straight line `h = sqrt(r^2 - (r - y)^2)` from its axis, square to it:
///
/// ```text
/// upper: x = r/8 - 1/2 + r n - h,                       n = sqrt(1 + 1/64)
/// lower: x = 3/2 + r/8 + r m - h sqrt(1.01) - z/10,     m = sqrt(1 + 1/64 + 1/100)
/// ```
///
/// up to the contacts `y = r + r / (8 n)` and `r + r / (8 m)`, and the faces beyond after them. The
/// part is convex there, so the slice is what both leave: with `up` and `low - z/10` the two lines,
/// they cross at `z = c = 10 (low - up)`, and it holds `1000 - up (25 - c) - low c + c^2 / 20`. The
/// slices are summed over `y = a + (b - a) (1 - cos t) / 2`, which takes the roots at the ends out.
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn rounded_past_the_narrow_side(r: f64) -> f64 {
    use std::f64::consts::PI;
    let (n, m) = ((65.0_f64 / 64.0).sqrt(), (65.0_f64 / 64.0 + 0.01).sqrt());
    let ends = [0.0, r + r / (8.0 * m), r + r / (8.0 * n), 20.0];
    let slice = |y: f64| {
        let h = (r * r - (r - y) * (r - y)).max(0.0).sqrt();
        let up = if y < ends[2] {
            r / 8.0 - 0.5 + r * n - h
        } else {
            y / 8.0 - 0.5
        };
        let low = if y < ends[1] {
            1.5 + r / 8.0 + r * m - h * 1.01_f64.sqrt()
        } else {
            1.5 + y / 8.0
        };
        let c = 10.0 * (low - up);
        1000.0 - up * (25.0 - c) - low * c + c * c / 20.0
    };
    let steps = 400;
    let mut volume = 0.0;
    for w in ends.windows(2) {
        let half = 0.5 * (w[1] - w[0]);
        for i in 0..=steps {
            let t = PI * f64::from(i) / f64::from(steps);
            // Simpson's weights
            let weight = match i {
                _ if i == 0 || i == steps => 1.0,
                _ if i % 2 == 1 => 4.0,
                _ => 2.0,
            };
            let y = w[0] + half * (1.0 - det::cos(t));
            volume += weight * slice(y) * det::sin(t) * half * PI / f64::from(3 * steps);
        }
    }
    volume
}

/// Two edges that run on into each other, each beside a face 4 wide, are rounded wider than that
/// face: the balls roll past both narrow faces on to the two beyond. The volume is
/// [`rounded_past_the_narrow_side`]'s. 0.73.0 refused every one of these sizes.
#[test]
fn a_chain_rounded_wider_than_the_narrow_faces_beside_it_rolls_past_them() {
    all_fixes();
    for r in [4.01, 4.5, 5.0, 6.0, 8.0] {
        let b = block_with_a_narrow_side_over_a_leaning_one();
        let edges = [edge_at(&b, [0.0, 0.0, 22.5]), edge_at(&b, [1.0, 0.0, 10.0])];
        blend(&b, Blend::Round, &edges, &[r; 2], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{r}: {report}");
        let (got, want) = (b.volume(1e-12).unwrap(), rounded_past_the_narrow_side(r));
        assert!((got - want).abs() < 1e-9 * want, "{r}: {got} vs {want}");
    }
}

/// A slab leaning back 45 degrees stands on a base, one of its upright corners rounded 12, so its
/// foot is a straight run and a piece of an ellipse; the ellipse leaves the base's top at its
/// front edge, y = -10, 1.059 past the slab's side. An end plate stands across the base with its
/// face at x = `plate`. The round along the whole foot reaches the plate before it reaches the
/// front edge, however near the two come: it stops at the plate's face and at the base's front
/// (SolidCraft #39694). At 0 and 1.5 it ends clear of the other of the two.
///
/// What the round adds is worked out without a kernel: the ball touching the slab's face and the
/// base's top is known at every point of the foot, and the region between its envelope and the two
/// faces, cut at y = -10 and x = `plate`, is summed as tetrahedra from a point on both cuts.
#[allow(clippy::disallowed_methods)] // the test's own set-up
#[test]
fn a_round_along_a_leaning_slab_s_foot_ends_on_an_end_plate() {
    all_fixes();
    let across: Plane = [[0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let base = [
        (-60.0, -60.0),
        (20.0, -60.0),
        (20.0, 0.0),
        (-10.0, 0.0),
        (-10.0, -30.0),
        (-60.0, -30.0),
    ];
    let base = prism_in(across, &base, 0.0, 100.0);
    let slab = [(15.0, -15.0), (-35.0, 35.0), (-70.0, 0.0), (-20.0, -50.0)];
    let slab = prism_in(across, &slab, 0.0, 60.0);
    let corner = edge_at(&slab, [0.0, -15.0, 15.0]);
    blend(
        &slab,
        Blend::Round,
        &[corner],
        &[12.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let standing = with_tool(base, slab, BooleanOp::Union);
    // on the straight run, and on the ellipse 0.35 rad round the corner
    let (sin, cos) = (det::sin(0.35), det::cos(0.35));
    let foot = [
        [30.0, 0.0, 0.0],
        [
            12.0 * (1.0 - sin),
            -12.0 * (1.0 - cos) * 2.0_f64.sqrt(),
            0.0,
        ],
    ];
    for (plate, r, want) in [
        (0.0, 1.0, 1.773_770_71),
        (0.3, 1.0, 1.773_770_71),
        (0.315, 1.0, 1.773_770_63),
        (0.36, 1.0, 1.773_767_32),
        (0.5, 1.0, 1.773_541_79),
        (0.9, 1.0, 1.758_528_28),
        (1.0, 1.0, 1.745_782_61),
        (1.05, 1.0, 1.736_950_47),
        (1.5, 1.0, 1.629_506_17),
        (1.0, 0.1, 0.017_881_76),
        (1.0, 0.4, 0.284_151_25),
        (1.0, 2.0, 6.809_637_24),
        (0.5, 2.0, 6.993_813_54),
    ] {
        let wall = [(-60.0, -60.0), (20.0, -60.0), (20.0, 20.0), (-60.0, 20.0)];
        let wall = prism_in(across, &wall, -10.0, 10.0 + plate);
        let b = with_tool(standing.copy().unwrap(), wall, BooleanOp::Union);
        let sharp = b.volume(1e-12).unwrap();
        let picks: Vec<usize> = foot.iter().map(|&p| edge_at(&b, p)).collect();
        blend(&b, Blend::Round, &picks, &[r; 2], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("plate {plate}, r {r}: {e:?}"));
        assert!(
            b.check(CheckLevel::All).unwrap().is_valid(),
            "plate {plate}, r {r}"
        );
        assert_eq!(b.solid_count().unwrap(), 1, "plate {plate}, r {r}");
        let got = b.volume(1e-12).unwrap() - sharp;
        assert!(
            (got - want).abs() < 2e-7,
            "plate {plate}, r {r}: {got} vs {want}"
        );
    }
}

/// tangency-labs/solidcraft#44176: a leaning rib on a plate, its top edge over the leaning side
/// rounded wider than that side. The circle of radius `r` touches the top at `t = r (sqrt(104) + 2) / 10`
/// from the edge and comes down on the plate past the side's foot. With `F` the integral of
/// `sqrt(r^2 - x^2)` it takes `40 (10 (t - 2) + 10 - F(r) + F(r - 10))`.
#[test]
fn a_round_wider_than_a_leaning_rib_s_side_ends_on_the_plate_at_its_foot() {
    all_fixes();
    let across: Plane = [[0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let rib = [(0.0, 0.0), (20.0, 0.0), (18.0, 10.0), (-2.0, 10.0)];
    let plate = [(-60.0, -20.0), (60.0, -20.0), (60.0, 0.0), (-60.0, 0.0)];
    for (r, want) in [
        (9.0, 1_087.346_118_947),
        (10.0, 1_337.622_957_284),
        (11.0, 1_605.203_246_971),
        (12.0, 1_886.702_162_680),
    ] {
        let b = with_tool(
            prism_in(across, &plate, -60.0, 120.0),
            prism_in(across, &rib, -20.0, 40.0),
            BooleanOp::Union,
        );
        let sharp = b.volume(1e-12).unwrap();
        let top = edge_at(&b, [0.0, -2.0, 10.0]);
        blend(&b, Blend::Round, &[top], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("r {r}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "r {r}");
        let got = sharp - b.volume(1e-12).unwrap();
        assert!((got - want).abs() < 1e-6, "r {r}: {got} vs {want}");
    }
}

/// #41101: a block made by the taper extrusion with a step 0.8 wide, its top front edge
/// chamfered by a hair more than the step builds, the same as with the sweep extrusion.
/// The chamfer takes `d^2 / 2` along the edge's 11.526.
#[test]
fn a_chamfer_a_hair_larger_than_the_step_beside_it_builds_on_a_taper_extrusion() {
    all_fixes();
    let pts = [
        (0.0, 0.0),
        (11.526, 0.0),
        (11.526, 0.8),
        (18.197, 0.8),
        (18.197, 21.282),
        (0.0, 21.282),
    ];
    let block = (18.197 * 21.282 - (18.197 - 11.526) * 0.8) * 14.177;
    let d = 0.800_113_461_157_395_9;
    let want = block - 0.5 * d * d * 11.526;
    for overflow in [EdgeOverflow::KeepEdges, EdgeOverflow::RollPast] {
        let b = prism(&pts, 14.177);
        let e = edge_at(&b, [5.763, 0.0, 14.177]);
        let options = BlendOptions {
            edge_overflow: overflow,
            ..BlendOptions::default()
        };
        blend_with(
            &b,
            Blend::Chamfer,
            &[e],
            &[d],
            &[],
            Corners::Filled,
            options,
        )
        .unwrap_or_else(|e| panic!("{overflow:?}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{overflow:?}: {report}");
        assert_eq!(b.solid_count().unwrap(), 1, "{overflow:?}");
        let got = b.volume(1e-12).unwrap();
        assert!(
            (got - want).abs() < 1e-6,
            "{overflow:?}: volume {got} vs {want}"
        );
    }
}

/// tangency-labs/solidcraft#45133: a blend of a bar's top edge that ends at a round notch, 1.5
/// deep and leaning 10 degrees along the edge, ends at the notch's wall, continued below its floor.
/// The line at `y` behind the front and `t` below the top meets that cylinder, of radius 5 about
/// an axis through `(40, 0)` in the top, at `x = 40 - sqrt(25 - y^2) / cos 10 - t tan 10`. Summed
/// over `t` to the section's depth `h(y)` that is `(40 - sqrt(25 - y^2) / cos 10) h - tan 10 h^2 / 2`,
/// and Simpson's rule sums it over `y = r (1 - sin p)`, which takes the round's root out. The wall
/// used to be continued only past the blend's corners at the notch, which lie high up on the
/// leaning axis, and the blend ran on across the notch's floor.
#[test]
#[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
fn a_blend_ends_at_the_wall_of_a_shallow_notch_that_leans_along_its_edge() {
    all_fixes();
    let (sin, cos) = (10.0_f64.to_radians().sin(), 10.0_f64.to_radians().cos());
    for (kind, r) in [
        (Blend::Chamfer, 1.0),
        (Blend::Chamfer, 1.5),
        (Blend::Chamfer, 2.0),
        (Blend::Chamfer, 3.0),
        (Blend::Round, 2.0),
        (Blend::Round, 3.0),
    ] {
        let notch = make_cylinder([0.0, 0.0, -1.5], 5.0, 10.0).unwrap();
        let notch = placed(notch, [40.0, 0.0, 20.0], [sin, 0.0, cos]);
        let bar = make_box([0.0; 3], [60.0, 20.0, 20.0]).unwrap();
        let b = with_tool(bar, notch, BooleanOp::Subtract);
        let before = b.volume(1e-12).unwrap();
        let e = edge_at(&b, [20.0, 0.0, 20.0]);
        blend(&b, kind, &[e], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{kind:?} {r}: {e:?}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{kind:?} {r}: {report}");
        let got = before - b.volume(1e-12).unwrap();

        let slice = |p: f64| {
            let y = r * (1.0 - p.sin());
            let h = match kind {
                Blend::Round => r * (1.0 - p.cos()),
                _ => r - y,
            };
            let wall = 40.0 - (25.0 - y * y).sqrt() / cos;
            (wall * h - 0.5 * h * h * sin / cos) * r * p.cos()
        };
        let steps = 400;
        let step = std::f64::consts::FRAC_PI_2 / f64::from(steps);
        let want = (0..=steps)
            .map(|i| {
                let weight = match i {
                    _ if i == 0 || i == steps => 1.0,
                    _ if i % 2 == 1 => 4.0,
                    _ => 2.0,
                };
                weight * slice(f64::from(i) * step)
            })
            .sum::<f64>()
            * step
            / 3.0;
        assert!(
            (got - want).abs() < 1e-6 * want,
            "{kind:?} {r}: took off {got}, not {want}"
        );
    }
}

/// A wall whose inner side is upright at `x` = 89 above z = 8 and leans away from the spoke by 3
/// below it, from z = 0 to 30, with a spoke |y| <= 8, z from 4 to 16, joined to that side: the
/// wall flat, or turned about z as a wheel's rim, or a hub with the spoke outside it. `FlatTwice`
/// is the flat wall leaning away above z = 12 too, by 3 at z = 20.
#[derive(Clone, Copy, Debug)]
enum Wall {
    Flat,
    FlatTwice,
    Rim,
    Hub,
}

fn spoke_on_a_kinked_wall(wall: Wall) -> Body {
    use solidcore_ops::sweep::{extrude, revolve, Curve as Seg, DraftCorner};
    let section: &[(f64, f64)] = match wall {
        Wall::FlatTwice => &[
            (92.0, 0.0),
            (100.0, 0.0),
            (100.0, 20.0),
            (92.0, 20.0),
            (89.0, 12.0),
            (89.0, 8.0),
        ],
        Wall::Hub => &[
            (0.0, 0.0),
            (86.0, 0.0),
            (89.0, 8.0),
            (89.0, 30.0),
            (0.0, 30.0),
        ],
        _ => &[
            (92.0, 0.0),
            (100.0, 0.0),
            (100.0, 30.0),
            (89.0, 30.0),
            (89.0, 8.0),
        ],
    };
    // flat: the section run along y; turned: from the side away from the spoke, its seam there
    let at = |(x, z): (f64, f64)| match wall {
        Wall::Flat | Wall::FlatTwice => [x, -40.0, z],
        _ => [-x, 0.0, z],
    };
    let sides: Vec<Seg> = (0..section.len())
        .map(|i| Seg::Line {
            start: at(section[i]),
            end: at(section[(i + 1) % section.len()]),
        })
        .collect();
    let body = if matches!(wall, Wall::Flat | Wall::FlatTwice) {
        extrude(&sides, [0.0, 1.0, 0.0], 80.0, 0.0, DraftCorner::Round, true).unwrap()
    } else {
        let turn = std::f64::consts::TAU;
        revolve(&sides, [0.0; 3], [0.0, 0.0, 1.0], turn, true).unwrap()
    };
    let length = if matches!(wall, Wall::Hub) {
        120.0
    } else {
        90.0
    };
    let spoke = make_box([0.0, -8.0, 4.0], [length, 16.0, 12.0]).unwrap();
    with_tool(body, spoke, BooleanOp::Union)
}

/// The area a round of radius `r` fills between the spoke's side y = 8 and the upright wall.
/// Flat: (1 - pi / 4) r^2. Turned, the wall is the circle of radius 89, touched by the round's
/// centre circle at q = 89 - r (rim) or 89 + r (hub) from the axis, at height 8 + r: the
/// quadrilateral of the corner, the two contacts and the centre, less the round's sector, with
/// the wall's segment between corner and contact added (rim) or taken off (hub).
#[allow(clippy::disallowed_methods)] // the expected value's own arithmetic, not ops geometry
fn spoke_round_section(wall: Wall, r: f64) -> f64 {
    let (big, w) = (89.0_f64, 8.0_f64);
    let (q, side) = match wall {
        Wall::Flat | Wall::FlatTwice => return (1.0 - std::f64::consts::FRAC_PI_4) * r * r,
        Wall::Rim => (big - r, 1.0),
        Wall::Hub => (big + r, -1.0),
    };
    let centre = ((q * q - (w + r) * (w + r)).sqrt(), w + r);
    let corner = ((big * big - w * w).sqrt(), w);
    let on_spoke = (centre.0, w);
    let on_wall = (centre.0 * big / q, centre.1 * big / q);
    let ring = [corner, on_spoke, centre, on_wall];
    let twice: f64 = (0..4)
        .map(|i| (ring[i], ring[(i + 1) % 4]))
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    let to_wall = ((on_wall.0 - centre.0) / r, (on_wall.1 - centre.1) / r);
    // from the spoke's contact, straight below the centre
    let sector = r * r * (-to_wall.1).acos() / 2.0;
    let turned = on_wall.1.atan2(on_wall.0) - corner.1.atan2(corner.0);
    twice.abs() / 2.0 - sector + side * big * big * (turned - turned.sin()) / 2.0
}

/// tangency-labs/solidcraft#40916: the spoke's upright edge against the wall, from the kink
/// z = 8 up to its top z = 16, rounded at `r`: what the round adds.
#[allow(clippy::disallowed_methods)] // where the edge stands, not ops geometry
fn spoke_round_adds(wall: Wall, y: f64, r: f64) -> f64 {
    let b = spoke_on_a_kinked_wall(wall);
    let before = b.volume(1e-12).unwrap();
    let x = if matches!(wall, Wall::Flat | Wall::FlatTwice) {
        89.0
    } else {
        (89.0_f64 * 89.0 - 64.0).sqrt()
    };
    let e = edge_at(&b, [x, y, 10.0]);
    blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled)
        .unwrap_or_else(|e| panic!("{wall:?} R{r}: {e:?}"));
    assert!(
        b.check(CheckLevel::All).unwrap().is_valid(),
        "{wall:?} R{r}"
    );
    b.volume(1e-12).unwrap() - before
}

/// The leaning wall, carried on up past the kink, comes 3 in for every 8 of height, so it takes
/// the round's edge back by 8 / 3 of the round's reach along the spoke. On the flat wall that
/// reach is r: up to R3 (8 / 3 of 3 is the edge's whole 8) the round ends on that wall, and adds
/// 8 A - 8 / 3 r^3 (5 / 6 - pi / 4), the second term the first moment of its section A about the
/// wall. From R3 on, nothing of the edge was left and the round was refused; it ends square to
/// its edge at the kink, and adds 8 A.
#[test]
fn a_spoke_s_round_ends_square_at_a_flat_wall_s_kink_that_would_take_its_edge() {
    all_fixes();
    for (r, square) in [
        (1.0, false),
        (2.9, false),
        (3.0, true),
        (3.1, true),
        (6.0, true),
    ] {
        let whole = 8.0 * spoke_round_section(Wall::Flat, r);
        let moment = r * r * r * (5.0 / 6.0 - std::f64::consts::FRAC_PI_4);
        let want = whole - if square { 0.0 } else { 8.0 / 3.0 * moment };
        for y in [8.0, -8.0] {
            let got = spoke_round_adds(Wall::Flat, y, r);
            assert!((got - want).abs() < 1e-7, "R{r}: {got} vs {want}");
        }
    }
}

/// The wall leaning away at both ends of the edge, z = 8 and 12: each leaning wall takes 8 / 3 of
/// the radius off the edge's 4, so up to R0.75 the round ends on both, adding 4 A less the first
/// moment twice, and from there on it ends square at both, adding 4 A (tangency-labs/solidcraft#40916).
#[test]
fn a_spoke_s_round_ends_square_at_two_kinks_that_would_take_its_edge_between_them() {
    all_fixes();
    for (r, square) in [
        (0.5, false),
        (0.74, false),
        (0.75, true),
        (0.8, true),
        (2.0, true),
    ] {
        let whole = 4.0 * spoke_round_section(Wall::FlatTwice, r);
        let moment = r * r * r * (5.0 / 6.0 - std::f64::consts::FRAC_PI_4);
        let want = whole - if square { 0.0 } else { 16.0 / 3.0 * moment };
        let got = spoke_round_adds(Wall::FlatTwice, 8.0, r);
        assert!((got - want).abs() < 1e-7, "R{r}: {got} vs {want}");
    }
}

/// The same on a wheel's rim and on a hub (tangency-labs/solidcraft#40916), whose leaning wall
/// is a cone: refused before at each of these radii, and square at the kink now.
#[test]
fn a_spoke_s_round_ends_square_at_a_rim_s_or_hub_s_kink_that_would_take_its_edge() {
    all_fixes();
    for (wall, radii) in [
        (Wall::Rim, &[2.8, 3.0, 4.0, 6.0][..]),
        (Wall::Hub, &[4.0, 6.0][..]),
    ] {
        for &r in radii {
            let want = 8.0 * spoke_round_section(wall, r);
            for y in [8.0, -8.0] {
                let got = spoke_round_adds(wall, y, r);
                assert!((got - want).abs() < 1e-6, "{wall:?} R{r}: {got} vs {want}");
            }
        }
    }
}

/// A block 10 high whose front steps back by `step` at x = 20 and then leans back by 1 in 5.
fn block_with_a_low_step(step: f64) -> Body {
    let side = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, step),
        (40.0, step + 4.0),
        (40.0, 20.0),
        (0.0, 20.0),
    ];
    prism(&side, 10.0)
}

/// The top edges in front of and behind a step lower than the blend, blended together
/// (tangency-labs/solidcraft#42221). The step and the leaning wall behind it meet in a valley at
/// the end of the front edge. Its blend does not run on past it there, where the wall's own edge is
/// blended: both end on the step's plane x = 20. The other ends lie on planes x = constant too, so
/// each takes off its section times the length of its edge, whatever its size. So it is in two
/// steps, the leaning edge first. (The straight edge first, alone, its blend does run on onto the
/// wall, and takes the near end of the other edge along.)
#[test]
fn blends_of_both_edges_beside_a_low_step_end_at_the_step() {
    use std::f64::consts::PI;
    all_fixes();
    let leaning = det::sqrt(416.0);
    let section = |kind: Blend, s: f64| {
        s * s
            * if kind == Blend::Chamfer {
                0.5
            } else {
                1.0 - PI / 4.0
            }
    };
    // the blend, the step, the sizes of the straight and of the leaning edge, and the orders:
    // together, or the leaning one first
    for (kind, step, front, behind, in_steps) in [
        (Blend::Round, 1.0, 2.0, 2.0, &[false, true][..]),
        (Blend::Chamfer, 1.0, 2.0, 2.0, &[false, true][..]),
        (Blend::Chamfer, 0.1, 0.5, 0.5, &[false, true][..]),
        (Blend::Round, 1.0, 2.0, 3.0, &[false][..]),
        (Blend::Chamfer, 1.0, 2.0, 3.0, &[false][..]),
        (Blend::Round, 1.0, 2.0, 1.0, &[false][..]),
    ] {
        let whole = 10.0 * (20.0 * 20.0 + 20.0 * (18.0 - step));
        let want = whole - 20.0 * section(kind, front) - leaning * section(kind, behind);
        let edges = [
            ([10.0, 0.0, 10.0], front),
            ([30.0, step + 2.0, 10.0], behind),
        ];
        for &stepped in in_steps {
            let what = format!("{kind:?} {front} and {behind}, step {step}, in steps: {stepped}");
            let b = block_with_a_low_step(step);
            let passes: &[&[usize]] = if stepped { &[&[1], &[0]] } else { &[&[0, 1]] };
            for pass in passes {
                let picks: Vec<usize> = pass.iter().map(|&i| edge_at(&b, edges[i].0)).collect();
                let sizes: Vec<f64> = pass.iter().map(|&i| edges[i].1).collect();
                blend(&b, kind, &picks, &sizes, &[], Corners::Filled)
                    .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            }
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
            let got = volume(&b);
            assert!((got - want).abs() < 1e-5, "{what}: {got} vs {want}");
        }
    }
}

/// The edge picked with the front one ends on the leaning wall instead of bounding it: the right
/// end's, at x = 35, where the wall (a step of 0.5, leaning back by 1 in 10) is as far back as the
/// front round is wide. The front round ends at the step. The right one ends on the wall, which
/// comes forward by 0.1 for each unit from x = 35, so it takes off 0.1 times its section's moment
/// about that side more: the integral of u (r - sqrt(r^2 - (r - u)^2)) from 0 to r,
/// r^3 (5 / 6 - pi / 4).
#[test]
fn a_round_ends_at_a_low_step_beside_the_round_of_an_edge_that_ends_on_the_wall_past_it() {
    use std::f64::consts::PI;
    all_fixes();
    let side = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 0.5),
        (35.0, 2.0),
        (35.0, 20.0),
        (0.0, 20.0),
    ];
    let b = prism(&side, 10.0);
    let picks = [[10.0, 0.0, 10.0], [35.0, 11.0, 10.0]].map(|p| edge_at(&b, p));
    blend(&b, Blend::Round, &picks, &[2.0; 2], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let whole = 10.0 * (20.0 * 20.0 + 15.0 * (20.0 - 1.25));
    let sections = (20.0 + 18.0) * 4.0 * (1.0 - PI / 4.0);
    let want = whole - sections - 0.1 * 8.0 * (5.0 / 6.0 - PI / 4.0);
    let got = volume(&b);
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
}

/// The same with the block's left and back edges picked too: four rounds of r = 2. At the two
/// square corners on the left the rounds meet in a mitre, where both take off the lesser of their
/// depths: with f(t) the depth at t from the wall, the integral of 2 t f(t) from 0 to r, which is
/// r^3 (5 / 3 - pi / 2), counts twice in the sum of the lengths.
#[test]
fn rounds_of_four_top_edges_beside_a_low_step_end_at_the_step() {
    use std::f64::consts::PI;
    all_fixes();
    let b = block_with_a_low_step(1.0);
    let edges = [
        [10.0, 0.0, 10.0],
        [30.0, 3.0, 10.0],
        [20.0, 20.0, 10.0],
        [0.0, 10.0, 10.0],
    ]
    .map(|p| edge_at(&b, p));
    blend(&b, Blend::Round, &edges, &[2.0; 4], &[], Corners::Filled).unwrap();
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let lengths = 20.0 + det::sqrt(416.0) + 40.0 + 20.0;
    let want = 7400.0 - (4.0 - PI) * lengths + 2.0 * 8.0 * (5.0 / 3.0 - PI / 2.0);
    let got = volume(&b);
    assert!((got - want).abs() < 1e-5, "{got} vs {want}");
}

/// The block 40 x 40 under a folded top, 30 high at the fold x = 38: away from it the top rises by
/// `left` for each unit towards x = 0 and by `right` towards the upright edge at (40, 0).
fn block_under_a_fold(left: f64, right: f64) -> Body {
    let side = [
        (40.0, 30.0 + 2.0 * right),
        (38.0, 30.0),
        (0.0, 30.0 + 38.0 * left),
        (0.0, 0.0),
        (40.0, 0.0),
    ];
    let xz = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    prism_in(xz, &side, -40.0, 40.0)
}

/// The upright edge under a folded top and the top's own edge past the fold, both picked
/// (tangency-labs/solidcraft#42221). The top is flat up to the fold and rises by 1 in 2 from there
/// to the upright edge. With `u` the distance from the edge's wall x = 40 and `y` that from y = 0:
/// - the upright chamfer of 3 takes 4.5 of each unit of the 30 under the fold, and above it
///   (2 - u) / 2 high and 3 - u wide for u up to 2, which is 7 / 3;
/// - the top edge's chamfer of `t` is t - y deep and ends under the rising face carried on, which is
///   (38 - x) / 2 down: 38 g - g^2 for each depth g, from 0 to t, which is 19 t^2 - t^3 / 3;
/// - both take the corner past the fold, u from 2 to 3, (u - 2) / 2 deep and 3 - u wide: 1 / 12.
#[test]
fn an_upright_edge_and_the_top_s_edge_past_a_fold_are_chamfered_together() {
    all_fixes();
    for t in [3.0, 1.5] {
        let b = block_under_a_fold(0.0, 0.5);
        let edges = [[40.0, 0.0, 15.0], [19.0, 0.0, 30.0]].map(|p| edge_at(&b, p));
        blend(&b, Blend::Chamfer, &edges, &[3.0, t], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{t}: {e:?}"));
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{t}");
        let (upright, both) = (4.5 * 30.0 + 7.0 / 3.0, 1.0 / 12.0);
        let want = 48_040.0 - upright - (19.0 * t * t - t * t * t / 3.0) + both;
        let got = volume(&b);
        assert!((got - want).abs() < 1e-5, "{t}: {got} vs {want}");
    }
}

/// The top's edge past the fold rounded first, r = 2.5, and then the upright edge, r = 5: the
/// first round lies past the valley at the upright edge's end and goes on smoothly from the wall
/// y = 0, so the second does not run on over it. The volume is integrated apart from the kernel,
/// over the sections x = constant: the upright round to the top of the part, and beside it the
/// first round, its depth across the slope of 3 times sqrt(10), no lower than the face beside the
/// edge (which falls by 0.2) carried on.
#[test]
fn an_upright_edge_s_round_ends_beside_a_round_past_the_fold() {
    all_fixes();
    let b = block_under_a_fold(3.0, -0.2);
    for (at, r) in [([19.0, 0.0, 87.0], 2.5), ([40.0, 0.0, 15.0], 5.0)] {
        let edge = edge_at(&b, at);
        blend(&b, Blend::Round, &[edge], &[r], &[], Corners::Filled)
            .unwrap_or_else(|e| panic!("{r}: {e:?}"));
    }
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    let got = volume(&b);
    assert!((got - 134_305.495_9).abs() < 3e-4, "{got}");
}

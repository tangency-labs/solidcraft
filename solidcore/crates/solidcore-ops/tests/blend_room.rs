//! The band's room through ops (SolidCraft's taper cases): a wedge whose top face closes to a
//! point, from either end; the kernel's refusals as [`Error`]s; a radius law wider than its
//! band's room built over the face's far edge, and one whose balls fold refused, alike by each
//! variable-round call; rounds on a slot's walls in a revolved body refused where they would run
//! off the wall (#18506); a chain round that would roll onto a round its end face misses refused,
//! naming the size that builds (T-4583); a crease round too large for the narrow strip of an
//! earlier round refused naming the size that builds, its sizing's work bounded
//! (solidcore#3553); a boss's foot round running past the block's rim, trimmed by the block's
//! side continued (owner 2026-12-06: overflow builds), and past a leaning round wall's rim, by that
//! wall continued (SolidCraft #31899); a concave chamfer at least as wide as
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
        assert_eq!(refused, Err(Error::NoRoom), "{call}");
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
/// wall that leans was refused.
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
    // lies inside the wall, the boss's radius and its axis's distance from the wall's, and the
    // least chamfer and round taken (a wall leaning in over the top face still refuses some that
    // pass its rim by less)
    let parts = [
        (
            "narrowing",
            cone(30.0, 25.0),
            25.0,
            -1.0 / 3.0,
            true,
            17.5,
            6.5,
            [1.5, 3.0],
        ),
        (
            "widening",
            cone(22.0, 25.0),
            25.0,
            0.2,
            true,
            17.5,
            6.5,
            [1.2, 1.2],
        ),
        (
            "near a point",
            cone(1.0, 25.0),
            25.0,
            1.6,
            true,
            17.5,
            6.5,
            [1.2, 1.2],
        ),
        (
            "hole widening",
            cut(plate(), cone(7.0, 10.0)),
            10.0,
            0.2,
            false,
            8.0,
            19.0,
            [1.2, 3.0],
        ),
        (
            "hole narrowing",
            cut(plate(), cone(13.0, 10.0)),
            10.0,
            -0.2,
            false,
            8.0,
            19.0,
            [1.2, 1.2],
        ),
    ];
    let mut wrong = Vec::new();
    for (name, part, rim, lean, inside, radius, off, least) in parts {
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
            for size in [1.2, 1.5, 2.0, 3.0] {
                for (kind, least) in [Blend::Chamfer, Blend::Round].into_iter().zip(least) {
                    if size < least {
                        continue;
                    }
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
        assert!(
            refusal_polls < 5_000,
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
///
/// Both have 10 faces (the 7 of the cut cube and a face per blend), 22 edges and 14 vertices: of
/// the 15 edges the 3 picked go, and each end round adds its two rails and its end on the side
/// face (6), the cut's round its rail on the cut (1), and the creases 3 (swallowed: front with
/// right from the top to the meeting point, each with the cut's down to the cut's uprights) or
/// the cut's top rail and 2 creases (kept); of the 10 vertices the 4 on the chain go, and the
/// rails' ends at the side faces (4), the cut's uprights' new tops (2) and 2 more (the top's
/// meeting point and the three blends' when swallowed, the cut's top rail's ends when kept) come.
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
        assert_eq!(b.counts().unwrap(), [10, 22, 14], "{label}");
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
/// and comes loose, two pieces: the pin beside it stays joined all the same. (The round's tool,
/// which closes through the air past the side wall, takes a nick of the peg's foot too.) A pin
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
    // out from the foot by 0.1 at 45 degrees, `out` across and up, then on to 0.2 at 45 degrees
    // from the edge: how far past the side wall the round's tool runs, over the peg's height
    let out = 0.1 * std::f64::consts::FRAC_1_SQRT_2;
    let (low, high) = (0.05, 0.15);
    let slope = out / (0.2 + out);
    let peg_nick = 0.5 * (out * out - low * low)
        + out * (high - out)
        + 0.5 * slope * (high - out) * (high - out);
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
            round - pin_column + peg_nick,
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
        assert!(matches!(refused, Err(Error::NoRoom)), "{refused:?}");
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

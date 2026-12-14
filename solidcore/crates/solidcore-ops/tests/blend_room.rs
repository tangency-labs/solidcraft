//! The band's room through ops (SolidCraft's taper cases): a wedge whose top face closes to a
//! point, from either end; the kernel's refusals as [`Error`]s; a radius law wider than its
//! band's room built over the face's far edge, and one whose balls fold refused, alike by each
//! variable-round call; rounds on a slot's walls in a revolved body refused where they would run
//! off the wall (#18506); a chain round that would roll onto a round its end face misses refused,
//! naming the size that builds (T-4583); a crease round too large for the narrow strip of an
//! earlier round refused naming the size that builds, its sizing's work bounded
//! (solidcore#3553); a boss's foot round running past the block's rim, trimmed by the block's
//! side continued (owner 2026-12-06: overflow builds).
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
    let counted = cancel::CancelToken::after_polls(u64::MAX);
    let (built, unchanged) = round(&counted);
    built.unwrap();
    assert!(!unchanged, "the round is in the body");
    let polls = counted.polls().unwrap();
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
    }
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

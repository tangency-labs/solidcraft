//! WR-696 (#2273, step 5 of the generic blend; the fork's tangency-labs/smlib#79, 862971f,
//! e568e45 and aac4288, merged at 5e8c9c1): a convex blend that would take all of the part between its rails somewhere along its edge
//! (a round or chamfer through the bridge over a slot) is refused before anything is built
//! (`SmFilletSolver::BandCutsThePart`), naming the largest size that keeps the part whole and
//! noting it, less the fit margin, as the fit size ([`FilletSession::fit_size`]).
//!
//! Values: closed forms from the fork's capi tests (`ops_kernel.cpp` at 5e8c9c1,
//! `scenario_round_cutting_a_bridge_refused`, `scenario_chamfer_cutting_a_bridge_refused`),
//! and the fork's own numbers from a local build of 5e8c9c1's `SMLib` and `SM_API` run the
//! same way (`SetFilletParameters`, `CreateFilletCorners`, `DoFilleting`, `GetFitRadius`).
//!
//! A smaller round or chamfer past the top's back rim, whose front rail crosses the slot's
//! opening, leaves the bridge a strip and builds one piece: closed forms from the fork's
//! c1905d0 (`scenario_round_past_the_rim_over_an_opening`,
//! `scenario_chamfer_past_the_rim_over_an_opening`), to the fork's tolerances.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_executive::{FitKind, NoRoomReason};
use solidcore::boolean::api_brep::boolean_difference;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::Point3;
use solidcore::math::Vec3;
use solidcore::primitive::api_curves as curves;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::brep::p1::regions;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::EdgeId;
use solidcore::{Brep, Kernel};

fn kernel() -> Kernel {
    Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    }
}

fn pick(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    b.edges()
        .ids()
        .filter_map(|e| {
            edge_closest_point(k, b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 0.1)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("edge")
        .0
}

struct Refusal {
    comment: String,
    reason: Option<NoRoomReason>,
    fit: Option<(f64, FitKind, bool)>,
}

/// `xsect`: 1 a round, 0 a chamfer (a linear section); `r` the ball's radius (a chamfer's
/// setback on this square edge).
fn blend(k: &mut Kernel, b: &mut Brep, at: Point3, r: f64, xsect: u32) -> Result<(), Refusal> {
    blend_keeping(k, b, at, r, xsect, true)
}

/// [`blend`], its lone round keeping the far edges of faces it is bigger than as `keep_edges`
/// says (off: rolling past, how fillets saved before #30466 build).
fn blend_keeping(
    k: &mut Kernel,
    b: &mut Brep,
    at: Point3,
    r: f64,
    xsect: u32,
    keep_edges: bool,
) -> Result<(), Refusal> {
    let e = pick(k, b, at);
    let mut session = FilletSession::new(k, b).unwrap();
    session.set_keep_edges(keep_edges);
    session
        .prepare_constant_radius_edges(k, &[e], r, xsect, 2, 0.0)
        .unwrap();
    session.do_fillet(k).map_err(|_| {
        let info = session.error_info();
        Refusal {
            comment: info.comment.clone(),
            reason: info.no_room_reason(),
            fit: session
                .fit_size()
                .map(|f| (f.size, f.kind, f.edge == Some(e))),
        }
    })
}

/// A 20 x 4 x 10 block with a slot 4 wide (x 8 to 12) cut through it from below to 1 under
/// its top: two pillars joined by a bridge 1 thick. Its top front edge (y = 0, z = 10) is
/// blended.
fn bridged_block(k: &mut Kernel) -> Brep {
    let block = create_box(k, Point3::ZERO, 20.0, 4.0, 10.0).unwrap();
    let slot = create_box(k, Point3::new(8.0, -1.0, -1.0), 4.0, 6.0, 10.0).unwrap();
    boolean_difference(k, block, slot).unwrap()
}

/// Rounded r9, past the 4 deep top: the round keeps the top's back edge
/// ([`round_keeping_the_back_edge`]), so it no longer takes all of the bridge (built on the
/// top continued past its back edge, it did, and was refused naming 7.828427). One piece,
/// the closed form to 1e-9.
#[test]
fn a_round_past_the_top_keeps_the_bridge_s_back_edge() {
    let v = built_volume(9.0, 1);
    let closed = round_keeping_the_back_edge(9.0);
    assert!(
        (v - closed).abs() <= 1e-9 * closed,
        "{v} vs closed form {closed}"
    );
}

/// The bridged block's top front edge rounded `r`, keeping the top's back edge (#30466,
/// `docs/generic-blend.md` §3.4): in the section (y, z) the ball is tangent to the front
/// y = 0 and passes through the back top edge (4, 10), its centre (r, 10 - xc) with
/// xc = sqrt(r² - (r - 4)²). It takes `y < r - sqrt(r² - (z - 10 + xc)²)` over the
/// 16 of full section (`r xc - ∫₀^xc sqrt(r² - u²) du`) and the same between z = 9 and 10
/// over the 4 of bridge, so the bridge always keeps its back edge.
fn round_keeping_the_back_edge(r: f64) -> f64 {
    let q = |u: f64| (u * (r * r - u * u).sqrt() + r * r * det::asin(u / r)) / 2.0;
    let xc = (r * r - (r - 4.0) * (r - 4.0)).sqrt();
    let u0 = xc - 1.0;
    let full = r * xc - q(xc);
    let bridge = r * (xc - u0) - (q(xc) - q(u0));
    656.0 - 16.0 * full - 4.0 * bridge
}

/// Chamfered 6 the plane takes all of the bridge: refused naming the setback 5 at which it
/// reaches the bridge's underside. The fork's build: "a chamfer set back less than 5 keeps it
/// whole", fit 4.9900000000036382.
#[test]
fn a_chamfer_through_a_bridge_is_refused_naming_the_setback_that_keeps_it_whole() {
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    let refusal = blend(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), 6.0, 0).expect_err("refused");
    eprintln!("{} fit {:?}", refusal.comment, refusal.fit);
    assert_eq!(refusal.reason, Some(NoRoomReason::CutsThePart));
    assert_eq!(
        refusal.comment,
        "Fillet Error: the chamfer would take all of the part between its sides along the edge and cut it into pieces: a chamfer set back less than 5 keeps it whole"
    );
    let (fit, kind, on_edge) = refusal.fit.expect("a fit");
    assert_eq!(kind, FitKind::Radius);
    assert!(on_edge);
    assert!(
        (fit - 4.99).abs() <= 1e-9 * 5.0,
        "{fit} vs closed form 5 less the margin"
    );
    assert!(
        (fit - 4.9900000000036382).abs() <= 1e-12 * fit,
        "{fit} vs fork"
    );
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-7, &attrs).unwrap()
}

/// Blends the bridged block's top front edge by `r` (`xsect` as [`blend`]): built, a
/// manifold solid in one piece (the outside and one solid region), its volume.
fn built_volume(r: f64, xsect: u32) -> f64 {
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    if let Err(refusal) = blend(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), r, xsect) {
        panic!("r {r} refused: {}", refusal.comment);
    }
    assert!(
        is_manifold_solid(&b).unwrap(),
        "r {r}: not a manifold solid"
    );
    assert_eq!(regions(&b, None).unwrap().len(), 2, "r {r}: not one piece");
    volume(&k, &mut b)
}

/// Rounded r6, wider than the 4 deep top: it keeps the top's back edge
/// ([`round_keeping_the_back_edge`]); its contact line on the front, at z = 10 - sqrt 32,
/// crosses the slot's opening, and the bridge keeps its back. (Built on the top continued
/// past its back edge, it took `y < 6 - sqrt(36 - (z - 4)^2)` instead, 521.914080948960.)
#[test]
fn a_round_past_the_rim_over_the_opening_keeps_the_bridge() {
    let closed = round_keeping_the_back_edge(6.0);
    let v = built_volume(6.0, 1);
    eprintln!("round r6: {v:.12} vs {closed:.12}");
    assert!(
        (v - closed).abs() <= 1e-9 * closed,
        "{v} vs closed form {closed}"
    );
}

/// Chamfered 4.5, past the 4 deep top too (a chamfer past a rim builds): the plane
/// `y + (10 - z) = 4.5` takes the triangle of legs 4.5 less its 0.5 past the back, 10, off
/// the full section, and `Int_0^1 min(4.5 - t, 4) dt = 3.875` off the bridge's:
/// `656 - 160 - 15.5 = 480.5` (fork c1905d0, `scenario_chamfer_past_the_rim_over_an_opening`,
/// to 1e-9).
#[test]
fn a_chamfer_past_the_rim_over_the_opening_keeps_the_bridge() {
    let v = built_volume(4.5, 0);
    eprintln!("chamfer 4.5: {v:.12} vs 480.5");
    assert!(
        (v - 480.5).abs() <= 1e-9 * 480.5,
        "{v} vs closed form 480.5"
    );
}

/// A sheet: two walls, the open profile (0, 0) -> (10, 0) -> (10, 10) swept 10 up without
/// caps, their corner edge x = 10, y = 0 rounded r 1 on the default kernel. A sheet's edges
/// bound no material, so there is no part for the band to cut, and the round builds. Before,
/// `sm_BlendAddsMaterial` found no use of the edge on a material side and failed
/// (`SM_ERR` from `IsConcaveEdge`), and the fillet with it (the goldens' `stubs4-*` rounds of
/// upstream's open sheets, `test8.smb`, `shell_fillet.smb` and others).
#[test]
fn a_round_on_a_sheet_has_no_part_to_cut() {
    let mut k = Kernel::default();
    let p = Point3::new;
    let profile = [
        Curve::from(curves::create_line_segment(p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0)).unwrap()),
        Curve::from(curves::create_line_segment(p(10.0, 0.0, 0.0), p(10.0, 10.0, 0.0)).unwrap()),
    ];
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let mut b = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), 10.0, false).unwrap();
    let e = pick(&k, &b, p(10.0, 0.0, 5.0));
    let mut session = FilletSession::new(&mut k, &mut b).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &[e], 1.0, 1, 1, 1.0)
        .unwrap();
    let done = session.do_fillet(&mut k);
    assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
}

/// #21434: a 40 x 40 x 10 plate with four holes of radius 2 through it, all their top rims
/// rounded or chamfered 0.5. Every section's middle lies in the plate, and every face of the
/// plate is blended or shares an edge with a blended face, so neither the cut check nor the
/// break-through check has anything an intersection could tell it: none runs (at 32 stations
/// along each of the four rims there were two faces for each check and each edge whose box
/// reaches the station's plane). The volumes are Pappus's: a rim loses, at radius `2 + c`,
/// `(1 - pi/4) 0.5^2` with `c = 0.5 (10 - 3 pi) / (12 - 3 pi)`, or `0.5^2 / 2` with
/// `c = 0.5 / 3`.
///
/// A chamfer that does cut its part still intersects it (the bridge of the tests above).
#[test]
fn rims_that_cannot_cut_or_break_through_run_no_intersection() {
    use std::f64::consts::PI;
    let plate = 1600.0 * 10.0 - 4.0 * PI * 4.0 * 10.0;
    let round =
        (1.0 - PI / 4.0) * 0.25 * 2.0 * PI * (2.0 + 0.5 * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let chamfer = 0.125 * 2.0 * PI * (2.0 + 0.5 / 3.0);
    for (xsect, rim) in [(1, round), (0, chamfer)] {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 10.0).unwrap();
        let mut rims = Vec::new();
        for (x, y) in [(10.0, 10.0), (30.0, 10.0), (10.0, 30.0), (30.0, 30.0)] {
            let hole = create_cylinder(&mut k, Point3::new(x, y, -1.0), 2.0, 12.0).unwrap();
            b = boolean_difference(&mut k, b, hole).unwrap();
            rims.push(Point3::new(x + 2.0, y, 10.0));
        }
        let edges: Vec<EdgeId> = rims.iter().map(|&q| pick(&k, &b, q)).collect();
        k.work_counters.reset();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, 0.5, xsect, 2, 0.0)
            .unwrap();
        let done = session.do_fillet(&mut k);
        assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
        drop(session);
        assert_eq!(k.work_counters.band_face_solves(), 0, "xsect {xsect}");
        assert_eq!(k.work_counters.band_edge_solves(), 0, "xsect {xsect}");
        let (v, want) = (volume(&k, &mut b), plate - 4.0 * rim);
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "xsect {xsect}: {v} vs {want}"
        );
    }
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    k.work_counters.reset();
    assert!(blend(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), 6.0, 0).is_err());
    assert!(k.work_counters.band_edge_solves() > 0);
    assert!(k.work_counters.band_face_solves() > 0);
}

/// #36542: one ray answers for all 32 sections of a rim, since no face of the plate comes
/// between the middles of two neighbouring ones; before, each section fired its own, through
/// all the holes of the plate. Rims of holes of several sizes, one of them beside a hole whose
/// wall stands 0.3 off the band, rounded and chamfered 0.5: one ray each, and the volume is that of
/// the plate less each rim's by Pappus, as in
/// [`rims_that_cannot_cut_or_break_through_run_no_intersection`].
///
/// A band that does reach through the part is still found: over the slot of the bridged block
/// the run ends at the slot's wall, the sections there fire their own rays, and the chamfer is
/// refused.
#[test]
fn one_ray_answers_for_a_rim_that_no_face_comes_between() {
    use std::f64::consts::PI;
    let holes = [
        (10.0, 10.0, 2.0),
        (30.0, 10.0, 5.0),
        (10.0, 30.0, 0.5),
        (28.0, 28.0, 8.0),
    ];
    for xsect in [1, 0] {
        let mut k = kernel();
        let mut b = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 10.0).unwrap();
        // a hole of its own rim, 0.8 off the first one's: 0.3 off its band
        let beside = create_cylinder(&mut k, Point3::new(14.3, 10.0, -1.0), 1.5, 12.0).unwrap();
        b = boolean_difference(&mut k, b, beside).unwrap();
        let mut want = 16000.0 - PI * 1.5 * 1.5 * 10.0;
        let mut rims = Vec::new();
        for (x, y, r) in holes {
            let hole = create_cylinder(&mut k, Point3::new(x, y, -1.0), r, 12.0).unwrap();
            b = boolean_difference(&mut k, b, hole).unwrap();
            rims.push(Point3::new(x, y + r, 10.0));
            let rim = if xsect == 1 {
                (1.0 - PI / 4.0)
                    * 0.25
                    * 2.0
                    * PI
                    * (r + 0.5 * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI))
            } else {
                0.125 * 2.0 * PI * (r + 0.5 / 3.0)
            };
            want -= PI * r * r * 10.0 + rim;
        }
        let edges: Vec<EdgeId> = rims.iter().map(|&q| pick(&k, &b, q)).collect();
        k.work_counters.reset();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &edges, 0.5, xsect, 2, 0.0)
            .unwrap();
        let done = session.do_fillet(&mut k);
        assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
        drop(session);
        assert_eq!(
            k.work_counters.band_middles_classified(),
            4,
            "xsect {xsect}"
        );
        let v = volume(&k, &mut b);
        assert!(
            (v - want).abs() <= 1e-7 * want,
            "xsect {xsect}: {v} vs {want}"
        );
    }
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    k.work_counters.reset();
    assert!(blend(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), 6.0, 0).is_err());
    assert!(k.work_counters.band_middles_classified() > 1);
}

/// Tangency tests of rims chamfered 0.5 on a 40 x 40 x 10 plate with `n` x `n` holes of
/// radius 2 at pitch `40 / n`, and the chamfered volume against Pappus's (as above).
fn holed_plate_rim_tangency_tests(n: u32) -> u64 {
    chamfered_holed_plate(n, 40.0)
        .work_counters
        .tangent_rollover_tests()
}

/// The kernel, with its work counts of the chamfer alone, after rims of a `side` x `side` x 10
/// plate with `n` x `n` holes of radius 2 at pitch `side / n` are chamfered 0.5 in one call,
/// the chamfered volume checked against Pappus's (as above).
/// #6478: before each face it shrinks and each solver face it builds, a blend gives the objects
/// of its fillet body their notification records, and visits only the objects added since the
/// last time (`seed_records_since`), not every object of the body. The rims of plates of 4 x 4
/// and 8 x 8 holes at an 8 mm pitch are chamfered (volume checked in `chamfered_holed_plate`),
/// and the records visited grow with the holes: 5,995 and 23,947, under 400 per hole. With the
/// full seed before each edit they were 16,916 and 201,308 (16,916 > 6,400 fails at the first
/// plate), growing with the square of the holes.
#[test]
fn blend_edits_seed_the_records_of_new_objects_only() {
    for n in [4, 8] {
        let visits = chamfered_holed_plate(n, 8.0 * f64::from(n))
            .work_counters
            .fillet_record_visits();
        let holes = u64::from(n * n);
        eprintln!("{n} x {n} holes: {visits} records visited");
        assert!(visits > 0, "{n} x {n}: no record was seeded");
        assert!(
            visits <= 400 * holes,
            "{n} x {n}: {visits} records visited, over 400 for each of the {holes} holes"
        );
    }
}

/// #6478: a blend's roll-over pass lists each face's edges once and keeps its smooth ones, so a
/// round beside the plate's top face reads only those (none, for rims at right angles), not all
/// the face's edges for every round. The rims of plates of 4 x 4 and 8 x 8 holes at an 8 mm
/// pitch are chamfered (volume checked in `chamfered_holed_plate`): 68 and 260 edges listed,
/// under 5 per hole, with the same tangency tests as before (52 and 196). Listing the face for
/// each round, as before, lists 736 and 9,088 (736 > 80 fails at the first plate), growing with
/// the square of the holes.
#[test]
fn rounds_beside_a_face_of_many_holes_list_its_edges_once() {
    for n in [4, 8] {
        let k = chamfered_holed_plate(n, 8.0 * f64::from(n));
        let listed = k.work_counters.rollover_edge_visits();
        let holes = u64::from(n * n);
        eprintln!("{n} x {n} holes: {listed} edges listed");
        assert!(listed > 0, "{n} x {n}: no face was listed");
        assert!(
            listed <= 5 * holes,
            "{n} x {n}: {listed} edges listed, over 5 for each of the {holes} holes"
        );
    }
}

fn chamfered_holed_plate(n: u32, side: f64) -> Kernel {
    use std::f64::consts::PI;
    let mut k = kernel();
    let (mut b, edges) = round_holed_plate(&mut k, n, side);
    k.work_counters.reset();
    let mut session = FilletSession::new(&mut k, &mut b).unwrap();
    session
        .prepare_constant_radius_edges(&mut k, &edges, 0.5, 0, 2, 0.0)
        .unwrap();
    let done = session.do_fillet(&mut k);
    assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
    drop(session);
    let holes = f64::from(n * n);
    let want =
        side * side * 10.0 - holes * (PI * 4.0 * 10.0 + 0.125 * 2.0 * PI * (2.0 + 0.5 / 3.0));
    let v = volume(&k, &mut b);
    assert!((v - want).abs() <= 1e-7 * want, "{n} x {n}: {v} vs {want}");
    k
}

/// A `side` x `side` x 10 plate with `n` x `n` holes of radius 2 at pitch `side / n`, and the
/// holes' top rims.
fn round_holed_plate(k: &mut Kernel, n: u32, side: f64) -> (Brep, Vec<EdgeId>) {
    let pitch = side / f64::from(n);
    let mut b = create_box(k, Point3::ZERO, side, side, 10.0).unwrap();
    let mut rims = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (pitch * (f64::from(i) + 0.5), pitch * (f64::from(j) + 0.5));
            let hole = create_cylinder(k, Point3::new(x, y, -1.0), 2.0, 12.0).unwrap();
            b = boolean_difference(k, b, hole).unwrap();
            rims.push(Point3::new(x + 2.0, y, 10.0));
        }
    }
    let edges = rims.iter().map(|&q| pick(k, &b, q)).collect();
    (b, edges)
}

/// #6478: each round's rollover check asks every edge of the faces beside its rails whether
/// those faces meet tangentially there, and the plate's top lies beside every rim. Each edge
/// is now asked once for all the rounds of a pass, so four times the rims make about four
/// times the tests; asked again by each round, they made sixteen times (a 408-hole plate's
/// chamfer asked the same 1632 rim edges for each of its 408 rounds).
#[test]
fn rims_on_one_face_ask_each_edge_its_tangency_once() {
    let (four, sixteen) = (
        holed_plate_rim_tangency_tests(2),
        holed_plate_rim_tangency_tests(4),
    );
    eprintln!("tangency tests: 2 x 2 holes {four}, 4 x 4 holes {sixteen}");
    assert!(four > 0);
    assert!(sixteen <= 6 * four, "{four} -> {sixteen}");
}

/// #6478: after the chamfer deletes a face beside a hole, a walk over the shell answers
/// whether the face's vertices are still joined. The hole's wall is joined to the plate's
/// top only through the plate's bottom, so a walk from the top alone crossed most of the
/// top face's hole loops first, on every delete: at a fixed pitch, 4 x 4 holes walked 608
/// faces and 8 x 8 walked 8,576 (quadratic). Walked from both sides until they meet, each
/// delete walks a few faces near it, 8 per hole on both plates (128 and 512).
#[test]
fn face_deletes_beside_many_holes_walk_a_few_faces_each() {
    for n in [4, 8] {
        let walked = chamfered_holed_plate(n, 8.0 * f64::from(n))
            .work_counters
            .shell_traversal_faces();
        let holes = u64::from(n * n);
        eprintln!("{n} x {n} holes: shell walks visited {walked} faces");
        assert!(walked > 0, "{n} x {n}: the deletes walked nothing");
        assert!(
            walked <= 8 * holes,
            "{n} x {n}: {walked} faces walked, over 8 for each of the {holes} holes"
        );
    }
}

/// #6478 (a review finding on `0c3b21cbb6`): the meeting walk of each face delete reads each
/// asked vertex once, to count it against its walk's set, and then reads one count per turn to
/// know whether all are joined to its start: 64 and 256 reads on plates of 4 x 4 and 8 x 8
/// holes, 4 per hole. Rescanning the asked vertices on every turn (until the first not yet
/// joined) read 768 on the first plate, and fails here (768 > 64).
#[test]
fn face_deletes_read_their_asked_vertices_once() {
    for n in [4, 8] {
        let k = chamfered_holed_plate(n, 8.0 * f64::from(n));
        let reads = k.work_counters.meeting_target_reads();
        let holes = u64::from(n * n);
        eprintln!("{n} x {n} holes: meeting walks read {reads} asked vertices");
        assert!(reads > 0, "{n} x {n}: no meeting walk ran");
        assert!(
            reads <= 4 * holes,
            "{n} x {n}: {reads} asked-vertex reads, over 4 for each of the {holes} holes"
        );
    }
}

/// #38247: rounding every rim edge of a plate of square holes keeps each count below in step with
/// the edges, not with their square. A `8 n` x `8 n` x 10 plate with `n` x `n` square holes 4 wide through
/// it, all `4 n^2` edges of their top rims rounded 1 in one call, their corners mitred, for
/// `n = 4` and `n = 8`. Each count is held to a number for each edge on both plates:
///
/// - the stations at which the creases beside the rounds are measured, before anything is built
///   (each edge of the top face is measured once, and a right angle told by its first station);
/// - the copies of the body made to ask whether an edge is concave (one for the blend);
/// - the sections' middles classified against the part (one ray an edge, not one a section);
/// - the notification records visited, the loops walked and the faces the shell walks visit.
///
/// The volume is the closed form: at `x` from a wall the round of radius `r` takes the depth
/// `h(x) = r - sqrt(r^2 - (r - x)^2)` along the square `4 + 2 x` wide, in all
/// `16 r^2 (1 - pi/4) + 8 r^3 (5/6 - pi/4)` a hole.
#[test]
fn rounds_of_many_rim_edges_take_work_in_step_with_the_edges() {
    for n in [4, 8] {
        let (k, refused) = rounded_square_holed_plate(n, 1.0);
        assert!(refused.is_none(), "{n} x {n}: refused");
        let work = &k.work_counters;
        let edges = u64::from(4 * n * n);
        assert_eq!(work.rollover_body_copies(), 1, "{n} x {n}: body copies");
        for (what, count, most) in [
            ("crease stations", work.crease_turn_stations(), 6),
            ("middles classified", work.band_middles_classified(), 1),
            ("records visited", work.fillet_record_visits(), 430),
            ("loops walked", work.loop_walks(), 15),
            ("shell faces walked", work.shell_traversal_faces(), 8),
        ] {
            eprintln!("{n} x {n} holes, {edges} edges: {what} {count}");
            assert!(count > 0, "{n} x {n}: {what}: none");
            assert!(
                count <= most * edges,
                "{n} x {n}: {what}: {count}, over {most} for each of the {edges} edges"
            );
        }
    }
}

/// #38247: rounded 2.5, the rounds of two holes 4 apart overlap: refused naming the size at which
/// they meet, 2, less the fit margin. The meeting is searched for only between bands near enough
/// to meet, a few for each edge, not between every two edges of the face (`(4 n^2)^2` pairs).
#[test]
fn rounds_that_overlap_are_sized_from_the_bands_beside_each() {
    for n in [4, 8] {
        let (k, refused) = rounded_square_holed_plate(n, 2.5);
        let (size, kind, _) = refused.and_then(|r| r.fit).expect("a fit size");
        assert_eq!(kind, FitKind::Radius);
        let searched = k.work_counters.band_meet_searches();
        let edges = u64::from(4 * n * n);
        eprintln!("{n} x {n} holes, {edges} edges: fit {size}, {searched} pairs searched");
        assert!((size - 2.0).abs() <= 0.02, "{n} x {n}: fit {size}");
        assert!(searched > 0, "{n} x {n}: no pair was searched");
        assert!(
            searched <= 25 * edges,
            "{n} x {n}: {searched} pairs searched, over 25 for each of the {edges} edges"
        );
    }
}

/// tangency-labs/solidcraft#44041: chamfered 2.5, the rims of two round holes 4 apart overlap:
/// refused naming the size at which they meet, 2, less the fit margin. As for rounds, the meeting
/// is searched for only between rims near enough to meet, a hole's eight neighbours at most, not
/// between every two rims of the face (15 and 63 for each rim). So too where the rims are splines,
/// as a boolean leaves them.
#[test]
fn chamfers_that_overlap_are_sized_from_the_bands_beside_each() {
    for (n, splines) in [(4, false), (8, false), (4, true), (8, true)] {
        let case = format!("{n} x {n}, splines {splines}");
        let mut k = kernel();
        let (mut b, edges) = round_holed_plate(&mut k, n, 8.0 * f64::from(n));
        if splines {
            for &e in &edges {
                let rim = b.edge(e).unwrap().curve.clone().unwrap();
                let spline = rim.bspline_part(&k).unwrap().unwrap().into_owned();
                b.edge_mut(e).unwrap().curve = Some(Curve::from(spline));
            }
        }
        k.work_counters.reset();
        let mut session = FilletSession::new(&mut k, &mut b).unwrap();
        session
            .prepare_chamfers(
                &k,
                &edges,
                &vec![ChamferSize::Distances([2.5, 2.5]); edges.len()],
            )
            .unwrap();
        assert!(session.do_fillet(&mut k).is_err(), "{case}: not refused");
        assert_eq!(
            session.error_info().no_room_reason(),
            Some(NoRoomReason::BandsOverlap),
            "{case}"
        );
        let size = session.fit_size().expect("a fit size").size;
        drop(session);
        let searched = k.work_counters.band_meet_searches();
        let rims = u64::from(n * n);
        eprintln!("{case}: fit {size}, {searched} pairs searched");
        assert!((size - 2.0).abs() <= 0.02, "{case}: fit {size}");
        assert!(searched > 0, "{case}: no pair was searched");
        assert!(
            searched <= 8 * rims,
            "{case}: {searched} pairs searched, over 8 for each of the {rims} rims"
        );
    }
}

/// The kernel, with its work counts of the blend alone, after the rims of the plate of
/// [`rounds_of_many_rim_edges_take_work_in_step_with_the_edges`] are rounded `r`: the volume
/// checked, or the refusal.
fn rounded_square_holed_plate(n: u32, r: f64) -> (Kernel, Option<Refusal>) {
    use solidcore::blend::blend_corner::TurnChoice;
    use solidcore::blend::contact_crossings::split_at_contact_crossings;
    use std::f64::consts::PI;
    let side = 8.0 * f64::from(n);
    let mut k = kernel();
    let mut b = create_box(&mut k, Point3::ZERO, side, side, 10.0).unwrap();
    let mut rims = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (8.0 * f64::from(i) + 4.0, 8.0 * f64::from(j) + 4.0);
            let hole = create_box(&mut k, Point3::new(x - 2.0, y - 2.0, -1.0), 4.0, 4.0, 12.0);
            b = boolean_difference(&mut k, b, hole.unwrap()).unwrap();
            for (dx, dy) in [(2.0, 0.0), (0.0, 2.0), (-2.0, 0.0), (0.0, -2.0)] {
                rims.push(Point3::new(x + dx, y + dy, 10.0));
            }
        }
    }
    let edges: Vec<EdgeId> = rims.iter().map(|&q| pick(&k, &b, q)).collect();
    k.work_counters.reset();
    let split = split_at_contact_crossings(&mut k, &mut b, &edges, &vec![r; edges.len()]);
    assert!(split.unwrap().is_none(), "no round here leaves its faces");
    let mut session = FilletSession::new(&mut k, &mut b).unwrap();
    session.set_turns(TurnChoice::Mitre);
    session
        .prepare_constant_radius_edges(&mut k, &edges, r, 1, 2, 0.0)
        .unwrap();
    if session.do_fillet(&mut k).is_err() {
        let info = session.error_info();
        let refusal = Refusal {
            comment: info.comment.clone(),
            reason: info.no_room_reason(),
            fit: session
                .fit_size()
                .map(|f| (f.size, f.kind, f.edge.is_some())),
        };
        drop(session);
        return (k, Some(refusal));
    }
    drop(session);
    let holes = f64::from(n * n);
    let rim = 16.0 * r * r * (1.0 - PI / 4.0) + 8.0 * r * r * r * (5.0 / 6.0 - PI / 4.0);
    let want = side * side * 10.0 - holes * (160.0 + rim);
    let v = volume(&k, &mut b);
    assert!((v - want).abs() <= 1e-7 * want, "{n} x {n}: {v} vs {want}");
    (k, None)
}

/// Rolling past (how fillets saved before #30466 build), the bridged block rounded r9 takes all
/// of the bridge: refused naming where `d(r) = r - sqrt(2 r - 1) = 4`, `r = 5 + 2 sqrt 2`, the
/// fit that less a thousand edge tolerances of 1e-5 (the fork's 7.8184271464117412).
#[test]
fn rolling_past_a_round_through_a_bridge_is_refused_naming_the_radius_that_keeps_it_whole() {
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    let refusal = blend_keeping(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), 9.0, 1, false)
        .expect_err("refused");
    assert_eq!(refusal.reason, Some(NoRoomReason::CutsThePart));
    let (fit, kind, on_edge) = refusal.fit.expect("a fit");
    assert_eq!(kind, FitKind::Radius);
    assert!(on_edge);
    let closed = 5.0 + 2.0 * 2.0_f64.sqrt() - 0.01;
    assert!(
        (fit - closed).abs() <= 1e-8 * closed,
        "{fit} vs closed form {closed}"
    );
    assert!(
        (fit - 7.8184271464117412).abs() <= 1e-12 * fit,
        "{fit} vs fork"
    );
}

/// Rolling past, rounded r6: the round takes `y < d(z) = 6 - sqrt(36 - (z - 4)^2)`, at most the
/// depth 4: with `G(t) = 6 t - (t/2) sqrt(36 - t^2) - 18 asin(t/6)` the full section loses
/// `G(sqrt 32) + 4 (6 - sqrt 32)` and the bridge's that less `G(5)`, over 16 and 4 (fork c1905d0,
/// to 1e-7).
#[test]
fn rolling_past_a_round_past_the_rim_over_the_opening_keeps_a_strip_of_the_bridge() {
    let g = |t: f64| 6.0 * t - 0.5 * t * (36.0 - t * t).sqrt() - 18.0 * det::asin(t / 6.0);
    let q = 32.0_f64.sqrt();
    let full = g(q) + 4.0 * (6.0 - q);
    let bridge = full - g(5.0);
    let closed = 656.0 - (16.0 * full + 4.0 * bridge);
    let mut k = kernel();
    let mut b = bridged_block(&mut k);
    if let Err(refusal) = blend_keeping(&mut k, &mut b, Point3::new(2.0, 0.0, 10.0), 6.0, 1, false)
    {
        panic!("refused: {}", refusal.comment);
    }
    assert!(is_manifold_solid(&b).unwrap());
    assert_eq!(regions(&b, None).unwrap().len(), 2, "not one piece");
    let v = volume(&k, &mut b);
    assert!(
        (v - closed).abs() <= 1e-7 * closed,
        "{v} vs closed form {closed}"
    );
}

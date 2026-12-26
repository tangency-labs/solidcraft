//! Blend refusals as data (`SolidError::BlendRefused`, `blend::blend_refusal`) and the
//! tangent chain query, each beside a case the kernel builds.
//!
//! - The tangent chain of a tabbed plate's R2 corner arc (#2176's plate): the arc runs on
//!   tangentially into the straight top edge and the tab's side, and from them into the other
//!   corner arc and side; the tab's sides end where they meet the R25 rim at an angle. A box
//!   edge runs on into nothing.
//! - An edge whose faces meet tangentially all along it (the plate's seam where a corner's
//!   cylinder runs into a flat side) has no blend: `EdgeNotBlendable { reason: Smooth }`,
//!   status `SM_ERR_INVALID_INPUT` as before.
//! - A round too small to change the part: across a
//!   crease whose faces turn by delta, a round of radius r lies r (sec(delta/2) - 1) inside
//!   the edge; below the edge's tolerance it is refused with the smallest radius that rounds
//!   it, tolerance / (sec(delta/2) - 1).
//! - A variable round of a closed edge (a cylinder's rim) whose law's end radii differ by the
//!   body's intersection tolerance or more: `LawEndsApart`, its two balls at the one vertex
//!   not one; within the tolerance, and on an open edge, no refusal.
//! - A setback asked for that does not fit on the corner's edges, or stops short of where the
//!   rails cross (#2310's box corner): `SetbackTooLong { largest }`, `SetbackTooShort { least }`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::blend::blend_refusal::{
    chain_continuation, round_too_small, tangent_chain, BlendRefusal, NotBlendable,
    SetbackTooLongWhy, SetbackTooShortWhy, SetbackUncertifiedWhy,
};
use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::blend::fillet_executive::session::FilletSession;
use solidcore::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::curve::curve::Curve;
use solidcore::error::{SolidError, SM_ERR, SM_ERR_INVALID_INPUT};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::{create_arc, create_line_segment};
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::sweep::api_brep::create_linear_sweep;
use solidcore::topology::{edge, Brep, EdgeId, VertexId};
use std::f64::consts::PI;

/// A point on the plate's R2 corner arc at x > 0.
const CORNER: [f64; 3] = [3.414_213_56, 32.525_324_7, 2.0];
/// A point on the top R25 rim.
const RIM: [f64; 3] = [0.0, -25.0, 2.0];
/// A point on the seam where the corner's cylinder runs into the tab's flat side.
const SEAM: [f64; 3] = [4.0, 280.0 / 9.0, 1.0];

/// Every opt-in fix on, then `set` applied.
fn kernel(set: impl FnOnce(&mut UpstreamFixes)) -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    let mut f = UpstreamFixes::default();
    for &name in UpstreamFixes::NAMES {
        *f.flag_mut(name).unwrap() = true;
    }
    set(&mut f);
    k.fixes = f;
    k
}

/// The edge nearest `p`.
fn pick(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let q = Point3::new(p[0], p[1], p[2]);
    let mut best = (f64::INFINITY, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance < best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.unwrap()
}

fn line(a: (f64, f64), b: (f64, f64)) -> Curve {
    Curve::from(create_line_segment(Vec3::new(a.0, a.1, 0.0), Vec3::new(b.0, b.1, 0.0)).unwrap())
}

fn arc(c: (f64, f64), r: f64, from: f64, to: f64) -> Curve {
    Curve::from(
        create_arc(
            Vec3::new(c.0, c.1, 0.0),
            r,
            from.to_degrees(),
            to.to_degrees(),
        )
        .unwrap(),
    )
}

/// R25 disc with a tab (sides x = +-4, R2 corners, top y = 280/9 + 2), 2 thick (#2176).
fn plate(k: &mut Kernel) -> Brep {
    let t = det::acos(4.0_f64 / 25.0);
    let y = (625.0_f64 - 16.0).sqrt();
    let cy = 280.0 / 9.0;
    let curves = [
        arc((0.0, 0.0), 25.0, PI - t - 2.0 * PI, t),
        line((4.0, y), (4.0, cy)),
        arc((2.0, cy), 2.0, 0.0, PI / 2.0),
        line((2.0, cy + 2.0), (-2.0, cy + 2.0)),
        arc((-2.0, cy), 2.0, PI / 2.0, PI),
        line((-4.0, cy), (-4.0, y)),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 2.0, true).unwrap()
}

/// The slope of [`crease`]'s second floor face: its faces turn by `atan(SLOPE)` across the
/// edge at x = 10.
const SLOPE: f64 = 0.0875;

/// A 20 x 10 block, 5 thick, whose floor turns up by `atan(SLOPE)` (5.0 degrees) at x = 10:
/// the profile (0, 0), (10, 0), (20, 10 SLOPE), (20, 10), (0, 10) swept along z.
fn crease(k: &mut Kernel) -> Brep {
    let curves = [
        line((0.0, 0.0), (10.0, 0.0)),
        line((10.0, 0.0), (20.0, 10.0 * SLOPE)),
        line((20.0, 10.0 * SLOPE), (20.0, 10.0)),
        line((20.0, 10.0), (0.0, 10.0)),
        line((0.0, 10.0), (0.0, 0.0)),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 5.0, true).unwrap()
}

/// The z of both ends of `e`.
fn end_heights(b: &Brep, e: EdgeId) -> [f64; 2] {
    let at = |v: Option<VertexId>| b.vertex(v.unwrap()).unwrap().point.z;
    [
        at(edge::start_vertex(b, e).unwrap()),
        at(edge::end_vertex(b, e).unwrap()),
    ]
}

/// The corner arc's chain is the tab's five top edges: both corner arcs, the straight top
/// and both sides, each on the top face; the rim, which meets the sides at an angle, is not
/// in it.
#[test]
fn the_corner_arc_runs_on_round_the_tab() {
    let mut k = kernel(|_| {});
    let mut b = plate(&mut k);
    let arc = pick(&k, &b, CORNER);
    let chain = tangent_chain(&k, &mut b, &[arc], 0.5_f64.to_radians()).unwrap();
    assert_eq!(chain.len(), 5, "{chain:?}");
    assert_eq!(chain[0], arc);
    for &e in &chain {
        assert_eq!(
            end_heights(&b, e),
            [2.0, 2.0],
            "edge {e:?} is off the top face"
        );
    }
    let tab = [
        [4.0, 29.0, 2.0],
        [0.0, 280.0 / 9.0 + 2.0, 2.0],
        [-3.414_213_56, 32.525_324_7, 2.0],
        [-4.0, 29.0, 2.0],
    ];
    for p in tab {
        assert!(chain.contains(&pick(&k, &b, p)), "{p:?} not in the chain");
    }
    assert!(!chain.contains(&pick(&k, &b, RIM)));
    // the chain of any of its edges is the same five
    let side = pick(&k, &b, tab[3]);
    let again = tangent_chain(&k, &mut b, &[side, side], 0.5_f64.to_radians()).unwrap();
    assert_eq!(again.len(), 5);
    assert!(chain.iter().all(|e| again.contains(e)));
    // an angle that is no tangency is refused
    assert!(tangent_chain(&k, &mut b, &[arc], 0.0).is_err());
}

/// The corner arc alone runs on, at each of its ends, into an edge of the tab's chain that is
/// not among the edges given: the first of them is the chain's next edge, at one of the arc's
/// vertices; with every edge of the chain given, none. A tangency that is no angle between 0
/// and a right angle (0, not a number, a right angle) is refused, as the chain refuses it.
#[test]
fn the_corner_arc_runs_on_into_the_next_edge_of_its_chain() {
    let mut k = kernel(|_| {});
    let mut b = plate(&mut k);
    let arc = pick(&k, &b, CORNER);
    let tangency = 0.5_f64.to_radians();
    let chain = tangent_chain(&k, &mut b, &[arc], tangency).unwrap();
    let (from, at, into) = chain_continuation(&k, &mut b, &[arc], tangency)
        .unwrap()
        .expect("the arc runs on into the tab's next edge");
    assert_eq!(from, arc);
    assert!(chain[1..].contains(&into), "{into:?} not in {chain:?}");
    let ends = [
        edge::start_vertex(&b, arc).unwrap(),
        edge::end_vertex(&b, arc).unwrap(),
    ];
    assert!(ends.contains(&Some(at)));
    assert_eq!(
        chain_continuation(&k, &mut b, &chain, tangency).unwrap(),
        None
    );
    for bad in [0.0, f64::NAN, 0.5 * PI] {
        assert!(
            chain_continuation(&k, &mut b, &[arc], bad).is_err(),
            "tangency {bad}"
        );
        assert!(chain_continuation(&k, &mut b, &[], bad).is_err(), "{bad}");
    }
}

/// A box edge runs on into no other: the edges at its ends turn a right angle.
#[test]
fn a_box_edge_is_its_own_chain() {
    let mut k = kernel(|_| {});
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let e = pick(&k, &b, [5.0, 0.0, 0.0]);
    assert_eq!(
        tangent_chain(&k, &mut b, &[e], 0.5_f64.to_radians()).unwrap(),
        vec![e]
    );
}

/// A circular rim split into a thousand exact arcs is one tangent chain. The chain grouping
/// labels every rim edge alike, and a seed expands in the topology's edge order: the previous
/// arc at the start vertex, then the next arc at the end vertex, outwards from both sides.
#[test]
fn a_thousand_edge_rim_preserves_chain_labels_and_order() {
    const EDGES: usize = 1_000;
    const HEIGHT: f64 = 2.0;
    let mut k = kernel(|_| {});
    let curves: Vec<_> = (0..EDGES)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / EDGES as f64;
            let b = 2.0 * PI * (i + 1) as f64 / EDGES as f64;
            arc((0.0, 0.0), 25.0, a, b)
        })
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut b = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, 1.0), HEIGHT, true).unwrap();
    let mut rim: Vec<EdgeId> = solidcore::topology::brep::p1::edges(&b, None)
        .unwrap()
        .into_iter()
        .filter(|&e| end_heights(&b, e) == [HEIGHT, HEIGHT])
        .collect();
    assert_eq!(
        rim.len(),
        EDGES,
        "the cap must have one edge per profile arc"
    );
    rim.sort_by_key(|&e| {
        let at = b
            .vertex(edge::start_vertex(&b, e).unwrap().unwrap())
            .unwrap()
            .point;
        let angle = det::atan2(at.y, at.x).rem_euclid(2.0 * PI);
        (angle * 1_000_000_000.0).round() as u64
    });
    let tangency = 0.5_f64.to_radians();
    let labels = solidcore::blend::blend_refusal::chains_among(&k, &mut b, &rim, tangency).unwrap();
    assert_eq!(labels, vec![0; EDGES]);

    let chain = tangent_chain(&k, &mut b, std::slice::from_ref(&rim[0]), tangency).unwrap();
    let mut expected = vec![rim[0]];
    let neighbours = |e: EdgeId| {
        let i = rim.iter().position(|&candidate| candidate == e).unwrap();
        [rim[(i + EDGES - 1) % EDGES], rim[(i + 1) % EDGES]]
    };
    let mut next = 0;
    let mut seen = std::collections::HashSet::from([rim[0]]);
    while let Some(&e) = expected.get(next) {
        next += 1;
        for f in neighbours(e) {
            if seen.insert(f) {
                expected.push(f);
            }
        }
    }
    assert_eq!(chain, expected);
}

/// The seam where the corner's cylinder runs into the tab's flat side has no blend: its faces
/// meet tangentially all along it. The arc beside it prepares.
#[test]
fn an_edge_between_tangent_faces_has_no_blend() {
    let mut k = kernel(|_| {});
    let mut b = plate(&mut k);
    let seam = pick(&k, &b, SEAM);
    let arc = pick(&k, &b, CORNER);
    let circular = [FilletSurfaceGeneratorType::Circular];
    {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        let err = s
            .prepare_per_edge_constant_radius(&mut k, &[arc, seam], &[0.5], &circular, 1, 1.0)
            .unwrap_err();
        assert_eq!(
            err,
            SolidError::BlendRefused {
                operation: "blend::fillet_executive::session::edge_refusals",
                code: SM_ERR_INVALID_INPUT,
                refusal: BlendRefusal::EdgeNotBlendable {
                    edge: seam,
                    reason: NotBlendable::Smooth,
                },
            }
        );
        assert_eq!(err.sm_status(), Some(SM_ERR_INVALID_INPUT));
    }
    {
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(&mut k, &[arc], &[0.5], &circular, 1, 1.0)
            .unwrap();
        assert!(matches!(
            s.blendable_edgeuse(&k, seam),
            Err(SolidError::BlendRefused {
                refusal: BlendRefusal::EdgeNotBlendable {
                    reason: NotBlendable::Smooth,
                    ..
                },
                ..
            })
        ));
    }
}

/// The crease's faces turn by atan(SLOPE): a round of radius r lies r (sec(turn/2) - 1)
/// inside the edge. One whose depth is below the edge's tolerance is refused with the
/// smallest radius that rounds it; that radius, a hair more, is not; a round of 0.5 builds.
#[test]
fn a_round_within_the_tolerance_of_its_edge_is_refused() {
    let turn = det::atan(SLOPE);
    let reach = 1.0 / det::cos(0.5 * turn) - 1.0;
    let mut k = kernel(|_| {});
    let mut b = crease(&mut k);
    let e = pick(&k, &b, [10.0, 0.0, 2.5]);
    let tolerance = b.edge(e).unwrap().tolerance.max(b.tolerance());
    let smallest = tolerance / reach;
    let small = 0.5 * smallest;
    let Some(BlendRefusal::RoundTooSmall {
        edge,
        turn: found,
        tolerance: tol,
        smallest_radius,
    }) = round_too_small(&k, &mut b, e, small).unwrap()
    else {
        panic!("not refused");
    };
    assert_eq!(edge, e);
    assert!((found - turn).abs() <= 1e-12, "turn {found}, atan {turn}");
    assert_eq!(tol, tolerance);
    assert!(
        (smallest_radius - smallest).abs() <= 1e-9 * smallest,
        "{smallest_radius} {smallest}"
    );
    assert_eq!(
        round_too_small(&k, &mut b, e, 1.001 * smallest).unwrap(),
        None
    );
    // through the preparation, with the fix: refused, the status SM_ERR
    {
        let circular = [FilletSurfaceGeneratorType::Circular];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        let err = s
            .prepare_per_edge_constant_radius(&mut k, &[e], &[small], &circular, 1, 1.0)
            .unwrap_err();
        assert!(
            matches!(
                err,
                SolidError::BlendRefused {
                    code: SM_ERR,
                    refusal: BlendRefusal::RoundTooSmall { .. },
                    ..
                }
            ),
            "{err:?}"
        );
    }
    let faces = b.face_list().len();
    fillet_edges(&mut k, &mut b, &[e], 0.5, 1, 1, 1.0).unwrap();
    assert_eq!(b.face_list().len(), faces + 1);
}

/// Per edge of `b`: its tolerance and which of its edge uses have a UV trim curve.
fn trims_and_tolerances(b: &Brep) -> Vec<(f64, Vec<bool>)> {
    let edges = solidcore::topology::brep::p1::edges(b, None).unwrap();
    edges
        .iter()
        .map(|&e| {
            let r = b.edge(e).unwrap();
            let trims = r
                .edgeuses
                .iter()
                .map(|&eu| b.edgeuse(eu).unwrap().uv_trim_curve.is_some())
                .collect();
            (r.tolerance, trims)
        })
        .collect()
}

/// The too-small check is a query: a round it refuses leaves the body as it was. Its
/// evaluations build the UV trim curves an edge use lacks and refit the edge's tolerance;
/// on the plate, ten of its 46 edge uses without one got one from the check alone, which
/// on the caller's body moved every later result (#2718's sweep: edge tolerances of 1.03e-5
/// where upstream keeps 1e-5).
#[test]
fn a_round_refused_as_too_small_leaves_the_body_as_it_was() {
    let mut k = kernel(|_| {});
    let mut b = plate(&mut k);
    let edges = solidcore::topology::brep::p1::edges(&b, None).unwrap();
    let mut refused = 0;
    for &e in &edges {
        let before = trims_and_tolerances(&b);
        // the session's preparation: the API's own floor (8 tolerances) is above the
        // smallest radius of a right-angle edge (tolerance / (sec(pi/4) - 1))
        let circular = [FilletSurfaceGeneratorType::Circular];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        let err = s
            .prepare_per_edge_constant_radius(&mut k, &[e], &[1e-6], &circular, 1, 1.0)
            .unwrap_err();
        drop(s);
        if matches!(
            err,
            SolidError::BlendRefused {
                refusal: BlendRefusal::RoundTooSmall { .. },
                ..
            }
        ) {
            refused += 1;
            assert_eq!(
                before,
                trims_and_tolerances(&b),
                "edge {e:?}: the refused round changed the body"
            );
        }
    }
    assert!(refused >= 10, "{refused} refused");
}

/// A variable round of a closed edge ends twice at its one vertex: a law whose end radii
/// differ by the body's intersection tolerance or more has two balls there that are not one,
/// and is refused before the trace, naming the edge, both radii and the tolerance; one whose
/// radii differ by less is left to the trace. On a cylinder's top rim (r 5, h 10) through the
/// kernel's query, and through `variable_radius_fillet` (the session's one-law preparation),
/// which leaves the body as it was. An open edge has two ends, and no such refusal.
#[test]
fn a_closed_edge_s_law_ending_at_another_radius_is_refused() {
    use solidcore::blend::blend_refusal::law_ends_apart;
    use solidcore::blend::fillet_executive::api::variable_radius_fillet;
    use solidcore::blend::fillet_standard_solver::p1::FilletLaw;
    use solidcore::topology::vertex::corner::xsect_tol_3d_of_brep;
    let mut k = kernel(|_| {});
    let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    assert!(edge::is_closed(&b, rim).unwrap());
    let tol = xsect_tol_3d_of_brep(&k, &b);
    assert!(tol > 0.0 && tol < 1e-3, "{tol}");
    let apart = 1.0 + 2.0 * tol;
    let Some(BlendRefusal::LawEndsApart {
        edge,
        start_radius,
        end_radius,
        tolerance,
    }) = law_ends_apart(&k, &b, rim, &FilletLaw::linear(1.0, apart, None)).unwrap()
    else {
        panic!("not refused");
    };
    assert_eq!((edge, start_radius, tolerance), (rim, 1.0, tol));
    assert!(
        (end_radius - apart).abs() <= 4.0 * f64::EPSILON * apart,
        "{end_radius}"
    );
    let within = FilletLaw::linear(1.0, 1.0 + 0.5 * tol, None);
    assert_eq!(law_ends_apart(&k, &b, rim, &within).unwrap(), None);
    let mut boxed = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let open = pick(&k, &boxed, [5.0, 0.0, 0.0]);
    let law = FilletLaw::linear(1.0, 0.5, None);
    assert_eq!(law_ends_apart(&k, &boxed, open, &law).unwrap(), None);
    let faces = boxed.face_list().len();
    variable_radius_fillet(&mut k, &mut boxed, &[open], 1.0, 0.5, 1, 1).unwrap();
    assert_eq!(boxed.face_list().len(), faces + 1);
    // through the session's one-law preparation: refused, status SM_ERR, the body unchanged
    let (faces, before) = (b.face_list().len(), volume(&k, &mut b));
    let err = variable_radius_fillet(&mut k, &mut b, &[rim], 1.0, 0.5, 1, 1).unwrap_err();
    assert!(
        matches!(
            err,
            SolidError::BlendRefused {
                code: SM_ERR,
                refusal: BlendRefusal::LawEndsApart { edge, .. },
                ..
            } if edge == rim
        ),
        "{err:?}"
    );
    assert_eq!((b.face_list().len(), volume(&k, &mut b)), (faces, before));
}

#[test]
fn a_setback_asked_that_does_not_fit_or_stops_short_is_refused() {
    let at = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let corner = Point3::new(60.0, 40.0, 20.0);
    let run = |setback: f64| -> (Result<(), SolidError>, VertexId) {
        let mut k = kernel(|f| {
            f.fillet_exact_round_classes = false;
        });
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let edges: Vec<EdgeId> = at.iter().map(|&p| pick(&k, &b, p)).collect();
        let v = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
            .unwrap();
        let xs = vec![FilletSurfaceGeneratorType::Circular; 3];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(&mut k, &edges, &[5.0; 3], &xs, 1, 1.0)
            .unwrap();
        s.add_set_back_vertex(v);
        s.set_set_back_fill(v, setback, 0.0, false);
        s.create_corners(&k, None).unwrap();
        for c in s.fillet_corners().unwrap() {
            if s.corner(c).unwrap().vertex == Some(v) {
                s.set_corner_setback(c, setback).unwrap();
            }
        }
        (s.do_filleting(&mut k, None), v)
    };
    // the upright edge, 20 long, is the shortest: its bound is open (a setback of 20 would leave
    // its round no length), so the refusal names 20 less a thousand of its tolerances
    let tol = {
        let mut k = kernel(|_| {});
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        edge::tolerance(&b, pick(&k, &b, at[2])).unwrap()
    };
    let want = 20.0 - 1000.0 * tol;
    let (r, v) = run(20.0);
    let err = r.unwrap_err();
    assert_eq!(err.sm_status(), Some(SM_ERR));
    let named = match err {
        SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    vertex,
                    largest,
                    why: SetbackTooLongWhy::Overlap,
                },
            ..
        } if vertex == v => largest,
        other => panic!("{other:?}"),
    };
    assert!((named - want).abs() <= 1e-12, "{named} against {want}");
    // the named size builds; just above it is refused by the same test
    run(named).0.unwrap();
    match run(named + 1e-9).0 {
        Err(SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    why: SetbackTooLongWhy::Overlap,
                    ..
                },
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    let (r, v) = run(0.0);
    let err = r.unwrap_err();
    assert!(
        matches!(
            err,
            SolidError::BlendRefused {
                refusal: BlendRefusal::SetbackTooShort {
                    vertex,
                    least,
                    why: SetbackTooShortWhy::RailsCross,
                },
                ..
            } if vertex == v && (least - 5.0).abs() <= 1e-9
        ),
        "{err:?}"
    );
    run(8.0).0.unwrap();
}

/// The top corner of a `size` box, its three edges rounded at `radii` (along x, y and z) and,
/// where `asked`, set back that far: the filleting's result, the setback it names and the
/// corner's vertex.
fn box_corner_rounded(
    size: [f64; 3],
    radii: [f64; 3],
    asked: Option<f64>,
) -> (Result<(), SolidError>, f64, VertexId) {
    let [x, y, z] = size;
    let mut k = kernel(|_| {});
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), x, y, z).unwrap();
    let edges: Vec<EdgeId> = [[0.5 * x, y, z], [x, 0.5 * y, z], [x, y, 0.5 * z]]
        .iter()
        .map(|&p| pick(&k, &b, p))
        .collect();
    let corner = Point3::new(x, y, z);
    let v = b
        .vertices()
        .ids()
        .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
        .unwrap();
    let xs = vec![FilletSurfaceGeneratorType::Circular; 3];
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_per_edge_constant_radius(&mut k, &edges, &radii, &xs, 1, 1.0)
        .unwrap();
    if let Some(asked) = asked {
        s.set_set_back_fill(v, asked, 0.0, false);
    }
    s.create_corners(&k, None).unwrap();
    let result = s.do_filleting(&mut k, None);
    (result, s.fit_setback(), v)
}

/// Rounds of 2, 3 and 4 at a box corner: the rule's setbacks, max(1.5 r, crossing + r / 4),
/// are 4.5, 4.75 and 6, and their fill is convex only from 1.056 times them (`certified_scale`'s
/// own test, which also holds them there and finds no scale). The box's edges are 5, 5.5 and 7
/// long, so less the quarter radius kept free they are exactly the rule's setbacks: each fits
/// and none can grow. No setback is certified: refused at the corner's vertex, naming none.
#[test]
fn a_box_corner_with_no_room_for_a_convex_fill_is_refused_at_its_vertex() {
    let (result, fit, v) = box_corner_rounded([5.0, 5.5, 7.0], [2.0, 3.0, 4.0], None);
    let err = result.unwrap_err();
    assert_eq!(err.sm_status(), Some(SM_ERR));
    assert_eq!(fit, 0.0);
    assert!(
        matches!(
            err,
            SolidError::BlendRefused {
                refusal: BlendRefusal::SetbackUncertified {
                    vertex,
                    why: SetbackUncertifiedWhy::ConvexFill,
                },
                ..
            } if vertex == v
        ),
        "{err:?}"
    );
}

/// Rounds of 3 at a box corner asked a setback of 3.5: the fill is convex only from 3.5595
/// (1.017 times it, `issue_2365_nxn_setback_corners`), and the upright edge is 3.55 long. The
/// setback asked fits there, the one that builds does not: refused at the corner's vertex,
/// naming none.
#[test]
fn a_setback_that_builds_only_past_its_edge_is_refused_at_its_vertex() {
    let (result, fit, v) = box_corner_rounded([40.0, 30.0, 3.55], [3.0; 3], Some(3.5));
    let err = result.unwrap_err();
    assert_eq!(err.sm_status(), Some(SM_ERR));
    assert_eq!(fit, 0.0);
    assert!(
        matches!(
            err,
            SolidError::BlendRefused {
                refusal: BlendRefusal::SetbackUncertified {
                    vertex,
                    why: SetbackUncertifiedWhy::PastRoom,
                },
                ..
            } if vertex == v
        ),
        "{err:?}"
    );
}

/// A setback asked with an ease past where a far corner cuts a round (#2835). The box's top
/// corner (60, 40, 50) is rounded 5 on its three edges and set back with an ease of 1, and the
/// top front edge is rounded too: at (60, 0, 50) the right edge's round turns at the unrounded
/// upright, a Mitre, whose rails cross at (55, 5, 50). The right edge's round is cut there,
/// 35 along it from the corner, short of its 40 of room. Asked 37: `SetbackTooLong` naming 35
/// less the ease and the fit margin (a thousand of the edge's tolerances); asked that, with
/// the same ease, the corner builds.
#[test]
fn a_setback_asked_past_a_far_cut_names_the_largest_with_its_ease() {
    let at = [
        [30.0, 40.0, 50.0],
        [60.0, 20.0, 50.0],
        [60.0, 40.0, 25.0],
        [30.0, 0.0, 50.0],
    ];
    let corner = Point3::new(60.0, 40.0, 50.0);
    let run = |setback: f64| -> (Result<(), SolidError>, VertexId, f64) {
        let mut k = kernel(|_| {});
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 50.0).unwrap();
        let edges: Vec<EdgeId> = at.iter().map(|&p| pick(&k, &b, p)).collect();
        let tol = edge::tolerance(&b, edges[1]).unwrap();
        let v = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
            .unwrap();
        let xs = vec![FilletSurfaceGeneratorType::Circular; 4];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(&mut k, &edges, &[5.0; 4], &xs, 1, 1.0)
            .unwrap();
        s.set_set_back_fill(v, setback, 1.0, false);
        s.create_corners(&k, None).unwrap();
        (s.do_filleting(&mut k, None), v, tol)
    };
    let (r, v, tol) = run(37.0);
    let want = 35.0 - 1.0 - 1000.0 * tol;
    let largest = match r {
        Err(SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    vertex,
                    largest,
                    why: SetbackTooLongWhy::PastRails,
                },
            ..
        }) if vertex == v => largest,
        other => panic!("{other:?}"),
    };
    assert!((largest - want).abs() <= 1e-9, "{largest} against {want}");
    run(largest).0.unwrap();
}

/// #13649: the corner above asked past the right edge's room, 40 (its length: the Mitre at its
/// far vertex sets nothing back), with an ease of 1. The room allows 40 less the ease and the
/// fit margin, but the far Mitre cuts the right edge's round at 35, so the refusal names the
/// lesser bound, 35 less the ease and the fit margin, as asked 37 does; main named the room's
/// from the overlap check before the trace. The size named is the one the test above names
/// and builds.
#[test]
fn a_setback_asked_past_its_room_names_a_far_cut_short_of_it() {
    let at = [
        [30.0, 40.0, 50.0],
        [60.0, 20.0, 50.0],
        [60.0, 40.0, 25.0],
        [30.0, 0.0, 50.0],
    ];
    let corner = Point3::new(60.0, 40.0, 50.0);
    let run = |setback: f64| -> (Result<(), SolidError>, VertexId, f64) {
        let mut k = kernel(|_| {});
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 50.0).unwrap();
        let edges: Vec<EdgeId> = at.iter().map(|&p| pick(&k, &b, p)).collect();
        let tol = edge::tolerance(&b, edges[1]).unwrap();
        let v = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
            .unwrap();
        let xs = vec![FilletSurfaceGeneratorType::Circular; 4];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(&mut k, &edges, &[5.0; 4], &xs, 1, 1.0)
            .unwrap();
        s.set_set_back_fill(v, setback, 1.0, false);
        s.create_corners(&k, None).unwrap();
        (s.do_filleting(&mut k, None), v, tol)
    };
    for asked in [40.0, 45.0] {
        let (r, v, tol) = run(asked);
        let want = 35.0 - 1.0 - 1000.0 * tol;
        let largest = match r {
            Err(SolidError::BlendRefused {
                refusal:
                    BlendRefusal::SetbackTooLong {
                        vertex,
                        largest,
                        why: SetbackTooLongWhy::PastRails,
                    },
                ..
            }) if vertex == v => largest,
            other => panic!("asked {asked}: {other:?}"),
        };
        assert!(
            (largest - want).abs() <= 1e-9,
            "asked {asked}: {largest} against {want}"
        );
    }
}

/// #13649: two Setback corners asked setbacks that overlap on the edge they share are still
/// refused before the trace (no far cut changes a claim between two setbacks). The box
/// 60 x 40 x 40 rounded 5 on its back top edge (60 long) and on the two other edges at each of
/// its ends, asked 35 at (60, 40, 40) and 30 at (0, 40, 40): `Overlap` at either corner, naming
/// 60 less the other's setback and the fit margin (every other edge there is 40 long).
#[test]
fn two_setbacks_that_overlap_on_their_edge_are_refused_before_the_trace() {
    let at = [
        [30.0, 40.0, 40.0],
        [60.0, 20.0, 40.0],
        [60.0, 40.0, 20.0],
        [0.0, 20.0, 40.0],
        [0.0, 40.0, 20.0],
    ];
    let mut k = kernel(|_| {});
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 40.0).unwrap();
    let edges: Vec<EdgeId> = at.iter().map(|&p| pick(&k, &b, p)).collect();
    let tol = edge::tolerance(&b, edges[0]).unwrap();
    let vertex = |p: Point3| {
        b.vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point.distance(p) < 1e-9)
            .unwrap()
    };
    let (v1, v2) = (
        vertex(Point3::new(60.0, 40.0, 40.0)),
        vertex(Point3::new(0.0, 40.0, 40.0)),
    );
    let xs = vec![FilletSurfaceGeneratorType::Circular; 5];
    let mut s = FilletSession::new(&mut k, &mut b).unwrap();
    s.prepare_per_edge_constant_radius(&mut k, &edges, &[5.0; 5], &xs, 1, 1.0)
        .unwrap();
    s.set_set_back_fill(v1, 35.0, 0.0, false);
    s.set_set_back_fill(v2, 30.0, 0.0, false);
    s.create_corners(&k, None).unwrap();
    match s.do_filleting(&mut k, None) {
        Err(SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    vertex,
                    largest,
                    why: SetbackTooLongWhy::Overlap,
                },
            ..
        }) => {
            let want = if vertex == v1 { 30.0 } else { 35.0 };
            assert!(vertex == v1 || vertex == v2, "{vertex:?}");
            assert!(
                (largest - (60.0 - want - 1000.0 * tol)).abs() <= 1e-9,
                "{largest} at {vertex:?}"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// #3145: at an N x N corner (the vertex named set back, no fill asked) a setback set on the
/// corner that leaves an edge no length is refused by the overlap test, naming the shortest
/// edge's length less a thousand of its tolerances (its bound is open); set that, the corner
/// builds, and just above it is refused by the same test.
#[test]
fn an_n_by_n_setback_that_overlaps_names_the_open_bound_less_the_margin() {
    let at = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let corner = Point3::new(60.0, 40.0, 20.0);
    let run = |setback: f64| -> (Result<(), SolidError>, VertexId, f64) {
        let mut k = kernel(|f| {
            f.fillet_exact_round_classes = false;
        });
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 20.0).unwrap();
        let edges: Vec<EdgeId> = at.iter().map(|&p| pick(&k, &b, p)).collect();
        let tol = edge::tolerance(&b, edges[2]).unwrap();
        let v = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point.distance(corner) < 1e-9)
            .unwrap();
        let xs = vec![FilletSurfaceGeneratorType::Circular; 3];
        let mut s = FilletSession::new(&mut k, &mut b).unwrap();
        s.prepare_per_edge_constant_radius(&mut k, &edges, &[5.0; 3], &xs, 1, 1.0)
            .unwrap();
        s.add_set_back_vertex(v);
        s.create_corners(&k, None).unwrap();
        for c in s.fillet_corners().unwrap() {
            if s.corner(c).unwrap().vertex == Some(v) {
                s.set_corner_setback(c, setback).unwrap();
            }
        }
        (s.do_filleting(&mut k, None), v, tol)
    };
    let (r, v, tol) = run(20.0);
    let want = 20.0 - 1000.0 * tol;
    let named = match r {
        Err(SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    vertex,
                    largest,
                    why: SetbackTooLongWhy::Overlap,
                },
            ..
        }) if vertex == v => largest,
        other => panic!("{other:?}"),
    };
    assert!((named - want).abs() <= 1e-12, "{named} against {want}");
    run(named).0.unwrap();
    match run(named + 1e-9).0 {
        Err(SolidError::BlendRefused {
            refusal:
                BlendRefusal::SetbackTooLong {
                    why: SetbackTooLongWhy::Overlap,
                    ..
                },
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
}

// #21435: the refusals before a round or chamfer is built solve the ball's sections along each
// blended edge. Where every section along the edge is one section moved rigidly along it (a
// straight edge between planes, a rim between coaxial faces) and its rails stay inside both
// faces' natural domains, the regularity check proves the whole interval from a single midpoint
// section solve (with convex-hull domain enclosure), the cut check lifts one cached midpoint
// section across all 32 stations, and the break-through check reuses that cached midpoint
// section for its band events and stations. The counts are of `ball_section_at`'s solves.
fn pick_near_edge(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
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

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-7, &attrs).unwrap()
}

/// Blends the edges through `at` by `r` (`xsect` 1 a round, 0 a chamfer): the ball sections
/// solved, and the volume built.
fn blend(k: &mut Kernel, mut b: Brep, at: &[Point3], r: f64, xsect: u32) -> (u64, f64) {
    let edges: Vec<EdgeId> = at.iter().map(|&q| pick_near_edge(k, &b, q)).collect();
    k.work_counters.reset();
    let mut session = FilletSession::new(k, &mut b).unwrap();
    session
        .prepare_constant_radius_edges(k, &edges, r, xsect, 2, 0.0)
        .unwrap();
    let done = session.do_fillet(k);
    assert!(done.is_ok(), "{done:?}: {}", session.error_info().comment);
    drop(session);
    let sections = k.work_counters.ball_sections();
    (sections, volume(k, &mut b))
}

fn block(k: &mut Kernel) -> Brep {
    create_box(k, Point3::ZERO, 40.0, 30.0, 20.0).unwrap()
}

/// A 40 x 30 x 20 block's top front edge rounded r 2 and chamfered 2: a straight edge between
/// planes. Translational symmetry solves one midpoint section for `ball_is_regular` (certified
/// over the full edge interval) and one cached midpoint section for `band_sections`, lifted
/// rigidly to all 32 cut-check stations (`1 + 1 = 2`; 64 after #21435, 148 before).
#[test]
fn a_block_edge_skips_the_search_between_its_stations() {
    for (xsect, lost) in [(1, (1.0 - PI / 4.0) * 4.0), (0, 2.0)] {
        let mut k = Kernel::default();
        let b = block(&mut k);
        let (sections, v) = blend(&mut k, b, &[Point3::new(20.0, 0.0, 20.0)], 2.0, xsect);
        let want = 24000.0 - 40.0 * lost;
        assert!(
            (v - want).abs() <= 1e-9 * want,
            "xsect {xsect}: {v} vs {want}"
        );
        assert_eq!(sections, 1 + 1, "xsect {xsect}");
    }
}

/// A cylinder r 5, h 10, its top rim rounded r 1: a circle between a plane square to its axis
/// and a coaxial cylinder, every section the first turned about the axis. Rotational symmetry
/// solves one midpoint section for `ball_is_regular` and one for `band_sections` (`1 + 1 = 2`;
/// 64 after #21435, 148 before).
#[test]
fn a_cylinder_rim_skips_the_search_between_its_stations() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let (sections, v) = blend(&mut k, b, &[Point3::new(0.0, 5.0, 10.0)], 1.0, 1);
    // Pappus: the corner's area (1 - pi/4) at its centroid's radius 5 - (10 - 3 pi)/(12 - 3 pi)
    let pi = PI;
    let rho = 5.0 - (10.0 - 3.0 * pi) / (12.0 - 3.0 * pi);
    let want = pi * 250.0 - (1.0 - pi / 4.0) * 2.0 * pi * rho;
    assert!((v - want).abs() <= 1e-7 * want, "{v} vs {want}");
    assert_eq!(sections, 1 + 1);
}

/// A boss r 5 on a 30 x 30 x 5 plate, its root rounded r 1: a concave circle between the
/// plate's top and the coaxial boss. No cut or break-through check runs for a concave edge:
/// rotational symmetry solves one midpoint section for `ball_is_regular`, plus one rollover
/// probe section at the boss cylinder's smooth seam (`1 + 1 = 2`; 33 after #21435, 117 before).
#[test]
fn a_boss_root_skips_the_search_between_its_stations() {
    let mut k = Kernel::default();
    let plate = create_box(&mut k, Point3::new(-15.0, -15.0, 0.0), 30.0, 30.0, 5.0).unwrap();
    let boss = create_cylinder(&mut k, Point3::new(0.0, 0.0, 5.0), 5.0, 5.0).unwrap();
    let b = boolean_union(&mut k, plate, boss).unwrap();
    let (sections, _) = blend(&mut k, b, &[Point3::new(5.0, 0.0, 5.0)], 1.0, 1);
    assert_eq!(sections, 1 + 1);
}

/// The block over a pocket cut up from below to 5 under its top: the pocket's faces share no
/// edge with the blended faces, so the break-through check judges the round's sections too.
/// Translational symmetry solves one midpoint section for `ball_is_regular` and one cached
/// midpoint section for `band_sections`; `band_breaks_through` reuses that cached midpoint
/// section for both `band_with_events` and all 32 + event-interval stations (`1 + 1 + 0 = 2`;
/// 66 after #21435, 182 before).
#[test]
fn the_break_through_check_reuses_the_cut_check_s_sections() {
    let mut k = Kernel::default();
    let b = block(&mut k);
    let pocket = create_box(&mut k, Point3::new(5.0, 5.0, -1.0), 30.0, 20.0, 16.0).unwrap();
    let b = boolean_difference(&mut k, b, pocket).unwrap();
    let (sections, v) = blend(&mut k, b, &[Point3::new(20.0, 0.0, 20.0)], 2.0, 1);
    let want = 24000.0 - 30.0 * 20.0 * 15.0 - 40.0 * (1.0 - PI / 4.0) * 4.0;
    assert!((v - want).abs() <= 1e-9 * want, "{v} vs {want}");
    // 1 for ball_is_regular, 1 cached midpoint for band_sections reused by band_breaks_through
    // (0 extra); was 66 (32 + 32 + 2) after #21435 and 182 (116 + 32 + 34) before.
    assert_eq!(sections, 1 + 1);
}

/// A 40 x 40 x 10 plate with 3 x 3 holes r 2, every top rim rounded 0.5: 2 section solves a
/// rim (`1` in `ball_is_regular` + `1` in `band_sections`, `2 * 9 = 18`; 64 a rim after
/// #21435, 148 a rim before).
#[test]
fn hole_rims_skip_the_search_between_their_stations() {
    let n = 3;
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 40.0, 40.0, 10.0).unwrap();
    let mut rims = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (8.0 + 12.0 * f64::from(i), 8.0 + 12.0 * f64::from(j));
            let hole = create_cylinder(&mut k, Point3::new(x, y, -1.0), 2.0, 12.0).unwrap();
            b = boolean_difference(&mut k, b, hole).unwrap();
            rims.push(Point3::new(x + 2.0, y, 10.0));
        }
    }
    let (sections, _) = blend(&mut k, b, &rims, 0.5, 1);
    assert_eq!(sections, 2 * rims.len() as u64);
}

/// #25320: a sharp notch corner's round crosses the cylinder/boss's G1 seam.
/// Expected volumes are the issue's independent Green-theorem arc integrals,
/// multiplied by the notch depth 2, rather than measurements of this construction.
#[test]
fn notch_round_crosses_tangent_boss_seam() {
    let mut k = kernel(|_| {});
    let cy = det::sqrt(24.0_f64 * 24.0 - 7.0 * 7.0);
    let t = det::atan2(cy, 7.0);
    let tx = 20.0 * 7.0 / 24.0;
    let ty = 20.0 * cy / 24.0;
    let curves = [
        line((3.0, 24.0), (3.0, cy)),
        arc((7.0, cy), 4.0, PI, PI + t),
        line((tx, ty), (0.75 * tx, 0.75 * ty)),
        arc((0.0, 0.0), 15.0, t, PI - t),
        line((-0.75 * tx, 0.75 * ty), (-tx, ty)),
        arc((-7.0, cy), 4.0, -t, 0.0),
        line((-3.0, cy), (-3.0, 24.0)),
        line((-3.0, 24.0), (3.0, 24.0)),
    ];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let boss = create_linear_sweep(&mut k, &refs, Vec3::new(0.0, 0.0, -1.0), 20.0, true).unwrap();
    let cylinder = create_cylinder(&mut k, Point3::new(0.0, 0.0, -20.0), 20.0, 20.0).unwrap();
    let body = boolean_union(&mut k, cylinder, boss).unwrap();
    // For the near notch/cylinder intersection at angle a = t - S/20, the
    // notch centre is at a - alpha: the cosine rule gives cos(alpha) =
    // (20^2 + 21^2 - 4^2)/(2*20*21). The section does not depend on z.
    let alpha = det::acos(825.0 / 840.0);
    for (separation, radius, expected) in [
        (1.0, 0.5, 25663.545616668),
        (0.2, 0.5, 25663.549470859),
        (0.05, 0.5, 25663.554842475),
        (0.2, 0.3, 25663.585996346),
    ] {
        let angle = t - separation / 20.0;
        let centre_angle = angle - alpha;
        let notch = create_cylinder(
            &mut k,
            Point3::new(
                21.0 * det::cos(centre_angle),
                21.0 * det::sin(centre_angle),
                -2.0,
            ),
            4.0,
            2.0,
        )
        .unwrap();
        let mut rounded =
            boolean_difference(&mut k, body.clone_standing_for_self().unwrap(), notch).unwrap();
        let before = volume(&k, &mut rounded);
        assert!(
            (before - 25663.610291635).abs() < 1e-5,
            "S={separation}: unrounded volume {before}"
        );
        let e = pick(
            &k,
            &rounded,
            [20.0 * det::cos(angle), 20.0 * det::sin(angle), -1.0],
        );
        fillet_edges(&mut k, &mut rounded, &[e], radius, 1, 1, 1.0).unwrap();
        let after = volume(&k, &mut rounded);
        assert!(
            (after - expected).abs() < 1e-5,
            "S={separation}, r={radius}: rounded volume {after}, expected {expected}"
        );
        let validation = solidcore::topology::brep::validation::check_brep(
            &mut k,
            &mut rounded,
            solidcore::topology::brep::validation::CheckLevel::Level2,
        )
        .unwrap();
        assert!(
            validation.lines().is_empty(),
            "S={separation}, r={radius}: {validation:?}"
        );
    }
}

//! The tests of `query::tangent_edge` that build blends: they run above the blend layer.

use crate::blend::fillet_section::definition_box::definition_partials_over_box;
use crate::blend::fillet_section::definition_box::gn_def_face_of;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::span;
use crate::error::SolidError;
use crate::geom::interval_vector::cross;
use crate::geom::interval_vector::dot;
use crate::geom::interval_vector::norm;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Vec3;
use crate::query::tangent_edge::*;
use crate::topology::edge;
use crate::topology::Brep;
use crate::topology::EdgeId;

/// The procedural round's root edges, at kernel level, with the token already cancelled:
/// `Cancelled` on each.
#[test]
#[allow(clippy::unwrap_used)]
fn a_cancelled_procedural_round_decision_returns_cancelled() {
    let mut k = Kernel::default();
    let (mut b, edges) = circle_root_round(&mut k);
    let token = crate::kernel::CancelToken::new();
    token.cancel();
    k.set_cancel_token(token);
    assert!(!edges.is_empty());
    for e in edges {
        let r = tangent_all_along(&k, &mut b, e, 0.5_f64.to_radians());
        assert!(
            matches!(r, Err(SolidError::Cancelled { .. })),
            "{e:?}: {r:?}"
        );
    }
}

/// `wr698`'s `circle_root`: a plate with a pipe lying along it 4 degrees off x, sunk into it,
/// the root rounded r 2 by the ball's exact circle (an enclosed definition); the round's
/// edges along the root (not its ends, cross-sections at the plate's sides).
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn circle_root_round(k: &mut Kernel) -> (Brep, Vec<EdgeId>) {
    use crate::blend::fillet_executive::api::fillet_edges;
    use crate::boolean::api_brep::boolean_union;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::Point3;
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::query::api_queries::{edge_closest_point, get_edges};
    use crate::topology::face;
    let plate = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
    let mut pipe = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 10.0, 60.0).unwrap();
    let phi = 4.0_f64.to_radians();
    let place = Axis2Placement::new(
        Point3::new(0.0, 20.0, 16.0),
        Vec3::new(-det::sin(phi), 0.0, -det::cos(phi)),
        Vec3::new(0.0, 1.0, 0.0),
    );
    crate::topology::brep::p5::transform(k, &mut pipe, &place, None, false).unwrap();
    let mut b = boolean_union(k, plate, pipe).unwrap();
    let q = Point3::new(30.0, 29.2, 10.0);
    let root = get_edges(&b)
        .unwrap()
        .into_iter()
        .filter_map(|e| {
            edge_closest_point(k, &b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 1.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("the root edge")
        .0;
    fillet_edges(k, &mut b, &[root], 2.0, 1, 1, 1.0).unwrap();
    let rounds: Vec<_> = b
        .faces()
        .ids()
        .filter(|&f| {
            face::p2::surface(&b, f)
                .unwrap()
                .is_some_and(|s| s.procedural_blend().is_some())
        })
        .collect();
    assert!(!rounds.is_empty(), "the round is a definition");
    // the round's edges along the root, which runs along x (not its ends, cross-sections
    // at the plate's sides, which meet those square)
    let mut edges = Vec::new();
    for &f in &rounds {
        for e in face::p4::edges(&b, f, None, false, None).unwrap() {
            let t = edge::interval(&b, e).unwrap();
            let curve = edge::curve(&b, e).unwrap().expect("an edge curve");
            let x = |t: f64| curve.evaluate_point(k, t).unwrap().x;
            if (x(t.max()) - x(t.min())).abs() > 1.0 && !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    (b, edges)
}

/// `wr698`'s `circle_root` (a pipe's root on a plate rounded r 2 by the ball's exact
/// circle, a procedural blend whose definition is enclosed): on its edges along the root,
/// each piece's margin is bounded, halved where it is too loose, and both edges are
/// Tangent. Where the pipe's foot crosses its net's C1 quarter knot (u = 15.708,
/// multiplicity 2, near `s` = 87.22) the definition's feet box is taken cell by cell (the
/// C1-knot follow-up to tangency-labs/solidcraft#14284, a use of order 1), also where the
/// foot sits on the knot just outside the guesses' box and the one solve's contraction
/// reaches the line (tangency-labs/solidcraft#15183, edge 46 at `s` = 87.2234). Before
/// them, both edges were Undecided (pi, pi) at 87.04 with 3 parts not enclosed (#15005).
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
fn a_procedural_round_s_edges_carry_its_margin() {
    let mut k = Kernel::default();
    let (mut b, edges) = circle_root_round(&mut k);
    let half = 0.5_f64.to_radians();
    // every edge measured before anything is asserted, so a failure names them all
    let mut seen = Vec::new();
    for e in edges {
        let Some(pair) = Pair::of(&k, &mut b, e).unwrap() else {
            continue;
        };
        if pair.a.definition.is_none() && pair.c.definition.is_none() {
            continue;
        }
        let mut left = Vec::new();
        // a piece's margin, halved where it is too loose; the definition is enclosed on
        // every piece, the pipe's quarter knot included
        let mut stack: Vec<(f64, f64, u32)> = pieces(&pair.breaks)
            .into_iter()
            .map(|(a, b)| (a, b, 0))
            .collect();
        while let Some((s0, s1, depth)) = stack.pop() {
            let kind = pair.margin(&k, s0, s1).unwrap();
            // the diagnosis, built only where a piece fails (it costs as much as a margin)
            let why = || [&pair.a, &pair.c].map(|u| margin_why(&k, u, s0, s1));
            match kind {
                Margin::Bounded(m) if m < half => assert!(m > 0.0, "{e:?} [{s0}, {s1}]: {m}"),
                Margin::NotEnclosed if depth >= MAX_UNENCLOSED_SPLITS => {
                    left.push((s0, s1, why()));
                }
                // halved as the decision halves a piece (to MAX_CELL_DEPTH on the box path;
                // the margin falls with the part's width)
                _ if depth < MAX_CELL_DEPTH => {
                    let mid = 0.5 * (s0 + s1);
                    stack.push((s0, mid, depth + 1));
                    stack.push((mid, s1, depth + 1));
                }
                other => panic!("{e:?} [{s0}, {s1}]: {other:?}: {:?}", why()),
            }
        }
        let mut counts = Counts::default();
        let verdict = decide(&k, &mut b, e, half, &mut counts).unwrap();
        seen.push((e, verdict, counts.not_enclosed, left));
    }
    eprintln!("circle_root edges: {seen:?}");
    let all = seen.iter().all(|(_, verdict, not_enclosed, left)| {
        *verdict == Some(Tangency::Tangent) && *not_enclosed == 0 && left.is_empty()
    });
    assert!(seen.len() == 2 && all, "{seen:?}");
}

/// Which step of [`Use::margin`] leaves a piece's margin unbounded (a test's diagnosis).
fn margin_why(k: &Kernel, u: &Use, s0: f64, s1: f64) -> String {
    let Some(def) = &u.definition else {
        return "no definition".to_owned();
    };
    let bx = match u.uv_box(Ivl::new(s0, s1)) {
        Ok(Some(bx)) => bx,
        other => return format!("uv_box {:?}", other.map(|o| o.is_some())),
    };
    let n = &u.net;
    let at = format!(
        "box u [{}, {}] v [{}, {}] straddles {} dom {:?} {:?}",
        bx.u.lo,
        bx.u.hi,
        bx.v.lo,
        bx.v.hi,
        bx.straddles,
        domain(&n.u, n.p),
        domain(&n.v, n.q)
    );
    let ku = span(&n.u, n.p, n.nu, bx.u.mid());
    let kv = span(&n.v, n.q, n.nv, bx.v.mid());
    let mut d = match gn_def_face_of(k, def) {
        Ok(d) => d,
        Err(e) => return format!("{at}: gn_def_face_of {e:?}"),
    };
    let parts = match definition_partials_over_box(
        k, &mut d, n, ku, kv, bx.u.lo, bx.u.hi, bx.v.lo, bx.v.hi, 1,
    ) {
        Ok(p) => p,
        Err(e) => return format!("{at}: partials {e:?}"),
    };
    let (su, sv) = (parts.at(1, 0), parts.at(0, 1));
    let def_n = cross([su.x, su.y, su.z], [sv.x, sv.y, sv.z]);
    match u.n_w(bx.u, bx.v) {
        Ok(net_n) => {
            let cos = dot(def_n, net_n) / (norm(def_n) * norm(net_n));
            format!(
                "{at}: cos [{}, {}], |def_n| [{}, {}], |net_n| [{}, {}]",
                cos.lo,
                cos.hi,
                norm(def_n).lo,
                norm(def_n).hi,
                norm(net_n).lo,
                norm(net_n).hi
            )
        }
        Err(e) => format!("{at}: n_w {e:?}"),
    }
}

/// The crease pre-scan reads a blend's net in f64 (`net_normal_at`), the surface the interval
/// sampler reads, so a round's edges are settled without the sampler where they keep their
/// side: on the pipe root's round and on a box with an edge rounded, every edge's turns are the
/// ones the interval sampler alone gives (none along a round's sides, which keep their side).
#[test]
#[allow(clippy::unwrap_used)]
fn the_crease_pre_scan_on_a_round_s_net_agrees_with_the_sampler() {
    use crate::blend::fillet_executive::api::fillet_edges;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;
    use crate::query::api_queries::{edge_closest_point, get_edges};
    let mut k = Kernel::default();
    let (root, _) = circle_root_round(&mut k);
    let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let corner = Point3::new(15.0, 0.0, 10.0);
    let e = get_edges(&block)
        .unwrap()
        .into_iter()
        .find(|&e| {
            edge_closest_point(&k, &block, e, corner)
                .unwrap()
                .closest
                .distance
                < 1e-9
        })
        .unwrap();
    fillet_edges(&mut k, &mut block, &[e], 3.0, 1, 1, 1.0).unwrap();
    let mut compared = 0;
    for mut b in [root, block] {
        for e in get_edges(&b).unwrap() {
            let (Ok(fast), Ok(sampled)) = (
                crease_turns(&k, &mut b, e, 0.01),
                crease_turns_sampled(&k, &mut b, e, 0.01),
            ) else {
                continue;
            };
            assert_eq!(fast, sampled, "{e:?}");
            compared += 1;
        }
    }
    assert!(compared >= 10, "{compared} edges compared");
}

//! The tests of `blend::fillet_section::definition_box` that build blends: they run above the blend layer.

use crate::blend::fillet_section::certificate::is_foot_past_domain_end;
use crate::blend::fillet_section::definition_box::*;
use crate::blend::fillet_section::station::{as_b_spline, knot, span, Nurbs};
use crate::error::blend::BlendFailure;
use crate::kernel::Kernel;
use crate::math::det;
use crate::surface::surface::Surface;

/// tangency-labs/solidcraft#14284: `wr698`'s `circle_root` (a pipe of radius 10 lying
/// along a 60 x 40 x 10 plate 4 degrees off x, its root rounded r 2 as its definition)
/// ends where the pipe ends, so at the round's u end a foot lies on the pipe's net's v end.
/// Over a box at that end the definition's feet box crosses the pipe's domain end: without
/// a support continued it is refused `FootPastDomainEnd` (what it was, as `SM_ERR`, before);
/// with the pipe continued along its axis (a cylinder's line) it is enclosed: `|S_u x S_v|`
/// over the box is finite, away from 0, and holds the definition's own value at the box's
/// ends and middle.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_round_ending_flush_with_its_pipe_is_enclosed_at_its_end() {
    let (k, def) = wr698_circle_root();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    // a box at the round's u end along its rail on v's start (the pipe's side or the
    // plate's), as the margin of its edge's last piece asks
    let (ua, ub) = (u1 - 0.002, u1);
    let ku = span(&net.u, net.p, net.nu, 0.5 * (ua + ub));
    let mut crossed = 0;
    for (va, vb) in [(v0, v0), (v1, v1)] {
        let kv = span(&net.v, net.q, net.nv, 0.5 * (va + vb));
        let before = definition_partials_over_box(
            &k,
            &mut gn_def_face_of(&k, &def).unwrap().without_ends(),
            &net,
            ku,
            kv,
            ua,
            ub,
            va,
            vb,
            1,
        );
        let Err(refused) = before else { continue };
        assert!(is_foot_past_domain_end(&refused), "{refused:?}");
        crossed += 1;
        // |S_u x S_v| of the definition's partials over a box
        let normal_len = |ua: f64, ub: f64| {
            let mut d = gn_def_face_of(&k, &def).unwrap();
            let p =
                definition_partials_over_box(&k, &mut d, &net, ku, kv, ua, ub, va, vb, 1).unwrap();
            let (su, sv) = (p.at(1, 0), p.at(0, 1));
            let n = [
                su.y * sv.z - su.z * sv.y,
                su.z * sv.x - su.x * sv.z,
                su.x * sv.y - su.y * sv.x,
            ];
            (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt()
        };
        // enclosed and correct: finite, away from 0, and holding the definition's own
        // value at the box's ends and middle (each the same partials at that point)
        let over = normal_len(ua, ub);
        assert!(over.lo > 0.0 && over.hi.is_finite(), "|S_u x S_v| {over:?}");
        for u in [ua, 0.5 * (ua + ub), ub] {
            let at = normal_len(u, u);
            assert!(
                at.hi.is_finite() && over.lo <= at.lo && at.hi <= over.hi,
                "at u {u}: {at:?} not in {over:?}"
            );
        }
    }
    assert!(
        crossed >= 1,
        "no box at the round's end crosses its pipe's domain end ({u0}..{u1})"
    );
}

/// A piece whose station does not solve (the radii not numbers, so the solve cannot
/// converge) reports the same failure on every read: `StationDidNotConverge` of this
/// operation at the piece's middle with the solve's error its cause, `SM_ERR`. Before,
/// the second read dropped the cause and its numbers.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_failed_piece_reports_the_same_failure_on_every_read() {
    let (k, def) = wr698_circle_root();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let mut d = gn_def_face_of(&k, &def).unwrap();
    d.r = [f64::NAN; 2];
    let knots = if d.swapped { &net.v } else { &net.u };
    let kk = (0..knots.len() - 1)
        .find(|&i| knots[i + 1] > knots[i])
        .expect("a piece of positive length");
    let s = d.a[0] + d.b[0] * 0.5 * (knots[kk] + knots[kk + 1]);
    let first = def_piece_at(&k, &mut d, &net, kk).expect_err("the solve fails");
    let second = def_piece_at(&k, &mut d, &net, kk).expect_err("the piece stays failed");
    assert_eq!(first, second);
    assert_eq!(first.operation(), OP);
    assert_eq!(
        crate::error::upstream_status(&first),
        Some(crate::error::SM_ERR)
    );
    let Some(&BlendFailure::StationDidNotConverge { s: at, .. }) = first.blend_failure() else {
        panic!("not StationDidNotConverge: {first:?}");
    };
    assert_eq!(at, s);
    assert!(
        first.cause().is_some(),
        "the solve's error is kept: {first:?}"
    );
}

/// The definition's partials at feet given as Taylor models enclose the definition's own
/// partials at every point the models reach: on `wr698`'s round, feet moving along a line
/// through a piece of the net, `u(t) = um + hu t`, `v(t) = vm + hv t`, the models evaluated
/// at sampled t hold the point enclosure there (each partial to the order the feet's
/// enclosure takes, 7), and the expansion is tight (its width at t far below the direct
/// enclosure's over the whole box).
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn the_definitions_partials_at_feet_models_hold_its_partials_at_every_point() {
    use crate::blend::fillet_section::feet_tm::Ft;
    use crate::blend::fillet_section::interval::Ivl;
    let (k, def) = wr698_circle_root();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    let (um, vm) = (u0 + 0.37 * (u1 - u0), v0 + 0.41 * (v1 - v0));
    let (hu, hv) = (1.0e-3 * (u1 - u0), 1.0e-3 * (v1 - v0));
    let ku = span(&net.u, net.p, net.nu, um);
    let kv = span(&net.v, net.q, net.nv, vm);
    let lk = 7;
    let mut d = gn_def_face_of(&k, &def).unwrap();
    let u = Ft::from_points(&[um, hu, 0.0, 0.0]);
    let v = Ft::from_points(&[vm, hv, 0.0, 0.0]);
    let tm = definition_partials_tm(&k, &mut d, &net, ku, kv, u, v, lk).unwrap();
    let wide = definition_partials_naive(
        &k,
        &mut d,
        &net,
        ku,
        kv,
        um - hu,
        um + hu,
        vm - hv,
        vm + hv,
        lk,
    )
    .unwrap();
    for t in [-1.0, -0.5, 0.0, 0.25, 1.0] {
        let (pu, pv) = (um + hu * t, vm + hv * t);
        let at = definition_partials_naive(&k, &mut d, &net, ku, kv, pu, pu, pv, pv, lk).unwrap();
        for a in 0..=lk {
            for b in 0..=(lk - a) {
                let (m, p, w) = (tm.at(a, b), at.at(a, b), wide.at(a, b));
                for (c, (mq, (pq, wq))) in [(m.x, (p.x, w.x)), (m.y, (p.y, w.y)), (m.z, (p.z, w.z))]
                    .into_iter()
                    .enumerate()
                {
                    let e: Ivl = mq.at(t);
                    // the point enclosure holds the partial; the model's value at t must meet it
                    assert!(
                        e.lo <= pq.hi && pq.lo <= e.hi,
                        "P[{a}][{b}] comp {c} at t {t}: model {e:?} misses the point's {pq:?}"
                    );
                    if a + b <= 4 {
                        assert!(
                            e.hi - e.lo <= 0.5 * (wq.hi - wq.lo) + 1.0e-9 * (1.0 + wq.mag()),
                            "P[{a}][{b}] comp {c} at t {t}: model {e:?} not tighter than {wq:?}"
                        );
                    }
                }
            }
        }
    }
}

/// The rows of a round's arc enclose its definition. Over boxes of `wr698`'s `circle_root`
/// (at the start, near the start, at the middle, near the end and at the end of a first, a
/// middle and a last piece of its net along s, each over three parts of the arc, and as wide
/// as an eighth of the piece or a point), the partials [`rows_partials`] gives to total order 2 hold, at a grid of the
/// box's points, the partials the definition itself evaluates there (its own station solve,
/// `ProceduralBlend::evaluate_definition`, which reads no row), within the solve's stop.
#[test]
fn a_rounds_rows_hold_its_definition_over_a_box() {
    let (k, def) = wr698_circle_root();
    rows_hold_the_definition(&k, &def);
}

/// [`a_rounds_rows_hold_its_definition_over_a_box`] on the round reparameterized onto
/// `[0, 3] x [0, 0.7]`, as an offset of a round leaves it: its map from the net's `(u, v)` to
/// the definition's `(s, t)` then takes the net's knots to no float exactly, so a box at a
/// piece's end is taken as the enclosure's cells are, up to the cut beside the leader's knot
/// (`leader_cuts`), and the map must still take the net onto the leader's knots
/// (`on_the_leader`), or the enclosure reads the round on its net.
#[test]
#[allow(clippy::unwrap_used)]
fn a_reparameterized_rounds_rows_hold_its_definition_over_a_box() {
    use crate::geom::extent2d::Extent2d;
    let (k, mut def) = wr698_circle_root();
    def.reparameterize(&k, &Extent2d::from_bounds(0.0, 0.0, 3.0, 0.7))
        .unwrap();
    rows_hold_the_definition(&k, &def);
}

/// A round whose map takes the start of its net before its leader's start is not read by its
/// rows (`on_the_leader`): no leaf holds a box there and the direct enclosure refuses it, so
/// the enclosure reads that round on its net. `wr698`'s `circle_root` as built is read by its
/// rows; its map moved back by a million times its slope, before its leader's start, is not.
#[test]
#[allow(clippy::unwrap_used)]
fn a_round_whose_map_runs_past_its_leader_is_not_read_by_its_rows() {
    use crate::blend::fillet_section::definition_box::rows::on_the_leader;
    let (k, def) = wr698_circle_root();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let mut d = gn_def_face_of(&k, &def).unwrap();
    assert!(on_the_leader(&d, &net));
    d.a[0] -= 1e6 * d.b[0].abs();
    assert!(!on_the_leader(&d, &net));
}

/// The rows tests on the round `def`: boxes at the start, near the start, at the middle,
/// near the end and at the end of a first, a middle and a last piece of its net along s.
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn rows_hold_the_definition(k: &Kernel, def: &Surface) {
    use crate::blend::fillet_section::definition_box::rows::{
        leader_cuts, on_the_leader, rows_partials, RowFace,
    };
    use crate::blend::fillet_section::interval::Ivl;
    use crate::surface::surface::SurfaceKind;
    const LK: usize = 2;
    let net = Nurbs::of(&as_b_spline(k, def).unwrap().unwrap()).unwrap();
    let SurfaceKind::ProceduralBlend(blend) = def.kind() else {
        panic!("the round is not a procedural blend");
    };
    let d = gn_def_face_of(k, def).unwrap();
    let (a, b, swapped) = (d.a, d.b, d.swapped);
    // the enclosure reads the round by its rows
    assert!(
        on_the_leader(&d, &net),
        "the map takes the net onto the leader's knots"
    );
    let (_, cuts) = leader_cuts(&d);
    let mut face = RowFace::new(d);
    // the net's knots along s and across, as (u, v) or (v, u)
    let (along, across, p_s, n_s, p_t, n_t) = if swapped {
        (&net.v, &net.u, net.q, net.nv, net.p, net.nu)
    } else {
        (&net.u, &net.v, net.p, net.nu, net.q, net.nv)
    };
    let (t0, t1) = (knot(across, p_t as isize), knot(across, n_t as isize));
    // the net's pieces along s that are not empty: the first, a middle and the last
    let pieces: Vec<usize> = (p_s..n_s)
        .filter(|&ks| knot(along, ks as isize + 1) > knot(along, ks as isize))
        .collect();
    let pick = [0, pieces.len() / 2, pieces.len().saturating_sub(1)]
        .map(|i| *pieces.get(i).expect("a piece along s"));
    let mut boxes = 0;
    for ks in pick {
        let (s0, s1) = (knot(along, ks as isize), knot(along, ks as isize + 1));
        for (from, wide) in [
            (0.0, 0.125),
            (0.0625, 0.125),
            (0.4375, 0.125),
            (0.8125, 0.125),
            (0.875, 0.125),
            (0.5, 0.0),
        ] {
            for third in 0..3 {
                let third = f64::from(third);
                // the piece's ends as its knots, exactly
                let at = |x: f64| {
                    if x >= 1.0 {
                        s1
                    } else {
                        s0 + x * (s1 - s0)
                    }
                };
                let (pa, pb) = (at(from), at(from + wide));
                // as the enclosure's cells take the box: an end a few roundings from a cut at
                // a leader's knot (where the map does not take the knot exactly, two cuts about
                // it) pulled onto the cut on the box's side, so the box lies on one piece of
                // the leader
                let near = |x: f64, c: f64| (x - c).abs() <= 1e-12 * (1.0 + x.abs());
                let (pa, pb) = if wide > 0.0 {
                    let pb = cuts
                        .iter()
                        .copied()
                        .filter(|&c| c > pa && c <= pb && near(pb, c))
                        .reduce(f64::min)
                        .unwrap_or(pb);
                    let pa = cuts
                        .iter()
                        .copied()
                        .filter(|&c| c >= pa && c < pb && near(pa, c))
                        .reduce(f64::max)
                        .unwrap_or(pa);
                    (pa, pb)
                } else {
                    (pa, pb)
                };
                let (qa, qb) = if wide == 0.0 {
                    let q = t0 + (third + 0.5) / 3.0 * (t1 - t0);
                    (q, q)
                } else {
                    (
                        t0 + (third + 0.25) / 3.0 * (t1 - t0),
                        t0 + (third + 0.75) / 3.0 * (t1 - t0),
                    )
                };
                let kt = span(across, p_t, n_t, 0.5 * (qa + qb));
                let ((ku, kv), u, v) = if swapped {
                    ((kt, ks), Ivl::new(qa, qb), Ivl::new(pa, pb))
                } else {
                    ((ks, kt), Ivl::new(pa, pb), Ivl::new(qa, qb))
                };
                let over = rows_partials(k, &mut face, &net, (ku, kv), u, v, LK, true)
                    .unwrap()
                    .unwrap_or_else(|| {
                        panic!("piece {ks}, box {from} + {wide}, arc part {third}: the rows do not enclose the box {u:?} x {v:?}")
                    });
                boxes += 1;
                for i in 0..3 {
                    for j in 0..3 {
                        let p = pa + f64::from(i) / 2.0 * (pb - pa);
                        let q = qa + f64::from(j) / 2.0 * (qb - qa);
                        // at the box's end (a station, where the definition is only as
                        // smooth as its faces, at the piece's end knot) the side before it:
                        // the box's
                        let before = wide > 0.0 && i == 2;
                        let exact = blend
                            .evaluate_definition_sided(
                                k,
                                a[0] + b[0] * p,
                                a[1] + b[1] * q,
                                LK,
                                LK,
                                before,
                            )
                            .unwrap();
                        for (ds, row) in exact.iter().enumerate().take(LK + 1) {
                            for (dt, e) in row.iter().enumerate().take(LK + 1 - ds) {
                                // d^(ds + dt) / dp^ds dq^dt, from the definition's in (s, t)
                                let scale = det::powi(b[0], ds as i32) * det::powi(b[1], dt as i32);
                                let got = if swapped {
                                    over.at(dt, ds)
                                } else {
                                    over.at(ds, dt)
                                };
                                let pairs = [(e.x, got.x), (e.y, got.y), (e.z, got.z)];
                                for (x, r) in pairs {
                                    let x = x * scale;
                                    let slack = 1e-8 * (1.0 + x.abs());
                                    assert!(
                                        r.lo - slack <= x && x <= r.hi + slack,
                                        "piece {ks}, box {from} + {wide}, arc part {third}, d^({ds}, {dt}) at ({p}, {q}): {x} not in {r:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(boxes, 54, "every box read");
}

/// `wr698`'s `circle_root`: a pipe of radius 10 lying along a 60 x 40 x 10 plate 4
/// degrees off x, its root rounded r 2; the round, a definition on the pipe and the plate.
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn wr698_circle_root() -> (Kernel, Surface) {
    use crate::topology::face;
    let (k, b) = wr698_rooted_pipe();
    let def = b
        .faces()
        .ids()
        .filter_map(|f| face::p2::surface(&b, f).unwrap())
        .find(|s| {
            s.procedural_blend()
                .is_some_and(|d| (0..2).all(|i| d.support(i).is_some()))
        })
        .expect("the round, a definition on the pipe and the plate")
        .clone();
    (k, def)
}

/// The body of [`wr698_circle_root`]: the plate and the pipe, the pipe's root rounded.
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(super) fn wr698_rooted_pipe() -> (Kernel, crate::topology::Brep) {
    use crate::blend::fillet_executive::api::fillet_edges;
    use crate::boolean::api_brep::boolean_union;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::{Point3, Vec3};
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::query::api_queries::{edge_closest_point, get_edges};
    let mut k = Kernel::default();
    let plate = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
    let mut pipe = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 60.0).unwrap();
    let phi = 4.0_f64.to_radians();
    let place = Axis2Placement::new(
        Point3::new(0.0, 20.0, 16.0),
        Vec3::new(-det::sin(phi), 0.0, -det::cos(phi)),
        Vec3::new(0.0, 1.0, 0.0),
    );
    crate::topology::brep::p5::transform(&mut k, &mut pipe, &place, None, false).unwrap();
    let mut b = boolean_union(&mut k, plate, pipe).unwrap();
    let q = Point3::new(30.0, 29.2, 10.0);
    let root = get_edges(&b)
        .unwrap()
        .into_iter()
        .filter_map(|e| {
            edge_closest_point(&k, &b, e, q)
                .ok()
                .map(|c| (e, c.closest.distance))
        })
        .filter(|&(_, d)| d <= 1.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .expect("the root edge")
        .0;
    fillet_edges(&mut k, &mut b, &[root], 2.0, 1, 1, 1.0).unwrap();
    (k, b)
}

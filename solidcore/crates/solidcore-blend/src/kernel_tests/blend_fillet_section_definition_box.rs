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

/// The feet's Taylor models of a round rolling on a round built on its definition
/// (tangency-labs/solidcraft#28339) hold the true feet. `wr698`'s round is the definition
/// face (a `GnDefFace`); a ball of radius 0.2 rolls between it and the plane z = 10.5 (a
/// NURBS face) that cuts across it half a millimetre above the plate, on the round's own
/// centre line as the leader. Pieces of the spans between stations along the round (the
/// whole span, a quarter, a sixteenth, as the certificate's levels halve them) are enclosed by
/// [`crate::blend::fillet_section::feet_tm::gn_enclose_tm`] with the round's partials from
/// its definition (`definition_partials_tm`). At 41 stations solved in floating point on the
/// definition itself (never its net) along each proved piece, every foot parameter and its
/// Taylor coefficients in s, and the feet's points and the ball's centre, lie in the models'
/// ranges, and the models pin each foot parameter to within twice its run over the piece.
/// Then the same with the faces in the other order (the definition in the other slot, the
/// radii, sides and feet swapped with it), so a definition paired with the other face's net,
/// knots or feet fails. Both orders prove the models on 16 pieces.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn feet_models_on_a_round_built_on_its_definition_hold_the_sampled_feet() {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(check_feet_models_on_a_definition)
        .unwrap()
        .join()
        .unwrap();
}

#[allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]
fn check_feet_models_on_a_definition() {
    use crate::blend::fillet_section::certificate::{gn_enclose, NurbsCurve, SpanAt};
    use crate::blend::fillet_section::feet_tm::gn_enclose_tm;
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::series::{Trunc, TAYLOR};
    use crate::blend::fillet_section::station::{gn_solve_station, GnStation};
    use crate::surface::surface::SurfaceKind;
    // the second ball, of radius 0.2, between wr698's round (by its definition) and the
    // plane z = 10.5 that cuts across the round half a millimetre above the plate, on the
    // first round's centre line as its leader (the leader only gives the planes the
    // sections lie in)
    let (k, def) = wr698_circle_root();
    let SurfaceKind::ProceduralBlend(pb) = def.kind() else {
        unreachable!("wr698's round is a procedural blend")
    };
    let leader = pb.leader();
    let ln = NurbsCurve::of(leader).unwrap();
    let (x0, x1, y0, y1, zq) = (-20.0, 80.0, -10.0, 50.0, 10.5);
    let plane = Surface::from(
        crate::nurbs::b_spline_surface::BSplineSurface::create_bilinear_surface(
            crate::Point3::new(x0, y0, zq),
            crate::Point3::new(x1, y0, zq),
            crate::Point3::new(x0, y1, zq),
            crate::Point3::new(x1, y1, zq),
        )
        .unwrap(),
    );
    let faces = [&def, &plane];
    let rho = 0.2;
    let r = [rho, rho];
    let gd = gn_def_face_of(&k, &def).unwrap();
    let nets = faces.map(|f| Nurbs::of(&as_b_spline(&k, f).unwrap().unwrap()).unwrap());
    // the feet's first guesses: on the round at the leader's s and a share t across its
    // section (its definition's map), on the plane below the first ball's centre
    let round_uv = |s: f64, t: f64| {
        let (p, q) = ((s - gd.a[0]) / gd.b[0], (t - gd.a[1]) / gd.b[1]);
        if gd.swapped {
            (q, p)
        } else {
            (p, q)
        }
    };
    let pn = &nets[1];
    let (pu0, pu1) = (pn.u[0], pn.u[pn.u.len() - 1]);
    let (pv0, pv1) = (pn.v[0], pn.v[pn.v.len() - 1]);
    let plane_uv = |x: crate::Point3| {
        (
            pu0 + (x.x - x0) / (x1 - x0) * (pu1 - pu0),
            pv0 + (x.y - y0) / (y1 - y0) * (pv1 - pv0),
        )
    };
    // stations along the middle of the round (its s is the leader's: `a` 0, `b` 1), at
    // the leader's knots there and between them
    assert!(
        gd.a == [0.0, 0.0] && gd.b == [1.0, 1.0] && !gd.swapped,
        "{:?} {:?}",
        gd.a,
        gd.b
    );
    let rn = &nets[0];
    let (r0, r1) = (rn.u[0], rn.u[rn.u.len() - 1]);
    let (l0, l1) = (r0 + 0.2 * (r1 - r0), r1 - 0.2 * (r1 - r0));
    let lk = leader.knots(None).unwrap().0;
    let mut sigma: Vec<f64> = (0..=8)
        .map(|i| l0 + (l1 - l0) * f64::from(i) / 8.0)
        .chain(lk.iter().copied().filter(|&x| x > l0 && x < l1))
        .collect();
    sigma.sort_by(f64::total_cmp);
    sigma.dedup();
    let point = Trunc::new(0, 0).unwrap();
    // both sides +1, the foot on the round started a tenth of the way across its section
    // from the pipe's side: a ball of radius 0.2 touching both faces at every station
    let (side, t_seed) = ([1.0, 1.0], 0.1);
    for &s in &sigma {
        let (ru, rv) = round_uv(s, t_seed);
        let (qu, qv) = plane_uv(leader.evaluate_point(s).unwrap());
        let st = gn_solve_station(
            &k,
            faces,
            leader,
            s,
            [ru, rv, qu, qv],
            r,
            side,
            point,
            1e-12,
        )
        .unwrap_or_else(|e| panic!("the ball at s {s}: {e}"));
        let [p, q] = st.f.map(|f| f.a.map(|c| c.c[0][0]));
        let (dx, dy, dz) = (p[0] - q[0], p[1] - q[1], p[2] - q[2]);
        let apart = (dx * dx + dy * dy + dz * dz).sqrt();
        assert!(apart <= 2.0 * rho + 1e-9, "feet {p:?} {q:?} at s {s}");
        assert!((q[2] - zq).abs() < 1e-9, "feet {p:?} {q:?} at s {s}");
    }
    let seeds_at = |s: f64| {
        let (ru, rv) = round_uv(s, t_seed);
        let (qu, qv) = plane_uv(leader.evaluate_point(s).unwrap());
        [(ru, rv), (qu, qv)]
    };
    let order = 4 + TAYLOR;
    let mut proved = [0_usize; 2];
    let mut judged = 0_usize;
    // `swap`: the faces in the other order, the definition with them
    for swap in [false, true] {
        let (fa, fb) = if swap { (1, 0) } else { (0, 1) };
        let fs = [faces[fa], faces[fb]];
        let ns = [&nets[fa], &nets[fb]];
        let rs = [r[fa], r[fb]];
        let sd = [side[fa], side[fb]];
        let defs_of = || GnDefs {
            faces: fs.map(|f| definition_enclosable(f).then(|| gn_def_face_of(&k, f).unwrap())),
        };
        let mut defs = defs_of();
        assert_eq!(
            defs.faces.iter().filter(|d| d.is_some()).count(),
            1,
            "one face is the first round by its definition"
        );
        assert!(
            defs.faces[usize::from(swap)].is_some(),
            "the round in slot {}",
            usize::from(swap)
        );
        let seed_at = |s: f64| {
            let p = seeds_at(s);
            let [pa, pb] = [p[fa], p[fb]];
            [pa.0, pa.1, pb.0, pb.1]
        };
        let solve = |s: f64, seed: [f64; 4], tr: Trunc| {
            gn_solve_station(&k, fs, leader, s, seed, rs, sd, tr, 1e-12)
        };
        let x_of = |st: &GnStation| [0, 1, 2, 3].map(|c| st.x[c].c[0][0]);
        for w in sigma.windows(2) {
            let (s0, s1) = (w[0], w[1]);
            for (parts, at) in [(1_u32, 0_u32), (4, 1), (16, 9)] {
                let sa = s0 + (s1 - s0) * f64::from(at) / f64::from(parts);
                let sb = s0 + (s1 - s0) * f64::from(at + 1) / f64::from(parts);
                let m = 0.5 * (sa + sb);
                let (Ok(a), Ok(bst), Ok(smid)) = (
                    solve(sa, seed_at(sa), point),
                    solve(sb, seed_at(sb), point),
                    solve(m, seed_at(m), point),
                ) else {
                    continue;
                };
                let Ok(Some(e4)) = gn_enclose(
                    &k,
                    ns,
                    &ln,
                    &smid,
                    &smid,
                    rs,
                    sd,
                    0,
                    order - 1,
                    None,
                    Some(&mut defs),
                ) else {
                    continue;
                };
                let (xa, xb) = (x_of(&a), x_of(&bst));
                let mut ku = [0; 2];
                let mut kv = [0; 2];
                for f in 0..2 {
                    let n = ns[f];
                    ku[f] = span(&n.u, n.p, n.nu, 0.5 * (xa[2 * f] + xb[2 * f]));
                    kv[f] = span(&n.v, n.q, n.nv, 0.5 * (xa[2 * f + 1] + xb[2 * f + 1]));
                }
                let span_at = SpanAt {
                    s: Ivl::new(sa, sb),
                    xa,
                    xb,
                    ku,
                    kv,
                    leader: None,
                    piecewise: false,
                };
                let [d0, d1] = &mut defs.faces;
                // a refused model leaves the piece its interval terms in the certificate:
                // nothing to judge here
                let Ok(Some(tm)) = gn_enclose_tm(
                    &k,
                    ns,
                    &ln,
                    &span_at,
                    rs,
                    sd,
                    0,
                    order,
                    None,
                    m,
                    &e4.x,
                    [d0.as_mut(), d1.as_mut()],
                ) else {
                    continue;
                };
                proved[usize::from(swap)] += 1;
                // the floating solve's jets go as far as the leader's evaluation does
                let top = (0..=order)
                    .rev()
                    .find(|&o| solve(sa, xa, Trunc::new(o, 0).unwrap()).is_ok())
                    .unwrap();
                assert!(top >= 3, "{top}");
                let jets = Trunc::new(top, 0).unwrap();
                let slack = |x: f64| 1e-8 * (1.0 + x.abs());
                let holds = |iv: Ivl, x: f64| iv.lo - slack(x) <= x && x <= iv.hi + slack(x);
                let mut seed = xa;
                for i in 0..=40 {
                    let s = sa + (sb - sa) * f64::from(i) / 40.0;
                    let st = solve(s, seed, jets).unwrap();
                    seed = x_of(&st);
                    for (q, (xs, xe)) in st.x.iter().zip(&tm.x).enumerate() {
                        for o in 0..=top {
                            let (x, iv) = (xs.c[o][0], xe.c[o][0]);
                            assert!(
                                holds(iv, x),
                                "swap {swap} [{sa}, {sb}] s {s}: x{q} c[{o}] {x:e} outside {iv:?}"
                            );
                            judged += 1;
                        }
                    }
                    let pts = st.f.iter().chain([&st.v]).zip(tm.f.iter().chain([&tm.v]));
                    for (p, (vs, ve)) in pts.enumerate() {
                        for (cs, ce) in vs.a.iter().zip(&ve.a) {
                            for o in 0..=top {
                                let (x, iv) = (cs.c[o][0], ce.c[o][0]);
                                assert!(
                                    holds(iv, x),
                                    "swap {swap} [{sa}, {sb}] s {s}: point {p} c[{o}] {x:e} outside {iv:?}"
                                );
                                judged += 1;
                            }
                        }
                    }
                }
                // the models' range is not the whole line: the feet's values are pinned
                // to well under the piece's own extent
                for (q, xe) in tm.x.iter().enumerate() {
                    let iv = xe.c[0][0];
                    let spread = (xa[q] - xb[q]).abs();
                    assert!(
                        iv.hi - iv.lo <= 2.0 * spread + 1e-6,
                        "swap {swap} [{sa}, {sb}]: x{q} {iv:?} wider than its feet's run {spread:e}"
                    );
                }
            }
        }
    }
    eprintln!("pieces proved {proved:?}, {judged} coefficients judged");
    assert!(
        proved.iter().all(|&p| p >= 3),
        "the models hold on too few pieces to judge: {proved:?}"
    );
}

/// tangency-labs/solidcraft#20432, #43959: a chamfer's definition is the chord between its two
/// rails (order 0). `wr698`'s pipe root chamfered 2 (a linear section) gives one, on the pipe
/// and the plate. Both `gn_def_face_of` (for normal queries and certification) and
/// `gn_chord_or_arc_face_of` (with `ends_cut = true` for the offset gap check) enclose it: over a
/// box about a point of the face, its position and first partials hold the definition's own
/// (`evaluate_definition`, at the box's corners and middle, mapped to the face's `(u, v)`).
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_chamfers_chord_is_enclosed_by_both_constructors() {
    let (k, b) = wr698_chamfered();
    let def = b
        .faces()
        .ids()
        .filter_map(|f| crate::topology::face::p2::surface(&b, f).unwrap())
        .find(|s| {
            s.procedural_blend()
                .is_some_and(|d| d.order() == 0 && (0..2).all(|i| d.support(i).is_some()))
        })
        .expect("the chamfer, a chord on the pipe and the plate")
        .clone();
    assert!(
        definition_enclosable(&def),
        "order-0 chamfer chords are enclosed"
    );
    assert!(
        gn_def_face_of(&k, &def).is_ok(),
        "gn_def_face_of accepts order-0 chamfer chords"
    );
    assert!(definition_enclosable_chord_or_arc(&def));
    let crate::surface::surface::SurfaceKind::ProceduralBlend(pb) = def.kind() else {
        panic!("the chamfer is a procedural blend");
    };
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    let mut held = 0;
    for (fu, fv) in [(0.37, 0.41), (0.62, 0.15), (0.5, 0.9)] {
        let (um, vm) = (u0 + fu * (u1 - u0), v0 + fv * (v1 - v0));
        let (hu, hv) = (1.0e-3 * (u1 - u0), 1.0e-3 * (v1 - v0));
        let ku = span(&net.u, net.p, net.nu, um);
        let kv = span(&net.v, net.q, net.nv, vm);
        let mut d = gn_chord_or_arc_face_of(&k, &def).unwrap();
        let over = definition_partials_naive(
            &k,
            &mut d,
            &net,
            ku,
            kv,
            um - hu,
            um + hu,
            vm - hv,
            vm + hv,
            1,
        )
        .unwrap();
        for (pu, pv) in [
            (um - hu, vm - hv),
            (um + hu, vm + hv),
            (um, vm),
            (um - hu, vm + hv),
        ] {
            // the definition's (s, t) of the face's (u, v), and its partials there
            let (x, y) = if d.swapped { (pv, pu) } else { (pu, pv) };
            let (st_s, st_t) = (d.a[0] + d.b[0] * x, d.a[1] + d.b[1] * y);
            let e = pb.evaluate_definition(&k, st_s, st_t, 1, 1).unwrap();
            let point = e[0][0];
            let (ds, dt) = (e[1][0] * d.b[0], e[0][1] * d.b[1]);
            let (su, sv) = if d.swapped { (dt, ds) } else { (ds, dt) };
            for (name, got, want) in [
                ("S", over.at(0, 0), point),
                ("S_u", over.at(1, 0), su),
                ("S_v", over.at(0, 1), sv),
            ] {
                for (c, (g, w)) in [(got.x, want.x), (got.y, want.y), (got.z, want.z)]
                    .into_iter()
                    .enumerate()
                {
                    let slack = 1.0e-9 * (1.0 + w.abs());
                    assert!(
                        g.lo - slack <= w && w <= g.hi + slack,
                        "{name} comp {c} at ({pu}, {pv}): the definition's {w} is outside the box's {g:?}"
                    );
                }
            }
            held += 1;
        }
    }
    assert_eq!(held, 12);
}

/// tangency-labs/solidcraft#20432: the gap check of a shell's loops bounds a curve against the
/// offset of a chamfer, which evaluates by its definition. Before, `NetSurface::of_exact` refused
/// such an offset (the blend's net is only within a bound of the definition's positions, which
/// says nothing of its normals), so a bridge lying on it had no bound and the shell was refused
/// ("a gap in its offset's loops cannot be bridged"). The curve here interpolates 33 points of
/// the offset by 0.5 of `wr698`'s chamfer along a line of its middle `v`: its bound within
/// `1e-3` is proved from the definition. The same points on the offset by `0.5 + 2e-3`, a
/// parallel sheet `2e-3` away, are not within `1e-3`, so the bound tells the two apart.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_curve_on_a_chamfers_offset_is_bounded_from_its_definition() {
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point2, Point3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::nurbs::crv_fit::p1::ParamMethod;
    use crate::nurbs::knots::Side;
    use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
    use crate::surface::offset_surface::OffsetSurface;
    let (k, b) = wr698_chamfered();
    let def = b
        .faces()
        .ids()
        .filter_map(|f| crate::topology::face::p2::surface(&b, f).unwrap())
        .find(|s| {
            s.procedural_blend()
                .is_some_and(|d| d.order() == 0 && (0..2).all(|i| d.support(i).is_some()))
        })
        .expect("the chamfer, a chord on the pipe and the plate")
        .clone();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    let domain = Extent2d::from_bounds(u0, v0, u1, v1);
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: true,
    };
    let tol = 1.0e-3;
    let bound_on = |d: f64| {
        let offset: Surface = OffsetSurface::new(&k, d, def.clone(), true, 0)
            .unwrap()
            .into();
        let ts: Vec<f64> = (0..=32).map(|i| f64::from(i) / 32.0).collect();
        let points: Vec<Point3> = ts
            .iter()
            .map(|t| {
                let u = u0 + (0.40 + 0.05 * t) * (u1 - u0);
                let v = 0.5 * (v0 + v1);
                let p = offset.evaluate(&k, Point2::new(u, v), 0, 0, flags).unwrap()[0][0];
                Point3::new(p.x, p.y, p.z)
            })
            .collect();
        let curve = BSplineCurve::interpolate_points(
            &points,
            Some(&ts),
            3,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        let on: Surface = OffsetSurface::new(&k, 0.5, def.clone(), true, 0)
            .unwrap()
            .into();
        curve_surface_gap_bound_within(&k, &on, &domain, &curve, [0.0, 1.0], 0.0, [tol, tol], true)
            .unwrap()
    };
    let on = bound_on(0.5);
    assert!(
        on.is_some_and(|g| g <= tol),
        "a curve on the chamfer's offset is bounded within {tol}: {on:?}"
    );
    let apart = bound_on(0.5 + 2.0 * tol);
    assert!(
        !apart.is_some_and(|g| g <= tol),
        "a curve 2 tol off the offset is not within {tol}: {apart:?}"
    );
}

/// tangency-labs/solidcraft#31252: the same bound for a curve that runs to the end of the
/// chamfer's net in `u`. A probe box around a point on the net's end straddles the leader's
/// end (here by 2e-12; on the 1 mm shell of #20432's coil by 7.1e-15), and it was refused as
/// past its knots, so the offset had no bound there. The curve interpolates 33 points of the
/// offset by 0.5 over the last 1 % of `u` along the middle `v` (clear of the leader's knots,
/// across which a box below `C^2` is refused by design): it is bounded within `1e-3`, and the
/// parallel sheet `2e-3` away is not.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_curve_on_a_chamfers_offset_to_the_end_of_its_net_is_bounded_from_its_definition() {
    use crate::geom::extent2d::Extent2d;
    use crate::math::{Point2, Point3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::nurbs::crv_fit::p1::ParamMethod;
    use crate::nurbs::knots::Side;
    use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
    use crate::surface::offset_surface::OffsetSurface;
    let (k, b) = wr698_chamfered();
    let def = b
        .faces()
        .ids()
        .filter_map(|f| crate::topology::face::p2::surface(&b, f).unwrap())
        .find(|s| {
            s.procedural_blend()
                .is_some_and(|d| d.order() == 0 && (0..2).all(|i| d.support(i).is_some()))
        })
        .expect("the chamfer, a chord on the pipe and the plate")
        .clone();
    let net = Nurbs::of(&as_b_spline(&k, &def).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    let domain = Extent2d::from_bounds(u0, v0, u1, v1);
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: true,
    };
    let tol = 1.0e-3;
    let bound_on = |d: f64| {
        let offset: Surface = OffsetSurface::new(&k, d, def.clone(), true, 0)
            .unwrap()
            .into();
        let ts: Vec<f64> = (0..=32).map(|i| f64::from(i) / 32.0).collect();
        let points: Vec<Point3> = ts
            .iter()
            .map(|t| {
                let u = if *t < 1.0 {
                    u0 + (0.99 + 0.01 * t) * (u1 - u0)
                } else {
                    u1
                };
                let v = 0.5 * (v0 + v1);
                let p = offset.evaluate(&k, Point2::new(u, v), 0, 0, flags).unwrap()[0][0];
                Point3::new(p.x, p.y, p.z)
            })
            .collect();
        let curve = BSplineCurve::interpolate_points(
            &points,
            Some(&ts),
            3,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        let on: Surface = OffsetSurface::new(&k, 0.5, def.clone(), true, 0)
            .unwrap()
            .into();
        curve_surface_gap_bound_within(&k, &on, &domain, &curve, [0.0, 1.0], 0.0, [tol, tol], true)
            .unwrap()
    };
    let on = bound_on(0.5);
    assert!(
        on.is_some_and(|g| g <= tol),
        "a curve on the chamfer's offset is bounded within {tol}: {on:?}"
    );
    let apart = bound_on(0.5 + 2.0 * tol);
    assert!(
        !apart.is_some_and(|g| g <= tol),
        "a curve 2 tol off the offset is not within {tol}: {apart:?}"
    );
}

/// A chamfer held to one setback in the local wedge at every station (`StationSize`) has
/// offsets that follow the faces' normals. `def_face` passes `StationSize` through `closes`
/// (`GnLaw`), so both `gn_def_face_of` and `gn_chord_or_arc_face_of` enclose it and
/// `query::normal::surface_normal` certifies its unit normal directly on the definition.
#[test]
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn a_chamfer_held_to_its_setback_at_every_station_is_enclosed_and_certifies_normals() {
    use crate::math::Point2;
    use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
    use crate::query::normal::surface_normal;
    let (k, b) = wr698_chamfered();
    let def = b
        .faces()
        .ids()
        .filter_map(|f| crate::topology::face::p2::surface(&b, f).unwrap())
        .find(|s| s.procedural_blend().is_some_and(|d| d.order() == 0))
        .expect("the chamfer")
        .clone();
    assert!(
        definition_enclosable(&def) && definition_enclosable_chord_or_arc(&def),
        "its fixed offsets are enclosed"
    );
    let mut held = def.clone();
    let crate::surface::surface::SurfaceKind::ProceduralBlend(pb) = held.kind_mut() else {
        panic!("the chamfer is a procedural blend");
    };
    let sizes = pb.def.chamfer.expect("a chamfer keeps its sizes");
    pb.def.chamfer = Some(sizes.at_every_station().unwrap());
    assert!(
        definition_enclosable(&held) && definition_enclosable_chord_or_arc(&held),
        "a stationwise setback chamfer is enclosed by both constructors"
    );
    let net = Nurbs::of(&as_b_spline(&k, &held).unwrap().unwrap()).unwrap();
    let (u0, u1) = (knot(&net.u, net.p as isize), knot(&net.u, net.nu as isize));
    let (v0, v1) = (knot(&net.v, net.q as isize), knot(&net.v, net.nv as isize));
    for (fu, fv) in [(0.37, 0.41), (0.62, 0.15), (0.5, 0.85)] {
        let (um, vm) = (u0 + fu * (u1 - u0), v0 + fv * (v1 - v0));
        let (hu, hv) = (1.0e-3 * (u1 - u0), 1.0e-3 * (v1 - v0));
        let ku = span(&net.u, net.p, net.nu, um);
        let kv = span(&net.v, net.q, net.nv, vm);
        let mut d = gn_def_face_of(&k, &held).unwrap();
        let over = definition_partials_naive(
            &k,
            &mut d,
            &net,
            ku,
            kv,
            um - hu,
            um + hu,
            vm - hv,
            vm + hv,
            1,
        )
        .unwrap();
        for (pu, pv) in [(um - hu, vm - hv), (um, vm), (um + hu, vm + hv)] {
            let at = Point2::new(pu, pv);
            let eval = held
                .evaluate(&k, at, 1, 1, EvaluateFlags::default())
                .unwrap();
            for (a, b) in [(0, 0), (1, 0), (0, 1)] {
                let got = eval[a][b];
                let box_v = over.at(a, b);
                let slack = 1.0e-7 * (1.0 + got.length());
                assert!(
                    got.x >= box_v.x.lo - slack && got.x <= box_v.x.hi + slack,
                    "x ({a},{b}) at ({pu},{pv}): {got:?} outside {:?}",
                    box_v.x
                );
                assert!(
                    got.y >= box_v.y.lo - slack && got.y <= box_v.y.hi + slack,
                    "y ({a},{b}) at ({pu},{pv}): {got:?} outside {:?}",
                    box_v.y
                );
                assert!(
                    got.z >= box_v.z.lo - slack && got.z <= box_v.z.hi + slack,
                    "z ({a},{b}) at ({pu},{pv}): {got:?} outside {:?}",
                    box_v.z
                );
            }
        }
        let certified = surface_normal(&k, &held, Point2::new(um, vm)).unwrap();
        assert!(
            certified.bound < 1.0e-6,
            "certified normal bound too wide: {}",
            certified.bound
        );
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

/// #13644: the jets of a G² round's section enclose its definition, as the arc's rows do in
/// [`a_rounds_rows_hold_its_definition_over_a_box`]: `wr698`'s root rounded r 2 with a section
/// of contact order 2 and thumbweight 0.5 ([`section_enclosable`], not
/// [`definition_enclosable`]), over the same boxes, against its own station solve.
#[test]
fn a_g2_rounds_jets_hold_its_definition_over_a_box() {
    let (k, def) = wr698_root_with(2, 0.5);
    assert!(section_enclosable(&def) && !definition_enclosable(&def));
    rows_hold_the_definition(&k, &def);
}

/// #13644: [`a_g2_rounds_jets_hold_its_definition_over_a_box`] at the equal-area
/// thumbweight, the default of a curvature-continuous round, which the definition resolves at
/// every station from the wedge there: on `wr698`'s root (a pipe 4 degrees off the plate) the
/// wedge, and so the thumbweight, varies along the round. Its rows hold the partials its own
/// station solve evaluates.
#[test]
fn an_equal_area_g2_rounds_jets_hold_its_definition_over_a_box() {
    use crate::blend::fillet_section::section::GN_THUMBWEIGHT_EQUAL_AREA;
    let (k, def) = wr698_root_with(2, GN_THUMBWEIGHT_EQUAL_AREA);
    assert!(section_enclosable(&def) && !definition_enclosable(&def));
    rows_hold_the_definition(&k, &def);
}

/// [`an_equal_area_g2_rounds_jets_hold_its_definition_over_a_box`] to total order 4, the
/// most such a round's partials go to (its thumbweight's series hold 4 orders), at contact
/// orders 2 and 3: the thumbweight's top coefficients and the form's rows of those orders
/// along s are read too.
#[test]
fn an_equal_area_rounds_jets_hold_its_definition_to_order_4() {
    use crate::blend::fillet_section::section::GN_THUMBWEIGHT_EQUAL_AREA;
    for n in [2, 3] {
        let (k, def) = wr698_root_with(n, GN_THUMBWEIGHT_EQUAL_AREA);
        assert!(section_enclosable(&def) && !definition_enclosable(&def));
        rows_hold_the_definition_to(&k, &def, 4);
    }
}

/// [`a_g2_rounds_jets_hold_its_definition_over_a_box`] at contact order 3 (the most
/// `fillet_edges` builds) and thumbweight 0.7: four jets of each foot.
#[test]
fn a_g3_rounds_jets_hold_its_definition_over_a_box() {
    let (k, def) = wr698_root_with(3, 0.7);
    assert!(section_enclosable(&def) && !definition_enclosable(&def));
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
/// near the end and at the end of a first, a middle and a last piece of its net along s,
/// to total order 2.
fn rows_hold_the_definition(k: &Kernel, def: &Surface) {
    rows_hold_the_definition_to(k, def, 2);
}

/// [`rows_hold_the_definition`] to total order `lk`.
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn rows_hold_the_definition_to(k: &Kernel, def: &Surface, lk: usize) {
    use crate::blend::fillet_section::definition_box::rows::{
        leader_cuts, on_the_leader, rows_partials, RowFace,
    };
    use crate::blend::fillet_section::interval::Ivl;
    use crate::surface::surface::SurfaceKind;
    let net = Nurbs::of(&as_b_spline(k, def).unwrap().unwrap()).unwrap();
    let SurfaceKind::ProceduralBlend(blend) = def.kind() else {
        panic!("the round is not a procedural blend");
    };
    let d = gn_section_face_of(k, def).unwrap();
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
                let over = rows_partials(k, &mut face, &net, (ku, kv), u, v, lk, true)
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
                                lk,
                                lk,
                                before,
                            )
                            .unwrap();
                        for (ds, row) in exact.iter().enumerate().take(lk + 1) {
                            for (dt, e) in row.iter().enumerate().take(lk + 1 - ds) {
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
fn wr698_circle_root() -> (Kernel, Surface) {
    wr698_root_with(1, 1.0)
}

/// [`wr698_circle_root`] with a section of contact order `continuity` and thumbweight
/// `thumbweight` ([`wr698_rounded_with`]).
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn wr698_root_with(continuity: u32, thumbweight: f64) -> (Kernel, Surface) {
    let (k, b) = wr698_rounded_with(continuity, thumbweight);
    let def = b
        .faces()
        .ids()
        .filter_map(|f| crate::topology::face::p2::surface(&b, f).unwrap())
        .find(|s| is_wr698_round(s))
        .expect("the round, a definition on the pipe and the plate")
        .clone();
    (k, def)
}

/// Whether `s` is `wr698`'s round: a blend by its definition on two supports.
fn is_wr698_round(s: &Surface) -> bool {
    s.procedural_blend()
        .is_some_and(|d| (0..2).all(|i| d.support(i).is_some()))
}

/// `wr698`'s body, its pipe's root rounded r 2 ([`wr698_circle_root`]).
pub(super) fn wr698_rounded() -> (Kernel, crate::Brep) {
    wr698_rounded_with(1, 1.0)
}

/// `wr698`'s body, its pipe's root rounded r 2 with a section of contact order `continuity`
/// and thumbweight `thumbweight` (`fillet_edges`'s): the ball's circle for order 1, a blend
/// curve's section (`xsect_type` 2) above.
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(super) fn wr698_rounded_with(continuity: u32, thumbweight: f64) -> (Kernel, crate::Brep) {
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
    let xsect = if continuity >= 2 { 2 } else { 1 };
    fillet_edges(&mut k, &mut b, &[root], 2.0, xsect, continuity, thumbweight).unwrap();
    (k, b)
}

/// `wr698`'s pipe root chamfered 2 instead of rounded: a chord on the pipe and the plate.
#[allow(clippy::unwrap_used, clippy::expect_used)]
fn wr698_chamfered() -> (Kernel, crate::Brep) {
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
    fillet_edges(&mut k, &mut b, &[root], 2.0, 0, 1, 1.0).unwrap();
    (k, b)
}

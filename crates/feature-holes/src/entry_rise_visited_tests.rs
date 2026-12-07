//! Tests for the patch cap of [`spline_face_entry_rise`] (#27897): only patches that survive the
//! rejections count against `MAX_PATCHES`. `spline_face_entry_rise_before_fix` is the function as it
//! was, counting every popped patch, kept as the reference the unchanged cases are compared with.

use super::*;

#[allow(clippy::too_many_arguments)]
fn spline_face_entry_rise_before_fix(
    eval: &SurfaceEval,
    probe: &mut dyn BodyProbe,
    face: usize,
    domain: [[f64; 2]; 2],
    foot: [f64; 3],
    face_n: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
    tol: f64,
    capped: &mut bool,
) -> Option<f64> {
    const MAX_SUBDIV_DEPTH: usize = 10;
    const MAX_PATCHES: usize = 2048;
    let [[u_min, u_max], [v_min, v_max]] = domain;
    if !(u_min.is_finite() && u_max.is_finite() && v_min.is_finite() && v_max.is_finite() && u_min < u_max && v_min < v_max) {
        return None;
    }
    let derivs = |u: f64, v: f64| probe::surface_derivs(eval, u, v).map(|(q, qu, qv)| (v3(q), v3(qu), v3(qv)));
    let (ft, fn_v, n_v) = (v3(foot), v3(face_n), v3(n));
    let [u0, v0] = probe::surface_project(eval, foot, tol.max(1e-3))?;
    let u0 = u0.max(u_min).min(u_max);
    let v0 = v0.max(v_min).min(v_max);
    let (_, qu0, qv0) = derivs(u0, v0)?;
    let orient = if qu0.cross(qv0).dot(fn_v) >= 0.0 { 1.0 } else { -1.0 };
    let x = any_perp(n_v);
    let y = n_v.cross(x);
    let eval_uv = |u: f64, v: f64| -> Option<(Vec3, Vec3, Vec3, f64, f64, f64)> {
        let (q, qu, qv) = derivs(u, v)?;
        let dq = q - ft;
        let h = dq.dot(n_v);
        let d_perp_sq = (dq.len2() - h * h).max(0.0);
        let sn_dot_n = (qu.cross(qv) * orient).normalized().map_or(0.0, |sn| sn.dot(n_v));
        Some((q, qu, qv, h, d_perp_sq, sn_dot_n))
    };
    let mut best_h = 0.0_f64;
    let mut best_uv = [u0, v0];
    let mut best_q = ft;
    let r_sq = r_reach * r_reach * (1.0 + 1e-6);
    let consider = |best_h: &mut f64, best_uv: &mut [f64; 2], best_q: &mut Vec3, u: f64, v: f64| -> Option<f64> {
        let (q, _, _, h, d_sq, sn_n) = eval_uv(u, v)?;
        if d_sq <= r_sq && sn_n >= -1e-6 && h > *best_h {
            *best_h = h;
            *best_uv = [u, v];
            *best_q = q;
        }
        Some(sn_n)
    };
    // Newton-steered polar sweep in the hole plane starting from `(u0, v0)`.
    for ring in [0.25, 0.5, 0.75, 1.0] {
        let rad = r_reach * ring;
        for k_i in 0..24 {
            let ang = core::f64::consts::TAU * f64::from(k_i) / 24.0;
            let (sa, ca) = ang.sin_cos();
            let target = (x * ca + y * sa) * rad;
            let (mut u, mut v) = (u0, v0);
            for _ in 0..5 {
                let Some((q, qu, qv, h, _, _)) = eval_uv(u, v) else {
                    break;
                };
                consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
                let err = target - ((q - ft) - n_v * h);
                if err.len() <= 1e-6 * r_reach {
                    break;
                }
                let au = qu - n_v * qu.dot(n_v);
                let av = qv - n_v * qv.dot(n_v);
                let (j00, j01, j10, j11) = (au.dot(x), av.dot(x), au.dot(y), av.dot(y));
                let det_j = j00 * j11 - j01 * j10;
                if det_j.abs() <= 1e-12 * au.len() * av.len() {
                    break;
                }
                let (ex, ey) = (err.dot(x), err.dot(y));
                u = (u + (j11 * ex - j01 * ey) / det_j).max(u_min).min(u_max);
                v = (v + (-j10 * ex + j00 * ey) / det_j).max(v_min).min(v_max);
            }
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
    }
    // Coarse global UV scan in case the patch folds back into the cylinder.
    for iu in 0..=8 {
        let u = u_min + (u_max - u_min) * f64::from(iu) / 8.0;
        for iv in 0..=8 {
            let v = v_min + (v_max - v_min) * f64::from(iv) / 8.0;
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
    }
    // Local coordinate refinement around the winning UV.
    let (mut du, mut dv) = ((u_max - u_min) * 0.05, (v_max - v_min) * 0.05);
    for _ in 0..16 {
        let [cu, cv] = best_uv;
        for (ou, ov) in [(du, 0.0), (-du, 0.0), (0.0, dv), (0.0, -dv), (du, dv), (-du, -dv), (du, -dv), (-du, dv)] {
            let u = (cu + ou).max(u_min).min(u_max);
            let v = (cv + ov).max(v_min).min(v_max);
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
        du *= 0.5;
        dv *= 0.5;
    }

    // Adaptive Bézier subdivision on B-spline / NURBS surfaces so a narrow peak between samples
    // inside `r_reach` cannot be missed.
    if let Some(net) = probe::surface_net(eval) {
        let [pu, pv] = net.degree;
        let [nu, nv] = net.count;
        let [uk, vk] = &net.knots;
        let ctrl = &net.ctrl;
        if pu <= MAX_SPLINE_DEGREE && pv <= MAX_SPLINE_DEGREE && uk.len() == nu + pu + 1 && vk.len() == nv + pv + 1 {
            let mut stack = Vec::new();
            for su in pu..nu {
                let Some(&u_a0) = uk.get(su) else {
                    continue;
                };
                let Some(&u_b0) = uk.get(su + 1) else {
                    continue;
                };
                if !(u_a0 < u_b0) {
                    continue;
                }
                let ua = u_a0.max(u_min);
                let ub = u_b0.min(u_max);
                if !(ua < ub) {
                    continue;
                }
                for sv in pv..nv {
                    let Some(&v_a0) = vk.get(sv) else {
                        continue;
                    };
                    let Some(&v_b0) = vk.get(sv + 1) else {
                        continue;
                    };
                    if !(v_a0 < v_b0) {
                        continue;
                    }
                    let vc = v_a0.max(v_min);
                    let vd = v_b0.min(v_max);
                    if !(vc < vd) {
                        continue;
                    }
                    // Blossom along u for each row s in 0..=pv, then along v.
                    let mut rows_u = Vec::new();
                    let mut ok = true;
                    for s in 0..=pv {
                        let mut poles = Vec::new();
                        for r in 0..=pu {
                            let idx = (sv - pv + s) * nu + (su - pu + r);
                            if let Some(&c) = ctrl.get(idx) {
                                poles.push(c);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                        if let Some(b_row) = blossom_span_1d(uk, pu, su, ua, ub, &poles) {
                            rows_u.push(b_row);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if !ok || rows_u.len() != pv + 1 {
                        continue;
                    }
                    let mut net = vec![[0.0; 4]; (pu + 1) * (pv + 1)];
                    for r in 0..=pu {
                        let mut poles_v = Vec::new();
                        for row in &rows_u {
                            if let Some(&c) = row.get(r) {
                                poles_v.push(c);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                        if let Some(b_col) = blossom_span_1d(vk, pv, sv, vc, vd, &poles_v) {
                            for (s, &val) in b_col.iter().enumerate() {
                                if let Some(slot) = net.get_mut(s * (pu + 1) + r) {
                                    *slot = val;
                                } else {
                                    ok = false;
                                }
                            }
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        stack.push(BezierPatch { nu: pu + 1, nv: pv + 1, net, ua, ub, vc, vd, depth: 0 });
                    }
                }
            }
            let mut visited = 0usize;
            while let Some(patch) = stack.pop() {
                visited += 1;
                if visited > MAX_PATCHES {
                    *capped = true;
                    break;
                }
                let Some((min_x, max_x, min_y, max_y, max_h)) = patch_bounds_in_hole(&patch.net, ft, x, y, n_v) else {
                    continue;
                };
                if max_h <= best_h + 1e-9 {
                    continue;
                }
                let cx = if min_x > 0.0 {
                    min_x
                } else if max_x < 0.0 {
                    max_x
                } else {
                    0.0
                };
                let cy = if min_y > 0.0 {
                    min_y
                } else if max_y < 0.0 {
                    max_y
                } else {
                    0.0
                };
                if cx * cx + cy * cy > r_sq {
                    continue;
                }
                let um = 0.5 * (patch.ua + patch.ub);
                let vm = 0.5 * (patch.vc + patch.vd);
                let mut any_front = false;
                for (su, sv) in [(um, vm), (patch.ua, patch.vc), (patch.ub, patch.vc), (patch.ua, patch.vd), (patch.ub, patch.vd)] {
                    if let Some(sn_n) = consider(&mut best_h, &mut best_uv, &mut best_q, su, sv)
                        && sn_n >= -1e-6
                    {
                        any_front = true;
                    }
                }
                let far_x = min_x.abs().max(max_x.abs());
                let far_y = min_y.abs().max(max_y.abs());
                let all_inside = far_x * far_x + far_y * far_y <= r_sq;
                if patch.depth < MAX_SUBDIV_DEPTH && max_h > best_h + tol.max(1e-4) && (any_front || !all_inside || patch.depth < 4) {
                    let split = if (patch.depth & 1 == 0 && patch.ub > patch.ua) || patch.vd <= patch.vc { patch.split_u() } else { patch.split_v() };
                    if let Some((a, b_p)) = split {
                        stack.push(a);
                        stack.push(b_p);
                    }
                } else if all_inside && any_front && max_h > best_h {
                    best_h = max_h;
                }
            }
        }
    }

    // If the unconstrained spline peak lies outside the face's trim, combine a ray scan on the
    // trimmed face with bisection toward `(u0, v0)`.
    if best_h > 0.0 && !probe.lies_on_face(face, arr(best_q), tol) {
        let mut trimmed_best = ray_curved_entry_rise_in_brep(probe, face, foot, n, r_reach);
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..8 {
            let mid = 0.5 * (lo + hi);
            let u = u0 + (best_uv[0] - u0) * mid;
            let v = v0 + (best_uv[1] - v0) * mid;
            if let Some((q, _, _, h, d_sq, sn_n)) = eval_uv(u, v) {
                if d_sq <= r_sq && sn_n >= -1e-6 && probe.lies_on_face(face, arr(q), tol) {
                    lo = mid;
                    trimmed_best = trimmed_best.max(h);
                } else {
                    hi = mid;
                }
            } else {
                hi = mid;
            }
        }
        return Some(trimmed_best);
    }
    Some(best_h)
}

/// A probe that accepts every point on the face up to `cut` along x and sees no rays.
struct CutProbe {
    cut: f64,
}

struct NoClassifier;

impl probe::PointMaterial for NoClassifier {
    fn material_at(&mut self, _p: [f64; 3], _tolerance: f64) -> Option<bool> {
        None
    }
}

impl BodyProbe for CutProbe {
    fn zone_tolerance(&mut self) -> f64 {
        1e-6
    }
    fn ray_hits(&mut self, _origin: [f64; 3], _direction: [f64; 3]) -> Option<Vec<probe::ProbeHit>> {
        Some(Vec::new())
    }
    fn outward_normal(&mut self, _face: usize, _p: [f64; 3]) -> Option<[f64; 3]> {
        None
    }
    fn lies_on_face(&mut self, _face: usize, p: [f64; 3], _tolerance: f64) -> bool {
        p[0] <= self.cut
    }
    fn classifier(&mut self) -> Box<dyn probe::PointMaterial + '_> {
        Box::new(NoClassifier)
    }
}

/// Clamped uniform knots of `spans` spans and degree `p` on `[0, 1]`.
fn uniform_knots(spans: usize, p: usize) -> Vec<f64> {
    let mut k = vec![0.0; p + 1];
    k.extend((1..spans).map(|i| i as f64 / spans as f64));
    k.extend(vec![1.0; p + 1]);
    k
}

/// A B-spline of `su` x `sv` spans and degree `p` on a grid of pitch `step`, heights from `z`.
fn spline(su: usize, sv: usize, p: usize, step: f64, z: impl Fn(usize, usize) -> f64) -> Surface {
    let points = (0..su + p).map(|i| (0..sv + p).map(|j| [step * i as f64, step * j as f64, z(i, j)]).collect()).collect();
    Surface::Spline { u_knots: uniform_knots(su, p), v_knots: uniform_knots(sv, p), points }
}

const TOL: f64 = 1e-4;

fn run_both(surface: &Surface, foot: [f64; 3], r_reach: f64, cut: f64) -> (Option<f64>, Option<f64>, bool) {
    let eval = probe::surface_eval(surface).expect("evaluable spline");
    let domain = [[0.0, 1.0], [0.0, 1.0]];
    let mut capped = false;
    let old =
        spline_face_entry_rise_before_fix(&eval, &mut CutProbe { cut }, 0, domain, foot, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], r_reach, TOL, &mut capped);
    let new = spline_face_entry_rise(&eval, &mut CutProbe { cut }, 0, domain, foot, [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], r_reach, TOL);
    (old, new, capped)
}

/// A flat plate with one narrow hat of height 0.5 over the first spans, a hole in the middle
/// whose reach covers the hat but whose polar samples all miss it.
fn plate_with_hat(su: usize, sv: usize) -> Surface {
    spline(su, sv, 1, 0.02, |i, j| if (i, j) == (1, 1) { 0.5 } else { 0.0 })
}

#[test]
fn bump_in_first_spans_of_a_large_face_is_not_lost_to_the_patch_cap() {
    // 60 x 40 = 2400 spans: more than MAX_PATCHES, and the hat's spans are popped last.
    let surface = plate_with_hat(60, 40);
    let (old, new, capped) = run_both(&surface, [0.6, 0.4, 0.0], 0.8, f64::INFINITY);
    assert!(capped, "the old walk must hit the cap on this face");
    assert!(old.is_some_and(|h| h < 0.1), "old result {old:?} should have missed the hat");
    let h = new.expect("rise");
    assert!((h - 0.5).abs() < 1e-6, "new result {h} should reach the hat height 0.5");
}

#[test]
fn faces_under_the_cap_give_exactly_the_old_result() {
    // Same hat on a face the old walk covered completely.
    let surface = plate_with_hat(10, 8);
    let (old, new, capped) = run_both(&surface, [0.1, 0.1, 0.0], 0.8, f64::INFINITY);
    assert!(!capped);
    assert_eq!(old.map(f64::to_bits), new.map(f64::to_bits));
    assert!((new.expect("rise") - 0.5).abs() < 1e-6);
}

#[test]
fn random_splines_under_the_cap_match_the_old_result_bit_for_bit() {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let (mut compared, mut some) = (0, 0);
    for case in 0..120 {
        let p = 1 + case % 3;
        let (su, sv) = (3 + (next() * 12.0) as usize, 3 + (next() * 12.0) as usize);
        let step = 0.5 + next();
        let heights: Vec<f64> = (0..(su + p) * (sv + p)).map(|_| if next() < 0.15 { next() * 2.0 } else { next() * 0.1 }).collect();
        let nv_ctrl = sv + p;
        let surface = spline(su, sv, p, step, |i, j| heights[i * nv_ctrl + j]);
        let eval = probe::surface_eval(&surface).expect("evaluable spline");
        let Some((q, _, _)) = probe::surface_derivs(&eval, next(), next()) else {
            continue;
        };
        let r_reach = step * (0.3 + 2.0 * next());
        let cut = if case % 4 == 0 { q[0] } else { f64::INFINITY };
        let (old, new, capped) = run_both(&surface, q, r_reach, cut);
        if capped {
            continue;
        }
        compared += 1;
        some += usize::from(old.is_some());
        assert_eq!(old.map(f64::to_bits), new.map(f64::to_bits), "case {case}: old {old:?} new {new:?}");
    }
    assert!(compared >= 80 && some >= 40, "compared {compared}, with a result {some}");
}

#[test]
fn degenerate_and_non_finite_inputs_match_the_old_result() {
    let surface = plate_with_hat(6, 5);
    let eval = probe::surface_eval(&surface).expect("evaluable spline");
    let domain = [[0.0, 1.0], [0.0, 1.0]];
    for r_reach in [0.0, f64::NAN, f64::INFINITY, 1e300] {
        let mut capped = false;
        let old = spline_face_entry_rise_before_fix(
            &eval,
            &mut CutProbe { cut: 1e9 },
            0,
            domain,
            [0.04, 0.04, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
            r_reach,
            TOL,
            &mut capped,
        );
        let new =
            spline_face_entry_rise(&eval, &mut CutProbe { cut: 1e9 }, 0, domain, [0.04, 0.04, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0], r_reach, TOL);
        // A NaN reach rejects no patch and accepts no sample, so both walks may stop at the cap
        // with nothing found; the results must still agree.
        assert_eq!(old.map(f64::to_bits), new.map(f64::to_bits), "r_reach {r_reach}");
    }
}

use crate::services::tess::EvaluateMesh as _;
use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::Body;

const X0: f64 = 41.0 + 1.0 / 6.0;
/// The arc's axis.
const CX: f64 = X0 + 21.0;

/// The arc part: a 41⅙ × 21 rectangle and, beside it, the corner a circle of radius 21 about
/// (CX, −21) leaves against the top line it touches (its arc square to the front, a knife edge
/// at the tip), extruded 10.
fn arc_part() -> Body {
    scaled_arc_part(1.0)
}

/// [`arc_part`] scaled by `k` about the origin.
fn scaled_arc_part(k: f64) -> Body {
    let p = |x: f64, y: f64| Vec2::new(x * k, y * k);
    let segs = vec![
        Seg2::Line { a: p(0.0, 0.0), b: p(0.0, -21.0) },
        Seg2::Line { a: p(0.0, -21.0), b: p(X0, -21.0) },
        Seg2::Arc { center: p(CX, -21.0), radius: 21.0 * k, start: std::f64::consts::PI, sweep: -std::f64::consts::FRAC_PI_2 },
        Seg2::Line { a: p(CX, 0.0), b: p(0.0, 0.0) },
    ];
    crate::extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 10.0 * k).unwrap().pop().unwrap()
}

/// Points on the edges at the top: the long front edge, the arc, the back edge; the uprights
/// between the front and the arc, and at the tip (a knife edge); the left top edge and the
/// left front upright.
const LONG: Vec3 = Vec3::new(20.0, -21.0, 10.0);
fn arc_top() -> Vec3 {
    let a = std::f64::consts::FRAC_PI_4;
    Vec3::new(CX - 21.0 * a.det_cos(), -21.0 + 21.0 * a.det_sin(), 10.0)
}
const BACK: Vec3 = Vec3::new(30.0, 0.0, 10.0);
const UPRIGHT: Vec3 = Vec3::new(X0, -21.0, 5.0);
const TIP: Vec3 = Vec3::new(CX, 0.0, 5.0);
const LEFT: Vec3 = Vec3::new(0.0, -10.0, 10.0);
const LEFT_FRONT: Vec3 = Vec3::new(0.0, -21.0, 5.0);

/// The volume of the body's display mesh, asserting it is closed (the legacy mesher can misread
/// a zero-angle face corner such as the tip's).
fn volume(b: &Body) -> f64 {
    crate::issue_851_tests::planned_volume(b)
}

/// What a blend (radius or distance 2) of the edges at `pts` takes off the part.
fn removed(round: bool, pts: &[Vec3]) -> f64 {
    let body = arc_part();
    let b = if round { crate::fillet(&body, pts, 2.0) } else { crate::chamfer(&body, pts, 2.0) }.unwrap();
    volume(&body) - volume(&b)
}

/// The part's material at `p`.
fn in_part(p: Vec3) -> bool {
    (0.0..=CX).contains(&p.x)
        && (-21.0..=0.0).contains(&p.y)
        && (0.0..=10.0).contains(&p.z)
        && (p.x <= X0 || (p.x - CX).det_hypot(p.y + 21.0) >= 21.0)
}

/// Rounds of radius 2 about the top front corner of the arc: what each edge's round alone
/// takes off there (between the edge and the ball, on the edge's side of its contacts).
fn off_long(p: Vec3) -> bool {
    in_part(p) && p.y < -19.0 && p.z > 8.0 && (p.y + 19.0).det_hypot(p.z - 8.0) > 2.0
}
/// The upright's ball, 2 from the front and 23 from the arc's axis.
fn upright_centre() -> f64 {
    CX - (23.0f64 * 23.0 - 4.0).sqrt()
}
fn off_upright(p: Vec3) -> bool {
    let (dx, dy) = (p.x - upright_centre(), p.y + 19.0);
    let a = dy.det_atan2(dx);
    in_part(p) && a >= -std::f64::consts::FRAC_PI_2 && a <= (-2.0f64).det_atan2(CX - upright_centre()) && dx.det_hypot(dy) > 2.0
}
fn off_arc(p: Vec3) -> bool {
    let rho = (p.x - CX).det_hypot(p.y + 21.0);
    in_part(p) && p.y >= -21.0 && rho < 23.0 && p.z > 8.0 && (rho - 23.0).det_hypot(p.z - 8.0) > 2.0
}
/// Kept when all three are rounded and the corner with them: within 2 of a ball centre 2 from
/// all three faces (z ≤ 8, y ≥ −19, 23 from the arc's axis), the nearest on a face, an edge
/// or the corner of that region.
fn kept_by_balls(p: Vec3, uc: f64) -> bool {
    let c = Vec3::new(uc, -19.0, 8.0);
    let inside = |q: Vec3| q.z <= 8.0 + 1e-12 && q.y >= -19.0 - 1e-12 && (q.x - CX).det_hypot(q.y + 21.0) >= 23.0 - 1e-12;
    if !in_part(p) {
        return false;
    }
    if inside(p) {
        return true;
    }
    let mut near = [
        c,
        Vec3::new(p.x.min(c.x), -19.0, 8.0),
        Vec3::new(c.x, -19.0, p.z.min(8.0)),
        Vec3::new(p.x, p.y, 8.0),
        Vec3::new(p.x, -19.0, p.z),
        Vec3::ZERO,
        Vec3::ZERO,
    ];
    let mut len = 5usize;
    let (dx, dy) = (p.x - CX, p.y + 21.0);
    let d = dx.det_hypot(dy);
    if d > 1e-9 {
        let (ux, uy) = (dx / d, dy / d);
        near[5] = Vec3::new(CX + ux * 23.0, -21.0 + uy * 23.0, p.z);
        near[6] = Vec3::new(CX + ux * 23.0, -21.0 + uy * 23.0, 8.0);
        len = 7;
    }
    near[..len].iter().any(|q| inside(*q) && q.dist(p) <= 2.0)
}

/// Volume of the points of the box about the corner where `f` holds (midpoint rule).
fn corner_volume(f: impl Fn(Vec3) -> bool + Sync) -> f64 {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let h = 0.02;
    let (lo, hi) = (Vec3::new(38.0, -21.0, 7.5), Vec3::new(42.5, -17.5, 10.0));
    let n = |a: f64, b: f64| ((b - a) / h).round() as usize;
    let (nx, ny, nz) = (n(lo.x, hi.x), n(lo.y, hi.y), n(lo.z, hi.z));
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(nx);
    let count: usize = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let f = &f;
            handles.push(scope.spawn(move || {
                let mut local = 0usize;
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= nx {
                        break;
                    }
                    let x = lo.x + (i as f64 + 0.5) * h;
                    for j in 0..ny {
                        let y = lo.y + (j as f64 + 0.5) * h;
                        for k in 0..nz {
                            if f(Vec3::new(x, y, lo.z + (k as f64 + 0.5) * h)) {
                                local += 1;
                            }
                        }
                    }
                }
                local
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).sum()
    });
    count as f64 * h * h * h
}

/// Two or three of the edges at the arc's top front corner rounded together: the strips cut
/// each other in a crease (the long one running on past it to end in the arc wall, as far as
/// its contact reaches along the arc's edge), and with all three a piece of the ball touching
/// the three faces fills the corner. What they take off: each round alone, less what each alone
/// takes in a box about the corner, plus what they take there together (rolling-ball rounds
/// trim each other where each one's corner region ends; with three, what no ball inside the
/// part reaches).
#[test]
fn rounds_meeting_at_a_corner_of_an_arc_wall() {
    let body = arc_part();
    let body_vol = volume(&body);
    let rem = |pts: &[Vec3]| body_vol - volume(&crate::fillet(&body, pts, 2.0).unwrap());
    let offs: [(Vec3, fn(Vec3) -> bool); 3] = [(LONG, off_long), (arc_top(), off_arc), (UPRIGHT, off_upright)];
    let uc = upright_centre();
    let combos: [&[usize]; 4] = [&[0, 2], &[0, 1], &[1, 2], &[0, 1, 2]];
    let (alone_rem, combo_rem, alone_vol, combo_vol) = std::thread::scope(|scope| {
        let body = &body;
        let offs = &offs;
        let h_alone: Vec<_> = (0..3)
            .map(|i| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || body_vol - volume(&crate::fillet(body, &[offs[i].0], 2.0).unwrap()))
                    .unwrap()
            })
            .collect();
        let h_combo: Vec<_> = combos
            .iter()
            .map(|&which| {
                let pts: Vec<Vec3> = which.iter().map(|&i| offs[i].0).collect();
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || body_vol - volume(&crate::fillet(body, &pts, 2.0).unwrap()))
                    .unwrap()
            })
            .collect();
        let alone_vol: Vec<f64> = offs.iter().map(|(_, f)| corner_volume(f)).collect();
        let combo_vol: Vec<f64> = combos
            .iter()
            .map(|&which| {
                if which.len() == 3 {
                    corner_volume(|p| in_part(p) && !kept_by_balls(p, uc))
                } else {
                    let fs: Vec<fn(Vec3) -> bool> = which.iter().map(|&i| offs[i].1).collect();
                    corner_volume(|p| fs.iter().any(|f| f(p)))
                }
            })
            .collect();
        let _ = &rem;
        (
            h_alone.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>(),
            h_combo.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>(),
            alone_vol,
            combo_vol,
        )
    });
    let alone: Vec<f64> = alone_rem.into_iter().zip(alone_vol).map(|(r, v)| r - v).collect();
    for ((which, got), together) in combos.iter().zip(combo_rem).zip(combo_vol) {
        let want = which.iter().map(|&i| alone[i]).sum::<f64>() + together;
        assert!((got - want).abs() < 0.03, "{which:?}: removed {got} vs {want}");
    }
}

/// The ball at the knife-edge tip: 2 below the top line and 23 from the arc's axis.
fn tip_ball() -> Vec2 {
    Vec2::new(CX - (23.0f64 * 23.0 - 19.0 * 19.0).sqrt(), -2.0)
}

/// Integral over the cusp between the arc and the top line (midpoint rule, the last cell of
/// each column cut at the top line), from `x0` to the tip.
fn over_cusp(x0: f64, f: impl Fn(f64, f64) -> f64 + Sync) -> f64 {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (hx, hy) = (0.001, 0.0002);
    let mut xs = Vec::new();
    let mut x = x0 + hx / 2.0;
    while x < CX {
        xs.push(x);
        x += hx;
    }
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(xs.len().max(1));
    let partials: Vec<f64> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let xs = &xs;
            let f = &f;
            handles.push(scope.spawn(move || {
                let mut local = 0.0;
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= xs.len() {
                        break;
                    }
                    let x = xs[i];
                    let lo = -21.0 + (441.0 - (x - CX) * (x - CX)).max(0.0).sqrt();
                    let n = ((0.0 - lo) / hy).ceil().max(0.0) as usize;
                    let mut col = 0.0;
                    for j in 0..n {
                        let y0 = lo + j as f64 * hy;
                        let y1 = (lo + (j + 1) as f64 * hy).min(0.0);
                        col += f(x, (y0 + y1) * 0.5) * (y1 - y0);
                    }
                    local += col * hx;
                }
                local
            }));
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    partials.into_iter().sum()
}

/// The tip's round with the arc's or the back edge's at the top, where all three meet: as at
/// the front corner, each alone less what both would take twice — over the tip's corner region,
/// the other's (above 8 + √(4 − d²), d across from its ball's path).
#[test]
fn rounds_meeting_at_a_knife_edge_tip() {
    let k = tip_ball();
    let a_min = (-21.0 - k.y).det_atan2(CX - k.x);
    let a_max = std::f64::consts::FRAC_PI_2;
    let off_tip_fast = move |x: f64, y: f64| {
        let (dx, dy) = (x - k.x, y - k.y);
        if dx * dx + dy * dy <= 4.0 {
            return false;
        }
        let a = dy.det_atan2(dx);
        a >= a_min && a <= a_max && dx.det_hypot(dy) > 2.0
    };
    let body = arc_part();
    let body_vol = volume(&body);
    let arc = arc_top();
    let arc_d = |x: f64, y: f64| 23.0 - (x - CX).det_hypot(y + 21.0);
    let back_d = |_: f64, y: f64| y + 2.0;
    let (tip, rem_arc, rem_back, got_arc, got_back, both_arc, both_back) = std::thread::scope(|scope| {
        let body = &body;
        let spawn_rem = |pts: Vec<Vec3>| {
            std::thread::Builder::new()
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, move || body_vol - volume(&crate::fillet(body, &pts, 2.0).unwrap()))
                .unwrap()
        };
        let h_tip = spawn_rem(vec![TIP]);
        let h_arc = spawn_rem(vec![arc]);
        let h_back = spawn_rem(vec![BACK]);
        let h_got_arc = spawn_rem(vec![arc, TIP]);
        let h_got_back = spawn_rem(vec![BACK, TIP]);
        let both_arc = over_cusp(k.x - 1.0, |x, y| {
            let d = arc_d(x, y);
            if d > 0.0 && d < 2.0 && off_tip_fast(x, y) { 2.0 - (4.0 - d * d).sqrt() } else { 0.0 }
        });
        let both_back = over_cusp(k.x - 1.0, |x, y| {
            let d = back_d(x, y);
            if d > 0.0 && d < 2.0 && off_tip_fast(x, y) { 2.0 - (4.0 - d * d).sqrt() } else { 0.0 }
        });
        (
            h_tip.join().unwrap(),
            h_arc.join().unwrap(),
            h_back.join().unwrap(),
            h_got_arc.join().unwrap(),
            h_got_back.join().unwrap(),
            both_arc,
            both_back,
        )
    });
    for (edge, rem_edge, got, both) in [(arc, rem_arc, got_arc, both_arc), (BACK, rem_back, got_back, both_back)] {
        let want = tip + rem_edge - both;
        assert!((got - want).abs() < want * 1e-3, "{edge:?}: removed {got} vs {want}");
    }
}

/// Chamfers of the long top edge and the arc's top edge meeting at the front corner: their
/// planes (the arc's a cone) cut each other. Each alone, less what both take: over the top's
/// corner, 10 − z above both 8 + d (d across from the front face, or from the arc toward its axis).
#[test]
fn chamfers_meeting_at_a_corner_of_an_arc_wall() {
    let h = 0.002;
    let mut both = 0.0;
    for i in 0..((44.0 - 36.0) / h) as usize {
        for j in 0..(3.0 / h) as usize {
            let (x, y) = (36.0 + (i as f64 + 0.5) * h, -21.0 + (j as f64 + 0.5) * h);
            let rho = (x - CX).det_hypot(y + 21.0);
            if in_part(Vec3::new(x, y, 9.99)) && y < -19.0 && rho < 23.0 {
                both += (2.0 - (y + 21.0).max(rho - 21.0)).max(0.0) * h * h;
            }
        }
    }
    let want = removed(false, &[LONG]) + removed(false, &[arc_top()]) - both;
    let got = removed(false, &[LONG, arc_top()]);
    assert!((got - want).abs() < want * 1e-3, "removed {got} vs {want}");
}

/// A fillet over an earlier one at the end of its edge, as a feature of its own: the new round
/// ends in the earlier one (running on past it across the next face when the earlier one's end
/// is shorter than the new round), taking off what the two take together.
#[test]
fn a_round_ending_in_an_earlier_round_matches_both_together() {
    for (first, then) in [
        (LONG, LEFT),
        (LONG, LEFT_FRONT),
        (LONG, arc_top()),
        (arc_top(), LONG),
        (LONG, UPRIGHT),
        (arc_top(), UPRIGHT),
        // At the knife-edge tip, where the first round's end takes in the tip's corner.
        (arc_top(), TIP),
        (BACK, TIP),
        (arc_top(), BACK),
        // The other order (the arc's round once left 0.05 mm³ more at the knife-edge tip).
        (BACK, arc_top()),
    ] {
        one_then_the_other(first, then);
    }
}

/// The edge at `first` rounded (2), then the one at `then` as a fillet of its own, each with its
/// tangent chain as the Fillet feature rounds by default (tangent propagation), against the same
/// edges of the part rounded together: the picks' chains, and every edge of the part that the
/// second round's chain carried on into across the first round (the left front upright, after
/// the front edge's round: the left top edge runs on round that round's end arc and down the
/// upright, a sphere octant at the corner where the three rounds meet).
fn one_then_the_other(first: Vec3, then: Vec3) {
    let body = arc_part();
    let chained = |b: &Body, pts: &[Vec3]| crate::tangent_chain(b, pts).unwrap();
    let step = crate::fillet(&body, &chained(&body, &[first]), 2.0).unwrap_or_else(|e| panic!("{first:?}: {e}"));
    let second = chained(&step, &[then]);
    let after = crate::fillet(&step, &second, 2.0).unwrap_or_else(|e| panic!("{first:?} then {then:?}: {e}"));
    let v = volume(&after);
    // The part's own edges among the second chain's (points on an edge of the part).
    let mut picks = vec![first, then];
    picks.extend(second.iter().skip(1).filter(|p| crate::tangent_chain(&body, &[**p]).is_ok()));
    let together = volume(&crate::fillet(&body, &chained(&body, &picks), 2.0).unwrap());
    // Within the display meshes' accuracy (two different B-reps, meshed apart).
    assert!((v - together).abs() < 5e-3, "{first:?} then {then:?}: {v} vs together {together} ({picks:?})");
}

/// Edges rounded together come out the same in any order: a round made first doesn't carry the
/// next one on along its arc into edges nobody selected.
#[test]
fn rounds_together_in_any_order() {
    let body = arc_part();
    let pairs = [(UPRIGHT, LONG), (TIP, arc_top()), (TIP, BACK)];
    let jobs: Vec<(usize, [Vec3; 2])> = pairs.iter().enumerate().flat_map(|(i, &(a, b))| [(i * 2, [a, b]), (i * 2 + 1, [b, a])]).collect();
    let vols: Vec<f64> = std::thread::scope(|scope| {
        let body = &body;
        let handles: Vec<_> = jobs
            .iter()
            .map(|&(_, pts)| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || volume(&crate::fillet(body, &pts, 2.0).unwrap()))
                    .unwrap()
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for (i, &(a, b)) in pairs.iter().enumerate() {
        let (ab, ba) = (vols[i * 2], vols[i * 2 + 1]);
        assert!((ab - ba).abs() < 1e-3, "{a:?} + {b:?}: {ab} vs {ba}");
    }
}

/// The blends this part has corners in (and the back edge, rounded into the tip) at
/// 0.01 and 100 times the part's size, the radius scaled with it: they take off what they take at
/// full size, scaled by the cube, so the tolerances and limits follow the model's size.
#[test]
fn corner_blends_hold_at_any_scale() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let cases: [(&str, Vec<Vec<Vec3>>); 6] = [
        ("tip and arc", vec![vec![TIP, arc_top()]]),
        ("arc and tip", vec![vec![arc_top(), TIP]]),
        ("back into the tip", vec![vec![BACK]]),
        ("arc, then tip", vec![vec![arc_top()], vec![TIP]]),
        ("back, then tip", vec![vec![BACK], vec![TIP]]),
        ("arc, then back", vec![vec![arc_top()], vec![BACK]]),
    ];
    let scales = [1.0_f64, 0.01, 100.0];
    let bases: Vec<(f64, Body, f64)> = scales
        .iter()
        .map(|&k| {
            let body = scaled_arc_part(k);
            let vol = body.mesh_plan(&crate::MeshTolerance::chord(2e-4 * k)).unwrap().evaluate_mesh().measure().volume;
            (k, body, vol)
        })
        .collect();
    let total = cases.len() * scales.len();
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |w| w.get()).min(total);
    let mut values = vec![[0.0_f64; 3]; cases.len()];
    let partials: Vec<Vec<(usize, usize, f64)>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let next = &next;
            let cases = &cases;
            let bases = &bases;
            handles.push(
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let mut local = Vec::new();
                        loop {
                            let idx = next.fetch_add(1, Ordering::Relaxed);
                            if idx >= total {
                                break;
                            }
                            let ci = idx / 3;
                            let si = idx % 3;
                            let (k, body, base_vol) = &bases[si];
                            let k = *k;
                            let steps = &cases[ci].1;
                            let mut b = body.clone();
                            for pts in steps {
                                let pts: Vec<Vec3> = pts.iter().map(|p| *p * k).collect();
                                b = crate::fillet(&b, &pts, 2.0 * k).unwrap_or_else(|e| panic!("at {k}x: {steps:?}: {e}"));
                                assert!(b.validity().is_empty(), "at {k}x: {steps:?}: {:?}", b.validity());
                            }
                            let vol = b.mesh_plan(&crate::MeshTolerance::chord(2e-4 * k)).unwrap().evaluate_mesh().measure().volume;
                            local.push((ci, si, (base_vol - vol) / (k * k * k)));
                        }
                        local
                    })
                    .unwrap(),
            );
        }
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for chunk in partials {
        for (ci, si, v) in chunk {
            values[ci][si] = v;
        }
    }
    for (ci, (name, _)) in cases.iter().enumerate() {
        let full = values[ci][0];
        for (si, &k) in scales.iter().enumerate().skip(1) {
            let got = values[ci][si];
            assert!((got - full).abs() < full * 1e-4, "{name} at {k}x: removed {got} (scaled back) vs {full}");
        }
    }
}

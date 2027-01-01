//! Two edges that meet at a block's corner, rounded in one fillet, where one round reaches the far
//! end of the other edge: that edge must not go without its round and without a word (#45896, #45899).

use std::f64::consts::PI;

use cad_geom::det::DetMath;
use solidcore_record::Vec3;

use crate::{Body, FilletTurn, blend::fillet_each_removing, build::box_solid, fillet_removing, measure, rigor};

/// How far the round of radius `r` has gone off its side at the depth `t` under the face it rolls on.
fn taken(r: f64, t: f64) -> f64 {
    if t < r { r - (r * r - (r - t) * (r - t)).max(0.0).sqrt() } else { 0.0 }
}

/// The part of the `a` x `b` rectangle from (`x`, `y`) to its far corner, which is rounded with `r`.
fn rest(a: f64, b: f64, r: f64, [x, y]: [f64; 2]) -> f64 {
    if x >= a || y >= b {
        return 0.0;
    }
    if r == 0.0 {
        return (a - x) * (b - y);
    }
    // under the arc, from `u` beside its centre
    let under = |u: f64| (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).clamp(-1.0, 1.0).det_asin()) / 2.0;
    let low = b - r - y;
    let from = (x - (a - r)).max(0.0);
    let to = if low >= 0.0 { r } else { (r * r - low * low).max(0.0).sqrt() };
    let arc = if to > from { under(to) - under(from) + low * (to - from) } else { 0.0 };
    (a - r - x).max(0.0) * (b - y) + arc
}

/// What two rounds along the sides `a` and `b` of a block's top leave of it, its far upright edge
/// rounded with `far`: the rest of its section at each depth, summed over the depth.
fn kept([a, b, h]: [f64; 3], [along_a, along_b]: [f64; 2], far: f64) -> f64 {
    let mut cuts = [0.0, along_a.min(h), along_b.min(h), h];
    cuts.sort_by(f64::total_cmp);
    let steps = 20_000;
    cuts.windows(2)
        .map(|cut| {
            let half = (cut[1] - cut[0]) / 2.0;
            let at = |i: i32| {
                let turn = PI * (f64::from(i) + 0.5) / f64::from(steps);
                let t = cut[0] + half * (1.0 - turn.det_cos());
                rest(a, b, far, [taken(along_b, t), taken(along_a, t)]) * half * turn.det_sin()
            };
            (0..steps).map(at).sum::<f64>() * PI / f64::from(steps)
        })
        .sum()
}

/// The two top edges that meet at the origin's corner.
fn picks([a, b, h]: [f64; 3]) -> [Vec3; 2] {
    [Vec3::new(a / 2.0, 0.0, h), Vec3::new(0.0, b / 2.0, h)]
}

/// The volume of `body` with both rounds, or why it is refused.
fn volume(body: &Body, size: [f64; 3], radii: [f64; 2]) -> Result<f64, String> {
    let (made, _) = fillet_each_removing(body, &picks(size), &radii, FilletTurn::Mitre).map_err(|e| e.to_string())?;
    assert!(made.validity().is_empty(), "{size:?} at {radii:?}: {:?}", made.validity());
    Ok(measure(&made).unwrap().volume)
}

/// One radius the other edge's length, the second 0.00005 to 0.00008 mm short of the first edge's: the
/// fillet in one go left the second round out. The right part, or a refusal.
#[test]
fn a_corner_edge_is_not_left_without_its_round_in_silence() {
    for size @ [a, b, h] in [[11.64, 6.094, 7.2], [20.1, 35.676, 25.0], [40.5, 14.7, 30.7], [30.2, 91.212, 52.268]] {
        let body = box_solid(Vec3::ZERO, Vec3::new(a, b, h)).unwrap();
        for short in [5.2e-5, 6.9e-5, 7.9e-5] {
            for radii in [[b - short, a], [b, a - short]] {
                for how in [rigor::Rigor::Fast, rigor::Rigor::Certified] {
                    if let Ok(got) = rigor::with_rigor(how, || volume(&body, size, radii)) {
                        let want = kept(size, radii, 0.0);
                        assert!((got - want).abs() < 1e-4 * a * b * h, "{size:?} at {radii:?}, {how:?}: {got}, not {want}");
                    }
                }
            }
        }
    }
}

/// The same corner on a block whose far upright edge was rounded before (#45899): right or refused.
#[test]
fn a_corner_beside_an_earlier_round_keeps_both_its_rounds_or_is_refused() {
    let (size, far) = ([20.1, 35.676, 25.0], 2.025);
    let [a, b, h] = size;
    let block = box_solid(Vec3::ZERO, Vec3::new(a, b, h)).unwrap();
    let (body, _) = fillet_removing(&block, &[Vec3::new(a, b, h / 2.0)], far, FilletTurn::Mitre).unwrap();
    for short in [2.5e-5, 3e-5, 4e-5, 5e-5, 6e-5] {
        let radii = [b, a - short];
        if let Ok(got) = volume(&body, size, radii) {
            let want = kept(size, radii, far);
            assert!((got - want).abs() < 1e-4 * a * b * h, "{short} short: {got}, not {want}");
        }
    }
}

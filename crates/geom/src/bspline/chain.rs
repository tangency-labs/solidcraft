//! Whether a chain of rational Bézier pieces in a plane meets itself.

use super::HPoint;

/// Split a Bézier curve at `x` (de Casteljau): control points of `[0, x]` and `[x, 1]`.
fn split(ctrl: &[HPoint], x: f64) -> (Vec<HPoint>, Vec<HPoint>) {
    let mut left = Vec::with_capacity(ctrl.len());
    let mut right = Vec::with_capacity(ctrl.len());
    let mut pts = ctrl.to_vec();
    while let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
        left.push(f);
        right.push(l);
        pts = pts.windows(2).map(|w| if let [a, b] = w { *a * (1.0 - x) + *b * x } else { HPoint::ZERO }).collect();
    }
    right.reverse();
    (left, right)
}

/// Rounds of halving [`chain_meets_itself`] tries before it answers that the chain may meet
/// itself.
const MEET_ROUNDS: usize = 16;

/// The most pieces [`chain_meets_itself`] halves a chain into.
const MEET_PIECES: usize = 2048;

/// Whether the curve made of the rational Bézier pieces `chain`, end to end, in the x-y plane,
/// crosses or touches itself (`closed`: the last piece also runs into the first). `false` says it
/// does neither; `true` also where that cannot be shown: a cusp, a weight that is not positive,
/// stretches nearer than a millionth of the curve's size, or too many pieces.
///
/// A stretch whose control polygon legs all lie within a right angle of one direction only goes
/// forward along it, so it cannot meet itself; two other pieces cannot meet where the boxes round
/// their control points are apart. Pieces neither settles are halved and asked again.
pub fn chain_meets_itself(chain: &[Vec<HPoint>], closed: bool) -> bool {
    let usable = |p: &HPoint| p.is_finite() && p.w > 0.0;
    if !chain.iter().all(|c| !c.is_empty() && c.iter().all(usable)) {
        return true;
    }
    let extent = chain.iter().flatten().fold(0.0, |m: f64, p| m.max((p.x / p.w).abs()).max((p.y / p.w).abs()));
    let near = 1e-6 * (1.0 + extent);
    let mut pieces = chain.to_vec();
    for _ in 0..MEET_ROUNDS {
        if pieces.len() > MEET_PIECES {
            return true;
        }
        let shapes: Vec<PlaneShape> = pieces.iter().map(|c| PlaneShape::of(c)).collect();
        let mut open = vec![false; shapes.len()];
        // The directions every piece up to one goes forward along, and every piece from one on:
        // a closed chain's other way round from one piece to another.
        let up_to: Vec<u8> = shapes
            .iter()
            .scan(u8::MAX, |m, s| {
                *m &= s.forward;
                Some(*m)
            })
            .collect();
        let mut from: Vec<u8> = shapes
            .iter()
            .rev()
            .scan(u8::MAX, |m, s| {
                *m &= s.forward;
                Some(*m)
            })
            .collect();
        from.reverse();
        let mut unsettled = Vec::new();
        for (i, (a, before)) in shapes.iter().zip(&up_to).enumerate() {
            let mut run = a.forward;
            if run == 0 {
                unsettled.push(i);
            }
            for (j, (b, after)) in shapes.iter().zip(&from).enumerate().skip(i + 1) {
                run &= b.forward;
                if run == 0 && !(closed && before & after != 0) && a.may_meet(b, near) {
                    unsettled.extend([i, j]);
                }
            }
        }
        if unsettled.is_empty() {
            return false;
        }
        for i in unsettled {
            if let Some(o) = open.get_mut(i) {
                *o = true;
            }
        }
        pieces = pieces
            .into_iter()
            .zip(open)
            .flat_map(|(c, halve)| {
                if halve {
                    let (a, b) = split(&c, 0.5);
                    vec![a, b]
                } else {
                    vec![c]
                }
            })
            .collect();
    }
    true
}

/// What [`chain_meets_itself`] asks of one piece.
struct PlaneShape {
    /// The low and high corners of the box round its control points.
    low: (f64, f64),
    high: (f64, f64),
    /// A bit for each of eight directions that every leg of its control polygon goes forward
    /// along.
    forward: u8,
}

impl PlaneShape {
    fn of(ctrl: &[HPoint]) -> PlaneShape {
        const WAYS: [(f64, f64); 8] = [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0), (1.0, -1.0)];
        let points: Vec<(f64, f64)> = ctrl.iter().map(|p| (p.x / p.w, p.y / p.w)).collect();
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &points {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let mut forward = u8::MAX;
        for (a, b) in points.iter().zip(points.iter().skip(1)) {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            for (bit, way) in WAYS.iter().enumerate() {
                if dx * way.0 + dy * way.1 <= 0.0 {
                    forward &= !(1 << bit);
                }
            }
        }
        PlaneShape { low, high, forward }
    }

    fn may_meet(&self, o: &PlaneShape, near: f64) -> bool {
        self.low.0 <= o.high.0 + near && o.low.0 <= self.high.0 + near && self.low.1 <= o.high.1 + near && o.low.1 <= self.high.1 + near
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cubic x = 5 (s³ − 3s), y = 5 s² for s in −3…3 crosses itself at (0, 15), at
    /// s = ±√3, so does it halved at s = 0, where the crossing is between the halves. A wave
    /// that only goes forward does not, nor do a closed diamond's four sides, which do where two
    /// opposite corners are swapped.
    #[test]
    fn a_chain_that_crosses_itself_is_told_from_one_that_does_not() {
        let at = |x: f64, y: f64| HPoint { x, y, z: 0.0, w: 1.0 };
        let looped = vec![at(-90.0, 45.0), at(150.0, -15.0), at(-150.0, -15.0), at(90.0, 45.0)];
        let (first, second) = split(&looped, 0.5);
        assert!(chain_meets_itself(&[looped], false));
        assert!(chain_meets_itself(&[first, second], false));
        let wave = vec![at(0.0, 0.0), at(10.0, 30.0), at(20.0, -30.0), at(30.0, 0.0)];
        assert!(!chain_meets_itself(&[wave], false));
        let corners = [at(1.0, 0.0), at(0.0, 1.0), at(-1.0, 0.0), at(0.0, -1.0)];
        let sides = |order: [usize; 5]| -> Vec<Vec<HPoint>> {
            let p: Vec<HPoint> = order.iter().filter_map(|&i| corners.get(i).copied()).collect();
            p.windows(2).map(<[HPoint]>::to_vec).collect()
        };
        assert!(!chain_meets_itself(&sides([0, 1, 2, 3, 0]), true));
        assert!(chain_meets_itself(&sides([0, 2, 1, 3, 0]), true));
    }
}

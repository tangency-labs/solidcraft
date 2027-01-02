//! How far a sheet metal bend must end from a corner to stay a clearance away from the material
//! round it: the bend's ring sector swept along its axis, against convex hulls of that material.
//!
//! Both solids are taken as convex hulls of points, each holding the solid it stands for, so a
//! "clear" answer is never wrong: it is given only with a direction that separates the two hulls
//! by the clearance. An answer the search cannot settle is "not clear".

use crate::det::DetMath as _;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// Steps of a bend's turn its outer arc is circumscribed over.
const ARC_STEPS: u32 = 8;

/// Steps of the closest point search before it gives up.
const SEARCH_STEPS: usize = 64;

/// Halvings of the span a bend's end is sought in.
const HALVINGS: usize = 40;

/// How far below 0 a weight on a simplex may round and still be on it.
const ROUNDED: f64 = -1e-12;

/// A bend as the solid it sweeps: the ring sector between two radii round its axis, from the
/// direction `face` turned through `turn` toward `across`, carried along `run`.
#[derive(Clone, Copy, Debug)]
pub struct BendSweep {
    /// The point of the bend's axis level with the start of its edge.
    pub axis: Vec3,
    /// Unit direction from the axis to where the bend leaves its first face.
    pub face: Vec3,
    /// Unit direction square to `face` and to the axis, toward the turn.
    pub across: Vec3,
    /// The angle turned, radians, at most a half turn.
    pub turn: f64,
    /// The inner radius.
    pub inner: f64,
    /// The outer radius.
    pub outer: f64,
    /// The bend's edge, from its start to its end: it lies along the axis.
    pub run: Vec3,
}

impl BendSweep {
    /// Points whose convex hull holds the bend between `from` and `to` along its edge. `None`
    /// where the sweep has no direction or turns through more than a half turn.
    #[must_use]
    pub fn hull(&self, from: f64, to: f64) -> Option<Vec<Vec3>> {
        let along = self.run.normalized()?;
        if !(0.0..=std::f64::consts::PI + 1e-9).contains(&self.turn) {
            return None;
        }
        let step = self.turn / f64::from(ARC_STEPS);
        // The tangents at the two ends of a step of the arc cross this far out, at its middle.
        let past = self.outer / (0.5 * step).det_cos();
        let section = [
            (0.0, self.inner),
            (self.turn, self.inner),
            (0.0, self.outer),
            (self.turn, self.outer),
        ]
        .into_iter()
        .chain((0..ARC_STEPS).map(|k| ((f64::from(k) + 0.5) * step, past)));
        Some(
            section
                .flat_map(|(angle, radius)| {
                    let p = self.axis
                        + self.face * (radius * angle.det_cos())
                        + self.across * (radius * angle.det_sin());
                    [p + along * from, p + along * to]
                })
                .collect(),
        )
    }
}

/// Material a bend keeps clear of: the convex hull of `points`, by `clearance`.
#[derive(Clone, Debug)]
pub struct Obstacle {
    /// Points whose convex hull holds the material.
    pub points: Vec<Vec3>,
    /// How far the bend stays from it, more than 0.
    pub clearance: f64,
}

/// Whether the bend from `from` to `most` along its edge is shown to be every obstacle's
/// clearance away from it.
#[must_use]
pub fn clear_from(sweep: &BendSweep, obstacles: &[Obstacle], from: f64, most: f64) -> bool {
    sweep.hull(from, most).is_some_and(|h| {
        obstacles
            .iter()
            .all(|o| hulls_apart(&h, &o.points, o.clearance))
    })
}

/// The least distance along its edge, from `least` up to `most`, that the bend may start at and
/// still be every obstacle's clearance away from it over the whole stretch from there to `most`.
/// What lies past `most` is not looked at. `most` where no shorter start is shown to be clear.
#[must_use]
pub fn clear_start(sweep: &BendSweep, obstacles: &[Obstacle], least: f64, most: f64) -> f64 {
    if !(least.is_finite() && most.is_finite() && least < most) {
        return most;
    }
    let clear = |from: f64| clear_from(sweep, obstacles, from, most);
    if clear(least) {
        return least;
    }
    // A later start sweeps less, so it is clear if an earlier one is.
    let (mut blocked, mut open) = (least, most);
    for _ in 0..HALVINGS {
        let mid = 0.5 * (blocked + open);
        if clear(mid) {
            open = mid;
        } else {
            blocked = mid;
        }
    }
    open
}

/// Whether the convex hulls of `a` and of `b` are shown to be at least `clearance` apart. False
/// where they are nearer, where either is empty or not finite, or where `clearance` is not more
/// than 0.
#[must_use]
pub fn hulls_apart(a: &[Vec3], b: &[Vec3], clearance: f64) -> bool {
    let Some((&a0, &b0)) = a.first().zip(b.first()) else {
        return false;
    };
    // Every point, not only those the search meets: an ordering may pass a NaN over, by its sign.
    if !a
        .iter()
        .chain(b)
        .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite())
    {
        return false;
    }
    // The closest point to the origin of the hull of the differences `a - b` (Gilbert, Johnson
    // and Keerthi's search).
    let mut nearest = a0 - b0;
    let mut simplex = vec![nearest];
    for _ in 0..SEARCH_STEPS {
        let distance = nearest.len();
        // `nearest` is a difference of two points of the hulls, so they are no farther apart.
        if !(clearance > 0.0 && distance >= clearance && distance.is_finite()) {
            return false;
        }
        let way = nearest * (1.0 / distance);
        let reach = |p: &&Vec3, q: &&Vec3| p.dot(way).total_cmp(&q.dot(way));
        let Some((&low, &high)) = a.iter().min_by(reach).zip(b.iter().max_by(reach)) else {
            return false;
        };
        // Along `way` all of `a` lies this far past all of `b`: they are at least that far apart.
        if low.dot(way) - high.dot(way) >= clearance {
            return true;
        }
        let next = low - high;
        if simplex.contains(&next) {
            return false;
        }
        simplex.push(next);
        let Some((point, kept)) = closest_of(&simplex) else {
            return false;
        };
        nearest = point;
        simplex = kept;
    }
    false
}

/// The point of the hull of at most four points nearest the origin, and the fewest of them whose
/// hull holds it.
fn closest_of(points: &[Vec3]) -> Option<(Vec3, Vec<Vec3>)> {
    let subsets = 1_u32 << points.len().min(4);
    (1..subsets)
        .filter_map(|mask| {
            let part: Vec<Vec3> = points
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, p)| *p)
                .collect();
            Some((inside_foot(&part)?, part))
        })
        .min_by(|(p, _), (q, _)| p.len2().total_cmp(&q.len2()))
}

/// The foot of the origin on the line, plane or space through `points`, where it falls inside
/// their simplex; `None` where it falls outside, or the points are (nearly) dependent.
fn inside_foot(points: &[Vec3]) -> Option<Vec3> {
    /// A simplex this flat against its sides' lengths is left to its faces.
    const FLAT: f64 = 1e-20;
    match *points {
        [a] => Some(a),
        [a, b] => {
            let e = b - a;
            let t = -a.dot(e) / e.len2();
            (t >= ROUNDED && 1.0 - t >= ROUNDED).then(|| a + e * t)
        }
        [a, b, c] => {
            let (e, f, to) = (b - a, c - a, -a);
            let n = e.cross(f);
            let nn = n.len2();
            if !(nn.is_finite() && nn > FLAT * e.len2() * f.len2()) {
                return None;
            }
            let (s, t) = (to.cross(f).dot(n) / nn, e.cross(to).dot(n) / nn);
            (s >= ROUNDED && t >= ROUNDED && 1.0 - s - t >= ROUNDED).then(|| a + e * s + f * t)
        }
        [a, b, c, d] => {
            let (e, f, g, to) = (b - a, c - a, d - a, -a);
            let volume = e.dot(f.cross(g));
            if !(volume.is_finite() && volume * volume > FLAT * e.len2() * f.len2() * g.len2()) {
                return None;
            }
            let s = to.dot(f.cross(g)) / volume;
            let t = to.dot(g.cross(e)) / volume;
            let u = to.dot(e.cross(f)) / volume;
            [s, t, u, 1.0 - s - t - u]
                .iter()
                .all(|w| *w >= ROUNDED)
                .then_some(Vec3::default())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(at: Vec3) -> Vec<Vec3> {
        (0..8_u32)
            .map(|i| {
                let side = |bit: u32| f64::from((i >> bit) & 1);
                at + Vec3::new(side(0), side(1), side(2))
            })
            .collect()
    }

    #[test]
    fn hulls_apart_answers_by_the_true_distance() {
        let a = cube(Vec3::default());
        // Face to face, edge to edge and corner to corner.
        for (at, distance) in [
            (Vec3::new(3.0, 0.0, 0.0), 2.0),
            (Vec3::new(4.0, 5.0, 0.0), 5.0),
            (Vec3::new(2.0, 3.0, 3.0), 3.0),
        ] {
            let b = cube(at);
            assert!(hulls_apart(&a, &b, distance - 1e-6), "{at:?}");
            assert!(!hulls_apart(&a, &b, distance + 1e-6), "{at:?}");
        }
        assert!(!hulls_apart(&a, &cube(Vec3::new(0.5, 0.5, 0.5)), 1e-6));
        assert!(!hulls_apart(&a, &[], 1.0));
        assert!(!hulls_apart(&a, &[Vec3::new(f64::NAN, 0.0, 0.0)], 1.0));
        // One bad point among good ones, of either sign and in either hull.
        for bad in [f64::NAN, -f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut b = cube(Vec3::new(3.0, 0.0, 0.0));
            b.push(Vec3::new(4.0, bad, 0.0));
            assert!(!hulls_apart(&a, &b, 0.5), "{bad}");
            assert!(!hulls_apart(&b, &a, 0.5), "{bad}");
        }
    }

    /// A quarter bend along Z, outer radius 2, and a block whose face stands at x = 5: the bend
    /// starts where it has passed the block's top by the clearance.
    #[test]
    fn a_bend_starts_past_the_material_beside_it() {
        let sweep = BendSweep {
            axis: Vec3::default(),
            face: Vec3::new(1.0, 0.0, 0.0),
            across: Vec3::new(0.0, 1.0, 0.0),
            turn: std::f64::consts::FRAC_PI_2,
            inner: 1.0,
            outer: 2.0,
            run: Vec3::new(0.0, 0.0, 10.0),
        };
        let block = |x: f64| Obstacle {
            points: cube(Vec3::new(x, 0.0, 0.0)),
            clearance: 0.5,
        };
        let start = clear_start(&sweep, &[block(1.5)], 0.0, 8.0);
        assert!((start - 1.5).abs() < 1e-6, "{start}");
        assert!(clear_start(&sweep, &[block(5.0)], 0.0, 8.0).abs() < 1e-12);
        let held = Obstacle {
            points: vec![Vec3::new(1.5, 0.0, 8.0)],
            clearance: 0.5,
        };
        assert!((clear_start(&sweep, &[held], 0.0, 8.0) - 8.0).abs() < 1e-12);
    }
}

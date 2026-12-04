//! Deterministic, position-dependent light selection for finite emitters.
//! This is an experimental CPU/reference component, not a production renderer.
//! Returned probabilities are discrete light-ID PMFs, not directional PDFs.

use std::{cmp::Ordering, collections::BTreeMap, error::Error, fmt};

const MAX_COORD: f64 = 1.0e100;
const MIN_DISTANCE: f64 = 1.0e-100;
// Keep support for every positive-power leaf, even when importance underflows.
// A balanced tree cannot exceed usize::BITS levels; this clamp also
// keeps the multiplied f64 PMF representable at every feasible depth.
const MIN_BRANCH_PMF: f64 = 1.0 / 65_536.0; // 2^-16, exact in binary.

pub type Point = [f64; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    pub fn point(position: Point) -> Self {
        Self { min: position, max: position }
    }

    fn valid(self) -> bool {
        valid_point(self.min) && valid_point(self.max) &&
            (0..3).all(|axis| self.min[axis] <= self.max[axis])
    }

    fn union(self, rhs: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(rhs.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(rhs.max[i])),
        }
    }

    fn center(self, axis: usize) -> f64 {
        (self.min[axis] + self.max[axis]) * 0.5
    }

    fn metric(self, shading: Point, floor2: f64) -> f64 {
        let mut d2 = 0.0;
        let mut span2 = 0.0;
        for (i, p) in shading.into_iter().enumerate() {
            let d = (self.min[i] - p).max(p - self.max[i]).max(0.0);
            let span = self.max[i] - self.min[i];
            d2 += d * d;
            span2 += span * span;
        }
        // A wide box that happens to overlap the shading point should not
        // receive the same importance as an infinitesimally close emitter.
        d2.max(floor2).max(span2 * (1.0 / 64.0))
    }
}

fn valid_point(p: Point) -> bool {
    p.into_iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Stable authored light ID; input order is not used as a tie-breaker.
    pub id: u64,
    pub bounds: Bounds,
    /// Nonnegative relative power in consistent scene units, accounting for
    /// area, emission strength, and emitter type; this module does not infer it.
    pub power: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    pub id: u64,
    pub pmf: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightTreeError {
    InvalidDistanceFloor,
    InvalidBounds(u64),
    InvalidPower(u64),
    DuplicateId(u64),
    PowerOverflow,
    InvalidShadingPoint,
    InvalidVariate,
}

impl fmt::Display for LightTreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "light selection tree: {self:?}")
    }
}
impl Error for LightTreeError {}

#[derive(Clone, Debug)]
enum Kind {
    Leaf(u64),
    Branch { left: usize, right: usize },
}

#[derive(Clone, Debug)]
struct Node {
    bounds: Bounds,
    power: f64,
    parent: Option<usize>,
    kind: Kind,
}

#[derive(Clone, Debug)]
pub struct LightTree {
    nodes: Vec<Node>,
    leaves: BTreeMap<u64, usize>,
    distance_floor2: f64,
}

impl LightTree {
    /// Zero-power lights are excluded, but all inputs must be valid and IDs
    /// unique. An empty tree is valid and means no eligible finite emitters.
    pub fn new(lights: &[Light], distance_floor: f64) -> Result<Self, LightTreeError> {
        if !distance_floor.is_finite() || !(MIN_DISTANCE..=MAX_COORD).contains(&distance_floor) {
            return Err(LightTreeError::InvalidDistanceFloor);
        }
        let mut lights = lights.to_vec();
        lights.sort_unstable_by_key(|l| l.id);
        for (i, l) in lights.iter().enumerate() {
            if i > 0 && lights[i - 1].id == l.id {
                return Err(LightTreeError::DuplicateId(l.id));
            }
            if !l.bounds.valid() {
                return Err(LightTreeError::InvalidBounds(l.id));
            }
            if !l.power.is_finite() || l.power < 0.0 {
                return Err(LightTreeError::InvalidPower(l.id));
            }
        }
        lights.retain(|l| l.power > 0.0);
        let mut tree = Self {
            nodes: Vec::new(),
            leaves: BTreeMap::new(),
            distance_floor2: distance_floor * distance_floor,
        };
        if !lights.is_empty() {
            tree.build(&mut lights, None)?;
        }
        Ok(tree)
    }

    pub fn len(&self) -> usize {
        self.leaves.len()
    }

    pub fn is_empty(&self) -> bool {
        self.leaves.is_empty()
    }

    fn build(&mut self, lights: &mut [Light], parent: Option<usize>) -> Result<usize, LightTreeError> {
        let index = self.nodes.len();
        let first = lights[0];
        let bounds = lights.iter().fold(first.bounds, |a, b| a.union(b.bounds));
        self.nodes.push(Node { bounds, power: first.power, parent, kind: Kind::Leaf(first.id) });
        if lights.len() == 1 {
            self.leaves.insert(first.id, index);
            return Ok(index);
        }

        // Balanced count split: use extent of centroids, then stable ID ties.
        let mut axis = 0;
        let mut span = -1.0;
        for i in 0..3 {
            let (lo, hi) = lights.iter().map(|l| l.bounds.center(i))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), c| (lo.min(c), hi.max(c)));
            if hi - lo > span {
                axis = i;
                span = hi - lo;
            }
        }
        let mid = lights.len() / 2;
        lights.select_nth_unstable_by(mid, |a, b| {
            match a.bounds.center(axis).total_cmp(&b.bounds.center(axis)) {
                Ordering::Equal => a.id.cmp(&b.id),
                other => other,
            }
        });
        let (lo, hi) = lights.split_at_mut(mid);
        let left = self.build(lo, Some(index))?;
        let right = self.build(hi, Some(index))?;
        let power = self.nodes[left].power + self.nodes[right].power;
        if !power.is_finite() {
            return Err(LightTreeError::PowerOverflow);
        }
        self.nodes[index].power = power;
        self.nodes[index].kind = Kind::Branch { left, right };
        Ok(index)
    }

    fn left_pmf(&self, shading: Point, left: usize, right: usize) -> f64 {
        let l = &self.nodes[left];
        let r = &self.nodes[right];
        let ld = l.bounds.metric(shading, self.distance_floor2);
        let rd = r.bounds.metric(shading, self.distance_floor2);
        let scale = l.power.max(r.power);
        let near = ld.min(rd);
        let a = (l.power / scale) * (near / ld);
        let b = (r.power / scale) * (near / rd);
        // Scaled terms are in [0,1]; the log fallback handles even scenarios
        // where neither combined normalized score is representable.
        let p = if a + b > 0.0 {
            a / (a + b)
        } else {
            let log_ratio = (r.power.ln() - rd.ln()) - (l.power.ln() - ld.ln());
            1.0 / (1.0 + log_ratio.exp())
        };
        p.clamp(MIN_BRANCH_PMF, 1.0 - MIN_BRANCH_PMF)
    }

    /// Select using one independent uniform in [0,1) per visited depth.
    /// Reserve these depth dimensions separately from lens/BSDF/directional
    /// light dimensions. A singleton consumes no random draws.
    pub fn sample(
        &self,
        shading: Point,
        mut uniform_at_depth: impl FnMut(usize) -> f64,
    ) -> Result<Option<Selection>, LightTreeError> {
        if !valid_point(shading) {
            return Err(LightTreeError::InvalidShadingPoint);
        }
        if self.is_empty() {
            return Ok(None);
        }
        let mut node = 0;
        let mut pmf = 1.0;
        let mut depth = 0;
        loop {
            match self.nodes[node].kind {
                Kind::Leaf(id) => return Ok(Some(Selection { id, pmf })),
                Kind::Branch { left, right } => {
                    let p = self.left_pmf(shading, left, right);
                    let u = uniform_at_depth(depth);
                    if !(0.0..1.0).contains(&u) {
                        return Err(LightTreeError::InvalidVariate);
                    }
                    if u < p {
                        pmf *= p;
                        node = left;
                    } else {
                        pmf *= 1.0 - p;
                        node = right;
                    }
                    depth += 1;
                }
            }
        }
    }

    /// The matching probability for a known emitter, e.g. for an emissive
    /// surface hit by a BSDF-sampled ray. Unknown/inactive IDs return 0.
    pub fn pmf(&self, shading: Point, light_id: u64) -> Result<f64, LightTreeError> {
        if !valid_point(shading) {
            return Err(LightTreeError::InvalidShadingPoint);
        }
        let Some(&leaf) = self.leaves.get(&light_id) else { return Ok(0.0) };
        let mut chain = [0; usize::BITS as usize];
        let mut depth = 0;
        let mut node = leaf;
        while let Some(parent) = self.nodes[node].parent {
            chain[depth] = node;
            depth += 1;
            node = parent;
        }
        let mut pmf = 1.0;
        // Match sample's arithmetic ordering exactly.
        for &child in chain[..depth].iter().rev() {
            if let Kind::Branch { left, right } = self.nodes[node].kind {
                let p = self.left_pmf(shading, left, right);
                pmf *= if child == left { p } else { 1.0 - p };
            }
            node = child;
        }
        Ok(pmf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: u64, x: f64, power: f64) -> Light {
        Light { id, bounds: Bounds::point([x, 0.0, 0.0]), power }
    }

    #[test]
    fn empty_dark_unknown_and_singleton() {
        let t = LightTree::new(&[point(7, 0.0, 0.0)], 0.1).unwrap();
        assert_eq!(t.sample([0.0; 3], |_| panic!("empty cannot draw")).unwrap(), None);
        assert_eq!(t.pmf([0.0; 3], 7), Ok(0.0));
        let t = LightTree::new(&[point(7, 0.0, 1.0)], 0.1).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t.sample([0.0; 3], |_| panic!("singleton cannot draw")).unwrap(),
            Some(Selection { id: 7, pmf: 1.0 }));
        assert_eq!(t.pmf([0.0; 3], 9), Ok(0.0));
    }

    #[test]
    fn two_points_match_inverse_square_power() {
        let t = LightTree::new(&[point(8, 2.0, 1.0), point(1, 1.0, 2.0)], 0.01).unwrap();
        let p = 2.0 / (2.0 + 1.0 / 4.0);
        assert_eq!(t.pmf([0.0; 3], 1), Ok(p));
        assert_eq!(t.pmf([0.0; 3], 8), Ok(1.0 - p));
        assert_eq!(t.sample([0.0; 3], |_| 0.6).unwrap().unwrap().id, 1);
        assert_eq!(t.sample([0.0; 3], |_| 0.95).unwrap().unwrap().id, 8);
        assert!(t.pmf([2.0, 0.0, 0.0], 8).unwrap() > 0.999);
    }

    #[test]
    fn sample_pdf_matches_exactly_and_pmf_is_normalized() {
        let lights: Vec<_> = (0..257).map(|id| point(id, id as f64 * 0.3, (id % 6 + 1) as f64)).collect();
        let t = LightTree::new(&lights, 0.2).unwrap();
        for x in [-100.0, 0.0, 31.7, 80.0, 1000.0] {
            let shading = [x, 0.23, -8.0];
            let total: f64 = (0..257).map(|id| t.pmf(shading, id).unwrap()).sum();
            assert!((1.0 - total).abs() <= 2e-15, "{total}");
            for seed in 0..300u64 {
                let mut state = seed + 1;
                let sample = t.sample(shading, |_| uniform(&mut state)).unwrap().unwrap();
                assert_eq!(sample.pmf, t.pmf(shading, sample.id).unwrap());
            }
        }
    }

    fn uniform(state: &mut u64) -> f64 {
        *state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (*state >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    #[test]
    fn empirical_frequencies_match_the_evaluated_probabilities() {
        let t = LightTree::new(&[
            point(0, -2.0, 2.0), point(1, 1.0, 1.0), point(2, 3.0, 2.0), point(3, 5.0, 7.0),
        ], 0.01).unwrap();
        let mut state = 0x7721;
        let mut counts = [0; 4];
        let samples = 100_000;
        for _ in 0..samples {
            let e = t.sample([0.0; 3], |_| uniform(&mut state)).unwrap().unwrap();
            counts[e.id as usize] += 1;
        }
        for (id, count) in counts.into_iter().enumerate() {
            let measured = f64::from(count) / f64::from(samples);
            assert!((measured - t.pmf([0.0; 3], id as u64).unwrap()).abs() < 0.006);
        }
    }

    #[test]
    fn tree_and_queries_are_permutation_invariant_for_tied_centers() {
        let area = Light { id: 7, bounds: Bounds { min: [-1.0, -1.0, 0.0], max: [1.0, 1.0, 0.0] }, power: 3.0 };
        let lights = [point(1, 0.0, 1.0), area, point(8, 0.0, 2.0), point(3, 0.0, 5.0)];
        let a = LightTree::new(&lights, 0.1).unwrap();
        let b = LightTree::new(&[lights[2], lights[0], lights[3], lights[1]], 0.1).unwrap();
        for light in lights {
            assert_eq!(a.pmf([0.0, 0.0, 1.0], light.id), b.pmf([0.0, 0.0, 1.0], light.id));
        }
        for u in [0.0, 0.16, 0.4, 0.63, 0.99] {
            assert_eq!(a.sample([0.0; 3], |_| u), b.sample([0.0; 3], |_| u));
        }
    }

    #[test]
    fn area_bounds_prevent_a_large_touching_emitter_from_dominating() {
        let area = Light { id: 3, bounds: Bounds { min: [-50.0, -50.0, 0.0], max: [50.0, 50.0, 0.0] }, power: 1.0 };
        let t = LightTree::new(&[area, point(7, 2.0, 1.0)], 0.01).unwrap();
        assert!(t.pmf([0.0; 3], 3).unwrap() < 0.02);
        assert!(t.pmf([0.0; 3], 3).unwrap() > 0.0);
    }

    #[test]
    fn extremes_remain_finite_and_keep_both_lights_selectable() {
        let t = LightTree::new(&[point(1, 0.0, f64::from_bits(1)), point(2, 1e100, f64::MAX)], 1e-100).unwrap();
        let a = t.pmf([0.0; 3], 1).unwrap();
        let b = t.pmf([0.0; 3], 2).unwrap();
        assert!(a >= MIN_BRANCH_PMF && b >= MIN_BRANCH_PMF);
        assert_eq!(a + b, 1.0);
        assert_eq!(t.sample([0.0; 3], |_| 0.0).unwrap().unwrap().id, 1);
        assert_eq!(t.sample([0.0; 3], |_| 0.999_999_99).unwrap().unwrap().id, 2);
    }

    #[test]
    fn large_balanced_tree_uses_bounded_number_of_dimensions() {
        let lights: Vec<_> = (0..4096).map(|id| point(id, id as f64, 1.0)).collect();
        let tree = LightTree::new(&lights, 0.1).unwrap();
        assert_eq!(tree.len(), lights.len());
        let mut draws = 0;
        let s = tree.sample([2222.0, 0.0, 3.0], |depth| {
            assert_eq!(draws, depth);
            draws += 1;
            0.4321
        }).unwrap().unwrap();
        assert_eq!(draws, 12);
        assert!(s.pmf > 0.0 && s.pmf <= 1.0);
    }

    #[test]
    fn malformed_inputs_are_not_silently_accepted() {
        let error = |lights: &[Light], floor| LightTree::new(lights, floor).unwrap_err();
        assert_eq!(error(&[], 0.0), LightTreeError::InvalidDistanceFloor);
        assert_eq!(error(&[point(1, f64::INFINITY, 2.0)], 0.1), LightTreeError::InvalidBounds(1));
        assert_eq!(error(&[point(1, 1.0, f64::NAN)], 0.1), LightTreeError::InvalidPower(1));
        assert_eq!(error(&[point(1, 1.0, 0.0), point(1, 1.0, 2.0)], 0.1), LightTreeError::DuplicateId(1));
        assert_eq!(error(&[point(1, 1.0, f64::MAX), point(2, 2.0, f64::MAX)], 0.1), LightTreeError::PowerOverflow);
        let t = LightTree::new(&[point(1, 1.0, 1.0), point(2, 2.0, 3.0)], 0.1).unwrap();
        assert_eq!(t.pmf([f64::NAN, 0.0, 0.0], 1), Err(LightTreeError::InvalidShadingPoint));
        for u in [-0.01, 1.0, f64::NAN] {
            assert_eq!(t.sample([0.0; 3], |_| u), Err(LightTreeError::InvalidVariate));
        }
    }
}

//! Bounded CPU reference for diffuse path guiding. A frozen histogram and
//! cosine proposal form one mixture, evaluated in units of inverse steradians.
//! This is not a GPU integrator. Directions and positions are in world space.

use std::{collections::BTreeMap, error::Error, f64::consts::{PI, TAU}, fmt};

pub type Vec3 = [f64; 3];
type CellKey = [i64; 3];
const MAX_BINS: usize = 4096;
const MAX_SLOTS: usize = 4_194_304;
const EXACT_GRID_LIMIT: f64 = 4_503_599_627_370_496.0; // 2^52
const MAX_WEIGHT: f64 = 1.0e150;
const MIN_COSINE_FRACTION: f64 = 1.0 / 1024.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GuideConfig {
    pub cell_size: f64,
    pub max_cells: usize,
    pub azimuth_bins: usize,
    /// Uniform bins in z = cos(theta), rather than theta. Each bin has
    /// exactly the same solid angle.
    pub elevation_bins: usize,
    /// Guaranteed cosine probability for cells with positive fitted weights.
    /// Empty cells use pure cosine. Must be at least 1/1024.
    pub cosine_fraction: f64,
    /// Cap training weights only; never clamp radiance or the estimator.
    pub training_weight_cap: f64,
}

impl Default for GuideConfig {
    fn default() -> Self {
        Self {
            cell_size: 1.0,
            max_cells: 1024,
            azimuth_bins: 8,
            elevation_bins: 4,
            cosine_fraction: 0.2,
            training_weight_cap: 10_000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideError {
    InvalidConfig,
    InvalidPosition,
    InvalidNormal,
    InvalidDirection,
    InvalidObservation,
    InvalidVariate,
    UnrepresentableDirection,
    AccumulatorOverflow,
}
impl fmt::Display for GuideError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "diffuse path guide: {self:?}")
    }
}
impl Error for GuideError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    Recorded,
    ClippedTrainingWeight,
    IgnoredZero,
    CapacityReached,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionSample {
    pub direction: Vec3,
    /// The full mixture PDF, regardless of which component was selected.
    pub pdf: f64,
}

impl GuideConfig {
    fn checked(self) -> Result<Self, GuideError> {
        let bins = self.azimuth_bins.checked_mul(self.elevation_bins).unwrap_or(0);
        let slots = bins.checked_mul(self.max_cells).unwrap_or(0);
        if !(1..=MAX_BINS).contains(&bins) || !(1..=MAX_SLOTS).contains(&slots) ||
            !self.cell_size.is_finite() || self.cell_size <= 0.0 ||
            !self.cosine_fraction.is_finite() || self.cosine_fraction < MIN_COSINE_FRACTION ||
            self.cosine_fraction > 1.0 ||
            !self.training_weight_cap.is_finite() ||
            self.training_weight_cap <= 0.0 || self.training_weight_cap > MAX_WEIGHT
        {
            return Err(GuideError::InvalidConfig);
        }
        Ok(self)
    }

    fn key(self, position: Vec3) -> Result<CellKey, GuideError> {
        let q = position.map(|x| (x / self.cell_size).floor());
        if !q.into_iter().all(|v| v.is_finite() && v.abs() < EXACT_GRID_LIMIT) {
            return Err(GuideError::InvalidPosition);
        }
        Ok(q.map(|v| v as i64))
    }

    fn count(self) -> usize {
        self.azimuth_bins * self.elevation_bins
    }

    fn bin(self, z: f64, angle: f64) -> usize {
        let a = ((angle / TAU * self.azimuth_bins as f64) as usize).min(self.azimuth_bins - 1);
        let e = ((z * self.elevation_bins as f64) as usize).min(self.elevation_bins - 1);
        e * self.azimuth_bins + a
    }
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0]*b[0] + a[1]*b[1] + a[2]*b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0]]
}

fn normalize(a: Vec3) -> Option<Vec3> {
    let m = a.into_iter().map(f64::abs).fold(0.0, f64::max);
    if m == 0.0 || !a.into_iter().all(f64::is_finite) {
        return None;
    }
    let b = a.map(|x| x / m);
    let inverse = 1.0 / dot(b, b).sqrt();
    Some(b.map(|x| x * inverse))
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    x: Vec3,
    y: Vec3,
    z: Vec3,
}
impl Frame {
    fn new(normal: Vec3) -> Result<Self, GuideError> {
        let z = normalize(normal).ok_or(GuideError::InvalidNormal)?;
        let axis = if z[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let x = normalize(cross(axis, z)).ok_or(GuideError::InvalidNormal)?;
        Ok(Self { x, y: cross(z, x), z })
    }

    fn relative(self, direction: Vec3) -> Result<(f64, f64), GuideError> {
        let u = normalize(direction).ok_or(GuideError::InvalidDirection)?;
        let angle = dot(u, self.y).atan2(dot(u, self.x)).rem_euclid(TAU);
        Ok((dot(u, self.z).clamp(-1.0, 1.0), if angle < TAU { angle } else { 0.0 }))
    }

    fn direction(self, z: f64, phi: f64) -> Vec3 {
        let radial = ((1.0-z)*(1.0+z)).max(0.0).sqrt();
        let (s, c) = phi.sin_cos();
        std::array::from_fn(|i| self.x[i]*radial*c + self.y[i]*radial*s + self.z[i]*z)
    }
}

/// A mutable, separate training epoch. It cannot change a frozen guide.
#[derive(Clone, Debug)]
pub struct GuideTrainer {
    cfg: GuideConfig,
    cells: BTreeMap<CellKey, Vec<f64>>,
}

impl GuideTrainer {
    pub fn new(cfg: GuideConfig) -> Result<Self, GuideError> {
        Ok(Self { cfg: cfg.checked()?, cells: BTreeMap::new() })
    }

    pub fn occupied_cells(&self) -> usize {
        self.cells.len()
    }

    /// Train on a direction in the local hemisphere of the supplied normal.
    /// 'weight' should estimate incident lighting importance; any clipping
    /// affects the proposal, not the contribution/PDF used for transport.
    pub fn record(
        &mut self, position: Vec3, normal: Vec3, direction: Vec3, weight: f64,
    ) -> Result<Observation, GuideError> {
        let key = self.cfg.key(position)?;
        let (z, angle) = Frame::new(normal)?.relative(direction)?;
        if z <= 0.0 {
            return Err(GuideError::InvalidDirection);
        }
        if !weight.is_finite() || weight < 0.0 {
            return Err(GuideError::InvalidObservation);
        }
        if weight == 0.0 {
            return Ok(Observation::IgnoredZero);
        }
        if self.cells.len() == self.cfg.max_cells && !self.cells.contains_key(&key) {
            return Ok(Observation::CapacityReached);
        }
        let bin = self.cfg.bin(z, angle);
        let cell = self.cells.entry(key).or_insert_with(|| vec![0.0; self.cfg.count()]);
        let next = cell[bin] + weight.min(self.cfg.training_weight_cap);
        if !next.is_finite() {
            return Err(GuideError::AccumulatorOverflow);
        }
        cell[bin] = next;
        Ok(if weight > self.cfg.training_weight_cap { Observation::ClippedTrainingWeight } else { Observation::Recorded })
    }

    /// Consume the training epoch. The resulting proposal is immutable;
    /// record into a different trainer for the next epoch.
    pub fn freeze(self) -> PathGuide {
        let cells = self.cells.into_iter().map(|(key, mut bins)| {
            let max = bins.iter().copied().fold(0.0, f64::max);
            let mut end = 0.0;
            for x in &mut bins {
                end += *x / max;
                *x = end;
            }
            (key, Histogram { cumulative: bins, total: end })
        }).collect();
        PathGuide { cfg: self.cfg, cells }
    }
}

#[derive(Clone, Debug)]
struct Histogram {
    cumulative: Vec<f64>,
    total: f64,
}

impl Histogram {
    fn bin(&self, u: f64) -> usize {
        let t = (u*self.total).min(f64::from_bits(self.total.to_bits()-1));
        self.cumulative.partition_point(|&v| v <= t)
    }

    fn pmf(&self, bin: usize) -> f64 {
        // Exactly the intervals sampled by this CDF, including absorbed
        // numerical debris. Cosine still covers any zero-width intervals.
        let lower = if bin > 0 { self.cumulative[bin-1] } else { 0.0 };
        (self.cumulative[bin] - lower) / self.total
    }
}

/// Immutable proposal. The same instance must evaluate a sample and its PDF.
#[derive(Clone, Debug)]
pub struct PathGuide {
    cfg: GuideConfig,
    cells: BTreeMap<CellKey, Histogram>,
}

impl PathGuide {
    pub fn occupied_cells(&self) -> usize {
        self.cells.len()
    }

    /// Cosine-weighted hemisphere PDF mixed with a histogram's density per
    /// steradian. Below the shading hemisphere the PDF is exactly zero.
    pub fn pdf(&self, position: Vec3, normal: Vec3, direction: Vec3) -> Result<f64, GuideError> {
        let key = self.cfg.key(position)?;
        let frame = Frame::new(normal)?;
        let (z, angle) = frame.relative(direction)?;
        Ok(self.pdf_local(self.cells.get(&key), z, angle))
    }

    fn pdf_local(&self, cell: Option<&Histogram>, z: f64, angle: f64) -> f64 {
        if z <= 0.0 {
            return 0.0;
        }
        let cosine = z / PI;
        let Some(cell) = cell else { return cosine; };
        let hist = cell.pmf(self.cfg.bin(z, angle)) * self.cfg.count() as f64 / TAU;
        self.cfg.cosine_fraction * cosine + (1.0 - self.cfg.cosine_fraction) * hist
    }

    /// Draws must be independent uniforms in [0,1), reserved as stable
    /// dimensions: technique, histogram bin, local z, local azimuth. Unused
    /// dimensions don't shift BSDF, camera or other streams.
    pub fn sample(
        &self, position: Vec3, normal: Vec3, u: [f64; 4],
    ) -> Result<DirectionSample, GuideError> {
        if !u.iter().all(|x| (0.0..1.0).contains(x)) {
            return Err(GuideError::InvalidVariate);
        }
        let key = self.cfg.key(position)?;
        let cell = self.cells.get(&key);
        let frame = Frame::new(normal)?;
        // Exactly zero is a measure-zero endpoint. Its interior representative
        // prevents a finite RNG from occasionally returning a tangent sample.
        let interior = |x: f64| if x == 0.0 { 1.0 / 1_048_576.0 } else { x };
        let (z, phi) = if let Some(cell) = cell.filter(|_| u[0] >= self.cfg.cosine_fraction) {
            let b = cell.bin(u[1]);
            (((b / self.cfg.azimuth_bins) as f64 + interior(u[2])) / self.cfg.elevation_bins as f64,
             TAU * ((b % self.cfg.azimuth_bins) as f64 + interior(u[3])) / self.cfg.azimuth_bins as f64)
        } else {
            (interior(u[2]).sqrt(), TAU * interior(u[3]))
        };
        let direction = frame.direction(z, phi);
        let (actual_z, angle) = frame.relative(direction)?;
        let pdf = self.pdf_local(cell, actual_z, angle);
        if pdf == 0.0 { return Err(GuideError::UnrepresentableDirection); }
        Ok(DirectionSample { direction, pdf })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const O: Vec3 = [0.0;3];
    const N: Vec3 = [0.0,0.0,1.0];

    fn fitted() -> PathGuide {
        let mut t = GuideTrainer::new(GuideConfig::default()).unwrap();
        for (dir,w) in [([1.0,0.0,0.2], 8.0), ([0.0,-1.0,0.4], 3.0),
                        ([-1.0,-1.0,0.7], 1.0), ([0.1,0.2,0.8], 17.0)] {
            t.record(O,N,dir,w).unwrap();
        }
        t.freeze()
    }

    #[test]
    fn empty_cells_are_exact_cosine_and_no_fake_training() {
        let mut t = GuideTrainer::new(GuideConfig::default()).unwrap();
        assert_eq!(t.record(O,N,N,0.0),Ok(Observation::IgnoredZero));
        assert_eq!(t.occupied_cells(),0);
        t.record(O,N,N,1.0).unwrap();
        let g=t.freeze();
        let unknown=[2.5,2.0,2.0];
        let normal=[0.6,0.0,0.8];
        let s=g.sample(unknown,normal,[0.95,0.7,0.49,0.1]).unwrap();
        assert!((s.pdf-0.7/PI).abs()<2e-15);
        assert_eq!(s.pdf,g.pdf(unknown,normal,s.direction).unwrap());
        assert_eq!(g.pdf(O,N,[0.0,0.0,-1.0]),Ok(0.0));
    }

    #[test]
    fn mixture_integrates_to_one_over_equal_solid_angle_bins() {
        let g=fitted();
        let mut sum=0.0;
        let area=TAU/g.cfg.count() as f64;
        let f=Frame::new(N).unwrap();
        for y in 0..g.cfg.elevation_bins {
            let z=(y as f64+0.5)/g.cfg.elevation_bins as f64;
            for x in 0..g.cfg.azimuth_bins {
                let phi=TAU*(x as f64+0.5)/g.cfg.azimuth_bins as f64;
                sum += area*g.pdf(O,N,f.direction(z,phi)).unwrap();
            }
        }
        // Midpoints exactly integrate the piecewise-constant histogram and
        // the linear z dependence of the cosine term.
        assert!((sum-1.0).abs()<2e-15,"{sum}");
    }

    fn uniform(state: &mut u64) -> f64 {
        *state=state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (*state>>11) as f64 / 9_007_199_254_740_992.0
    }

    #[test]
    fn sample_and_eval_match_for_rotated_normal_and_each_component() {
        let g=fitted();
        let n=[0.37,-0.46,0.15];
        let mut state=7;
        for branch in [0.0,0.99] {
            for _ in 0..1000 {
                let mut u=std::array::from_fn(|_|uniform(&mut state));u[0]=branch;
                let s=g.sample(O,n,u).unwrap();
                assert!(s.pdf>0.0 && dot(s.direction,normalize(n).unwrap())>0.0);
                assert_eq!(s.pdf,g.pdf(O,n,s.direction).unwrap());
            }
        }
    }

    #[test]
    fn cosine_support_survives_sparse_histograms_and_missing_cells() {
        let g=fitted();
        let frame=Frame::new(N).unwrap();
        for z in [0.00001,0.1,0.8,0.99999] {
            for k in 0..100 {
                let d=frame.direction(z, f64::from(k)*TAU/100.0);
                assert!(g.pdf(O,N,d).unwrap()+1e-15>=g.cfg.cosine_fraction*z/PI);
            }
        }
        for u in [[0.0;4], [0.95,0.0,0.0,0.0]] {
            let s=g.sample(O,[0.3,0.0,0.95],u).unwrap();
            assert!(s.pdf>0.0);
        }
    }

    #[test]
    fn bounded_training_does_not_evict_or_clamp_radiance() {
        let mut t=GuideTrainer::new(GuideConfig {max_cells:1,training_weight_cap:4.0,..GuideConfig::default()}).unwrap();
        assert_eq!(t.record([-0.01,0.0,0.0],N,N,100.0),Ok(Observation::ClippedTrainingWeight));
        assert_eq!(t.record([0.0;3],N,N,2.0),Ok(Observation::CapacityReached));
        assert_eq!(t.record([-0.02,0.0,0.0],N,N,1.0),Ok(Observation::Recorded));
        let g=t.freeze();
        assert_eq!(g.occupied_cells(),1);
        assert_eq!(g.pdf(O,N,N),Ok(1.0/PI));
        assert_ne!(g.pdf([-0.05,0.0,0.0],N,N),Ok(1.0/PI));
    }

    #[test]
    fn seeded_diffuse_estimator_agrees_with_analytic_integral() {
        let g=fitted();
        // Nonuniform incident radiance 0.25 + 2*z; exact Lambert response
        // is 0.25 + 4/3 for unit albedo.
        let expected=0.25+4.0/3.0;
        for seed in [11,23,171] {
            let mut state=seed;
            let mut sum=0.0;
            let samples=90_000;
            for _ in 0..samples {
                let u=std::array::from_fn(|_|uniform(&mut state));
                let s=g.sample(O,N,u).unwrap();
                let z=s.direction[2];
                sum+=(0.25+2.0*z)*z/(PI*s.pdf);
            }
            assert!((sum/f64::from(samples)-expected).abs()<0.022,"seed {seed}: {sum}");
        }
    }

    #[test]
    fn reports_invalid_inputs_instead_of_sampling_or_allocating() {
        let bad=GuideConfig {cosine_fraction:0.0,..GuideConfig::default()};
        assert_eq!(GuideTrainer::new(bad).unwrap_err(),GuideError::InvalidConfig);
        let bad=GuideConfig {azimuth_bins:usize::MAX,..GuideConfig::default()};
        assert_eq!(GuideTrainer::new(bad).unwrap_err(),GuideError::InvalidConfig);
        let g=fitted();
        assert_eq!(g.pdf([f64::INFINITY,0.0,0.0],N,N),Err(GuideError::InvalidPosition));
        assert_eq!(g.pdf(O,O,N),Err(GuideError::InvalidNormal));
        assert_eq!(g.pdf(O,N,O),Err(GuideError::InvalidDirection));
        assert_eq!(g.sample(O,N,[1.0,0.0,0.0,0.0]),Err(GuideError::InvalidVariate));
    }
}

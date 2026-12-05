//! Conservative work quanta selected from actual submission completion latency.
//! This is a bounded controller, not a guarantee about a driver's scheduling deadline.
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

pub(super) const MIN_PATHS: u32 = 64;
/// Largest quantum of any kernel before the device's dispatch limits are applied.
/// Tiles never change a pixel's identity: the random stream is keyed by the global pixel,
/// sample ordinal and seed, so tile sizes only change how many submissions an image needs.
pub(super) const MAX_PATHS: u32 = 1_048_576;
/// Largest quantum of the cheap filter kernels (normalize, a-trous, classes): one 4K frame
/// in a single dispatch.
pub(super) const MAX_LIGHT_PIXELS: u32 = 4_194_304;
/// Optical hard-light connections keep eight vec4 lanes per path of the tile in the film
/// binding (`glass_tile_bytes`), so their quantum is bounded separately from `MAX_PATHS`.
pub(super) const MAX_OPTICAL_TILE_PATHS: u32 = 65_536;
/// The original ceiling, still used by the caustic photon prepass.
pub(super) const LEGACY_MAX_PATHS: u32 = 16_384;
/// Start of the first quantum on a discrete GPU, before any dispatch was ever measured, for a
/// path of [`REFERENCE_DEPTH`] bounces. Small on purpose: a weak GPU running glass at a great
/// depth must not meet a TDR on its first, unmeasured tile, and the controller doubles from here.
const DISCRETE_START_PATHS: u32 = 8_192;
/// The bounce count the stored path estimate is expressed in. A job of depth `d` costs about `d`
/// times a one-bounce path, so estimates are exchanged between jobs scaled by `d / REFERENCE_DEPTH`:
/// a light job (orbit preview, depth 3) no longer makes a heavy one (depth 64) start enormous.
pub(super) const REFERENCE_DEPTH: u32 = 8;
const DISCRETE_LIGHT_START: u32 = 1_048_576;
pub(super) const TARGET: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug)]
pub(super) struct Budget {
    paths: u32,
    max: u32,
}
impl Default for Budget {
    fn default() -> Self {
        Self { paths: MIN_PATHS, max: MAX_PATHS }
    }
}
impl Budget {
    /// A controller starting at `paths` (an estimate from earlier work) and never above `max`.
    pub(super) fn starting_at(paths: u32, max: u32) -> Self {
        let max = max.max(MIN_PATHS);
        Self { paths: paths.clamp(MIN_PATHS, max), max }
    }
    pub(super) fn count(&self, remaining: u32) -> u32 {
        remaining.min(self.paths)
    }
    pub(super) fn observe(&mut self, completed: u32, elapsed: Duration) {
        if completed == 0 {
            return;
        }
        // A tail tile smaller than the quantum finishing inside the target says nothing
        // about the quantum: submission latency dominates it and would shrink a good estimate.
        if completed < self.paths && elapsed <= TARGET {
            return;
        }
        let ideal = u128::from(completed).saturating_mul(TARGET.as_nanos()) / elapsed.as_nanos().max(1);
        let bounded = ideal.clamp(u128::from(MIN_PATHS), u128::from(self.max));
        let requested = u32::try_from(bounded).unwrap_or(MIN_PATHS);
        // Never jump from the first tiny/fast dispatch to a large unmeasured one.
        self.paths = requested.min(self.paths.saturating_mul(2)).clamp(MIN_PATHS, self.max);
    }
}

/// The kinds of work whose cost per item differs by orders of magnitude.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    /// Path tracing tiles.
    Path = 0,
    /// First-hit denoise guides: a primary ray and its optical continuations.
    Guides = 1,
    /// Per-pixel filter kernels.
    Light = 2,
}

/// Device-level moving average of the quantum each kind of work sustained, so a new job or
/// pass starts near the size that last met the target instead of at `MIN_PATHS`. The
/// controller still adapts down on the first slow dispatch and grows by at most 2x per tile.
pub(super) struct Warm {
    paths: [AtomicU32; 3],
    max: [u32; 3],
}
impl Warm {
    /// `discrete` devices begin at a measured-on-hardware class guess; others stay cold.
    /// `limits` bound every quantum by the device's workgroup dispatch size.
    pub(super) fn new(discrete: bool, limits: &wgpu::Limits, path_workgroup: u32, light_workgroup: u32) -> Self {
        let groups = limits.max_compute_workgroups_per_dimension;
        let max = [
            MAX_PATHS.min(groups.saturating_mul(path_workgroup)),
            MAX_PATHS.min(groups.saturating_mul(light_workgroup.min(path_workgroup))),
            MAX_LIGHT_PIXELS.min(groups.saturating_mul(light_workgroup)),
        ]
        .map(|max| max.max(MIN_PATHS));
        // Filter kernels cost a small fraction of a path: start them at a full-HD-class quantum.
        let start = if discrete { [DISCRETE_START_PATHS, DISCRETE_START_PATHS, DISCRETE_LIGHT_START] } else { [MIN_PATHS; 3] };
        let paths = [0, 1, 2].map(|kind| AtomicU32::new(start[kind].min(max[kind])));
        Self { paths, max }
    }
    /// A fresh controller for one pass of `kind`, never above `limit` (and the device cap).
    pub(super) fn budget(&self, kind: Kind, limit: u32) -> Budget {
        self.budget_for_depth(kind, limit, REFERENCE_DEPTH)
    }
    /// [`Warm::budget`] for work of `depth` bounces per path: the estimate is scaled by the cost.
    pub(super) fn budget_for_depth(&self, kind: Kind, limit: u32, depth: u32) -> Budget {
        let max = self.max[kind as usize].min(limit);
        let scaled = u64::from(self.paths[kind as usize].load(Ordering::Relaxed)) * u64::from(REFERENCE_DEPTH) / u64::from(depth.max(1));
        Budget::starting_at(u32::try_from(scaled).unwrap_or(u32::MAX), max)
    }
    /// Fold the quantum a controller reached into the device estimate (EWMA, weight 1/4).
    /// Racing jobs may overwrite each other; the estimate is only a starting point.
    pub(super) fn remember(&self, kind: Kind, budget: &Budget) {
        self.remember_for_depth(kind, budget, REFERENCE_DEPTH);
    }
    /// [`Warm::remember`] for work of `depth` bounces per path, stored as its reference-depth equivalent.
    pub(super) fn remember_for_depth(&self, kind: Kind, budget: &Budget, depth: u32) {
        let slot = &self.paths[kind as usize];
        let old = slot.load(Ordering::Relaxed);
        let measured = u64::from(budget.paths) * u64::from(depth.max(1)) / u64::from(REFERENCE_DEPTH);
        let blended = (u64::from(old) * 3 + measured + 2) / 4;
        // Room for estimates of cheaper-than-reference work, which a deeper job scales back down.
        let ceiling = u64::from(self.max[kind as usize]) * u64::from(REFERENCE_DEPTH);
        let blended = u32::try_from(blended.min(ceiling)).unwrap_or(MIN_PATHS).max(MIN_PATHS);
        slot.store(blended, Ordering::Relaxed);
    }
    #[cfg(test)]
    pub(super) fn estimate(&self, kind: Kind) -> u32 {
        self.paths[kind as usize].load(Ordering::Relaxed)
    }
    /// The largest quantum the device's dispatch limits admit for `kind`.
    pub(super) fn max(&self, kind: Kind) -> u32 {
        self.max[kind as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_dispatch_starts_small_and_growth_is_bounded() {
        let mut budget = Budget::default();
        assert_eq!(budget.count(u32::MAX), 64);
        for _ in 0..100 {
            let before = budget.count(u32::MAX);
            budget.observe(before, Duration::from_nanos(1));
            let after = budget.count(u32::MAX);
            assert!(after <= before * 2 && after <= MAX_PATHS);
        }
        assert_eq!(budget.count(u32::MAX), MAX_PATHS);
        budget.observe(MAX_PATHS, Duration::from_secs(3600));
        assert_eq!(budget.count(u32::MAX), MIN_PATHS);
        assert_eq!(budget.count(17), 17);
        assert_eq!(budget.count(0), 0);
    }
    #[test]
    fn observed_cost_controls_the_quantum_without_overflow_or_zero_work() {
        let mut budget = Budget::default();
        for _ in 0..10 {
            budget.observe(budget.paths, Duration::from_millis(1));
        }
        let before = budget.paths;
        budget.observe(before, Duration::from_millis(80));
        assert_eq!(budget.paths, before / 4);
        let unchanged = budget.paths;
        budget.observe(0, Duration::ZERO);
        assert_eq!(budget.paths, unchanged);
        budget.observe(u32::MAX, Duration::MAX);
        assert_eq!(budget.paths, MIN_PATHS);
        budget.observe(u32::MAX, Duration::ZERO);
        assert_eq!(budget.paths, MIN_PATHS * 2);
    }
    #[test]
    fn tail_tiles_inside_the_target_never_shrink_the_quantum() {
        let mut budget = Budget::starting_at(MAX_PATHS, MAX_PATHS);
        // A few paths finishing in a submission-latency-sized time say nothing about the quantum.
        budget.observe(100, Duration::from_micros(400));
        assert_eq!(budget.count(u32::MAX), MAX_PATHS);
        // A partial tile that really exceeded the target still shrinks it.
        budget.observe(100, Duration::from_millis(40));
        assert!(budget.count(u32::MAX) < MAX_PATHS);
    }
    #[test]
    fn controller_never_exceeds_its_ceiling_and_warm_start_is_clamped() {
        let mut budget = Budget::starting_at(u32::MAX, MAX_OPTICAL_TILE_PATHS);
        assert_eq!(budget.count(u32::MAX), MAX_OPTICAL_TILE_PATHS);
        for _ in 0..40 {
            budget.observe(budget.count(u32::MAX), Duration::from_nanos(1));
        }
        assert_eq!(budget.count(u32::MAX), MAX_OPTICAL_TILE_PATHS);
        assert_eq!(Budget::starting_at(0, MAX_PATHS).count(u32::MAX), MIN_PATHS);
    }
    #[test]
    fn device_estimate_warm_starts_only_discrete_gpus_and_follows_a_moving_average() {
        let limits = wgpu::Limits::downlevel_defaults();
        let cold = Warm::new(false, &limits, 32, 64);
        assert_eq!(cold.budget(Kind::Path, MAX_PATHS).count(u32::MAX), MIN_PATHS);
        let warm = Warm::new(true, &limits, 32, 64);
        assert_eq!(warm.budget(Kind::Path, MAX_PATHS).count(u32::MAX), 8_192);
        assert_eq!(warm.budget(Kind::Guides, MAX_PATHS).count(u32::MAX), 8_192);
        assert_eq!(warm.budget(Kind::Light, u32::MAX).count(u32::MAX), 1_048_576);
        // The optical ceiling applies to the controller, not only to the stored estimate.
        assert_eq!(Budget::starting_at(u32::MAX, MAX_OPTICAL_TILE_PATHS).count(u32::MAX), MAX_OPTICAL_TILE_PATHS);
        assert_eq!(warm.budget(Kind::Path, 1_000).count(u32::MAX), 1_000);
        // A slow device pulls the estimate down by a quarter of the gap each time.
        let slow = Budget::starting_at(MIN_PATHS, MAX_PATHS);
        warm.remember(Kind::Path, &slow);
        assert_eq!(warm.estimate(Kind::Path), (8_192 * 3 + MIN_PATHS + 2) / 4);
        for _ in 0..200 {
            warm.remember(Kind::Path, &slow);
        }
        assert_eq!(warm.estimate(Kind::Path), MIN_PATHS + 2);
        // Another kind is unaffected.
        assert_eq!(warm.estimate(Kind::Light), 1_048_576);
    }
    #[test]
    fn the_estimate_is_exchanged_between_jobs_scaled_by_their_depth() {
        let limits = wgpu::Limits::downlevel_defaults();
        let warm = Warm::new(true, &limits, 32, 64);
        // A shallow job (depth 2) sustaining 32 768 paths per quantum.
        warm.remember_for_depth(Kind::Path, &Budget::starting_at(32_768, MAX_PATHS), 2);
        // A job of depth 64 is 32 times costlier per path: it starts well below the shallow job.
        let heavy = warm.budget_for_depth(Kind::Path, MAX_PATHS, 64).count(u32::MAX);
        let shallow = warm.budget_for_depth(Kind::Path, MAX_PATHS, 2).count(u32::MAX);
        assert!(heavy * 16 <= shallow, "heavy {heavy} shallow {shallow}");
        assert!(heavy >= MIN_PATHS);
        // The reference depth is the identity.
        assert_eq!(warm.budget(Kind::Path, MAX_PATHS).count(u32::MAX), warm.budget_for_depth(Kind::Path, MAX_PATHS, REFERENCE_DEPTH).count(u32::MAX));
    }
    #[test]
    fn dispatch_ceilings_follow_the_device_workgroup_limit() {
        let mut limits = wgpu::Limits::downlevel_defaults();
        limits.max_compute_workgroups_per_dimension = 1000;
        let warm = Warm::new(true, &limits, 32, 64);
        assert_eq!(warm.max(Kind::Path), 32_000);
        assert_eq!(warm.max(Kind::Light), 64_000);
        assert_eq!(warm.budget(Kind::Path, MAX_PATHS).count(u32::MAX), 8_192);
        limits.max_compute_workgroups_per_dimension = 65_535;
        let full = Warm::new(true, &limits, 32, 64);
        assert_eq!(full.max(Kind::Path), MAX_PATHS);
        assert_eq!(full.max(Kind::Light), 65_535 * 64);
    }
}

//! Explicit CPU resource envelopes. Larger profiles are opt-in saved intent, not
//! automatic quality changes or promises about available RAM, speed or convergence.
use serde::Deserialize;

use super::{CpuProgressiveOptions, ErrorCode, JobError, Result};
use crate::RenderLimits;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
/// Native CPU reservations, including retained frames, share this finite ceiling.
pub const NATIVE_CPU_POOL_BYTES: u64 = 256 * GIB;
/// Hard implementation ceilings; individual requests retain their selected envelope.
pub const MAX_CPU_WORK: u64 = 1 << 60;
pub const MAX_CPU_TRIANGLES: usize = 8_000_000;
pub const MAX_CPU_BODIES: usize = 262_144;
/// Maximum admitted primary-film samples, shared with the display resolver.
pub const MAX_CPU_SAMPLES_PER_PIXEL: u32 = super::MAX_SAMPLES_PER_PIXEL;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuBudget {
    #[default]
    Compact,
    Studio,
    Workstation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson)]
pub struct CpuBudgetLimits {
    pub max_dimension: u64,
    pub max_pixels: u64,
    pub max_progressive_pixels: u64,
    pub max_samples_per_pixel: u32,
    pub max_camera_samples: u64,
    pub max_triangles: u64,
    pub max_bodies: usize,
    pub max_geometry_bytes: u64,
    pub max_job_bytes: u64,
    pub max_work_units: u64,
}

/// Rough upper-side preflight estimate of the cumulative work units a CPU
/// ray-traced request may spend, assuming shaded hits. Actual work depends on
/// frame coverage, occlusion and early ray termination.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson)]
pub struct CpuWorkEstimate {
    pub camera_visits: u64,
    pub units_per_visit: u64,
    pub estimated_work_units: u64,
    pub max_work_units: u64,
}

impl CpuWorkEstimate {
    pub fn exceeds_budget(&self) -> bool {
        self.estimated_work_units > self.max_work_units
    }

    pub fn warning(&self, budget: CpuBudget) -> Option<String> {
        if !self.exceeds_budget() || self.max_work_units == 0 {
            return None;
        }
        let ratio = self.estimated_work_units as f64 / self.max_work_units as f64;
        Some(format!(
            "Estimated CPU ray-tracing work is roughly {ratio:.1}x the {budget:?} work budget ({} vs {} units, assuming shaded hits); {}",
            self.estimated_work_units,
            self.max_work_units,
            CpuBudget::work_advice(self.estimated_work_units),
        ))
    }
}

impl CpuBudget {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Studio, Self::Workstation];

    pub fn is_compact(&self) -> bool {
        *self == Self::Compact
    }

    pub const fn limits(self) -> CpuBudgetLimits {
        match self {
            Self::Compact => CpuBudgetLimits {
                max_dimension: 4096,
                max_pixels: 4_194_304,
                max_progressive_pixels: 1_048_576,
                max_samples_per_pixel: 64,
                max_camera_samples: 16_777_216,
                max_triangles: super::image::MAX_TRIANGLES,
                max_bodies: 16_384,
                max_geometry_bytes: super::image::MAX_GEOMETRY_BYTES,
                max_job_bytes: super::image::MAX_JOB_BYTES,
                max_work_units: 1_000_000_000,
            },
            Self::Studio => CpuBudgetLimits {
                max_dimension: 8192,
                max_pixels: 16_777_216,
                max_progressive_pixels: 16_777_216,
                max_samples_per_pixel: 1024,
                max_camera_samples: 4_294_967_296,
                max_triangles: 2_000_000,
                max_bodies: 65_536,
                max_geometry_bytes: GIB,
                max_job_bytes: 3 * GIB,
                max_work_units: 1_000_000_000_000,
            },
            Self::Workstation => CpuBudgetLimits {
                max_dimension: 16_384,
                max_pixels: 134_217_728,
                max_progressive_pixels: 134_217_728,
                max_samples_per_pixel: MAX_CPU_SAMPLES_PER_PIXEL,
                max_camera_samples: super::MAX_TRACE_PIXELS * MAX_CPU_SAMPLES_PER_PIXEL as u64,
                max_triangles: MAX_CPU_TRIANGLES as u64,
                max_bodies: MAX_CPU_BODIES,
                max_geometry_bytes: 4 * GIB,
                max_job_bytes: 128 * GIB,
                max_work_units: MAX_CPU_WORK,
            },
        }
    }

    pub fn image_limits(self, progressive: bool) -> RenderLimits {
        let limits = self.limits();
        RenderLimits {
            max_dimension: limits.max_dimension,
            max_pixels: if progressive { limits.max_progressive_pixels } else { limits.max_pixels },
            max_scratch_bytes: limits.max_job_bytes,
        }
    }

    pub fn validate_samples(self, samples: u32) -> Result<()> {
        let maximum = self.limits().max_samples_per_pixel;
        if samples == 0 || samples > maximum {
            return Err(JobError::new(ErrorCode::InvalidRequest, format!("CPU {self:?} samples_per_pixel must be 1..{maximum}")));
        }
        Ok(())
    }

    /// The smallest profile that admits this image, to name in a refusal. It is never
    /// selected automatically: the person chooses it. `None` when no profile admits it.
    pub fn smallest_admitting(width: u32, height: u32, progressive: Option<CpuProgressiveOptions>) -> Option<Self> {
        Self::ALL.into_iter().find(|budget| budget.admits_image(width, height, progressive))
    }

    /// What `validate_image` accepts, without building its message (which names a profile).
    fn admits_image(self, width: u32, height: u32, progressive: Option<CpuProgressiveOptions>) -> bool {
        let (w, h) = (u64::from(width), u64::from(height));
        let limits = self.image_limits(progressive.is_some());
        let Some(pixels) = w.checked_mul(h) else { return false };
        w > 0
            && h > 0
            && w <= limits.max_dimension
            && h <= limits.max_dimension
            && pixels <= limits.max_pixels
            && progressive.is_none_or(|options| {
                let samples = options.samples_per_pixel;
                (1..=self.limits().max_samples_per_pixel).contains(&samples)
                    && pixels.checked_mul(u64::from(samples)).is_some_and(|n| n <= self.limits().max_camera_samples)
            })
    }

    /// The camera visits one fixed-sampling request asks for: every pixel of the internal
    /// grid, once per primary sample. A progressive request states its own total, which
    /// `validate_image` already admits against `max_camera_samples`.
    fn fixed_camera_samples(width: u32, height: u32, primary_samples: u8) -> Option<u64> {
        u64::from(width).checked_mul(u64::from(height))?.checked_mul(u64::from(primary_samples))
    }

    /// What `validate_camera_sample_total` accepts, without building its message.
    fn admits_camera_samples(self, width: u32, height: u32, primary_samples: u8) -> bool {
        Self::fixed_camera_samples(width, height, primary_samples).is_some_and(|n| n <= self.limits().max_camera_samples)
    }

    /// The smallest profile whose camera-sample envelope admits `width x height` pixels at
    /// `primary_samples` visits each, to name in a hint. It is never selected: the profile
    /// changes only when the person chooses it, as `smallest_admitting` does for a size.
    pub fn smallest_admitting_camera_samples(width: u32, height: u32, primary_samples: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|budget| Self::admits_camera_samples(*budget, width, height, primary_samples))
    }

    /// The way out of a camera-sample refusal, in English, as `size_advice` puts it for size.
    pub fn camera_sample_advice(width: u32, height: u32, primary_samples: u8) -> String {
        match Self::smallest_admitting_camera_samples(width, height, primary_samples) {
            Some(budget) => format!("choose the {budget:?} CPU resource profile, fewer samples or a smaller image"),
            None => "no CPU resource profile admits this many camera samples; use fewer samples or a smaller image".into(),
        }
    }

    /// The published envelope on a job's camera visits, checked on the fixed-sampling path too.
    /// It is the envelope that pairs with the profile's cumulative work budget: Compact publishes
    /// 1,000,000,000 work units over 16,777,216 visits, 60 units each, and a request over it is
    /// where that budget stops the job part way through the image. Refused before a film is
    /// allocated, naming the profile that admits it.
    ///
    /// The count on its own, which a size list checks before marking a preset it cannot render
    /// at the samples chosen.
    pub fn validate_camera_sample_total(self, width: u32, height: u32, primary_samples: u8) -> Result<()> {
        let limits = self.limits();
        let Some(total) = Self::fixed_camera_samples(width, height, primary_samples) else {
            return Err(JobError::new(ErrorCode::LimitExceeded, "CPU camera sample count overflow"));
        };
        if total <= limits.max_camera_samples {
            return Ok(());
        }
        Err(JobError::new(
            ErrorCode::LimitExceeded,
            format!(
                "CPU {self:?} admits at most {} camera samples: width x height x primary samples is {total}; {}",
                limits.max_camera_samples,
                Self::camera_sample_advice(width, height, primary_samples)
            ),
        ))
    }

    /// The same envelope over a whole ray tracing request: fixed sampling is admitted here,
    /// while a progressive or adaptive request states its own total, which `validate_image`
    /// already admits, so the same request is never refused twice in other words.
    pub fn validate_camera_samples(self, width: u32, height: u32, options: &super::RaytraceOptions) -> Result<()> {
        if options.camera_sampling()?.is_some() {
            return Ok(());
        }
        self.validate_camera_sample_total(width, height, options.primary_samples)
    }

    /// The way out of a size refusal, for English messages: the profile that can render
    /// the image, or only a smaller size when none can.
    pub fn size_advice(width: u32, height: u32, progressive: Option<CpuProgressiveOptions>) -> String {
        match Self::smallest_admitting(width, height, progressive) {
            Some(budget) => format!("choose the {budget:?} CPU resource profile, or a smaller size"),
            None => "no CPU resource profile accepts this size; choose a smaller size".into(),
        }
    }

    /// No geometry reads or allocations. This also validates offline saved intent.
    pub fn validate_image(self, width: u32, height: u32, progressive: Option<CpuProgressiveOptions>) -> Result<()> {
        let (w, h) = (u64::from(width), u64::from(height));
        let limits = self.image_limits(progressive.is_some());
        let pixels = w.checked_mul(h).ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "CPU pixel count overflow"))?;
        if w == 0 || h == 0 {
            return Err(JobError::new(ErrorCode::LimitExceeded, format!("CPU {self:?} accepts dimensions 1..{}", limits.max_dimension)));
        }
        if w > limits.max_dimension || h > limits.max_dimension || pixels > limits.max_pixels {
            return Err(JobError::new(
                ErrorCode::LimitExceeded,
                format!(
                    "CPU {self:?} accepts dimensions 1..{} and at most {} pixels; {}",
                    limits.max_dimension,
                    limits.max_pixels,
                    Self::size_advice(width, height, progressive)
                ),
            ));
        }
        if let Some(options) = progressive {
            self.validate_samples(options.samples_per_pixel)?;
            if pixels.checked_mul(u64::from(options.samples_per_pixel)).is_none_or(|n| n > self.limits().max_camera_samples) {
                return Err(JobError::new(
                    ErrorCode::LimitExceeded,
                    format!("CPU {self:?} exceeds its {} camera-sample admission", self.limits().max_camera_samples),
                ));
            }
        }
        Ok(())
    }

    /// A file may preserve large intent on every platform; only execution needs
    /// the native 64-bit address space. No implicit downgrade to Compact occurs.
    pub fn validate_execution(self) -> Result<()> {
        if self != Self::Compact && (cfg!(target_arch = "wasm32") || usize::BITS < 64) {
            return Err(JobError::new(ErrorCode::HostUnavailable, "large CPU profiles require a native 64-bit host"));
        }
        Ok(())
    }

    /// The smallest profile whose cumulative work budget covers `estimated_work_units`,
    /// or `None` when even Workstation's ceiling is exceeded.
    pub fn smallest_admitting_work(estimated_work_units: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|budget| estimated_work_units <= budget.limits().max_work_units)
    }

    pub fn work_advice(estimated_work_units: u64) -> String {
        match Self::smallest_admitting_work(estimated_work_units) {
            Some(budget) => format!("choose the {budget:?} CPU resource profile, fewer samples, cheaper lighting or a smaller image"),
            None => "no CPU resource profile covers this much estimated work; use fewer samples, cheaper lighting or a smaller image".into(),
        }
    }

    /// Rough upper-side preflight estimate of cumulative CPU ray-tracing work units.
    /// `(width, height)` are the internal trace dimensions (after supersampling).
    pub fn estimate_work(
        self,
        width: u32,
        height: u32,
        triangles: u64,
        options: &super::RaytraceOptions,
        hdr_samples: u32,
    ) -> Result<CpuWorkEstimate> {
        let camera_sampling = options.camera_sampling()?;
        let pixels = u64::from(width).saturating_mul(u64::from(height));
        let camera_visits = match camera_sampling {
            Some(sampling) => pixels.saturating_mul(u64::from(sampling.samples_per_pixel)),
            None => pixels.saturating_mul(u64::from(options.primary_samples)),
        };
        let active_volume = options.path.is_some() && options.volume.is_some_and(super::volume::HomogeneousVolume::active);
        let (units_per_visit, bvh_overhead) = if triangles == 0 && !active_volume {
            (3u64, 0u64)
        } else {
            let (primary_ray_cost, shadow_ray_cost, bvh_overhead) = if triangles == 0 {
                (1u64, 1u64, 0u64)
            } else {
                let leaves = triangles.div_ceil(8).max(1);
                let depth = u64::from(leaves.ilog2());
                let leaf_tests = triangles.min(8).div_ceil(2);
                let primary_ray_cost = 1u64.saturating_add(depth.saturating_mul(2)).saturating_add(leaf_tests).max(4);
                let shadow_ray_cost = (primary_ray_cost / 2).max(2);
                (primary_ray_cost, shadow_ray_cost, triangles.saturating_mul(depth.saturating_add(2)))
            };
            let dir_lights = options.lights.as_ref().map_or(3u64, |v| v.len() as u64);
            let punctual_lights = options.punctual_lights.as_ref().map_or(0u64, |v| v.len() as u64);
            let area_lights = options.area_lights.as_ref().map_or(0u64, |v| v.len() as u64);
            let area_samples = u64::from(options.area_samples.unwrap_or(16));
            let surface_cost = options
                .surface_effects
                .as_ref()
                .map_or(0u64, |v| v.len() as u64)
                .saturating_add(options.emissions.as_ref().map_or(0u64, |v| v.len() as u64))
                .saturating_add(if options.aging.as_deref().is_some_and(super::aging::AgingStack::active) { 4 } else { 0 });
            let units_per_visit = if let Some(path) = options.path {
                let env_samples = if hdr_samples > 0 {
                    u64::from(hdr_samples)
                } else if options.environment.is_some() || options.sky.is_some() {
                    1
                } else {
                    0
                };
                let sun_cost = if options.sun.is_some() { 1u64.saturating_add(shadow_ray_cost) } else { 0 };
                let nee_cost = dir_lights
                    .saturating_mul(1u64.saturating_add(shadow_ray_cost))
                    .saturating_add(punctual_lights.saturating_mul(1u64.saturating_add(shadow_ray_cost)))
                    .saturating_add(area_lights.saturating_mul(area_samples).saturating_mul(1u64.saturating_add(shadow_ray_cost)))
                    .saturating_add(env_samples.saturating_mul(1u64.saturating_add(shadow_ray_cost)))
                    .saturating_add(sun_cost);
                let bounces = u64::from(path.max_depth).max(1);
                let volume_per_bounce = if options.volume.is_some_and(super::volume::HomogeneousVolume::active) { 4u64 } else { 0 };
                let per_bounce =
                    primary_ray_cost.saturating_add(nee_cost).saturating_add(surface_cost).saturating_add(volume_per_bounce).saturating_add(2);
                3u64.saturating_add(bounces.saturating_mul(per_bounce))
            } else {
                let shadow_cost = if options.shadows { shadow_ray_cost } else { 0 };
                let dir_cost = if options.shadows { dir_lights.saturating_mul(shadow_ray_cost) } else { 0 };
                let punctual_cost = punctual_lights.saturating_mul(1u64.saturating_add(shadow_cost));
                let area_cost = area_lights.saturating_mul(area_samples).saturating_mul(1u64.saturating_add(shadow_cost));
                let env_cost = u64::from(hdr_samples).saturating_mul(1u64.saturating_add(shadow_cost));
                let base_hit = 3u64
                    .saturating_add(primary_ray_cost)
                    .saturating_add(dir_cost)
                    .saturating_add(punctual_cost)
                    .saturating_add(area_cost)
                    .saturating_add(env_cost)
                    .saturating_add(surface_cost);
                if let Some(reflections) = options.reflections.as_ref().filter(|r| !r.bodies.is_empty()) {
                    let r_samples = if camera_sampling.is_some() { 1u64 } else { u64::from(reflections.samples) };
                    let segments = 1u64.saturating_add(u64::from(reflections.max_bounces));
                    r_samples.saturating_mul(segments).saturating_mul(base_hit)
                } else if !options.dielectrics.is_empty() {
                    base_hit.saturating_mul(4)
                } else {
                    base_hit
                }
            };
            (units_per_visit, bvh_overhead)
        };
        let caustic_overhead = match options.caustics {
            Some(caustics) => match caustics.refresh_work(camera_sampling.map_or(0, |s| s.samples_per_pixel))? {
                Some(work) => work.max_light_path_events,
                None => u64::from(caustics.photons).saturating_mul(u64::from(caustics.max_depth)),
            },
            None => 0,
        };
        let denoise_passes = camera_sampling.map_or(1u64, |s| u64::from(s.samples_per_pixel));
        let denoise_overhead = if options.denoise {
            pixels.saturating_mul(u64::from(options.denoise_settings.passes)).saturating_mul(2).saturating_mul(denoise_passes)
        } else {
            0
        };
        let estimated_work_units = camera_visits
            .saturating_mul(units_per_visit)
            .saturating_add(bvh_overhead)
            .saturating_add(caustic_overhead)
            .saturating_add(denoise_overhead);
        Ok(CpuWorkEstimate { camera_visits, units_per_visit, estimated_work_units, max_work_units: self.limits().max_work_units })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_intent_is_explicit_and_old_intent_remains_compact() {
        assert_eq!(CpuBudget::default(), CpuBudget::Compact);
        let p = Some(CpuProgressiveOptions { samples_per_pixel: 128, seed: 9 });
        assert!(CpuBudget::Compact.validate_image(3840, 2160, p).is_err());
        assert!(CpuBudget::Studio.validate_image(3840, 2160, p).is_ok());
        assert!(CpuBudget::Studio.validate_image(7680, 4320, p).is_err());
        assert!(CpuBudget::Workstation.validate_image(7680, 4320, p).is_ok());
        assert_eq!(serde_json::from_str::<CpuBudget>("\"workstation\"").unwrap(), CpuBudget::Workstation);
        assert!(serde_json::from_str::<CpuBudget>("\"unlimited\"").is_err());
    }

    /// #23754: the published camera-sample envelope admits fixed sampling too. The size check
    /// alone let a request asking for more visits than the profile pays for through to a job
    /// that its work budget then stops part way through the image.
    #[test]
    fn a_fixed_sampling_request_over_the_camera_envelope_names_the_profile_that_admits_it() {
        let fixed = |samples: u8| super::super::RaytraceOptions { primary_samples: samples, ..Default::default() };
        // The reported request: 2400 x 1600 at 16 primary samples, 61,440,000 visits.
        let message = CpuBudget::Compact.validate_camera_samples(2400, 1600, &fixed(16)).unwrap_err().to_string();
        assert!(message.contains("CPU Compact admits at most 16777216 camera samples: width x height x primary samples is 61440000"), "{message}");
        assert!(message.contains("choose the Studio CPU resource profile, fewer samples or a smaller image"), "{message}");
        assert!(CpuBudget::Studio.validate_camera_samples(2400, 1600, &fixed(16)).is_ok());
        assert!(CpuBudget::Compact.validate_camera_samples(2400, 1600, &fixed(4)).is_ok());
        // The envelope exactly: 1024 x 1024 at 16 visits fills Compact's 16,777,216.
        assert!(CpuBudget::Compact.validate_camera_samples(1024, 1024, &fixed(16)).is_ok());
        assert!(CpuBudget::Compact.validate_camera_samples(1024, 1024, &fixed(17)).is_err());
        assert!(CpuBudget::Workstation.validate_camera_samples(1024, 1024, &fixed(255)).is_ok());
        // A progressive request states its own total, which `validate_image` admits; this check
        // stays out of its way rather than refusing the same request twice in other words.
        let progressive = CpuProgressiveOptions { samples_per_pixel: 128, seed: 0 };
        let progressive_request = super::super::RaytraceOptions { primary_samples: 4, progressive: Some(progressive), ..Default::default() };
        assert!(CpuBudget::Compact.validate_camera_samples(3840, 2160, &progressive_request).is_ok());
        assert!(CpuBudget::Studio.validate_image(3840, 2160, Some(progressive)).is_ok());
        // The count on its own is what marks a size preset the chosen samples cannot render.
        assert!(CpuBudget::Compact.validate_camera_sample_total(1920, 1080, 8).is_ok());
        assert!(CpuBudget::Compact.validate_camera_sample_total(1920, 1080, 16).is_err());
        assert_eq!(CpuBudget::smallest_admitting_camera_samples(1920, 1080, 16), Some(CpuBudget::Studio));
        assert_eq!(CpuBudget::smallest_admitting_camera_samples(2400, 1600, 16), Some(CpuBudget::Studio));
        assert_eq!(CpuBudget::smallest_admitting_camera_samples(1_000_000, 1_000_000, 255), None);
        // The advice names nothing when no profile admits the request.
        let advice = CpuBudget::camera_sample_advice(1_000_000, 1_000_000, 255);
        assert!(advice.contains("no CPU resource profile admits this many camera samples"), "{advice}");
    }

    #[test]
    fn all_envelopes_have_checked_finite_bounds_and_no_automatic_resize() {
        for budget in CpuBudget::ALL {
            let limits = budget.limits();
            assert!(limits.max_geometry_bytes < limits.max_job_bytes);
            assert!(limits.max_job_bytes < NATIVE_CPU_POOL_BYTES);
            assert!(limits.max_work_units <= MAX_CPU_WORK);
            assert!(budget.validate_image(0, 1, None).is_err());
            assert!(budget.validate_image(u32::MAX, u32::MAX, None).is_err());
            assert!(budget.validate_samples(0).is_err());
            assert!(budget.validate_samples(limits.max_samples_per_pixel + 1).is_err());
            assert!(budget.validate_samples(limits.max_samples_per_pixel).is_ok());
        }
        let p = Some(CpuProgressiveOptions { samples_per_pixel: MAX_CPU_SAMPLES_PER_PIXEL, seed: 0 });
        assert!(CpuBudget::Workstation.validate_image(8192, 8192, p).is_ok());
        assert!(CpuBudget::Workstation.validate_image(16_384, 8192, p).is_ok());
        assert_eq!(CpuBudget::Workstation.limits().max_camera_samples, 1 << 43);
        assert!(CpuBudget::Workstation.validate_image(3840, 2160, p).is_ok());
    }

    /// #8941: a size refusal names the smallest profile that admits the image, and none when
    /// even Workstation refuses it. The profile is only named, never selected.
    #[test]
    fn a_size_refusal_names_the_smallest_profile_that_admits_it() {
        assert_eq!(CpuBudget::smallest_admitting(1920, 1080, None), Some(CpuBudget::Compact));
        assert_eq!(CpuBudget::smallest_admitting(3840, 2160, None), Some(CpuBudget::Studio));
        assert_eq!(CpuBudget::smallest_admitting(15360, 4320, None), Some(CpuBudget::Workstation));
        assert_eq!(CpuBudget::smallest_admitting(16385, 1, None), None);
        assert_eq!(CpuBudget::smallest_admitting(0, 1, None), None);
        let message = CpuBudget::Compact.validate_image(3840, 2160, None).unwrap_err().to_string();
        assert!(message.contains("choose the Studio CPU resource profile, or a smaller size"), "{message}");
        let message = CpuBudget::Studio.validate_image(15360, 4320, None).unwrap_err().to_string();
        assert!(message.contains("choose the Workstation CPU resource profile"), "{message}");
        let message = CpuBudget::Workstation.validate_image(16384, 16384, None).unwrap_err().to_string();
        assert!(message.contains("no CPU resource profile accepts this size"), "{message}");
        assert!(!message.contains("Studio") && !message.contains("choose the"), "{message}");
        // The message-free check agrees with validate_image everywhere, progressive included.
        let sizes = [(0, 1), (1, 1), (2048, 2048), (3840, 2160), (4096, 4096), (7680, 4320), (8192, 8192), (16384, 4096), (u32::MAX, 2)];
        for budget in CpuBudget::ALL {
            for progressive in [
                None,
                Some(CpuProgressiveOptions { samples_per_pixel: 64, seed: 0 }),
                Some(CpuProgressiveOptions { samples_per_pixel: 4096, seed: 0 }),
            ] {
                for (w, h) in sizes {
                    assert_eq!(
                        budget.admits_image(w, h, progressive),
                        budget.validate_image(w, h, progressive).is_ok(),
                        "{budget:?} {w}x{h} {progressive:?}"
                    );
                }
            }
        }
    }

    /// #26679: a request inside the camera-visit envelope can still exceed the
    /// profile's work budget when per-visit shading cost is high (e.g. 64-sample HDR
    /// with shadows). Preflight estimates the work so callers see it upfront.
    #[test]
    fn work_estimate_flags_expensive_visits_inside_camera_envelope() {
        let expensive = super::super::RaytraceOptions { primary_samples: 4, shadows: true, ..Default::default() };
        assert!(CpuBudget::Compact.validate_camera_samples(4096, 1024, &expensive).is_ok());
        let compact = CpuBudget::Compact.estimate_work(4096, 1024, 12, &expensive, 64).unwrap();
        assert_eq!(compact.camera_visits, 16_777_216);
        assert!(compact.exceeds_budget(), "{compact:?}");
        let warning = compact.warning(CpuBudget::Compact).expect("Compact work warning");
        assert!(warning.contains("Compact"), "{warning}");
        assert!(warning.contains("Studio"), "{warning}");

        let studio = CpuBudget::Studio.estimate_work(4096, 1024, 12, &expensive, 64).unwrap();
        assert_eq!(studio.estimated_work_units, compact.estimated_work_units);
        assert!(!studio.exceeds_budget(), "{studio:?}");
        assert!(studio.warning(CpuBudget::Studio).is_none());

        // Simple scene inside Compact stays well below its work limit.
        let simple = super::super::RaytraceOptions { primary_samples: 4, lights: Some(Vec::new()), ..Default::default() };
        let ok = CpuBudget::Compact.estimate_work(2400, 1600, 12, &simple, 0).unwrap();
        assert!(!ok.exceeds_budget(), "{ok:?}");
        assert!(ok.warning(CpuBudget::Compact).is_none());
    }

    #[test]
    fn work_estimate_responds_monotonically_and_handles_extremes() {
        let base = super::super::RaytraceOptions { primary_samples: 2, shadows: true, ..Default::default() };
        let base_est = CpuBudget::Compact.estimate_work(640, 480, 1_000, &base, 16).unwrap();

        let no_shadows = super::super::RaytraceOptions { shadows: false, ..base.clone() };
        assert!(CpuBudget::Compact.estimate_work(640, 480, 1_000, &no_shadows, 16).unwrap().estimated_work_units < base_est.estimated_work_units);

        let fewer_hdr = CpuBudget::Compact.estimate_work(640, 480, 1_000, &base, 1).unwrap();
        assert!(fewer_hdr.estimated_work_units < base_est.estimated_work_units);

        let more_tris = CpuBudget::Compact.estimate_work(640, 480, 200_000, &base, 16).unwrap();
        assert!(more_tris.estimated_work_units > base_est.estimated_work_units);

        let with_path = super::super::RaytraceOptions {
            path: Some(super::super::CpuPathOptions { max_depth: 6 }),
            volume: Some(super::super::volume::HomogeneousVolume::default()),
            ..base.clone()
        };
        assert!(CpuBudget::Compact.estimate_work(640, 480, 1_000, &with_path, 16).unwrap().estimated_work_units > base_est.estimated_work_units);

        let with_reflections = super::super::RaytraceOptions {
            reflections: Some(super::super::ReflectionOptions {
                bodies: vec![super::super::ReflectionBody { body: "Part".into(), mode: super::super::ReflectionMode::RoughSpecular }],
                max_bounces: 3,
                samples: 8,
            }),
            ..base.clone()
        };
        assert!(
            CpuBudget::Compact.estimate_work(640, 480, 1_000, &with_reflections, 16).unwrap().estimated_work_units > base_est.estimated_work_units
        );

        let with_glass = super::super::RaytraceOptions {
            dielectrics: vec![super::super::DielectricOptions {
                model: None,
                subsurface: None,
                shadow_transmission: false,
                body_index: 0,
                body_name: "Glass".into(),
                boundary: super::super::DielectricBoundary::ClosedBox,
                ior: 1.5,
                absorption_per_mm: [0.0; 3],
                thickness_mm: 0.0,
            }],
            ..base.clone()
        };
        assert!(CpuBudget::Compact.estimate_work(640, 480, 1_000, &with_glass, 16).unwrap().estimated_work_units > base_est.estimated_work_units);

        // Empty scene and extreme dimensions saturate without overflow.
        let empty = CpuBudget::Compact.estimate_work(640, 480, 0, &base, 64).unwrap();
        assert_eq!(empty.units_per_visit, 3);
        let volume_only = CpuBudget::Compact.estimate_work(640, 480, 0, &with_path, 16).unwrap();
        assert!(volume_only.units_per_visit > 3, "{volume_only:?}");
        let deeper_volume = CpuBudget::Compact
            .estimate_work(
                640,
                480,
                0,
                &super::super::RaytraceOptions { path: Some(super::super::CpuPathOptions { max_depth: 12 }), ..with_path.clone() },
                16,
            )
            .unwrap();
        assert!(deeper_volume.estimated_work_units > volume_only.estimated_work_units);

        // Initial caustic map counts even when refresh_per_pass is false, and scales when true.
        let progressive = Some(CpuProgressiveOptions { samples_per_pixel: 8, seed: 1 });
        let prog_base = super::super::RaytraceOptions { progressive, ..base.clone() };
        let prog_base_est = CpuBudget::Studio.estimate_work(64, 64, 100, &prog_base, 0).unwrap();
        let caustics_once = super::super::RaytraceOptions {
            caustics: Some(super::super::CausticOptions { photons: 4_096, max_depth: 8, refresh_per_pass: false, ..Default::default() }),
            ..prog_base.clone()
        };
        let once_est = CpuBudget::Studio.estimate_work(64, 64, 100, &caustics_once, 0).unwrap();
        assert_eq!(once_est.estimated_work_units - prog_base_est.estimated_work_units, 4_096 * 8);
        let caustics_refresh = super::super::RaytraceOptions {
            caustics: Some(super::super::CausticOptions { photons: 4_096, max_depth: 8, refresh_per_pass: true, ..Default::default() }),
            ..prog_base.clone()
        };
        let refresh_est = CpuBudget::Studio.estimate_work(64, 64, 100, &caustics_refresh, 0).unwrap();
        assert_eq!(refresh_est.estimated_work_units - prog_base_est.estimated_work_units, 8 * 4_096 * 8);

        // Progressive denoise scales with the progressive pass count.
        let prog_denoise = super::super::RaytraceOptions { denoise: true, ..prog_base.clone() };
        let denoise_est = CpuBudget::Studio.estimate_work(64, 64, 100, &prog_denoise, 0).unwrap();
        let single_denoise = 64u64 * 64 * u64::from(prog_denoise.denoise_settings.passes) * 2;
        assert_eq!(denoise_est.estimated_work_units - prog_base_est.estimated_work_units, 8 * single_denoise);

        let huge = CpuBudget::Workstation.estimate_work(u32::MAX, u32::MAX, 1_000_000, &with_path, 64).unwrap();
        assert_eq!(huge.estimated_work_units, u64::MAX);

        assert_eq!(CpuBudget::smallest_admitting_work(1_000_000_000), Some(CpuBudget::Compact));
        assert_eq!(CpuBudget::smallest_admitting_work(1_000_000_001), Some(CpuBudget::Studio));
        assert_eq!(CpuBudget::smallest_admitting_work(1_000_000_000_001), Some(CpuBudget::Workstation));
        assert_eq!(CpuBudget::smallest_admitting_work(MAX_CPU_WORK + 1), None);
    }
}

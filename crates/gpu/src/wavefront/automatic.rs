//! One Penumbra host selects its film layout before taking a work lease.
use super::*;

pub(super) fn tiled_executor(gpu: Arc<Device>) -> film::TiledExecutor {
    film::TiledExecutor::new(Executor { gpu, caustic: None, workload: Workload::TiledFinal, brush: Vec::new(), layout: None })
}

pub fn automatic_host() -> Result<ImageHost> {
    let gpu = Arc::new(Device::open_tiled_final().or_else(|_| Device::open_normal()).map_err(device_error)?);
    let whole = Executor {
        gpu: gpu.clone(),
        caustic: None,
        workload: Workload::Standard,
        brush: Vec::new(),
        layout: Some((Arc::new(LayoutCache::default()), true)),
    };
    ImageHost::with_executor(Arc::new(Automatic { whole, tiled: tiled_executor(gpu) }))
}

struct Automatic {
    whole: Executor,
    tiled: film::TiledExecutor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Film {
    Whole,
    Tiled,
}

fn select<T>(scale: u32, whole: impl FnOnce() -> Result<T>, tiled: impl FnOnce() -> Result<T>) -> Result<(Film, T)> {
    match scale {
        2 => return tiled().map(|plan| (Film::Tiled, plan)),
        1 => {}
        _ => return Err(invalid("Penumbra requires supersampling 1 or 2")),
    }
    match whole() {
        Ok(plan) => Ok((Film::Whole, plan)),
        Err(error) if error.code == ErrorCode::LimitExceeded => tiled().map(|plan| (Film::Tiled, plan)),
        Err(error) => Err(error),
    }
}

impl Automatic {
    fn plan(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions) -> Result<(Film, Admission)> {
        select(options.supersampling, || self.whole.admit(scene, request, options), || self.tiled.admit(scene, request, options))
    }
}

impl ImageExecutor for Automatic {
    fn descriptor(&self) -> Result<ExecutorDescriptor> {
        let mut d = self.tiled.descriptor()?;
        let whole = self.whole.descriptor()?;
        d.profiles.extend(whole.profiles.into_iter().filter(|p| p.mode == RenderMode::Preview));
        for p in &mut d.profiles {
            if !p.features.contains(&RenderFeature::Progressive) {
                p.features.push(RenderFeature::Progressive);
            }
        }
        // Admission remains authoritative. Do not understate the worst case
        // working set in metadata for full-frame jobs.
        d.scratch = whole.scratch;
        Ok(d)
    }
    fn supports_aging(&self) -> bool {
        true
    }
    fn supports_supersampling(&self) -> bool {
        true
    }
    fn supports_linear_exr(&self) -> bool {
        true
    }
    fn supports_glass_models(&self) -> bool {
        true
    }
    fn memory_limit_bytes(&self) -> u64 {
        film::TILED_HOST_POOL_CEILING
    }
    fn preview_max_pixels(&self) -> Option<u64> {
        Some(LIMITS.max_pixels)
    }
    fn preview_samples(&self, o: JobOptions) -> Option<u32> {
        self.whole.preview_samples(o)
    }
    fn sparse_preview_passes(&self, o: JobOptions) -> Option<[u32; 2]> {
        self.whole.sparse_preview_passes(o)
    }
    fn preview_unavailable_reason(&self, o: JobOptions) -> Option<&'static str> {
        self.whole.preview_unavailable_reason(o)
    }
    fn admit(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions) -> Result<Admission> {
        self.plan(scene, request, options).map(|(_, admission)| admission)
    }
    fn validate_prepared(&self, scene: &ProductScene, request: &ImageRequest, options: JobOptions, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        match self.plan(scene, request, options)?.0 {
            Film::Whole => self.whole.validate_prepared(scene, request, options, cancel),
            Film::Tiled => self.tiled.validate_prepared(scene, request, options, cancel),
        }
    }
    fn begin(&self, scene: ProductScene, request: ImageRequest, options: JobOptions, cancel: CancelToken) -> Result<Box<dyn ImageWork>> {
        cancel.check()?;
        match self.plan(&scene, &request, options)?.0 {
            Film::Whole => self.whole.begin(scene, request, options, cancel),
            Film::Tiled => self.tiled.begin_progressive(scene, request, options, cancel),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_capacity_refusal_reroutes_or_explicit_two_x() {
        assert_eq!(select(1, || Ok(1), || panic!("unneeded tiles")).unwrap(), (Film::Whole, 1));
        assert_eq!(select(2, || panic!("2x on the whole film is unsupported"), || Ok(2)).unwrap(), (Film::Tiled, 2));
        let capacity = JobError::new(ErrorCode::LimitExceeded, "capacity");
        assert_eq!(select(1, || Err(capacity), || Ok(2)).unwrap(), (Film::Tiled, 2));
        for code in [ErrorCode::InvalidRequest, ErrorCode::InvalidScene, ErrorCode::Cancelled, ErrorCode::HostUnavailable] {
            let error = JobError::new(code, "must preserve explicit failure");
            assert_eq!(select(1, || Err(error.clone()), || -> Result<u32> { panic!("no silent feature fallback") }).unwrap_err(), error);
        }
    }
}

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

/// Resolve against the tiled output envelope: a whole-film estimate here
/// would reject jobs before plan/admit can select a bounded tile layout.
fn automatic_descriptor(mut tiled: ExecutorDescriptor, whole: ExecutorDescriptor) -> ExecutorDescriptor {
    tiled.profiles.extend(whole.profiles.into_iter().filter(|p| p.mode == RenderMode::Preview));
    for profile in &mut tiled.profiles {
        if !profile.features.contains(&RenderFeature::Progressive) {
            profile.features.push(RenderFeature::Progressive);
        }
    }
    tiled
}

impl ImageExecutor for Automatic {
    fn descriptor(&self) -> Result<ExecutorDescriptor> {
        Ok(automatic_descriptor(self.tiled.descriptor()?, self.whole.descriptor()?))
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
    fn automatic_final_resolver_keeps_the_tiled_output_envelope() {
        use solidcraft_render::{BackendDescriptor, BackendId, RenderRequest, resolve_request};
        let profile = |mode| RenderProfile { mode, operation: RenderOperation::Image, formats: vec![RenderFormat::Png], features: vec![] };
        let tiled = ExecutorDescriptor {
            id: ExecutorId::new(EXECUTOR_ID).unwrap(),
            availability: Availability::Available,
            profiles: vec![profile(RenderMode::Final)],
            limits: RenderLimits {
                max_dimension: 8192,
                max_pixels: solidcraft_render::job::MAX_OUTPUT_PIXELS,
                max_scratch_bytes: film::TILED_WORK_LIMIT,
            },
            scratch: ScratchLayout { sample_scale: 1, sample_bytes_per_pixel: 0, output_bytes_per_pixel: 4, encoding_bytes_per_pixel: 8 },
        };
        let mut whole = tiled.clone();
        whole.profiles = vec![profile(RenderMode::Preview), profile(RenderMode::Final)];
        whole.scratch = ScratchLayout { sample_scale: 1, sample_bytes_per_pixel: 192, output_bytes_per_pixel: 20, encoding_bytes_per_pixel: 24 };
        let descriptor = automatic_descriptor(tiled, whole);
        assert_eq!(descriptor.profiles.len(), 2);
        let backend = [BackendDescriptor {
            id: BackendId::new("builtin").unwrap(),
            label: "Builtin".into(),
            availability: Availability::Available,
            executors: vec![descriptor],
        }];
        let mut request = RenderRequest {
            backend: None,
            mode: RenderMode::Final,
            operation: RenderOperation::Image,
            width: 3840,
            height: 2160,
            format: Some(RenderFormat::Png),
            features: vec![RenderFeature::Progressive],
            policy: Default::default(),
        };
        assert_eq!(resolve_request(&backend, &request).unwrap().estimated_scratch_bytes, 3840 * 2160 * 12);
        (request.width, request.height) = (7680, 4320);
        assert!(resolve_request(&backend, &request).is_ok());
        request.width = 8193;
        assert!(resolve_request(&backend, &request).is_err());
    }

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

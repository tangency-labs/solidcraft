use super::super::*;
use super::{TILE_PIXELS, reserve, source::Source};
use std::sync::{Arc, atomic::AtomicU64};

#[derive(Clone, Copy)]
pub(super) struct CameraResult {
    pub(super) pixel: direct::Pixel,
    pub(super) skipped: bool,
}

pub(super) struct Worker {
    paths: Vec<indirect_image::State>,
    direct: Vec<direct::State>,
    pub(super) photons: Vec<caustics::Task>,
    pub(super) maps: Vec<job::textures::cpu_cache::CpuTextureCache>,
    pub(super) aging: Vec<super::super::super::aging::Task>,
    pub(super) results: Vec<CameraResult>,
    pub(super) diagnostics: job::PunctualDiagnostics,
    pub(super) work: WorkBudget,
    pub(super) failure: Option<JobError>,
}

impl Worker {
    pub(super) fn new(task: &ImageTask) -> job::Result<Self> {
        task.cancel.check()?;
        let mut paths = reserve(usize::from(task.options.path.is_some()))?;
        if task.options.path.is_some() {
            paths.push(indirect_image::State::default());
        }
        let mut direct = reserve(usize::from(task.options.path.is_none()))?;
        if task.options.path.is_none() {
            direct.push(direct::State::new(&task.cancel)?);
        }
        let mut photons = reserve(usize::from(task.options.caustics.is_some()))?;
        if let Some(options) = task.options.caustics {
            photons.push(caustics::Task::worker(options, TILE_PIXELS)?);
        }
        let mut maps = reserve(task.maps.len())?;
        for cache in &task.maps {
            maps.push(cache.fork_ready()?);
        }
        let mut aging = reserve(task.aging.len())?;
        for _ in &task.aging {
            aging.push(super::super::super::aging::Task::default());
        }
        Ok(Self {
            paths,
            direct,
            photons,
            maps,
            aging,
            results: reserve(TILE_PIXELS)?,
            diagnostics: Default::default(),
            work: WorkBudget::new(job::MAX_CPU_WORK).map_err(error)?,
            failure: None,
        })
    }

    pub(super) fn reset(&mut self, remaining: u64, ledger: &Arc<AtomicU64>) {
        self.work.parallel_reset(remaining, ledger);
        self.results.clear();
        self.diagnostics = Default::default();
        self.failure = None;
    }

    pub(super) fn camera(&mut self, source: &Source<'_>, begin: usize, end: usize) -> job::Result<()> {
        let mut paths = std::mem::take(&mut self.paths);
        let mut direct = std::mem::take(&mut self.direct);
        let result = (|| {
            for pixel in begin..end {
                source.cancel.check()?;
                let skipped = match source.progressive {
                    Some(progressive) => progressive.film.identity(pixel, progressive.options.seed)?.is_none(),
                    None => false,
                };
                let output = if skipped {
                    direct::Pixel { pixel, radiance: Vec3::ZERO, covered: 0, attempts: 1, rgba: None }
                } else if source.options.path.is_some() {
                    let state = paths.first_mut().ok_or_else(|| invalid("CPU worker path state missing"))?;
                    let mut context = source.context(self, pixel);
                    while context.completed.is_none() {
                        context.cancel.check()?;
                        indirect_image::advance_or_commit(&mut context, state)?;
                    }
                    direct::Pixel {
                        pixel,
                        radiance: context.completed.ok_or_else(|| invalid("CPU worker camera result missing"))?,
                        covered: context.primary_coverage,
                        attempts: 1,
                        rgba: None,
                    }
                } else {
                    let state = direct.first_mut().ok_or_else(|| invalid("CPU worker direct state missing"))?;
                    let common = source.context(self, pixel);
                    let mut context =
                        direct::Context::worker(common, state, source.certificates, source.anisotropic_targets, source.preserves_display)?;
                    while context.completed().is_none() {
                        source.cancel.check()?;
                        context.pixel_one()?;
                    }
                    context.finish_worker()?
                };
                if self.results.len() == self.results.capacity() {
                    return Err(error(TraceError::MemoryLimit));
                }
                self.results.push(CameraResult { pixel: output, skipped });
            }
            Ok(())
        })();
        self.paths = paths;
        self.direct = direct;
        result
    }

    pub(super) fn photons(&mut self, source: &Source<'_>, map: &caustics::Task, begin: u32, end: u32) -> job::Result<()> {
        let mut slots = std::mem::take(&mut self.photons);
        let result = (|| {
            let worker = slots.first_mut().ok_or_else(|| invalid("CPU worker photon state missing"))?;
            worker.begin_batch(map, begin)?;
            let mut context = source.context(self, 0);
            worker.trace_batch(&mut context, end)
        })();
        self.photons = slots;
        result
    }
}

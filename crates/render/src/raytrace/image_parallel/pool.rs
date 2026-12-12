use super::super::*;
use super::{
    POOL_OVERHEAD_BYTES, TILE_PIXELS, WORKER_STACK_BYTES, admitted_workers, reserve,
    source::Source,
    worker::{CameraResult, Worker},
};
use rayon::prelude::*;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub(in super::super) struct Pool {
    pool: rayon::ThreadPool,
    workers: Vec<Worker>,
    ledger: Arc<AtomicU64>,
}

impl Pool {
    pub(in super::super) fn required_bytes(options: &RaytraceOptions, textured: bool, count: u16) -> job::Result<u64> {
        if !(1..=job::MAX_CPU_THREADS).contains(&count) {
            return Err(invalid("CPU worker count exceeds its admission range"));
        }
        if count <= 1 {
            return Ok(0);
        }
        let photon = if options.caustics.is_some() { caustics::Task::worker_bytes(TILE_PIXELS)? } else { 0 };
        let continuation = if options.path.is_some() {
            std::mem::size_of::<indirect_image::State>() as u64 + super::super::super::origin::Task::required_bytes()
        } else {
            direct::State::required_bytes()
        };
        let per_worker = WORKER_STACK_BYTES as u64
            + POOL_OVERHEAD_BYTES
            + std::mem::size_of::<Worker>() as u64
            + continuation
            + photon
            + if textured { std::mem::size_of::<job::textures::cpu_cache::CpuTextureCache>() as u64 } else { 0 }
            + super::super::super::aging::Task::required_bytes()
            + TILE_PIXELS as u64 * std::mem::size_of::<CameraResult>() as u64;
        per_worker
            .checked_mul(count as u64)
            .and_then(|bytes| bytes.checked_add(std::mem::size_of::<Self>() as u64 + 64))
            .ok_or_else(|| error(TraceError::MemoryLimit))
    }

    fn new(task: &ImageTask) -> job::Result<Self> {
        task.cancel.check()?;
        let count = admitted_workers(&task.admission)?;
        if count <= 1 || task.bvh.is_none() {
            return Err(invalid("CPU pool requires prepared parallel transport"));
        }
        let mut workers = reserve(count)?;
        for _ in 0..count {
            workers.push(Worker::new(task)?);
        }
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(count)
            .stack_size(WORKER_STACK_BYTES)
            .thread_name(|index| format!("solidcraft-ray-{index}"))
            .build()
            .map_err(|error| JobError::new(ErrorCode::AllocationFailed, format!("could not start CPU ray workers: {error}")))?;
        task.cancel.check()?;
        Ok(Self { pool, workers, ledger: Arc::new(AtomicU64::new(0)) })
    }

    #[cfg(test)]
    pub(in super::super) fn test_worker_counts(&self) -> (usize, usize) {
        (self.workers.len(), self.pool.current_num_threads())
    }

    fn prepare(&mut self, task: &ImageTask) -> job::Result<u64> {
        task.cancel.check()?;
        let remaining = task.work.remaining();
        if remaining == 0 {
            return Err(error(TraceError::WorkLimit));
        }
        self.ledger.store(remaining, Ordering::Relaxed);
        for worker in &mut self.workers {
            worker.reset(remaining, &self.ledger);
        }
        Ok(remaining)
    }

    fn debit(&mut self, task: &mut ImageTask, remaining: u64) -> job::Result<()> {
        let consumed = remaining.checked_sub(self.ledger.load(Ordering::Relaxed)).ok_or_else(|| invalid("CPU worker ledger increased"))?;
        task.work.charge(consumed, &task.cancel).map_err(error)?;
        for worker in &mut self.workers {
            if let Some(error) = worker.failure.take() {
                return Err(error);
            }
        }
        task.cancel.check()
    }

    fn camera(&mut self, task: &mut ImageTask) -> job::Result<()> {
        let remaining = self.prepare(task)?;
        let count = task.request.width as usize * task.request.height as usize;
        let begin = task.pixel;
        let source = Source::new(task);
        self.pool.install(|| {
            self.workers.par_iter_mut().enumerate().for_each(|(index, worker)| {
                let start = begin.saturating_add(index * TILE_PIXELS).min(count);
                let end = start.saturating_add(TILE_PIXELS).min(count);
                worker.failure = worker.camera(&source, start, end).err();
            })
        });
        self.debit(task, remaining)?;
        for worker in &mut self.workers {
            task.punctual_diagnostics.near_source = task.punctual_diagnostics.near_source.saturating_add(worker.diagnostics.near_source);
            task.punctual_diagnostics.radiance_limit = task.punctual_diagnostics.radiance_limit.saturating_add(worker.diagnostics.radiance_limit);
            task.punctual_diagnostics.shadow_offset_crossed =
                task.punctual_diagnostics.shadow_offset_crossed.saturating_add(worker.diagnostics.shadow_offset_crossed);
            for result in &worker.results {
                if task.pixel != result.pixel.pixel {
                    return Err(invalid("CPU worker results are not in camera order"));
                }
                if result.skipped {
                    task.progressive.as_mut().ok_or_else(|| invalid("CPU adaptive worker film missing"))?.film.skip(
                        task.pixel,
                        &task.cancel,
                        &mut || task.work.tick(&task.cancel).map_err(error),
                    )?;
                    task.pixel += 1;
                } else if task.progressive.is_some() {
                    if result.pixel.attempts != 1 || result.pixel.rgba.is_some() {
                        return Err(invalid("CPU progressive worker returned a fixed-sample pixel"));
                    }
                    task.primary_coverage = result.pixel.covered;
                    task.finish_sample(result.pixel.radiance)?;
                } else {
                    direct::publish(task, result.pixel)?;
                    task.pixel += 1;
                }
            }
        }
        Ok(())
    }

    fn photons(&mut self, task: &mut ImageTask) -> job::Result<()> {
        let remaining = self.prepare(task)?;
        let mut maps = std::mem::take(&mut task.caustics);
        let result = (|| {
            let map = maps.first_mut().ok_or_else(|| invalid("CPU parallel photon map missing"))?;
            let (begin, limit) = map.batch_bounds()?;
            let source = Source::new(task);
            self.pool.install(|| {
                self.workers.par_iter_mut().enumerate().for_each(|(index, worker)| {
                    let start = begin.saturating_add((index * TILE_PIXELS) as u32).min(limit);
                    let end = start.saturating_add(TILE_PIXELS as u32).min(limit);
                    worker.failure = worker.photons(&source, map, start, end).err();
                })
            });
            self.debit(task, remaining)?;
            for worker in &mut self.workers {
                map.merge_batch(worker.photons.first_mut().ok_or_else(|| invalid("CPU completed photon batch missing"))?)?;
            }
            Ok(())
        })();
        task.caustics = maps;
        result
    }
}

fn with_pool(task: &mut ImageTask, run: impl FnOnce(&mut Pool, &mut ImageTask) -> job::Result<()>) -> job::Result<()> {
    let mut slots = std::mem::take(&mut task.parallel);
    let result = (|| {
        if slots.is_empty() {
            slots.try_reserve_exact(1).map_err(|_| error(TraceError::AllocationFailed))?;
            if slots.capacity() != 1 {
                return Err(error(TraceError::MemoryLimit));
            }
            slots.push(Pool::new(task)?);
        }
        run(slots.first_mut().ok_or_else(|| invalid("CPU worker pool disappeared"))?, task)
    })();
    task.parallel = slots;
    result
}

pub(in super::super) fn camera(task: &mut ImageTask) -> job::Result<()> {
    with_pool(task, Pool::camera)
}

pub(in super::super) fn photons(task: &mut ImageTask) -> job::Result<()> {
    with_pool(task, Pool::photons)
}

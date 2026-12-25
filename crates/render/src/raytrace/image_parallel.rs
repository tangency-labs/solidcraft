//! Native bounded camera tiles and photon batches. The pool is owned by one
//! image task and reused across passes; immutable prepared inputs are borrowed.
//! Completed work is merged in ordinal order, independently of worker scheduling.
use super::*;

#[path = "image_parallel/pool.rs"]
mod pool;
#[path = "image_parallel/source.rs"]
mod source;
#[path = "image_parallel/worker.rs"]
mod worker;

pub(super) use pool::{Pool, camera, photons};

const TILE_PIXELS: usize = 64;
const WORKER_STACK_BYTES: usize = 2 * 1024 * 1024;
const POOL_OVERHEAD_BYTES: u64 = 64 * 1024;

pub(super) fn worker_count(options: &RaytraceOptions) -> u16 {
    match options.threads {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()).min(usize::from(job::MAX_CPU_THREADS)) as u16,
        count => count,
    }
}

pub(super) fn admitted_workers(admission: &Admission) -> job::Result<usize> {
    admission
        .cpu_workers
        .filter(|count| (1..=job::MAX_CPU_THREADS).contains(count))
        .map(usize::from)
        .ok_or_else(|| invalid("CPU worker admission is missing or invalid"))
}

fn reserve<T>(length: usize) -> job::Result<Vec<T>> {
    let mut values = Vec::new();
    values.try_reserve_exact(length).map_err(|_| error(TraceError::AllocationFailed))?;
    if values.capacity() != length {
        return Err(error(TraceError::MemoryLimit));
    }
    Ok(values)
}

//! Work on many items shared over the cores. The answers are in the order of the items, whatever
//! core each was made on, so a result never depends on the number of cores.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use super::{CombineError, Result};

/// So few items are not worth a thread, where each is little work.
const CHUNK: usize = 1024;

/// So few where one item can be much work.
const HEAVY: usize = 16;

type Cancel<'a> = &'a mut dyn FnMut() -> bool;

/// `work` on every item, which it is told the number of.
pub(super) fn spread<T: Sync, R: Send>(
    items: &[T],
    cancel: Cancel,
    work: &(dyn Fn(u32, &T, Cancel) -> Result<R> + Sync),
) -> Result<Vec<R>> {
    in_chunks(CHUNK, items, cancel, work)
}

/// [`spread`] for work that a few items can have most of.
pub(super) fn spread_heavy<T: Sync, R: Send>(
    items: &[T],
    cancel: Cancel,
    work: &(dyn Fn(u32, &T, Cancel) -> Result<R> + Sync),
) -> Result<Vec<R>> {
    in_chunks(HEAVY, items, cancel, work)
}

fn in_chunks<T: Sync, R: Send>(
    size: usize,
    items: &[T],
    cancel: Cancel,
    work: &(dyn Fn(u32, &T, Cancel) -> Result<R> + Sync),
) -> Result<Vec<R>> {
    if u32::try_from(items.len()).is_err() {
        return Err(CombineError::Internal);
    }
    let mut chunks: Vec<(u32, &[T])> = Vec::new();
    let (mut rest, mut first) = (items, 0u32);
    while !rest.is_empty() {
        let (chunk, after) = rest.split_at_checked(size).unwrap_or((rest, &[]));
        chunks.push((first, chunk));
        rest = after;
        first = first.saturating_add(u32::try_from(chunk.len()).unwrap_or(u32::MAX));
    }
    let made = each(&chunks, cancel, &|&(first, chunk), cancel| {
        (first..)
            .zip(chunk)
            .map(|(i, item)| work(i, item, cancel))
            .collect::<Result<Vec<R>>>()
    })?;
    Ok(made.into_iter().flatten().collect())
}

/// `work` on every item, each on whichever core is free. The caller's `cancel` is only asked on the
/// caller's thread, which works along and tells the others.
pub(super) fn each<T: Sync, R: Send>(
    items: &[T],
    cancel: Cancel,
    work: &(dyn Fn(&T, Cancel) -> Result<R> + Sync),
) -> Result<Vec<R>> {
    if items.len() < 2 {
        super::stop(cancel)?;
        return items.iter().map(|item| work(item, cancel)).collect();
    }
    let next = AtomicUsize::new(0);
    let halt = AtomicBool::new(false);
    let slots: Vec<Mutex<Option<Result<R>>>> = items.iter().map(|_| Mutex::new(None)).collect();
    let take = |cancel: Cancel| {
        // Asked here too, for work that does not ask itself.
        while !halt.load(Ordering::Relaxed) && !cancel() {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let (Some(item), Some(slot)) = (items.get(i), slots.get(i)) else {
                break;
            };
            let answer = work(item, cancel);
            if answer.is_err() {
                halt.store(true, Ordering::Relaxed);
            }
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }
    };
    let copies = solidcore_par::threads().min(items.len()).saturating_sub(1);
    let others = |_copy: usize| take(&mut || halt.load(Ordering::Relaxed));
    let ((), _) = solidcore_par::run_beside("mesh combine", copies, &others, || {
        take(&mut || {
            let stop = cancel();
            if stop {
                halt.store(true, Ordering::Relaxed);
            }
            stop
        });
    });
    let mut made = Vec::new();
    let mut error = None;
    for slot in slots {
        match slot.into_inner().unwrap_or_else(PoisonError::into_inner) {
            Some(Ok(answer)) => made.push(answer),
            // Another error is why the others were told to stop.
            Some(Err(e)) if error.is_none() || error == Some(CombineError::Cancelled) => {
                error = Some(e);
            }
            _ => {}
        }
    }
    match error {
        Some(e) => Err(e),
        None if made.len() == items.len() => Ok(made),
        None if halt.load(Ordering::Relaxed) => Err(CombineError::Cancelled),
        // A copy panicked.
        None => Err(CombineError::Internal),
    }
}

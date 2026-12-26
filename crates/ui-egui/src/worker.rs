//! Background threads started by name. A thread the operating system refuses (its thread limit is
//! reached) is an error the caller handles, not a panic that ends the app (#26214).

/// Start `work` on a thread called `name`, detached. An error when the operating system gives no
/// thread: the caller says so, or goes on without the work.
pub fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    start(name, None, work).map(drop)
}

/// Start `work` on a thread called `name`: the handle to wait for it on. For work that must not
/// be skipped (ending a process we started): when the operating system gives no thread, `work`
/// runs here, before this returns, and there is nothing to wait for.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_or_run(name: &str, work: impl FnOnce() + Send + 'static) -> Option<std::thread::JoinHandle<()>> {
    fn take<W>(slot: &std::sync::Mutex<Option<W>>) -> Option<W> {
        slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }
    // A refused thread drops what it was given, so the work is kept where both sides reach it.
    let slot = std::sync::Arc::new(std::sync::Mutex::new(Some(work)));
    let theirs = slot.clone();
    let started = start(name, None, move || {
        if let Some(work) = take(&theirs) {
            work();
        }
    });
    match started {
        Ok(handle) => Some(handle),
        Err(_) => {
            if let Some(work) = take(&slot) {
                work();
            }
            None
        }
    }
}

/// [`spawn`] on a thread with the window thread's 8 MiB of stack (`apps/solidcraft/build.rs`), for
/// work that recurses as deep as the window's code does.
pub fn spawn_with_main_stack(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    start(name, Some(8 * 1024 * 1024), work).map(drop)
}

/// [`spawn`], with the thread's handle and, if given, its stack size.
fn start(name: &str, stack: Option<usize>, work: impl FnOnce() + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    if REFUSE.with(std::cell::Cell::get) {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    let mut builder = std::thread::Builder::new().name(name.into());
    if let Some(size) = stack {
        builder = builder.stack_size(size);
    }
    builder.spawn(work)
}

#[cfg(test)]
thread_local! {
    static REFUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: every [`spawn`] on this thread is refused while `f` runs, as once the operating system's
/// thread limit is reached.
#[cfg(test)]
pub(crate) fn refused<T>(f: impl FnOnce() -> T) -> T {
    REFUSE.with(|r| r.set(true));
    let out = f();
    REFUSE.with(|r| r.set(false));
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_thread_is_an_error_and_its_work_never_runs() {
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = ran.clone();
        let started = super::refused(|| super::spawn("refused", move || flag.store(true, std::sync::atomic::Ordering::SeqCst)));
        assert!(started.is_err());
        assert!(!ran.load(std::sync::atomic::Ordering::SeqCst));
        // Outside `refused` a thread starts as before.
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(
            super::spawn("given", move || {
                let _ = tx.send(());
            })
            .is_ok()
        );
        assert!(rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn work_that_must_not_be_skipped_runs_in_place_when_its_thread_is_refused() {
        let (tx, rx) = std::sync::mpsc::channel();
        let here = tx.clone();
        let waited = super::refused(|| {
            super::spawn_or_run("refused", move || {
                let _ = here.send(std::thread::current().id());
            })
        });
        assert!(waited.is_none(), "no thread, so nothing to wait for");
        assert_eq!(rx.try_recv(), Ok(std::thread::current().id()), "the work ran here, before the call returned");
        // Outside `refused` the work runs on a thread of its own, and the handle waits for it.
        let handle = super::spawn_or_run("given", move || {
            let _ = tx.send(std::thread::current().id());
        });
        assert!(handle.is_some_and(|thread| thread.join().is_ok()));
        assert!(rx.try_recv().is_ok_and(|thread| thread != std::thread::current().id()));
    }
}

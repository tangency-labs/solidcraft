//! Background threads started by name. A thread the operating system refuses (its thread limit is
//! reached) is an error the caller handles, not a panic that ends the app (#26214).

/// Start `work` on a thread called `name`, detached. An error when the operating system gives no
/// thread: the caller says so, or goes on without the work.
pub fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    start(named(name), work).map(drop)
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
    let started = start(named(name), move || {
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
    start(named(name).stack_size(8 * 1024 * 1024), work).map(drop)
}

/// Start `work` on `job` on a thread called `name`, detached, with the stack the kernel asks for
/// ([`solidcraft_engine::kernel::kernel_thread`]). When the operating system gives no thread, the job
/// comes back with the error, so the caller can say what was not done or ask for it again.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_job<T: Send + 'static>(name: &str, job: T, work: impl FnOnce(T) + Send + 'static) -> Result<(), (T, std::io::Error)> {
    // A refused thread drops what it was given, so the job follows once there is a thread to take it.
    let (give, take) = std::sync::mpsc::channel();
    let started = start(solidcraft_engine::kernel::kernel_thread(name), move || {
        if let Ok(job) = take.recv() {
            work(job);
        }
    });
    match started {
        Ok(_) => give.send(job).map_err(|job| (job.0, std::io::Error::other("the thread ended"))),
        Err(error) => Err((job, error)),
    }
}

/// How long a [`Starter`] waits after a refused thread before it tries again.
#[cfg(not(target_arch = "wasm32"))]
const TRY_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);

/// Starts work the window asks for again each frame until it runs. After a refused thread it waits
/// [`TRY_AGAIN`], so the operating system is not asked every frame.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct Starter {
    again: Option<std::time::Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Starter {
    /// How long until the next try after a refused thread; `None` when work may start now.
    pub fn wait(&self) -> Option<std::time::Duration> {
        self.again.and_then(|again| again.checked_duration_since(std::time::Instant::now())).filter(|left| !left.is_zero())
    }

    /// [`spawn_job`]. The job comes back, to ask for again, when its thread is refused or it is too
    /// soon to try again ([`Self::wait`]).
    pub fn start<T: Send + 'static>(&mut self, name: &str, job: T, work: impl FnOnce(T) + Send + 'static) -> Result<(), T> {
        if self.wait().is_some() {
            return Err(job);
        }
        self.again = None;
        spawn_job(name, job, work).map_err(|(job, error)| {
            log::warn!("the thread `{name}` did not start: {error}");
            self.again = std::time::Instant::now().checked_add(TRY_AGAIN);
            job
        })
    }

    /// Tests: as if [`TRY_AGAIN`] had passed since the refused thread.
    #[cfg(test)]
    pub(crate) fn waited(&mut self) {
        assert!(self.wait().is_some(), "it waits before it tries again");
        self.again = None;
    }
}

fn named(name: &str) -> std::thread::Builder {
    std::thread::Builder::new().name(name.into())
}

/// Start `work` on the thread `thread` describes: its handle.
fn start(thread: std::thread::Builder, work: impl FnOnce() + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    #[cfg(test)]
    if REFUSE.with(std::cell::Cell::get) {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    thread.spawn(work)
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
    fn a_job_comes_back_from_a_refused_thread_and_starts_at_a_later_try() {
        let (tx, rx) = std::sync::mpsc::channel();
        let send = |tx: std::sync::mpsc::Sender<&'static str>| tx.send("ran").unwrap();
        let mut starter = super::Starter::default();
        let tx = super::refused(|| starter.start("test", tx, send)).expect_err("no thread");
        // Too soon, though there would be a thread.
        let tx = starter.start("test", tx, send).expect_err("it waits first");
        assert!(starter.wait().is_some_and(|left| left <= super::TRY_AGAIN));
        assert!(matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)), "nothing ran, and the job is still there");
        starter.waited();
        assert!(starter.start("test", tx, send).is_ok());
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(60)), Ok("ran"));
        assert_eq!(starter.wait(), None);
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

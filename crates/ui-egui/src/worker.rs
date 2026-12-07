//! Background threads started by name. A thread the operating system refuses (its thread limit is
//! reached) is an error the caller handles, not a panic that ends the app (#26214).

/// Start `work` on a thread called `name`, detached. An error when the operating system gives no
/// thread: the caller says so, or goes on without the work.
pub(crate) fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    #[cfg(test)]
    if REFUSE.with(std::cell::Cell::get) {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    std::thread::Builder::new().name(name.into()).spawn(work).map(drop)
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
}

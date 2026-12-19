//! `--profile` and `--profile-out FILE` for `run`, `eval` and `bench-open` (and
//! `SOLIDCRAFT_PROFILE=1` for any command): record where the time goes, the kernel's calls to the
//! commands, print the table to stderr when the command ends (stdout stays the command's JSON)
//! and write the spans as a Chrome trace for chrome://tracing or Perfetto.

use solidcraft_engine::profile;

/// Rows the table prints.
const TOP: usize = 30;

/// Whether the command records a profile because the CLI was asked to ([`start`]). The profiler
/// itself is process-wide and is switched on by others too (each kernel case records its own
/// work), so what follows from the ask alone (a design evaluated rather than opened from the
/// model it keeps) reads this, not whether the profiler happens to be on.
static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether this command records a profile it was asked for (`--profile`, `--profile-out`,
/// `SOLIDCRAFT_PROFILE`), from [`start`] until [`Profiling::finish`].
pub fn asked() -> bool {
    ASKED.load(std::sync::atomic::Ordering::Relaxed)
}

/// For tests: the command records a profile it was asked for while the guard lives, with the
/// profiler left as it is.
#[cfg(test)]
pub(crate) fn asked_for_test() -> impl Drop {
    struct Asked;
    impl Drop for Asked {
        fn drop(&mut self) {
            ASKED.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }
    ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
    Asked
}

/// A recording that prints its table when finished.
pub struct Profiling {
    trace: Option<String>,
}

/// Start recording when `args` (after the command) ask for it, or `SOLIDCRAFT_PROFILE` does.
pub fn start(args: &[String]) -> Result<Option<Profiling>, String> {
    // Refused here: the recording starts before the command reads its options, and would write
    // the first file of a run that is refused.
    if args.iter().filter(|a| *a == "--profile-out").count() > 1 {
        return Err("--profile-out may be given only once".into());
    }
    let trace = match args.iter().position(|a| a == "--profile-out") {
        Some(i) => match args.get(i + 1) {
            Some(f) if !f.starts_with("--") => Some(f.clone()),
            _ => return Err("--profile-out needs a FILE".into()),
        },
        None => None,
    };
    let asked = trace.is_some() || args.iter().any(|a| a == "--profile");
    if !asked && !solidcraft_engine::timing::profile_from_env() {
        return Ok(None);
    }
    if !profile::COMPILED {
        return Err("this solidcraft-cli was built without the profiler (its `profile` feature)".into());
    }
    profile::reset();
    profile::set_enabled(true);
    crate::kernel_library_profiling(true);
    ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(Some(Profiling { trace }))
}

impl Profiling {
    /// Stop recording, print the table on stderr and write the trace.
    pub fn finish(self) -> Result<(), String> {
        profile::set_enabled(false);
        ASKED.store(false, std::sync::atomic::Ordering::Relaxed);
        // Every line of the table ends in a line break, and `note!` adds the last one back.
        solidcraft_engine::note!("{}", profile::report().table(TOP).trim_end_matches('\n'));
        crate::kernel_library_profiling(false);
        for (library, table) in crate::kernel_library_profiles() {
            solidcraft_engine::note!("kernel library {library}, inside it:\n{}", table.trim_end_matches('\n'));
        }
        if let Some(path) = self.trace {
            let mut bytes = Vec::new();
            profile::write_chrome_trace(&mut bytes).map_err(|e| format!("{path}: {e}"))?;
            std::fs::write(&path, bytes).map_err(|e| format!("{path}: {e}"))?;
            solidcraft_engine::note!("profile: trace written to {path} (open it in chrome://tracing or ui.perfetto.dev)");
        }
        Ok(())
    }
}

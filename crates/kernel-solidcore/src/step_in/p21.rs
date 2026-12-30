//! The Part 21 parser is `solidcore-record`'s (re-exported by `solidcore-step`); this reads with the kernel's progress watch.

pub use solidcore_step::p21::{Entity, Exchange, Param};

use std::sync::atomic::{AtomicUsize, Ordering};

struct Watched(std::sync::Arc<dyn crate::watch::Watch>);

impl solidcore_step::p21::Progress for Watched {
    fn cancelled(&self) -> bool {
        self.0.cancelled()
    }
    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        self.0.progress(stage, done, total);
    }
}

/// The largest STEP text [`parse`] reads, in bytes; `solidcraft_io::limits` keeps it at the
/// STEP limit in force (Preferences › General › Largest file to open, or `--max-file-size`), so
/// the parser reads every file the size check let through (#13329).
static MAX_BYTES: AtomicUsize = AtomicUsize::new(solidcore_step::p21::MAX_BYTES);

/// Read STEP texts of up to `bytes` from now on (never less than the parser's default).
pub fn set_max_bytes(bytes: usize) {
    MAX_BYTES.store(bytes.max(solidcore_step::p21::MAX_BYTES), Ordering::Relaxed);
}

/// The largest STEP text [`parse`] reads now.
pub fn max_bytes() -> usize {
    MAX_BYTES.load(Ordering::Relaxed)
}

/// [`solidcore_step::p21::parse`] under the current [`crate::watch`], up to [`max_bytes`]. It
/// doesn't check the memory: a valid file is never refused, on opening or when an import reads
/// its text again on a rebuild. Opening and inserting a file ask [`check_memory`] first, to warn
/// when it may need more than there is (#15588).
pub fn parse(text: &str) -> Result<Exchange, String> {
    let watch = crate::watch::current().map(Watched);
    let watch = watch.as_ref().map(|w| w as &dyn solidcore_step::p21::Progress);
    solidcore_step::p21::parse_with_max_bytes(text, watch, max_bytes()).map_err(String::from)
}

/// Check AP242 uncertainty names on the final export, under the same memory,
/// size and cancellation limits as an import. No topology needs rebuilding.
///
/// # Errors
/// The exchange cannot be checked, declares another edition or fails WR1.
pub fn check_uncertainty(text: &str, expected: crate::Ap242Edition) -> crate::Result<()> {
    checked_export(text, expected, "STEP uncertainty check", uncertainty_names)
}

/// Check Edition 2 records after all PMI and header edits. When requested,
/// check uncertainty names on that same population, with no second parse.
///
/// # Errors
/// A failed or incomplete check must stop delivery.
pub fn check_edition_two(text: &str, check_uncertainty: bool) -> crate::Result<()> {
    checked_export(text, crate::Ap242Edition::Second, "STEP Edition 2 check", |ex, watch| {
        solidcore_step::p21::check_edition_two_records(ex, watch).map_err(crate::KernelError::Failed)?;
        if check_uncertainty {
            uncertainty_names(ex, watch)?;
        }
        Ok(())
    })
}

pub(super) fn uncertainty_findings(ex: &Exchange, cancelled: impl Fn() -> bool) -> crate::Result<Vec<solidcore_record::step::uncertainty::Finding>> {
    solidcore_record::step::uncertainty::check_with(ex, || {
        if cancelled() { Err(crate::watch::cancelled_error("STEP uncertainty check")) } else { Ok(()) }
    })
}

fn uncertainty_names(ex: &Exchange, watch: Option<&dyn solidcore_step::p21::Progress>) -> crate::Result<()> {
    let notes = uncertainty_findings(ex, || watch.is_some_and(|w| w.cancelled()))?;
    if !notes.is_empty() {
        return Err(crate::KernelError::Failed(notes.into_iter().map(|note| note.detail).collect::<Vec<_>>().join("\n")));
    }
    Ok(())
}

fn checked_export(
    text: &str,
    expected: crate::Ap242Edition,
    what: &'static str,
    check: impl FnOnce(&Exchange, Option<&dyn solidcore_step::p21::Progress>) -> crate::Result<()>,
) -> crate::Result<()> {
    use crate::KernelError;
    use solidcore_record::step::protocol;

    let watch = crate::watch::current().map(Watched);
    let watch = watch.as_ref().map(|w| w as &dyn solidcore_step::p21::Progress);
    let ex = solidcore_step::p21::parse_with_budget(text, watch, max_bytes(), memory_to_spare())
        .map_err(|e| KernelError::Failed(format!("{what}: {}", String::from(e))))?;
    let actual = protocol::declared(&ex.schemas).protocol;
    if actual != protocol::Protocol::Ap242(Some(expected)) {
        return Err(KernelError::Failed(format!("{what} expected AP242 edition {}, found {actual}", expected.number())));
    }
    check(&ex, watch)?;
    // The last reading callback can cancel after the parser's last poll.
    if watch.is_some_and(|w| w.cancelled()) {
        return Err(crate::watch::cancelled_error(what));
    }
    Ok(())
}

/// Whether reading a STEP text of `len` bytes fits in [`memory_to_spare`]: the memory it would
/// need and what there is when it doesn't (#15588).
pub fn check_memory(len: usize) -> Result<(), solidcore_step::p21::Error> {
    solidcore_step::p21::check_memory(len, memory_to_spare())
}

/// The memory a STEP import may take: half of the machine's memory (of a container's limit when
/// that is lower): a large file opens without a warning on a machine that can hold it, and on
/// one that can't it opens with a warning naming the memory it needs. Half of the total, not of what the system reports
/// available: that leaves out the caches and compressed memory the system hands back when asked
/// (on a 32 GB Mac it read about 10 GB, and half of it refused a 200 MB file that opens there
/// with 5.5 GB). With no reading of the machine's memory, and in the browser, there is no such
/// limit: the parser's counts still apply.
pub fn memory_to_spare() -> usize {
    if let Some(bytes) = SPARE.with(std::cell::Cell::get) {
        return bytes;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Ok(mut system) = sysinfo::System::new() else {
            return usize::MAX;
        };
        system.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
        share_of(system.total_memory(), system.cgroup_limits().map(|c| c.total_memory))
    }
    #[cfg(target_arch = "wasm32")]
    {
        usize::MAX
    }
}

thread_local! {
    /// [`with_memory_to_spare`]'s figure on this thread.
    static SPARE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Run `f` as if the machine could spare `bytes` for a STEP import, on this thread only: a test
/// of what happens to a file too large for the memory, without a file that large.
pub fn with_memory_to_spare<R>(bytes: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SPARE.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(SPARE.with(|s| s.replace(Some(bytes))));
    f()
}

/// Half of `total`, or of a container's limit when that is lower; no limit when the machine
/// reports no memory at all.
fn share_of(total: u64, container: Option<u64>) -> usize {
    let memory = total.min(container.unwrap_or(u64::MAX));
    if memory == 0 {
        return usize::MAX;
    }
    usize::try_from(memory / 2).unwrap_or(usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_may_take_half_the_machine_s_memory() {
        const GB: u64 = 1 << 30;
        assert_eq!(share_of(32 * GB, None), 16 << 30);
        // A container's lower limit is what counts; a higher one changes nothing.
        assert_eq!(share_of(32 * GB, Some(4 * GB)), 2 << 30);
        assert_eq!(share_of(32 * GB, Some(64 * GB)), 16 << 30);
        // A machine that reports nothing sets no limit.
        assert_eq!(share_of(0, None), usize::MAX);
        assert!(memory_to_spare() > 0);
    }

    /// #15588: a file whose reading would take more than the machine can spare is named with
    /// the memory it needs before it is read; the reporter's 350 MB files read on their 32 GB
    /// machine, and a file at the 512 MB size limit does too. The parse itself never checks, so a
    /// file opened with the warning reads again on a rebuild.
    #[test]
    fn a_step_file_too_large_for_the_memory_is_named_before_it_is_read() {
        let text = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
        assert!(check_memory(text.len()).is_ok());
        let spare = memory_to_spare();
        let len = spare / solidcore_step::p21::PEAK_PER_BYTE + 1;
        match check_memory(len) {
            // A machine that reports no memory sets no limit.
            Ok(()) => assert_eq!(spare, usize::MAX),
            Err(solidcore_step::p21::Error::NeedsMemory { needed, available }) => {
                assert_eq!((needed, available), (len * solidcore_step::p21::PEAK_PER_BYTE, spare));
            }
            Err(other) => panic!("{other}"),
        }
        assert!(parse(text).is_ok());
        let machine = share_of(32 << 30, None);
        for mb in [350usize, 512] {
            assert!((mb << 20) * solidcore_step::p21::PEAK_PER_BYTE <= machine, "{mb} MB");
        }
    }
}

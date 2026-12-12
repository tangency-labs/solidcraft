//! The Hole and Thread commands' reading of a thread, on the document crate's one thread model
//! (`solidcraft_doc::thread_forms`, the kernel's thread service): a series named by its key
//! (`unc`) or the catalogue's name for it (`UNC`), and a designation the service reads, with the
//! sizes to give in a refusal where the service has them. Every size, drill and class is the
//! service's: the commands keep no table of their own.

use solidcraft_doc::thread_forms::{self as forms, ScrewThread, ThreadItem};
use solidcraft_kernel::threads as kernel_threads;

/// The refusal of a Thread call that still names the `form` its series once had.
pub(crate) const FORM_IS_GONE: &str =
    "`form` is gone: give `series` (a series key such as iso_metric_coarse or unc, or the catalogue's name for one)";

/// The series a `series` names: its key as a design saves it (`iso_metric_coarse`, `unc`,
/// `whitworth_bsw`) or the catalogue's name for it (`ISO metric coarse (M)`, `UNC`), in any case.
/// None for any other text.
pub(crate) fn series_named(text: &str) -> Option<ThreadItem> {
    forms::series_from_name(text)
}

/// The refusal for a `series` that names no series.
pub(crate) fn unknown_series(text: &str) -> String {
    let keys: Vec<String> = kernel_threads::items().into_iter().map(|i| forms::series_key(i.item)).collect();
    format!(
        "unknown thread series `{}`: a series key ({}) or the catalogue's name for one (such as `UNC` or `ISO metric coarse (M)`)",
        super::features::brief(text.trim()),
        keys.join(", ")
    )
}

/// The thread `designation` names, as the thread service reads it ([`forms::read_thread`]). For a
/// plain `M<d>` it reads no thread of, the refusal gives the sizes of that diameter to use
/// ([`coarse_pitch_hint`]).
pub(crate) fn read_thread(designation: &str) -> Result<ScrewThread, String> {
    forms::read_thread(designation).map_err(|why| coarse_pitch_hint(designation).unwrap_or(why))
}

/// The thread a tapped hole's designation names, one with an internal side
/// ([`forms::tapped_thread`]), with the hint of [`read_thread`].
pub(crate) fn tapped_thread(designation: &str) -> Result<ScrewThread, String> {
    // A thread the service reads that is no hole's keeps the service's refusal.
    let read = forms::read_thread(designation).is_ok();
    forms::tapped_thread(designation).map_err(|why| if read { why } else { coarse_pitch_hint(designation).unwrap_or(why) })
}

/// Whether `thread` is of the series a call asked for; the refusal names both, as the thread's
/// evaluation does.
pub(crate) fn check_series(thread: &ScrewThread, asked: ThreadItem, designation: &str) -> Result<(), String> {
    if thread.series == asked {
        return Ok(());
    }
    Err(format!("`{}` is a {} thread, not {}", designation.trim(), forms::series_name(thread.series), forms::series_name(asked)))
}

/// For a plain `M<d>` the service reads no thread of (a diameter with no coarse pitch, such as
/// M28): the two coarsest sizes the ISO metric fine series lists at that major diameter (the
/// thread service's [`kernel_threads::sizes_at`]), to give instead, under the nominal the service
/// writes for them (`M28`). None for any other text, and for a diameter that series has no size of.
pub(crate) fn coarse_pitch_hint(designation: &str) -> Option<String> {
    let number = designation.trim().strip_prefix(['M', 'm'])?.trim();
    // The diameter as typed, to the micrometre.
    let diameter = number.parse::<f64>().ok().filter(|d| d.is_finite() && *d > 0.0 && *d <= 1e4).map(|d| (d * 1000.0).round() / 1000.0)?;
    let sizes: Vec<String> = kernel_threads::sizes_at(ThreadItem::IsoMetricFine, diameter).into_iter().take(2).collect();
    let nominal = kernel_threads::find(sizes.first()?).ok()?.nominal;
    Some(format!("{nominal} has no coarse ISO pitch: give one, e.g. {}", sizes.join(" or ")))
}

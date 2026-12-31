//! What a kernel can't build of a design, kept beside the reused imports ([`super::file::import_cache`])
//! so that no later opening finds it out again: a save keeps it in the design
//! ([`solidcraft_doc::kernel_stamp::KeptOnSolidcore`]), and this also where nothing was saved. Kept by
//! the design as it was opened and by the versions of the kernel and of the program.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solidcraft_doc::Document;
use solidcraft_doc::kernel_stamp::{Finding, InsteadOf};
use solidcraft_kernel::ImportStore;
use solidcraft_kernel::held_kernel::WorkKernel;

#[derive(Serialize, Deserialize)]
struct Answer {
    steps: Vec<Finding>,
    bodies: Vec<Finding>,
}

/// The store and the key in it for `opened` on `kernel`; `None` for a kernel that gives no version.
fn place(kernel: &WorkKernel, opened: &Document) -> Option<(std::sync::Arc<dyn ImportStore>, String)> {
    let store = super::file::import_cache()?.within("kernel-answers").step_store()?;
    let of = serde_json::to_vec(&(kernel.name(), kernel.version()?, opened)).ok()?;
    let key = Sha256::digest(&of).iter().map(|byte| format!("{byte:02x}")).collect();
    Some((store, key))
}

/// Whether what `found` says of `opened` holds for `now`: nothing up to that step was changed, nor
/// anything else its build reads. A step added since brings parameters of its own, after the others.
fn untouched(opened: &Document, now: &Document, found: &Finding) -> bool {
    let up_to = |doc: &Document| doc.features.iter().position(|f| f.id == found.feature);
    let Some(last) = up_to(now).filter(|last| up_to(opened) == Some(*last)) else { return false };
    let settings = |doc: &Document| (doc.marker, doc.certify_geometry);
    now.params.starts_with(&opened.params)
        && now.text_params.starts_with(&opened.text_params)
        && now.units == opened.units
        && settings(now) == settings(opened)
        && now.links == opened.links
        && now.configs == opened.configs
        && now.sheet == opened.sheet
        && now.plastic == opened.plastic
        && now.occurrences == opened.occurrences
        && now.assembly == opened.assembly
        && now.body_offsets == opened.body_offsets
        && now.features.iter().zip(&opened.features).take(last + 1).all(|(a, b)| a == b)
}

/// What is known of `now`, `opened` with the changes since: something `kernel` can't build that they
/// left as it was. `None` where only a build can tell.
pub(super) fn of(kernel: &WorkKernel, opened: &Document, now: &Document) -> Option<InsteadOf> {
    let (store, key) = place(kernel, opened)?;
    let Answer { mut steps, mut bodies } = serde_json::from_slice(&store.read(&key)?).ok()?;
    steps.retain(|found| untouched(opened, now, found));
    bodies.retain(|found| untouched(opened, now, found));
    (!steps.is_empty() || !bodies.is_empty()).then(|| InsteadOf { kernel: kernel.name(), version: kernel.version(), known: true, steps, bodies })
}

/// Keeps what of `found`, in `now`, is so in `opened` too.
pub(super) fn keep(kernel: &WorkKernel, opened: &Document, now: &Document, found: &InsteadOf) {
    let here = |of: &[Finding]| of.iter().filter(|found| untouched(opened, now, found)).cloned().collect::<Vec<_>>();
    let answer = Answer { steps: here(&found.steps), bodies: here(&found.bodies) };
    if answer.steps.is_empty() && answer.bodies.is_empty() {
        return;
    }
    if let Some((store, key)) = place(kernel, opened)
        && let Ok(text) = serde_json::to_vec(&answer)
    {
        store.write(&key, &text);
    }
}

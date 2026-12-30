//! Which kernel a design opens on. Where designs have a kernel of their own
//! (`solidcraft_kernel::held_kernel::for_designs`), a design opens on it if it builds there whole,
//! else whole on solidcore: a design runs on one kernel, never on both. It then says what the kernel
//! can't build ([`RunsOn::instead_of`]). No build we ship names such a kernel.

use solidcraft_doc::kernel_stamp::{CantBuild, InsteadOf, RunsOn};
use solidcraft_doc::{Document, Model, SavedModel};
use solidcraft_kernel::held_kernel::{WorkKernel, for_designs, route_for_a_cache};

use crate::Session;

/// What an open reads and builds of a design, before it takes a session's place.
pub(super) trait Built {
    fn design(&mut self) -> &mut Session;
}

impl Built for Session {
    fn design(&mut self) -> &mut Session {
        self
    }
}

impl<T> Built for (Session, T) {
    fn design(&mut self) -> &mut Session {
        &mut self.0
    }
}

/// `open`, which reads and builds a design on the kernel it is given, on the one the design is to run
/// on. It is run a second time, on solidcore, where a step fails on the designs' kernel. The design
/// stays on that kernel all the same if
/// - it was last saved there: a step that fails is a failed step, as any other, or
/// - no step that fails there builds on solidcore: that one has nothing more to show.
///
/// # Errors
/// What `open` says: on solidcore's word where both were asked.
pub(super) fn on_its_kernel<T: Built, E>(mut open: impl FnMut(RunsOn) -> Result<T, E>) -> Result<T, E> {
    let run = |on: RunsOn, open: &mut dyn FnMut(RunsOn) -> Result<T, E>| on.clone().run(|| open(on));
    let Some(kernel) = for_designs() else { return run(RunsOn::default(), &mut open) };
    let name = kernel.name();
    let mut there = run(RunsOn::only(kernel), &mut open)?;
    let design = there.design();
    let steps = failing(&design.model);
    if steps.is_empty() || design.doc.kernel.as_ref().is_some_and(|saved| saved.is_first(name)) || solidcraft_doc::progress::cancelled() {
        return Ok(there);
    }
    let mut here = run(RunsOn::only(WorkKernel::solidcore()), &mut open)?;
    let design = here.design();
    let mut runs_on = design.doc.runs_on.clone();
    if !instead(&design.model, &mut runs_on, name, steps) {
        return Ok(there);
    }
    design.opened_on(runs_on);
    Ok(here)
}

/// [`on_its_kernel`] for `doc`, already read. One that has a kernel of its own, as a linked design has
/// its assembly's, is opened there and nowhere else. `saved`, read on the kernels of this thread, is
/// left out on any other: its bodies are theirs.
pub(super) fn already_read<T: Built>(doc: Document, saved: Option<&SavedModel>, open: impl Fn(Document, Option<&SavedModel>) -> T) -> T {
    if doc.runs_on.name().is_some() || for_designs().is_none() {
        return open(doc, saved);
    }
    let read_on = route_for_a_cache();
    let built = on_its_kernel(|on| {
        let saved = saved.filter(|_| route_for_a_cache() == read_on);
        Ok::<T, std::convert::Infallible>(open(Document { runs_on: on, ..doc.clone() }, saved))
    });
    match built {
        Ok(built) => built,
        Err(never) => match never {},
    }
}

/// The steps that failed in `model`, on the kernel it was built on.
pub(super) fn failing(model: &Model) -> Vec<CantBuild> {
    let failed = model.results.iter().filter(|r| !r.skipped);
    failed.filter_map(|r| Some(CantBuild { feature: r.id, name: r.name.clone(), why: r.error.clone()? })).collect()
}

/// Whether the design built on solidcore, as `model`, is the one to open, as it builds one of the
/// `steps` that `kernel` can't: its `runs_on` then says which.
pub(super) fn instead(model: &Model, runs_on: &mut RunsOn, kernel: &'static str, mut steps: Vec<CantBuild>) -> bool {
    let still: std::collections::BTreeSet<u64> = failing(model).into_iter().map(|step| step.feature).collect();
    steps.retain(|step| !still.contains(&step.feature));
    let takes = !steps.is_empty();
    if takes {
        *runs_on = RunsOn::solidcore_instead(InsteadOf { kernel, steps });
    }
    takes
}

//! Which kernel a design opens on. Where designs have a kernel of their own
//! (`solidcraft_kernel::held_kernel::for_designs`), a design opens on it if it comes out there as it
//! was saved, else whole on solidcore: a design runs on one kernel, never on both. It then says what
//! the kernel can't build or gives another shape ([`RunsOn::instead_of`]). No build we ship names such a kernel.

use std::borrow::Borrow;
use std::collections::BTreeSet;

use solidcraft_doc::kernel_stamp::{Finding, InsteadOf, KeptOnSolidcore, RunsOn};
use solidcraft_doc::progress::cancelled;
use solidcraft_doc::{Document, Model, SavedModel};
use solidcraft_kernel::held_kernel::{WorkKernel, for_designs, route_for_a_cache};

use super::open_saved_model::shapes_other_than;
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
/// on. It is run a second time, on solidcore, where a step fails on the designs' kernel or a body comes
/// out otherwise than in `saved`, the model solidcore left in the design's file, or than solidcore builds
/// it where there is no such model. The design stays on
/// the designs' kernel all the same if it was last saved there, and a step that fails on both kernels
/// is no reason to leave it. One the design says it can't be built on (`known`) is not tried.
///
/// # Errors
/// What `open` says: on solidcore's word where both were asked.
pub(super) fn on_its_kernel<T: Built, E, S: Borrow<SavedModel>>(
    known: impl FnOnce() -> Option<KeptOnSolidcore>,
    saved: impl Fn() -> Option<S>,
    mut open: impl FnMut(RunsOn) -> Result<T, E>,
) -> Result<T, E> {
    let run = |on: RunsOn, open: &mut dyn FnMut(RunsOn) -> Result<T, E>| on.clone().run(|| open(on));
    let Some(kernel) = for_designs() else { return run(RunsOn::default(), &mut open) };
    if let Some(instead) = known().and_then(|known| known.of_kernel(&kernel)) {
        let mut here = run(RunsOn::solidcore_instead(instead), &mut open)?;
        let design = here.design();
        let named = design.doc.runs_on.naming_the_steps_of(&design.doc);
        design.opened_on(named);
        return Ok(here);
    }
    let mut there = run(RunsOn::only(kernel.clone()), &mut open)?;
    let design = there.design();
    let Some(trial) = Trial::of(&kernel, &design.doc, &design.model, &saved) else { return Ok(there) };
    let mut here = run(RunsOn::only(WorkKernel::solidcore()), &mut open)?;
    let design = there.design();
    let Some(runs_on) = trial.settle(&here.design().model, &design.doc, &design.model, &saved) else { return Ok(there) };
    here.design().opened_on(runs_on);
    Ok(here)
}

/// A design built on the designs' kernel that solidcore has to build too: what that kernel can't do of
/// it, or nothing where only solidcore's build can tell.
pub(super) struct Trial(InsteadOf);

impl Trial {
    /// Of `doc`, built as `model` on `kernel`; `None` where the design stays there. A design whose
    /// shapes there is nothing to compare with (no saved model, a signed file, a model too old or saved
    /// while its checks ran) is built on solidcore as well, and so is one whose open was cancelled.
    pub(super) fn of<S: Borrow<SavedModel>>(kernel: &WorkKernel, doc: &Document, model: &Model, saved: impl Fn() -> Option<S>) -> Option<Trial> {
        if doc.kernel.as_ref().is_some_and(|saved| saved.is_first(kernel.name())) {
            return None;
        }
        let trial = |steps, bodies| Some(Trial(InsteadOf { kernel: kernel.name(), version: kernel.version(), known: false, steps, bodies }));
        if cancelled() {
            return trial(Vec::new(), Vec::new());
        }
        let steps = failing(model);
        if !steps.is_empty() {
            return trial(steps, Vec::new());
        }
        match other_shapes(doc, model, saved) {
            Some(bodies) if bodies.is_empty() => None,
            bodies => trial(steps, bodies.unwrap_or_default()),
        }
    }

    /// What the design runs on once solidcore built it, as `here`; `None` where it stays on the
    /// designs' kernel, on which it is `doc`, built as `there`. Cancelled, neither build is whole and
    /// nothing is known of the kernel: the design runs on solidcore, and the next open tries again.
    pub(super) fn settle<S: Borrow<SavedModel>>(self, here: &Model, doc: &Document, there: &Model, saved: impl Fn() -> Option<S>) -> Option<RunsOn> {
        if cancelled() {
            return Some(RunsOn::only(WorkKernel::solidcore()));
        }
        let Trial(mut instead) = self;
        let still: BTreeSet<u64> = failing(here).into_iter().map(|step| step.feature).collect();
        instead.steps.retain(|step| !still.contains(&step.feature));
        if instead.steps.is_empty() && instead.bodies.is_empty() {
            instead.bodies = other_shapes(doc, there, saved).unwrap_or_else(|| {
                let built = here.results.iter().filter(|r| !r.skipped && r.error.is_none()).map(|r| r.id).collect();
                WorkKernel::solidcore().run(|| shapes_other_than((&here.state(), &built), there, doc))
            });
        }
        (!instead.steps.is_empty() || !instead.bodies.is_empty()).then(|| RunsOn::solidcore_instead(instead))
    }
}

/// [`on_its_kernel`] for a window, which shows the design as soon as it can: on solidcore, as it was
/// saved, with the designs' kernel to build it on beside the window ([`super::kernel_trial`]). A design
/// saved on that kernel, or said not to build there, opens where it belongs, with nothing left to build.
///
/// # Errors
/// What `open` says.
pub(super) fn shown_first<T: Built, E>(path: &str, mut open: impl FnMut(RunsOn) -> Result<T, E>) -> Result<(T, Option<WorkKernel>), E> {
    let known = || solidcraft_io::read_kept_on_solidcore(path);
    // The page has one thread: no build runs beside it.
    let beside = for_designs().filter(|kernel| {
        !cfg!(target_arch = "wasm32")
            && known().and_then(|known| known.of_kernel(kernel)).is_none()
            && !solidcraft_io::read_design_kernel(path).is_some_and(|saved| saved.is_first(kernel.name()))
    });
    let Some(kernel) = beside else { return Ok((on_its_kernel(known, || kept_in(path), open)?, None)) };
    let on = RunsOn::only(WorkKernel::solidcore());
    Ok((on.clone().run(|| open(on))?, Some(kernel)))
}

/// What a design solidcore built as `here` runs on, where it can't move to `kernel`, on which it is
/// `doc`, built as `there`; `None` where it can.
pub(super) fn instead_of_moving(kernel: &WorkKernel, doc: &Document, there: &Model, here: &Model) -> Option<RunsOn> {
    let steps = failing(there);
    let trial = Trial(InsteadOf { kernel: kernel.name(), version: kernel.version(), known: false, steps, bodies: Vec::new() });
    trial.settle(here, doc, there, || None::<SavedModel>)
}

/// The steps that failed in `model`, on the kernel it was built on.
pub(super) fn failing(model: &Model) -> Vec<Finding> {
    let failed = model.results.iter().filter(|r| !r.skipped);
    failed.filter_map(|r| Some(Finding { feature: r.id, name: r.name.clone(), why: r.error.clone()? })).collect()
}

/// The bodies of `doc`, built as `model`, that solidcore saved with another shape; `None` where it left
/// nothing to compare with. `saved` is read, and both are measured, as solidcore's work: it decides no
/// shape.
fn other_shapes<S: Borrow<SavedModel>>(doc: &Document, model: &Model, saved: impl Fn() -> Option<S>) -> Option<Vec<Finding>> {
    WorkKernel::solidcore().run(|| super::open_saved_model::other_shapes(saved()?.borrow(), model, doc))
}

/// The model solidcore left in the design file at `path`, for [`on_its_kernel`].
pub(super) fn kept_in(path: &str) -> Option<SavedModel> {
    solidcraft_io::read_kept_model(&solidcraft_io::read_container_bytes(path)?)
}

/// [`Session::opened_from_text`].
pub(crate) fn opened_from_text(doc: Document, validation: solidcraft_kernel::Validation) -> Session {
    already_read(doc, None, |doc, saved| Session::opened_validating(doc, saved, validation))
}

/// [`on_its_kernel`] for `doc`, already read. One that has a kernel of its own, as a linked design has
/// its assembly's, is opened there and nowhere else. `saved`, read on the kernels of this thread, is
/// left out on any other: its bodies are theirs.
pub(super) fn already_read<T: Built>(doc: Document, saved: Option<&SavedModel>, open: impl Fn(Document, Option<&SavedModel>) -> T) -> T {
    if doc.runs_on.name().is_some() || for_designs().is_none() {
        return open(doc, saved);
    }
    let read_on = route_for_a_cache();
    let solidcores = || saved.filter(|_| read_on.is_none());
    let known = || doc.kept_on_solidcore.clone();
    let built = on_its_kernel(known, solidcores, |on| {
        let saved = saved.filter(|_| route_for_a_cache() == read_on);
        Ok::<T, std::convert::Infallible>(open(Document { runs_on: on, ..doc.clone() }, saved))
    });
    match built {
        Ok(built) => built,
        Err(never) => match never {},
    }
}

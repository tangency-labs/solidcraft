//! Which kernel a design opens on. Where designs have a kernel of their own
//! (`solidcraft_kernel::held_kernel::for_designs`), a design opens on it if it comes out there as it
//! was saved, else whole on solidcore: a design runs on one kernel, never on both. It then says what
//! the kernel can't build or gives another shape ([`RunsOn::instead_of`]). No build we ship names such a kernel.

use std::borrow::Borrow;
use std::collections::BTreeSet;

use solidcraft_doc::kernel_stamp::{Finding, InsteadOf, RunsOn, leaves_steps_out};
use solidcraft_doc::progress::cancelled;
use solidcraft_doc::{Document, Model, SavedModel};
use solidcraft_io::SavedOn;
use solidcraft_kernel::held_kernel::{WorkKernel, for_designs, route_for_a_cache};

use super::open_saved_model::{shapes_other_than, sketches_elsewhere};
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

/// Whether a design saved on solidcore is tried on the designs' own kernel. With `false` it stays on
/// solidcore, as it was saved, and nothing is built twice, beside the window or before it: only new designs
/// and those saved on that kernel run there. Decided here for a release, for every way to open a design.
const OLD_DESIGNS_ARE_TRIED: bool = true;

#[cfg(test)]
thread_local!(static OLD_DESIGNS_STAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// `f`, with the designs saved on solidcore staying there whatever [`OLD_DESIGNS_ARE_TRIED`] says.
#[cfg(test)]
pub(crate) fn with_old_designs_staying<R>(f: impl FnOnce() -> R) -> R {
    let before = OLD_DESIGNS_STAY.with(|stay| stay.replace(true));
    let out = f();
    OLD_DESIGNS_STAY.with(|stay| stay.set(before));
    out
}

fn old_designs_are_tried() -> bool {
    #[cfg(test)]
    if OLD_DESIGNS_STAY.with(std::cell::Cell::get) {
        return false;
    }
    OLD_DESIGNS_ARE_TRIED
}

/// What a design saved on `saved` opens on, where `kernel`, the designs' own, is not tried: solidcore,
/// because the design says that it can't be built there, or because old designs aren't tried.
pub(super) fn untried(kernel: &WorkKernel, saved: SavedOn) -> Option<RunsOn> {
    if let Some(instead) = saved.kept_on_solidcore.and_then(|kept| kept.of_kernel(kernel)) {
        return Some(RunsOn::solidcore_instead(instead));
    }
    let its_own = saved.kernel.is_some_and(|saved| saved.is_first(kernel.name()));
    (!its_own && !old_designs_are_tried()).then(|| RunsOn::only(WorkKernel::solidcore()))
}

/// `open`, which reads and builds a design on the kernel it is given, on the one the design is to run
/// on. It is run a second time, on solidcore, where a step fails on the designs' kernel or a body or sketch comes
/// out otherwise than in `saved`, the model solidcore left in the design's file, or than solidcore builds
/// it where there is no such model. The design stays on
/// the designs' kernel all the same if it was last saved there, and a step that fails on both kernels
/// is no reason to leave it. By what the design was `saved_on` it may not be tried at all ([`untried`]).
///
/// # Errors
/// What `open` says: on solidcore's word where both were asked.
pub(super) fn on_its_kernel<T: Built, E, S: Borrow<SavedModel>>(
    saved_on: impl FnOnce() -> SavedOn,
    saved: impl Fn() -> Option<S>,
    mut open: impl FnMut(RunsOn) -> Result<T, E>,
) -> Result<T, E> {
    let run = |on: RunsOn, open: &mut dyn FnMut(RunsOn) -> Result<T, E>| on.clone().run(|| open(on));
    let Some(kernel) = for_designs() else { return run(RunsOn::default(), &mut open) };
    if let Some(on) = untried(&kernel, saved_on()) {
        let mut here = run(on, &mut open)?;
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
    /// while its checks ran) is built on solidcore as well, and so is one whose open was cancelled or that
    /// leaves steps out.
    pub(super) fn of<S: Borrow<SavedModel>>(kernel: &WorkKernel, doc: &Document, model: &Model, saved: impl Fn() -> Option<S>) -> Option<Trial> {
        if doc.kernel.as_ref().is_some_and(|saved| saved.is_first(kernel.name())) {
            return None;
        }
        let trial = |steps, bodies| Some(Trial(InsteadOf { kernel: kernel.name(), version: kernel.version(), known: false, steps, bodies }));
        if cancelled() || leaves_steps_out(doc) {
            return trial(Vec::new(), Vec::new());
        }
        let steps = failing(model);
        if !steps.is_empty() {
            return trial(steps, Vec::new());
        }
        match other_shapes(doc, model, saved) {
            Some([bodies, sketches]) if bodies.is_empty() && sketches.is_empty() => None,
            // Of a sketch only solidcore's build can tell whether it is the kernel that put it elsewhere.
            others => trial(steps, others.map(|[bodies, _]| bodies).unwrap_or_default()),
        }
    }

    /// What the design runs on once solidcore built it, as `here`; `None` where it stays on the
    /// designs' kernel, on which it is `doc`, built as `there`. Cancelled, neither build is whole and
    /// nothing is known of the kernel: the design runs on solidcore, and the next open tries again. So does
    /// one that leaves steps out: nobody could say later that one of those came out otherwise.
    pub(super) fn settle<S: Borrow<SavedModel>>(self, here: &Model, doc: &Document, there: &Model, saved: impl Fn() -> Option<S>) -> Option<RunsOn> {
        if cancelled() || leaves_steps_out(doc) {
            return Some(RunsOn::only(WorkKernel::solidcore()));
        }
        let Trial(mut instead) = self;
        let still: BTreeSet<u64> = failing(here).into_iter().map(|step| step.feature).collect();
        instead.steps.retain(|step| !still.contains(&step.feature));
        if instead.steps.is_empty() && instead.bodies.is_empty() {
            instead.bodies = other_shapes(doc, there, saved).map(|[bodies, _]| bodies).unwrap_or_else(|| {
                let built = here.results.iter().filter(|r| !r.skipped && r.error.is_none()).map(|r| r.id).collect();
                WorkKernel::solidcore().run(|| shapes_other_than((&here.state(), &built), there, doc))
            });
            if instead.bodies.is_empty() {
                instead.steps = sketches_elsewhere(&here.state(), &there.state(), doc);
            }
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
    let saved_on = || SavedOn::at(path);
    // The page has one thread: no build runs beside it.
    let beside = for_designs().filter(|kernel| {
        !cfg!(target_arch = "wasm32") && {
            let saved = saved_on();
            !saved.kernel.as_ref().is_some_and(|saved| saved.is_first(kernel.name())) && untried(kernel, saved).is_none()
        }
    });
    let Some(kernel) = beside else { return Ok((on_its_kernel(saved_on, || kept_in(path), open)?, None)) };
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

/// The bodies of `doc`, built as `model`, that solidcore saved with another shape, and the sketches it
/// saved elsewhere; `None` where it left
/// nothing to compare with. `saved` is read, and both are measured, as solidcore's work: it decides no
/// shape.
fn other_shapes<S: Borrow<SavedModel>>(doc: &Document, model: &Model, saved: impl Fn() -> Option<S>) -> Option<[Vec<Finding>; 2]> {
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
    let saved_on = || SavedOn { kept_on_solidcore: doc.kept_on_solidcore.clone(), kernel: doc.kernel.clone() };
    let built = on_its_kernel(saved_on, solidcores, |on| {
        let saved = saved.filter(|_| route_for_a_cache() == read_on);
        Ok::<T, std::convert::Infallible>(open(Document { runs_on: on, ..doc.clone() }, saved))
    });
    match built {
        Ok(built) => built,
        Err(never) => match never {},
    }
}

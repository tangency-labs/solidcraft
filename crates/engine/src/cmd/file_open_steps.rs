//! Opening a design a feature at a time, for a caller that must keep doing other work while a
//! large design is read: the web app has one thread, which has to keep drawing frames (and offer
//! Cancel) meanwhile (#10198). [`OpenSteps::start`] reads the file, [`OpenSteps::step`] evaluates
//! the next feature of its timeline, and [`OpenSteps::finish`] puts the design in the session's
//! place as `doc.open` does. The result is the same design, evaluated the same way: each step
//! moves a copy's history marker one feature on, so the evaluation reuses every result before it.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::kernel_stamp::RunsOn;
use solidcraft_doc::{Document, FeatureKind, Model, Visibility};
use solidcraft_kernel::held_kernel::{WorkKernel, for_designs};

use super::super::open_on_kernel::{Trial, kept_in};
use super::{OpenChecks, OpenedEvaluation, opened_design, read_design};
use crate::params::bool_;
use crate::{Result, Session};

/// A design file being opened ([`OpenSteps::start`]).
pub struct OpenSteps {
    path: String,
    read_only: bool,
    disk: Option<solidcraft_io::design_lock::FileStamp>,
    /// The design as the session will hold it, its history marker moved to `next` meanwhile.
    doc: Arc<Document>,
    /// The history marker the design was saved with.
    marker: Option<usize>,
    visibility: Visibility,
    model: Model,
    /// Features evaluated so far, and where evaluation stops (the saved marker, or the end).
    next: usize,
    stop: usize,
    /// The model came from the file and needs no evaluation.
    adopted: bool,
    /// Signature and link checks run on the open worker.
    checked: OpenChecks,
    /// What reading the bodies of linked designs said, of a design saved without them.
    linked: Vec<String>,
    /// Which linked design files the open may read.
    which: super::super::component_link::LinkedRead,
    /// Whether the design's saves keep the bodies of linked designs ([`Session::linked_bodies`]).
    linked_bodies: bool,
    /// The design as a model cache another build computed has it, to show while it is
    /// evaluated here ([`Self::take_provisional`]).
    provisional: Option<Session>,
    /// That cache, which the design keeps where its rebuild here differs from it
    /// (`open_saved_model`).
    stale: Option<solidcraft_doc::SavedModel>,
    /// The model this build kept when it last rebuilt the design, or where it keeps the one this
    /// open evaluates ([`OpenedEvaluation`]).
    kept: Option<OpenedEvaluation>,
    /// The model another build saved, taken as the design's: rebuilt beside the window once the
    /// design is open ([`Session::settle_recheck`]).
    taken: Option<solidcraft_doc::SavedModel>,
    /// The model is one an earlier build kept here: rebuilt beside the window too.
    kept_stale: bool,
    /// The file's own model where a kept one is taken: it says how the design's pieces were named
    /// ([`super::super::piece_names`]). The kept one doesn't: the build that kept it may have guessed.
    names: Option<solidcraft_doc::SavedModel>,
    /// What to read the design with again, on solidcore, if the designs' own kernel can't build it
    /// ([`super::super::open_on_kernel`]). `None` where it stays on the kernel it is on.
    again: Option<(Value, solidcraft_kernel::Validation, WorkKernel)>,
    /// The design as that kernel builds it, and what it can't do of it, while solidcore builds it.
    there: Option<(Box<OpenSteps>, Trial)>,
    /// Why the design could not be read again for solidcore: the open fails with it, as `doc.open`
    /// does, and does not leave the design on a kernel that can't build it.
    failed: Option<crate::EngineError>,
}

impl OpenSteps {
    /// Read the design file `doc.open` would open with parameters `p`, without evaluating it.
    /// `None` when `p` names a file `doc.open` reads in another way (a CAD, mesh or drawing file,
    /// or a point cloud), or asks for something only those take: run `doc.open` for it.
    ///
    /// The design is evaluated on the kernel designs run on, and again on solidcore where that one
    /// can't build it, as `doc.open` does it.
    pub fn start(p: &Value, validation: solidcraft_kernel::Validation) -> Result<Option<OpenSteps>> {
        let Some(kernel) = for_designs() else { return Self::start_on(p, validation, RunsOn::default()) };
        let known = p.get("path").and_then(Value::as_str).and_then(solidcraft_io::read_kept_on_solidcore);
        if let Some(instead) = known.and_then(|known| known.of_kernel(&kernel)) {
            let mut steps = Self::start_on(p, validation, RunsOn::solidcore_instead(instead))?;
            if let Some(steps) = &mut steps {
                let named = steps.doc.runs_on.naming_the_steps_of(&steps.doc);
                Arc::make_mut(&mut steps.doc).runs_on = named;
            }
            return Ok(steps);
        }
        let mut steps = Self::start_on(p, validation, RunsOn::only(kernel.clone()))?;
        if let Some(steps) = &mut steps {
            steps.again = Some((p.clone(), validation, kernel));
            steps.settle_kernel()?;
        }
        Ok(steps)
    }

    fn start_on(p: &Value, validation: solidcraft_kernel::Validation, on: RunsOn) -> Result<Option<OpenSteps>> {
        on.clone().run(|| Self::read_on(p, validation, on))
    }

    /// Once every feature is evaluated: where some fail on the designs' own kernel, the design is read
    /// again to be evaluated on solidcore; once it is, the one of the two that stays is this one.
    fn settle_kernel(&mut self) -> Result<()> {
        while self.done() {
            if let Some((mut there, trial)) = self.there.take() {
                match trial.settle(&self.model, &there.doc, &there.model, || kept_in(&self.path)) {
                    Some(runs_on) => Arc::make_mut(&mut self.doc).runs_on = runs_on,
                    None => std::mem::swap(self, &mut *there),
                }
                return Ok(());
            }
            let Some((p, validation, kernel)) = self.again.take() else { return Ok(()) };
            let trial = Trial::of(&kernel, &self.doc, &self.model, || kept_in(&self.path));
            let Some(trial) = trial else { return Ok(()) };
            let Some(here) = Self::start_on(&p, validation, RunsOn::only(WorkKernel::solidcore()))? else { return Ok(()) };
            self.there = Some((Box::new(std::mem::replace(self, here)), trial));
        }
        Ok(())
    }

    fn read_on(p: &Value, validation: solidcraft_kernel::Validation, on: RunsOn) -> Result<Option<OpenSteps>> {
        let Some(path) = p.get("path").and_then(Value::as_str) else { return Ok(None) };
        let other = solidcraft_io::is_step_path(path)
            || solidcraft_io::is_mesh_path(path)
            || solidcraft_io::is_point_cloud_path(path)
            || super::super::drawing_import_command(path).is_some()
            || ["body_index", "names", "up"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
        if other || path.trim().is_empty() || path.len() >= 4096 {
            return Ok(None);
        }
        let read_only = bool_(p, "read_only").unwrap_or(false);
        let verify = bool_(p, "verify").unwrap_or(false);
        // One reading of the file gives the document, the model, whether it is signed, its
        // provenance records and the signature check, so all describe the same bytes.
        // Opened in steps for a window: a signed file's model is read to show.
        let (mut file, mut unread) = read_design(&mut Session::default(), path, verify, true)?;
        let disk = file.disk;
        let (mut doc, saved, chain) = (file.doc, file.model, file.chain);
        doc.runs_on = on;
        // A file with provenance must not adopt its excluded cache: the shield would then vouch
        // for geometry the signature does not cover.
        let signed = file.signed;
        // The app's open: another build's model is taken as it is, as a window's `doc.open` takes it.
        let has_model = saved.is_some() || signed || !super::reuse_kept(p)?;
        let checked = OpenChecks {
            report: if verify { file.report } else { None },
            chain: chain.clone(),
            link_warning: super::super::design_link::component_link_open_warning(&doc, path),
        };
        let which = super::super::component_link::LinkedRead::read(p, "doc.open")?;
        let linked = super::restore_linked_inputs(&mut doc, Some(path), validation, which);
        let mut kept = OpenedEvaluation::find(path, file.content.as_deref(), has_model, true, &mut doc, validation);
        let kept_stale = kept.as_ref().is_some_and(|k| k.model.is_some() && !k.current);
        let saved = saved.or_else(|| kept.as_mut().and_then(|k| k.model.take()));
        let reused = kept.is_some() && saved.is_some();
        // The file's cache from another build is neither taken, shown nor compared with a kept
        // model taken: it is read only otherwise (#29815).
        // Or for the names it has the pieces of the design's joins under (#37253), and for which steps
        // it says enough of (#19163).
        if !reused || doc.pieces_named_before || doc.rounds_named_before || doc.has_active_unsettled_unstitch() || !doc.unsure_picks.is_empty() {
            super::read_stale(&mut file.stale, &mut unread);
        }
        let names = if reused { file.stale.take() } else { None };
        // Another build's saved model is taken as it is, as a window's `doc.open` takes it.
        let taken = !signed && saved.is_none() && file.stale.is_some() && super::stale_model_taken();
        let (saved, file_stale, taken) = if taken { (None, None, file.stale) } else { (saved, file.stale, None) };
        // A cache another build computed is shown while the design is evaluated, as `doc.open`
        // gives it; for a signed file, whose signature does not cover a cache, the cache it keeps
        // is only shown so.
        let provisional = match file_stale.as_ref().filter(|_| !file.signed && !reused) {
            Some(stale) => Session::provisional_from(doc.clone(), stale),
            None => file.shown.as_ref().and_then(|shown| Session::provisional_showing(doc.clone(), shown)),
        };
        let provisional = provisional.map(|provisional| {
            let mut provisional = provisional.located_with(Some(path), chain.clone());
            provisional.disk = disk;
            provisional
        });
        // A kept model was kept only where the rebuild matched the stale model: nothing to compare.
        // Nor with a model saved while its checks ran ([`solidcraft_doc::SavedModel::is_unchecked`]).
        let stale = file_stale.filter(|m| !file.signed && !reused && !m.is_unchecked());
        let linked_bodies = !std::mem::take(&mut doc.linked_bodies_left_out);
        // What `Session::opened` does before it evaluates.
        solidcraft_io::vfs::install_checks();
        let visibility = doc.take_visibility();
        let doc = Arc::new(doc);
        let marker = doc.marker;
        let stop = marker.unwrap_or(usize::MAX).min(doc.features.len());
        // A model saved under another check mode holds that mode's results: evaluated again.
        let adopted = if signed {
            None
        } else if taken.is_some() || kept_stale {
            // Another build's model, taken as it is (its fingerprints are that build's).
            saved
                .as_ref()
                .or(taken.as_ref())
                .filter(|_| solidcraft_geom::env::var_os("NO_MODEL_CACHE").is_none())
                .and_then(|model| Model::adopt_from_another_build(&doc, model).ok())
                .filter(|model| model.validation() == validation && model.heals() == solidcraft_kernel::heals_tolerance_defects())
        } else {
            Session::saved_model(&doc, saved.as_ref()).filter(|model| model.validation() == validation)
        };
        let steps = OpenSteps {
            path: path.to_string(),
            read_only,
            disk,
            doc,
            marker,
            visibility,
            next: if adopted.is_some() { stop } else { 0 },
            stop,
            adopted: adopted.is_some(),
            model: adopted.unwrap_or_else(|| under(validation)),
            checked,
            linked,
            which,
            linked_bodies,
            provisional,
            stale,
            // Settlement can update a model this build kept with old cap names.
            kept: kept.filter(|_| !kept_stale),
            taken,
            kept_stale,
            names,
            again: None,
            there: None,
            failed: None,
        };
        Ok(Some(steps))
    }

    /// The design as the file's model cache from another build has it ([`Session::provisional`]),
    /// to show while this build evaluates it: once, and only when the file keeps such a cache.
    pub fn take_provisional(&mut self) -> Option<Session> {
        self.provisional.take()
    }

    /// The file being opened.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Features evaluated so far, and how many there are to evaluate.
    pub fn progress(&self) -> (usize, usize) {
        (self.next, self.stop)
    }

    /// Whether every feature has been evaluated ([`Self::finish`] is next).
    pub fn done(&self) -> bool {
        self.next >= self.stop
    }

    /// The STEP text of the next feature when it imports the whole file and is not suppressed.
    pub fn next_import(&self) -> Option<Arc<str>> {
        self.next_import_selection().and_then(|(text, index)| index.is_none().then_some(text))
    }

    /// The STEP text the next feature imports, when it is an import that is not suppressed, with
    /// the body occurrence it selects: a caller can read it in parts first
    /// (`kernel::StepReading::new_selection`), and while it holds that reading's result the step
    /// finds the file read.
    pub fn next_import_selection(&self) -> Option<(Arc<str>, Option<usize>)> {
        let f = self.doc.features.get(self.next).filter(|_| !self.done())?;
        match &f.kind {
            // An import kept as records has no STEP text to read first.
            FeatureKind::Import { step, records: None, body_index, .. } if !f.suppressed => Some((step.clone(), *body_index)),
            _ => None,
        }
    }

    /// Evaluate the next feature. False once there is none left.
    pub fn step(&mut self) -> bool {
        if self.done() {
            return false;
        }
        self.next += 1;
        Arc::make_mut(&mut self.doc).marker = Some(self.next);
        self.model.evaluate(&self.doc);
        if let Err(e) = self.settle_kernel() {
            self.failed = Some(e);
        }
        !self.done()
    }

    /// Put the design in `s`'s place as `doc.open` does, and answer as it does. Features not
    /// yet evaluated are evaluated now.
    pub fn finish(mut self, s: &mut Session) -> Result<Value> {
        while self.again.is_some() || self.there.is_some() {
            self.step();
        }
        if let Some(e) = self.failed.take() {
            return Err(e);
        }
        let runs_on = self.doc.runs_on.clone();
        runs_on.run(|| self.place(s))
    }

    fn place(mut self, s: &mut Session) -> Result<Value> {
        Arc::make_mut(&mut self.doc).marker = self.marker;
        // The results so far hold another mode's checks: evaluated again, as `Session::opened` would.
        if self.model.validation() != s.validation() {
            self.model = under(s.validation());
            self.adopted = false;
        }
        let evaluated = !self.adopted;
        if evaluated {
            // Every result is current: this takes them all and keeps the placement proof
            // `Session::opened` keeps.
            self.model.evaluate_shared(&self.doc);
            if super::super::piece_names::drop_unfit_pieces(&mut self.doc, &self.model) {
                self.model.evaluate_shared(&self.doc);
            }
        }
        // A model taken as saved that holds a body in another component than the design records
        // (#33535) is evaluated now: these steps run outside `Session::execute`, so no refresh
        // after a command would evaluate it before the first edit. Every result before the first
        // stale state is reused.
        if !evaluated && !self.model.stamps_hold(&self.doc) {
            self.model.evaluate_shared(&self.doc);
        }
        let mut opened = Session { linked_bodies: self.linked_bodies, ..Session::with_model(self.doc, self.visibility, self.model) };
        // Names in another build's model are settled when its rebuild ends.
        let rebuild = (self.taken.is_some() || self.kept_stale) && !evaluated;
        let keep = if rebuild { None } else { OpenedEvaluation::settle(&mut opened, self.kept) };
        let mut opened = opened.located_with(Some(&self.path), self.checked.chain.clone());
        // A model of bodies the file does not hold is not kept for it.
        let read_again = super::bodies_read_again(&mut opened, self.which, &mut self.linked);
        let keep = keep.filter(|_| !read_again);
        // The pieces a join of an older design split a body into, named as that design has them, as
        // `doc.open` does it.
        if !rebuild {
            let saved = self.stale.as_ref().or(self.taken.as_ref()).or(self.names.as_ref());
            self.linked.extend(super::super::piece_names::settle_pieces(&mut opened, saved));
        }
        // Another build's model that could not be taken after all (another check mode): the
        // design was evaluated here, and is compared with it as an open that rebuilt first is.
        // Never one saved while its checks ran ([`solidcraft_doc::SavedModel::is_unchecked`]).
        let compare = self.stale.as_ref().or(self.taken.as_ref().filter(|m| evaluated && !m.is_unchecked()));
        // As `doc.open` does it.
        if compare.is_none() && !rebuild {
            self.linked.extend(super::super::open_saved_model::stored_sketches_differing(&opened));
        }
        let compared = self.stale.as_ref().or(self.taken.as_ref()).or(self.names.as_ref());
        self.linked.extend(super::super::open_saved_model::picks_to_check(&opened, compared));
        let (reply, as_saved) = opened_design(s, opened, &self.path, self.read_only, self.disk, self.checked, self.linked, compare)?;
        if let Some(keep) = keep.filter(|_| as_saved) {
            keep.write(s);
        }
        if rebuild {
            use super::super::open_saved_model::Recheck;
            s.recheck = match self.taken {
                Some(saved) if !saved.is_unchecked() => Recheck::start(s.doc.clone(), Some(saved), s.model.state(), s.validation()),
                taken => Recheck::start_named(s.doc.clone(), taken.or(self.names).map(Arc::new), s.model.state(), s.validation()),
            };
        }
        Ok(reply)
    }
}

/// A model with no results yet, checking its features under `validation`.
fn under(validation: solidcraft_kernel::Validation) -> Model {
    let mut model = Model::default();
    model.set_validation(validation);
    model
}

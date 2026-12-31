//! The lineage of a body one of several features made in one kernel operation left (#17793).
//!
//! The features' own bodies are made only when something reads them
//! ([`solidcraft_kernel::StepsAhead`]), and so is what their faces came from: a feature's own
//! step, over the body it found and its tool, exactly as the feature evaluated on its own has it.
//! Names are read over the body before all of them instead, which gives the same names without
//! making every body in between.

use std::sync::{Arc, OnceLock};

use solidcraft_kernel::StepsAhead;
use solidcraft_kernel::history::History;

use crate::lineage::{Lineage, Operand, Traced};
use crate::naming::NamingOrigin;

/// Features whose cuts and joins were made in one operation on one body.
#[derive(Debug)]
pub(crate) struct Steps {
    pub(crate) ahead: StepsAhead,
    /// The model before the first of them.
    pub(crate) before: Arc<crate::ModelState>,
    /// The body they change, by name.
    pub(crate) body: String,
    /// Each one's tool, and its feature.
    pub(crate) tools: Vec<(Traced, u64)>,
    /// They are what a saved model left out of a run: the last of these was not the run's last.
    pub(crate) reopened: bool,
}

/// What feature `at` of `steps` left the body as.
#[derive(Debug)]
pub(crate) struct Step {
    pub(crate) steps: Arc<Steps>,
    pub(crate) at: usize,
    own: OnceLock<Option<Arc<Lineage>>>,
    whole: OnceLock<Option<Lineage>>,
}

impl Step {
    pub(crate) fn new(steps: Arc<Steps>, at: usize) -> Step {
        Step { steps, at, own: OnceLock::new(), whole: OnceLock::new() }
    }

    /// The lineage of the feature's own step, over the body it found (by name) and its tool. It
    /// makes that body and the one the feature left.
    pub(crate) fn lineage(&self) -> Option<&Arc<Lineage>> {
        self.own
            .get_or_init(|| {
                let steps = &*self.steps;
                let found = match self.at.checked_sub(1) {
                    Some(k) => &steps.ahead.bodies().get(k)?.clone(),
                    None => &steps.before.body(&steps.body)?.body,
                };
                let (tool, _) = steps.tools.get(self.at)?;
                let history = steps.ahead.step_history(self.at)?;
                let inputs = [&Lineage::of(found, Operand::Body(steps.body.clone())), tool.lineage.as_ref()?];
                Lineage::from_history(History::clone(&history), &inputs).map(Arc::new)
            })
            .as_ref()
    }

    /// The model before all the features, and where the faces of the body come from in it and in their tools.
    pub(crate) fn over_the_run(&self) -> Option<(&crate::ModelState, &Lineage)> {
        let lineage = self.whole.get_or_init(|| {
            let steps = &*self.steps;
            let history = steps.ahead.history(self.at + 1)?;
            let mut inputs = vec![Lineage::of(&steps.before.body(&steps.body)?.body, Operand::Body(steps.body.clone()))];
            for (tool, feature) in steps.tools.iter().take(self.at + 1) {
                inputs.push(tool.clone().rebuilt(*feature).lineage?);
            }
            Lineage::from_history(History::clone(&history), &inputs.iter().collect::<Vec<_>>())
        });
        Some((&*self.steps.before, lineage.as_ref()?))
    }

    /// The face names of the body, from the names it had before all the features and their tools',
    /// each named as its own feature names it. `origin` is the feature's own.
    pub(crate) fn with_names<R>(&self, origin: &NamingOrigin, read: impl FnOnce(&NamingOrigin, &Lineage) -> Option<R>) -> Option<R> {
        let (_, lineage) = self.over_the_run()?;
        let origin = NamingOrigin { feature: origin.feature.clone(), before: self.steps.before.clone(), depth: origin.depth, mats: Vec::new() };
        read(&origin, lineage)
    }

    /// The feature.
    pub(crate) fn feature(&self) -> Option<u64> {
        self.steps.tools.get(self.at).map(|(_, id)| *id)
    }

    /// Whether it is the last of the features made together, whose body was made with them.
    pub(crate) fn is_last(&self) -> bool {
        !self.steps.reopened && self.at + 1 >= self.steps.tools.len()
    }

    /// The body as it was before the first of the features.
    pub(crate) fn source(&self) -> Option<&crate::ModelBody> {
        self.steps.before.body(&self.steps.body)
    }
}

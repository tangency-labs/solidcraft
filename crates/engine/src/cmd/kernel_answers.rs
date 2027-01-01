//! What a kernel can't build of a design, kept beside the reused imports ([`super::file::import_cache`])
//! so that no later opening finds it out again: a save keeps it in the design
//! ([`solidcraft_doc::kernel_stamp::KeptOnSolidcore`]), and this also where nothing was saved. Kept by
//! the design as it was opened, how it is checked and healed, and the versions of the kernel and of the
//! program.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solidcraft_doc::kernel_stamp::{Finding, InsteadOf};
use solidcraft_doc::{Document, ModelState};
use solidcraft_kernel::held_kernel::WorkKernel;
use solidcraft_kernel::{ImportStore, Validation};

#[derive(Serialize, Deserialize)]
struct Answer {
    steps: Vec<Finding>,
    bodies: Vec<Finding>,
}

/// A design, and what solidcore builds of it.
#[derive(Clone, Copy)]
pub(super) struct Built<'a>(pub &'a Document, pub &'a ModelState);

/// A design to be built on `kernel`, its features checked under `validation`: as it was `opened`, and
/// as it is `now`.
pub(super) struct Asked<'a> {
    pub kernel: &'a WorkKernel,
    pub validation: Validation,
    pub opened: Built<'a>,
    pub now: Built<'a>,
}

impl Asked<'_> {
    /// The store and the key in it; `None` for a kernel that gives no version.
    fn place(&self) -> Option<(std::sync::Arc<dyn ImportStore>, String)> {
        let store = super::file::import_cache()?.within("kernel-answers").step_store()?;
        let settings = (self.validation, solidcraft_kernel::heals_tolerance_defects());
        let of = serde_json::to_vec(&(self.kernel.name(), self.kernel.version()?, settings, self.opened.0)).ok()?;
        let key = Sha256::digest(&of).iter().map(|byte| format!("{byte:02x}")).collect();
        Some((store, key))
    }

    /// Whether what was found of a step holds for both designs: nothing up to that step was changed, nor
    /// anything else its build reads. A step added since brings parameters, components and bodies of
    /// its own.
    fn step_untouched(&self, found: &Finding) -> bool {
        let (opened, now) = (self.opened.0, self.now.0);
        let up_to = |doc: &Document| doc.features.iter().position(|f| f.id == found.feature);
        let Some(last) = up_to(now).filter(|last| up_to(opened) == Some(*last)) else { return false };
        let box_pick = |doc: &Document, step: u64| doc.first_box_picks.contains(&step);
        let components = |doc: &Document| doc.components.iter().map(|c| (c.id, c.name.clone(), c.parent)).collect::<Vec<_>>();
        now.params.starts_with(&opened.params)
            && now.text_params.starts_with(&opened.text_params)
            && (&now.units, now.marker, now.certify_geometry) == (&opened.units, opened.marker, opened.certify_geometry)
            && now.links == opened.links
            && now.configs == opened.configs
            && now.sheet == opened.sheet
            && now.plastic == opened.plastic
            && now.occurrences == opened.occurrences
            && now.assembly == opened.assembly
            && now.body_offsets == opened.body_offsets
            && now.cable_routes == opened.cable_routes
            && components(now).starts_with(&components(opened))
            && opened.body_components.iter().all(|(body, component)| now.body_components.get(body) == Some(component))
            && now.features.iter().zip(&opened.features).take(last + 1).all(|(a, b)| a == b && box_pick(now, a.id) == box_pick(opened, b.id))
    }

    /// Whether what was found of a body holds for both designs. It names the step that made the body, and
    /// later steps shape it too: solidcore's body is the same one in both.
    fn body_untouched(&self, found: &Finding) -> bool {
        let same = |a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody| a.feature == b.feature && a.body.same_shape(&b.body);
        self.step_untouched(found) && matches!((self.opened.1.body(&found.name), self.now.1.body(&found.name)), (Some(a), Some(b)) if same(a, b))
    }

    /// What is known of the design as it is now: something the kernel can't build that the changes since
    /// it was opened left as it was. `None` where only a build can tell.
    pub(super) fn known(&self) -> Option<InsteadOf> {
        let (store, key) = self.place()?;
        let Answer { mut steps, mut bodies } = serde_json::from_slice(&store.read(&key)?).ok()?;
        steps.retain(|found| self.step_untouched(found));
        bodies.retain(|found| self.body_untouched(found));
        let kernel = self.kernel;
        (!steps.is_empty() || !bodies.is_empty()).then(|| InsteadOf { kernel: kernel.name(), version: kernel.version(), known: true, steps, bodies })
    }

    /// Keeps what of `found`, in the design as it is now, is so in the one opened too.
    pub(super) fn keep(&self, found: &InsteadOf) {
        let steps: Vec<Finding> = found.steps.iter().filter(|found| self.step_untouched(found)).cloned().collect();
        let bodies: Vec<Finding> = found.bodies.iter().filter(|found| self.body_untouched(found)).cloned().collect();
        if steps.is_empty() && bodies.is_empty() {
            return;
        }
        if let Some((store, key)) = self.place()
            && let Ok(text) = serde_json::to_vec(&Answer { steps, bodies })
        {
            store.write(&key, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    /// A body is named by the step that made it. What was found of it with a later step on it says nothing
    /// of the design opened without that step.
    #[test]
    fn what_was_found_of_a_body_holds_while_no_step_shapes_it_anew() {
        let kernel = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 17, "width": 20, "height": 30})).unwrap();
        let (opened, shapes) = (s.doc.clone(), s.model.state());
        let body = &shapes.bodies[0];
        let of = Finding { feature: body.feature, name: body.name.clone(), why: "another volume".into() };
        let found = InsteadOf { kernel: kernel.name(), version: kernel.version(), known: false, steps: vec![], bodies: vec![of.clone()] };
        let asked = |s: &Session, f: &dyn Fn(&Asked<'_>)| {
            let state = s.model.state();
            let now = Built(&s.doc, &state);
            f(&Asked { kernel: &kernel, validation: Validation::default(), opened: Built(&opened, &shapes), now });
        };
        let known = |s: &Session, want: Option<&Finding>| {
            asked(s, &|asked| assert_eq!(asked.known().map(|of| of.bodies), want.map(|of| vec![of.clone()])));
        };
        let mut rounded = s.scratch();
        rounded.execute("solid.fillet", &json!({"edges": [[0, 0, 15]], "radius": 2})).unwrap();
        s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();

        asked(&rounded, &|asked| asked.keep(&found));
        known(&s, None);
        asked(&s, &|asked| asked.keep(&found));
        known(&s, Some(&of));
        known(&rounded, None);
    }
}

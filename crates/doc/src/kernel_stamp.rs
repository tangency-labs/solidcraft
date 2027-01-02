//! The kernel a design was built on (`docs/design/kernel-layer.md` §5, "Designs record their
//! kernel"): a design saved on a route other than all solidcore records the route, the kernels'
//! versions and a digest of each feature's face and edge names; opened on another route, it
//! replays in full (the model cache's identity holds the route) and says which features name
//! their faces differently here, or failed here. Nothing is refused: the design opens as any
//! other, and saving it records the route it was saved under.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solidcraft_kernel::held_kernel::{WorkKernel, for_designs, held_to, on_the_programs, work};

use crate::eval::{BodyList, BodySlice, Model, ModelBody};
use crate::{Feature, FeatureKind};

/// The kernel an open design runs on, whatever the program is set to: its features, its commands
/// and its saved model ([`RunsOn::run`]). By default the program's. Two open designs can each run
/// on their own.
#[derive(Clone, Debug, Default)]
pub struct RunsOn {
    kernel: Option<WorkKernel>,
    /// The kernel it runs in the place of.
    instead: Option<Arc<InsteadOf>>,
    /// The program's kernels by choice, as the design that asks for this one runs on them.
    programs: bool,
}

/// The kernel a design would run on and does not, as it can't build the design as it was saved: the
/// design runs on solidcore ([`RunsOn::solidcore_instead`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsteadOf {
    /// The kernel's name.
    pub kernel: &'static str,
    /// The kernel's version ([`WorkKernel::version`]).
    pub version: Option<String>,
    /// It was found at an earlier opening and read from the design ([`KeptOnSolidcore`]).
    pub known: bool,
    /// The steps it can't build and solidcore builds, in the design's order.
    pub steps: Vec<Finding>,
    /// The bodies it gives another shape than they were saved with, each with the feature that made
    /// it. Looked for only where there is no such step.
    pub bodies: Vec<Finding>,
}

/// A step a kernel can't build, or a body it gives another shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub feature: u64,
    pub name: String,
    /// The kernel's refusal, or how the shape differs. Empty where an earlier opening found it
    /// ([`InsteadOf::known`]).
    pub why: String,
}

/// What a design saves of the kernel that can't build it ([`InsteadOf`],
/// `format/pending/kept-on-solidcore.rs`), so that opening it again does not try that kernel first.
/// The reasons are not saved: they are in the words of the program that found them, and can name a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptOnSolidcore {
    pub kernel: String,
    pub kernel_version: String,
    pub app_version: String,
    /// The features of [`InsteadOf::steps`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<KeptBody>,
}

/// A body of [`InsteadOf::bodies`], with the feature that makes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptBody {
    pub feature: u64,
    pub name: String,
}

impl KeptOnSolidcore {
    /// What a save of `doc` records of the kernel it does not run on. A step or body whose feature is
    /// deleted or suppressed by now is left out; where none is left there is nothing to record, and the
    /// next opening tries the kernel. Nothing is recorded of a kernel that gives no version: a later one
    /// could not be told from it. A design that runs on the program's kernel, as in a build that names
    /// none for designs, keeps what it was opened with.
    #[must_use]
    pub fn of(doc: &crate::Document) -> Option<KeptOnSolidcore> {
        let mut kept = match (doc.runs_on.name(), doc.runs_on.instead_of()) {
            (None, _) => doc.kept_on_solidcore.clone()?,
            (Some(_), of) => {
                let of = of?;
                KeptOnSolidcore {
                    kernel: of.kernel.to_owned(),
                    kernel_version: of.version.clone()?,
                    app_version: APP_VERSION.to_owned(),
                    steps: of.steps.iter().map(|step| step.feature).collect(),
                    bodies: of.bodies.iter().map(|body| KeptBody { feature: body.feature, name: body.name.clone() }).collect(),
                }
            }
        };
        let there = |feature: u64| doc.feature(feature).is_some_and(|f| !f.suppressed);
        kept.steps.retain(|step| there(*step));
        kept.bodies.retain(|body| there(body.feature));
        (!kept.steps.is_empty() || !kept.bodies.is_empty()).then_some(kept)
    }

    /// What this says of `kernel`, for a design to open on solidcore at once; `None` where it says
    /// nothing of it: it is of another kernel, or of another version of it or of the program, which may
    /// build the design. The steps have no name yet ([`RunsOn::naming_the_steps_of`]).
    #[must_use]
    pub fn of_kernel(self, kernel: &WorkKernel) -> Option<InsteadOf> {
        let version = kernel.version().filter(|version| *version == self.kernel_version)?;
        if self.kernel != kernel.name() || self.app_version != APP_VERSION {
            return None;
        }
        let finding = |feature, name| Finding { feature, name, why: String::new() };
        Some(InsteadOf {
            kernel: kernel.name(),
            version: Some(version),
            known: true,
            steps: self.steps.into_iter().map(|step| finding(step, String::new())).collect(),
            bodies: self.bodies.into_iter().map(|body| finding(body.feature, body.name)).collect(),
        })
    }

    /// Read from a design. It only saves a try, so one of a shape this build does not know is no reason
    /// to refuse the design: it is left out.
    ///
    /// # Errors
    /// What the design's own text is refused for.
    pub fn if_readable<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<KeptOnSolidcore>, D::Error> {
        Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).ok())
    }
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

impl RunsOn {
    /// `kernel`, whatever the program is set to.
    #[must_use]
    pub fn only(kernel: WorkKernel) -> RunsOn {
        RunsOn { kernel: Some(kernel), ..RunsOn::default() }
    }

    /// The kernel new designs run on, and what an import makes: the one named for designs, with no
    /// other in its place; the program's where none is named.
    #[must_use]
    pub fn for_new_designs() -> RunsOn {
        RunsOn { kernel: for_designs(), ..RunsOn::default() }
    }

    /// Solidcore alone, in the place of a kernel that can't build the design.
    #[must_use]
    pub fn solidcore_instead(of: InsteadOf) -> RunsOn {
        RunsOn { kernel: Some(WorkKernel::solidcore()), instead: Some(Arc::new(of)), programs: false }
    }

    /// The kernel this design would run on and what it can't build; `None` where the design runs on
    /// the kernel it is meant for.
    #[must_use]
    pub fn instead_of(&self) -> Option<&InsteadOf> {
        self.instead.as_deref()
    }

    /// This, with the steps an earlier opening found named as they are in `doc`, just opened.
    #[must_use]
    pub fn naming_the_steps_of(&self, doc: &crate::Document) -> RunsOn {
        let Some(of) = self.instead_of().filter(|of| of.known) else { return self.clone() };
        let mut of = of.clone();
        for step in &mut of.steps {
            step.name = doc.feature(step.feature).map(|f| f.name.clone()).unwrap_or_default();
        }
        RunsOn { instead: Some(Arc::new(of)), ..self.clone() }
    }

    /// The kernel of the work this is called in ([`RunsOn::run`]): a design read for another one,
    /// as a linked design is, is built on the kernel of the design that asks for it.
    #[must_use]
    pub fn as_here() -> RunsOn {
        let kernel = work();
        RunsOn { programs: kernel.is_none(), kernel, instead: None }
    }

    /// Whether it is settled what the design runs on: a kernel of its own, or the program's because the
    /// design that asks for it runs on them ([`RunsOn::as_here`]).
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.programs || self.kernel.is_some()
    }

    /// The kernel's name; `None` for the program's.
    #[must_use]
    pub fn name(&self) -> Option<&'static str> {
        self.kernel.as_ref().map(WorkKernel::name)
    }

    /// `f`, work of this design, run on its kernel. A design that has none of its own runs on the
    /// program's, also where the work of another design asks for it.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        match &self.kernel {
            Some(kernel) => kernel.run(f),
            None => on_the_programs(f),
        }
    }
}

impl PartialEq for RunsOn {
    fn eq(&self, other: &RunsOn) -> bool {
        self.name() == other.name()
    }
}

/// Which kernel makes bodies on this thread now, for the key of a result kept in memory: a result
/// of one kernel is never given to work on another. Work held to one kernel is told apart from
/// the program's route that asks the same kernel first, where solidcore may have helped out.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct KernelKey {
    route: BTreeMap<String, String>,
    alone: bool,
}

impl DesignKernel {
    /// Whether the design was built on `kernel` for everything the route names no other for.
    #[must_use]
    pub fn is_first(&self, kernel: &str) -> bool {
        self.route.get("*").is_some_and(|first| first == kernel)
    }
}

impl KernelKey {
    #[must_use]
    pub fn here() -> KernelKey {
        let route = solidcraft_kernel::route_spelling();
        KernelKey { alone: !route.is_empty() && work().is_some(), route }
    }

    /// Whether solidcore alone makes the bodies, as in every build that has no other kernel.
    #[must_use]
    pub fn is_solidcore(&self) -> bool {
        self.route.is_empty()
    }
}

/// The bodies of a design that runs on one kernel which another kernel holds, as they are before a
/// feature: what [`BodiesBefore::none_changed_hands`] compares the feature's bodies with. The
/// design's own kernel's are left out, so an ordinary design copies and compares none.
pub(crate) struct BodiesBefore(Option<(WorkKernel, BodyList)>);

impl BodiesBefore {
    pub(crate) fn of(bodies: &BodySlice) -> BodiesBefore {
        BodiesBefore(held_to().map(|kernel| {
            let others = bodies.iter().filter(|b| holder(b).is_some_and(|by| by != kernel.name())).cloned().collect();
            (kernel, others)
        }))
    }

    /// Whether every body `f` made or changed is the design's kernel's: the one place each
    /// feature's result passes, so a body that solidcore made past the router, or from the record
    /// of the other kernel's body, does not enter the design unseen. A body made from one that
    /// another kernel held already may stay with that kernel. A body of triangles is no kernel's.
    ///
    /// Not seen: which of a feature's inputs a body was made from. Where a feature also names a
    /// body solidcore holds, a body of the design's own kernel that solidcore changed past the
    /// router passes.
    ///
    /// # Errors
    /// [`solidcraft_kernel::KernelError::Refused`], naming the body and whose it is.
    pub(crate) fn none_changed_hands(&self, f: &Feature, after: &BodySlice) -> crate::Result<()> {
        let Some((kernel, before)) = &self.0 else { return Ok(()) };
        let has = |all: &BodySlice, b: &ModelBody| all.iter().any(|other| other.body.same_shape(&b.body));
        let inputs = f.kind.input_bodies();
        for made in after {
            let Some(by) = holder(made).filter(|by| *by != kernel.name()) else { continue };
            if has(before, made) {
                continue;
            }
            // A feature that repeats others names no body it works on.
            let repeats = inputs.is_empty() && matches!(f.kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. });
            let from_its_own =
                before.iter().filter(|b| holder(b) == Some(by)).any(|b| repeats || b.name == made.name || inputs.contains(&b.name) || !has(after, b));
            if !from_its_own {
                return Err(solidcraft_kernel::KernelError::Refused {
                    op: f.name.clone(),
                    kernel: kernel.name().to_owned(),
                    why: format!("does not make {} (it would be {by}'s)", made.name),
                }
                .into());
            }
        }
        Ok(())
    }
}

/// The kernel that holds `b`; `None` for a body of triangles.
fn holder(b: &ModelBody) -> Option<&'static str> {
    (!b.body.is_mesh()).then(|| b.body.held_body().map_or(solidcraft_kernel::api::route::SOLIDCORE, |held| held.backend().0))
}

/// What a design records of the route that built it ([`stamp`]). Left out on the all-solidcore
/// route, so every design built there keeps its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignKernel {
    /// The route ([`solidcraft_kernel::route_spelling`]): each operation not on solidcore by
    /// name, `*` for the kernel asked first for the rest.
    #[serde(default)]
    pub route: BTreeMap<String, String>,
    /// Each kernel on the route by name, with its version.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub versions: BTreeMap<String, String>,
    /// Per feature (`F<id>`), a digest of the face and edge names of the bodies it made or
    /// changed ([`name_digests`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
}

/// What a design built in `model` records of this process's route: `None` on the all-solidcore
/// route (nothing computed then).
pub fn stamp(model: &Model) -> Option<DesignKernel> {
    let route = solidcraft_kernel::route_spelling();
    if route.is_empty() {
        return None;
    }
    Some(DesignKernel { route, versions: solidcraft_kernel::kernel_route().versions, names: name_digests(model) })
}

/// What a recovery copy of `doc` records of the kernel it runs on, for the copy to open on it again;
/// `None` for a design that runs on the program's, whose copy records what the design holds. The
/// copy is written without the model, so it says nothing of the names.
pub fn of_a_copy(doc: &crate::Document) -> Option<(Option<DesignKernel>, Option<KeptOnSolidcore>)> {
    doc.runs_on.name()?;
    let kernel = doc.runs_on.run(|| {
        let route = solidcraft_kernel::route_spelling();
        (!route.is_empty()).then(|| DesignKernel { route, versions: solidcraft_kernel::kernel_route().versions, names: BTreeMap::new() })
    });
    let kept = if kernel.is_none() { KeptOnSolidcore::of(doc) } else { None };
    Some((kernel, kept))
}

/// Per feature that built (`F<id>`), a digest of the face and edge names of the bodies it made
/// or changed: each such body's name, then its face names and its edge names, each sorted.
/// A feature that failed, was skipped or changed no body has none.
pub fn name_digests(model: &Model) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut before: Option<&std::sync::Arc<crate::eval::ModelState>> = None;
    for r in &model.results {
        if r.skipped {
            continue;
        }
        let prior = before.replace(&r.state);
        if r.error.is_some() {
            continue;
        }
        let touched: Vec<&ModelBody> = r
            .state
            .bodies
            .iter()
            .filter(|b| !prior.is_some_and(|p| p.bodies.iter().any(|o| o.name == b.name && o.body.same_shape(&b.body))))
            .collect();
        if touched.is_empty() {
            continue;
        }
        let mut hash = Sha256::new();
        for b in touched {
            hash.update(b.name.as_bytes());
            hash.update([0]);
            for names in [crate::naming::face_names(b).to_vec(), crate::naming::edge_names(b)] {
                let mut names = names;
                names.sort_unstable();
                for n in names {
                    hash.update(n.as_bytes());
                    hash.update([1]);
                }
                hash.update([2]);
            }
        }
        let digest = hash.finalize();
        out.insert(format!("F{}", r.id), digest.iter().take(8).map(|b| format!("{b:02x}")).collect());
    }
    out
}

/// What opening a design that records `recorded` (`None`: all solidcore) says when this process
/// runs another route, after the replay in `model`: the two routes, then the features whose
/// names differ here and those that failed here but built on the recorded route. Nothing when
/// the routes are the same.
pub fn differences(recorded: Option<&DesignKernel>, model: &Model) -> Vec<String> {
    let running = solidcraft_kernel::route_spelling();
    let empty = BTreeMap::new();
    let was = recorded.map_or(&empty, |k| &k.route);
    if *was == running {
        return Vec::new();
    }
    let words = solidcraft_kernel::route_spelling_words;
    let mut out = vec![format!(
        "This design was built on the kernel route \"{}\"; this run uses \"{}\", so it was rebuilt on this route",
        words(was),
        words(&running)
    )];
    let Some(recorded) = recorded.filter(|k| !k.names.is_empty()) else { return out };
    let now = name_digests(model);
    let named = |key: &str| {
        let id = key.strip_prefix('F').and_then(|n| n.parse::<u64>().ok());
        id.and_then(|id| model.result(id)).map_or_else(|| key.to_owned(), |r| format!("{} ({key})", r.name))
    };
    let (mut differ, mut failed) = (Vec::new(), Vec::new());
    for (key, digest) in &recorded.names {
        match now.get(key) {
            Some(d) if d == digest => {}
            Some(_) => differ.push(named(key)),
            None => failed.push(named(key)),
        }
    }
    if !differ.is_empty() {
        out.push(format!("Features whose faces and edges are named differently on this route: {}", differ.join(", ")));
    }
    if !failed.is_empty() {
        out.push(format!("Features that built on the recorded route but not on this one: {}", failed.join(", ")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, FeatureKind};

    fn feature(doc: &mut Document, kind: serde_json::Value) -> u64 {
        let kind: FeatureKind = serde_json::from_value(kind).unwrap();
        doc.add_feature(kind, None).unwrap()
    }

    /// Two boxes and a cut through one: each feature that built has a digest of its bodies'
    /// names, the same on every build of the design, and one that changed no body has none.
    fn built() -> (Document, Model, [u64; 3]) {
        let mut doc = Document::new("kernel stamp");
        let a = feature(
            &mut doc,
            serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"}),
        );
        let b = feature(
            &mut doc,
            serde_json::json!({"type": "box", "corner": [20.0, 0.0, 0.0], "length": "10", "width": "10", "height": "10", "operation": "new_body"}),
        );
        let cut = feature(
            &mut doc,
            serde_json::json!({"type": "cylinder", "base": [5.0, 5.0, -1.0], "axis": [0.0, 0.0, 1.0], "radius": "2", "height": "20", "operation": "cut"}),
        );
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
        (doc, model, [a, b, cut])
    }

    #[test]
    fn each_feature_that_built_has_a_digest_of_its_names() {
        let (doc, model, [a, b, cut]) = built();
        let digests = name_digests(&model);
        let keys: Vec<String> = [a, b, cut].iter().map(|id| format!("F{id}")).collect();
        assert_eq!(digests.keys().cloned().collect::<Vec<_>>(), keys, "{digests:?}");
        assert!(digests.values().all(|d| d.len() == 16), "{digests:?}");
        assert_ne!(digests[&keys[0]], digests[&keys[1]], "two boxes have bodies of different names");
        let mut again = Model::new();
        again.evaluate(&doc);
        assert_eq!(name_digests(&again), digests, "a rebuild names them alike");
    }

    /// On the all-solidcore route a design records nothing and a design that records nothing
    /// opens with nothing said; one built on another route says so, then which features name
    /// their faces differently here and which built only there.
    #[test]
    fn opened_on_another_route_it_says_what_differs() {
        let (_, model, [a, b, _]) = built();
        assert_eq!(stamp(&model), None, "all solidcore records nothing");
        assert!(differences(None, &model).is_empty());
        let same_route = DesignKernel::default();
        assert!(differences(Some(&same_route), &model).is_empty(), "an empty route is all solidcore");
        let mut names = name_digests(&model);
        names.insert(format!("F{a}"), "0000000000000000".into());
        names.insert("F999".into(), "0000000000000000".into());
        let recorded = DesignKernel { route: BTreeMap::from([("*".to_owned(), "alt".to_owned())]), versions: BTreeMap::new(), names };
        let said = differences(Some(&recorded), &model);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[0].contains("\"alt first, solidcore the rest\"") && said[0].contains("\"all solidcore\""), "{said:?}");
        assert!(said[1].contains(&format!("(F{a})")) && !said[1].contains(&format!("F{b}")), "{said:?}");
        assert!(said[2].ends_with("F999"), "{said:?}");
    }

    /// A chamfer saved before chamfers had a `measure` is asked of another kernel only where its edge
    /// is seen to be no knife edge. The probe gives no normal of a face, so that can't be seen here:
    /// the step fails and says why, without the kernel being asked, and the design stays on
    /// solidcore, where it builds. A chamfer with the measure of today is asked of the kernel.
    #[test]
    fn an_older_chamfer_at_an_edge_that_cannot_be_read_stays_on_solidcore() {
        use solidcraft_kernel::api::{BackendError, BackendId, BlendChoices, HeldBody, HeldKernel, Primitive, Vec3};
        use solidcraft_kernel_probe::ProbeKernel;
        use std::sync::atomic::{AtomicU32, Ordering};
        type Made = Option<Result<Arc<dyn HeldBody>, BackendError>>;
        /// The probe, counting the chamfers it is asked for, and giving the block back for each.
        #[derive(Debug, Default)]
        struct Counts(AtomicU32);
        impl Counts {
            fn chamfered(&self) -> Made {
                self.0.fetch_add(1, Ordering::Relaxed);
                self.primitive(&Primitive::Box { a: Vec3::ZERO, b: Vec3::new(10.0, 20.0, 5.0) })
            }
        }
        impl HeldKernel for Counts {
            fn backend(&self) -> BackendId {
                ProbeKernel.backend()
            }
            fn primitive(&self, p: &Primitive) -> Made {
                ProbeKernel.primitive(p)
            }
            fn chamfer(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: &BlendChoices) -> Made {
                self.chamfered()
            }
            fn chamfer_carrying_face(&self, _: &dyn HeldBody, _: &[Vec3], _: f64, _: &BlendChoices) -> Made {
                self.chamfered()
            }
        }
        for (measure, older) in [(None, true), (Some("exact"), false)] {
            let mut doc = Document::new("an older chamfer");
            feature(
                &mut doc,
                serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "20", "height": "5", "operation": "new_body"}),
            );
            let mut kind = serde_json::json!({"type": "chamfer", "edges": [[5.0, 0.0, 5.0]], "distance": "1", "tangent_chain": false});
            if let Some(measure) = measure {
                kind["measure"] = measure.into();
            }
            let chamfer = feature(&mut doc, kind);
            let error = |doc: &Document| {
                let mut model = Model::new();
                model.evaluate(doc);
                model.result(chamfer).unwrap().error.clone()
            };
            let kernel = Arc::new(Counts::default());
            let there = error(&Document { runs_on: RunsOn::only(WorkKernel::only(kernel.clone())), ..doc.clone() });
            assert_eq!(kernel.0.load(Ordering::Relaxed) == 0, older, "{measure:?}: {there:?}");
            if older {
                assert!(there.is_some_and(|e| e.contains("from an older version")), "the step says why");
                let on_solidcore = Document { runs_on: RunsOn::only(WorkKernel::solidcore()), ..doc };
                assert_eq!(error(&on_solidcore), None);
            }
        }
    }

    /// Two designs evaluated at the same time run each on its own kernel, and a design with none of
    /// its own on the program's. The same model evaluated for the design on another kernel is made
    /// anew, not reused; asked again on the same one, it is reused. Back on the first, the result
    /// that kernel made before comes back from the model's cache, never the other's. The choice is
    /// not saved.
    #[test]
    fn two_open_designs_each_run_on_their_own_kernel() {
        use solidcraft_kernel_probe::{NAME, ProbeKernel};
        let mut doc = Document::new("own kernel");
        let id = feature(
            &mut doc,
            serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "20", "height": "5", "operation": "new_body"}),
        );
        let on_probe = |doc: &Document| Document { runs_on: RunsOn::only(WorkKernel::only(std::sync::Arc::new(ProbeKernel))), ..doc.clone() };
        let probe = on_probe(&doc);
        assert_eq!((doc.runs_on.name(), probe.runs_on.name()), (None, Some(NAME)));
        let holder = |model: &Model| {
            let result = model.results.iter().find(|r| r.id == id).unwrap();
            assert_eq!(result.error, None);
            result.state.bodies[0].body.held_body().map(|h| h.backend().0)
        };
        std::thread::scope(|threads| {
            for _ in 0..4 {
                for (doc, by) in [(&doc, None), (&probe, Some(NAME))] {
                    threads.spawn(move || {
                        let mut model = Model::new();
                        model.evaluate(doc);
                        assert_eq!(holder(&model), by);
                    });
                }
            }
        });
        let mut model = Model::new();
        for (doc, by, made) in [(&doc, None, 1), (&probe, Some(NAME), 1), (&probe, Some(NAME), 0), (&doc, None, 0)] {
            model.evaluate(doc);
            assert_eq!((holder(&model), model.last_recomputed), (by, made));
        }
        // The work of one design that asks for another's runs that one on its own.
        probe.runs_on.run(|| {
            let mut model = Model::new();
            model.evaluate(&doc);
            assert_eq!(holder(&model), None);
        });
        assert_eq!(probe.to_json(), doc.to_json(), "not saved");
        assert_ne!(probe, doc, "but not the same open design");
    }

    /// What a kernel says about a body it made is the feature's warning, also when the result
    /// comes back from the model's cache.
    #[test]
    fn a_kernels_note_on_a_body_is_its_features_warning() {
        use solidcraft_kernel_probe::NotingKernel;
        let mut doc = Document::new("notes");
        let kind = |length: &str| serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": length, "width": "20", "height": "5", "operation": "new_body"});
        let id = feature(&mut doc, kind("10"));
        doc.runs_on = RunsOn::only(WorkKernel::only(std::sync::Arc::new(NotingKernel("one corner is sharp"))));
        let mut longer = doc.clone();
        longer.features.iter_mut().find(|f| f.id == id).unwrap().kind = serde_json::from_value(kind("12")).unwrap();
        let mut model = Model::new();
        for (doc, made) in [(&doc, 1), (&longer, 1), (&doc, 0)] {
            model.evaluate(doc);
            let result = model.results.iter().find(|r| r.id == id).unwrap();
            assert_eq!((result.error.as_deref(), result.warning.as_deref()), (None, Some("one corner is sharp")));
            assert_eq!(model.last_recomputed, made);
        }
    }

    /// In a design on the probe a body solidcore holds may be worked on by solidcore, and stays
    /// its own; one that comes from nowhere does not enter, nor in a design on solidcore one of
    /// the probe's.
    #[test]
    fn a_new_body_is_the_designs_kernels_unless_it_comes_from_the_others() {
        let mut doc = Document::new("hands");
        let make =
            serde_json::json!({"type": "box", "corner": [0.0, 0.0, 0.0], "length": "10", "width": "20", "height": "5", "operation": "new_body"});
        feature(&mut doc, make.clone());
        let mut twice = doc.clone();
        feature(&mut twice, make);
        let bodies = |doc: &Document| {
            let mut model = Model::new();
            model.evaluate(doc);
            model.state().bodies.clone()
        };
        let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let (one, two) = (bodies(&doc), bodies(&twice));
        let probes = bodies(&Document { runs_on: RunsOn::only(probe.clone()), ..doc.clone() });
        let none = BodyList::new();
        let mut changed = BodyList::from(vec![two[1].clone()]);
        changed[0].name.clone_from(&one[0].name);
        let f = &doc.features[0];
        probe.run(|| {
            assert!(BodiesBefore::of(&one).none_changed_hands(f, &changed).is_ok(), "worked on where it is held");
            assert!(BodiesBefore::of(&none).none_changed_hands(f, &probes).is_ok());
            let refused = BodiesBefore::of(&none).none_changed_hands(f, &one).unwrap_err().to_string();
            assert!(refused.contains(&one[0].name) && refused.contains("solidcore's"), "{refused}");
            assert!(BodiesBefore::of(&probes).none_changed_hands(f, &changed).is_err(), "the probe's body, changed by solidcore");
        });
        assert!(WorkKernel::solidcore().run(|| BodiesBefore::of(&none).none_changed_hands(f, &probes)).is_err());
        assert!(BodiesBefore::of(&none).none_changed_hands(f, &probes).is_ok(), "no kernel of its own: the program's route decides");
    }

    /// Whether two bodies meet decides what a Join or a pattern of faces makes: in a design that
    /// runs on one kernel it is not asked of bodies of two. Two of one kernel's are asked.
    #[test]
    fn bodies_of_two_kernels_are_not_asked_whether_they_meet() {
        use solidcraft_kernel::KernelError;
        let corner = cad_values::Vec3 { x: 10.0, y: 20.0, z: 5.0 };
        let probe = WorkKernel::only(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
        let make = || solidcraft_kernel::box_solid(cad_values::Vec3 { x: 0.0, y: 0.0, z: 0.0 }, corner).unwrap();
        let (ours, probes) = (WorkKernel::solidcore().run(make), probe.run(make));
        assert!(ours.held_body().is_none() && probes.held_body().is_some());
        for work in [probe, WorkKernel::solidcore()] {
            for (a, b) in [(&ours, &probes), (&probes, &ours)] {
                let refused = work.run(|| crate::eval::meets_on_one_kernel(a, b));
                assert!(matches!(refused, Err(KernelError::Refused { .. })), "{}: {refused:?}", work.name());
            }
            assert!(work.run(|| crate::eval::meets_on_one_kernel(&ours, &ours)).unwrap());
        }
    }

    /// The field reads back as saved, and a design without it saves none.
    #[test]
    fn a_design_reads_its_kernel_back_and_one_without_saves_none() {
        let (mut doc, model, _) = built();
        let saved = doc.to_json();
        assert!(!saved.contains("\"kernel\""), "all solidcore: no field");
        doc.kernel = Some(DesignKernel {
            route: BTreeMap::from([("fillet".to_owned(), "alt".to_owned())]),
            versions: BTreeMap::from([("alt".to_owned(), "1.0".to_owned())]),
            names: name_digests(&model),
        });
        let saved = doc.to_json();
        let opened = Document::from_json(&saved).unwrap();
        assert_eq!(opened.kernel, doc.kernel);
        assert_eq!(opened.to_json(), saved, "saved again, the same bytes");
    }
}

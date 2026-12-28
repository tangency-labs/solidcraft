//! The largest size that fits a fillet or chamfer refused as too large, looked for beside the
//! design. The refusal stands at once and says so ([`solidcraft_doc::Model::set_names_sizes`] is
//! off); the size follows in the failure of the feature, or for a refused command in
//! `document.inspect`'s `refused`. Finding it changes no document, no undo step and no body. A
//! search is for the design as it was when it began: any edit, undo or redo stops it and drops its
//! answer, and so does closing the design. Without threads (the web) none runs, and nothing says
//! that one does.
use crate::schema::inspect::RefusedBlend;
use crate::{EngineError, Session};
use serde_json::Value;
use solidcraft_doc::progress::{self, Progress};
use solidcraft_doc::{Document, FeatureKind, FeatureResult};
use solidcraft_kernel::{blend_too_large, kernel_thread, named_blend_fit, on_one_core};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

/// Whether a search can run beside the design at all.
const BESIDE: bool = !cfg!(target_arch = "wasm32");

/// What a refusal says while its size is looked for.
pub const SOUGHT: &str = "looking for the largest size that fits";

/// Whether `error` refuses a fillet, or with `chamfer` a chamfer, for its size and names none that
/// fits. A chamfer just past what fits fails in the kernel as an operation (its status 1001).
pub fn refused_without_size(chamfer: bool, error: &str) -> bool {
    named_blend_fit(error).is_none() && (blend_too_large(error) || (chamfer && error.contains("(status 1001)")))
}

/// Runs `search`, watched by `progress`, on one core and in its turn: one search for a size runs at
/// a time. `None` when it was asked to stop before its turn came.
pub fn in_turn<R>(progress: Arc<Progress>, search: impl FnOnce() -> R) -> Option<R> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    (!progress.is_cancelled()).then(|| on_one_core(|| progress::watch(progress, search)))
}

/// A feature refused for its size: its id, the digest of its inputs and whether geometry is certified.
type Refusal = (u64, u64, bool);

fn refusal(doc: &Document, r: &FeatureResult) -> Refusal {
    (r.id, r.fingerprint(), doc.certify_geometry)
}

/// Asks the search to stop when it is dropped.
struct StopOnDrop(Arc<Progress>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Search {
    /// The design it is for; for a command, the one its request leaves.
    of: Option<Weak<Document>>,
    /// The features it is for, each with its refusal until then; none for a command.
    wanted: Vec<(Refusal, String)>,
    thread: JoinHandle<Option<Vec<Option<String>>>>,
    _stop: StopOnDrop,
}

/// The last command refused for its size.
#[derive(Clone)]
struct RefusedCommand {
    of: Option<Weak<Document>>,
    command: String,
    error: String,
    sought: bool,
}

#[derive(Default)]
pub(crate) struct BlendSizes {
    /// The host looks for the sizes of failing features ([`Session::tick_blend_sizes`]).
    looks: bool,
    /// A refused command says that its size is looked for ([`Session::set_answers_sizes`]).
    answers: bool,
    /// In a copy: the design it was made of. Of another one nothing is looked for.
    copied: Option<Weak<Document>>,
    /// The refusals searched already, as they read since: with a size, or without where none fits.
    known: BTreeMap<Refusal, String>,
    refused: Option<RefusedCommand>,
    search: Option<Search>,
    /// The design and since when it is the one shown.
    since: Option<(Weak<Document>, web_time::Instant)>,
}

impl BlendSizes {
    /// What a copy of the session on `doc` shows of it: the copy itself searches nothing.
    pub(crate) fn for_copy(&self, doc: &Arc<Document>) -> BlendSizes {
        BlendSizes {
            looks: self.looks,
            copied: Some(Arc::downgrade(doc)),
            known: self.known.clone(),
            refused: self.refused.clone(),
            ..Default::default()
        }
    }

    /// The host's choices, for the design that takes this one's place.
    pub(crate) fn for_next_design(&self) -> BlendSizes {
        BlendSizes { looks: self.looks, answers: self.answers, ..Default::default() }
    }

    /// Stop the search for the sizes of failing features: the design is evaluated again.
    pub(crate) fn stop_features(&mut self) {
        if self.search.as_ref().is_some_and(|s| !s.wanted.is_empty()) {
            self.search = None;
        }
    }

    /// A command begins on `doc`: what was refused on another design than that is answered no more.
    /// Asked before the command's own copy of the design, which may only raise its id counter. A
    /// command that puts an earlier design back (`puts_back`) leaves the answer: a batch sent step by
    /// step is put back so after the step that was refused, and its answer promised the size.
    pub(crate) fn command_begins(&mut self, doc: &Arc<Document>, puts_back: bool) {
        self.refused.take_if(|r| r.of.as_ref().is_some_and(|of| !std::ptr::eq(of.as_ptr(), Arc::as_ptr(doc))));
        if puts_back && let Some(refused) = &mut self.refused {
            refused.of = None;
            if let Some(search) = self.search.as_mut().filter(|s| s.wanted.is_empty()) {
                search.of = None;
            }
        }
    }

    /// The last command refused for its size, for `document.inspect`.
    pub(crate) fn refused(&self) -> Option<RefusedBlend> {
        self.refused
            .as_ref()
            .map(|r| RefusedBlend { command: r.command.clone(), error: if r.sought { format!("{}; {SOUGHT}", r.error) } else { r.error.clone() } })
    }

    /// Take what `ended` found. Only a refusal for the size counts, or that no size tried builds: not
    /// that it was stopped.
    fn take(&mut self, ended: Search) {
        let found = ended.thread.join().ok().flatten().unwrap_or_default();
        let mut found = found.into_iter().map(|why| why.filter(|why| blend_too_large(why) || why.contains("tried builds (")));
        if ended.wanted.is_empty() {
            if let Some(refused) = &mut self.refused {
                refused.sought = false;
                if let Some(Some(why)) = found.next() {
                    refused.error = why;
                }
            }
            return;
        }
        for (at, was) in ended.wanted {
            self.known.insert(at, found.next().flatten().unwrap_or(was));
        }
    }
}

/// Whether what holds `of` is of `doc`: from now on, where it was of no design yet.
fn stays(of: &mut Option<Weak<Document>>, doc: &Weak<Document>) -> bool {
    of.get_or_insert_with(|| doc.clone()).ptr_eq(doc)
}

/// Start `search` on `scratch`, which names the sizes. `None` where no thread could start.
fn start(
    mut scratch: Session,
    of: Option<Weak<Document>>,
    wanted: Vec<(Refusal, String)>,
    search: impl FnOnce(&mut Session) -> Vec<Option<String>> + Send + 'static,
) -> Option<Search> {
    if !BESIDE {
        return None;
    }
    scratch.model.set_names_sizes(true);
    scratch.blend_sizes = Default::default();
    let progress = Arc::new(Progress::default());
    let watched = progress.clone();
    let run = move || scratch.stop_token().within(|| in_turn(watched, || search(&mut scratch)));
    let thread = kernel_thread("blend-size").spawn(run).ok()?;
    Some(Search { of, wanted, thread, _stop: StopOnDrop(progress) })
}

impl Session {
    /// Let a fillet or chamfer command refused for its size say that the size is looked for, and
    /// look for it: for a host that goes on after its answer (an agent's or a script's request to
    /// the app or the MCP server) and calls [`Session::tick_blend_sizes`]. Off (the default) for a
    /// window's own commands, whose window looks itself, and where the process ends with the
    /// answer. Nothing on the web.
    pub fn set_answers_sizes(&mut self, on: bool) {
        self.blend_sizes.answers = on && BESIDE;
        if !on {
            // The request has ended: what it was refused is for the design it leaves, whatever the
            // next one does before a tick.
            let doc = Arc::downgrade(&self.doc);
            if let Some(refused) = &mut self.blend_sizes.refused {
                stays(&mut refused.of, &doc);
            }
            if let Some(search) = &mut self.blend_sizes.search {
                stays(&mut search.of, &doc);
            }
        }
    }

    /// One step of the search for the sizes of failing fillets and chamfers and of a refused
    /// command, for a host to call at every frame or around every request; it never waits. Drops
    /// the search of a design changed since, puts a size found into the feature's failure, and
    /// starts the next search once the design has stood still for `rest` (`None`: none may run for
    /// features now). Whether there is more to come.
    pub fn tick_blend_sizes(&mut self, rest: Option<Duration>) -> bool {
        if self.is_copy || !BESIDE {
            return false;
        }
        let doc = Arc::downgrade(&self.doc);
        let sizes = &mut self.blend_sizes;
        sizes.looks = true;
        sizes.refused.take_if(|r| !stays(&mut r.of, &doc));
        sizes.search.take_if(|s| !stays(&mut s.of, &doc));
        if rest.is_none() {
            sizes.stop_features();
        }
        if let Some(ended) = sizes.search.take_if(|s| s.thread.is_finished()) {
            sizes.take(ended);
        }
        if !sizes.since.as_ref().is_some_and(|(of, _)| of.ptr_eq(&doc)) {
            sizes.since = Some((doc.clone(), web_time::Instant::now()));
        }
        // The results are the design's only once it is evaluated.
        let evaluated =
            !(self.provisional || self.deferred_dirty || self.sketch_finish_pending || self.live_links.is_some() || self.model.is_stale());
        let mut wanted = Vec::new();
        if evaluated {
            for (index, at) in self.refusals_without_size() {
                let Some(error) = self.model.results.get_mut(index).and_then(|r| r.error.as_mut()) else { continue };
                match self.blend_sizes.known.get(&at) {
                    Some(why) => error.clone_from(why),
                    None => wanted.push((at, error.clone())),
                }
            }
        }
        let more = !wanted.is_empty();
        let rested = || self.blend_sizes.since.as_ref().zip(rest).is_some_and(|((_, since), rest)| since.elapsed() >= rest);
        if more && self.blend_sizes.search.is_none() && rested() {
            let asked: Vec<Refusal> = wanted.iter().map(|(at, _)| *at).collect();
            let search = move |s: &mut Session| {
                let doc = s.doc.clone();
                s.model.evaluate(&doc);
                let found = |at: &Refusal| s.model.result(at.0).filter(|r| refusal(&doc, r) == *at).and_then(|r| r.error.clone());
                asked.iter().map(found).collect()
            };
            self.blend_sizes.search = start(self.scratch(), Some(doc), wanted.clone(), search);
            if self.blend_sizes.search.is_none() {
                self.blend_sizes.known.extend(wanted);
                return false;
            }
        }
        more || self.blend_sizes.search.is_some()
    }

    /// The failing fillets and chamfers refused for their size with none named, by their place in
    /// the model's results.
    fn refusals_without_size(&self) -> Vec<(usize, Refusal)> {
        self.model.results.iter().enumerate().filter_map(|(index, r)| Some((index, self.refusal_without_size(r)?))).collect()
    }

    /// `r`'s refusal, where it is a fillet or chamfer refused for its size with none named.
    fn refusal_without_size(&self, r: &FeatureResult) -> Option<Refusal> {
        let error = r.error.as_deref().filter(|_| !r.skipped)?;
        let chamfer = match self.doc.feature(r.id)?.kind {
            FeatureKind::Fillet { .. } => false,
            FeatureKind::Chamfer { .. } => true,
            _ => return None,
        };
        refused_without_size(chamfer, error).then(|| refusal(&self.doc, r))
    }

    /// Whether the largest size that fits failing feature `id` is being looked for, or about to be.
    pub fn size_is_sought(&self, id: u64) -> bool {
        let sizes = &self.blend_sizes;
        sizes.looks
            && sizes.copied.as_ref().is_none_or(|of| std::ptr::eq(of.as_ptr(), Arc::as_ptr(&self.doc)))
            && self.model.result(id).and_then(|r| self.refusal_without_size(r)).is_some_and(|at| !sizes.known.contains_key(&at))
    }

    /// Why feature `id` fails, for a reply: a refusal for its size says while that is looked for.
    pub fn failure_text(&self, id: u64) -> Option<String> {
        let error = self.model.result(id)?.error.clone()?;
        Some(if self.size_is_sought(id) { format!("{error}; {SOUGHT}") } else { error })
    }

    /// `refused`, what command `id` with `params` was answered, saying that its size is looked for
    /// where one is from here on ([`Session::set_answers_sizes`]).
    pub(crate) fn with_size_to_follow(&mut self, id: &str, params: &Value, refused: EngineError) -> EngineError {
        // (only these run a second time with nothing but the copy changed)
        if !self.blend_sizes.answers || self.is_copy || !matches!(id, "solid.fillet" | "solid.chamfer" | "timeline.edit") {
            return refused;
        }
        // the refusal before this one is answered no more
        self.blend_sizes.refused = None;
        self.blend_sizes.search.take_if(|s| s.wanted.is_empty());
        let error = refused.to_string();
        if !refused_without_size(id == "solid.chamfer" || error.contains("chamfer"), &error) {
            return refused;
        }
        let (command, given) = (id.to_string(), params.clone());
        let search = move |s: &mut Session| vec![s.execute(&command, &given).err().map(|e| e.to_string())];
        self.blend_sizes.search = None;
        let Some(search) = start(self.scratch(), None, Vec::new(), search) else { return refused };
        self.blend_sizes.search = Some(search);
        self.blend_sizes.refused = Some(RefusedCommand { of: None, command: id.to_string(), error, sought: true });
        let says = |error: &mut String| {
            error.push_str(&format!("; {SOUGHT}: document.inspect gives it in `refused` once it is found"));
        };
        match refused {
            EngineError::Feature(mut f) => {
                says(&mut f.error);
                if let Some(code) = &f.code {
                    crate::failure_codes::note(&f.error, code);
                }
                EngineError::Feature(f)
            }
            EngineError::Other(mut error) => {
                says(&mut error);
                EngineError::Other(error)
            }
            other => other,
        }
    }
}

//! Check one immutable draft at a time. The editor invalidates this queue on every
//! text or document change, including undo and file replacement. Geometry is built
//! on a scratch session. Apply uses the same command and keeps its native results.
use crate::SolveApp;
use serde_json::Value;
use solidcraft_engine::doc::KeptResults;
use solidcraft_engine::solid_code::{self, hinge};
use solidcraft_kernel::Stop;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

type Spans = BTreeMap<u64, Range<usize>>;

struct Prepared {
    command: &'static str,
    params: Value,
    kept: Option<Arc<KeptResults>>,
}

enum Reply {
    Index(Spans),
    Valid(Prepared),
    Problem(String, Option<Range<usize>>),
}

fn check(mut model: solidcraft_engine::Session, draft: &str) -> Result<Prepared, String> {
    // The only inputs are the authenticated source in this document and the
    // edited text. No paths, asset grants, user scripts or plugins are accepted.
    let (command, params) = solid_code::command(&model.doc, draft)?;
    model.model.keep(Some(Arc::default()));
    if command == hinge::PROMOTE {
        hinge::promote(&mut model, &params)?;
    } else {
        model.execute(command, &params).map_err(|e| e.to_string())?;
    }
    if let Some((id, error)) = model.model.results.iter().find_map(|r| r.error.as_ref().map(|error| (r.id, error))) {
        return Err(format!("History feature {id} ({command}): {error}"));
    }
    Ok(Prepared { command, params, kept: model.model.kept() })
}

fn problem_span(draft: &str, error: &str) -> Option<Range<usize>> {
    if !solid_code::is_history(draft) {
        return None;
    }
    let mut history = match solid_code::parse_history(draft) {
        Ok(history) => history,
        Err(reason) => return syntax_span(draft, &reason),
    };
    let feature = if let Some((_, at)) = error.split_once("History feature ") {
        at.split_whitespace().next()?.parse::<u64>().ok()?
    } else {
        // The round-trip schema comparison names its first divergent key.
        let (_, at) = error.split_once("history.features[")?;
        let (index, _) = at.split_once(']')?;
        let step = history.document.get("features")?.as_array()?.get(index.parse::<usize>().ok()?)?;
        step.get("id")?.as_u64()?
    };
    history.features.remove(&feature)
}

/// Parser coordinates are one-based lines and UTF-8 byte columns. Never put
/// a cursor in the middle of a multibyte character, even on incomplete input.
fn syntax_span(text: &str, reason: &str) -> Option<Range<usize>> {
    let mut parts = reason.splitn(3, ':');
    let line = parts.next()?.parse::<usize>().ok()?.checked_sub(1)?;
    let column = parts.next()?.parse::<usize>().ok()?.checked_sub(1)?;
    let mut lines = text.split_inclusive('\n');
    let start = lines.by_ref().take(line).map(str::len).sum::<usize>();
    let offset = start.checked_add(column)?;
    if let Some(c) = lines.next()?.get(column..)?.chars().next() {
        return Some(offset..offset + c.len_utf8());
    }
    let (previous, _) = text.get(..offset)?.char_indices().next_back()?;
    Some(previous..offset)
}

struct Job {
    done: mpsc::Receiver<Reply>,
    stop: Stop,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Job {
    fn start(app: &SolveApp, ctx: &egui::Context, draft: String, index: bool) -> std::io::Result<Self> {
        let stop = Stop::new();
        let within = stop.clone();
        let model = (!index).then(|| app.session.scratch_until(stop.clone()));
        let (send, done) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::Builder::new().name("code-check".into()).stack_size(16 << 20).spawn(move || {
            let reply = if let Some(model) = model {
                match within.within(|| check(model, &draft)) {
                    Ok(prepared) => Reply::Valid(prepared),
                    Err(error) if !within.is_stopped() => {
                        let span = problem_span(&draft, &error);
                        Reply::Problem(error, span)
                    }
                    Err(error) => Reply::Problem(error, None),
                }
            } else {
                match solid_code::parse_history(&draft) {
                    Ok(source) => Reply::Index(source.features),
                    Err(error) => Reply::Problem(error, None),
                }
            };
            let _ = send.send(reply);
            wake.request_repaint();
        })?;
        Ok(Self { done, stop })
    }
}

#[derive(Default)]
pub(super) struct Checks {
    due: Option<Instant>,
    index: bool,
    job: Option<Job>,
    prepared: Option<Prepared>,
    issue: Option<(String, Option<Range<usize>>)>,
    // An explicit Apply waits for validation only while this editor stays visible.
    apply_frame: Option<u64>,
}

impl Checks {
    pub(super) fn suspend(&mut self) {
        self.apply_frame = None;
    }

    pub(super) fn reset(&mut self) {
        if let Some(worker) = &self.job {
            worker.stop.stop();
        }
        // Wait for the old job to finish before starting the next one. A long
        // uncancellable kernel call must not create one thread per keystroke.
        self.prepared = None;
        self.issue = None;
        self.due = None;
        self.apply_frame = None;
    }

    pub(super) fn schedule(&mut self) {
        self.reset();
        self.index = false;
        self.due = Some(Instant::now() + Duration::from_millis(350));
    }

    pub(super) fn index(&mut self) {
        self.reset();
        self.index = true;
        self.due = Some(Instant::now());
    }

    pub(super) fn problem(&self) -> Option<&str> {
        self.issue.as_ref().map(|(error, _)| error.as_str())
    }

    pub(super) fn problem_span(&self) -> Option<Range<usize>> {
        self.issue.as_ref()?.1.clone()
    }

    fn collect(&mut self, features: &mut Spans) {
        let Some(job) = &self.job else { return };
        let result = match job.done.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Reply::Problem(tr!("tsx.stopped").to_owned(), None),
            Ok(reply) => reply,
        };
        if !job.stop.is_stopped() {
            match result {
                Reply::Index(map) => *features = map,
                Reply::Valid(prepared) => self.prepared = Some(prepared),
                Reply::Problem(error, span) => self.issue = Some((error, span)),
            }
        }
        self.job = None;
    }

    pub(super) fn poll(&mut self, app: &mut SolveApp, ctx: &egui::Context, draft: &str, features: &mut Spans, ready: bool, apply: bool) {
        let waiting = self.job.is_some();
        self.collect(features);
        if waiting && self.job.is_none() {
            // The worker wakes us at frame start. The editor has already drawn
            // this frame, so display the new problem or selection on the next.
            ctx.request_repaint();
        }
        let frame = ctx.cumulative_frame_nr();
        let continuing = self.apply_frame.is_some_and(|last| frame.saturating_sub(last) <= 1);
        self.apply_frame = (ready && self.problem().is_none() && (apply || continuing)).then_some(frame);

        if self.apply_frame.is_some()
            && let Some(prepared) = self.prepared.take()
        {
            self.apply_frame = None;
            let result = app.run_with_kept(prepared.kept, |app| {
                if prepared.command == hinge::PROMOTE {
                    hinge::promote(&mut app.session, &prepared.params)
                } else {
                    app.run(prepared.command, prepared.params).map(|_| ())
                }
            });
            if let Err(reason) = result {
                self.issue = Some((reason, None));
            }
            return;
        }

        if let Some(due) = self.due
            && self.job.is_none()
        {
            let remaining = due.saturating_duration_since(Instant::now());
            if !remaining.is_zero() && self.apply_frame.is_none() {
                ctx.request_repaint_after(remaining);
                return;
            }
            self.due = None;
            match Job::start(app, ctx, draft.to_owned(), self.index) {
                Ok(job) => self.job = Some(job),
                Err(error) => self.issue = Some((error.to_string(), None)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parser_locations_are_one_based_utf8_coordinates() {
        let text = "履歴\nØø.";
        assert_eq!(syntax_span(text, "2:3: unexpected token"), Some(9..11));
        assert_eq!(syntax_span(text, "2:2: invalid byte"), None);
        assert_eq!(syntax_span(text, "2:6: unexpected end"), Some(11..12));
        assert_eq!(syntax_span(text, "0:0: no location"), None);
    }

    #[test]
    fn a_new_keystroke_rejects_even_an_already_returned_problem() {
        let (send, done) = mpsc::channel();
        let stop = Stop::new();
        send.send(Reply::Problem("old".into(), Some(2..4))).unwrap();
        let mut checks = Checks { job: Some(Job { done, stop: stop.clone() }), apply_frame: Some(1), ..Default::default() };
        checks.schedule();
        assert!(stop.is_stopped());
        checks.collect(&mut Spans::new());
        assert!(checks.problem().is_none());
        assert!(checks.problem_span().is_none());
        assert!(checks.apply_frame.is_none());
        assert!(checks.due.is_some());
    }

    #[test]
    fn a_draft_check_only_changes_the_scratch_model() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", serde_json::json!({"name":"MyBlank","length":36,"width":30,"height":10})).unwrap();
        super::super::enable(&mut h.app);
        let source = solid_code::verified(&h.app.session.doc).unwrap().to_owned();
        let draft = source.replace("MyBlank", "Renamed");
        let prepared = check(h.app.session.scratch(), &draft).unwrap();
        assert_eq!(prepared.command, "code.apply");
        assert_eq!(solid_code::verified(&h.app.session.doc).unwrap(), source);
        let mut checks = Checks { prepared: Some(prepared), ..Default::default() };
        checks.poll(&mut h.app, &h.ctx, &draft, &mut Spans::new(), true, true);
        assert_eq!(checks.problem(), None);
        assert_eq!(solid_code::verified(&h.app.session.doc).unwrap(), draft);
        assert_eq!(h.app.session.doc.features[0].name, "Renamed");
        h.app.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(solid_code::verified(&h.app.session.doc).unwrap(), source);
    }
}

//! Review the engine's exact face candidates on one imported body. Only OK adopts the
//! checked transaction. Reading, rebuilding, cancelling and changing picks leave the import alone.
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, FeatureKind, display_quality::DisplayQuality, naming, progress};
use solidcraft_engine::{ComputedCommands, Sel, Session};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;

pub(crate) const COMMAND: &str = "import.recognize";
pub(crate) const INSPECT: &str = "inspect.recognize";
const PAGE: usize = 6;

pub(crate) fn registered() -> bool {
    solidcraft_engine::find_command(INSPECT).is_some() && solidcraft_engine::find_command(COMMAND).is_some()
}

// Commands address the definition. Picks and the highlighted faces address the displayed
// occurrence. Only use the mapping recorded by the model, never a parsed display name.
fn definition(s: &Session, body: &str) -> Option<String> {
    let world = crate::open_meshing::session_world(s);
    let placed = world.body(body)?;
    let source = placed.source_name.as_deref().unwrap_or(&placed.name);
    let state = s.model.state();
    let b = state.body(source)?;
    let locks = &s.visibility.locked_bodies;
    (!b.body.is_mesh()
        && !locks.iter().any(|name| name == body || name == source)
        && matches!(s.doc.feature(b.feature)?.kind, FeatureKind::Import { .. }))
    .then(|| source.to_owned())
}

pub(crate) fn available(s: &Session, body: &str) -> bool {
    registered() && definition(s, body).is_some()
}

#[derive(Clone, Debug, PartialEq)]
struct Target {
    body: String,
    face: Option<usize>,
}

fn target(picks: &[Sel]) -> Option<Target> {
    match picks {
        [Sel::Body { name }] => Some(Target { body: name.clone(), face: None }),
        [Sel::Face { body, index, .. }] => Some(Target { body: body.clone(), face: Some(*index) }),
        _ => None,
    }
}

// Dialog clones used by the form and preview share one task. The last owner cancels it.
// The worker only holds a weak reference, so a late reply cannot revive a closed dialog.
struct Job<T> {
    result: OnceLock<Result<T, String>>,
    progress: Arc<progress::Progress>,
}

impl<T> std::fmt::Debug for Job<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job").field("ready", &self.result.get().is_some()).finish()
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl<T: Send + Sync + 'static> Job<T> {
    fn start(ctx: &egui::Context, run: impl FnOnce() -> Result<T, String> + Send + 'static) -> Arc<Self> {
        let job = Arc::new(Self { result: OnceLock::new(), progress: Arc::default() });
        let owner = Arc::downgrade(&job);
        let progress = job.progress.clone();
        let ctx = ctx.clone();
        let work = move || {
            let result = progress::watch(progress, run);
            if let Some(job) = owner.upgrade() {
                let _ = job.result.set(result);
                ctx.request_repaint();
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = crate::worker::spawn_with_main_stack("recognize", work) {
            let _ = job.result.set(Err(e.to_string()));
        }
        #[cfg(target_arch = "wasm32")]
        work();
        job
    }
}

#[derive(Debug)]
struct Candidate {
    id: String,
    fillet: bool,
    size: String,
    depth: Option<String>,
    faces: Vec<Sel>,
    names: String,
    warnings: Vec<String>,
}

#[derive(Debug, Default)]
struct List {
    definition: String,
    copies: usize,
    rows: Vec<Candidate>,
    skipped: Vec<String>,
    groups: Vec<std::ops::Range<usize>>,
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn inspect(mut s: Session, body: &str) -> Result<List, String> {
    let source = definition(&s, body).ok_or_else(|| tr!("recognize.stale").to_owned())?;
    if s.model.state().body(&source).is_none_or(|b| b.is_surface()) {
        return Err(tr!("recognize.pick").to_owned());
    }
    let reply = s.execute(INSPECT, &json!({"body":source, "limit":10000})).map_err(|e| e.to_string())?;
    let state = s.model.state();
    let b = state.body(&source).ok_or_else(|| tr!("recognize.stale").to_owned())?;
    let names = naming::face_names(b);
    let world = crate::open_meshing::session_world(&s);
    let placed = world.body(body).ok_or_else(|| tr!("recognize.stale").to_owned())?;
    let copies = world.bodies.iter().filter(|m| m.source_name.as_deref().unwrap_or(&m.name) == source).count();
    let faces = placed.joint_faces().map_err(|e| e.to_string())?;
    let mut named = HashMap::new();
    for f in faces.iter() {
        if let Some(name) = names.get(f.index) {
            named.entry(name.as_str()).and_modify(|previous| *previous = None).or_insert(Some(f));
        }
    }
    let mut list = List { definition: source, copies, ..List::default() };
    // Imported names can mention features from a different document. Only trust exact
    // ownership by an editable feature downstream of this import in the same component.
    let base = s.doc.feature_index(b.feature).ok_or_else(|| tr!("recognize.stale").to_owned())?;
    let component = s.doc.model_body_component(b);
    let editable: HashMap<_, _> = s
        .doc
        .features
        .iter()
        .skip(base + 1)
        .filter(|f| f.component == component && !f.suppressed && matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Hole { .. }))
        .map(|f| (f.id, &f.name))
        .collect();
    'rows: for row in array(&reply["candidates"]) {
        let fillet = match row["kind"].as_str() {
            Some("fillet") => true,
            Some("hole") => false,
            _ => return Err(tr!("recognize.stale").to_owned()),
        };
        let spec = &row["spec"];
        let (Some(id), Some(size)) = (row["id"].as_str(), spec[if fillet { "radius" } else { "diameter" }].as_str()) else {
            return Err(tr!("recognize.stale").to_owned());
        };
        let mut picks = Vec::new();
        for name in array(&row["faces"]) {
            let Some(Some(f)) = name.as_str().and_then(|n| named.get(n)) else { return Err(tr!("recognize.stale").to_owned()) };
            if naming::face_name_exact(b, f.index)
                && let Some(id) = name.as_str().and_then(solidcraft_engine::doc::persistent_name::made_by)
                && let Some(label) = editable.get(&id)
            {
                list.skipped.push(tr!("recognize.existing", name = label.as_str()));
                continue 'rows;
            }
            picks.push(Sel::Face { body: body.to_owned(), index: f.index, point: f.centroid });
        }
        if picks.is_empty() {
            return Err(tr!("recognize.stale").to_owned());
        }
        list.rows.push(Candidate {
            id: id.into(),
            fillet,
            size: size.into(),
            depth: spec["depth"].as_str().map(str::to_owned),
            faces: picks,
            names: array(&row["faces"]).iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            warnings: array(&row["warnings"]).iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        });
    }
    list.rows.sort_by(|a, b| b.fillet.cmp(&a.fillet).then(a.size.cmp(&b.size)));
    // Adjacent rows of the same kind and size form a filter. The checkbox indices
    // always address the full list, including while a group is hidden.
    for (i, row) in list.rows.iter().enumerate() {
        if i > 0
            && let Some(previous) = list.rows.get(i - 1)
            && previous.size == row.size
            && previous.fillet == row.fillet
            && let Some(group) = list.groups.last_mut()
        {
            group.end = i + 1;
        } else {
            list.groups.push(i..i + 1);
        }
    }
    list.skipped.extend(array(&reply["skipped"]).iter().chain(array(&reply["unchecked"])).filter_map(|r| r["reason"].as_str().map(str::to_owned)));
    Ok(list)
}

struct Trial {
    prepared: Mutex<Option<ComputedCommands>>,
    skipped: Vec<(String, String)>,
}

impl Trial {
    fn is_current(&self, s: &Session) -> bool {
        self.prepared.lock().is_ok_and(|v| v.as_ref().is_some_and(|p| p.is_current(s)))
    }

    fn needs_recheck(&self, s: &Session) -> bool {
        // A failed acceptance consumes its transaction. A partial result also has no
        // transaction, but must wait for the user to confirm the proposed subset.
        self.skipped.is_empty() && !self.is_current(s)
    }
}

fn check(s: Session, params: Value, quality: DisplayQuality) -> Result<Trial, String> {
    let expected = params["candidates"].clone();
    let prepared = s.compute_commands(&[(COMMAND.to_owned(), params)], None).map_err(|e| e.to_string())?;
    let reply = prepared.single_reply(COMMAND).ok_or_else(|| tr!("recognize.stale").to_owned())?;
    let skipped: Vec<_> = array(&reply["skipped"])
        .iter()
        .map(|r| (r["id"].as_str().unwrap_or_default().to_owned(), r["reason"].as_str().unwrap_or_default().to_owned()))
        .collect();
    // Require a second, explicit choice of the verified subset, even if the engine
    // managed to rebuild some candidates. Never silently commit a partial list.
    if !skipped.is_empty() {
        return Ok(Trial { prepared: Mutex::new(None), skipped });
    }
    if array(&expected).is_empty() || !array(&reply["applied"]).iter().map(|r| &r["id"]).eq(array(&expected)) {
        return Err(tr!("recognize.none").to_owned());
    }
    prepared.warm_display(quality, || !progress::cancelled()).map_err(|e| e.to_string())?;
    Ok(Trial { prepared: Mutex::new(Some(prepared)), skipped })
}

#[derive(Clone, Debug, Default)]
pub struct Review {
    source: Option<(Arc<Document>, u64, Target)>,
    reading: Option<Arc<Job<List>>>,
    initialized: bool,
    changed_source: bool,
    selected: BTreeSet<usize>,
    filter: usize,
    page: usize,
    trial: Option<Arc<Job<Trial>>>,
}

impl Review {
    fn current(&self, s: &Session, picks: &[Sel]) -> bool {
        self.source
            .as_ref()
            .is_some_and(|(doc, rev, t)| *rev == s.revision && Arc::ptr_eq(doc, &s.doc) && target(picks).as_ref() == Some(t) && available(s, &t.body))
    }

    fn rows(&self) -> Option<&List> {
        self.reading.as_ref()?.result.get()?.as_ref().ok()
    }

    fn selection(&self) -> Option<Value> {
        let list = self.rows()?;
        let ids: Vec<_> = self.selected.iter().filter_map(|i| list.rows.get(*i)).map(|r| &r.id).collect();
        (!ids.is_empty()).then(|| json!({"body":list.definition,"candidates":ids,"validate":true}))
    }

    pub(crate) fn update(&mut self, s: &Session, picks: &[Sel], ctx: &egui::Context, quality: DisplayQuality) {
        let current = self.current(s, picks);
        if current
            && let Some(Ok(trial)) = self.trial.as_ref().and_then(|j| j.result.get())
            && trial.needs_recheck(s)
        {
            // A change of active component can invalidate a transaction without changing the model.
            self.trial = None;
        }
        if !current {
            let next = target(picks);
            // A face number can now identify a different face. Show the fresh list but
            // require a new explicit choice instead of checking that number again.
            let changed_source = self.source.as_ref().is_some_and(|(_, _, old)| next.as_ref() == Some(old));
            *self = Self { changed_source, initialized: changed_source, ..Self::default() };
            let Some(t) = next.filter(|t| available(s, &t.body)) else { return };
            let copy = s.scratch();
            let body = t.body.clone();
            self.source = Some((s.doc.clone(), s.revision, t));
            self.reading = Some(Job::start(ctx, move || inspect(copy, &body)));
        }
        if !self.initialized
            && let Some(list) = self.rows()
        {
            let picked = self
                .source
                .as_ref()
                .and_then(|(_, _, t)| t.face)
                .and_then(|face| list.rows.iter().position(|row| row.faces.iter().any(|f| matches!(f, Sel::Face {index,..} if *index == face))));
            if let Some(i) = picked {
                self.selected.insert(i);
                self.page = i / PAGE;
            }
            self.initialized = true;
        }
        if self.trial.is_none()
            && let Some(params) = self.selection()
        {
            let copy = s.scratch();
            self.trial = Some(Job::start(ctx, move || check(copy, params, quality)));
        }
    }

    pub(crate) fn highlighted(&self, s: &Session) -> Vec<Sel> {
        let Some((doc, rev, _)) = &self.source else { return vec![] };
        if !Arc::ptr_eq(doc, &s.doc) || *rev != s.revision {
            return vec![];
        }
        let Some(list) = self.rows() else { return vec![] };
        self.selected.iter().filter_map(|i| list.rows.get(*i)).flat_map(|r| r.faces.iter().cloned()).collect()
    }

    fn checked(&self, s: &Session, picks: &[Sel]) -> Result<&Trial, String> {
        if self.current(s, picks)
            && let Some(Ok(trial)) = self.trial.as_ref().and_then(|j| j.result.get())
            && trial.is_current(s)
        {
            return Ok(trial);
        }
        Err(tr!("recognize.stale").to_owned())
    }

    pub(crate) fn params(&self, s: &Session, picks: &[Sel]) -> Result<Value, String> {
        if !self.current(s, picks) {
            return Err(tr!("recognize.pick").to_owned());
        }
        let params = self.selection().ok_or_else(|| tr!("recognize.choose").to_owned())?;
        match self.trial.as_ref().and_then(|job| job.result.get()) {
            None => return Err(tr!("recognize.checking").to_owned()),
            Some(Err(e)) => return Err(e.clone()),
            Some(Ok(trial)) if !trial.skipped.is_empty() => return Err(tr!("recognize.retry").to_owned()),
            _ => {}
        }
        self.checked(s, picks)?;
        Ok(params)
    }

    pub(crate) fn take(&self, s: &Session, picks: &[Sel]) -> Result<ComputedCommands, String> {
        self.checked(s, picks)?.prepared.lock().ok().and_then(|mut lock| lock.take()).ok_or_else(|| tr!("recognize.stale").to_owned())
    }

    pub(crate) fn fields(&mut self, host: &mut impl ToolBody) {
        let Some((_, _, t)) = &self.source else {
            host.show([Field::hint("recognize_pick", tr!("recognize.pick"))]);
            return;
        };
        let list = match self.reading.as_ref().and_then(|job| job.result.get()) {
            None => {
                host.show([Field::hint("recognize_read", tr!("recognize.reading"))]);
                return;
            }
            Some(Err(e)) => {
                host.show([Field::error_status("recognize_error", e)]);
                return;
            }
            Some(Ok(list)) => list,
        };
        host.show([Field::value("recognize_body", tr!("recognize.body"), &t.body)]);
        if self.changed_source {
            host.show([Field::warning("recognize_stale", tr!("recognize.stale"))]);
        }
        if list.copies > 1 {
            let warning = tr!("recognize.shared", count = &list.copies.to_string());
            host.show([Field::warning("recognize_shared", &warning)]);
        }
        if list.rows.is_empty() {
            host.show([Field::hint("recognize_empty", tr!("recognize.none"))]);
        } else {
            let count = list.rows.len();
            let mut range = 0..count;
            if count > PAGE && list.groups.len() > 1 {
                let mut labels = vec![tr!("recognize.all").to_owned()];
                for group in &list.groups {
                    if let Some(first) = list.rows.get(group.start) {
                        let kind = if first.fillet { tr!("ui.fillet") } else { tr!("ui.hole") };
                        let sign = if first.fillet { "R" } else { "⌀" };
                        labels.push(format!("{kind} {sign}{} ({})", first.size, group.len()));
                    }
                }
                let options: Vec<_> = labels.iter().map(String::as_str).collect();
                let filter = self.filter;
                host.show([Field::choice("recognize_group", tr!("recognize.group"), &mut self.filter, &options)]);
                if filter != self.filter {
                    self.page = 0;
                }
                if let Some(group) = self.filter.checked_sub(1).and_then(|i| list.groups.get(i)) {
                    range = group.clone();
                }
            }
            let summary = tr!("recognize.count", selected = &self.selected.len().to_string(), total = &count.to_string());
            host.show([Field::hint("recognize_count", &summary)]);
            let mut changed = false;
            for i in range.clone().skip(self.page * PAGE).take(PAGE) {
                let Some(row) = list.rows.get(i) else { continue };
                let mut selected = self.selected.contains(&i);
                let label = row.label(i);
                let key = format!("candidate_{i}");
                host.show([Field::toggle(&key, &label, &mut selected)]);
                if selected != self.selected.contains(&i) {
                    changed = true;
                    if selected {
                        self.selected.insert(i);
                    } else {
                        self.selected.remove(&i);
                    }
                }
                if selected && !row.warnings.is_empty() {
                    host.show([Field::warning(&format!("warnings_{i}"), &row.warnings.join("\n"))]);
                }
            }
            let pages = range.len().div_ceil(PAGE);
            if pages > 1 {
                let mut prev = false;
                let mut next = false;
                let buttons = vec![
                    ("previous", tr!("recognize.previous"), self.page > 0, &mut prev),
                    ("next", tr!("recognize.next"), self.page + 1 < pages, &mut next),
                ];
                host.show([Field::control("pages", solidcraft_ui_intent::form::Control::Actions { buttons })]);
                if prev {
                    self.page = self.page.saturating_sub(1);
                }
                if next {
                    self.page = (self.page + 1).min(pages - 1);
                }
            }
            if changed {
                self.changed_source = false;
                self.trial = None;
                host.request_repaint();
            }
            if self.selected.is_empty() {
                host.show([Field::hint("recognize_choose", tr!("recognize.choose"))]);
            } else {
                let plan = self
                    .selected
                    .iter()
                    .filter_map(|&i| {
                        let row = list.rows.get(i)?;
                        Some(format!("{} ({}) → {}", tr!("cmd.face_delete"), row.names, row.label(i)))
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                host.show([Field::section("recognize_plan", tr!("recognize.plan"), false, vec![Field::hint("recognize_steps", &plan)])]);
                match self.trial.as_ref().and_then(|job| job.result.get()) {
                    None => {
                        host.show([Field::hint("recognize_check", tr!("recognize.checking"))]);
                    }
                    Some(Err(reason)) => {
                        host.note([Field::error_status("recognize_refusal", reason), Field::hint("recognize_retry", tr!("recognize.retry"))]);
                    }
                    Some(Ok(trial)) if !trial.skipped.is_empty() => {
                        for (n, (id, reason)) in trial.skipped.iter().enumerate() {
                            if let Some((i, row)) = list.rows.iter().enumerate().find(|(_, r)| &r.id == id) {
                                let message = format!("{} — {reason}", row.label(i));
                                host.show([Field::warning(&format!("skip_{n}"), &message)]);
                            }
                        }
                        let mut retry = false;
                        host.show([Field::action(
                            "recognize_subset",
                            tr!("recognize.subset"),
                            trial.skipped.len() < self.selected.len(),
                            &mut retry,
                        )]);
                        if retry {
                            self.selected.retain(|i| list.rows.get(*i).is_some_and(|r| !trial.skipped.iter().any(|(id, _)| id == &r.id)));
                            self.trial = None;
                            host.request_repaint();
                        }
                    }
                    Some(Ok(_)) => {
                        host.show([Field::status("recognize_ready", tr!("recognize.ready"))]);
                    }
                }
            }
        }
        if !list.skipped.is_empty() {
            let reasons = list.skipped.join("\n");
            let title = tr!("recognize.skipped", count = &list.skipped.len().to_string());
            host.show([Field::section("not_offered", &title, false, vec![Field::hint("recognize_reasons", &reasons)])]);
        }
    }
}

impl Candidate {
    fn label(&self, index: usize) -> String {
        let number = (index + 1).to_string();
        if self.fillet {
            tr!("recognize.round", number = &number, radius = &self.size)
        } else if let Some(depth) = &self.depth {
            tr!("recognize.blind", number = &number, diameter = &self.size, depth = depth)
        } else {
            tr!("recognize.through", number = &number, diameter = &self.size)
        }
    }
}

pub(crate) fn reveal(app: &mut SolveApp, reply: &Value) {
    let Some(last) = array(&reply["applied"]).last() else { return };
    let Some(id) = last["feature"].as_u64() else { return };
    let item = crate::context_menu::act("ui.findTimeline", "Find in Timeline", "rollback").with(json!({"feature":id,"body":last["body"]}));
    crate::context_menu::run_item(app, &item, egui::Pos2::ZERO);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::tool_body::Picks;
    use solidcraft_ui_intent::form::Element;

    struct Click<'a>(&'a str);

    impl ToolBody for Click<'_> {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if field.id == self.0 {
                    match field.element {
                        Element::Toggle(_, checked) => *checked = !*checked,
                        Element::Choice { selected, .. } => *selected = 2,
                        Element::Action { clicked, enabled: true, .. } => *clicked = true,
                        _ => panic!("unexpected field {}", field.id),
                    }
                }
            }
        }
    }

    fn finished<T>(result: T) -> Arc<Job<T>> {
        Arc::new(Job { result: OnceLock::from(Ok(result)), progress: Arc::default() })
    }

    #[test]
    fn recognize_only_the_features_still_in_the_import() {
        let mut h = crate::scenario::Harness::new();
        if !registered() {
            return;
        }
        let app = &mut h.app;
        app.run("solid.box", json!({"length":40,"width":24,"height":10,"body_name":"Plate"})).unwrap();
        app.run("solid.hole", json!({"position":[12,12,10],"diameter":6,"depth":4})).unwrap();
        app.run("body.remove_history", json!({"body":"Plate"})).unwrap();
        app.run("solid.fillet", json!({"edges":[[40,0,5]],"radius":3})).unwrap();
        let list = inspect(app.session.scratch(), "Plate").unwrap();
        assert_eq!(list.rows.len(), 1, "{list:?}");
        assert_eq!(list.rows[0].depth.as_deref(), Some("4 mm"));
        assert!(!list.rows[0].fillet);
        assert!(list.skipped.iter().any(|message| message.contains("Fillet")), "{list:?}");
    }

    #[test]
    fn recognize_rechecks_a_consumed_trial_but_waits_for_subset_confirmation() {
        let h = crate::scenario::Harness::new();
        let s = &h.app.session;
        let mut trial = Trial { prepared: Mutex::new(None), skipped: vec![] };
        assert!(trial.needs_recheck(s));
        trial.skipped.push(("id".into(), "No support".into()));
        assert!(!trial.needs_recheck(s));
    }

    #[test]
    fn recognize_filter_preserves_equal_rounds_and_skips_need_confirmation() {
        let h = crate::scenario::Harness::new();
        let app = &h.app;
        let t = Target { body: "Plate".into(), face: None };
        let rows = (0..=PAGE)
            .map(|i| Candidate {
                id: format!("id{i}"),
                fillet: i < PAGE,
                size: "3 mm".into(),
                depth: None,
                faces: vec![],
                names: String::new(),
                warnings: vec![],
            })
            .collect();
        let list = List { definition: t.body.clone(), rows, groups: vec![0..PAGE, PAGE..PAGE + 1], ..List::default() };
        let mut form =
            Review { source: Some((app.session.doc.clone(), app.session.revision, t)), reading: Some(finished(list)), ..Review::default() };
        assert_eq!(form.selection(), None);
        form.fields(&mut Click("candidate_1"));
        assert_eq!(form.selection().unwrap()["candidates"], json!(["id1"]));
        form.fields(&mut Click("recognize_group"));
        form.fields(&mut Click("candidate_0"));
        assert_eq!(form.selection().unwrap()["candidates"], json!(["id1"]), "filtered out rows cannot change");
        form.fields(&mut Click(&format!("candidate_{PAGE}")));
        assert_eq!(form.selection().unwrap()["candidates"], json!(["id1", format!("id{PAGE}")]));
        form.trial = Some(finished(Trial { prepared: Mutex::new(None), skipped: vec![(format!("id{PAGE}"), "No support".into())] }));
        form.fields(&mut Click("no_action"));
        assert_eq!(form.selected.len(), 2, "a partial result must not silently change the request");
        form.fields(&mut Click("recognize_subset"));
        assert_eq!(form.selection().unwrap(), json!({"body":"Plate","candidates":["id1"],"validate":true}));
        assert!(form.trial.is_none(), "recheck the new subset before OK");
    }
}

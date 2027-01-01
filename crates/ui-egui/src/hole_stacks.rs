//! Inspect aligned holes in Measure. Only the read command decides which bores line up.
//! A row lights a stack in the canvas without borrowing or changing the design's selection.

mod report;

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use cad_values::Vec3;
use report::{Group, Options, Report, report};
use serde_json::Value;
use solidcraft_engine::doc::progress::Progress;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{Accessory, Content, Control, Field, Readout};

use crate::SolveApp;
use crate::dialogs::{PlacementPaths, tool_body::ToolBody};
use crate::kept_measurements::Design;

const COMMAND: &str = "inspect.hole_stacks";

struct Job {
    progress: Arc<Progress>,
    reply: Mutex<mpsc::Receiver<Result<Report, String>>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Clone)]
pub struct Draft {
    bodies: Vec<String>,
    missing: bool,
    options: Options,
    checked: Option<Design>,
    job: Option<Arc<Job>>,
    result: Option<Arc<Report>>,
    error: Option<String>,
    chosen: Option<usize>,
    page: usize,
    stale: bool,
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HoleStacks").field("options", &self.options).field("chosen", &self.chosen).finish_non_exhaustive()
    }
}

impl Draft {
    pub(crate) fn new(s: &Session) -> Self {
        // Measure keeps only two items by default. Take all selected bodies before
        // the dialog transfers the preselection to its inputs.
        let mut bodies = Vec::new();
        let items = s.selected_items();
        let mut missing = items.is_err();
        if let Ok(items) = items {
            for item in items {
                match item {
                    Sel::Body { name } => bodies.push(name),
                    Sel::Occurrence { path } => match s.occurrence_bodies_shared(&path, true) {
                        Ok(names) if !names.is_empty() => bodies.extend(names.iter().cloned()),
                        _ => missing = true,
                    },
                    Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => bodies.push(body),
                    _ => {}
                }
            }
            bodies.sort();
            bodies.dedup();
        }
        Self {
            options: Options {
                selected: missing || !bodies.is_empty(),
                lo: String::new(),
                hi: String::new(),
                offset: String::new(),
                gap: String::new(),
                slots: true,
            },
            bodies,
            missing,
            checked: None,
            job: None,
            result: None,
            error: None,
            chosen: None,
            page: 0,
            stale: false,
        }
    }

    fn invalidate(&mut self) {
        self.stale |= self.checked.take().is_some();
        self.chosen = None;
        self.page = 0;
        self.job = None;
        self.result = None;
        self.error = None;
    }

    fn check(&mut self, s: &Session, params: Value) {
        self.invalidate();
        self.stale = false;
        self.checked = Some(Design::shown(s));
        let mut copy = crate::control_job::copy_session_for_read(s, COMMAND);
        let (send, reply) = mpsc::channel();
        let job = Job { progress: Arc::default(), reply: Mutex::new(reply) };
        let progress = job.progress.clone();
        let failed = tr!("bores.failed").to_owned();
        let run = move || {
            let answer = solidcraft_engine::doc::progress::watch(progress, || copy.execute(COMMAND, &params));
            let _ = send.send(answer.map_err(|e| e.to_string()).and_then(|v| report(&v).ok_or(failed)));
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = std::thread::Builder::new().name("hole stacks".into()).spawn(run) {
            self.error = Some(e.to_string());
            return;
        }
        #[cfg(target_arch = "wasm32")]
        run();
        self.job = Some(Arc::new(job));
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        let reply = job.reply.lock().ok().map(|r| r.try_recv());
        match reply {
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            Some(Ok(Ok(result))) => self.result = Some(Arc::new(result)),
            Some(Ok(Err(e))) => self.error = Some(crate::i18n::tr_diagnostic(&e)),
            _ => self.error = Some(tr!("bores.failed").to_owned()),
        }
        self.job = None;
    }

    pub(crate) fn rows(&mut self, app: &SolveApp, host: &mut impl ToolBody) {
        if !host.expanded("measure_bores", tr!("bores.title"), false) {
            if self.chosen.take().is_some() {
                host.request_repaint();
            }
            if self.job.is_some() {
                self.invalidate();
            }
            return;
        }
        let doc = &app.session.doc;
        let unit = crate::length_input::unit(doc);
        let decimals = app.preferences.length_decimals;
        let before = self.options.clone();
        let o = &mut self.options;
        if self.missing || !self.bodies.is_empty() {
            host.show([Field::toggle("bores_selection", tr!("bores.selection"), &mut o.selected).target("bores:selection")]);
        }
        host.show([
            Field::text("bores_lo", &tr!("bores.lo", unit = unit), &mut o.lo, unit).target("bores:lo"),
            Field::text("bores_hi", &tr!("bores.hi", unit = unit), &mut o.hi, unit).target("bores:hi"),
            Field::text("bores_axis", &tr!("bores.axis", unit = unit), &mut o.offset, &default_hint(doc, report::AXIS_MM, decimals))
                .target("bores:axis"),
            Field::text("bores_gap", &tr!("bores.gap", unit = unit), &mut o.gap, &default_hint(doc, report::GAP_MM, decimals)).target("bores:gap"),
            Field::toggle("bores_slots", tr!("bores.slots"), &mut o.slots).target("bores:slots"),
        ]);
        if before != self.options || self.checked.as_ref().is_some_and(|at| app.deferred.is_some() || *at != Design::shown(&app.session)) {
            self.invalidate();
            host.request_repaint();
        }
        self.poll();
        let missing = self.options.selected && self.missing;
        let params = self.options.params(doc, &self.bodies);
        let mut check = false;
        let ready = !missing && self.job.is_none() && app.deferred.is_none() && params.is_some();
        host.show([Field::action("bores_check", tr!("bores.check"), ready, &mut check).target("bores:check")]);
        if missing {
            host.show([Field::content("bores_missing", Content::Error(tr!("bores.missing")))]);
            return;
        }
        if params.is_none() {
            host.show([Field::content("bores_invalid", Content::Error(tr!("bores.invalid")))]);
        }
        if check
            && ready
            && let Some(p) = params
        {
            self.check(&app.session, p);
            host.request_repaint();
        }
        let scope = if self.options.selected { tr!("bores.scope", bodies = &self.bodies.join(", ")) } else { tr!("bores.all").to_owned() };
        host.show([Field::hint("bores_scope", &scope)]);
        if self.job.is_some() {
            host.show([Field::hint("bores_busy", tr!("bores.busy"))]);
            host.request_frame_after(Duration::from_millis(30));
        } else if self.stale {
            host.show([Field::hint("bores_stale", tr!("bores.stale"))]);
        } else if let Some(e) = &self.error {
            host.show([Field::content("bores_error", Content::Error(e))]);
        } else if let Some(result) = &self.result {
            table(&app.session, decimals, host, result, &mut self.chosen, &mut self.page);
        }
    }

    #[cfg(all(test, feature = "solidcore"))]
    pub(crate) fn busy(&self) -> bool {
        self.job.is_some()
    }

    #[cfg(all(test, feature = "solidcore"))]
    pub(crate) fn lit_layers(&self, s: &Session) -> usize {
        self.selected(s).map_or(0, |g| g.layers.len())
    }

    fn selected(&self, s: &Session) -> Option<&Group> {
        let index = self.chosen?;
        (self.checked.as_ref()? == &Design::shown(s)).then_some(())?;
        self.result.as_ref()?.groups.get(index)
    }
}

// A hint can round to the display precision. Never feed that rounding back into the check.
fn default_hint(doc: &solidcraft_engine::doc::Document, mm: f64, decimals: u8) -> String {
    let unit = crate::length_input::unit(doc);
    crate::prefs::length_number(
        mm,
        unit,
        decimals.max(match unit {
            "mm" => 2,
            "in" => 4,
            _ => 6,
        }),
    )
}

const PAGE: usize = 20;

fn page_rows(
    result: &Report,
    start: usize,
    chosen: Option<usize>,
    units: &str,
    decimals: u8,
    path: &mut impl FnMut(&str) -> String,
) -> (Vec<Readout>, Vec<usize>) {
    let length = |mm| crate::prefs::format_length(mm, units, decimals);
    let bores: usize = result.groups.iter().map(|g| g.layers.len()).sum();
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    let layers = result
        .groups
        .iter()
        .enumerate()
        .flat_map(|(index, group)| group.layers.iter().enumerate().map(move |(layer, bore)| (index, group, layer, bore)));
    for (index, group, layer, bore) in layers.skip(start).take(PAGE) {
        let selected = Some(chosen == Some(index));
        // A stack can continue on the next page. Repeat its heading only there.
        if (layer == 0 || rows.is_empty())
            && let Some(grip) = group.grip
        {
            rows.push(Readout {
                key: format!("stack_{index}"),
                name: tr!("bores.stack", number = &(index + 1).to_string()),
                value: tr!("bores.grip", grip = &length(grip)),
                selected,
                ..Default::default()
            });
            groups.push(index);
        }
        let size = length(bore.diameter);
        let diameter = if bore.slot { tr!("bores.slot", width = &size) } else { format!("⌀{size}") };
        rows.push(Readout {
            key: format!("bore_{index}_{layer}"),
            name: if group.grip.is_some() { bore.body.clone() } else { tr!("bores.lone").to_owned() },
            value: diameter,
            secondary: Some(tr!("bores.depth", depth = &length(bore.depth))),
            note: Some(path(&bore.body)).filter(|p| group.grip.is_none() || p != &bore.body),
            selected,
            ..Default::default()
        });
        groups.push(index);
    }
    // Page size counts holes and unchecked bodies, never stack headings.
    let remaining = PAGE.saturating_sub(bores.saturating_sub(start));
    for (index, (body, reason)) in result.unchecked.iter().enumerate().skip(start.saturating_sub(bores)).take(remaining) {
        rows.push(Readout {
            key: format!("unchecked_{index}"),
            name: tr!("bores.unchecked").to_owned(),
            value: path(body),
            note: Some(crate::i18n::tr_diagnostic(reason)),
            flagged: true,
            ..Default::default()
        });
    }
    (rows, groups)
}

fn table(s: &Session, decimals: u8, host: &mut impl ToolBody, result: &Report, chosen: &mut Option<usize>, page: &mut usize) {
    if !result.unchecked.is_empty() {
        let skipped = tr!("bores.skipped", count = &result.unchecked.len().to_string());
        host.show([Field::hint("bores_skipped", &skipped)]);
    }
    if result.groups.is_empty() {
        host.show([Field::hint("bores_empty", tr!("bores.empty"))]);
    }
    // Bound the number of form fields and paths resolved on every frame.
    let bores: usize = result.groups.iter().map(|g| g.layers.len()).sum();
    let total = bores + result.unchecked.len();
    let start = *page * PAGE;
    let mut paths = PlacementPaths::new(s);
    let mut path = |name: &str| {
        let mut parts = Vec::new();
        for id in paths.full_path(name).unwrap_or_default() {
            if let Some(o) = s.doc.occurrences.iter().find(|o| o.id == id) {
                parts.push(format!("{} [#{}]", o.name, id));
            }
        }
        parts.push(name.to_owned());
        parts.join(" / ")
    };
    let (rows, groups) = page_rows(result, start, *chosen, &s.doc.units, decimals, &mut path);
    if rows.is_empty() {
        return;
    }
    if !groups.is_empty() {
        host.show([Field::hint("bores_pick", tr!("bores.pick"))]);
    }
    let (mut clicked, mut hovered, mut acted) = (None, None, None);
    host.show([Field::accessory(
        "bores_rows",
        Accessory::Readouts {
            namespace: "bores",
            secondary_label: Some(tr!("bores.depth_label")),
            wrapped: false,
            rows,
            chosen: &mut clicked,
            hovered: &mut hovered,
            acted: &mut acted,
        },
    )]);
    if total > PAGE {
        let (mut prev, mut next) = (false, false);
        let buttons =
            vec![("bores:previous", tr!("bores.previous"), start > 0, &mut prev), ("bores:next", tr!("bores.next"), start + PAGE < total, &mut next)];
        host.show([Field::control("bores_pages", Control::Actions { buttons })]);
        if prev || next {
            *page = if prev { page.saturating_sub(1) } else { (*page + 1).min((total - 1) / PAGE) };
            *chosen = None;
            host.request_repaint();
            return;
        }
    }
    if let Some(&group) = clicked.and_then(|i| groups.get(i)) {
        *chosen = (*chosen != Some(group)).then_some(group);
        host.request_repaint();
    }
}

/// Draw the full axis through gaps, with each layer marked from entry to exit.
/// End rings remain visible even looking straight along the bore.
pub(crate) fn overlay(draft: &Draft, s: &Session, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(group) = draft.selected(s) else { return };
    let Some((first, last)) = group.layers.first().zip(group.layers.last()) else { return };
    let screen = |[x, y, z]: report::Point| proj.to_screen(Vec3::new(x, y, z));
    let t = Tokens::get();
    if let (Some(a), Some(b)) = (screen(first.span[0]), screen(last.span[1])) {
        painter.line_segment([a, b], egui::Stroke::new(1.5, t.accent));
    }
    for (i, bore) in group.layers.iter().enumerate() {
        let [Some(a), Some(b)] = bore.span.map(screen) else { continue };
        let ink = if i % 2 == 0 { t.manipulator } else { t.accent };
        painter.line_segment([a, b], egui::Stroke::new(3.0, ink));
        for p in [a, b] {
            painter.circle_stroke(p, 5.0, egui::Stroke::new(2.0, ink));
        }
    }
}

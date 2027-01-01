//! Milling checks in Inspect → Measure. Keep the part while later picks set
//! directions. Only the command judges geometry. Closing Measure drops the job
//! and its highlights together.
mod report;

use crate::{
    SolveApp,
    dialogs::tool_body::ToolBody,
    kept_measurements::Design,
    viewport_details::{BUILD_AXES, pick_direction, reverse_direction},
};
use cad_values::Vec3;
use report::{Inputs, Report, faces};
use serde_json::Value;
use solidcraft_engine::{Sel, Session, doc::progress::Progress};
use solidcraft_ui_intent::form::{Accessory, Field, Readout};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

const COMMAND: &str = "inspect.machinability";
const PAGE: usize = 12;
struct Job {
    progress: Arc<Progress>,
    reply: Mutex<mpsc::Receiver<Result<Value, String>>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Clone)]
pub(crate) struct Draft {
    inputs: Inputs,
    active: usize,
    last_pick: Option<Sel>,
    design: Option<Design>,
    job: Option<Arc<Job>>,
    report: Option<Arc<Report>>,
    chosen: Option<(usize, usize)>,
    pages: [usize; 4],
    stale: bool,
    error: String,
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Machinability").field("inputs", &self.inputs).finish_non_exhaustive()
    }
}

fn body(sel: &Sel) -> Option<&str> {
    match sel {
        Sel::Body { name } | Sel::Face { body: name, .. } | Sel::Vertex { body: name, .. } | Sel::Edge { body: name, .. } => Some(name),
        _ => None,
    }
}

impl Draft {
    pub fn new(picks: &[Sel]) -> Self {
        let part = match picks {
            [pick] => body(pick),
            _ => None,
        };
        Self {
            inputs: Inputs::new(part.unwrap_or_default().into()),
            active: 0,
            last_pick: None,
            design: None,
            job: None,
            report: None,
            chosen: None,
            pages: [0; 4],
            stale: false,
            error: String::new(),
        }
    }

    pub(crate) fn has_choice(&self) -> bool {
        self.chosen.is_some()
    }

    pub(crate) fn clear_choice(&mut self) {
        self.chosen = None;
    }

    fn invalidate(&mut self) {
        self.stale |= self.design.take().is_some();
        // A copy of the dialog can still hold the job. Stop it before starting another check.
        if let Some(job) = self.job.take() {
            job.progress.cancel();
        }
        self.report = None;
        self.chosen = None;
        self.pages = [0; 4];
        self.error.clear();
    }

    fn start(&mut self, s: &Session, params: Value) {
        self.invalidate();
        self.stale = false;
        self.design = Some(Design::shown(s));
        let mut copy = crate::control_job::copy_session_for_read(s, COMMAND);
        let progress = Arc::new(Progress::default());
        let watched = progress.clone();
        let (tx, reply) = mpsc::channel();
        let check = move || {
            let result = solidcraft_engine::doc::progress::watch(watched, || copy.execute(COMMAND, &params));
            let _ = tx.send(result.map_err(|e| e.to_string()));
        };
        #[cfg(not(target_arch = "wasm32"))]
        let started = std::thread::Builder::new().name("machinability".into()).spawn(check).is_ok();
        #[cfg(target_arch = "wasm32")]
        let started = {
            check();
            true
        };
        if started {
            self.job = Some(Arc::new(Job { progress, reply: Mutex::new(reply) }));
        } else {
            self.error = tr!("mill.failed").into();
        }
    }

    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        if job.progress.is_cancelled() {
            self.invalidate();
            return;
        }
        let result = match job.reply.lock().ok().map(|r| r.try_recv()) {
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            Some(Ok(value)) => value,
            _ => Err(tr!("mill.failed").to_owned()),
        };
        self.job = None;
        match result {
            Ok(data) => {
                if let Some(report) = Report::new(data) {
                    self.report = Some(Arc::new(report));
                } else {
                    self.error = tr!("mill.failed").into();
                }
            }
            Err(e) => self.error = crate::i18n::tr_diagnostic(&e),
        }
    }

    #[cfg(all(test, feature = "solidcore"))]
    pub(crate) fn result(&self) -> Option<&Value> {
        self.report.as_ref().map(|report| &report.data)
    }

    pub fn lit(&self, s: &Session) -> Option<Vec<Sel>> {
        let (group, index) = self.chosen?;
        if self.design.as_ref()? != &Design::shown(s) {
            return None;
        }
        let row = self.report.as_ref()?.finding(group, index)?;
        let body = row["body"].as_str()?;
        let point = crate::dialogs::vec3_of(&row["location"]).unwrap_or(Vec3::ZERO);
        Some(faces(row).map(|index| Sel::Face { body: body.into(), index, point }).collect())
    }

    fn setups(&mut self, app: &SolveApp, host: &mut impl ToolBody, pick: Option<&Sel>) -> bool {
        let i = &mut self.inputs;
        let old = i.machine;
        host.show([Field::choice("mill_machine", tr!("mill.machine"), &mut i.machine, &["3", "3+2", "5"])]);
        if old != i.machine {
            i.directions = if i.machine == 0 { vec![[0., 0., 1.]] } else { BUILD_AXES.map(|(v, _)| v).to_vec() };
            self.active = 0;
        }
        let names: Vec<_> = i.directions.iter().enumerate().map(|(n, d)| format!("{} · {}", n + 1, direction(*d))).collect();
        let options: Vec<_> = names.iter().map(String::as_str).collect();
        host.show([Field::choice("mill_setup", tr!("mill.setup"), &mut self.active, &options)]);
        let Some(d) = i.directions.get(self.active).copied() else {
            return false;
        };
        let mut axes: Vec<_> = BUILD_AXES.iter().map(|(_, name)| *name).collect();
        let custom = direction(d);
        let mut axis = BUILD_AXES.iter().position(|(v, _)| *v == d).unwrap_or_else(|| {
            axes.push(&custom);
            BUILD_AXES.len()
        });
        let (mut use_pick, mut reverse, mut add, mut remove) = (false, false, false, false);
        host.show([
            Field::choice("mill_axis", tr!("mill.axis"), &mut axis, &axes),
            Field::action("mill_pick", tr!("ui.details_use_selection"), pick.is_some(), &mut use_pick),
            Field::action("mill_reverse", tr!("Reverse"), true, &mut reverse),
            Field::action("mill_add", tr!("mill.add"), i.directions.len() < 64, &mut add),
            Field::action("mill_remove", tr!("ui.delete"), i.directions.len() > 1, &mut remove),
        ]);
        if let Some(current) = i.directions.get_mut(self.active) {
            if let Some((v, _)) = BUILD_AXES.get(axis) {
                *current = *v;
            }
            if use_pick {
                let Some(v) = pick.and_then(|sel| pick_direction(app, sel)) else {
                    return true;
                };
                *current = v.into();
            }
            if reverse {
                *current = reverse_direction(Vec3::from(*current)).into();
            }
        }
        if add && i.directions.len() < 64 {
            self.active = i.directions.len();
            i.directions.push(reverse_direction(Vec3::from(d)).into());
        } else if remove && i.directions.len() > 1 {
            i.directions.remove(self.active);
            self.active = self.active.saturating_sub(1);
        }
        false
    }

    pub fn rows(&mut self, app: &SolveApp, host: &mut impl ToolBody, pick: Option<&Sel>) {
        if self.design.as_ref().is_some_and(|old| *old != Design::shown(&app.session)) {
            self.invalidate();
        }
        if !host.expanded("mill", tr!("cmd.inspect.machinability"), false) {
            if self.chosen.take().is_some() {
                host.request_repaint();
            }
            return;
        }
        if self.last_pick.as_ref() != pick {
            self.last_pick = pick.cloned();
            self.chosen = None;
            self.error.clear();
            host.request_repaint();
        }
        let before = self.inputs.clone();
        let candidate = pick.and_then(body);
        let mut use_part = false;
        host.show([
            Field::hint("mill_scope", tr!("mill.scope")),
            Field::value("mill_part", tr!("mill.part"), &self.inputs.body),
            Field::action("mill_use", tr!("mill.use"), candidate.is_some(), &mut use_part),
        ]);
        if let Some(part) = candidate.filter(|_| use_part) {
            self.inputs.body = part.into();
        }
        let bad_pick = self.setups(app, host, pick);
        let doc = &app.session.doc;
        let unit = crate::length_input::unit(doc);
        let decimals = app.preferences.length_decimals;
        let hint = |mm| crate::prefs::length_number(mm, unit, decimals.max(if unit == "mm" { 1 } else { 4 }));
        let tools = [3., 6., 10.].map(hint).join(" ");
        let minimum = hint(report::DEFAULT_MIN_MM);
        let i = &mut self.inputs;
        host.show([
            Field::text("mill_tools", &tr!("mill.tools", unit = unit), &mut i.tools, &tools).target("dialog:mill_tools"),
            Field::text("mill_radius", &tr!("mill.radius", unit = unit), &mut i.radius, &minimum).target("dialog:mill_radius"),
            Field::text("mill_ld", tr!("mill.depth"), &mut i.depth, "").target("dialog:mill_depth"),
            Field::text("mill_wall", &tr!("mill.wall", unit = unit), &mut i.wall, &minimum).target("dialog:mill_wall"),
        ]);
        if self.inputs != before {
            self.invalidate();
            host.request_repaint();
        }
        if bad_pick {
            self.error = tr!("ui.details_use_selection_none").into();
        }
        self.poll();
        let params = self.inputs.params(doc);
        if params.is_none() {
            host.show([Field::hint("mill_invalid", tr!("mill.invalid"))]);
        }
        let mut run = false;
        host.show([Field::action("mill_run", tr!("cmd.inspect.machinability"), params.is_some() && self.job.is_none(), &mut run)]);
        if let Some(p) = params.filter(|_| run) {
            self.start(&app.session, p);
        }
        if self.job.is_some() {
            host.show([Field::hint("mill_busy", tr!("measure.kept_updating"))]);
            host.request_frame_after(Duration::from_millis(40));
        }
        if self.stale {
            host.show([Field::warning("mill_stale", tr!("mill.stale"))]);
        }
        if !self.error.is_empty() {
            host.show([Field::error_status("mill_error", &self.error)]);
        }
        if let Some(report) = &self.report {
            results(host, report, unit, decimals, &mut self.chosen, &mut self.pages);
        }
    }
}

fn direction(d: [f64; 3]) -> String {
    if let Some((_, label)) = BUILD_AXES.iter().find(|(axis, _)| *axis == d) {
        return (*label).into();
    }
    let [x, y, z] = d;
    format!("({x:.6}, {y:.6}, {z:.6})")
}

fn setups_used(data: &Value) -> String {
    data["setups_used"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(n, v)| {
            let d = crate::dialogs::vec3_of(v)?;
            Some(format!("{} · {}", n + 1, direction(d.into())))
        })
        .collect::<Vec<_>>()
        .join("   ")
}

fn results(host: &mut impl ToolBody, report: &Report, unit: &str, decimals: u8, chosen: &mut Option<(usize, usize)>, pages: &mut [usize; 4]) {
    let data = &report.data;
    let summary = &data["summary"];
    let reach = if summary["machinable_in_setups"] == true { tr!("mill.yes") } else { tr!("mill.no") };
    let counts = tr!("mill.counts", errors = &summary["errors"].to_string(), warnings = &summary["warnings"].to_string());
    let sampled = tr!("mill.sampled", directions = &setups_used(data));
    host.show([Field::status("mill_reach", reach), Field::status("mill_counts", &counts), Field::hint("mill_sampled", &sampled)]);
    for (flag, message) in
        [("shadows_checked", tr!("mill.shadow")), ("thin_walls_checked", tr!("mill.partial_wall")), ("narrow_gaps_checked", tr!("mill.partial_gap"))]
    {
        if data[flag] != true {
            host.show([Field::warning(flag, message)]);
        }
    }
    let labels = [tr!("mill.reach"), tr!("mill.fit"), tr!("mill.thickness"), tr!("mill.unchecked")];
    for (group, items) in report.groups.iter().enumerate() {
        let id = format!("mill_group_{group}");
        let title = format!("{} ({})", labels[group], items.len());
        if items.is_empty() {
            host.show([Field::hint(&id, &title)]);
            continue;
        }
        if !host.expanded(&id, &title, true) {
            if chosen.is_some_and(|(g, _)| g == group) {
                *chosen = None;
                host.request_repaint();
            }
            continue;
        }
        let page = &mut pages[group];
        if items.len() > PAGE {
            let names: Vec<_> = (0..items.len()).step_by(PAGE).map(|start| format!("{}–{}", start + 1, (start + PAGE).min(items.len()))).collect();
            let opts: Vec<_> = names.iter().map(String::as_str).collect();
            let old = *page;
            host.show([Field::choice(&format!("{id}_page"), labels[group], page, &opts)]);
            if old != *page && chosen.is_some_and(|(g, _)| g == group) {
                *chosen = None;
                host.request_repaint();
            }
        }
        let start = *page * PAGE;
        let rows = (start..items.len())
            .take(PAGE)
            .filter_map(|index| {
                let row = report.finding(group, index)?;
                let key = format!("mill_{group}_{index}");
                Some(readout(row, key, *chosen == Some((group, index)), unit, decimals))
            })
            .collect();
        let (mut clicked, mut hovered, mut acted) = (None, None, None);
        host.show([Field::accessory(
            &format!("{id}_rows"),
            Accessory::Readouts {
                namespace: "mill",
                secondary_label: None,
                wrapped: true,
                rows,
                chosen: &mut clicked,
                hovered: &mut hovered,
                acted: &mut acted,
            },
        )]);
        if let Some(i) = clicked {
            let next = (group, start + i);
            *chosen = (*chosen != Some(next)).then_some(next);
            host.request_repaint();
        }
    }
}

fn indices(v: &Value) -> String {
    let ids = v.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n.saturating_add(1).to_string()).collect::<Vec<_>>();
    if ids.is_empty() { "—".into() } else { ids.join(", ") }
}

fn readout(row: &Value, key: String, selected: bool, unit: &str, decimals: u8) -> Readout {
    let kind = match row["kind"].as_str() {
        Some("undercut") => tr!("mill.no"),
        Some("thin_wall") => tr!("mill.thin"),
        Some("sharp_internal_corner") => tr!("mill.sharp"),
        Some("small_internal_radius") => tr!("mill.small"),
        Some("high_ld_ratio") => tr!("mill.deep"),
        Some("no_matching_tool") => tr!("mill.missing"),
        Some("narrow_gap") => tr!("mill.gap"),
        _ => tr!("mill.unchecked"),
    };
    let ids = faces(row).map(|f| format!("#{f}")).collect::<Vec<_>>().join(", ");
    let name = format!("{kind} · {ids}");
    let error = row["severity"] == "error";
    let value = if let Some(surface) = row["surface"].as_str() {
        surface.into()
    } else if error {
        tr!("mill.error").to_owned()
    } else {
        tr!("mill.warning").to_owned()
    };
    let mut details = Vec::new();
    if let (Some(size), Some(limit)) = (row["measured_mm"].as_f64(), row["limit"].as_f64()) {
        let size = crate::prefs::format_length(size, unit, decimals);
        // A depth-to-diameter limit is a ratio. Other limits are lengths.
        details.push(if let Some(ratio) = row["ratio"].as_f64() {
            tr!("mill.ratio", size = &size, ratio = &format!("{ratio:.4}"), limit = &format!("{limit:.4}"))
        } else {
            tr!("mill.size", size = &size, limit = &crate::prefs::format_length(limit, unit, decimals))
        });
    }
    if selected {
        if let Some(index) = row["setup_index"].as_u64() {
            details.push(tr!("mill.related", index = &index.saturating_add(1).to_string()));
        }
        for f in faces(row) {
            let face = f.to_string();
            if let Some(r) = row["face_reach"].as_array().and_then(|a| a.iter().find(|r| r["face"] == f)) {
                details.push(tr!("mill.from", face = &face, setups = &indices(&r["reached"])));
                if r["orientation_only"].as_array().is_some_and(|v| !v.is_empty()) {
                    details.push(tr!("mill.orientation", face = &face, setups = &indices(&r["orientation_only"])));
                }
            } else {
                details.push(tr!("mill.unknown", face = &face));
            }
        }
    }
    Readout {
        key,
        name,
        value,
        selected: Some(selected),
        flagged: error,
        note: (!details.is_empty()).then(|| details.join("\n")),
        ..Default::default()
    }
}

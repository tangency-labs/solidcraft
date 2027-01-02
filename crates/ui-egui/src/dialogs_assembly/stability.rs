//! Read-only support inspection. The model stays at its original pose. Only the displayed
//! study frame and the overlay change when seeking to a sample.
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use solidcraft_engine::cmd::assembly_stability::{contact_frame, inspect};
use solidcraft_engine::doc::{Document, apply_point, mat_inverse};
use solidcraft_engine::schema::assembly_stability::{StabilityResult, StabilitySample};

use super::{Hover, picked_snap, pt, sel_items};
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs_motion::StudyFrame;
use crate::selection::SelInput;
use crate::tool_form::{Control, Field};
use crate::viewport::Proj;
use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;

#[derive(Clone, Debug)]
struct Support {
    pick: Sel,
    world: Vec3,
    local: Option<(u64, Vec3)>,
    attached: bool,
}

impl Support {
    fn new(app: &SolveApp, pick: &Sel) -> Option<Self> {
        let snap = picked_snap(app, pick)?;
        let doc = &app.session.doc;
        let local = snap.param["occurrence"].as_u64().filter(|id| *id != 0).and_then(|id| {
            let frame = contact_frame(doc, id);
            // The command takes an occurrence id, not a path. Never silently attach a
            // nested pick to another instance of its parent.
            if snap.param["path"].as_array().is_some_and(|path| path.len() != 1) || !doc.active_occurrences().any(|o| o.id == id && o.parent == 0) {
                return None;
            }
            Some((id, apply_point(&mat_inverse(&frame)?, snap.at)))
        });
        Some(Self { pick: pick.clone(), world: snap.at, local, attached: false })
    }

    fn parameter(&self) -> Value {
        if self.attached
            && let Some((id, point)) = self.local
        {
            json!({"point": pt(point), "occurrence": id})
        } else {
            json!({"point": pt(self.world)})
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Load {
    enabled: bool,
    grams: String,
    xyz: [String; 3],
    frame: usize,
}

impl Load {
    fn read(&self, doc: &Document) -> Option<(f64, Vec3, Option<u64>)> {
        let number = |text: &str| crate::ui_kit::parse_number(text).filter(|x| x.is_finite());
        let kg = number(&self.grams)? / 1000.0;
        if !(kg > 0.0 && kg < 1e12) {
            return None;
        }
        let [x, y, z] = &self.xyz;
        let point = Vec3::new(number(x)?, number(y)?, number(z)?);
        let id = match self.frame {
            0 => None,
            i => Some(doc.active_occurrences().filter(|o| o.parent == 0).nth(i - 1)?.id),
        };
        Some((kg, point, id))
    }
}

#[derive(Debug)]
struct Answer {
    report: StabilityResult,
    contacts: Vec<[f64; 3]>,
    ground: f64,
    edge: Option<[[f64; 2]; 2]>,
    foot: Option<[f64; 2]>,
    incomplete: bool,
    frame: Option<StudyFrame>,
    sample: Option<usize>,
}

fn evaluate(s: &Session, params: &Value, sample: Option<usize>) -> Result<Answer, String> {
    let v = inspect(s, params, sample).map_err(|e| e.to_string())?;
    if !v.report.margin_mm.is_finite()
        || v.report.samples.iter().any(|row| !row.margin_mm.is_finite() || row.com.iter().any(|c| !c.is_finite()))
        || !v.report.mass_kg.is_finite()
        || v.report.com.iter().any(|c| !c.is_finite())
        || !v.ground.is_finite()
    {
        return Err(tr!("ui.stability_invalid").into());
    }
    let frame = v.frame.as_ref().map(StudyFrame::from_session).transpose()?;
    Ok(Answer { report: v.report, contacts: v.contacts, ground: v.ground, edge: v.edge, foot: v.foot, incomplete: v.incomplete, frame, sample })
}

#[derive(Debug)]
struct Job {
    params: Value,
    answer: Arc<OnceLock<Result<Answer, String>>>,
    stop: solidcraft_engine::kernel::Stop,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

fn start(app: &SolveApp, params: Value, sample: Option<usize>) -> Arc<Job> {
    let job = Arc::new(Job { params, answer: Default::default(), stop: Default::default() });
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let s = app.session.scratch_until(job.stop.clone());
        let (reply, p) = (job.answer.clone(), job.params.clone());
        let failed = tr!("ui.stability_failed").to_owned();
        let spawned = solidcraft_engine::kernel::kernel_thread("stability").spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| evaluate(&s, &p, sample)));
            let _ = reply.set(result.unwrap_or(Err(failed)));
        });
        if spawned.is_ok() {
            return job;
        }
    }
    let _ = job.answer.set(evaluate(&app.session, &job.params, sample));
    job
}

#[derive(Clone, Debug, Default)]
pub struct Stability {
    pub(super) hover: Hover,
    supports: Vec<Support>,
    load: Load,
    study: usize,
    revision: Option<(u64, u64)>,
    job: Option<Arc<Job>>,
    shown: bool,
}

fn placed(s: &Session) -> bool {
    !s.provisional && !s.live_drag_open() && s.pending_poses.is_none() && s.drag_preview.is_none() && s.pending_moves.is_empty()
}

impl Stability {
    fn matches(&self, s: &Session, inputs: &[SelInput]) -> bool {
        placed(s) && self.revision == Some((s.doc_revision(), s.model_revision())) && self.supports.iter().map(|p| &p.pick).eq(sel_items(inputs, 0))
    }

    fn answer(&self) -> Option<&Answer> {
        self.job.as_ref()?.answer.get()?.as_ref().ok()
    }

    pub(super) fn previewing(&self) -> bool {
        self.answer().is_some_and(|a| a.frame.is_some())
    }

    pub(crate) fn frame(&self, app: &SolveApp, inputs: &[SelInput]) -> Option<&StudyFrame> {
        if !self.matches(&app.session, inputs) {
            return None;
        }
        self.answer()?.frame.as_ref()
    }

    fn parameters(&self, doc: &Document) -> Result<Value, &'static str> {
        if !(2..=16).contains(&self.supports.len()) {
            return Err(tr!("ui.stability_pick"));
        }
        let mut p = json!({"contacts": self.supports.iter().map(Support::parameter).collect::<Vec<_>>()});
        if self.load.enabled {
            let (kg, point, id) = self.load.read(doc).ok_or(tr!("ui.stability_invalid"))?;
            p["payload"] = json!({"mass_kg": kg, "point": pt(point)});
            if let Some(id) = id {
                p["payload"]["occurrence"] = json!(id);
            }
        }
        if self.study > 0 {
            let m = doc.assembly.studies.get(self.study - 1).ok_or(tr!("ui.stability_empty"))?;
            if m.steps == 0 || (!m.has_model_keys() && m.keys.iter().all(|key| key.points.is_empty())) {
                return Err(tr!("ui.stability_empty"));
            }
            p["study"] = json!(m.id);
        }
        Ok(p)
    }
}

fn settings(host: &mut impl ToolBody, doc: &Document, f: &mut Stability) {
    for (i, support) in f.supports.iter_mut().enumerate() {
        let key = format!("support_{}", i + 1);
        let label = tr!("ui.stability_point", n = &(i + 1).to_string());
        let world = tr!("ui.stability_world");
        if let Some((id, _)) = support.local
            && let Some(o) = doc.active_occurrences().find(|o| o.id == id)
        {
            let name = format!("{} · #{}", o.name, id);
            host.show([Field::binary(&key, &label, &mut support.attached, [world, &name])]);
        } else {
            host.show([Field::hint(&key, &format!("{label} · {world}"))]);
        }
    }
    let load = &mut f.load;
    host.show([Field::toggle("payload", tr!("ui.stability_payload"), &mut load.enabled)]);
    if load.enabled {
        let names: Vec<_> = doc.active_occurrences().filter(|o| o.parent == 0).map(|o| format!("{} · #{}", o.name, o.id)).collect();
        let mut frames = vec![tr!("ui.stability_world")];
        frames.extend(names.iter().map(String::as_str));
        let [x, y, z] = &mut load.xyz;
        host.show([
            Field::text("payload_mass", tr!("ui.stability_grams"), &mut load.grams, "10"),
            Field::choice("payload_frame", tr!("ui.stability_frame"), &mut load.frame, &frames),
            Field::text("payload_x", tr!("ui.stability_x"), x, "40"),
            Field::text("payload_y", tr!("ui.stability_y"), y, "6"),
            Field::text("payload_z", tr!("ui.stability_z"), z, "6"),
        ]);
    }
    let mut labels = vec![tr!("ui.stability_pose")];
    labels.extend(doc.assembly.studies.iter().map(|m| m.name.as_str()));
    if labels.len() > 1 {
        host.show([Field::choice("stability_study", tr!("ui.stability_study"), &mut f.study, &labels)]);
    }
}

pub(super) fn rows(app: &SolveApp, host: &mut impl ToolBody, f: &mut Stability, inputs: &mut [SelInput]) {
    let s = &app.session;
    let revision = (s.doc_revision(), s.model_revision());
    if !placed(s) || f.revision.is_some_and(|old| old != revision) {
        if f.job.is_some() {
            host.request_repaint();
        }
        *f = Stability::default();
        if let Some(slot) = inputs.first_mut() {
            slot.items.clear();
        }
        host.show([Field::warning("stability_stale", tr!("ui.stability_stale"))]);
        return;
    }
    f.revision = Some(revision);
    if !f.matches(s, inputs) {
        // A pick in a displayed study frame cannot be interpreted as a pick at the
        // original pose. Restore that pose before accepting a new point.
        let preview = f.previewing();
        if f.job.take().is_some() {
            host.request_repaint();
        }
        f.shown = false;
        if preview && let Some(slot) = inputs.first_mut() {
            slot.items.retain(|pick| f.supports.iter().any(|p| p.pick == *pick));
            host.show([Field::hint("stability_repick", tr!("ui.stability_repick"))]);
        }
        let picks = sel_items(inputs, 0);
        if picks.len() > 16 {
            host.show([Field::warning("stability_limit", tr!("ui.stability_pick"))]);
            return;
        }
        let mut next = Vec::new();
        for pick in picks {
            let Some(point) = f.supports.iter().find(|p| &p.pick == pick).cloned().or_else(|| Support::new(app, pick)) else {
                host.show([Field::warning("stability_point", tr!("ui.stability_repick"))]);
                return;
            };
            next.push(point);
        }
        f.supports = next;
        host.request_repaint();
    }
    settings(host, &s.doc, f);
    let params = f.parameters(&s.doc);
    if f.job.as_ref().is_some_and(|job| params.as_ref().ok() != Some(&job.params)) {
        f.job = None;
        f.shown = false;
        host.request_repaint();
    }
    let busy = f.job.as_ref().is_some_and(|job| job.answer.get().is_none());
    let mut check = false;
    host.show([Field::action("stability_check", tr!("ui.stability_check"), params.is_ok() && !busy, &mut check)]);
    let params = match params {
        Ok(p) => p,
        Err(why) => {
            host.show([Field::hint("stability_input", why)]);
            return;
        }
    };
    if busy {
        host.show([Field::status("stability_computing", tr!("ui.stability_busy"))]);
        host.request_frame_after(Duration::from_millis(60));
        return;
    }
    let mut sample = (f.study != 0).then_some(0);
    if let Some(answer) = f.job.as_ref().and_then(|job| job.answer.get()) {
        if !f.shown {
            f.shown = true;
            host.request_repaint();
        }
        match answer {
            Ok(a) => {
                if let Some(target) = results(host, a)
                    && Some(target) != a.sample
                {
                    sample = Some(target);
                    check = true;
                }
            }
            Err(error) => {
                host.show([Field::error_status("stability_problem", error), Field::hint("stability_help", tr!("ui.stability_failed"))]);
            }
        }
    }
    if check {
        f.shown = false;
        f.job = Some(start(app, params, sample));
        host.request_repaint();
    }
}

fn results(host: &mut impl ToolBody, a: &Answer) -> Option<usize> {
    let r = &a.report;
    if a.incomplete {
        host.show([Field::warning("stability_partial", tr!("ui.stability_partial"))]);
    } else if r.margin_mm < 0.0 {
        host.show([Field::warning("stability_outside", tr!("ui.stability_outside"))]);
    } else if r.margin_mm == 0.0 {
        host.show([Field::warning("stability_boundary", tr!("ui.stability_boundary"))]);
    } else {
        host.show([Field::status("stability_inside", tr!("ui.stability_inside"))]);
    }
    let margin = format!("{:+.3}", r.margin_mm);
    let grams = format!("{:.3}", r.mass_kg * 1000.0);
    host.show([Field::hint("stability_total", &tr!("ui.stability_total", mass = &grams))]);
    host.show([Field::hint("stability_margin", &tr!("ui.stability_margin", value = &margin))]);
    if let Some([[x, y], [u, v]]) = a.edge {
        let span = format!("({x:.2}, {y:.2}) – ({u:.2}, {v:.2})");
        host.show([Field::hint("stability_edge", &tr!("ui.stability_edge", edge = &span))]);
    }
    if !a.incomplete
        && let Some(tip) = r.tip
    {
        let angle = format!("{:.3}", tip.angle_deg);
        host.show([Field::hint("stability_tip", &tr!("ui.stability_tip", angle = &angle))]);
    }
    if r.polygon.len() < 3 {
        host.show([Field::warning("stability_line", tr!("ui.stability_line"))]);
    }
    for (i, warning) in r.warnings.iter().enumerate() {
        host.show([Field::warning(&format!("stability_warning_{i}"), warning)]);
    }
    let index = a.sample?;
    host.show([Field::hint("stability_static", tr!("ui.stability_static"))]);
    plot(host, &r.samples, index, a.incomplete)
}

fn extrema(samples: &[StabilitySample]) -> Option<(usize, Option<usize>)> {
    let minimum = samples.iter().enumerate().min_by(|(_, a), (_, b)| a.margin_mm.total_cmp(&b.margin_mm))?.0;
    Some((minimum, samples.iter().position(|row| row.margin_mm < 0.0)))
}

fn plot(host: &mut impl ToolBody, samples: &[StabilitySample], index: usize, diagnostic: bool) -> Option<usize> {
    let selected = samples.get(index)?;
    // The engine withholds unusable series. Only a complete, evenly spaced
    // series can use sample numbers as the horizontal axis.
    let spacing = samples.get(1)?.step - samples.first()?.step;
    if samples.len() < 3
        || !spacing.is_finite()
        || spacing <= 0.0
        || samples.iter().enumerate().any(|(i, row)| {
            !row.step.is_finite()
                || !row.margin_mm.is_finite()
                || row.com.iter().any(|x| !x.is_finite())
                || (row.step - i as f64 * spacing).abs() > 1e-9 * row.step.abs().max(1.0)
        })
    {
        return None;
    }
    if diagnostic {
        host.show([Field::warning("stability_diagnostic", tr!("ui.stability_diagnostic"))]);
    }
    let jumps = if diagnostic { None } else { extrema(samples) };
    let interval = format!("{spacing:.6}");
    let step = format!("{:.3}", selected.step);
    host.show([Field::hint("stability_interval", &tr!("ui.stability_interval", step = &step, interval = &interval))]);
    // Use sample numbers on the chart, even when the study step interval is fractional.
    let xs: Vec<_> = (0..samples.len()).map(|i| i as f64).collect();
    let ys: Vec<_> = samples.iter().map(|row| row.margin_mm).collect();
    let bands: Vec<_> = jumps.and_then(|(_, first)| first).into_iter().map(|i| [i as f64; 2]).collect();
    let last = u32::try_from(samples.len().checked_sub(1)?).ok()?;
    let mut seek = None;
    host.show([Field::control(
        "stability_plot",
        Control::Plot { xs: &xs, ys: &ys, unit: "mm", last, now: index as f64, bands: &bands, seek: &mut seek },
    )]);
    let seek = seek.filter(|at| at.is_finite() && *at >= 0.0 && *at <= f64::from(last)).map(|at| at.round() as usize);
    let Some((min, first)) = jumps else { return seek };
    let mut jump = false;
    let label = tr!("ui.stability_minimum", value = &format!("{:+.3}", samples.get(min)?.margin_mm));
    host.show([Field::action("stability_min", &label, min != index, &mut jump)]);
    if jump {
        return Some(min);
    }
    if let Some(i) = first {
        let label = tr!("ui.stability_first", step = &format!("{:.3}", samples.get(i)?.step));
        host.show([Field::action("stability_first", &label, i != index, &mut jump)]);
        if jump {
            return Some(i);
        }
    }
    seek
}

pub(super) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, f: &Stability, inputs: &[SelInput]) {
    let s = &app.session;
    if !f.matches(s, inputs) {
        return;
    }
    let t = Tokens::get();
    let answer = f.answer();
    if f.load.enabled
        && let Some((_, point, id)) = f.load.read(&s.doc)
    {
        let doc = answer.and_then(|a| a.frame.as_ref()).map_or(s.doc.as_ref(), StudyFrame::document);
        let at = id.map_or(point, |id| apply_point(&contact_frame(doc, id), point));
        if let Some(p) = proj.to_screen(at) {
            painter.circle_stroke(p, 7.0, Stroke::new(2.0, t.warning));
            painter.circle_filled(p, 2.5, t.warning);
        }
    }
    for (i, support) in f.supports.iter().enumerate() {
        let at = answer.and_then(|a| a.contacts.get(i)).map_or(support.world, |&[x, y, z]| Vec3::new(x, y, z));
        if let Some(p) = proj.to_screen(at) {
            painter.circle_filled(p, 3.5, t.accent);
        }
    }
    let Some(a) = answer else { return };
    let project = |[x, y]: [f64; 2]| proj.to_screen(Vec3::new(x, y, a.ground));
    let segment = |p, q, stroke| {
        if let (Some(p), Some(q)) = (project(p), project(q)) {
            painter.line_segment([p, q], stroke);
        }
    };
    let poly = &a.report.polygon;
    for (&p, &q) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        segment(p, q, Stroke::new(2.0, t.accent));
    }
    let colour = if !a.incomplete && a.report.margin_mm < 0.0 { t.interference } else { t.warning };
    if let Some([p, q]) = a.edge {
        segment(p, q, Stroke::new(4.0, colour));
    }
    let [x, y, z] = a.report.com;
    if let Some(foot) = a.foot {
        segment([x, y], foot, Stroke::new(2.0, colour));
    }
    if let Some(p) = project([x, y]) {
        if let Some(q) = proj.to_screen(Vec3::new(x, y, z)) {
            painter.line_segment([p, q], Stroke::new(1.0, t.text_dim));
        }
        painter.circle_filled(p, 5.0, colour);
        painter.circle_stroke(p, 6.0, Stroke::new(1.5, t.text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::Kind;
    use crate::dialogs::tool_body::Picks;
    use crate::dialogs_assembly::Asm;
    use crate::tool_form::Element;

    struct Host(&'static str);

    impl ToolBody for Host {
        fn picks(&mut self, _: Picks<'_>) {}

        fn fields(&mut self, fields: Vec<Field<'_>>) {
            for field in fields {
                if field.id == self.0
                    && let Element::Action { enabled: true, clicked, .. } = field.element
                {
                    *clicked = true;
                }
            }
        }
    }

    #[test]
    fn stability_draws_one_dot_per_support_without_a_joint_origin_on_the_first() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":24,"width":12,"height":6,"corner":[0,0,0]})).unwrap();
        let mut app = SolveApp::new(s, crate::Services::default());
        app.start("assembly.stability");
        let mut dialog = app.dialog.take().unwrap();
        let corners = [(0.0, 0.0), (24.0, 0.0), (24.0, 12.0), (0.0, 12.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
        for point in corners {
            dialog.pick(&app.session, Sel::Vertex { body: "Body1".into(), point });
        }
        let Kind::Assembly(Asm::Stability(f)) = &mut dialog.kind else { panic!("expected the support check") };
        rows(&app, &mut Host(""), f, &mut dialog.inputs);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(720.0, 720.0));
        let proj = Proj { cam: app.cam, vp: app.cam.view_proj(1.0, 100.0), rect, bounds: None };
        // Exercise the shared assembly overlay with no hover, before Check adds the polygon.
        let out = egui::Context::default().run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
            crate::dialogs_assembly::overlay(&app, ui.painter(), &proj, &mut dialog);
        });
        let dots: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Circle(c) => Some(c.center),
                egui::Shape::Noop => None,
                _ => panic!("a picked support should only have a dot"),
            })
            .collect();
        assert_eq!(dots, corners.map(|p| proj.to_screen(p).unwrap()));
        out.drop_without_applying_deltas();
    }

    #[test]
    fn stability_picks_payload_edits_and_close_are_read_only() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":24,"width":12,"height":6,"corner":[0,0,0]})).unwrap();
        s.execute("material.create", &json!({"name":"Test resin","density_g_cm3":1.29})).unwrap();
        s.execute("material.assign", &json!({"bodies":["Body1"],"material":"Test resin"})).unwrap();
        let mut app = SolveApp::new(s, crate::Services::default());
        let original = app.session.doc.clone();
        app.start("assembly.stability");
        let mut dialog = app.dialog.take().unwrap();
        for (x, y) in [(0.0, 0.0), (24.0, 0.0), (24.0, 12.0), (0.0, 12.0)] {
            dialog.pick(&app.session, Sel::Vertex { body: "Body1".into(), point: Vec3::new(x, y, 0.0) });
        }
        let Kind::Assembly(Asm::Stability(f)) = &mut dialog.kind else { panic!("expected the support check") };
        rows(&app, &mut Host("stability_check"), f, &mut dialog.inputs);
        let plain = f.answer().unwrap();
        assert!((plain.report.margin_mm - 6.0).abs() < 1e-6);
        assert!((plain.report.tip.unwrap().angle_deg - 63.434949).abs() < 1e-5);
        assert!((plain.report.mass_kg - 0.00222912).abs() < 1e-9);
        f.load = Load { enabled: true, grams: "10".into(), xyz: ["40".into(), "6".into(), "6".into()], frame: 0 };
        rows(&app, &mut Host(""), f, &mut dialog.inputs);
        assert!(f.answer().is_none());
        rows(&app, &mut Host("stability_check"), f, &mut dialog.inputs);
        let loaded = f.answer().unwrap();
        assert!((loaded.report.margin_mm + 10.896169).abs() < 1e-5 && loaded.report.tip.is_none());
        assert_eq!(loaded.edge, Some([[24.0, 0.0], [24.0, 12.0]]));
        f.load.grams = "NaN".into();
        rows(&app, &mut Host("stability_check"), f, &mut dialog.inputs);
        assert!(f.job.is_none());
        assert!(crate::dialogs::apply_commands(&app, &dialog).unwrap().is_empty());
        drop(dialog);
        assert!(Arc::ptr_eq(&original, &app.session.doc));
    }

    #[test]
    fn stability_uses_the_picked_occurrence_and_rejects_stale_geometry() {
        let mut s = solidcraft_engine_app::session();
        crate::test_support::grounded_boxes(&[("A", 0), ("B", 30)], |id, p| s.execute(id, &p).unwrap());
        let mut app = SolveApp::new(s, crate::Services::default());
        let b = app.session.doc.active_occurrences().find(|o| o.name == "B:1").unwrap().id;
        app.start("assembly.stability");
        let mut dialog = app.dialog.take().unwrap();
        for (body, x) in [("Body1", 0.0), ("Body2", 30.0)] {
            dialog.pick(&app.session, Sel::Vertex { body: body.into(), point: Vec3::new(x, 0.0, 0.0) });
        }
        let Kind::Assembly(Asm::Stability(f)) = &mut dialog.kind else { panic!("expected the support check") };
        rows(&app, &mut Host(""), f, &mut dialog.inputs);
        f.supports[1].attached = true;
        let p = f.parameters(&app.session.doc).unwrap();
        assert!(p["contacts"][0]["occurrence"].is_null());
        assert_eq!(p["contacts"][1]["occurrence"], json!(b));
        rows(&app, &mut Host("stability_check"), f, &mut dialog.inputs);
        assert!(f.answer().unwrap().incomplete);
        app.session.execute("solid.box", &json!({"length":4,"width":3,"height":2,"corner":[80,0,0]})).unwrap();
        assert!(!f.matches(&app.session, &dialog.inputs));
        rows(&app, &mut Host(""), f, &mut dialog.inputs);
        assert!(f.job.is_none() && f.supports.is_empty());
    }

    #[test]
    fn stability_does_not_judge_an_empty_study_or_a_payload_without_a_design() {
        let s = solidcraft_engine_app::session();
        let p = json!({"contacts":[{"point":[0,0,0]},{"point":[1,0,0]},{"point":[0,1,0]}],"payload":{"point":[0.2,0.2,1],"mass_kg":1}});
        assert!(!evaluate(&s, &p, None).is_ok_and(|a| !a.incomplete));
        let mut doc = s.doc.as_ref().clone();
        doc.assembly.studies.push(solidcraft_engine::doc::motion::MotionStudy {
            id: 1,
            name: "Empty".to_owned(),
            steps: 10,
            keys: Vec::new(),
            params: Vec::new(),
            configs: Vec::new(),
        });
        let mut f = Stability { study: 1, ..Stability::default() };
        for world in [Vec3::ZERO, Vec3::X, Vec3::Y] {
            let pick = Sel::Vertex { body: "Body1".into(), point: world };
            f.supports.push(Support { pick, world, local: None, attached: false });
        }
        assert_eq!(f.parameters(&doc).unwrap_err(), tr!("ui.stability_empty"));
    }

    #[test]
    fn stability_diagnostic_plot_allows_seeking_without_a_verdict_or_crossing_marker() {
        #[derive(Default)]
        struct Recorder(Vec<String>);
        impl ToolBody for Recorder {
            fn picks(&mut self, _: Picks<'_>) {}
            fn fields(&mut self, fields: Vec<Field<'_>>) {
                for f in fields {
                    self.0.push(f.id.to_owned());
                    if let Element::Control(Control::Plot { ys, bands, seek, .. }) = f.element {
                        assert!(bands.is_empty());
                        assert_eq!(ys, &[1., 0., -1.]);
                        *seek = Some(2.);
                    }
                }
            }
        }
        let samples =
            (0..3).map(|k| StabilitySample { step: f64::from(k) * 0.5, com: [0.; 3], margin_mm: 1. - f64::from(k), stable: k <= 1 }).collect();
        let mut a = Answer {
            report: StabilityResult { samples, mass_kg: 1., margin_mm: 1., polygon: vec![[0., 0.], [1., 0.], [0., 1.]], ..Default::default() },
            contacts: Vec::new(),
            ground: 0.,
            edge: None,
            foot: None,
            incomplete: true,
            frame: None,
            sample: Some(0),
        };
        let mut host = Recorder::default();
        assert_eq!(results(&mut host, &a), Some(2));
        for id in ["stability_partial", "stability_diagnostic", "stability_interval", "stability_plot"] {
            assert!(host.0.iter().any(|key| key == id), "{id}");
        }
        for id in ["stability_inside", "stability_outside", "stability_boundary", "stability_first", "stability_min", "stability_tip"] {
            assert!(!host.0.iter().any(|key| key == id), "{id}");
        }
        for step in [f64::NAN, 0., 0.75] {
            a.report.samples[1].step = step;
            host.0.clear();
            assert_eq!(results(&mut host, &a), None);
            assert!(!host.0.iter().any(|key| key == "stability_interval" || key == "stability_plot"));
        }
        a.report.samples.clear();
        assert_eq!(results(&mut host, &a), None);
        assert!(!host.0.iter().any(|key| key == "stability_plot"));
    }

    #[test]
    fn stability_minimum_and_first_outside_are_sample_indices() {
        let row = |step, margin_mm| StabilitySample { step, margin_mm, com: [0.0; 3], stable: margin_mm >= 0.0 };
        let data = [row(0.0, 3.0), row(1.5, 0.0), row(3.0, -0.5), row(4.5, -2.0)];
        assert_eq!(extrema(&[]), None);
        assert_eq!(extrema(&data[..2]), Some((1, None)));
        assert_eq!(plot(&mut Host("stability_first"), &data, 0, false), Some(2));
        assert_eq!(plot(&mut Host("stability_min"), &data, 0, false), Some(3));
    }
}

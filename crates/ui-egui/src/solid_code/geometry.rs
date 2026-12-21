//! Explicit inspection only. Contact is a measurement, not a decision about fit.
use crate::{SolveApp, ui_kit};
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::Stop;
use std::collections::BTreeMap;
use std::sync::mpsc;

#[derive(Default)]
struct Report {
    overlaps: usize,
    contacts: usize,
    gaps: usize,
    milling: usize,
    untested: bool,
    findings: Vec<Finding>,
}

struct Finding {
    names: Vec<(String, Option<u64>)>,
    detail: Detail,
}

enum Detail {
    Overlap(f64),
    Contact,
    Gap(f64),
    Milling(String),
    Intended(String),
    Unchecked(String),
}

impl Detail {
    fn text(&self) -> String {
        // Trim representation noise without displaying a non-zero gap as contact.
        let value = |v: f64| {
            if v < 1e-6 { format!("{v:.3e}") } else { format!("{v:.6}").trim_end_matches('0').trim_end_matches('.').to_owned() }
        };
        match self {
            Self::Overlap(v) => format!("{} · {} mm³", tr!("tsx.geometry_overlap"), value(*v)),
            Self::Contact => tr!("tsx.geometry_contact").to_owned(),
            Self::Gap(d) => format!("{} · {} mm", tr!("tsx.geometry_gap"), value(*d)),
            Self::Milling(note) => format!("{} · {note}", tr!("tsx.geometry_milling")),
            Self::Intended(note) => format!("{} · {note}", tr!("tsx.geometry_intended")),
            Self::Unchecked(note) => note.clone(),
        }
    }
}

type Owners = BTreeMap<String, Option<u64>>;

impl Report {
    fn add(&mut self, owners: &Owners, names: &[&str], detail: Detail) {
        match &detail {
            Detail::Overlap(_) => self.overlaps += 1,
            Detail::Contact => self.contacts += 1,
            Detail::Gap(_) => self.gaps += 1,
            Detail::Milling(_) => self.milling += 1,
            Detail::Unchecked(_) => self.untested = true,
            Detail::Intended(_) => {}
        }
        let names = names.iter().map(|name| (name.to_string(), owners.get(*name).copied().flatten())).collect();
        self.findings.push(Finding { names, detail });
    }

    fn pairs(&mut self, result: &Value, owners: &Owners) {
        self.untested |= result["truncated"] != false
            || result["unchecked_count"] != 0
            || result["bodies"].as_u64() != Some(owners.len() as u64)
            || owners.len() < 2;
        for field in ["overlaps", "near", "intended"] {
            let Some(pairs) = result[field].as_array() else {
                self.untested |= field != "intended";
                continue;
            };
            for pair in pairs {
                let (Some(a), Some(b)) = (pair["a"].as_str(), pair["b"].as_str()) else {
                    self.untested = true;
                    continue;
                };
                let detail = if field == "intended" {
                    Detail::Intended(pair["reason"].as_str().unwrap_or_default().to_owned())
                } else if let Some(volume) = pair["volume_mm3"].as_f64().filter(|v| *v > 0.0) {
                    Detail::Overlap(volume)
                } else if let Some(gap) = pair["distance_mm"].as_f64().filter(|d| *d >= 0.0) {
                    if gap == 0.0 { Detail::Contact } else { Detail::Gap(gap) }
                } else {
                    self.untested = true;
                    continue;
                };
                self.add(owners, &[a, b], detail);
            }
        }
    }

    fn milling(&mut self, result: &Value, batch: &[&String], owners: &Owners) {
        self.untested |= ["shadows_checked", "thin_walls_checked", "narrow_gaps_checked"].iter().any(|key| result[*key] != true)
            || result["bodies_checked"]
                .as_array()
                .is_none_or(|checked| checked.len() != batch.len() || !batch.iter().all(|name| checked.iter().any(|b| b == name.as_str())));
        let Some(issues) = result["issues"].as_array() else {
            self.untested = true;
            return;
        };
        for issue in issues {
            if let (Some(body), Some(note)) = (issue["body"].as_str(), issue["message"].as_str()) {
                self.add(owners, &[body], Detail::Milling(note.to_owned()));
            } else {
                self.untested = true;
            }
        }
    }

    fn inspect(mut session: Session, stop: &Stop) -> Result<Self, String> {
        let world = session.world_state().map_err(|e| e.to_string())?;
        let mut report = Self::default();
        let mut owners = Owners::new();
        for body in &world.bodies {
            if body.is_surface() || body.body.is_mesh() {
                report.untested = true;
                continue;
            }
            let feature = session.doc.feature(body.feature).map(|f| f.id);
            owners.entry(body.name.clone()).and_modify(|id| *id = None).or_insert(feature);
        }
        let params = json!({"clearance":0.1,"min_volume":0,"tolerance":0});
        match session.execute("inspect.clearance", &params) {
            Ok(result) => report.pairs(&result, &owners),
            Err(error) => report.add(&owners, &[], Detail::Unchecked(error.to_string())),
        }
        // Machinability accepts 64 solid names per request. Process every batch.
        for batch in owners.keys().collect::<Vec<_>>().chunks(64) {
            if stop.is_stopped() {
                break;
            }
            match session.execute("inspect.machinability", &json!({"bodies":batch,"machine":"3axis"})) {
                Ok(result) => report.milling(&result, batch, &owners),
                Err(error) => report.add(&owners, &[], Detail::Unchecked(error.to_string())),
            }
        }
        Ok(report)
    }
}

struct Job {
    stop: Stop,
    done: mpsc::Receiver<Result<Report, String>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[derive(Default)]
pub(super) struct Inspection {
    revision: u64,
    job: Option<Job>,
    report: Option<Result<Report, String>>,
    current: usize,
}

impl Inspection {
    pub(super) fn cancel(&mut self) {
        if let Some(job) = &self.job {
            job.stop.stop();
        }
        self.report = None;
    }

    pub(super) fn start(&mut self, app: &SolveApp, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        self.revision = app.session.revision;
        self.report = None;
        self.current = 0;
        let stop = Stop::new();
        let within = stop.clone();
        let model = app.session.scratch_until(stop.clone());
        let (send, done) = mpsc::channel();
        let wake = ctx.clone();
        match std::thread::Builder::new().name("code-geometry".into()).stack_size(16 << 20).spawn(move || {
            let answer = within.within(|| Report::inspect(model, &within));
            let _ = send.send(answer);
            wake.request_repaint();
        }) {
            Ok(_) => self.job = Some(Job { stop, done }),
            Err(error) => self.report = Some(Err(error.to_string())),
        }
        ctx.request_repaint();
    }

    pub(super) fn show(&mut self, app: &mut SolveApp, ui: &mut egui::Ui, menu: &mut Vec<ui_kit::Item>, eligible: bool) -> Option<u64> {
        if self.revision != app.session.revision || !eligible {
            self.cancel();
        }
        if let Some(job) = &self.job {
            match job.done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    if !job.stop.is_stopped() && ui_kit::text_button(ui, tr!("tsx.geometry_cancel"), true).clicked() {
                        self.cancel();
                    }
                    return None;
                }
                Ok(report) if !job.stop.is_stopped() => self.report = Some(report),
                Err(mpsc::TryRecvError::Disconnected) if !job.stop.is_stopped() => self.report = Some(Err(tr!("tsx.stopped").to_owned())),
                _ => {}
            }
            self.job = None;
        }
        menu.push(ui_kit::Item::action("geometry", tr!("tsx.geometry_check"), "").on_if(eligible));
        let result = self.report.as_ref()?;
        let mut jump = None;
        let mut dismiss = false;
        if let Ok(report) = result {
            let summary = tr!(
                "tsx.geometry_summary",
                overlaps = &report.overlaps.to_string(),
                contacts = &report.contacts.to_string(),
                gaps = &report.gaps.to_string(),
                milling = &report.milling.to_string()
            );
            ui_kit::text(ui, &summary, ui_kit::Text::Note("geometry_summary"));
            if report.untested {
                ui_kit::text(ui, tr!("tsx.geometry_partial"), ui_kit::Text::Note("geometry_partial"));
            }
            if let Some(item) = report.findings.get(self.current) {
                ui_kit::text(ui, &item.detail.text(), ui_kit::Text::Note("geometry_detail"));
                ui.horizontal_wrapped(|ui| {
                    for (body, feature) in &item.names {
                        if ui_kit::text_button(ui, body, feature.is_some()).clicked() {
                            jump = *feature;
                        }
                    }
                });
            }
        } else if let Err(error) = result {
            ui_kit::text(ui, error, ui_kit::Text::Error("error"));
        }
        ui.horizontal_wrapped(|ui| {
            if let Ok(report) = result
                && report.findings.len() > 1
            {
                if ui_kit::text_button(ui, tr!("prefs.carousel_previous"), self.current > 0).clicked() {
                    self.current = self.current.saturating_sub(1);
                }
                ui_kit::text(ui, &format!("{} / {}", self.current + 1, report.findings.len()), ui_kit::Text::Cell);
                if ui_kit::text_button(ui, tr!("prefs.carousel_next"), self.current + 1 < report.findings.len()).clicked() {
                    self.current += 1;
                }
            }
            dismiss = ui_kit::text_button(ui, tr!("ui.close"), true).clicked();
        });
        if dismiss {
            self.cancel();
        }
        jump
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_separates_overlap_contact_gap_and_milling_on_real_solids() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (x, name, height) in [(0., "Base", 10.), (9., "Slide", 10.), (19., "Seat", 10.), (29.05, "Plate", 0.25)] {
            h.app.run("solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":height,"body_name":name,"operation":"new"})).unwrap();
        }
        h.app.run("code.enable", json!({})).unwrap();
        let session = &h.app.session;
        let start = session.revision;
        let stop = Stop::new();
        let report = Report::inspect(session.scratch_until(stop.clone()), &stop).unwrap();
        assert_eq!((report.overlaps, report.contacts, report.gaps, report.milling), (1, 1, 1, 1));
        assert!(!report.untested);
        let issue = report.findings.iter().find(|v| matches!(v.detail, Detail::Milling(_))).unwrap();
        assert_eq!(issue.names, [("Plate".to_owned(), Some(session.doc.features[3].id))]);
        assert_eq!(session.revision, start);
    }

    #[test]
    fn incomplete_geometry_is_not_reported_as_a_clean_result() {
        let mut owners = Owners::new();
        owners.insert("A".into(), Some(1));
        owners.insert("B".into(), Some(2));
        let mut report = Report::default();
        report.pairs(&json!({"bodies":2,"overlaps":[],"near":[],"unchecked_count":1,"truncated":false}), &owners);
        assert!(report.untested);
        let mut report = Report::default();
        report.milling(
            &json!({"bodies_checked":["A","B"],"issues":[],"thin_walls_checked":true,"narrow_gaps_checked":true,"shadows_checked":false}),
            &owners.keys().collect::<Vec<_>>(),
            &owners,
        );
        assert!(report.untested);
    }

    #[test]
    fn cancelling_discards_the_result_and_stops_the_worker() {
        let stop = Stop::new();
        let (_send, done) = mpsc::channel();
        let mut state = Inspection { job: Some(Job { stop: stop.clone(), done }), report: Some(Ok(Report::default())), ..Default::default() };
        state.cancel();
        assert!(stop.is_stopped());
        assert!(state.report.is_none());
    }
}

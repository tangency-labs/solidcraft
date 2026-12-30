//! Auto Constrain with editable tolerances. The quick action keeps its one-click defaults.
use super::{Document, Field, SolveApp, ToolBody, Value, ValueKind, json, render, value};
use crate::tool_form::{Content, Report};
use solidcraft_engine::sketch::{ConstraintKind, Sketch};
use solidcraft_ui_intent::form::Quantity;

pub(crate) const COMMAND: &str = "sketch.auto_constrain_options";

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub distance: String,
    pub angle: String,
    pub dimensions: bool,
}

impl Options {
    pub(super) fn new(doc: &Document) -> Self {
        Self { distance: crate::length_input::precise(doc, 0.01), angle: "1 deg".into(), dimensions: true }
    }

    pub(super) fn rows(&mut self, host: &mut impl ToolBody) -> bool {
        render(
            host,
            [
                Field::positive("tolerance", "ui.auto_constrain.distance", &mut self.distance, "").with_quantity(Quantity::Length),
                Field::hint("distance_help", tr!("ui.auto_constrain.distance_help")),
                Field::positive("angle_tolerance", "ui.auto_constrain.angle", &mut self.angle, "").with_quantity(Quantity::Angle),
                Field::hint("angle_help", tr!("ui.auto_constrain.angle_help")),
                Field::toggle("dimensions", "ui.auto_constrain.dimensions", &mut self.dimensions),
            ],
        )
    }

    pub(super) fn params(&self, app: &SolveApp) -> Result<Value, String> {
        let distance = tr!(app, "ui.auto_constrain.distance");
        let angle = tr!(app, "ui.auto_constrain.angle");
        let tolerance = value(app, &self.distance, ValueKind::Length, distance)?;
        let degrees = value(app, &self.angle, ValueKind::Angle, angle)?.to_degrees();
        // The script command falls back to defaults outside this range. Never silently
        // substitute a different tolerance for one the user has just entered.
        for (number, label) in [(tolerance, distance), (degrees, angle)] {
            if !(number > 0.0 && number < 1e9) {
                return Err(tr!(app, "ui.auto_constrain.invalid", label = label));
            }
        }
        Ok(json!({"tolerance": tolerance, "angle_tolerance": degrees, "dimensions": self.dimensions}))
    }

    fn current<'a>(&self, app: &'a SolveApp) -> Option<&'a Proposal> {
        let proposal = app.preview.auto_constrain.as_deref()?;
        (app.preview.answer() == Some(Ok(())) && proposal.revision == app.session.revision && proposal.params == self.params(app).ok()?)
            .then_some(proposal)
    }

    pub(crate) fn ready(&self, app: &SolveApp) -> bool {
        self.current(app).is_some_and(|p| !p.added.is_empty())
    }

    pub(crate) fn report(&self, app: &SolveApp, host: &mut impl ToolBody) {
        let Some(p) = self.current(app) else { return };
        let mut lines = vec![Report::line(
            "freedom",
            solidcraft_ui_text::format(if p.dof == 1 { "sketch.dof_left_one" } else { "sketch.dof_left" }, &[("count", &p.dof.to_string())]),
        )];
        if p.stopped {
            lines.push(Report::Note("stopped".into(), tr!(app, "ui.auto_constrain_stopped", count = &p.dof.to_string())));
        }
        if p.added.is_empty() {
            lines.push(Report::line("empty", tr!(app, "ui.auto_constrain.empty")));
        }
        if !p.moved.is_empty() {
            lines.push(Report::line("moved", tr!(app, "ui.auto_constrain.moved", entities = &p.moved)));
        }
        render(host, [Field::content("summary", Content::Report(&lines))]);
        for (dims, id, label) in [(false, "relations", tr!(app, "ui.show_constraints")), (true, "sizes", tr!(app, "ui.show_dimensions"))] {
            let count = p.added.iter().filter(|(_, k, _)| k.is_dimension() == dims).count();
            if count == 0 || !host.expanded(id, &format!("{label} ({count})"), count <= 12) {
                continue;
            }
            let rows: Vec<_> = p
                .added
                .iter()
                .filter(|(_, k, _)| k.is_dimension() == dims)
                .map(|(id, kind, targets)| {
                    let name = match kind {
                        ConstraintKind::DistanceX { .. } => "ΔX".into(),
                        ConstraintKind::DistanceY { .. } => "ΔY".into(),
                        ConstraintKind::Length { .. } => tr!(app, "ui.length").to_string(),
                        _ => crate::sketch_tools::constraint_name(app, kind),
                    };
                    let text = match kind.value() {
                        Some(mm) => format!("{name} · {targets} · {}", crate::length_input::shown(&app.session.doc, mm)),
                        None => format!("{name} · {targets}"),
                    };
                    Report::line(id, text)
                })
                .collect();
            render(host, [Field::content(id, Content::Report(&rows))]);
        }
    }
}

/// Keep the proposals even when no geometry moved (e.g. dimensioning a circle).
pub(crate) struct Proposal {
    revision: u64,
    params: Value,
    pub(crate) dof: u64,
    stopped: bool,
    pub(crate) moved: String,
    pub(crate) added: Vec<(String, ConstraintKind, String)>,
}

/// On the preview worker, read the very sketch the solver produced. No second solve on the UI thread.
pub(crate) fn proposal(s: &solidcraft_engine::Session, params: &Value, preview: &solidcraft_engine::Preview) -> Option<Proposal> {
    let reply = preview.replies.first()?;
    let ids = reply["added"].as_array()?.iter().filter_map(Value::as_str).collect::<std::collections::BTreeSet<_>>();
    let describe = |before: &Sketch, after: &Sketch| {
        // Auto Constrain preserves the indexing of the existing points and curves.
        let changed = |i: usize| before.point(i) != after.point(i);
        let points = after.points.iter().enumerate().filter(|(i, _)| changed(*i)).map(|(_, p)| p.id.as_str());
        let curves = after
            .curves
            .iter()
            .zip(&before.curves)
            .filter(|(a, b)| a.kind != b.kind || a.kind.point_ids().iter().copied().any(changed))
            .map(|(c, _)| c.id.as_str());
        let moved = curves.chain(points).collect::<Vec<_>>().join(", ");
        let added = after
            .constraints
            .iter()
            .filter(|c| ids.contains(c.id.as_str()))
            .map(|c| {
                let (points, curves) = c.kind.indices();
                let targets = points
                    .into_iter()
                    .filter_map(|i| after.points.get(i).map(|p| p.id.as_str()))
                    .chain(curves.into_iter().filter_map(|i| after.curves.get(i).map(|c| c.id.as_str())))
                    .collect::<Vec<_>>()
                    .join(", ");
                (c.id.clone(), c.kind.clone(), targets)
            })
            .collect();
        (moved, added)
    };
    let (moved, added) = if let Some(entry) = s.active_sheet_sketch.as_ref().filter(|_| s.sheet_sketching()) {
        let open = |doc: &Document| doc.drawing(entry.drawing)?.open_sheet_sketch(doc, entry.sketch).ok();
        describe(&open(&s.doc)?.sketch, &open(&preview.doc)?.sketch)
    } else {
        let id = s.active_sketch?;
        describe(&preview.before.sketch(id)?.sketch, &preview.after.sketch(id)?.sketch)
    };
    // The top-level count tracks planar trials. The final solve includes 3D curves and excludes sliding freedoms.
    let dof = reply["sketch"]["dof"].as_u64()?;
    Some(Proposal { revision: s.revision, params: params.clone(), dof, stopped: reply["stopped"] == true, moved, added })
}

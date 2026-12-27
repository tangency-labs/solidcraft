//! Pipe and profile source selection and bounded expression fields for the shared modal preview.
use super::*;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::doc::forms::{Generator, PipeSource};
use solidcraft_engine::geom::CollectBTree as _;
use solidcraft_feature_forms::pipe_network::{EndShape, PipeSettings, SegmentGeometry};
use solidcraft_feature_forms::profile_extrusion::ExtrudeSettings;

// An out-of-range selection leaves the kit dropdown blank until the user chooses a source.
const UNRESOLVED: usize = usize::MAX;
/// The shapes of a free end in the order the Start and End rows offer them, with their labels.
const END_SHAPES: [(EndShape, &str); 5] = [
    (EndShape::Soft, "forms.prototype.pipe_end_soft"),
    (EndShape::Flat, "forms.prototype.pipe_end_flat"),
    (EndShape::Round, "forms.prototype.pipe_end_round"),
    (EndShape::Point, "forms.prototype.pipe_end_point"),
    (EndShape::Open, "forms.prototype.pipe_end_open"),
];
/// The row of `shape` in [`END_SHAPES`].
fn end_row(shape: EndShape) -> usize {
    END_SHAPES.iter().position(|(s, _)| *s == shape).unwrap_or(0)
}

/// Form Extrude's fields. The source rows above them are the pipe's.
struct Extrude {
    distance: String,
    symmetric: bool,
    segments: String,
    layers: String,
    corner_angle: String,
    /// The Form's own corner angle in degrees: kept to its last digit while the field still reads it.
    opened_angle: f64,
    caps: bool,
    /// The closed loops of the chosen sketch, each as the curves around it ([`closed_loops`]).
    loops: Vec<Vec<String>>,
    /// The loop that is the profile: [`UNRESOLVED`] until one of several is chosen.
    chosen_loop: usize,
}
pub(super) struct Inputs {
    extrude: Option<Extrude>,
    source_kind: usize,
    sketches: Vec<(u64, String)>,
    sketch: usize,
    curves: Vec<String>,
    pub(super) diameter: String,
    density: String,
    samples: String,
    /// The rows of [`END_SHAPES`] chosen for the free ends where segments start and end.
    ends: [usize; 2],
    branch: usize,
    pub(super) overrides: std::collections::BTreeMap<String, [String; 2]>,
    pub(super) all_edges: bool,
    missing_edges: bool,
    was_sculpted: bool,
    regenerate: bool,
    source_changed: bool,
}
impl Inputs {
    pub(super) fn new(app: &SolveApp, extrude: bool) -> Self {
        let form = app.session.forms_prototype.as_ref();
        let before = source_state(app);
        let sketches: Vec<_> = before
            .sketches
            .iter()
            .filter(|s| !s.sketch.curves.is_empty() || s.sketch.wires.iter().any(|w| w.pts.len() > 1))
            .take(512)
            .map(|s| (s.feature, s.name.clone()))
            .collect();
        let pipe = form.and_then(|f| f.pipe.as_deref());
        let mut settings = pipe.map_or_else(PipeSettings::default, |p| p.settings.clone());
        let mut source_kind = usize::from(sketches.is_empty());
        if pipe.is_none()
            && source_kind == 1
            && let Some(body) = before.bodies.iter().find(|b| !b.body.is_mesh())
        {
            settings.diameter = (body.body.size() * 0.05).clamp(0.1, 10.0);
        }
        let mut sketch = 0;
        let mut curves = Vec::new();
        if let Some(pipe) = pipe {
            match &pipe.source {
                PipeSource::Sketch { sketch: id, curves: ids } => {
                    source_kind = 0;
                    sketch = sketches.iter().position(|(n, _)| *n == id.0).unwrap_or(UNRESOLVED);
                    curves = ids.clone();
                }
                PipeSource::Edges { .. } => source_kind = 1,
            }
        }
        let extrude = extrude.then(|| {
            let settings = pipe.and_then(|p| p.generator.as_ref()).map(|Generator::Extrude(settings)| settings.clone()).unwrap_or_default();
            Extrude {
                distance: settings.distance.to_string(),
                symmetric: settings.symmetric,
                segments: settings.segments.to_string(),
                layers: settings.layers.to_string(),
                corner_angle: settings.corner_angle.to_string(),
                opened_angle: settings.corner_angle,
                caps: settings.caps,
                loops: Vec::new(),
                chosen_loop: UNRESOLVED,
            }
        });
        let mut inputs = Self {
            extrude,
            source_kind,
            sketches,
            sketch,
            curves,
            diameter: settings.diameter.to_string(),
            density: settings.section_density.to_string(),
            samples: settings.path_samples.to_string(),
            ends: [end_row(settings.start), end_row(settings.end)],
            branch: 0,
            overrides: settings
                .overrides
                .iter()
                .map(|(key, v)| (key.clone(), [v.diameter.unwrap_or(0.0).to_string(), v.samples.unwrap_or(0).to_string()]))
                .collect(),
            all_edges: true,
            missing_edges: false,
            was_sculpted: pipe.is_some_and(|p| !p.follow_path),
            regenerate: false,
            source_changed: false,
        };
        inputs.list_loops(&before);
        inputs
    }
    /// Form Extrude: reads the closed loops of the chosen sketch from `state`. The profile is the
    /// loop its curves go around; with no curves chosen yet, the only loop of a sketch is taken,
    /// and one of several waits for a choice.
    fn list_loops(&mut self, state: &ModelState) {
        let Some(e) = &mut self.extrude else { return };
        e.loops = self.sketches.get(self.sketch).map_or_else(Vec::new, |(id, _)| closed_loops(state, *id));
        if self.curves.is_empty() && e.loops.len() == 1 {
            self.curves = e.loops[0].clone();
        }
        let chosen: BTreeSet<&String> = self.curves.iter().collect_btree_set();
        e.chosen_loop = e.loops.iter().position(|ids| ids.iter().collect_btree_set() == chosen).unwrap_or(UNRESOLVED);
    }
    /// Form Extrude: makes loop `index` of the chosen sketch the profile.
    fn choose_loop(&mut self, index: usize) {
        let Some(e) = &mut self.extrude else { return };
        e.chosen_loop = index;
        self.curves = e.loops.get(index).cloned().unwrap_or_default();
        self.source_changed = true;
    }
}
/// The model state a Form's source is read from: before the Form when it is a saved feature.
fn source_state(app: &SolveApp) -> std::sync::Arc<ModelState> {
    let editing = app.session.forms_prototype.as_ref().and_then(|f| f.editing_feature);
    editing.map_or_else(|| app.session.model.state(), |id| app.session.model.state_before(id))
}
/// The closed loops of sketch `id` in `state`, each as the curves around it, once each and in the
/// order of the sketch's profiles: the outlines of its profiles that are made of whole curves
/// (`Profile::whole_outer_curves`), and the flat loops of a 3D sketch. An outline made of pieces
/// of curves that cross, or that another curve meets, is no loop a Form Extrude takes. Each hole
/// of a profile is the outline of another profile. The sketch's own profile search finds them;
/// the panel only reads them.
fn closed_loops(state: &ModelState, id: u64) -> Vec<Vec<String>> {
    let Some(solved) = state.sketch(id) else { return Vec::new() };
    let flat = solved.profiles.iter().filter_map(|p| p.whole_outer_curves()).map(<[String]>::to_vec);
    let spatial = solved.profiles_3d.iter().map(|p| solidcraft_engine::sketch::distinct_curves(&p.outer_curves));
    let mut seen = BTreeSet::new();
    flat.chain(spatial).filter(|ids| !ids.is_empty() && seen.insert(ids.iter().cloned().collect_btree_set())).collect()
}
/// Whether the panel asks for the loop: of several, or of one when the Form's own curves are no
/// loop of the sketch any more (a curve of it was deleted), so that it can be chosen again.
fn asks_for_loop(e: &Extrude) -> bool {
    !e.loops.is_empty() && (e.loops.len() > 1 || e.chosen_loop == UNRESOLVED)
}
pub(super) fn select_source(app: &SolveApp, state: &mut State, world: Option<&solidcraft_engine::doc::ModelState>) {
    if let Some(PipeSource::Edges { body, edges }) = app.session.forms_prototype.as_ref().and_then(|f| f.pipe.as_ref()).map(|p| &p.source) {
        state.support = state.supports.iter().position(|(name, _)| name == body.as_ref()).unwrap_or(UNRESOLVED);
        let resolved = world.and_then(|world| world.body(body)).and_then(|model| {
            edges
                .iter()
                .map(|e| solidcraft_engine::doc::naming::locate_edge(model, &e.name, e.pick).ok().map(|hit| hit.edge))
                .collect::<Option<BTreeSet<_>>>()
        });
        let resolved = resolved.filter(|indices| indices.len() == edges.len());
        if let Some(pipe) = &mut state.pipe {
            pipe.all_edges = false;
            pipe.missing_edges = resolved.is_none();
        }
        state.support_edges = resolved.unwrap_or_default();
    }
}
pub(super) fn has_sources(state: &State) -> bool {
    state.pipe.as_ref().is_some_and(|p| !p.sketches.is_empty() || !state.supports.is_empty())
}
pub(super) fn cad(state: &State) -> bool {
    state.pipe.as_ref().is_some_and(|p| p.source_kind == 1)
}
pub(super) fn picked(state: &mut State) {
    if let Some(p) = &mut state.pipe {
        p.source_changed = true;
        p.all_edges = false;
        p.missing_edges = false;
        p.overrides.clear();
    }
}
pub(super) fn highlight(state: &State, edge: usize) -> bool {
    state.pipe.as_ref().is_some_and(|p| p.all_edges || state.support_edges.contains(&edge))
}
#[cfg(test)]
pub(super) fn set_regenerate_for_test(state: &mut State) {
    state.pipe.as_mut().unwrap().regenerate = true;
}
/// The shapes the Start and End rows show.
#[cfg(test)]
pub(super) fn ends_for_test(state: &State) -> [EndShape; 2] {
    state.pipe.as_ref().unwrap().ends.map(|row| END_SHAPES[row].0)
}
/// Chooses `ends` in the Start and End rows.
#[cfg(test)]
pub(super) fn set_ends_for_test(state: &mut State, ends: [EndShape; 2]) {
    state.pipe.as_mut().unwrap().ends = ends.map(end_row);
}
#[cfg(test)]
pub(super) fn set_extrude_distance_for_test(state: &mut State, distance: &str) {
    state.pipe.as_mut().unwrap().extrude.as_mut().unwrap().distance = distance.into();
}
/// The loops the panel offers for the chosen sketch, and the index of the one chosen.
#[cfg(test)]
pub(super) fn extrude_loops_for_test(state: &State) -> (Vec<Vec<String>>, usize) {
    let e = state.pipe.as_ref().unwrap().extrude.as_ref().unwrap();
    (e.loops.clone(), e.chosen_loop)
}
/// Whether the panel shows the loop row.
#[cfg(test)]
pub(super) fn extrude_asks_for_loop_for_test(state: &State) -> bool {
    asks_for_loop(state.pipe.as_ref().unwrap().extrude.as_ref().unwrap())
}
/// Chooses loop `index` as the loop row does.
#[cfg(test)]
pub(super) fn choose_extrude_loop_for_test(state: &mut State, index: usize) {
    state.pipe.as_mut().unwrap().choose_loop(index);
}
#[cfg(test)]
pub(super) fn set_extrude_corner_angle_for_test(state: &mut State, corner_angle: &str) {
    state.pipe.as_mut().unwrap().extrude.as_mut().unwrap().corner_angle = corner_angle.into();
}
fn number(app: &SolveApp, text: &str, kind: solidcraft_engine::doc::expr::Kind) -> Result<f64, String> {
    controls::number(app, text, kind).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())
}
fn integer(app: &SolveApp, text: &str, min: usize, max: usize) -> Result<usize, String> {
    let n = number(app, text, solidcraft_engine::doc::expr::Kind::Unitless)?;
    if n.fract() != 0.0 || n < min as f64 || n > max as f64 {
        return Err(tr!(app, "forms.prototype.invalid_number").to_owned());
    }
    Ok(n as usize)
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    use solidcraft_engine::doc::expr::Kind;
    let p = state.pipe.as_ref().ok_or_else(|| tr!(app, "forms.prototype.pipe_source_required").to_owned())?;
    if let Some(e) = &p.extrude {
        let settings = ExtrudeSettings {
            distance: number(app, &e.distance, Kind::Length)?,
            symmetric: e.symmetric,
            segments: integer(app, &e.segments, 3, 256)?,
            layers: integer(app, &e.layers, 1, 64)?,
            // An angle field reads radians and the command takes degrees: rounded, so that 30 stays 30.
            // A field left as it opened is the Form's own angle, which may have more digits.
            corner_angle: if e.corner_angle == e.opened_angle.to_string() {
                e.opened_angle
            } else {
                (number(app, &e.corner_angle, Kind::Angle)?.to_degrees() * 1e9).round() / 1e9
            },
            caps: e.caps,
        };
        settings.validate().map_err(|_| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        let mut given = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
        given["regenerate"] = json!(p.regenerate);
        source(app, state, p, &mut given)?;
        return Ok(json!({"extrude":given}));
    }
    let diameter = number(app, &p.diameter, Kind::Length)?;
    if !(0.1..=10_000.0).contains(&diameter) {
        return Err(tr!(app, "forms.prototype.invalid_number").to_owned());
    }
    let density = integer(app, &p.density, 1, 12)?;
    let samples = integer(app, &p.samples, 1, 20)?;
    let mut overrides = Vec::new();
    for (key, fields) in &p.overrides {
        let d = number(app, &fields[0], Kind::Length)?;
        let n = integer(app, &fields[1], 0, 20)?;
        if d != 0.0 && !(0.1..=10_000.0).contains(&d) {
            return Err(tr!(app, "forms.prototype.invalid_number").to_owned());
        }
        if d != 0.0 || n != 0 {
            overrides.push(json!({"segment":key,"diameter":d,"samples":n}));
        }
    }
    let [start, end] = p.ends.map(|row| END_SHAPES.get(row).map_or(EndShape::Soft, |(shape, _)| *shape));
    let mut given = json!({"diameter":diameter,"section_density":density,"path_samples":samples,"overrides":overrides,"start":start,"end":end,
        "regenerate":p.regenerate});
    source(app, state, p, &mut given)?;
    Ok(json!({"pipe":given}))
}
/// Names the chosen sketch curves or body edges in `given`, unless a sculpted cage keeps its source.
fn source(app: &SolveApp, state: &State, p: &Inputs, given: &mut serde_json::Value) -> Result<(), String> {
    if !(p.was_sculpted && !p.regenerate && !p.source_changed) {
        if p.source_kind == 0 {
            let (id, _) = p.sketches.get(p.sketch).ok_or_else(|| tr!(app, "forms.prototype.pipe_source_required").to_owned())?;
            given["sketch"] = json!(id);
            if !p.curves.is_empty() {
                given["curves"] = json!(p.curves);
            } else if p.extrude.as_ref().is_some_and(|e| e.loops.len() > 1) {
                return Err(tr!(app, "forms.extrude.loop_required").to_owned());
            }
        } else {
            let (body, _) = state.supports.get(state.support).ok_or_else(|| tr!(app, "forms.prototype.pipe_source_required").to_owned())?;
            given["body"] = json!(body);
            if !p.all_edges {
                if p.missing_edges || state.support_edges.is_empty() {
                    return Err(tr!(app, "forms.prototype.pipe_source_required").to_owned());
                }
                given["edges"] = json!(state.support_edges);
            }
        }
    }
    Ok(())
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut p) = state.pipe.take() else {
        return;
    };
    if p.was_sculpted {
        let (label, help) = if p.extrude.is_some() {
            (tr!(app, "forms.extrude.regenerate"), tr!(app, "forms.extrude.sculpted_help"))
        } else {
            (tr!(app, "forms.prototype.pipe_regenerate"), tr!(app, "forms.prototype.pipe_sculpted_help"))
        };
        let r = crate::ui_kit::checkbox(ui, label, &mut p.regenerate);
        crate::scenario::publish_handle("forms_pipe_regenerate", r.rect.center());
        ui.add(egui::Label::new(help).wrap());
    }
    ui.add_enabled_ui(!p.was_sculpted || p.regenerate, |ui| {
        let old = p.source_kind;
        let options = [tr!(app, "forms.prototype.pipe_source_sketch"), tr!(app, "forms.prototype.pipe_source_edges")];
        let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.prototype.pipe_source"), "forms_pipe_source_kind", &mut p.source_kind, &options);
        crate::scenario::publish_handle("forms_pipe_source_kind", r.rect.center());
        if old != p.source_kind {
            p.source_changed = true;
            p.overrides.clear();
            p.branch = 0;
            p.all_edges = true;
            p.missing_edges = false;
            state.support_edges.clear();
            state.picking_support = false;
        }
        if p.source_kind == 0 {
            let labels: Vec<_> = p.sketches.iter().map(|(_, name)| name.as_str()).collect();
            if labels.is_empty() {
                ui.label(tr!(app, "forms.prototype.pipe_source_required"));
            } else {
                let old = p.sketch;
                let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.prototype.pipe_sketch"), "forms_pipe_sketch", &mut p.sketch, &labels);
                crate::scenario::publish_handle("forms_pipe_sketch", r.rect.center());
                if p.sketch == UNRESOLVED {
                    ui.label(tr!(app, "forms.prototype.pipe_source_required"));
                }
                if old != p.sketch {
                    p.curves.clear();
                    p.overrides.clear();
                    p.source_changed = true;
                    p.branch = 0;
                    p.list_loops(&source_state(app));
                }
                if let Some(e) = &p.extrude
                    && asks_for_loop(e)
                {
                    let labels: Vec<_> = (1..=e.loops.len()).map(|i| tr!("forms.extrude.loop_index", index = &i.to_string())).collect();
                    let mut chosen = e.chosen_loop;
                    let r = crate::ui_kit::choice_row(
                        ui,
                        tr!(app, "forms.extrude.loop"),
                        "forms_extrude_loop",
                        &mut chosen,
                        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
                    );
                    crate::scenario::publish_handle("forms_extrude_loop", r.rect.center());
                    if chosen != e.chosen_loop {
                        p.choose_loop(chosen);
                    }
                }
            }
        } else {
            let labels: Vec<_> = state.supports.iter().map(|(name, _)| name.as_str()).collect();
            if labels.is_empty() {
                ui.label(tr!(app, "forms.prototype.pipe_source_required"));
            } else {
                let old = state.support;
                let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.prototype.pipe_body"), "forms_pipe_body", &mut state.support, &labels);
                crate::scenario::publish_handle("forms_pipe_body", r.rect.center());
                if old != state.support {
                    state.support_edges.clear();
                    p.all_edges = true;
                    p.missing_edges = false;
                    p.source_changed = true;
                    p.overrides.clear();
                    p.branch = 0;
                }
                let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.pipe_all_edges"), &mut p.all_edges);
                crate::scenario::publish_handle("forms_pipe_all_edges", r.rect.center());
                if r.changed() {
                    p.source_changed = true;
                    if p.all_edges {
                        p.missing_edges = false;
                    }
                }
                let r = crate::ui_kit::button(
                    ui,
                    tr!(app, "forms.prototype.pipe_pick_edges"),
                    if state.picking_support { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
                );
                crate::scenario::publish_handle("forms_pipe_pick_edges", r.rect.center());
                if r.clicked() {
                    state.picking_support = !state.picking_support;
                    if state.picking_support {
                        p.all_edges = false;
                        p.source_changed = true;
                    }
                }
                if !p.all_edges {
                    ui.label(tr!("forms.prototype.pipe_edges_count", count = &state.support_edges.len().to_string()));
                }
                if state.support == UNRESOLVED || p.missing_edges {
                    ui.label(tr!(app, "forms.prototype.pipe_source_required"));
                }
            }
        }
        if let Some(e) = &mut p.extrude {
            crate::ui_kit::expr_row(ui, tr!(app, "ui.distance"), &mut e.distance);
            let r = crate::ui_kit::checkbox(ui, tr!(app, "ui.symmetric"), &mut e.symmetric);
            crate::scenario::publish_handle("forms_extrude_symmetric", r.rect.center());
            ui.label(tr!(app, "forms.prototype.segments"));
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.segments"), &mut e.segments);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.layers"), &mut e.layers);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.corner_angle"), &mut e.corner_angle);
            let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.extrude.caps"), &mut e.caps);
            crate::scenario::publish_handle("forms_extrude_caps", r.rect.center());
        } else {
            for (key, value) in [
                ("forms.prototype.pipe_diameter", &mut p.diameter),
                ("forms.prototype.pipe_section_density", &mut p.density),
                ("forms.prototype.pipe_path_samples", &mut p.samples),
            ] {
                crate::ui_kit::expr_row(ui, app.tr_by_id(key), value);
            }
            let options: Vec<_> = END_SHAPES.iter().map(|(_, key)| app.tr_by_id(key)).collect();
            for (index, (label, handle)) in
                [(tr!(app, "forms.prototype.pipe_start"), "forms_pipe_start"), (tr!(app, "forms.prototype.pipe_end"), "forms_pipe_end")]
                    .into_iter()
                    .enumerate()
            {
                let r = crate::ui_kit::choice_row(ui, label, handle, &mut p.ends[index], &options);
                crate::scenario::publish_handle(handle, r.rect.center());
            }
            ui.add(egui::Label::new(tr!(app, "forms.prototype.pipe_ends_help")).wrap());
        }
        if p.extrude.is_none()
            && let Some(form) = &app.session.forms_prototype
            && !form.pipe_segments.is_empty()
        {
            ui.separator();
            let options: Vec<_> =
                form.pipe_segments.iter().enumerate().map(|(i, _)| tr!("forms.prototype.pipe_segment", index = &(i + 1).to_string())).collect();
            p.branch = p.branch.min(options.len() - 1);
            let r = crate::ui_kit::choice_row(
                ui,
                tr!(app, "forms.prototype.pipe_branch"),
                "forms_pipe_segment",
                &mut p.branch,
                &options.iter().map(String::as_str).collect::<Vec<_>>(),
            );
            crate::scenario::publish_handle("forms_pipe_segment", r.rect.center());
            if let Some(segment) = form.pipe_segments.get(p.branch) {
                let fields = p.overrides.entry(segment.key.clone()).or_insert_with(|| ["0".into(), "0".into()]);
                crate::ui_kit::expr_row(ui, tr!(app, "forms.prototype.pipe_segment_diameter"), &mut fields[0]);
                crate::ui_kit::expr_row(ui, tr!(app, "forms.prototype.pipe_segment_samples"), &mut fields[1]);
            }
            ui.add(egui::Label::new(tr!(app, "forms.prototype.pipe_inherit")).wrap());
        }
    });
    let help = if p.extrude.is_some() { tr!(app, "forms.extrude.help") } else { tr!(app, "forms.prototype.pipe_help") };
    ui.add(egui::Label::new(help).wrap());
    state.pipe = Some(p);
}
pub(super) fn overlay(app: &SolveApp, ui: &egui::Ui, proj: &Proj, state: &State) {
    let Some(p) = &state.pipe else {
        return;
    };
    if let Some(e) = &p.extrude {
        if p.source_kind == 0 && e.loops.len() > 1 {
            chosen_loop(app, ui, proj, p);
        }
        return;
    }
    let Some(form) = &app.session.forms_prototype else {
        return;
    };
    let Some(segment) = form.pipe_segments.get(p.branch) else {
        return;
    };
    for pair in segment.path.windows(2) {
        if let (Some(a), Some(b)) = (proj.to_screen(form.world_point(pair[0])), proj.to_screen(form.world_point(pair[1]))) {
            ui.painter().line_segment([a, b], Stroke::new(2.5, Tokens::get().accent));
        }
    }
    // A dot where the segment starts, the end the Start row shapes.
    if let Some(start) = start_dot(segment).and_then(|p| proj.to_screen(form.world_point(p))) {
        ui.painter().circle_filled(start, 5.0, Tokens::get().accent);
    }
}
/// Where the dot on a segment's start goes: the first point of its path. A closed loop, as the
/// network found it, has no start.
fn start_dot(segment: &SegmentGeometry) -> Option<Vec3> {
    if segment.closed { None } else { segment.path.first().copied() }
}
/// [`start_dot`] of segment `index` of the open Form.
#[cfg(test)]
pub(super) fn start_dot_for_test(app: &SolveApp, index: usize) -> Option<Vec3> {
    start_dot(&app.session.forms_prototype.as_ref()?.pipe_segments[index])
}
/// Outlines the loop chosen of a sketch's several, as the viewport outlines a profile: the
/// outline of the profile of the sketch whose whole curves are the chosen ones. A loop of a 3D
/// sketch is not outlined.
fn chosen_loop(app: &SolveApp, ui: &egui::Ui, proj: &Proj, p: &Inputs) {
    let Some((id, _)) = p.sketches.get(p.sketch) else { return };
    let chosen: BTreeSet<&String> = p.curves.iter().collect_btree_set();
    if chosen.is_empty() {
        return;
    }
    let world = crate::open_meshing::session_world(&app.session);
    let Some(solved) = world.sketch(*id) else { return };
    let found = solved.profiles.iter().find(|profile| profile.whole_outer_curves().is_some_and(|ids| ids.iter().collect_btree_set() == chosen));
    if let Some(found) = found {
        for part in crate::sketch_display::boundary_parts(&found.region.outer, &solved.plane, proj, app.viewport.pixels_per_point()) {
            outline(ui, proj, &part, false);
        }
    }
}

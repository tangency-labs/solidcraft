//! Pipe and profile source selection and bounded expression fields for the shared modal preview.
use super::*;
use cad_geom::cage_profile::MAX_SECTIONS;
use solidcraft_engine::doc::AxisRef;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::doc::forms::{Generator, PipeSource};
use solidcraft_feature_forms::pipe_network::PipeSettings;
use solidcraft_feature_forms::profile_extrusion::ExtrudeSettings;
use solidcraft_feature_forms::profile_loft::LoftSettings;
use solidcraft_feature_forms::profile_revolution::RevolveSettings;
use solidcraft_feature_forms::profile_sweep::SweepSettings;

// An out-of-range selection leaves the kit dropdown blank until the user chooses a source.
const UNRESOLVED: usize = usize::MAX;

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
/// Form Revolve's fields. The source rows above them are the pipe's.
struct Revolve {
    /// The axes the axis row offers ([`Inputs::list_axes`]).
    axes: Vec<Axis>,
    /// The one chosen: [`UNRESOLVED`] while the Form keeps an axis that the row does not offer.
    axis: usize,
    /// The one the open Form turns about, where the row offers it. While it stays chosen the
    /// command is not given an axis and keeps the Form's, in the words it was given with.
    kept: usize,
    angle: String,
    /// The Form's own angle in degrees, as `opened_corner` is its corner angle: each kept to its
    /// last digit while its field still reads it.
    opened_angle: f64,
    symmetric: bool,
    segments: String,
    around: String,
    corner_angle: String,
    opened_corner: f64,
    caps: bool,
}
/// Form Sweep's fields. The source rows above them are the profile's.
struct Sweep {
    /// The sketch that is the path, by its feature: `None` until one is chosen.
    path: Option<u64>,
    /// The sketch of the open Form's path. While it stays chosen the command is not given a
    /// path and keeps the Form's, with the curves it was given.
    kept: Option<u64>,
    /// Whether the open Form keeps a path the row does not offer, of CAD edges: the command
    /// keeps it while no sketch is chosen.
    keeps_edges: bool,
    segments: String,
    along: String,
    corner_angle: String,
    opened_corner: f64,
    twist: String,
    opened_twist: f64,
    scale: String,
    caps: bool,
}
/// Form Loft's fields. Its sections take the place of the source rows: each is a sketch of the
/// list, whose curves are all of it unless the Form names some.
struct Loft {
    /// The sketch of each section in loft order, as an index into the list: [`UNRESOLVED`] for
    /// one that is CAD edges or a sketch the list does not have.
    rows: Vec<usize>,
    /// The curves each section names, kept until its sketch is changed: none for the whole sketch.
    curves: Vec<Vec<String>>,
    /// Whether the rows still read the open Form's sections. Then the command is not given any
    /// and keeps the Form's, CAD edges among them.
    kept: bool,
    segments: String,
    layers: String,
    corner_angle: String,
    opened_corner: f64,
    caps: bool,
}
/// An axis the panel offers for a Form Revolve.
#[derive(Clone, Debug, PartialEq)]
enum Axis {
    /// A straight line of the profile's sketch, by its id.
    Line(String),
    /// The world X, Y or Z axis through the origin: 0, 1 or 2.
    World(usize),
}
const WORLD_AXES: [&str; 3] = ["forms.revolve.axis_x", "forms.revolve.axis_y", "forms.revolve.axis_z"];
/// The fields of the tool that makes something else of the source curves than a pipe.
enum Generated {
    Extrude(Extrude),
    Revolve(Revolve),
    Loft(Loft),
    Sweep(Sweep),
}
pub(super) struct Inputs {
    generated: Option<Generated>,
    source_kind: usize,
    sketches: Vec<(u64, String)>,
    sketch: usize,
    curves: Vec<String>,
    pub(super) diameter: String,
    density: String,
    samples: String,
    branch: usize,
    pub(super) overrides: std::collections::BTreeMap<String, [String; 2]>,
    pub(super) all_edges: bool,
    missing_edges: bool,
    was_sculpted: bool,
    regenerate: bool,
    source_changed: bool,
}
impl Inputs {
    pub(super) fn new(app: &SolveApp, mode: Mode) -> Self {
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
        let generator = pipe.and_then(|p| p.generator.as_ref());
        let generated = match mode {
            Mode::Extrude => {
                let settings = match generator {
                    Some(Generator::Extrude(settings)) => settings.clone(),
                    _ => ExtrudeSettings::default(),
                };
                Some(Generated::Extrude(Extrude {
                    distance: settings.distance.to_string(),
                    symmetric: settings.symmetric,
                    segments: settings.segments.to_string(),
                    layers: settings.layers.to_string(),
                    corner_angle: settings.corner_angle.to_string(),
                    opened_angle: settings.corner_angle,
                    caps: settings.caps,
                    loops: Vec::new(),
                    chosen_loop: UNRESOLVED,
                }))
            }
            Mode::Revolve => {
                let settings = match generator {
                    Some(Generator::Revolve(revolve)) => revolve.settings.clone(),
                    _ => RevolveSettings::default(),
                };
                Some(Generated::Revolve(Revolve {
                    axes: Vec::new(),
                    axis: UNRESOLVED,
                    kept: UNRESOLVED,
                    angle: settings.angle.to_string(),
                    opened_angle: settings.angle,
                    symmetric: settings.symmetric,
                    segments: settings.segments.to_string(),
                    around: settings.around.to_string(),
                    corner_angle: settings.corner_angle.to_string(),
                    opened_corner: settings.corner_angle,
                    caps: settings.caps,
                }))
            }
            Mode::Sweep => {
                let (settings, kept) = match generator {
                    Some(Generator::Sweep(sweep)) => (sweep.settings.clone(), Some(&sweep.path)),
                    _ => (SweepSettings::default(), None),
                };
                let kept_sketch = match kept {
                    Some(PipeSource::Sketch { sketch, .. }) => Some(sketch.0),
                    _ => None,
                };
                Some(Generated::Sweep(Sweep {
                    path: kept_sketch,
                    kept: kept_sketch,
                    keeps_edges: matches!(kept, Some(PipeSource::Edges { .. })),
                    segments: settings.segments.to_string(),
                    along: settings.along.to_string(),
                    corner_angle: settings.corner_angle.to_string(),
                    opened_corner: settings.corner_angle,
                    twist: settings.twist.to_string(),
                    opened_twist: settings.twist,
                    scale: settings.scale.to_string(),
                    caps: settings.caps,
                }))
            }
            Mode::Loft => {
                let (settings, kept) = match generator {
                    Some(Generator::Loft(loft)) => (loft.settings.clone(), true),
                    _ => (LoftSettings::default(), false),
                };
                // The open Form's sections, or the first two sketches of the list for a new loft.
                let (rows, curves) = match (kept, pipe) {
                    (true, Some(pipe)) => pipe
                        .sources()
                        .map(|source| match source {
                            PipeSource::Sketch { sketch: id, curves } => {
                                (sketches.iter().position(|(n, _)| *n == id.0).unwrap_or(UNRESOLVED), curves.clone())
                            }
                            PipeSource::Edges { .. } => (UNRESOLVED, Vec::new()),
                        })
                        .unzip(),
                    _ => ((0..2).map(|index| if index < sketches.len() { index } else { UNRESOLVED }).collect(), vec![Vec::new(); 2]),
                };
                source_kind = 0;
                Some(Generated::Loft(Loft {
                    rows,
                    curves,
                    kept,
                    segments: settings.segments.to_string(),
                    layers: settings.layers.to_string(),
                    corner_angle: settings.corner_angle.to_string(),
                    opened_corner: settings.corner_angle,
                    caps: settings.caps,
                }))
            }
            _ => None,
        };
        let mut inputs = Self {
            generated,
            source_kind,
            sketches,
            sketch,
            curves,
            diameter: settings.diameter.to_string(),
            density: settings.section_density.to_string(),
            samples: settings.path_samples.to_string(),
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
        let kept = match generator {
            Some(Generator::Revolve(revolve)) => Some(&revolve.axis),
            _ => None,
        };
        inputs.list_axes(&before, kept);
        inputs.settle_path();
        inputs
    }
    fn extrude(&self) -> Option<&Extrude> {
        match &self.generated {
            Some(Generated::Extrude(e)) => Some(e),
            _ => None,
        }
    }
    fn extrude_mut(&mut self) -> Option<&mut Extrude> {
        match &mut self.generated {
            Some(Generated::Extrude(e)) => Some(e),
            _ => None,
        }
    }
    fn revolve(&self) -> Option<&Revolve> {
        match &self.generated {
            Some(Generated::Revolve(r)) => Some(r),
            _ => None,
        }
    }
    fn revolve_mut(&mut self) -> Option<&mut Revolve> {
        match &mut self.generated {
            Some(Generated::Revolve(r)) => Some(r),
            _ => None,
        }
    }
    fn loft(&self) -> Option<&Loft> {
        match &self.generated {
            Some(Generated::Loft(l)) => Some(l),
            _ => None,
        }
    }
    fn sweep(&self) -> Option<&Sweep> {
        match &self.generated {
            Some(Generated::Sweep(s)) => Some(s),
            _ => None,
        }
    }
    fn sweep_mut(&mut self) -> Option<&mut Sweep> {
        match &mut self.generated {
            Some(Generated::Sweep(s)) => Some(s),
            _ => None,
        }
    }
    /// The sketch of the chosen profile, by its feature: none for a profile of CAD edges.
    fn profile_sketch(&self) -> Option<u64> {
        if self.source_kind == 0 { self.sketches.get(self.sketch).map(|(id, _)| *id) } else { None }
    }
    /// Form Sweep: the sketches the path row offers, all but the profile's own. A path in the
    /// profile's sketch, or of CAD edges, is given by command.
    fn path_sketches(&self) -> Vec<&(u64, String)> {
        let profile = self.profile_sketch();
        self.sketches.iter().filter(|(id, _)| Some(*id) != profile).collect()
    }
    /// Form Sweep: a path the row no longer offers, the profile's own sketch, is chosen no more,
    /// unless it is the open Form's own; with none chosen, the only sketch the row offers is
    /// taken, and one of several waits for a choice.
    fn settle_path(&mut self) {
        let offered: Vec<u64> = self.path_sketches().iter().map(|(id, _)| *id).collect();
        let Some(Generated::Sweep(s)) = &mut self.generated else { return };
        if s.path.is_some_and(|path| !offered.contains(&path) && s.kept != Some(path)) {
            s.path = None;
        }
        if s.path.is_none() && !s.keeps_edges && offered.len() == 1 {
            s.path = offered.first().copied();
        }
    }
    /// Form Revolve: lists the axes for the chosen source from `state` and chooses one. A sketch
    /// offers its straight lines, those drawn as centerlines first, then its other construction
    /// lines, then the rest; every source offers the X, Y and Z axes of the Form's component.
    /// The axis chosen is `kept`, the one the open Form turns about, when the list has it. A
    /// Form that keeps another axis (a CAD edge, a line of another sketch, a sketch axis, a
    /// construction axis, a stated line) has none chosen, and the command then keeps the
    /// Form's. Without a Form's axis the first line of the list is taken. A sketch without a
    /// line takes the first of X, Y and Z that lies in its plane, as a Revolve needs it: X on
    /// the XY plane. CAD edges, and a sketch whose plane holds none of them, take Z.
    fn list_axes(&mut self, state: &ModelState, kept: Option<&AxisRef>) {
        let sketch = if self.source_kind == 0 { self.sketches.get(self.sketch).and_then(|(id, _)| state.sketch(*id)) } else { None };
        let Some(Generated::Revolve(r)) = &mut self.generated else { return };
        let mut lines: Vec<_> = sketch
            .iter()
            .flat_map(|solved| &solved.sketch.curves)
            .filter(|curve| matches!(curve.kind, solidcraft_engine::sketch::CurveKind::Line { .. }))
            .map(|curve| (if curve.centerline { 0 } else { 1 + usize::from(!curve.construction) }, curve.id.clone()))
            .take(256)
            .collect();
        lines.sort_by_key(|(rank, _)| *rank);
        r.axes = lines.into_iter().map(|(_, id)| Axis::Line(id)).chain((0..3).map(Axis::World)).collect();
        let world = lines_first_world(&r.axes);
        // The test a Revolve makes of a world axis.
        let in_plane = solidcraft_engine::doc::world_axis_in_plane;
        r.axis = match kept {
            None if world > 0 => 0,
            None => sketch.and_then(|solved| [Vec3::X, Vec3::Y, Vec3::Z].into_iter().position(|d| in_plane(&solved.plane, d))).unwrap_or(2),
            // A line of the profile's sketch, whether the axis names that sketch or leaves it out.
            Some(AxisRef::SketchLine { curve, sketch: of }) if sketch.is_some_and(|solved| of.is_none_or(|of| of == solved.feature)) => {
                r.axes.iter().position(|axis| *axis == Axis::Line(curve.clone())).unwrap_or(UNRESOLVED)
            }
            Some(AxisRef::World { axis }) => ["X", "Y", "Z"].iter().position(|name| name == axis).map_or(UNRESOLVED, |index| world + index),
            Some(_) => UNRESOLVED,
        };
        r.kept = if kept.is_some() { r.axis } else { UNRESOLVED };
    }
    /// Form Extrude: reads the closed loops of the chosen sketch from `state`. The profile is the
    /// loop its curves go around; with no curves chosen yet, the only loop of a sketch is taken,
    /// and one of several waits for a choice.
    fn list_loops(&mut self, state: &ModelState) {
        let Some(Generated::Extrude(e)) = &mut self.generated else { return };
        e.loops = self.sketches.get(self.sketch).map_or_else(Vec::new, |(id, _)| closed_loops(state, *id));
        if self.curves.is_empty() && e.loops.len() == 1 {
            self.curves = e.loops[0].clone();
        }
        let chosen: BTreeSet<&String> = self.curves.iter().collect();
        e.chosen_loop = e.loops.iter().position(|ids| ids.iter().collect::<BTreeSet<_>>() == chosen).unwrap_or(UNRESOLVED);
    }
    /// Form Extrude: makes loop `index` of the chosen sketch the profile.
    fn choose_loop(&mut self, index: usize) {
        let Some(Generated::Extrude(e)) = &mut self.generated else { return };
        e.chosen_loop = index;
        self.curves = e.loops.get(index).cloned().unwrap_or_default();
        self.source_changed = true;
    }
}
/// Where the world axes begin in `axes`, after the sketch's lines.
fn lines_first_world(axes: &[Axis]) -> usize {
    axes.iter().position(|axis| matches!(axis, Axis::World(_))).unwrap_or(axes.len())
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
    flat.chain(spatial).filter(|ids| !ids.is_empty() && seen.insert(ids.iter().cloned().collect::<BTreeSet<_>>())).collect()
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
/// Form Sweep: whether the panel has a path to offer, for the profile chosen or for one of CAD
/// edges, or the open Form keeps one. Another tool needs none.
pub(super) fn has_path(state: &State) -> bool {
    let edges = !state.supports.is_empty() && !state.pipe.as_ref().is_some_and(|p| p.sketches.is_empty());
    state.pipe.as_ref().is_none_or(|p| p.sweep().is_none_or(|w| w.path.is_some() || w.keeps_edges || edges || !p.path_sketches().is_empty()))
}
pub(super) fn cad(state: &State) -> bool {
    state.pipe.as_ref().is_some_and(|p| p.source_kind == 1 && p.loft().is_none())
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
#[cfg(test)]
pub(super) fn set_extrude_distance_for_test(state: &mut State, distance: &str) {
    state.pipe.as_mut().unwrap().extrude_mut().unwrap().distance = distance.into();
}
/// The loops the panel offers for the chosen sketch, and the index of the one chosen.
#[cfg(test)]
pub(super) fn extrude_loops_for_test(state: &State) -> (Vec<Vec<String>>, usize) {
    let e = state.pipe.as_ref().unwrap().extrude().unwrap();
    (e.loops.clone(), e.chosen_loop)
}
/// Whether the panel shows the loop row.
#[cfg(test)]
pub(super) fn extrude_asks_for_loop_for_test(state: &State) -> bool {
    asks_for_loop(state.pipe.as_ref().unwrap().extrude().unwrap())
}
/// Chooses loop `index` as the loop row does.
#[cfg(test)]
pub(super) fn choose_extrude_loop_for_test(state: &mut State, index: usize) {
    state.pipe.as_mut().unwrap().choose_loop(index);
}
/// The sketch of each Form Loft section as the rows read it, `None` for one they do not offer.
#[cfg(test)]
pub(super) fn loft_rows_for_test(state: &State) -> Vec<Option<u64>> {
    let p = state.pipe.as_ref().unwrap();
    let Some(Generated::Loft(l)) = &p.generated else { panic!("a loft") };
    l.rows.iter().map(|&row| p.sketches.get(row).map(|(id, _)| *id)).collect()
}
/// Gives the Form Loft section rows the sketches `ids`, as choosing them in the rows does.
#[cfg(test)]
pub(super) fn set_loft_rows_for_test(state: &mut State, ids: &[u64]) {
    let p = state.pipe.as_mut().unwrap();
    let rows = ids.iter().map(|id| p.sketches.iter().position(|(n, _)| n == id).unwrap()).collect();
    let Some(Generated::Loft(l)) = &mut p.generated else { panic!("a loft") };
    l.curves = vec![Vec::new(); ids.len()];
    l.rows = rows;
    l.kept = false;
}
/// Types `text` into the field `field` of Form Loft: `segments`, `layers` or `corner_angle`.
#[cfg(test)]
pub(super) fn set_loft_field_for_test(state: &mut State, field: &str, text: &str) {
    let Some(Generated::Loft(l)) = &mut state.pipe.as_mut().unwrap().generated else { panic!("a loft") };
    let target = match field {
        "segments" => &mut l.segments,
        "layers" => &mut l.layers,
        "corner_angle" => &mut l.corner_angle,
        other => panic!("no field {other}"),
    };
    *target = text.into();
}
#[cfg(test)]
pub(super) fn set_extrude_corner_angle_for_test(state: &mut State, corner_angle: &str) {
    state.pipe.as_mut().unwrap().extrude_mut().unwrap().corner_angle = corner_angle.into();
}
/// The axes the axis row offers, as the ids of sketch lines and `X`, `Y` or `Z`, and the index
/// of the one chosen.
#[cfg(test)]
pub(super) fn revolve_axes_for_test(state: &State) -> (Vec<String>, usize) {
    let r = state.pipe.as_ref().unwrap().revolve().unwrap();
    let name = |axis: &Axis| match axis {
        Axis::Line(id) => id.clone(),
        Axis::World(index) => ["X", "Y", "Z"][*index].to_owned(),
    };
    (r.axes.iter().map(name).collect(), r.axis)
}
/// Chooses axis `index` as the axis row does.
#[cfg(test)]
pub(super) fn choose_revolve_axis_for_test(state: &mut State, index: usize) {
    state.pipe.as_mut().unwrap().revolve_mut().unwrap().axis = index;
}
/// Types `text` into the field `field` of Form Revolve: `angle`, `segments`, `around` or `corner_angle`.
#[cfg(test)]
pub(super) fn set_revolve_field_for_test(state: &mut State, field: &str, text: &str) {
    let r = state.pipe.as_mut().unwrap().revolve_mut().unwrap();
    let target = match field {
        "angle" => &mut r.angle,
        "segments" => &mut r.segments,
        "around" => &mut r.around,
        "corner_angle" => &mut r.corner_angle,
        other => panic!("no field {other}"),
    };
    *target = text.into();
}
/// The sketches the path row offers, by name, and the index of the one chosen.
#[cfg(test)]
pub(super) fn sweep_paths_for_test(state: &State) -> (Vec<String>, usize) {
    let p = state.pipe.as_ref().unwrap();
    let offered = p.path_sketches();
    let chosen = p.sweep().unwrap().path;
    (offered.iter().map(|(_, name)| name.clone()).collect(), offered.iter().position(|(id, _)| Some(*id) == chosen).unwrap_or(UNRESOLVED))
}
/// Chooses the path `index` of those the path row offers, as the row does.
#[cfg(test)]
pub(super) fn choose_sweep_path_for_test(state: &mut State, index: usize) {
    let p = state.pipe.as_mut().unwrap();
    let path = p.path_sketches().get(index).map(|(id, _)| *id);
    p.sweep_mut().unwrap().path = path;
}
/// Types `text` into the field `field` of Form Sweep: `segments`, `along`, `corner_angle`,
/// `twist` or `scale`.
#[cfg(test)]
pub(super) fn set_sweep_field_for_test(state: &mut State, field: &str, text: &str) {
    let s = state.pipe.as_mut().unwrap().sweep_mut().unwrap();
    let target = match field {
        "segments" => &mut s.segments,
        "along" => &mut s.along,
        "corner_angle" => &mut s.corner_angle,
        "twist" => &mut s.twist,
        "scale" => &mut s.scale,
        other => panic!("no field {other}"),
    };
    *target = text.into();
}
/// The degrees an angle field reads. An angle field reads radians and the commands take degrees:
/// rounded, so that 30 stays 30. A field left as it opened is the Form's own angle `opened`,
/// which may have more digits.
fn degrees(app: &SolveApp, text: &str, opened: f64) -> Result<f64, String> {
    if text == opened.to_string() {
        return Ok(opened);
    }
    Ok((number(app, text, solidcraft_engine::doc::expr::Kind::Angle)?.to_degrees() * 1e9).round() / 1e9)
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
    if let Some(l) = p.loft() {
        let settings = LoftSettings {
            segments: integer(app, &l.segments, 3, 256)?,
            layers: integer(app, &l.layers, 1, 64)?,
            corner_angle: degrees(app, &l.corner_angle, l.opened_corner)?,
            caps: l.caps,
        };
        settings.validate().map_err(|_| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        let mut given = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
        given["regenerate"] = json!(p.regenerate);
        // Rows that still read the Form's sections leave them to the command, which keeps them.
        if !(l.kept || (p.was_sculpted && !p.regenerate)) {
            let mut sections = Vec::new();
            for (&row, curves) in l.rows.iter().zip(&l.curves) {
                let (id, _) = p.sketches.get(row).ok_or_else(|| tr!(app, "forms.loft.sections_required").to_owned())?;
                sections.push(if curves.is_empty() { json!({"sketch":id}) } else { json!({"sketch":id,"curves":curves}) });
            }
            if sections.len() < 2 {
                return Err(tr!(app, "forms.loft.sections_required").to_owned());
            }
            given["sections"] = json!(sections);
        }
        return Ok(json!({"loft":given}));
    }
    if let Some(w) = p.sweep() {
        let settings = SweepSettings {
            segments: integer(app, &w.segments, 1, 256)?,
            along: integer(app, &w.along, 1, 256)?,
            corner_angle: degrees(app, &w.corner_angle, w.opened_corner)?,
            twist: degrees(app, &w.twist, w.opened_twist)?,
            scale: number(app, &w.scale, Kind::Unitless)?,
            caps: w.caps,
        };
        settings.validate().map_err(|_| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        let mut given = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
        given["regenerate"] = json!(p.regenerate);
        source(app, state, p, &mut given)?;
        // With the Form's own path still chosen, or a path of edges and none chosen, the command
        // keeps the path the Form has.
        match w.path {
            Some(path) if Some(path) != w.kept => given["path_sketch"] = json!(path),
            Some(_) => {}
            None if w.keeps_edges => {}
            None => return Err(tr!(app, "forms.sweep.path_required").to_owned()),
        }
        return Ok(json!({"sweep":given}));
    }
    if let Some(r) = p.revolve() {
        let settings = RevolveSettings {
            angle: degrees(app, &r.angle, r.opened_angle)?,
            symmetric: r.symmetric,
            segments: integer(app, &r.segments, 1, 256)?,
            around: integer(app, &r.around, 1, 256)?,
            corner_angle: degrees(app, &r.corner_angle, r.opened_corner)?,
            caps: r.caps,
        };
        settings.validate().map_err(|_| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        let mut given = serde_json::to_value(&settings).map_err(|e| e.to_string())?;
        given["regenerate"] = json!(p.regenerate);
        source(app, state, p, &mut given)?;
        // With no axis chosen, or the Form's own still chosen, the command keeps the one the
        // Form has. A line is named as one of the profile's sketch, which it then follows.
        match r.axes.get(r.axis).filter(|_| r.axis != r.kept) {
            Some(Axis::Line(id)) => given["axis"] = json!({"curve":id}),
            Some(Axis::World(index)) => given["axis"] = json!(["X", "Y", "Z"][*index]),
            None => {}
        }
        return Ok(json!({"revolve":given}));
    }
    if let Some(e) = p.extrude() {
        let settings = ExtrudeSettings {
            distance: number(app, &e.distance, Kind::Length)?,
            symmetric: e.symmetric,
            segments: integer(app, &e.segments, 3, 256)?,
            layers: integer(app, &e.layers, 1, 64)?,
            corner_angle: degrees(app, &e.corner_angle, e.opened_angle)?,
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
    let mut given = json!({"diameter":diameter,"section_density":density,"path_samples":samples,"overrides":overrides,"regenerate":p.regenerate});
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
            } else if p.extrude().is_some_and(|e| e.loops.len() > 1) {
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
        let (label, help) = match &p.generated {
            Some(Generated::Extrude(_)) => (tr!(app, "forms.extrude.regenerate"), tr!(app, "forms.extrude.sculpted_help")),
            Some(Generated::Revolve(_)) => (tr!(app, "forms.revolve.regenerate"), tr!(app, "forms.revolve.sculpted_help")),
            Some(Generated::Loft(_)) => (tr!(app, "forms.loft.regenerate"), tr!(app, "forms.loft.sculpted_help")),
            Some(Generated::Sweep(_)) => (tr!(app, "forms.sweep.regenerate"), tr!(app, "forms.sweep.sculpted_help")),
            None => (tr!(app, "forms.prototype.pipe_regenerate"), tr!(app, "forms.prototype.pipe_sculpted_help")),
        };
        let r = crate::ui_kit::checkbox(ui, label, &mut p.regenerate);
        crate::scenario::publish_handle("forms_pipe_regenerate", r.rect.center());
        ui.add(egui::Label::new(help).wrap());
    }
    ui.add_enabled_ui(!p.was_sculpted || p.regenerate, |ui| {
        if let Some(Generated::Loft(l)) = &mut p.generated {
            loft_rows(app, ui, &p.sketches, l);
            return;
        }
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
            p.list_axes(&source_state(app), None);
            p.settle_path();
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
                    p.list_axes(&source_state(app), None);
                    p.settle_path();
                }
                if let Some(e) = p.extrude()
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
        let offered: Vec<(u64, String)> = if p.sweep().is_some() { p.path_sketches().into_iter().cloned().collect() } else { Vec::new() };
        if let Some(w) = p.sweep_mut() {
            let mut chosen = offered.iter().position(|(id, _)| Some(*id) == w.path).unwrap_or(UNRESOLVED);
            let labels: Vec<_> = offered.iter().map(|(_, name)| name.as_str()).collect();
            let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.sweep.path"), "forms_sweep_path", &mut chosen, &labels);
            crate::scenario::publish_handle("forms_sweep_path", r.rect.center());
            if let Some((id, _)) = offered.get(chosen) {
                w.path = Some(*id);
            } else if w.path.is_none() && !w.keeps_edges {
                ui.label(tr!(app, "forms.sweep.path_required"));
            }
            ui.label(tr!(app, "forms.prototype.segments"));
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.segments"), &mut w.segments);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.sweep.along"), &mut w.along);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.corner_angle"), &mut w.corner_angle);
            crate::ui_kit::expr_row(ui, tr!(app, "ui.twist"), &mut w.twist);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.sweep.scale"), &mut w.scale);
            let caps = crate::ui_kit::checkbox(ui, tr!(app, "forms.extrude.caps"), &mut w.caps);
            crate::scenario::publish_handle("forms_sweep_caps", caps.rect.center());
        } else if let Some(r) = p.revolve_mut() {
            let labels: Vec<_> = r
                .axes
                .iter()
                .map(|axis| match axis {
                    Axis::Line(id) => id.as_str(),
                    Axis::World(index) => app.tr_by_id(WORLD_AXES[*index]),
                })
                .collect();
            let chosen = crate::ui_kit::choice_row(ui, tr!(app, "ui.axis"), "forms_revolve_axis", &mut r.axis, &labels);
            crate::scenario::publish_handle("forms_revolve_axis", chosen.rect.center());
            crate::ui_kit::expr_row(ui, tr!(app, "ui.angle"), &mut r.angle);
            let symmetric = crate::ui_kit::checkbox(ui, tr!(app, "ui.symmetric"), &mut r.symmetric);
            crate::scenario::publish_handle("forms_revolve_symmetric", symmetric.rect.center());
            ui.label(tr!(app, "forms.prototype.segments"));
            crate::ui_kit::expr_row(ui, tr!(app, "forms.revolve.segments"), &mut r.segments);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.revolve.around"), &mut r.around);
            crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.corner_angle"), &mut r.corner_angle);
            let caps = crate::ui_kit::checkbox(ui, tr!(app, "forms.extrude.caps"), &mut r.caps);
            crate::scenario::publish_handle("forms_revolve_caps", caps.rect.center());
        } else if let Some(e) = p.extrude_mut() {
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
        }
        if p.generated.is_none()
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
    let help = match &p.generated {
        Some(Generated::Extrude(_)) => tr!(app, "forms.extrude.help"),
        Some(Generated::Revolve(_)) => tr!(app, "forms.revolve.help"),
        Some(Generated::Loft(_)) => tr!(app, "forms.loft.help"),
        Some(Generated::Sweep(_)) => tr!(app, "forms.sweep.help"),
        None => tr!(app, "forms.prototype.pipe_help"),
    };
    ui.add(egui::Label::new(help).wrap());
    state.pipe = Some(p);
}
/// Form Loft's rows: a sketch for each section in loft order, a button that adds one while there
/// are fewer than 32 and one that takes the last away while there are more than two, and the
/// fields.
fn loft_rows(app: &SolveApp, ui: &mut egui::Ui, sketches: &[(u64, String)], l: &mut Loft) {
    let labels: Vec<_> = sketches.iter().map(|(_, name)| name.as_str()).collect();
    if labels.is_empty() {
        ui.label(tr!(app, "forms.prototype.pipe_source_required"));
    }
    for (index, row) in l.rows.iter_mut().enumerate() {
        let old = *row;
        let id = format!("forms_loft_section_{}", index + 1);
        let r = crate::ui_kit::choice_row(ui, &tr!("forms.loft.section", index = &(index + 1).to_string()), &id, row, &labels);
        crate::scenario::publish_handle(&id, r.rect.center());
        if old != *row {
            if let Some(curves) = l.curves.get_mut(index) {
                curves.clear();
            }
            l.kept = false;
        }
    }
    // A row without a sketch is reported by the panel's error line, from `params`; a kept
    // section that the rows do not offer, such as CAD edges, stays as the Form saved it.
    ui.horizontal(|ui| {
        let more = l.rows.len() < MAX_SECTIONS;
        let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.add_section"), crate::ui_kit::Button::Enabled(more));
        crate::scenario::publish_handle("forms_loft_add_section", r.rect.center());
        if r.clicked() && more {
            l.rows.push(UNRESOLVED);
            l.curves.push(Vec::new());
            l.kept = false;
        }
        let fewer = l.rows.len() > 2;
        let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.remove_section"), crate::ui_kit::Button::Enabled(fewer));
        crate::scenario::publish_handle("forms_loft_remove_section", r.rect.center());
        if r.clicked() && fewer {
            l.rows.pop();
            l.curves.pop();
            l.kept = false;
        }
    });
    ui.label(tr!(app, "forms.prototype.segments"));
    crate::ui_kit::expr_row(ui, tr!(app, "forms.loft.segments"), &mut l.segments);
    crate::ui_kit::expr_row(ui, tr!(app, "forms.loft.layers"), &mut l.layers);
    crate::ui_kit::expr_row(ui, tr!(app, "forms.extrude.corner_angle"), &mut l.corner_angle);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.extrude.caps"), &mut l.caps);
    crate::scenario::publish_handle("forms_loft_caps", r.rect.center());
}
pub(super) fn overlay(app: &SolveApp, ui: &egui::Ui, proj: &Proj, state: &State) {
    let Some(p) = &state.pipe else {
        return;
    };
    match &p.generated {
        Some(Generated::Extrude(e)) => {
            if p.source_kind == 0 && e.loops.len() > 1 {
                chosen_loop(app, ui, proj, p);
            }
            return;
        }
        Some(Generated::Revolve(_) | Generated::Loft(_) | Generated::Sweep(_)) => return,
        None => {}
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
}
/// Outlines the loop chosen of a sketch's several, as the viewport outlines a profile: the
/// outline of the profile of the sketch whose whole curves are the chosen ones. A loop of a 3D
/// sketch is not outlined.
fn chosen_loop(app: &SolveApp, ui: &egui::Ui, proj: &Proj, p: &Inputs) {
    let Some((id, _)) = p.sketches.get(p.sketch) else { return };
    let chosen: BTreeSet<&String> = p.curves.iter().collect();
    if chosen.is_empty() {
        return;
    }
    let world = crate::open_meshing::session_world(&app.session);
    let Some(solved) = world.sketch(*id) else { return };
    let found = solved.profiles.iter().find(|profile| profile.whole_outer_curves().is_some_and(|ids| ids.iter().collect::<BTreeSet<_>>() == chosen));
    if let Some(found) = found {
        for part in crate::sketch_display::boundary_parts(&found.region.outer, &solved.plane, proj, app.viewport.pixels_per_point()) {
            outline(ui, proj, &part, false);
        }
    }
}

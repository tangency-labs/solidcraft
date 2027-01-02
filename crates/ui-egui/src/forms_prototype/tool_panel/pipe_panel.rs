//! Pipe and profile source selection and bounded expression fields for the shared modal preview.
use super::*;
use cad_geom::cage_profile::MAX_SECTIONS;
use solidcraft_engine::doc::AxisRef;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::doc::forms::{Generator, PipeSource};
use solidcraft_feature_forms::pipe_network::{EndShape, PipeSettings, SegmentGeometry};
use solidcraft_feature_forms::profile_extrusion::ExtrudeSettings;
use solidcraft_feature_forms::profile_loft::LoftSettings;
use solidcraft_feature_forms::profile_revolution::RevolveSettings;
use solidcraft_feature_forms::profile_sweep::SweepSettings;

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
/// Form Sweep's fields. The source row above them is the profile's ([`source_row`]); the path
/// row is its own, a sketch other than the profile's.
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
/// Form Loft's fields. Its sections take the place of the source rows: each section is a source
/// row of its own ([`source_row`]), a sketch of the list or a CAD body with its edges.
struct Loft {
    /// The sections in loft order.
    sections: Vec<Section>,
    /// How many sections the open Form has: none for a new loft. While there are as many rows
    /// and each still reads the Form's section of its place, the command is not given any and
    /// keeps the Form's as they are saved.
    saved: usize,
    /// The row whose body and edges the shared pick state carries (`State::support`,
    /// `State::support_edges`, `State::picking_support`), as the pipe's own do: the edges clicked
    /// in the view go to it, and its edges are outlined.
    active: Option<usize>,
    segments: String,
    layers: String,
    corner_angle: String,
    opened_corner: f64,
    caps: bool,
}
/// One section of a Form Loft, as a source row chooses it.
#[derive(Clone, Debug)]
struct Section {
    /// 0 for a sketch, 1 for CAD edges, as the pipe's `source_kind`.
    kind: usize,
    /// The sketch, as an index into the list: [`UNRESOLVED`] for one the list does not have.
    sketch: usize,
    /// The curves of the sketch the section names, kept until its sketch is changed: none for
    /// the whole sketch.
    curves: Vec<String>,
    /// The body, as an index into `State::supports`: [`UNRESOLVED`] for one it does not have.
    support: usize,
    /// The edges of the body, by the body's own indices.
    edges: BTreeSet<usize>,
    all_edges: bool,
    /// A saved edge that the body no longer has: the edges must be picked again.
    missing_edges: bool,
    /// Whether the row still reads the open Form's section of its place, unchanged.
    kept: bool,
}
impl Section {
    /// A section that has nothing chosen yet: a sketch when there are any, else CAD edges, of
    /// the body `support`.
    fn new(sketches: &[(u64, String)], sketch: usize, support: usize) -> Self {
        let kind = usize::from(sketches.is_empty());
        Self { kind, sketch, curves: Vec::new(), support, edges: BTreeSet::new(), all_edges: false, missing_edges: false, kept: false }
    }
    /// The open Form's section `source`. Its edges are found in the model by `select_source`.
    fn saved(sketches: &[(u64, String)], source: &PipeSource) -> Self {
        let empty = Self { kept: true, ..Self::new(sketches, 0, 0) };
        match source {
            PipeSource::Sketch { sketch: id, curves } => {
                Self { kind: 0, sketch: sketches.iter().position(|(n, _)| *n == id.0).unwrap_or(UNRESOLVED), curves: curves.clone(), ..empty }
            }
            PipeSource::Edges { .. } => Self { kind: 1, support: UNRESOLVED, missing_edges: true, ..empty },
        }
    }
}
impl Loft {
    /// The active row, while it is CAD edges.
    fn active_cad(&self) -> Option<&Section> {
        self.active.and_then(|index| self.sections.get(index)).filter(|s| s.kind == 1)
    }
    /// Whether the rows are the open Form's sections, each unchanged: the command then keeps them.
    fn kept(&self) -> bool {
        self.saved == self.sections.len() && self.sections.iter().all(|s| s.kept)
    }
    /// What a change of row `index` does beyond the row: the row no longer reads the Form's
    /// section, another sketch is taken whole, and a row of CAD edges becomes the active one.
    /// The other rows keep what they have.
    fn row_changed(&mut self, index: usize, changed: Changed) {
        let Some(section) = self.sections.get_mut(index).filter(|_| changed != Changed::Nothing) else { return };
        section.kept = false;
        if changed == Changed::Sketch {
            section.curves.clear();
        }
        if section.kind == 1 {
            self.active = Some(index);
        }
    }
    /// Add section: a last row with nothing chosen, while there are fewer than 32.
    fn add(&mut self, sketches: &[(u64, String)]) {
        if self.sections.len() < MAX_SECTIONS {
            self.sections.push(Section::new(sketches, UNRESOLVED, UNRESOLVED));
        }
    }
    /// Remove last, while there are more than two. The other rows keep what they have, so that
    /// adding a row and taking it away again leaves the Form's sections as they are saved.
    fn remove_last(&mut self) {
        if self.sections.len() > 2 {
            self.sections.pop();
            self.active = self.active.filter(|&index| index < self.sections.len());
        }
    }
}
/// The labels and handles of a source row ([`source_row`]).
struct RowText<'a> {
    /// The label of the choice between a sketch and CAD edges.
    source: &'a str,
    sketch: &'a str,
    body: &'a str,
    pick: &'a str,
    /// The line that counts the picked edges.
    count: &'a dyn Fn(usize) -> String,
    /// The line shown while the row has no source.
    required: &'a str,
    /// The start of each handle: `forms_pipe` gives `forms_pipe_source_kind`, `forms_pipe_sketch`,
    /// `forms_pipe_body`, `forms_pipe_all_edges` and `forms_pipe_pick_edges`.
    handle: &'a str,
    /// Whether the choice between a sketch and CAD edges is always shown. Otherwise it is left
    /// out while the other kind has nothing to choose, and the sketch or body row takes its label.
    kind_always: bool,
}
/// One source row's choices, wherever they are kept.
struct RowChoice<'a> {
    kind: &'a mut usize,
    sketch: &'a mut usize,
    support: &'a mut usize,
    edges: &'a mut BTreeSet<usize>,
    all_edges: &'a mut bool,
    missing_edges: &'a mut bool,
    picking: &'a mut bool,
    /// What a new body takes, or CAD edges newly chosen: all its edges, or none until picked.
    all_by_default: bool,
}
/// What a source row changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Changed {
    Nothing,
    Kind,
    Sketch,
    Body,
    /// All edges was ticked or cleared, or picking began.
    Edges,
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
                // The open Form's sections, or for a new loft the first two sketches of the list,
                // or without sketches the first body twice, its edges to be picked.
                let sections: Vec<_> = match (kept, pipe) {
                    (true, Some(pipe)) => pipe.sources().map(|source| Section::saved(&sketches, source)).collect(),
                    _ => (0..2).map(|index| Section::new(&sketches, if index < sketches.len() { index } else { UNRESOLVED }, 0)).collect(),
                };
                source_kind = 0;
                let saved = if kept { sections.len() } else { 0 };
                Some(Generated::Loft(Loft {
                    active: sections.iter().position(|s| s.kind == 1),
                    sections,
                    saved,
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
    fn loft_mut(&mut self) -> Option<&mut Loft> {
        match &mut self.generated {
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
/// Finds the Form's saved CAD edges in `world`: the edges of a pipe's source go to the pick state,
/// those of each loft section to its row.
pub(super) fn select_source(app: &SolveApp, state: &mut State, world: Option<&solidcraft_engine::doc::ModelState>) {
    let Some(pipe) = app.session.forms_prototype.as_ref().and_then(|f| f.pipe.as_ref()) else { return };
    let supports = &state.supports;
    // For CAD edges, the body of the supports and the indices of the edges: `None` unless each
    // edge is found.
    let find = |source: &PipeSource| {
        let PipeSource::Edges { body, edges } = source else { return None };
        let support = supports.iter().position(|(name, _)| name == body.as_ref()).unwrap_or(UNRESOLVED);
        let resolved = world.and_then(|world| world.body(body)).and_then(|model| {
            edges
                .iter()
                .map(|e| solidcraft_engine::doc::naming::locate_edge(model, &e.name, e.pick).ok().map(|hit| hit.edge))
                .collect::<Option<BTreeSet<_>>>()
        });
        Some((support, resolved.filter(|indices| indices.len() == edges.len())))
    };
    if let Some(l) = state.pipe.as_mut().and_then(Inputs::loft_mut) {
        if l.saved > 0 {
            for (section, source) in l.sections.iter_mut().zip(pipe.sources()) {
                if let Some((support, resolved)) = find(source) {
                    section.support = support;
                    section.missing_edges = resolved.is_none();
                    section.edges = resolved.unwrap_or_default();
                }
            }
        }
        mirror_active(l, &mut state.support, &mut state.support_edges, &mut state.picking_support);
        return;
    }
    if let Some((support, resolved)) = find(&pipe.source) {
        state.support = support;
        if let Some(pipe) = &mut state.pipe {
            pipe.all_edges = false;
            pipe.missing_edges = resolved.is_none();
        }
        state.support_edges = resolved.unwrap_or_default();
    }
}
/// Gives the pick state the body and edges of the loft row that is active, so that the view
/// outlines its edges and adds the ones clicked to them.
fn mirror_active(l: &Loft, support: &mut usize, edges: &mut BTreeSet<usize>, picking: &mut bool) {
    match l.active_cad() {
        Some(section) => {
            *support = section.support;
            edges.clone_from(&section.edges);
        }
        None => *picking = false,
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
/// Whether the view takes CAD edges: of the pipe's source, or of the active loft row.
pub(super) fn cad(state: &State) -> bool {
    state.pipe.as_ref().is_some_and(|p| p.loft().map_or(p.source_kind == 1, |l| l.active_cad().is_some()))
}
/// Takes the edges just clicked in the view, which the pick state has: a loft gives them to its
/// active row.
pub(super) fn picked(state: &mut State) {
    let (support, edges) = (state.support, state.support_edges.clone());
    let Some(p) = &mut state.pipe else { return };
    if let Some(l) = p.loft_mut() {
        if let Some(section) = l.active.and_then(|index| l.sections.get_mut(index)) {
            section.support = support;
            section.edges = edges;
            section.all_edges = false;
            section.missing_edges = false;
            section.kept = false;
        }
        return;
    }
    p.source_changed = true;
    p.all_edges = false;
    p.missing_edges = false;
    p.overrides.clear();
}
pub(super) fn highlight(state: &State, edge: usize) -> bool {
    state.pipe.as_ref().is_some_and(|p| {
        let all = p.loft().map_or(p.all_edges, |l| l.active_cad().is_some_and(|s| s.all_edges));
        all || state.support_edges.contains(&edge)
    })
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
    let l = p.loft().expect("a loft");
    l.sections.iter().map(|s| p.sketches.get(s.sketch).filter(|_| s.kind == 0).map(|(id, _)| *id)).collect()
}
/// The body and the edges of each Form Loft section of CAD edges as the rows read it, `None` for
/// a sketch section or one whose body the rows do not offer.
#[cfg(test)]
pub(super) fn loft_bodies_for_test(state: &State) -> Vec<Option<(String, Vec<usize>)>> {
    let l = state.pipe.as_ref().unwrap().loft().expect("a loft");
    let body = |s: &Section| state.supports.get(s.support).filter(|_| s.kind == 1).map(|(name, _)| (name.clone(), s.edges.iter().copied().collect()));
    l.sections.iter().map(body).collect()
}
/// Gives the Form Loft section rows the sketches `ids`, each whole.
#[cfg(test)]
pub(super) fn set_loft_rows_for_test(state: &mut State, ids: &[u64]) {
    let p = state.pipe.as_mut().unwrap();
    let rows: Vec<_> = ids.iter().map(|id| p.sketches.iter().position(|(n, _)| n == id).unwrap()).collect();
    let sketches = p.sketches.clone();
    let l = p.loft_mut().expect("a loft");
    l.sections = rows.into_iter().map(|row| Section { kind: 0, ..Section::new(&sketches, row, 0) }).collect();
}
/// Chooses sketch `id` in section row `row`, as its sketch row does.
#[cfg(test)]
pub(super) fn choose_loft_sketch_for_test(state: &mut State, row: usize, id: u64) {
    let p = state.pipe.as_mut().unwrap();
    let sketch = p.sketches.iter().position(|(n, _)| *n == id).unwrap();
    let l = p.loft_mut().expect("a loft");
    let section = &mut l.sections[row];
    let changed = if section.sketch == sketch { Changed::Nothing } else { Changed::Sketch };
    section.sketch = sketch;
    l.row_changed(row, changed);
}
/// Presses Add section (`true`) or Remove last (`false`) as the buttons do.
#[cfg(test)]
pub(super) fn add_or_remove_loft_section_for_test(state: &mut State, add: bool) {
    let p = state.pipe.as_mut().unwrap();
    let sketches = p.sketches.clone();
    let l = p.loft_mut().expect("a loft");
    if add { l.add(&sketches) } else { l.remove_last() }
}
/// Turns on the Pick button of section row `row`, which is CAD edges, as pressing it does: the
/// edges clicked in the view then go to that row ([`super::pick_support`]).
#[cfg(test)]
pub(super) fn begin_loft_pick_for_test(state: &mut State, row: usize) {
    let l = state.pipe.as_mut().and_then(Inputs::loft_mut).expect("a loft");
    assert_eq!(l.sections[row].kind, 1, "a row of CAD edges");
    l.sections[row].all_edges = false;
    l.row_changed(row, Changed::Edges);
    state.picking_support = true;
    mirror_active(l, &mut state.support, &mut state.support_edges, &mut state.picking_support);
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
        // Once one changes, each is named: a sketch with the curves it names, or a body with all
        // its edges or those picked, which for a section of the Form are its saved edges.
        if !(l.kept() || (p.was_sculpted && !p.regenerate)) {
            let required = || tr!(app, "forms.loft.sections_required").to_owned();
            let mut sections = Vec::new();
            for section in &l.sections {
                sections.push(if section.kind == 0 {
                    let (id, _) = p.sketches.get(section.sketch).ok_or_else(required)?;
                    if section.curves.is_empty() { json!({"sketch":id}) } else { json!({"sketch":id,"curves":section.curves}) }
                } else {
                    let (body, _) = state.supports.get(section.support).ok_or_else(required)?;
                    if section.all_edges {
                        json!({"body":body})
                    } else if section.missing_edges || section.edges.is_empty() {
                        return Err(required());
                    } else {
                        json!({"body":body,"edges":section.edges})
                    }
                });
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
            loft_rows(app, ui, &p.sketches, state, l);
            return;
        }
        let count = |count: usize| tr!("forms.prototype.pipe_edges_count", count = &count.to_string());
        let text = RowText {
            source: tr!(app, "forms.prototype.pipe_source"),
            sketch: tr!(app, "forms.prototype.pipe_sketch"),
            body: tr!(app, "forms.prototype.pipe_body"),
            pick: tr!(app, "forms.prototype.pipe_pick_edges"),
            count: &count,
            required: tr!(app, "forms.prototype.pipe_source_required"),
            handle: "forms_pipe",
            kind_always: true,
        };
        let choice = RowChoice {
            kind: &mut p.source_kind,
            sketch: &mut p.sketch,
            support: &mut state.support,
            edges: &mut state.support_edges,
            all_edges: &mut p.all_edges,
            missing_edges: &mut p.missing_edges,
            picking: &mut state.picking_support,
            all_by_default: true,
        };
        let changed = source_row(app, ui, &text, &p.sketches, &state.supports, choice);
        if changed != Changed::Nothing {
            p.source_changed = true;
            if changed != Changed::Edges {
                p.overrides.clear();
                p.branch = 0;
            }
        }
        if changed == Changed::Sketch {
            p.curves.clear();
            p.list_loops(&source_state(app));
        }
        if matches!(changed, Changed::Kind | Changed::Sketch) {
            p.list_axes(&source_state(app), None);
            p.settle_path();
        }
        if p.source_kind == 0
            && let Some(e) = p.extrude()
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
/// A source row: the choice between a sketch and CAD edges, then the sketch, or the body with All
/// edges, the button that picks edges in the view and the count of those picked. It changes the
/// row's own choices as a change asks (a new body or kind drops the edges and takes all of them
/// or none, as `all_by_default` says); what else follows is the caller's.
fn source_row(
    app: &SolveApp,
    ui: &mut egui::Ui,
    text: &RowText,
    sketches: &[(u64, String)],
    supports: &[(String, usize)],
    row: RowChoice,
) -> Changed {
    let handle = |name: &str| format!("{}_{name}", text.handle);
    let mut changed = Changed::Nothing;
    let old = *row.kind;
    let other_empty = if *row.kind == 0 { supports.is_empty() } else { sketches.is_empty() };
    let kind_shown = text.kind_always || !other_empty;
    if kind_shown {
        let options = [tr!(app, "forms.prototype.pipe_source_sketch"), tr!(app, "forms.prototype.pipe_source_edges")];
        let id = handle("source_kind");
        let r = crate::ui_kit::choice_row(ui, text.source, &id, row.kind, &options);
        crate::scenario::publish_handle(&id, r.rect.center());
    }
    if old != *row.kind {
        changed = Changed::Kind;
        *row.all_edges = row.all_by_default;
        *row.missing_edges = false;
        row.edges.clear();
        *row.picking = false;
    }
    if *row.kind == 0 {
        let labels: Vec<_> = sketches.iter().map(|(_, name)| name.as_str()).collect();
        if labels.is_empty() {
            ui.label(text.required);
        } else {
            let old = *row.sketch;
            let id = handle("sketch");
            let r = crate::ui_kit::choice_row(ui, if kind_shown { text.sketch } else { text.source }, &id, row.sketch, &labels);
            crate::scenario::publish_handle(&id, r.rect.center());
            if *row.sketch == UNRESOLVED {
                ui.label(text.required);
            }
            if old != *row.sketch {
                changed = Changed::Sketch;
            }
        }
        return changed;
    }
    let labels: Vec<_> = supports.iter().map(|(name, _)| name.as_str()).collect();
    if labels.is_empty() {
        ui.label(text.required);
        return changed;
    }
    let old = *row.support;
    let id = handle("body");
    let r = crate::ui_kit::choice_row(ui, if kind_shown { text.body } else { text.source }, &id, row.support, &labels);
    crate::scenario::publish_handle(&id, r.rect.center());
    if old != *row.support {
        changed = Changed::Body;
        row.edges.clear();
        *row.all_edges = row.all_by_default;
        *row.missing_edges = false;
    }
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.pipe_all_edges"), row.all_edges);
    crate::scenario::publish_handle(&handle("all_edges"), r.rect.center());
    if r.changed() {
        if changed == Changed::Nothing {
            changed = Changed::Edges;
        }
        if *row.all_edges {
            *row.missing_edges = false;
        }
    }
    let r = crate::ui_kit::button(ui, text.pick, if *row.picking { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small });
    crate::scenario::publish_handle(&handle("pick_edges"), r.rect.center());
    if r.clicked() {
        *row.picking = !*row.picking;
        if *row.picking {
            *row.all_edges = false;
            if changed == Changed::Nothing {
                changed = Changed::Edges;
            }
        }
    }
    if !*row.all_edges {
        ui.label((text.count)(row.edges.len()));
    }
    if *row.support == UNRESOLVED || *row.missing_edges {
        ui.label(text.required);
    }
    changed
}
/// Form Loft's rows: a source row for each section in loft order ([`source_row`]), a button that
/// adds one while there are fewer than 32 and one that takes the last away while there are more
/// than two, and the fields. The edges picked in the view go to the row whose Pick button is on.
fn loft_rows(app: &SolveApp, ui: &mut egui::Ui, sketches: &[(u64, String)], state: &mut State, l: &mut Loft) {
    let count = |count: usize| tr!("forms.loft.edges_count", count = &count.to_string());
    for index in 0..l.sections.len() {
        let number = (index + 1).to_string();
        let source = tr!("forms.loft.section", index = &number);
        let handle = format!("forms_loft_section_{number}");
        let text = RowText {
            source: &source,
            sketch: tr!(app, "ui.sketch"),
            body: tr!(app, "forms.loft.body"),
            pick: tr!(app, "forms.loft.pick_edges"),
            count: &count,
            required: tr!(app, "forms.loft.sections_required"),
            handle: &handle,
            kind_always: false,
        };
        let was_picking = state.picking_support && l.active == Some(index);
        let mut picking = was_picking;
        let section = &mut l.sections[index];
        let choice = RowChoice {
            kind: &mut section.kind,
            sketch: &mut section.sketch,
            support: &mut section.support,
            edges: &mut section.edges,
            all_edges: &mut section.all_edges,
            missing_edges: &mut section.missing_edges,
            picking: &mut picking,
            all_by_default: false,
        };
        let changed = source_row(app, ui, &text, sketches, &state.supports, choice);
        let before = l.active;
        l.row_changed(index, changed);
        if picking != was_picking {
            l.active = Some(index);
            state.picking_support = picking;
        } else if l.active != before {
            // Another row's edges are no longer the ones being picked.
            state.picking_support = false;
        }
    }
    // A row without a source is reported by the panel's error line, from `params`; the other
    // rows keep what they have, a section of the Form as it is saved.
    ui.horizontal(|ui| {
        let more = l.sections.len() < MAX_SECTIONS;
        let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.add_section"), crate::ui_kit::Button::Enabled(more));
        crate::scenario::publish_handle("forms_loft_add_section", r.rect.center());
        if r.clicked() && more {
            l.add(sketches);
        }
        let fewer = l.sections.len() > 2;
        let r = crate::ui_kit::button(ui, tr!(app, "forms.loft.remove_section"), crate::ui_kit::Button::Enabled(fewer));
        crate::scenario::publish_handle("forms_loft_remove_section", r.rect.center());
        if r.clicked() && fewer {
            l.remove_last();
        }
    });
    mirror_active(l, &mut state.support, &mut state.support_edges, &mut state.picking_support);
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

//! Modal tool previews are computed on copies and accepted only for current inputs.
use super::*;

mod bridge_panel;
mod circular_panel;
mod curve_panel;
mod face_points_panel;
mod inset_panel;
mod interpolate_panel;
mod merge_panel;
mod mirror_panel;
mod pipe_panel;
mod pull_panel;
mod slide_panel;
mod smooth_panel;

/// What Match builds, Position (G0) to Curvature (G2), and Surface, Position (G0) or Tangent (G1),
/// in the shared continuity picker. A level is the number the commands take (`order`, `continuity`).
const MATCH_LEVELS: crate::ui_kit::continuity::Levels = crate::ui_kit::continuity::Levels::new(0, 2);
const SURFACE_LEVELS: crate::ui_kit::continuity::Levels = crate::ui_kit::continuity::Levels::new(0, 1);

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    AddFace,
    Bevel,
    Bridge,
    Collapse,
    EditCurve,
    EraseFill,
    Extrude,
    Fill,
    Flatten,
    Inset,
    Interpolate,
    Loft,
    MakeCircular,
    MakeSymmetric,
    Match,
    MergeEdge,
    Pipe,
    Pull,
    Revolve,
    SlideEdge,
    Smooth,
    Straighten,
    Surface,
    Sweep,
    Thicken,
    Unweld,
    Weld,
}
impl Mode {
    fn title(self) -> &'static str {
        match self {
            Self::AddFace => "forms.prototype.add_face",
            Self::Bevel => "forms.bevel.bevel",
            Self::Bridge => "forms.prototype.bridge",
            Self::Collapse => "forms.prototype.collapse",
            Self::EditCurve => "forms.edit_curve.title",
            Self::EraseFill => "forms.prototype.erase_and_fill",
            Self::Extrude => "cmd.form.extrude",
            Self::Fill => "forms.prototype.fill_hole",
            Self::Flatten => "forms.prototype.flatten",
            Self::Inset => "forms.inset.inset_faces",
            Self::Interpolate => "forms.interpolate.interpolate",
            Self::Loft => "cmd.form.loft",
            Self::MakeCircular => "forms.circular.make_circular",
            Self::MakeSymmetric => "forms.symmetry.make_symmetric",
            Self::Match => "forms.prototype.match",
            Self::MergeEdge => "forms.merge_edge.merge_edge",
            Self::Pipe => "cmd.form.pipe",
            Self::Pull => "forms.pull.pull",
            Self::Revolve => "cmd.form.revolve",
            Self::SlideEdge => "forms.slide.slide_edge",
            Self::Smooth => "forms.smooth.smooth",
            Self::Straighten => "forms.prototype.straighten",
            Self::Surface => "forms.prototype.surface",
            Self::Sweep => "cmd.form.sweep",
            Self::Thicken => "forms.prototype.thicken",
            Self::Unweld => "forms.prototype.unweld",
            Self::Weld => "forms.prototype.weld",
        }
    }
    /// The tools whose source is sketch curves or picked CAD edges.
    fn curve_source(self) -> bool {
        matches!(self, Self::Pipe | Self::Extrude | Self::Revolve | Self::Loft | Self::Sweep)
    }
}
struct Pending {
    revision: u64,
    params: serde_json::Value,
    done: std::sync::mpsc::Receiver<Result<solidcraft_engine::ComputedCommands, String>>,
}
struct OtherForm {
    label: String,
    target: solidcraft_engine::schema::forms_prototype::FormObject,
    /// The openings it can join at.
    openings: Vec<Vec<usize>>,
    /// Whether that is its matched opening alone.
    matched: bool,
}
impl OtherForm {
    /// The Form as a command names it.
    fn object(&self) -> serde_json::Value {
        form_object(self.target)
    }
    /// The feature of a saved Form, which the view shows beside the edited one. A staged part has none.
    fn feature(&self) -> Option<u64> {
        match self.target {
            solidcraft_engine::schema::forms_prototype::FormObject::Feature { feature } => Some(feature),
            solidcraft_engine::schema::forms_prototype::FormObject::Draft { .. } => None,
        }
    }
}
#[derive(Clone, Copy)]
enum FillChoices {
    Base,
    Refined { new_cap: bool },
}
impl FillChoices {
    fn options(self) -> &'static [(&'static str, &'static str)] {
        const AUTO: (&str, &str) = ("automatic", "forms.prototype.fill_automatic");
        const SINGLE: (&str, &str) = ("single", "forms.prototype.fill_single");
        match self {
            Self::Base => &[AUTO, SINGLE, ("minimal", "forms.prototype.fill_minimal"), ("reduced_star", "forms.prototype.fill_star")],
            Self::Refined { new_cap: true } => &[AUTO, SINGLE, ("new_cap", "forms.fill.new_cap")],
            Self::Refined { new_cap: false } => &[AUTO, SINGLE],
        }
    }
}

pub(super) struct State {
    repair: bool,
    surface_mapping: usize,
    pipe: Option<pipe_panel::Inputs>,
    mirror: Option<mirror_panel::Inputs>,
    circular: Option<circular_panel::Inputs>,
    merge: Option<merge_panel::Inputs>,
    pull: Option<pull_panel::Inputs>,
    slide: Option<slide_panel::Inputs>,
    smooth: Option<smooth_panel::Inputs>,
    curve: Option<curve_panel::Inputs>,
    /// Add face's picked points, in order around the new face.
    face_points: Vec<usize>,
    bridge: Option<bridge_panel::Inputs>,
    /// Inset faces: a border for each face on its own.
    inset_each: bool,
    surface_partition: bool,
    surface_segments: [String; 2],
    match_adjacent: usize,
    picking_support: bool,
    support_edges: BTreeSet<usize>,
    supports: Vec<(String, usize)>,
    support: usize,
    support_face: usize,
    match_order: usize,
    match_wire: bool,
    match_tolerances: [String; 3],
    other_forms: Vec<OtherForm>,
    other: usize,
    /// Weld by distance instead of by openings.
    weld_within: bool,
    /// Weld by distance: the distance, and what joins, 0 this Form's own rims, else the other
    /// Form one before it in `other_forms`.
    weld_distance: String,
    weld_with: usize,
    first_openings: Vec<Vec<usize>>,
    first_opening: usize,
    second_opening: usize,
    separate: bool,
    mode: Mode,
    vertices: Vec<usize>,
    edges: Vec<[usize; 2]>,
    faces: Vec<usize>,
    elements: BTreeSet<Element>,
    pivot: Option<Vec3>,
    normal: Option<Vec3>,
    distance: String,
    sharp: bool,
    direction: usize,
    controls: bool,
    fill: usize,
    fill_choices: FillChoices,
    local_bridge: bool,
    desired: Option<serde_json::Value>,
    applied: Option<serde_json::Value>,
    /// What the command replied about the applied preview, for the tools that show it.
    report: Option<serde_json::Value>,
    failed: Option<(serde_json::Value, String)>,
    deadline: f64,
    pending: Option<Pending>,
    error: Option<String>,
}
/// Whether a CAD body of `faces` faces can be the support of `mode`'s tool. Match, Form Surface
/// and Pipe list the faces to choose from, so they take at most 4096. Pull takes its faces by
/// click, or all of them, and the command has no such limit: a larger body stays a target.
fn takes_faces(mode: Mode, faces: usize) -> bool {
    faces > 0 && (mode == Mode::Pull || faces <= 4096)
}
pub(super) fn active(app: &SolveApp) -> bool {
    app.forms_prototype.tool_panel.is_some() || app.session.forms_prototype.as_ref().is_some_and(|f| f.has_tool_preview())
}
pub(super) fn matching(app: &SolveApp) -> bool {
    app.forms_prototype.matching_preview
}
/// Make Symmetric reads a document body only while its mirror face is being picked.
pub(super) fn picking_mirror_face(app: &SolveApp) -> bool {
    app.forms_prototype.mirror_face_pick
}
pub(super) fn inspect(app: &SolveApp) -> serde_json::Value {
    let Some(state) = &app.forms_prototype.tool_panel else {
        return serde_json::Value::Null;
    };
    json!({"mode":state.mode.title(),"pending":state.pending.is_some(),"error":state.error,"desired":state.desired,"applied":state.applied,
        "picking_support":state.picking_support,"support_edges":state.support_edges})
}
// Entry checks explain known state restrictions; command validation still qualifies the actual geometry.
pub(super) fn topology_mode(tool: &str) -> Option<Mode> {
    match tool {
        "add_face" => Some(Mode::AddFace),
        "bevel_edges" => Some(Mode::Bevel),
        "thicken" => Some(Mode::Thicken),
        "match" => Some(Mode::Match),
        "fill_hole" => Some(Mode::Fill),
        "bridge" => Some(Mode::Bridge),
        "inset_faces" => Some(Mode::Inset),
        "weld" => Some(Mode::Weld),
        "merge_edge" => Some(Mode::MergeEdge),
        "unweld" => Some(Mode::Unweld),
        "collapse" => Some(Mode::Collapse),
        "erase_and_fill" => Some(Mode::EraseFill),
        "slide_edge" => Some(Mode::SlideEdge),
        _ => None,
    }
}
fn form_state_unavailable(form: &solidcraft_engine::forms_prototype::Form, mode: Option<Mode>) -> Option<&'static str> {
    let reattachment = (form.profile.is_some() && mode == Some(Mode::Surface)) || (form.matching.is_some() && mode == Some(Mode::Match));
    if form.repair.is_some() && !reattachment {
        return Some("forms.prototype.reattach_before_tool");
    }
    if form.profile.is_some()
        && !matches!(mode, Some(Mode::Surface | Mode::EditCurve | Mode::Flatten | Mode::Smooth | Mode::Straighten | Mode::Pull | Mode::SlideEdge))
    {
        return Some("forms.prototype.surface_fixed_grid");
    }
    if form.matching.is_some() && mode == Some(Mode::Interpolate) {
        return Some("forms.symmetry.detach_match");
    }
    if form.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap()) && matches!(mode, Some(Mode::Bridge | Mode::Match)) {
        return Some("forms.fill.cap_topology_unavailable");
    }
    if mode == Some(Mode::Bridge) && form.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap_history()) {
        return Some("forms.fill.retired_cap_bridge");
    }
    if form.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse())
        && matches!(mode, Some(Mode::Bridge | Mode::Thicken | Mode::Unweld | Mode::Fill | Mode::EraseFill | Mode::Match))
    {
        return Some("forms.collapse.topology_unavailable");
    }
    if mode == Some(Mode::Collapse)
        && let Some(hierarchy) = &form.hierarchy
    {
        if cfg!(target_arch = "wasm32") {
            return Some("forms.collapse.desktop_required");
        }
        if !hierarchy.supports_boundary_collapse()
            || form.symmetry.is_some()
            || form.matching.is_some()
            || form.pipe.is_some()
            || !form.parts.is_empty()
            || form.consumed_features().next().is_some()
        {
            return Some("forms.collapse.source_unavailable");
        }
    }
    if form.hierarchy.is_some()
        && matches!(mode, Some(Mode::AddFace | Mode::Bevel | Mode::Inset | Mode::MergeEdge | Mode::SlideEdge | Mode::Thicken | Mode::Weld))
    {
        return Some("forms.prototype.base_tool_required");
    }
    if matches!(mode, Some(Mode::AddFace | Mode::Bevel | Mode::Inset)) && form.matching.is_some() {
        return Some("forms.symmetry.detach_match");
    }
    if mode == Some(Mode::Unweld)
        && let Some(hierarchy) = &form.hierarchy
    {
        if cfg!(target_arch = "wasm32") {
            return Some("forms.unweld.refined_desktop_required");
        }
        if !hierarchy.supports_refined_unweld()
            || form.matching.is_some()
            || form.symmetry.is_some()
            || form.pipe.is_some()
            || !form.parts.is_empty()
            || form.consumed_features().next().is_some()
        {
            return Some("forms.unweld.refined_unavailable");
        }
    }
    if mode == Some(Mode::Bridge) && form.hierarchy.as_ref().is_some_and(|h| h.has_detached_material()) {
        return Some("forms.unweld.bridge_unavailable");
    }
    if mode == Some(Mode::EraseFill)
        && let Some(hierarchy) = &form.hierarchy
    {
        if cfg!(target_arch = "wasm32") {
            return Some("forms.fill.erase_desktop_required");
        }
        if !hierarchy.supports_hole_restoration() || form.matching.is_some() || form.symmetry.is_some() {
            return Some("forms.fill.erase_refined_unavailable");
        }
    }
    if mode == Some(Mode::Fill)
        && let Some(hierarchy) = &form.hierarchy
    {
        if cfg!(target_arch = "wasm32") {
            return Some("forms.fill.desktop_required");
        }
        if !hierarchy.supports_hole_restoration() || form.matching.is_some() {
            return Some("forms.fill.refined_unavailable");
        }
    }
    None
}
pub(super) fn unavailable(app: &SolveApp, mode: Mode) -> Option<&'static str> {
    let Some(form) = &app.session.forms_prototype else { return Some("forms.prototype.active_form_required") };
    if let Some(reason) = form_state_unavailable(form, Some(mode)) {
        return Some(reason);
    }
    if matches!(mode, Mode::MakeSymmetric | Mode::MakeCircular) {
        if form.hierarchy.is_some() {
            return Some("forms.symmetry.unrefined_required");
        }
        if form.matching.is_some() {
            return Some("forms.symmetry.detach_match");
        }
    }
    if matches!(mode, Mode::EditCurve | Mode::Flatten | Mode::Interpolate | Mode::Smooth | Mode::Straighten | Mode::Pull)
        && surface::cap_selected(app)
    {
        return Some("forms.fill.cap_rim_editing");
    }
    if mode == Mode::EditCurve && curve_panel::Inputs::new(form, &tool_selection(app, mode).0).is_none() {
        return Some("forms.edit_curve.select_chain");
    }
    if mode == Mode::Fill
        && form.hierarchy.is_some()
        && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_) | Element::Vertex(_)))
    {
        return Some("forms.fill.select_rim");
    }
    if mode == Mode::Bevel && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_))) {
        return Some("forms.prototype.select_edges_for_tool");
    }
    if mode == Mode::Thicken && controls::source_closed(app) == Some(true) {
        return Some("forms.prototype.open_surface_required");
    }
    if mode == Mode::Collapse
        && (app.forms_prototype.selected.len() != 2
            || (form.hierarchy.is_some() && app.forms_prototype.elements.iter().any(|e| !matches!(e, Element::Vertex(_)))))
    {
        return Some("forms.prototype.two_points_required");
    }
    if matches!(mode, Mode::EraseFill | Mode::Inset) {
        if surface::selected_faces(app).is_empty() {
            return Some("forms.prototype.select_faces_for_tool");
        }
        if form.hierarchy.is_some() && app.forms_prototype.elements.iter().any(|element| !matches!(element, Element::Face(_))) {
            return Some("forms.fill.erase_faces_only");
        }
    }
    if mode == Mode::SlideEdge && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_))) {
        return Some("forms.prototype.select_edges_for_tool");
    }
    if mode == Mode::Unweld && (controls::source_closed(app) == Some(false) || tool_selection(app, mode).0.is_empty()) {
        return Some("forms.prototype.unweld_seam_required");
    }
    // Which rims the edges lie on is worked out when the tool starts.
    if mode == Mode::MergeEdge && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_))) {
        return Some("forms.merge_edge.select_rims");
    }
    None
}
pub(super) fn topology_unavailable(app: &SolveApp, tool: &str) -> Option<&'static str> {
    if let Some(mode) = topology_mode(tool) {
        return unavailable(app, mode);
    }
    let Some(form) = &app.session.forms_prototype else { return Some("forms.prototype.active_form_required") };
    if let Some(reason) = form_state_unavailable(form, None) {
        return Some(reason);
    }
    let cap_selected = surface::cap_selected(app);
    if tool == "delete_faces" && cap_selected {
        if app.forms_prototype.elements.len() != 1 {
            return Some("forms.fill.select_cap_only");
        }
        if cfg!(target_arch = "wasm32") {
            return Some("forms.fill.cap_delete_desktop");
        }
    }
    if form.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap())
        && (matches!(tool, "extrude_faces" | "extrude_edges") || (matches!(tool, "subdivide" | "dissolve" | "crease" | "uncrease") && cap_selected))
    {
        return Some("forms.fill.cap_topology_unavailable");
    }
    if tool == "spin_edge" && form.hierarchy.is_some() {
        return Some("forms.prototype.base_tool_required");
    }
    if tool == "spin_edge" && form.matching.is_some() {
        return Some("forms.symmetry.detach_match");
    }
    if matches!(tool, "delete_edges" | "spin_edge") && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_))) {
        return Some("forms.prototype.select_edges_for_tool");
    }
    if tool == "delete_points" && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Vertex(_))) {
        return Some("forms.prototype.select_points_for_tool");
    }
    if matches!(tool, "extrude_faces" | "delete_faces" | "subdivide") && surface::selected_faces(app).is_empty() {
        return Some("forms.prototype.select_faces_for_tool");
    }
    if tool == "extrude_edges" && !app.forms_prototype.elements.iter().any(|element| matches!(element, Element::Edge(_))) {
        return Some("forms.prototype.select_boundary_edges_for_tool");
    }
    None
}
fn tool_selection(app: &SolveApp, mode: Mode) -> (Vec<[usize; 2]>, Vec<usize>) {
    let mut edges: Vec<_> =
        app.forms_prototype.elements.iter().filter_map(|element| if let Element::Edge(edge) = element { Some(*edge) } else { None }).collect();
    let faces: Vec<_> = surface::selected_faces(app).into_iter().collect();
    if mode == Mode::Unweld
        && edges.is_empty()
        && let Some(form) = &app.session.forms_prototype
    {
        let mut counts = std::collections::BTreeMap::new();
        for id in &faces {
            if let Some(face) = form.logical.faces.get(*id) {
                for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                    *counts.entry([a.min(b), a.max(b)]).or_insert(0usize) += 1;
                }
            }
        }
        edges = counts.into_iter().filter_map(|(edge, count)| (count == 1).then_some(edge)).collect();
    }
    (edges, faces)
}
pub(super) fn start(app: &mut SolveApp, mode: Mode) {
    if active(app) {
        return;
    }
    if let Some(reason) = unavailable(app, mode) {
        app.set_status(app.tr_by_id(reason).to_owned(), true);
        return;
    }
    let Some(form) = &app.session.forms_prototype else { return };
    let bounds: solidcraft_engine::geom::Aabb3 = form.cage.points.iter().copied().collect();
    let size = bounds.size();
    let largest = size.x.max(size.y).max(size.z);
    let distance = match mode {
        Mode::Inset => inset_panel::START.to_owned(),
        // A band starts narrow: a fiftieth of the Form's size, where a thickness starts at a tenth.
        Mode::Bevel => (largest / 50.0).max(0.1).to_string(),
        _ => (largest * 0.1).max(0.1).to_string(),
    };
    let local_bridge = mode == Mode::Bridge && form.hierarchy.is_some();
    let mut vertices: Vec<usize> = if mode == Mode::Fill && form.hierarchy.is_some() {
        app.forms_prototype.elements.iter().filter_map(|element| if let Element::Vertex(id) = element { Some(*id) } else { None }).collect()
    } else {
        app.forms_prototype.selected.iter().copied().collect()
    };
    let smooth = match (mode == Mode::Smooth).then(|| smooth_panel::Inputs::new(app, &mut vertices)).transpose() {
        Ok(inputs) => inputs,
        Err(error) => {
            app.set_status(error, true);
            return;
        }
    };
    let merge = match (mode == Mode::MergeEdge).then(|| merge_panel::Inputs::new(app)).transpose() {
        Ok(inputs) => inputs,
        Err(reason) => {
            app.set_status(app.tr_by_id(reason).to_owned(), true);
            return;
        }
    };
    // One selected run can merge with another Form.
    let merge_across = merge.as_ref().is_some_and(merge_panel::Inputs::one_run);
    let (direction, controls) = controls::projection_settings(app);
    let (edges, faces) = tool_selection(app, mode);
    let slide = match (mode == Mode::SlideEdge).then(|| slide_panel::Inputs::new(app, &edges)).transpose() {
        Ok(inputs) => inputs,
        Err(error) => {
            app.set_status(error, true);
            return;
        }
    };
    let first_openings = if mode == Mode::Match {
        solidcraft_engine::doc::forms::match_openings(&form.cage, form.hierarchy.as_ref()).unwrap_or_default()
    } else {
        form.cage.boundary_loops().unwrap_or_default()
    };
    let mut supports = Vec::new();
    let mut support = 0;
    let mut support_face = 0;
    let mut support_world = None;
    if matches!(mode, Mode::Match | Mode::Surface | Mode::Pull) || mode.curve_source() {
        let before = form.editing_feature.map_or_else(|| app.session.model.state(), |id| app.session.model.state_before(id));
        let world = match solidcraft_engine::doc::world_state(&app.session.doc, &before) {
            Ok(world) => world,
            Err(error) => {
                app.set_status(error.to_string(), true);
                return;
            }
        };
        supports = world
            .bodies
            .iter()
            .filter(|b| !b.body.is_mesh() && takes_faces(mode, b.body.face_count()))
            .filter(|b| mode != Mode::Surface || !b.body.is_surface())
            .take(512)
            .map(|b| (b.name.clone(), b.body.face_count()))
            .collect();
        if (!mode.curve_source() && supports.is_empty()) || (mode == Mode::Match && first_openings.is_empty()) {
            let reason = match mode {
                Mode::Surface => "forms.prototype.surface_required",
                Mode::Pull => "forms.pull.target_required",
                _ => "forms.prototype.match_required",
            };
            app.set_status(app.tr_by_id(reason).to_owned(), true);
            return;
        }
        if mode == Mode::Surface
            && let Some(profile) = &form.profile
            && let Ok((body, face)) = profile.resolve(&world)
        {
            support = supports.iter().position(|(name, _)| name == &body.name).unwrap_or(0);
            support_face = face;
        }
        support_world = Some(world);
    }
    let edge_matches = |ring: &[usize], edge: [usize; 2]| {
        ring.iter().zip(ring.iter().cycle().skip(1)).any(|(&a, &b)| [a.min(b), a.max(b)] == [edge[0].min(edge[1]), edge[0].max(edge[1])])
    };
    let hierarchical_layout = if mode == Mode::Match { form.hierarchy.as_ref().and_then(|h| h.layout().ok()) } else { None };
    let first_opening = first_openings
        .iter()
        .position(|ring| {
            edges.iter().any(|&edge| {
                edge_matches(ring, edge)
                    || hierarchical_layout.as_ref().is_some_and(|layout| {
                        layout.paths.iter().any(|(logical, path)| {
                            *logical == [edge[0].min(edge[1]), edge[0].max(edge[1])] && path.windows(2).all(|e| edge_matches(ring, [e[0], e[1]]))
                        })
                    })
            })
        })
        .unwrap_or(0);
    // The openings another Form can join at, none when the commands refuse it: a refined Form, and
    // a Form Surface, which has no body of its own to replace on Finish. A Form with a matched
    // opening joins only there, since the match is lost with it: Weld closes the opening, and
    // Merge Edge does when the run is a whole opening with as many edges.
    let joins_at = |definition: &solidcraft_engine::doc::forms::Definition| {
        if definition.hierarchy.is_some() || definition.profile.is_some() {
            return Vec::new();
        }
        match definition.matched_opening() {
            Ok(None) => definition.cage.boundary_loops().unwrap_or_default(),
            Ok(Some(matched)) if merge.as_ref().is_none_or(|inputs| inputs.whole_opening() == Some(matched.len())) => vec![matched],
            _ => Vec::new(),
        }
    };
    let mut other_forms = Vec::new();
    if mode == Mode::Weld || merge_across {
        for (&id, part) in &form.parts {
            let openings = joins_at(&part.definition);
            if !openings.is_empty() {
                other_forms.push(OtherForm {
                    label: part.name.clone(),
                    target: solidcraft_engine::schema::forms_prototype::FormObject::Draft { part: id },
                    openings,
                    matched: part.definition.matching.is_some(),
                });
            }
        }
        for feature in &app.session.doc.features {
            if Some(feature.id) == form.editing_feature || form.consumes(feature.id) {
                continue;
            }
            if let solidcraft_engine::doc::FeatureKind::Form { definition, operation: solidcraft_engine::doc::Operation::NewBody, .. } = &feature.kind
                && let openings = joins_at(definition)
                && !openings.is_empty()
            {
                other_forms.push(OtherForm {
                    label: feature.name.clone(),
                    target: solidcraft_engine::schema::forms_prototype::FormObject::Feature { feature: feature.id },
                    openings,
                    matched: definition.matching.is_some(),
                });
            }
        }
        // Weld by distance joins this Form's own rims too, so it needs only an opening here.
        if first_openings.is_empty() {
            app.set_status(tr!(app, "forms.weld.opening_required").to_owned(), true);
            return;
        }
        if other_forms.is_empty() && merge.as_ref().is_some_and(|inputs| !inputs.folds()) {
            app.set_status(tr!(app, "forms.merge_edge.other_required").to_owned(), true);
            return;
        }
    }
    let mut state = State {
        repair: form.repair.is_some(),
        surface_mapping: 0,
        pipe: mode.curve_source().then(|| pipe_panel::Inputs::new(app, mode)),
        mirror: (mode == Mode::MakeSymmetric).then(|| mirror_panel::Inputs::new(app)),
        circular: (mode == Mode::MakeCircular).then(|| circular_panel::Inputs::new(app)),
        merge,
        pull: (mode == Mode::Pull).then(pull_panel::Inputs::new),
        slide,
        smooth,
        curve: (mode == Mode::EditCurve).then(|| curve_panel::Inputs::new(form, &edges)).flatten(),
        face_points: Vec::new(),
        bridge: (mode == Mode::Bridge).then(|| bridge_panel::Inputs::new(&first_openings, &edges, local_bridge)),
        inset_each: false,
        surface_partition: form.profile.as_ref().map_or(app.preferences.forms_surface_partition, |p| p.partition),
        surface_segments: form.profile.as_ref().map_or(["2".into(), "2".into()], |p| p.segments.map(|v| v.to_string())),
        match_adjacent: usize::from(form.matching.as_ref().map_or(app.preferences.forms_match_adjacent, |m| m.adjacent_faces)),
        picking_support: false,
        support_edges: BTreeSet::new(),
        supports,
        support,
        support_face,
        match_order: if mode == Mode::Surface {
            form.profile.as_ref().map_or(0, |p| p.continuity)
        } else {
            form.matching.as_ref().map_or(0, |m| m.config.order)
        },
        match_wire: mode.curve_source(),
        match_tolerances: ["0.001 mm".into(), "0.1".into(), "0.01".into()],
        weld_within: other_forms.is_empty(),
        weld_distance: "0.01".into(),
        weld_with: 0,
        other_forms,
        other: 0,
        first_openings,
        first_opening,
        second_opening: 0,
        separate: true,
        mode,
        vertices,
        edges,
        faces,
        elements: app.forms_prototype.elements.clone(),
        pivot: app.forms_prototype.pivot,
        normal: basis(app).ok().map(|dirs| dirs[2]),
        distance,
        sharp: true,
        direction,
        // Smooth starts with control points, whatever the section has.
        controls: controls || mode == Mode::Smooth,
        fill: 0,
        // Preview installs candidates in the live editor. Keep the choices
        // qualified against the original Form for the entire Apply/Cancel tool.
        fill_choices: form
            .hierarchy
            .as_ref()
            .map_or(FillChoices::Base, |hierarchy| FillChoices::Refined { new_cap: form.symmetry.is_none() && hierarchy.can_reserve_quad_cap() }),
        local_bridge,
        desired: None,
        applied: None,
        report: None,
        failed: None,
        deadline: 0.0,
        pending: None,
        error: None,
    };
    if mode.curve_source() {
        pipe_panel::select_source(app, &mut state, support_world.as_ref());
        if !pipe_panel::has_sources(&state) {
            app.set_status(tr!(app, "forms.prototype.pipe_source_required").to_owned(), true);
            return;
        }
        if !pipe_panel::has_path(&state) {
            app.set_status(tr!(app, "forms.sweep.path_required").to_owned(), true);
            return;
        }
    }
    if run(app, "form.prototype.tool.begin", json!({})) {
        // These tools pick faces of a support by its own face indices, so the context shows it
        // whole: a Form Surface's source is else drawn without its replaced face, and a face
        // clicked there has another index. Pull needs that only on a Form Surface: any other
        // Form's context shows every body whole already, and is not built anew for it.
        let on_surface = app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some());
        app.forms_prototype.matching_preview =
            matches!(mode, Mode::Match | Mode::Surface) || mode.curve_source() || (mode == Mode::Pull && on_surface);
        app.forms_prototype.mirror_face_pick = false;
        app.forms_prototype.tools = Default::default();
        app.forms_prototype.elements.clear();
        app.forms_prototype.selected.clear();
        app.forms_prototype.pivot = None;
        app.forms_prototype.tool_panel = Some(state);
    }
}
fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    if state.mode.curve_source() {
        return pipe_panel::params(app, state);
    }
    if state.mode == Mode::MakeSymmetric {
        return mirror_panel::params(app, state);
    }
    if state.mode == Mode::MakeCircular {
        return circular_panel::params(app, state);
    }
    if state.mode == Mode::Pull {
        return pull_panel::params(app, state);
    }
    if state.mode == Mode::SlideEdge {
        return slide_panel::params(app, state);
    }
    if state.mode == Mode::Smooth {
        return smooth_panel::params(app, state);
    }
    if state.mode == Mode::Interpolate {
        return Ok(interpolate_panel::params(state));
    }
    if state.mode == Mode::EditCurve {
        return curve_panel::params(app, state);
    }
    if state.mode == Mode::AddFace {
        return face_points_panel::params(state);
    }
    if state.mode == Mode::Inset {
        return inset_panel::params(app, state);
    }
    if state.mode == Mode::MergeEdge {
        return merge_panel::params(app, state);
    }
    if state.mode == Mode::Surface {
        let (body, _) = state.supports.get(state.support).ok_or_else(|| tr!(app, "forms.prototype.surface_required").to_owned())?;
        let mut segments = [2usize; 2];
        for (i, text) in state.surface_segments.iter().enumerate() {
            let n = controls::number(app, text, solidcraft_engine::doc::expr::Kind::Unitless)
                .filter(|n| (1.0..=16.0).contains(n) && n.fract() == 0.0)
                .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
            segments[i] = n as usize;
        }
        let mut given = json!({"surface":{"partition":state.surface_partition,"body":body,"face":state.support_face,"segments":segments,"continuity":crate::ui_kit::continuity::word(state.match_order.min(1))}});
        if state.repair {
            let bits = state.surface_mapping.checked_sub(1).filter(|n| *n < 8).ok_or_else(|| tr!(app, "forms.repair.choose_mapping").to_owned())?;
            given["surface"]["reattach"] = json!({"swap":bits & 4 != 0,"reverse_u":bits & 1 != 0,"reverse_v":bits & 2 != 0});
        }
        return Ok(given);
    }
    if state.mode == Mode::Match {
        let (body, _) = state.supports.get(state.support).ok_or_else(|| tr!(app, "forms.prototype.match_required").to_owned())?;
        let ring = state
            .first_openings
            .get(state.first_opening)
            .filter(|r| r.len() > 1)
            .ok_or_else(|| tr!(app, "forms.prototype.match_required").to_owned())?;
        let mut tolerances = [0.001, 0.1, 0.01];
        for (i, text) in state.match_tolerances.iter().enumerate().take(state.match_order + 1) {
            tolerances[i] = controls::number(
                app,
                text,
                match i {
                    0 => solidcraft_engine::doc::expr::Kind::Length,
                    1 => solidcraft_engine::doc::expr::Kind::Angle,
                    _ => solidcraft_engine::doc::expr::Kind::Unitless,
                },
            )
            .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
            if i == 1 {
                tolerances[i] = tolerances[i].to_degrees();
            }
        }
        let mut given = json!({"matching":{"adjacent_faces":state.match_adjacent==1 && !state.match_wire,"body":body,"face":state.support_face,"wire_from_face":state.match_wire,"edge":[ring[0],ring[1]],"order":crate::ui_kit::continuity::word(state.match_order),"position_mm":tolerances[0],"tangent_deg":tolerances[1],"curvature_relative":tolerances[2],"tolerance":controls::tolerance(app).unwrap_or(0.01)}});
        if state.match_wire && !state.support_edges.is_empty() {
            given["matching"].as_object_mut().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?.remove("face");
            given["matching"]["wire_from_face"] = json!(false);
            given["matching"]["edges"] = json!(state.support_edges);
        }
        return Ok(given);
    }
    if state.mode == Mode::Unweld {
        return Ok(json!({"unweld":{"edges":state.edges,"separate":state.separate,"name":app.tr_by_id("forms.prototype.unwelded_name")}}));
    }
    if state.mode == Mode::Weld && state.weld_within {
        // The engine names what is wrong with a distance it refuses; here only text that is no number.
        let distance = controls::number(app, &state.weld_distance, solidcraft_engine::doc::expr::Kind::Length)
            .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        let Some(other) = state.weld_with.checked_sub(1) else {
            return Ok(json!({"topology":{"tool":"weld","vertices":state.vertices,"within":distance}}));
        };
        let other = state.other_forms.get(other).ok_or_else(|| tr!(app, "forms.prototype.weld_openings_required").to_owned())?;
        return Ok(json!({"weld":{"other":form_object(other.target),"within":distance}}));
    }
    if state.mode == Mode::Weld {
        let other = state.other_forms.get(state.other).ok_or_else(|| tr!(app, "forms.prototype.weld_openings_required").to_owned())?;
        let a = state
            .first_openings
            .get(state.first_opening)
            .filter(|l| l.len() > 1)
            .ok_or_else(|| tr!(app, "forms.prototype.weld_openings_required").to_owned())?;
        let b = other
            .openings
            .get(state.second_opening)
            .filter(|l| l.len() > 1)
            .ok_or_else(|| tr!(app, "forms.prototype.weld_openings_required").to_owned())?;
        return Ok(json!({"weld":{"other":form_object(other.target),"first_edge":[a[0],a[1]],"second_edge":[b[0],b[1]]}}));
    }
    if matches!(state.mode, Mode::Flatten | Mode::Straighten) {
        let direction = match state.direction {
            1 => Some(Vec3::X),
            2 => Some(Vec3::Y),
            3 => Some(Vec3::Z),
            4 => Some(state.normal.ok_or_else(|| tr!(app, "forms.selection_frame.unavailable").to_owned())?),
            _ => None,
        };
        return Ok(json!({"project":{
            "tool":if state.mode==Mode::Flatten{"flatten"}else{"straighten"},"vertices":state.vertices,
            "points":if state.controls{"control"}else{"surface"},"direction":direction.map(|d|[d.x,d.y,d.z]),
            "origin":state.pivot.map(|p|[p.x,p.y,p.z]),
        }}));
    }
    if state.mode == Mode::Bevel {
        let width = controls::number(app, &state.distance, solidcraft_engine::doc::expr::Kind::Length)
            .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        if !width.is_finite() || width < solidcraft_feature_forms::bevel::MIN_WIDTH {
            return Err(tr!(app, "forms.bevel.width_range").to_owned());
        }
        return Ok(json!({"topology":{"tool":"bevel_edges","edges":state.edges,"distance":width}}));
    }
    if state.mode == Mode::EraseFill && matches!(state.fill_choices, FillChoices::Refined { .. }) {
        let tolerance = controls::tolerance(app).ok_or_else(|| tr!(app, "forms.prototype.invalid_tolerance").to_owned())?;
        return Ok(json!({"topology":{"tool":"erase_and_fill","faces":state.faces,"tolerance":tolerance}}));
    }
    let tool = match state.mode {
        Mode::Bridge => "bridge",
        Mode::EraseFill => "erase_and_fill",
        Mode::Fill => "fill_hole",
        Mode::Thicken => "thicken",
        Mode::Collapse => "weld",
        _ => return Err(tr!(app, "forms.prototype.invalid_number").to_owned()),
    };
    let distance = if state.mode == Mode::Thicken {
        let v = controls::number(app, &state.distance, solidcraft_engine::doc::expr::Kind::Length)
            .ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
        if !v.is_finite() || v.abs() < 1e-6 || v.abs() > 10_000.0 {
            return Err(tr!(app, "forms.prototype.invalid_number").to_owned());
        }
        v
    } else {
        0.0
    };
    let &(fill, _) = state.fill_choices.options().get(state.fill).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let mut topology = json!({"tool":tool,"distance":distance,"sharp":state.sharp,"fill_mode":fill,
        "vertices":state.vertices,"faces":state.faces,"edges":state.edges});
    let refined = app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_some());
    if (state.mode == Mode::Fill && matches!(state.fill_choices, FillChoices::Refined { .. })) || (state.mode == Mode::Collapse && refined) {
        let tolerance = controls::tolerance(app).ok_or_else(|| tr!(app, "forms.prototype.invalid_tolerance").to_owned())?;
        topology["tolerance"] = json!(tolerance);
    }
    if state.mode == Mode::Bridge {
        let (segments, offset, blend) = bridge_panel::fields(app, state)?;
        if bridge_panel::picked(state) {
            return Ok(json!({"topology":{"tool":"bridge","picked":true,"edges":state.edges,"segments":segments,"blend":blend}}));
        }
        topology["segments"] = json!(segments);
        topology["offset"] = json!(offset);
        topology["blend"] = json!(blend);
    }
    Ok(json!({"topology":topology}))
}
/// The other Form of a Weld, as `form.prototype.weld` takes it.
fn form_object(target: solidcraft_engine::schema::forms_prototype::FormObject) -> serde_json::Value {
    match target {
        solidcraft_engine::schema::forms_prototype::FormObject::Draft { part } => json!({"kind":"draft","part":part}),
        solidcraft_engine::schema::forms_prototype::FormObject::Feature { feature } => json!({"kind":"feature","feature":feature}),
    }
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let mut state = app.forms_prototype.tool_panel.take();
    if let Some(tool) = &state {
        ui.heading(app.tr_by_id(tool.mode.title()));
    }
    // Process this frame's edits before deciding whether Apply is ready.
    let height = (ui.available_height() - Tokens::get().form_footer_height - ui.spacing().item_spacing.y).max(0.0);
    let body = egui::ScrollArea::vertical()
        .id_salt("forms_active_tool_scroll")
        .min_scrolled_height(0.0)
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(tool) = &mut state {
                show_body(app, ui, tool);
            } else {
                ui.label(tr!(app, "forms.prototype.external_preview"));
                show_symmetry_off(app, ui);
            }
        });
    crate::scenario::publish_rect("forms_tool_body", body.inner_rect);
    let ready = state.as_ref().is_none_or(|tool| can_apply(tool) && context::complete(app)) && live_cad::mesh(app).is_some();
    let mut done = false;
    crate::ui_kit::Panel::editor_footer(ui, "forms_tool_footer", |ui| {
        ui.horizontal(|ui| {
            let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.apply"), crate::ui_kit::Button::Enabled(ready));
            crate::scenario::publish_target("forms_tool_apply", r.rect);
            if r.clicked() {
                let symmetry_off = turns_symmetry_off(app);
                done = run(app, "form.prototype.tool.apply", json!({}));
                if done && symmetry_off {
                    app.set_status(tr!(app, "forms.symmetry.turned_off").to_owned(), false);
                }
            }
            let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.cancel"), crate::ui_kit::Button::Normal);
            crate::scenario::publish_target("forms_tool_cancel", r.rect);
            if r.clicked() && run(app, "form.prototype.tool.cancel", json!({})) {
                if let Some(tool) = &state {
                    app.forms_prototype.elements = tool.elements.clone();
                    app.forms_prototype.pivot = tool.pivot;
                    selection::sync(app);
                }
                done = true;
            }
        });
    });
    if !done {
        app.forms_prototype.tool_panel = state;
    } else {
        app.forms_prototype.other_preview = None;
        app.forms_prototype.matching_preview = false;
        app.forms_prototype.mirror_face_pick = false;
    }
}

/// Weld: by openings, or by distance with this Form's own rims or with another Form's.
fn show_weld(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let by = [tr!(app, "forms.weld.by_openings").to_owned(), tr!(app, "forms.weld.by_distance").to_owned()];
    let mut within = usize::from(state.weld_within);
    let r =
        crate::ui_kit::choice_row(ui, tr!(app, "forms.weld.by"), "forms_weld_by", &mut within, &by.iter().map(String::as_str).collect::<Vec<_>>());
    crate::scenario::publish_handle("forms_weld_by", r.rect.center());
    state.weld_within = within == 1;
    if state.weld_within {
        let labels: Vec<_> =
            std::iter::once(tr!(app, "forms.weld.this_form").to_owned()).chain(state.other_forms.iter().map(|f| f.label.clone())).collect();
        let r = crate::ui_kit::choice_row(
            ui,
            tr!(app, "forms.weld.with"),
            "forms_weld_with",
            &mut state.weld_with,
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::scenario::publish_handle("forms_weld_with", r.rect.center());
        let label = tr!(app, "forms.prototype.distance").to_owned();
        crate::ui_kit::row(ui, &label, |ui| {
            let response = ui.scope(|ui| crate::ui_kit::field(ui, &mut state.weld_distance));
            crate::scenario::publish_handle("forms_weld_distance", response.response.rect.center());
        });
        app.forms_prototype.other_preview = state.weld_with.checked_sub(1).and_then(|i| state.other_forms.get(i)).and_then(|f| match f.target {
            solidcraft_engine::schema::forms_prototype::FormObject::Feature { feature } => Some(feature),
            _ => None,
        });
        if let Some(count) = weld_report(state) {
            ui.add(egui::Label::new(count).wrap());
        }
        show_symmetry_off(app, ui);
        ui.add(egui::Label::new(tr!(app, "forms.weld.within_help")).wrap());
        return;
    }
    let labels: Vec<_> = state.other_forms.iter().map(|f| f.label.clone()).collect();
    let previous = state.other;
    let r = crate::ui_kit::choice_row(
        ui,
        tr!(app, "forms.prototype.other_form"),
        "forms_weld_other",
        &mut state.other,
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    crate::scenario::publish_handle("forms_weld_other", r.rect.center());
    if previous != state.other {
        state.second_opening = 0;
    }
    let first = opening_choices(&state.first_openings);
    let second = state.other_forms.get(state.other).map(|f| opening_choices(&f.openings)).unwrap_or_default();
    for (label, id, value, options) in [
        ("forms.prototype.first_opening", "forms_weld_first_opening", &mut state.first_opening, first),
        ("forms.prototype.second_opening", "forms_weld_second_opening", &mut state.second_opening, second),
    ] {
        let r = crate::ui_kit::choice_row(ui, app.tr_by_id(label), id, value, &options.iter().map(String::as_str).collect::<Vec<_>>());
        crate::scenario::publish_handle(id, r.rect.center());
    }
    app.forms_prototype.other_preview = state.other_forms.get(state.other).and_then(|f| match f.target {
        solidcraft_engine::schema::forms_prototype::FormObject::Feature { feature } => Some(feature),
        _ => None,
    });
    show_symmetry_off(app, ui);
    ui.add(egui::Label::new(tr!(app, "forms.prototype.weld_help")).wrap());
}
/// What the applied Weld by distance joins, for the panel: "Welds 16 points into 8."
fn weld_report(state: &State) -> Option<String> {
    let report = state.report.as_ref().filter(|_| can_apply(state))?;
    let [points, into] = ["points", "into"].map(|key| report.get(key).and_then(serde_json::Value::as_u64).map(|n| n.to_string()));
    Some(tr!("forms.weld.within_report", points = &points?, into = &into?))
}
fn turns_symmetry_off(app: &SolveApp) -> bool {
    app.session.forms_prototype.as_ref().is_some_and(|form| form.symmetry_off)
}
/// Says before Apply that the previewed Weld or Unweld turns symmetry off.
fn show_symmetry_off(app: &SolveApp, ui: &mut egui::Ui) {
    if turns_symmetry_off(app) {
        ui.add(egui::Label::new(tr!(app, "forms.symmetry.turned_off")).wrap());
    }
}
fn show_body(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    if state.mode == Mode::Collapse && app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_some()) {
        ui.add(egui::Label::new(tr!(app, "forms.collapse.help")).wrap());
    }
    if state.mode.curve_source() {
        pipe_panel::show(app, ui, state);
    }
    if state.mode == Mode::MakeSymmetric {
        mirror_panel::show(app, ui, state);
        app.forms_prototype.mirror_face_pick = state.picking_support;
    }
    if state.mode == Mode::MakeCircular {
        circular_panel::show(app, ui, state);
    }
    if state.mode == Mode::Smooth {
        smooth_panel::show(app, ui, state);
    }
    if state.mode == Mode::SlideEdge {
        slide_panel::show(app, ui, state);
    }
    if state.mode == Mode::Interpolate {
        interpolate_panel::show(app, ui, state);
    }
    if state.mode == Mode::EditCurve {
        curve_panel::show(app, ui, state);
    }
    if state.mode == Mode::AddFace {
        face_points_panel::show(app, ui, state);
    }
    if state.mode == Mode::MergeEdge {
        merge_panel::show(app, ui, state);
    }
    if state.mode == Mode::Pull {
        pull_panel::show(app, ui, state);
    }
    if matches!(state.mode, Mode::Match | Mode::Surface) {
        let bodies: Vec<_> = state.supports.iter().map(|(name, _)| name.as_str()).collect();
        let old = state.support;
        let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.prototype.support_body"), "forms_match_body", &mut state.support, &bodies);
        crate::scenario::publish_handle("forms_match_body", r.rect.center());
        if old != state.support {
            state.support_face = 0;
            state.support_edges.clear();
        }
        let count = state.supports.get(state.support).map_or(0, |(_, count)| *count);
        let faces: Vec<_> = (0..count).map(|i| tr!("forms.prototype.support_face_index", index = &(i + 1).to_string())).collect();
        let previous_face = state.support_face;
        let r = crate::ui_kit::choice_row(
            ui,
            tr!(app, "forms.prototype.support_face"),
            "forms_match_face",
            &mut state.support_face,
            &faces.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::scenario::publish_handle("forms_match_face", r.rect.center());
        if previous_face != state.support_face {
            state.support_edges.clear();
        }
        let r = crate::ui_kit::button(
            ui,
            tr!(app, "forms.prototype.pick_support"),
            if state.picking_support { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
        );
        crate::scenario::publish_handle("forms_match_pick", r.rect.center());
        if r.clicked() {
            state.picking_support = !state.picking_support;
        }
        if state.mode == Mode::Match {
            let openings = opening_choices(&state.first_openings);
            let r = crate::ui_kit::choice_row(
                ui,
                tr!(app, "forms.prototype.first_opening"),
                "forms_match_opening",
                &mut state.first_opening,
                &openings.iter().map(String::as_str).collect::<Vec<_>>(),
            );
            crate::scenario::publish_handle("forms_match_opening", r.rect.center());
            // The shared continuity picker: Position (G0) to Curvature (G2), sent as `order` 0 to 2.
            let r = crate::ui_kit::continuity::row_ui(
                ui,
                tr!(app, "forms.prototype.continuity"),
                "forms_match_order",
                &mut state.match_order,
                MATCH_LEVELS,
            );
            crate::scenario::publish_handle("forms_match_order", r.rect.center());
            if state.match_order > 0 && !state.match_wire {
                let modes: [String; 2] =
                    [msg!("forms.prototype.selected_support"), msg!("forms.prototype.adjacent_support")].map(|key| app.tr(key).to_owned());
                let previous = state.match_adjacent;
                let r = crate::ui_kit::choice_row(
                    ui,
                    tr!(app, "forms.prototype.continuity_support"),
                    "forms_match_continuity_support",
                    &mut state.match_adjacent,
                    &modes.iter().map(String::as_str).collect::<Vec<_>>(),
                );
                crate::scenario::publish_handle("forms_match_continuity_support", r.rect.center());
                if previous != state.match_adjacent {
                    app.preferences.forms_match_adjacent = state.match_adjacent == 1;
                }
            }
            let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.match_wire"), &mut state.match_wire);
            crate::scenario::publish_handle("forms_match_wire", r.rect.center());
            if !state.support_edges.is_empty() {
                ui.label(tr!("forms.prototype.support_edges_selected", count = &state.support_edges.len().to_string()));
                if crate::ui_kit::button(ui, tr!(app, "forms.prototype.clear_support_edges"), crate::ui_kit::Button::Normal).clicked() {
                    state.support_edges.clear();
                }
            }
            for (i, key) in ["forms.prototype.match_position", "forms.prototype.match_tangent", "forms.prototype.match_curvature"]
                .iter()
                .enumerate()
                .take(state.match_order + 1)
            {
                crate::ui_kit::expr_row(ui, app.tr_by_id(key), &mut state.match_tolerances[i]);
            }
            ui.add(egui::Label::new(tr!(app, "forms.prototype.match_help")).wrap());
            if state.desired == state.applied
                && state.error.is_none()
                && let Some(report) = app.session.forms_prototype.as_ref().and_then(|f| f.match_report.as_ref())
            {
                ui.add(
                    egui::Label::new(solidcraft_ui_text::format(
                        match state.match_order {
                            0 => "forms.prototype.match_report_g0",
                            1 => "forms.prototype.match_report_g1",
                            _ => "forms.prototype.match_report",
                        },
                        &[
                            ("position", &format!("{:.6}", report.position_mm)),
                            ("tangent", &format!("{:.4}", report.tangent_deg)),
                            ("curvature", &format!("{:.6}", report.curvature_relative)),
                        ],
                    ))
                    .wrap(),
                );
            }
        } else {
            ui.add_enabled_ui(!state.repair, |ui| {
                for (i, key) in ["forms.prototype.surface_u", "forms.prototype.surface_v"].iter().enumerate() {
                    crate::ui_kit::expr_row(ui, app.tr_by_id(key), &mut state.surface_segments[i]);
                }
            });
            if state.repair {
                ui.add(egui::Label::new(tr!(app, "forms.repair.mapping_help")).wrap());
                let options: Vec<_> = [
                    "forms.repair.choose_mapping",
                    "forms.repair.uv",
                    "forms.repair.reverse_u",
                    "forms.repair.reverse_v",
                    "forms.repair.reverse_both",
                    "forms.repair.swap",
                    "forms.repair.swap_reverse_u",
                    "forms.repair.swap_reverse_v",
                    "forms.repair.swap_reverse_both",
                ]
                .map(|key| app.tr_by_id(key).to_owned())
                .into_iter()
                .collect();
                let response = crate::ui_kit::choice_row(
                    ui,
                    tr!(app, "forms.repair.mapping"),
                    "forms_repair_mapping",
                    &mut state.surface_mapping,
                    &options.iter().map(String::as_str).collect::<Vec<_>>(),
                );
                crate::scenario::publish_handle("forms_repair_mapping", response.rect.center());
            }
            // The shared continuity picker: Position (G0) or Tangent (G1), sent as `continuity` 0
            // or 1. Match's Curvature (G2) is kept for Match and shows here as the G1 it sends.
            let mut level = state.match_order.min(SURFACE_LEVELS.highest());
            let r =
                crate::ui_kit::continuity::row_ui(ui, tr!(app, "forms.prototype.continuity"), "forms_surface_continuity", &mut level, SURFACE_LEVELS);
            if r.changed() {
                state.match_order = level;
            }
            crate::scenario::publish_handle("forms_surface_continuity", r.rect.center());
            let response = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.surface_partition"), &mut state.surface_partition);
            crate::scenario::publish_handle("forms_surface_partition", response.rect.center());
            if response.changed() {
                app.preferences.forms_surface_partition = state.surface_partition;
            }
            ui.add(egui::Label::new(tr!(app, "forms.prototype.surface_help")).wrap());
        }
    }
    if state.mode == Mode::Unweld {
        if app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_some()) {
            ui.add(egui::Label::new(tr!(app, "forms.unweld.refined_help")).wrap());
        } else {
            let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.separate_forms"), &mut state.separate);
            crate::scenario::publish_handle("forms_unweld_separate", r.rect.center());
            show_symmetry_off(app, ui);
            ui.add(egui::Label::new(tr!(app, "forms.prototype.unweld_help")).wrap());
        }
    }
    if state.mode == Mode::Weld {
        show_weld(app, ui, state);
    }
    if state.mode == Mode::Bevel {
        crate::ui_kit::expr_row_as(ui, tr!(app, "forms.bevel.width"), "forms_bevel_width", &mut state.distance);
        ui.add(egui::Label::new(tr!(app, "forms.bevel.help")).wrap());
    }
    if state.mode == Mode::Thicken {
        let label = tr!(app, "forms.prototype.thickness").to_owned();
        crate::ui_kit::row(ui, &label, |ui| {
            let response = ui.scope(|ui| crate::ui_kit::field(ui, &mut state.distance));
            crate::scenario::publish_handle("forms_tool_distance", response.response.rect.center());
        });
        let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.sharp_rims"), &mut state.sharp);
        crate::scenario::publish_handle("forms_tool_sharp", r.rect.center());
        let r = crate::ui_kit::button(ui, tr!(app, "forms.prototype.reverse"), crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_tool_reverse", r.rect.center());
        if r.clicked()
            && let Some(value) = controls::number(app, &state.distance, solidcraft_engine::doc::expr::Kind::Length)
        {
            state.distance = (-value).to_string();
        }
    }
    if matches!(state.mode, Mode::Flatten | Mode::Straighten) {
        let options: [String; 5] =
            ["forms.prototype.best_fit", "forms.prototype.x", "forms.prototype.y", "forms.prototype.z", "forms.prototype.oriented_normal"]
                .map(|key| app.tr_by_id(key).to_owned());
        let r = crate::ui_kit::choice_row(
            ui,
            if state.mode == Mode::Flatten { tr!(app, "forms.prototype.plane_normal") } else { tr!(app, "forms.prototype.line_direction") },
            "forms_tool_direction",
            &mut state.direction,
            &options.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::scenario::publish_handle("forms_tool_direction", r.rect.center());
        let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.prototype.projection_controls"), &mut state.controls);
        crate::scenario::publish_handle("forms_tool_controls", r.rect.center());
    }
    if state.mode == Mode::Fill {
        let options = state.fill_choices.options();
        let labels: Vec<_> = options.iter().map(|(_, key)| app.tr_by_id(key).to_owned()).collect();
        let r = crate::ui_kit::choice_row(
            ui,
            tr!(app, "forms.prototype.fill_mode"),
            "forms_tool_fill",
            &mut state.fill,
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        crate::scenario::publish_handle("forms_tool_fill", r.rect.center());
        if matches!(state.fill_choices, FillChoices::Refined { .. }) {
            let help = if options.get(state.fill).is_some_and(|(mode, _)| *mode == "new_cap") {
                "forms.fill.new_cap_help"
            } else {
                "forms.fill.restore_material"
            };
            ui.add(egui::Label::new(app.tr_by_id(help)).wrap());
        }
    }
    if state.mode == Mode::EraseFill && matches!(state.fill_choices, FillChoices::Refined { .. }) {
        ui.add(egui::Label::new(tr!(app, "forms.fill.erase_refined_help")).wrap());
    }
    if state.mode == Mode::Inset {
        inset_panel::show(app, ui, state);
    }
    if state.mode == Mode::Bridge {
        bridge_panel::show(app, ui, state);
    }
    if state.local_bridge {
        ui.add(egui::Label::new(tr!(app, "forms.prototype.bridge_bakes_local")).wrap());
    }
    let now = ui.input(|i| i.time);
    let request = params(app, state);
    update_request(state, request, now);
    // A handle on its way with the pointer is no typing: its preview follows at once.
    if curve_panel::dragging(state) {
        state.deadline = now;
    }
    if state.mode == Mode::AddFace {
        face_points_panel::drop_stale_preview(app, state);
    }
    if state.pending.is_none()
        && state.desired != state.applied
        && !state.failed.as_ref().is_some_and(|(given, _)| state.desired.as_ref() == Some(given))
        && let Some(given) = state.desired.clone()
    {
        if now >= state.deadline {
            compute(app, ui.ctx(), state, given);
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(125));
        }
    }
    if state.pending.is_some() || live_cad::busy(app) || context::busy(app) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr!(app, "forms.prototype.previewing"));
        });
    }
    // An empty error shows no message (Add face before its third point); Apply waits because nothing is desired.
    let errors = [state.error.as_ref(), app.forms_prototype.live.error.as_ref(), app.forms_prototype.context.error.as_ref()];
    if let Some(error) = errors.into_iter().flatten().find(|error| !error.is_empty()) {
        ui.add(egui::Label::new(egui::RichText::new(error).color(Tokens::get().error)).wrap());
    }
}
fn opening_choices(openings: &[Vec<usize>]) -> Vec<String> {
    openings
        .iter()
        .enumerate()
        .map(|(i, l)| tr!("forms.prototype.opening_count", index = &(i + 1).to_string(), count = &l.len().to_string()))
        .collect()
}
pub(super) fn pointer(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput) {
    let Some(mut state) = app.forms_prototype.tool_panel.take() else {
        return;
    };
    if state.mode == Mode::MakeSymmetric {
        mirror_panel::pointer(app, ui, proj, input, &mut state);
        app.forms_prototype.mirror_face_pick = state.picking_support;
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    if state.mode == Mode::Pull {
        pull_panel::pointer(app, ui, proj, input, &mut state);
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    if state.mode == Mode::SlideEdge {
        slide_panel::pointer(ui, proj, input, &mut state);
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    if state.mode == Mode::AddFace {
        face_points_panel::pointer(app, ui, proj, input, &mut state);
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    if state.mode == Mode::EditCurve {
        curve_panel::pointer(app, ui, proj, input, &mut state);
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    if state.mode.curve_source() {
        pipe_panel::overlay(app, ui, proj, &state);
        if !pipe_panel::cad(&state) {
            app.forms_prototype.tool_panel = Some(state);
            return;
        }
    }
    if !(matches!(state.mode, Mode::Match | Mode::Surface) || state.mode.curve_source()) {
        app.forms_prototype.tool_panel = Some(state);
        return;
    }
    let entries = &app.forms_prototype.context.entries;
    let hit = if state.picking_support && input.inside && input.mode.is_none() {
        input.hover.and_then(|pos| {
            let (origin, direction) = proj.ray(pos);
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    let body = entry.name.as_ref()?;
                    let source = state.supports.iter().position(|(name, _)| name == body)?;
                    let (distance, Some(face)) =
                        super::surface::kept_hit(&crate::viewport::section_planes(app), entry.index.as_ref()?, &entry.mesh, origin, direction)?
                    else {
                        return None;
                    };
                    let face = face as usize;
                    Some((distance, i, source, face))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, entry, source, face)| {
                    let edge = if state.match_wire {
                        entries[entry]
                            .mesh
                            .edges
                            .iter()
                            .enumerate()
                            .filter_map(|(index, curve)| {
                                let distance = curve
                                    .windows(2)
                                    .filter_map(|p| {
                                        let a = proj.to_screen(p[0])?;
                                        let b = proj.to_screen(p[1])?;
                                        Some(solidcraft_kernel::form_maths::pixel_segment_distance(pos.into(), a.into(), b.into()))
                                    })
                                    .min_by(f32::total_cmp)?;
                                (distance < 10.0).then_some((distance, index))
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .map(|p| p.1)
                    } else {
                        None
                    };
                    (entry, source, face, edge)
                })
        })
    } else {
        None
    };
    if input.primary_pressed
        && let Some((_, source, face, edge)) = hit.filter(|(_, _, _, edge)| !state.mode.curve_source() || edge.is_some())
    {
        pick_support(&mut state, source, face, edge);
    }
    let chosen = state.supports.get(state.support).map(|(name, _)| name);
    for (i, entry) in entries.iter().enumerate() {
        let selected = entry.name.as_ref() == chosen && chosen.is_some();
        for (edge, curve) in entry.mesh.edges.iter().enumerate() {
            let hover = hit.is_some_and(|(entry, _, face, e)| {
                entry == i && if state.match_wire { e == Some(edge) } else { entry_faces(&app.forms_prototype.context.entries[i].mesh, edge, face) }
            });
            let highlight = selected
                && if state.mode.curve_source() {
                    pipe_panel::highlight(&state, edge)
                } else if state.match_wire && !state.support_edges.is_empty() {
                    state.support_edges.contains(&edge)
                } else {
                    entry_faces(&entry.mesh, edge, state.support_face)
                };
            if hover || highlight {
                outline(ui, proj, curve, hover);
            }
        }
    }
    app.forms_prototype.tool_panel = Some(state);
}
/// Takes a click on face `face` of support `source`, near its edge `edge` when there is one: the
/// edge is added to the picked ones or taken away from them, or the face is the support's.
fn pick_support(state: &mut State, source: usize, face: usize, edge: Option<usize>) {
    if state.support != source {
        state.support_edges.clear();
    }
    state.support = source;
    if state.match_wire {
        if let Some(edge) = edge
            && !state.support_edges.insert(edge)
        {
            state.support_edges.remove(&edge);
        }
    } else {
        state.support_face = face;
        state.support_edges.clear();
        state.picking_support = false;
    }
    if state.mode.curve_source() {
        pipe_panel::picked(state);
    }
}
fn outline(ui: &egui::Ui, proj: &Proj, curve: &[Vec3], hover: bool) {
    for pair in curve.windows(2) {
        if let (Some(a), Some(b)) = (proj.to_screen(pair[0]), proj.to_screen(pair[1])) {
            ui.painter().line_segment([a, b], Stroke::new(if hover { 3.0 } else { 2.0 }, Tokens::get().accent));
        }
    }
}
fn entry_faces(mesh: &Mesh, edge: usize, face: usize) -> bool {
    mesh.edge_faces.get(edge).is_some_and(|faces| faces.contains(&(face as u32)))
}
fn update_request(state: &mut State, request: Result<serde_json::Value, String>, now: f64) {
    match request {
        Ok(given) => {
            if state.desired.as_ref() != Some(&given) {
                state.error = state.failed.as_ref().filter(|(failed, _)| *failed == given).map(|(_, error)| error.clone());
                state.desired = Some(given);
                state.deadline = now + 0.12;
            }
        }
        Err(error) => {
            state.desired = None;
            state.error = Some(error);
        }
    }
}
/// What a preview's reply tells about the tool's result, for the tools that show it: Pull,
/// Interpolate, Merge Edge and Weld's result, the curve of Edit by Curve.
fn told(reply: &serde_json::Value) -> Option<serde_json::Value> {
    ["pull", "interpolate", "merge_edge", "weld", "edit_curve"].into_iter().find_map(|key| reply.get(key).cloned())
}
/// The report of the preview on screen; none while its inputs are not the panel's.
fn shown_report(state: &State) -> Option<&serde_json::Value> {
    state.report.as_ref().filter(|_| state.desired.is_some() && state.desired == state.applied && state.error.is_none())
}
/// A tool's result in words, each line in the text colour or, where it is no good news, as a
/// warning.
fn show_lines(ui: &mut egui::Ui, lines: Vec<(String, bool)>) {
    let tokens = Tokens::get();
    for (line, good) in lines {
        let color = if good { tokens.text } else { tokens.warning };
        ui.add(egui::Label::new(egui::RichText::new(line).color(color)).wrap());
    }
}
/// The pointer is on something of the open tool that a press takes hold of (a handle of Edit
/// by Curve), so the press does not turn the view.
pub(super) fn owns_pointer(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    app.forms_prototype.tool_panel.as_ref().is_some_and(|state| curve_panel::owns_pointer(state, proj, pos))
}
fn can_apply(state: &State) -> bool {
    state.pending.is_none() && state.desired.is_some() && state.desired == state.applied && state.error.is_none()
}
fn refuse(state: &mut State, given: serde_json::Value, error: String) {
    state.failed = Some((given, error.clone()));
    state.error = Some(error);
}
fn compute(app: &mut SolveApp, ctx: &egui::Context, state: &mut State, given: serde_json::Value) {
    let Some(form) = &app.session.forms_prototype else { return };
    let refined_erase = state.mode == Mode::EraseFill && matches!(state.fill_choices, FillChoices::Refined { .. });
    let refined_unweld = state.mode == Mode::Unweld && form.hierarchy.is_some();
    let refined_collapse = state.mode == Mode::Collapse && form.hierarchy.is_some();
    let needs_native = refined_erase || refined_unweld || refined_collapse || given["topology"]["fill_mode"] == "new_cap";
    #[cfg(not(target_arch = "wasm32"))]
    {
        let permit = if needs_native {
            let Some(permit) = finish::permit(app) else {
                state.error = Some(tr!(app, "forms.prototype.command_worker_busy").to_owned());
                let wait = std::time::Duration::from_millis(125);
                state.deadline = ctx.input(|input| input.time) + wait.as_secs_f64();
                ctx.request_repaint_after(wait);
                return;
            };
            Some(permit)
        } else {
            None
        };
        let revision = form.revision;
        let copy = app.session.scratch();
        let wake = ctx.clone();
        let params = given.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        match solidcraft_engine::kernel::kernel_thread("form-tool-preview").spawn(move || {
            let _permit = permit;
            let result = copy.compute_commands(&[("form.prototype.tool.preview".into(), params)], None).map_err(|e| e.to_string());
            let _ = tx.send(result);
            wake.request_repaint();
        }) {
            Ok(_) => {
                state.error = None;
                state.failed = None;
                state.pending = Some(Pending { revision, params: given, done: rx });
            }
            Err(error) => refuse(state, given, error.to_string()),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        if needs_native {
            #[cfg(target_arch = "wasm32")]
            {
                let message = if refined_collapse {
                    "forms.collapse.desktop_required"
                } else if refined_unweld {
                    "forms.unweld.refined_desktop_required"
                } else if refined_erase {
                    "forms.fill.erase_desktop_required"
                } else {
                    "forms.fill.desktop_required"
                };
                refuse(state, given, app.tr_by_id(message).to_owned());
            }
            return;
        }
        let _ = (ctx, form);
        compute_sync(app, state, given);
    }
}
#[cfg(any(target_arch = "wasm32", test))]
fn compute_sync(app: &mut SolveApp, state: &mut State, given: serde_json::Value) {
    match app.session.execute("form.prototype.tool.preview", &given) {
        Ok(reply) => {
            state.report = told(&reply);
            state.applied = Some(given);
            state.failed = None;
            state.error = None;
        }
        Err(error) => refuse(state, given, error.to_string()),
    }
}
pub(super) fn tick(app: &mut SolveApp) {
    let Some(mut state) = app.forms_prototype.tool_panel.take() else { return };
    if !app.session.forms_prototype.as_ref().is_some_and(|f| f.has_tool_preview()) {
        return;
    }
    let Some(pending) = &state.pending else {
        app.forms_prototype.tool_panel = Some(state);
        return;
    };
    let result = match pending.done.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            app.forms_prototype.tool_panel = Some(state);
            return;
        }
        Err(_) => Err(tr!(app, "forms.prototype.preview_stopped").to_owned()),
    };
    let current =
        state.desired.as_ref() == Some(&pending.params) && app.session.forms_prototype.as_ref().is_some_and(|f| f.revision == pending.revision);
    let given = pending.params.clone();
    state.pending = None;
    if current {
        match result.and_then(|prepared| app.session.accept_commands(prepared).map_err(|e| e.to_string())) {
            Ok(replies) => {
                state.report = replies.iter().find_map(|(_, reply)| told(reply));
                state.applied = Some(given);
                state.failed = None;
                state.error = None;
                for (id, reply) in replies {
                    let _ = app.command_completed(&id, Ok(reply));
                }
            }
            Err(error) => refuse(&mut state, given, error),
        }
    }
    app.forms_prototype.tool_panel = Some(state);
}
pub(super) fn cancel(app: &mut SolveApp) {
    app.forms_prototype.matching_preview = false;
    app.forms_prototype.mirror_face_pick = false;
    app.forms_prototype.other_preview = None;
    if let Some(state) = app.forms_prototype.tool_panel.take()
        && run(app, "form.prototype.tool.cancel", json!({}))
    {
        app.forms_prototype.elements = state.elements;
        app.forms_prototype.pivot = state.pivot;
        selection::sync(app);
    } else if app.session.forms_prototype.as_ref().is_some_and(|f| f.has_tool_preview()) {
        run(app, "form.prototype.tool.cancel", json!({}));
        selection::sync(app);
    }
}

/// Whether Add face is open with a point picked, so [`take_back_point`] has one to take back.
pub(super) fn can_take_back_point(app: &SolveApp) -> bool {
    app.forms_prototype.tool_panel.as_ref().is_some_and(|state| state.mode == Mode::AddFace && !state.face_points.is_empty())
}
/// Backspace or the Undo key in Add face: take back the last picked point. False when another tool
/// is open or no point is picked.
pub(super) fn take_back_point(app: &mut SolveApp) -> bool {
    app.forms_prototype.tool_panel.as_mut().is_some_and(|state| state.mode == Mode::AddFace && face_points_panel::take_back(state))
}
#[cfg(all(test, not(target_arch = "wasm32")))]
/// Tests: wait for the open tool's preview (see [`super::wait_for_workers`]).
pub(super) fn wait_for_worker(app: &mut SolveApp) {
    if let Some(pending) = app.forms_prototype.tool_panel.as_mut().and_then(|state| state.pending.as_mut()) {
        super::wait_for_answer(&mut pending.done);
    }
}
#[cfg(not(target_arch = "wasm32"))]
/// A preview is in flight from the moment its request changes: while it waits out the typing pause or
/// for the command worker (`desired` ahead of `applied`, not refused) as well as once it runs.
pub(super) fn in_flight(app: &SolveApp) -> bool {
    app.forms_prototype.tool_panel.as_ref().is_some_and(|state| {
        let refused = state.failed.as_ref().is_some_and(|(given, _)| state.desired.as_ref() == Some(given));
        state.pending.is_some() || (state.desired.is_some() && state.desired != state.applied && !refused)
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synchronous_preview_failure_keeps_the_successful_request_and_its_refusal() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        start(&mut app, Mode::Thicken);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.distance = "2 mm".into();
        let a = params(&app, &state).unwrap();
        update_request(&mut state, Ok(a.clone()), 0.0);
        compute_sync(&mut app, &mut state, a.clone());
        assert!(can_apply(&state));
        let accepted = app.session.forms_prototype.as_ref().unwrap().definition();
        let b = json!({"topology":{"tool":"thicken","distance":0.0}});
        update_request(&mut state, Ok(b.clone()), 1.0);
        compute_sync(&mut app, &mut state, b.clone());
        let failure = state.error.clone().unwrap();
        assert_eq!(state.applied, Some(a.clone()));
        assert!(!can_apply(&state));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), accepted);
        update_request(&mut state, Err("invalid expression".into()), 2.0);
        assert!(!can_apply(&state));
        update_request(&mut state, Ok(b.clone()), 3.0);
        assert_eq!(state.error.as_deref(), Some(failure.as_str()));
        assert_eq!(state.failed.as_ref().map(|(given, _)| given), Some(&b));
        assert!(!can_apply(&state));
        update_request(&mut state, Ok(a), 4.0);
        assert!(can_apply(&state));
        update_request(&mut state, Ok(b), 5.0);
        assert_eq!(state.error.as_deref(), Some(failure.as_str()));
        assert!(!can_apply(&state));
    }

    #[test]
    fn rejected_async_preview_never_marks_the_failed_request_as_applied() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","segments":[2,2,1],"levels":0})).unwrap();
        start(&mut app, Mode::Thicken);
        let a = json!({"topology":{"tool":"thicken","distance":2.0}});
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), a.clone())], None).unwrap();
        inject(&mut app, revision, a.clone(), prepared);
        tick(&mut app);
        assert!(can_apply(app.forms_prototype.tool_panel.as_ref().unwrap()));
        let accepted = app.session.forms_prototype.as_ref().unwrap().definition();
        let b = json!({"topology":{"tool":"thicken","distance":3.0}});
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), b.clone())], None).unwrap();
        app.session.doc_mut().name = "Changed during preview".into();
        inject(&mut app, revision, b.clone(), prepared);
        tick(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), accepted);
        let state = app.forms_prototype.tool_panel.as_mut().unwrap();
        let failure = state.error.clone().unwrap();
        assert_eq!(state.applied, Some(a));
        assert!(!can_apply(state));
        update_request(state, Err("invalid expression".into()), 1.0);
        update_request(state, Ok(b), 2.0);
        assert_eq!(state.error.as_deref(), Some(failure.as_str()));
        assert!(!can_apply(state));
    }
    /// The button, the picked loop and Undo on screen are in the scenario `forms_bevel_edge`.
    #[test]
    fn bevel_panel_requests_the_picked_edges_and_width_and_applies_one_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[40,20,20],"segments":[4,1,1],"levels":0})).unwrap();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
        // No edge picked: the button says so, and the tool does not start.
        assert_eq!(topology_unavailable(&app, "bevel_edges"), Some("forms.prototype.select_edges_for_tool"));
        start(&mut app, Mode::Bevel);
        assert!(!active(&app));
        // The loop of four edges at x = 0.
        let cage = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let mut seam: Vec<_> = cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| cage.points[v].x == 0.0)).collect();
        seam.sort_unstable();
        assert_eq!(seam.len(), 4);
        app.forms_prototype.elements.extend(seam.iter().map(|&edge| Element::Edge(edge)));
        selection::sync(&mut app);
        assert_eq!(topology_unavailable(&app, "bevel_edges"), None);
        start(&mut app, Mode::Bevel);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.edges.sort_unstable();
        // The width starts at a fiftieth of the Form's 40 mm.
        assert_eq!(params(&app, &state).unwrap(), json!({"topology":{"tool":"bevel_edges","edges":seam,"distance":0.8}}));
        for (width, refusal) in [
            ("0", "forms.bevel.width_range"),
            ("-1", "forms.bevel.width_range"),
            ("0.0005", "forms.bevel.width_range"),
            ("wide", "forms.prototype.invalid_number"),
        ] {
            state.distance = width.into();
            assert_eq!(params(&app, &state).unwrap_err(), app.tr_by_id(refusal));
        }
        // The x of the points the band adds to the box's 20, in order.
        let added = |app: &SolveApp| {
            let mut xs: Vec<f64> = app.session.forms_prototype.as_ref().unwrap().cage.points[20..].iter().map(|p| p.x).collect();
            xs.sort_by(f64::total_cmp);
            xs
        };
        // 2 mm: four points 2 mm to each side of the loop.
        let band = [-2.0, -2.0, -2.0, -2.0, 2.0, 2.0, 2.0, 2.0];
        state.distance = "2 mm".into();
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        compute_sync(&mut app, &mut state, given.clone());
        assert!(can_apply(&state));
        assert_eq!(added(&app), band);
        // The box's sections are 10 mm apart: a band of 10 mm is refused with the width that
        // fits, cannot be applied, and leaves the last preview.
        state.distance = "10 mm".into();
        let wide = params(&app, &state).unwrap();
        update_request(&mut state, Ok(wide.clone()), 1.0);
        compute_sync(&mut app, &mut state, wide);
        assert!(state.error.as_deref().is_some_and(|error| error.ends_with("the largest width that fits is 9.999 mm")), "{:?}", state.error);
        assert!(!can_apply(&state));
        assert_eq!(added(&app), band);
        update_request(&mut state, Ok(given), 2.0);
        assert!(can_apply(&state));
        app.forms_prototype.tool_panel = Some(state);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo + 1);
        assert_eq!(added(&app), band);
        // A refined Form has no base cage to bevel.
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        assert_eq!(unavailable(&app, Mode::Bevel), Some("forms.prototype.base_tool_required"));
        assert_eq!(topology_unavailable(&app, "bevel_edges"), Some("forms.prototype.base_tool_required"));
    }
    #[test]
    fn tool_entry_rechecks_refinement_and_undo_without_mutating_a_refused_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[1,1,1],"levels":1})).unwrap();
        assert!(unavailable(&app, Mode::Thicken).is_none());
        app.session.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone();
        let selection = app.forms_prototype.elements.clone();
        for mode in [Mode::Thicken, Mode::Weld] {
            assert_eq!(unavailable(&app, mode), Some("forms.prototype.base_tool_required"));
            start(&mut app, mode);
            assert!(!active(&app));
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
            assert_eq!(app.forms_prototype.elements, selection);
        }
        let erase_reason = if cfg!(target_arch = "wasm32") { "forms.fill.erase_desktop_required" } else { "forms.prototype.select_faces_for_tool" };
        assert_eq!(unavailable(&app, Mode::EraseFill), Some(erase_reason));
        start(&mut app, Mode::EraseFill);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, selection);
        let fill_reason = if cfg!(target_arch = "wasm32") { "forms.fill.desktop_required" } else { "forms.fill.select_rim" };
        assert_eq!(unavailable(&app, Mode::Fill), Some(fill_reason));
        start(&mut app, Mode::Fill);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, selection);
        for mode in [Mode::Bridge, Mode::Match] {
            assert!(unavailable(&app, mode).is_none(), "supported hierarchy entry keeps its detailed geometry checks");
        }
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(unavailable(&app, Mode::Thicken).is_none());
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        start(&mut app, Mode::Thicken);
        assert!(active(&app));
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    /// A 10 mm box of one segment cut around its first face and kept in one Form: two rims of four
    /// points at the same places, and no other Form to weld to.
    #[test]
    fn weld_by_distance_joins_this_forms_own_rims_and_tells_how_many_points() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        // A closed Form has nothing to weld.
        start(&mut app, Mode::Weld);
        assert!(!active(&app));
        assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Weld needs a Form with an opening."));
        let face = app.session.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let seam: Vec<_> = face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| [a, b]).collect();
        app.run("form.prototype.unweld", json!({"edges":seam,"separate":false})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage.points.len(), 12);
        start(&mut app, Mode::Weld);
        assert!(active(&app), "Weld opens for a Form's own rims even with no other Form");
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.weld_within);
        assert_eq!(state.weld_with, 0);
        state.weld_distance = "x".into();
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.invalid_number"));
        // A number out of range goes to the preview, which says what is wrong with it.
        for bad in ["0", "-1", "20000"] {
            state.weld_distance = bad.into();
            let given = params(&app, &state).unwrap();
            compute_sync(&mut app, &mut state, given);
            let error = state.error.clone().unwrap_or_default();
            assert!(error.contains("the weld distance must be greater than 0 and at most 10000 mm"), "{bad}: {error}");
        }
        state.weld_distance = "0.01".into();
        let given = params(&app, &state).unwrap();
        assert_eq!(given, json!({"topology":{"tool":"weld","vertices":[],"within":0.01}}));
        update_request(&mut state, Ok(given.clone()), 0.0);
        assert_eq!(weld_report(&state), None, "nothing is reported before the preview");
        compute_sync(&mut app, &mut state, given);
        assert!(can_apply(&state));
        assert_eq!(weld_report(&state).as_deref(), Some("Welds 8 points into 4."));
        // By openings there is no other Form to choose.
        state.weld_within = false;
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.weld_openings_required"));
        app.forms_prototype.tool_panel = Some(state);
        app.session.execute("form.prototype.tool.apply", &json!({})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!((f.cage.points.len(), f.cage.faces.len()), (8, 6));
        assert!(f.cage.boundary_loops().unwrap().is_empty());
    }
    #[test]
    fn weld_by_distance_with_another_form_names_it() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let face = app.session.forms_prototype.as_ref().unwrap().cage.faces[0].clone();
        let seam: Vec<_> = face.iter().zip(face.iter().cycle().skip(1)).map(|(&a, &b)| [a, b]).collect();
        app.run("form.prototype.unweld", json!({"edges":seam})).unwrap();
        let part = *app.session.forms_prototype.as_ref().unwrap().parts.keys().next().unwrap();
        start(&mut app, Mode::Weld);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // With another Form it opens by openings, as before.
        assert!(!state.weld_within);
        (state.weld_within, state.weld_with) = (true, 1);
        let given = params(&app, &state).unwrap();
        assert_eq!(given, json!({"weld":{"other":{"kind":"draft","part":part},"within":0.01}}));
        compute_sync(&mut app, &mut state, given);
        assert_eq!(state.report, Some(json!({"points":8,"into":4})));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn refined_fill_preview_uses_a_deleted_rim_and_cancel_restores_selection() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[9,9,1],"segments":[3,3,1],"levels":0})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[4],"counts":[2,2]})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let intact = f.definition();
        let h = f.hierarchy.as_ref().unwrap();
        let leaf = h.leaves.iter().position(|leaf| leaf.active && leaf.root == 4).unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[leaf]})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let hole = f.definition();
        let undo = f.inspect()["undo"].clone();
        let rims = solidcraft_engine::doc::forms::match_openings(&hole.cage, hole.hierarchy.as_ref()).unwrap();
        let rim = rims.iter().find(|rim| rim.len() == 4).unwrap();
        let edge = [rim[0].min(rim[1]), rim[0].max(rim[1])];
        let picked = BTreeSet::from([Element::Edge(edge)]);
        app.forms_prototype.elements = picked.clone();
        selection::sync(&mut app);
        let pivot = Vec3::new(1.0, 2.0, 0.0);
        app.forms_prototype.pivot = Some(pivot);
        assert!(unavailable(&app, Mode::Fill).is_none());
        start(&mut app, Mode::Fill);
        let state = app.forms_prototype.tool_panel.as_ref().unwrap();
        let request = params(&app, state).unwrap();
        assert_eq!(request["topology"]["edges"], json!([edge]));
        assert_eq!(request["topology"]["fill_mode"], "automatic");
        assert_eq!(request["topology"]["tolerance"], 0.05);
        app.run("form.prototype.tool.preview", request).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), intact);
        cancel(&mut app);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), hole);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, picked);
        assert_eq!(app.forms_prototype.pivot, Some(pivot));
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn refined_erase_and_fill_worker_cancel_restores_selected_material_and_pivot() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[10],"counts":[2,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let hierarchy = before.hierarchy.as_ref().unwrap();
        let faces: Vec<_> = hierarchy.leaves.iter().enumerate().filter_map(|(id, leaf)| (leaf.active && leaf.root == 10).then_some(id)).collect();
        let cap = hierarchy.leaves.len();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let picked: BTreeSet<_> = faces.iter().copied().map(Element::Face).collect();
        app.forms_prototype.elements = picked.clone();
        let vertex = form.logical.faces[faces[0]][0];
        app.forms_prototype.elements.insert(Element::Vertex(vertex));
        assert_eq!(unavailable(&app, Mode::EraseFill), Some("forms.fill.erase_faces_only"));
        app.forms_prototype.elements.remove(&Element::Vertex(vertex));
        selection::sync(&mut app);
        let pivot = Vec3::new(1.0, 2.0, 0.0);
        app.forms_prototype.pivot = Some(pivot);
        assert_eq!(unavailable(&app, Mode::EraseFill), None);
        start(&mut app, Mode::EraseFill);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let request = params(&app, &state).unwrap();
        assert_eq!(request, json!({"topology":{"tool":"erase_and_fill","faces":faces,"tolerance":0.05}}));
        state.desired = Some(request.clone());
        let ctx = egui::Context::default();
        let permit = finish::permit(&app).unwrap();
        compute(&mut app, &ctx, &mut state, request.clone());
        assert!(state.pending.is_none());
        assert_eq!(state.error.as_deref(), Some(tr!(app, "forms.prototype.command_worker_busy")));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        drop(permit);
        compute(&mut app, &ctx, &mut state, request);
        let work = state.pending.take().unwrap();
        let result = work.done.recv().unwrap();
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        state.pending = Some(Pending { done, ..work });
        app.forms_prototype.tool_panel = Some(state);
        tick(&mut app);
        let state = app.forms_prototype.tool_panel.as_ref().unwrap();
        assert!(state.error.is_none(), "{:?}", state.error);
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.hierarchy.as_ref().unwrap().quad_cap_face(), Some(cap));
        assert_eq!(form.inspect()["undo"], undo + 1);
        assert!(faces.iter().all(|&id| form.logical.faces[id].is_empty()));
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, picked);
        assert_eq!(app.forms_prototype.pivot, Some(pivot));
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn new_cap_preview_uses_native_worker_and_keeps_rim_selection_on_cancel() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[8,8,1],"segments":[4,4,1],"levels":0})).unwrap();
        let edge: [usize; 2] = app.session.forms_prototype.as_ref().unwrap().logical.faces[10][..2].try_into().unwrap();
        let edge = [edge[0].min(edge[1]), edge[0].max(edge[1])];
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[10]})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[0],"counts":[2,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let cap_face = before.hierarchy.as_ref().unwrap().leaves.len();
        let picked = BTreeSet::from([Element::Edge(edge)]);
        app.forms_prototype.elements = picked.clone();
        selection::sync(&mut app);
        let pivot = Vec3::new(1.0, 2.0, 0.0);
        app.forms_prototype.pivot = Some(pivot);
        start(&mut app, Mode::Fill);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap()["topology"]["fill_mode"], "automatic");
        state.fill = 2;
        let request = params(&app, &state).unwrap();
        assert_eq!(request["topology"]["fill_mode"], "new_cap");
        assert_eq!(request["topology"]["edges"], json!([edge]));
        state.desired = Some(request.clone());
        let ctx = egui::Context::default();
        let permit = finish::permit(&app).unwrap();
        compute(&mut app, &ctx, &mut state, request.clone());
        assert!(state.pending.is_none() && state.applied.is_none());
        assert_eq!(state.error.as_deref(), Some(tr!(app, "forms.prototype.command_worker_busy")));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        drop(permit);

        compute(&mut app, &ctx, &mut state, request.clone());
        let work = state.pending.take().unwrap();
        let result = work.done.recv().unwrap();
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        state.pending = Some(Pending { done, ..work });
        app.forms_prototype.tool_panel = Some(state);
        tick(&mut app);
        let state = app.forms_prototype.tool_panel.as_ref().unwrap();
        assert!(state.error.is_none(), "{:?}", state.error);
        assert_eq!(state.applied.as_ref(), Some(&request));
        assert_eq!(params(&app, state).unwrap(), request, "a live cap candidate must not remove the selected mode");
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.hierarchy.as_ref().unwrap().quad_cap_face(), Some(cap_face));
        assert_eq!(form.inspect()["undo"], undo + 1);
        // Apply a copy to exercise current exact region ownership. The live
        // preview remains open so Cancel is tested on the original editor.
        let mut accepted = SolveApp::new(Default::default(), Default::default());
        accepted.session = app.session.scratch();
        accepted.forms_prototype.controls.tolerance.clone_from(&app.forms_prototype.controls.tolerance);
        accepted.run("form.prototype.tool.apply", json!({})).unwrap();
        fit(&mut accepted);
        accepted.cam.pitch = std::f64::consts::FRAC_PI_2;
        accepted.cam.fov = 0.0;
        accepted.forms_prototype.pick = Pick::Face;
        let proj = crate::viewport::projection(&accepted, egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0)));
        let form = accepted.session.forms_prototype.as_ref().unwrap();
        let [a, b, c] = form.surface.mesh.tri(&form.surface.mesh.triangles[0]).unwrap();
        let skin = proj.to_screen((a + b + c) / 3.0).unwrap();
        let (o, d) = proj.ray(skin);
        assert!(form.surface.index.raycast(&form.surface.mesh, o, d).is_some());
        assert!(
            surface::nearest_with(&accepted, &proj, skin, Pick::Face).is_none(),
            "the incomplete skin fallback cannot resolve a face on a capped Form"
        );
        live_cad::install_for_test(&mut accepted);
        let exact = live_cad::selection_geometry(&accepted).unwrap();
        let native_face = exact.faces.iter().position(|owner| *owner == live_cad::ExactFaceOwner::Face(cap_face)).unwrap();
        assert!(exact.logical.as_ref().unwrap().accepts(&BTreeSet::from([Element::Face(cap_face)]), Pick::Face));
        let geometry = solidcraft_engine::doc::kernel::face_geometry(&exact.body, native_face).unwrap();
        let [[u0, u1], [v0, v1]] = exact.body.try_record().unwrap().faces[native_face].domain;
        let (center, _, _) = geometry.surface.derivs((u0 + u1) / 2.0, (v0 + v1) / 2.0).unwrap();
        let pixel = proj.to_screen(center).unwrap();
        assert!(surface::nearest_with(&accepted, &proj, pixel, Pick::Face).is_none(), "a displayed cap cannot acquire a face owner through a click");
        let offset = egui::vec2(3.0, 3.0);
        let region = crate::selection::BoxSel::from_drag(pixel + offset, pixel - offset);
        let selected = region_geometry::Query::capture(&accepted, &proj, &region).unwrap().run().unwrap();
        assert_eq!(selected, BTreeSet::from([Element::Face(cap_face)]));
        accepted.forms_prototype.elements = selected;
        selection::sync(&mut accepted);
        assert!(surface::cap_selected(&accepted));
        assert!(triad(&accepted).is_some());
        let before_delete = accepted.session.forms_prototype.as_ref().unwrap().definition();
        accepted.forms_prototype.elements.insert(Element::Edge(edge));
        assert_eq!(topology_unavailable(&accepted, "delete_faces"), Some("forms.fill.select_cap_only"));
        assert!(shortcut(&mut accepted, &ctx, egui::Key::Delete, egui::Modifiers::NONE));
        assert!(accepted.forms_prototype.pending.is_none());
        assert_eq!(accepted.session.forms_prototype.as_ref().unwrap().definition(), before_delete);
        accepted.forms_prototype.elements.remove(&Element::Edge(edge));
        assert_eq!(topology_unavailable(&accepted, "delete_faces"), None);
        accepted.forms_prototype.pivot = Some(pivot);
        assert!(shortcut(&mut accepted, &ctx, egui::Key::Delete, egui::Modifiers::NONE));
        assert!(accepted.forms_prototype.pending.is_some());
        assert_eq!(accepted.session.forms_prototype.as_ref().unwrap().definition(), before_delete);
        assert_eq!(accepted.forms_prototype.elements, BTreeSet::from([Element::Face(cap_face)]));
        assert_eq!(accepted.forms_prototype.pivot, Some(pivot));
        finish::flush_for_test(&mut accepted).unwrap();
        let form = accepted.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.inspect()["undo"], undo + 2);
        assert!(form.logical.faces[cap_face].is_empty());
        assert!(accepted.forms_prototype.elements.is_empty());
        assert_eq!(accepted.forms_prototype.pivot, None);
        cancel(&mut app);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        assert_eq!(app.forms_prototype.elements, picked);
        assert_eq!(app.forms_prototype.pivot, Some(pivot));
    }
    #[test]
    fn closed_form_and_selection_reasons_match_tool_entry() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"size":4,"segments":[1,1,1],"levels":1})).unwrap();
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(unavailable(&app, Mode::Thicken), Some("forms.prototype.open_surface_required"));
        assert_eq!(unavailable(&app, Mode::Collapse), Some("forms.prototype.two_points_required"));
        assert_eq!(unavailable(&app, Mode::Unweld), Some("forms.prototype.unweld_seam_required"));
        start(&mut app, Mode::Thicken);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        app.forms_prototype.elements.insert(Element::Edge([source.cage.faces[0][0], source.cage.faces[0][1]]));
        selection::sync(&mut app);
        assert!(unavailable(&app, Mode::Collapse).is_none());
        app.forms_prototype.elements.clear();
        app.forms_prototype.elements.insert(Element::Face(0));
        selection::sync(&mut app);
        assert!(unavailable(&app, Mode::Unweld).is_none(), "a face region supplies its separating seam");
    }
    #[test]
    fn retained_match_keeps_reattachment_available_and_blocks_unrelated_tools() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session
            .execute("solid.box", &json!({"corner":[-2,-3,-1],"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"}))
            .unwrap();
        let body = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|plane| plane.normal().z > 0.99)).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,1],"levels":1})).unwrap();
        let center =
            app.session.forms_prototype.as_ref().unwrap().cage.points.iter().position(|point| point.x.abs() < 1e-8 && point.y.abs() < 1e-8).unwrap();
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[center],"positions":[[0,0,2]]})).unwrap();
        let ring = app.session.forms_prototype.as_ref().unwrap().cage.boundary_loops().unwrap().remove(0);
        app.session
            .execute("form.prototype.match", &json!({"body":"Support","face":top,"edge":[ring[0],ring[1]],"order":0,"tolerance":0.01}))
            .unwrap();
        let feature = app.session.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let solidcraft_engine::doc::FeatureKind::Form { definition, .. } = &mut app.session.doc_mut().feature_mut(feature).unwrap().kind else {
            panic!("Form")
        };
        let solidcraft_engine::doc::forms::SupportRef::Face { body, .. } = &mut definition.matching.as_mut().unwrap().source else { panic!("face") };
        *body = "Missing support".into();
        app.session.refresh();
        app.session.execute("form.repair", &json!({"feature":feature})).unwrap();
        opened(&mut app);
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(unavailable(&app, Mode::Match).is_none());
        assert_eq!(unavailable(&app, Mode::Surface), Some("forms.prototype.reattach_before_tool"));
        assert_eq!(topology_unavailable(&app, "extrude_faces"), Some("forms.prototype.reattach_before_tool"));
        start(&mut app, Mode::Thicken);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        start(&mut app, Mode::Match);
        assert!(active(&app));
        cancel(&mut app);
        assert!(app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
    }
    #[test]
    fn retained_surface_mapping_is_explicit_and_qualification_uses_the_existing_preview_worker() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":4,"width":6,"height":1,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().body("Support").unwrap().body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top,"segments":[3,2],"continuity":0,"partition":false})).unwrap();
        assert!(unavailable(&app, Mode::Surface).is_none());
        assert!(unavailable(&app, Mode::Flatten).is_none());
        assert!(unavailable(&app, Mode::Smooth).is_none());
        assert!(unavailable(&app, Mode::Straighten).is_none());
        assert_eq!(unavailable(&app, Mode::Match), Some("forms.prototype.surface_fixed_grid"));
        assert_eq!(topology_unavailable(&app, "extrude_faces"), Some("forms.prototype.surface_fixed_grid"));
        let feature = app.session.execute("form.prototype.commit", &json!({"tolerance":0.01})).unwrap()["feature"].as_u64().unwrap();
        let solidcraft_engine::doc::FeatureKind::Form { definition, .. } = &mut app.session.doc_mut().feature_mut(feature).unwrap().kind else {
            panic!("Form")
        };
        let solidcraft_engine::doc::forms::SupportRef::Face { body, .. } = &mut definition.profile.as_mut().unwrap().source else { panic!("face") };
        *body = "Missing support".into();
        app.session.refresh();
        app.session.execute("form.repair", &json!({"feature":feature})).unwrap();
        opened(&mut app);
        let source = app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(unavailable(&app, Mode::Surface).is_none());
        assert_eq!(unavailable(&app, Mode::Flatten), Some("forms.prototype.reattach_before_tool"));
        assert_eq!(unavailable(&app, Mode::Smooth), Some("forms.prototype.reattach_before_tool"));
        assert_eq!(topology_unavailable(&app, "thicken"), Some("forms.prototype.reattach_before_tool"));
        start(&mut app, Mode::Thicken);
        assert!(!active(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        start(&mut app, Mode::Surface);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(params(&app, &state).is_err());
        assert_eq!(state.surface_segments, ["3", "2"]);
        state.support_face = top;
        state.surface_mapping = 1;
        let given = params(&app, &state).unwrap();
        assert_eq!(given["surface"]["reattach"], json!({"swap":false,"reverse_u":false,"reverse_v":false}));
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        assert!(app.forms_prototype.tool_panel.as_ref().unwrap().error.is_none());
        assert!(app.session.forms_prototype.as_ref().unwrap().repair.is_some());
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})), "the accepted worker result carries the qualified source identity");
        assert!(app.session.forms_prototype.as_ref().unwrap().repair.is_none());
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        assert!(app.session.forms_prototype.as_ref().unwrap().repair.is_some());
    }
    #[test]
    fn pipe_ribbon_uses_expression_fields_segment_overrides_and_source_based_cancel() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"})).unwrap();
        let mesh = app.session.model.state().body("Support").unwrap().mesh();
        let edges: BTreeSet<_> = mesh
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.first().is_some_and(|p| p.len() < 1e-8) || e.last().is_some_and(|p| p.len() < 1e-8))
            .map(|(i, _)| i)
            .collect();
        app.start("form.pipe");
        assert!(app.dialog.is_none());
        assert!(matching(&app));
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let key = context::key(&app);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(context::key(&app), key);
        state.pipe.as_mut().unwrap().diameter = "1 mm + 1 mm".into();
        state.pipe.as_mut().unwrap().all_edges = false;
        state.support_edges = edges;
        let given = params(&app, &state).unwrap();
        assert_eq!(given["pipe"]["diameter"], 2.0);
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.pipe.is_some());
        assert_eq!(form.pipe_segments.len(), 3);
        let segment = form.pipe_segments[0].key.clone();
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.pipe.as_mut().unwrap().overrides.insert(segment.clone(), ["3 mm".into(), "4".into()]);
        let given = params(&app, &state).unwrap();
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.pipe.as_ref().unwrap().settings.overrides[&segment].diameter, Some(3.0));
        assert_eq!(form.pipe_segments[0].samples, 4);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(app.session.forms_prototype.as_ref().unwrap().pipe_segments.is_empty());
        assert!(!matching(&app));
    }
    #[test]
    fn pipe_ribbon_sends_the_end_shapes_and_reopens_with_the_forms_own() {
        use solidcraft_feature_forms::pipe_network::EndShape;
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane":"XY","name":"Rod"})).unwrap();
        app.session.execute("sketch.line", &json!({"points":[[0,0],[40,0]]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.pipe");
        assert!(matching(&app));
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // The rows open on the default and send it by name.
        assert_eq!(pipe_panel::ends_for_test(&state), [EndShape::Soft; 2]);
        let given = params(&app, &state).unwrap();
        assert_eq!((&given["pipe"]["start"], &given["pipe"]["end"]), (&json!("soft"), &json!("soft")));
        pipe_panel::set_ends_for_test(&mut state, [EndShape::Point, EndShape::Open]);
        let given = params(&app, &state).unwrap();
        assert_eq!((&given["pipe"]["start"], &given["pipe"]["end"]), (&json!("point"), &json!("open")));
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        // The preview: a creased tip control one radius before the start, and the end left open.
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(form.cage.vertex_creases.len(), 1);
        assert!(form.control_positions()[form.cage.vertex_creases[0].vertex].dist(Vec3::new(-5.0, 0.0, 0.0)) < 1e-9);
        assert_eq!(form.cage.boundary_loops().unwrap().len(), 1);
        assert!(run(&mut app, "form.prototype.tool.apply", json!({})));
        let settings = &app.session.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap().settings;
        assert_eq!([settings.start, settings.end], [EndShape::Point, EndShape::Open]);
        // Pipe settings opens the panel on the Form's own shapes.
        start(&mut app, Mode::Pipe);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(pipe_panel::ends_for_test(&state), [EndShape::Point, EndShape::Open]);
        let given = params(&app, &state).unwrap();
        assert_eq!((&given["pipe"]["start"], &given["pipe"]["end"]), (&json!("point"), &json!("open")));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }
    /// The start dot follows the network's word on closure: a line's segment starts at the
    /// line's first point, a circle's closed loop has no start.
    #[test]
    fn pipe_start_dot_marks_an_open_segment_and_not_a_closed_loop() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let line = app.session.execute("sketch.create", &json!({"plane":"XY","name":"Rod"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.line", &json!({"points":[[0,0],[40,0]]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        let circle = app.session.execute("sketch.create", &json!({"plane":"XY","name":"Ring"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.circle.center", &json!({"center":[0,50],"radius":10})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();

        app.session.execute("form.pipe", &json!({"sketch":line,"diameter":4})).unwrap();
        let segments = &app.session.forms_prototype.as_ref().unwrap().pipe_segments;
        assert_eq!(segments.len(), 1);
        assert!(!segments[0].closed);
        let start = pipe_panel::start_dot_for_test(&app, 0).expect("an open segment has a start");
        assert!(start.dist(Vec3::ZERO) < 1e-9, "{start:?}");
        app.session.execute("form.prototype.close", &json!({})).unwrap();

        app.session.execute("form.pipe", &json!({"sketch":circle,"diameter":4})).unwrap();
        let segments = &app.session.forms_prototype.as_ref().unwrap().pipe_segments;
        assert_eq!(segments.len(), 1);
        assert!(segments[0].closed);
        assert_eq!(pipe_panel::start_dot_for_test(&app, 0), None);
    }
    #[test]
    fn extrude_ribbon_previews_a_sketch_profile_with_expression_fields_and_cancels_to_its_source() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
        let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap()["curves"].clone();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.extrude");
        assert!(app.dialog.is_none());
        assert!(matching(&app));
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.mode == Mode::Extrude);
        pipe_panel::set_extrude_distance_for_test(&mut state, "5 mm + 5 mm");
        let given = params(&app, &state).unwrap();
        // The sketch's one closed loop, the rectangle's four sides, is the profile.
        let curves = &given["extrude"]["curves"];
        assert_eq!(sorted_ids(curves), sorted_ids(&sides));
        // The typed distance and the defaults of the other fields: an angle field's 30 is degrees.
        let sketch = given["extrude"]["sketch"].as_u64().unwrap();
        let expected = json!({"sketch":sketch,"curves":curves,"distance":10.0,"symmetric":false,"segments":16,"layers":2,"corner_angle":30.0,
            "caps":true,"regenerate":false});
        assert_eq!(given, json!({"extrude":expected}));
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.pipe.as_ref().unwrap().generator.is_some());
        // 40 x 30 in sixteen segments is 5, 3, 5 and 3: two layers of 16 side faces and two caps of 5 by 3.
        assert_eq!(form.cage.faces.len(), 2 * 16 + 2 * 15);
        assert!(form.pipe_segments.is_empty());
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        pipe_panel::set_extrude_distance_for_test(&mut state, "0");
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.invalid_number"));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(!matching(&app));
    }
    #[test]
    fn extrude_settings_reopened_on_a_sculpted_form_keep_the_corner_angle_they_did_not_change() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        let sketch = app.session.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        // A script gives the corner angle more digits than the nine a typed angle is rounded to.
        app.session.execute("form.extrude", &json!({"sketch":sketch,"corner_angle":30.123456789123})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let moved = form.control_positions()[0] + Vec3::Z * -1.0;
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[moved.x,moved.y,moved.z]]})).unwrap();
        let sculpted = app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(!sculpted.pipe.as_ref().unwrap().follow_path);
        start(&mut app, Mode::Extrude);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let given = params(&app, &state).unwrap();
        assert_eq!(given["extrude"]["corner_angle"], 30.123456789123);
        // The sculpted cage takes the settings it already has, and keeps its shape.
        let mut scratch = app.session.scratch();
        scratch.forms_prototype = app.session.forms_prototype.clone();
        scratch.execute("form.prototype.tool.preview", &given).unwrap();
        assert_eq!(scratch.forms_prototype.as_ref().unwrap().definition(), sculpted);
        // A typed angle is degrees, rounded to nine places: 30 is 30, and 30.1234567894 is 30.123456789.
        for (typed, degrees) in [("30", 30.0), ("30.1234567894", 30.123456789), ("30.123456789123 deg", 30.123456789)] {
            pipe_panel::set_extrude_corner_angle_for_test(&mut state, typed);
            assert_eq!(params(&app, &state).unwrap()["extrude"]["corner_angle"], degrees, "{typed}");
        }
        // Typed back as it was shown, it is the Form's own angle again.
        pipe_panel::set_extrude_corner_angle_for_test(&mut state, "30.123456789123");
        assert_eq!(params(&app, &state).unwrap()["extrude"]["corner_angle"], 30.123456789123);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), sculpted);
    }
    /// The curve ids of a JSON list, sorted.
    fn sorted_ids(ids: &serde_json::Value) -> Vec<String> {
        let mut ids: Vec<String> = serde_json::from_value(ids.clone()).unwrap();
        ids.sort();
        ids
    }
    /// Previews `given` in the open tool and returns the Form it makes.
    fn preview(app: &mut SolveApp, given: serde_json::Value) -> Box<solidcraft_engine::forms_prototype::Form> {
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(app, revision, given, prepared);
        tick(app);
        app.session.forms_prototype.clone().unwrap()
    }
    #[test]
    fn extrude_takes_the_only_closed_loop_of_a_sketch_and_leaves_its_open_curves_out() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
        let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap()["curves"].clone();
        // Two lines beside the rectangle that close nothing.
        app.session.execute("sketch.line", &json!({"points":[[60,0],[80,0],[80,10]]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.extrude");
        let state = app.forms_prototype.tool_panel.take().unwrap();
        // One closed loop, taken without a choice: the loop row is not shown for it.
        let (loops, chosen) = pipe_panel::extrude_loops_for_test(&state);
        assert_eq!(loops.len(), 1);
        assert_eq!(chosen, 0);
        let given = params(&app, &state).unwrap();
        assert_eq!(sorted_ids(&given["extrude"]["curves"]), sorted_ids(&sides));
        app.forms_prototype.tool_panel = Some(state);
        // The 40 x 30 rectangle alone, as from a sketch that holds nothing else: in sixteen
        // segments 5, 3, 5 and 3, two layers of 16 side faces and two caps of 5 by 3.
        let form = preview(&mut app, given);
        assert_eq!(form.cage.faces.len(), 2 * 16 + 2 * 15);
        let solidcraft_engine::doc::forms::PipeSource::Sketch { curves, .. } = &form.pipe.as_ref().unwrap().source else { panic!("a sketch source") };
        assert_eq!(sorted_ids(&json!(curves)), sorted_ids(&sides));
        cancel(&mut app);
    }
    #[test]
    fn extrude_asks_for_one_loop_of_a_sketch_with_several_and_takes_only_that_loop() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane":"XY","name":"Shapes"})).unwrap();
        let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap()["curves"].clone();
        // The circles clear the rectangle, which ends at x = 40: one through its corner would
        // be cut there, and its outline would not be one of whole curves.
        app.session.execute("sketch.circle.center", &json!({"center":[60,0],"radius":10,"id":"outer"})).unwrap();
        app.session.execute("sketch.circle.center", &json!({"center":[60,0],"radius":4,"id":"inner"})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.extrude");
        assert!(matching(&app));
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // Three closed loops: the rectangle, and each circle on its own. None is chosen, and
        // the panel asks for one instead of previewing the whole sketch.
        let (loops, chosen) = pipe_panel::extrude_loops_for_test(&state);
        let mut found: Vec<Vec<String>> = loops.iter().map(|ids| sorted_ids(&json!(ids))).collect();
        found.sort();
        let mut expected = vec![sorted_ids(&sides), vec!["inner".to_owned()], vec!["outer".to_owned()]];
        expected.sort();
        assert_eq!(found, expected);
        assert_eq!(chosen, usize::MAX);
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.extrude.loop_required"));
        // The outer circle, chosen, is the profile and nothing else.
        let outer = loops.iter().position(|ids| ids == &["outer"]).unwrap();
        pipe_panel::choose_extrude_loop_for_test(&mut state, outer);
        let given = params(&app, &state).unwrap();
        assert_eq!(given["extrude"]["curves"], json!(["outer"]));
        app.forms_prototype.tool_panel = Some(state);
        let form = preview(&mut app, given);
        let solidcraft_engine::doc::forms::PipeSource::Sketch { curves, .. } = &form.pipe.as_ref().unwrap().source else { panic!("a sketch source") };
        assert_eq!(curves, &["outer"]);
        // Its cage rings the circle of radius 10 about (60, 0): a ring of 16 controls whose
        // cubic spline passes through points of the circle lies at 10 / ((4 + 2 cos 22.5°) / 6),
        // about 10.26, and the caps' controls lie inside it. Nothing reaches the rectangle or
        // stays as close as the inner circle's 4. Compared squared: 10.5² is 110.25.
        let squares: Vec<f64> = form.control_positions().iter().map(|p| (p.x - 60.0) * (p.x - 60.0) + p.y * p.y).collect();
        assert!(squares.iter().all(|r| *r < 110.25), "{squares:?}");
        assert!(squares.iter().any(|r| *r > 100.0), "{squares:?}");
        cancel(&mut app);
    }
    /// What Form Extrude's panel makes of a sketch Plate with a 40 x 30 rectangle and `draw`
    /// (command, parameters): the rectangle's sides, the loops offered as sorted curve ids, the
    /// one chosen, whether it asks for one, and what it sends.
    fn offered(draw: &[(&str, serde_json::Value)]) -> (Vec<String>, Vec<Vec<String>>, usize, bool, Result<serde_json::Value, String>) {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap();
        let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap()["curves"].clone();
        for (command, params) in draw {
            app.session.execute(command, params).unwrap();
        }
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.extrude");
        let state = app.forms_prototype.tool_panel.take().unwrap();
        let (loops, chosen) = pipe_panel::extrude_loops_for_test(&state);
        let asks = pipe_panel::extrude_asks_for_loop_for_test(&state);
        let given = params(&app, &state);
        (sorted_ids(&sides), loops.iter().map(|ids| sorted_ids(&json!(ids))).collect(), chosen, asks, given)
    }
    #[test]
    fn extrude_offers_only_loops_of_whole_curves() {
        // Two circles that overlap bound a lens and two crescents, each of pieces of both
        // circles: no loop of whole curves. The rectangle beside them is the only loop, and it
        // is taken without a question.
        let (sides, loops, chosen, asks, given) = offered(&[
            ("sketch.circle.center", json!({"center":[70,0],"radius":10,"id":"left"})),
            ("sketch.circle.center", json!({"center":[80,0],"radius":10,"id":"right"})),
        ]);
        assert_eq!(loops, vec![sides.clone()]);
        assert_eq!((chosen, asks), (0, false));
        assert_eq!(sorted_ids(&given.unwrap()["extrude"]["curves"]), sides);
        // The same circles inside the rectangle make its hole of pieces, and its outline stays
        // whole: the rectangle is still the one loop.
        let (sides, loops, chosen, asks, _) = offered(&[
            ("sketch.circle.center", json!({"center":[15,15],"radius":5,"id":"left"})),
            ("sketch.circle.center", json!({"center":[22,15],"radius":5,"id":"right"})),
        ]);
        assert_eq!(loops, vec![sides]);
        assert_eq!((chosen, asks), (0, false));
        // A spar line from side to side cuts the rectangle into two regions of pieces of its
        // sides: no loop is offered, and the whole sketch goes to the command, which says why.
        let (_, loops, _, asks, given) = offered(&[("sketch.line", json!({"points":[[20,0],[20,30]]}))]);
        assert!(loops.is_empty() && !asks, "{loops:?}");
        assert!(given.unwrap()["extrude"].get("curves").is_none());
        // A line that only meets the outline from inside leaves no region of its own: the
        // outline is still one loop of whole curves.
        let (sides, loops, chosen, asks, _) = offered(&[("sketch.line", json!({"points":[[20,0],[20,10]]}))]);
        assert_eq!(loops, vec![sides]);
        assert_eq!((chosen, asks), (0, false));
    }
    #[test]
    fn extrude_asks_again_for_the_loop_when_the_forms_curves_are_gone() {
        use solidcraft_engine::doc::forms::{Generator, Pipe, PipeSource};
        use solidcraft_feature_forms::pipe_network::PipeSettings;
        let mut app = SolveApp::new(Default::default(), Default::default());
        let sketch = app.session.execute("sketch.create", &json!({"plane":"XY","name":"Plate"})).unwrap()["sketch"].as_u64().unwrap();
        let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[40,30]})).unwrap()["curves"].clone();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        // The Form's profile names a curve the sketch no longer has.
        let gone = PipeSource::Sketch { sketch: sketch.into(), curves: vec!["gone".into()] };
        let generator = Some(Generator::Extrude(Default::default()));
        app.session.forms_prototype.as_mut().unwrap().pipe =
            Some(Box::new(Pipe { source: gone, settings: PipeSettings::default(), follow_path: true, generator }));
        start(&mut app, Mode::Extrude);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        // The sketch's one loop is not the Form's, so the loop row is shown to choose it again.
        let (loops, chosen) = pipe_panel::extrude_loops_for_test(&state);
        assert_eq!(loops.len(), 1);
        assert_eq!(chosen, usize::MAX);
        assert!(pipe_panel::extrude_asks_for_loop_for_test(&state));
        assert_eq!(params(&app, &state).unwrap()["extrude"]["curves"], json!(["gone"]));
        pipe_panel::choose_extrude_loop_for_test(&mut state, 0);
        assert_eq!(sorted_ids(&params(&app, &state).unwrap()["extrude"]["curves"]), sorted_ids(&sides));
        assert!(!pipe_panel::extrude_asks_for_loop_for_test(&state));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }
    /// A sketch Nose on the XZ plane, whose vertical is the world Z axis: the lines `a` and `b`
    /// from 10 mm beside the vertical out to 20 mm and then 20 mm up, and drawn after them the
    /// construction line `axis` up the vertical. Its feature id.
    fn revolve_sketch(app: &mut SolveApp) -> u64 {
        let sketch = app.session.execute("sketch.create", &json!({"plane":"XZ","name":"Nose"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.line", &json!({"points":[[10,0],[20,0],[20,20]],"ids":["a","b"]})).unwrap();
        app.session.execute("sketch.line", &json!({"points":[[0,0],[0,30]],"ids":["axis"],"construction":true})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        sketch
    }
    #[test]
    fn revolve_ribbon_offers_the_lines_of_the_sketch_as_axes_and_previews_the_turn_with_expression_fields() {
        use solidcraft_engine::doc::forms::Generator;
        let mut app = SolveApp::new(Default::default(), Default::default());
        let sketch = revolve_sketch(&mut app);
        app.start("form.revolve");
        assert!(app.dialog.is_none());
        assert!(matching(&app));
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.mode == Mode::Revolve);
        // The construction line comes first and is the axis. The profile's own lines and the
        // world axes follow.
        let (axes, chosen) = pipe_panel::revolve_axes_for_test(&state);
        assert_eq!(axes, ["axis", "a", "b", "X", "Y", "Z"]);
        assert_eq!(chosen, 0);
        // The whole sketch is the profile, with the defaults of the fields: an angle field's 360 is degrees.
        let given = params(&app, &state).unwrap();
        let expected = json!({"sketch":sketch,"angle":360.0,"symmetric":false,"segments":16,"around":16,"corner_angle":30.0,"caps":true,
            "regenerate":false,"axis":{"curve":"axis"}});
        assert_eq!(given, json!({"revolve":expected}));
        app.forms_prototype.tool_panel = Some(state);
        // Sixteen segments along the two lines are 17 controls, turned to sixteen rings.
        let form = preview(&mut app, given);
        assert!(matches!(form.pipe.as_ref().unwrap().generator, Some(Generator::Revolve(_))));
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (16 * 17, 16 * 16));
        assert!(form.pipe_segments.is_empty());
        // Typed expressions, and the world Z axis in place of the line that lies on it.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        pipe_panel::set_revolve_field_for_test(&mut state, "angle", "45 deg + 45 deg");
        pipe_panel::set_revolve_field_for_test(&mut state, "around", "2 * 2");
        pipe_panel::choose_revolve_axis_for_test(&mut state, 5);
        let given = params(&app, &state).unwrap();
        assert_eq!(given["revolve"]["angle"], 90.0);
        assert_eq!(given["revolve"]["around"], 4);
        assert_eq!(given["revolve"]["axis"], "Z");
        app.forms_prototype.tool_panel = Some(state);
        // A quarter of a turn in four segments is five rows of the 17 controls.
        let form = preview(&mut app, given);
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (5 * 17, 4 * 16));
        // A value out of the range of its field is refused before it is sent.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for (field, wrong, right) in
            [("angle", "0", "90"), ("angle", "400", "90"), ("around", "0", "4"), ("segments", "257", "16"), ("corner_angle", "0", "30")]
        {
            pipe_panel::set_revolve_field_for_test(&mut state, field, wrong);
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.invalid_number"), "{field} {wrong}");
            pipe_panel::set_revolve_field_for_test(&mut state, field, right);
            assert!(params(&app, &state).is_ok(), "{field} {right}");
        }
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(!matching(&app));
    }
    #[test]
    fn sweep_ribbon_offers_the_other_sketches_as_paths_and_previews_the_sweep_with_expression_fields() {
        use solidcraft_engine::doc::forms::Generator;
        let mut app = SolveApp::new(Default::default(), Default::default());
        // The square of side 10 about the origin of the XY plane. With no other sketch there is
        // no path to offer, and nothing opens.
        let section = app.session.execute("sketch.create", &json!({"plane":"XY","name":"Section"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.rectangle.two_point", &json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.sweep");
        assert!(app.session.forms_prototype.is_none() && app.forms_prototype.tool_panel.is_none());
        // With a Form open the ribbon goes straight to the panel, which finds no path either.
        app.session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        app.start("form.sweep");
        assert!(app.forms_prototype.tool_panel.is_none());
        let required = tr!(app, "forms.sweep.path_required").to_owned();
        assert_eq!(app.status.as_ref().map(|(text, _, error)| (text.clone(), *error)), Some((required, true)));
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        // On the XZ plane, whose vertical runs down the Z axis, the path from the origin 40 mm up
        // and 30 mm along X. It is the only other sketch, and is taken at once.
        let path = app.session.execute("sketch.create", &json!({"plane":"XZ","name":"Path"})).unwrap()["sketch"].as_u64().unwrap();
        app.session.execute("sketch.line", &json!({"points":[[0,0],[0,-40],[30,-40]],"ids":["up","on"]})).unwrap();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.start("form.sweep");
        assert!(app.dialog.is_none());
        assert!(matching(&app));
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.mode == Mode::Sweep);
        assert_eq!(pipe_panel::sweep_paths_for_test(&state), (vec!["Path".to_owned()], 0));
        let given = params(&app, &state).unwrap();
        let expected = json!({"sketch":section,"segments":16,"along":16,"corner_angle":30.0,"twist":0.0,"scale":1.0,"caps":true,
            "regenerate":false,"path_sketch":path});
        assert_eq!(given, json!({"sweep":expected}));
        app.forms_prototype.tool_panel = Some(state);
        // Typed expressions: four segments around the square, seven along the path, a quarter
        // turn of twist and half the size at the end. Eight rings of four, and a quad at each end.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        pipe_panel::set_sweep_field_for_test(&mut state, "segments", "2 * 2");
        pipe_panel::set_sweep_field_for_test(&mut state, "along", "14 / 2");
        pipe_panel::set_sweep_field_for_test(&mut state, "twist", "45 deg + 45 deg");
        pipe_panel::set_sweep_field_for_test(&mut state, "scale", "1 / 2");
        let given = params(&app, &state).unwrap();
        assert_eq!((&given["sweep"]["segments"], &given["sweep"]["along"]), (&json!(4), &json!(7)));
        assert_eq!((&given["sweep"]["twist"], &given["sweep"]["scale"]), (&json!(90.0), &json!(0.5)));
        app.forms_prototype.tool_panel = Some(state);
        let form = preview(&mut app, given);
        assert!(matches!(form.pipe.as_ref().unwrap().generator, Some(Generator::Sweep(_))));
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (8 * 4, 7 * 4 + 2));
        assert!(form.pipe_segments.is_empty());
        // A value out of the range of its field is refused before it is sent, and so is no path.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for (field, wrong, right) in [
            ("along", "0", "7"),
            ("segments", "257", "4"),
            ("twist", "1441", "90"),
            ("scale", "0", "0.5"),
            ("scale", "101", "0.5"),
            ("corner_angle", "0", "30"),
        ] {
            pipe_panel::set_sweep_field_for_test(&mut state, field, wrong);
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.invalid_number"), "{field} {wrong}");
            pipe_panel::set_sweep_field_for_test(&mut state, field, right);
            assert!(params(&app, &state).is_ok(), "{field} {right}");
        }
        pipe_panel::choose_sweep_path_for_test(&mut state, 1);
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.sweep.path_required"));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert!(!matching(&app));
        // Reopened on a sweep, the panel chooses the Form's path, and while it stays chosen the
        // command keeps the path with the curves it was given: here the first leg alone.
        app.session.execute("form.sweep", &json!({"sketch":section,"path_sketch":path,"path_curves":["up"],"segments":4,"along":4})).unwrap();
        start(&mut app, Mode::Sweep);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(pipe_panel::sweep_paths_for_test(&state), (vec!["Path".to_owned()], 0));
        let given = params(&app, &state).unwrap();
        assert!(given["sweep"].get("path_sketch").is_none(), "{given}");
        app.forms_prototype.tool_panel = Some(state);
        let form = preview(&mut app, given);
        let Some(Generator::Sweep(sweep)) = &form.pipe.as_ref().unwrap().generator else { panic!("a sweep") };
        assert_eq!(serde_json::to_value(&sweep.path).unwrap(), json!({"kind":"sketch","sketch":path,"curves":["up"]}));
        cancel(&mut app);
    }
    #[test]
    fn revolve_ribbon_takes_the_first_world_axis_in_the_plane_of_a_sketch_without_lines() {
        // A circle alone offers only the world axes. On the XY plane it takes X, which lies in
        // that plane where Z does not; on the YZ plane, Y.
        for (plane, chosen) in [("XY", 0), ("YZ", 1)] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session.execute("sketch.create", &json!({"plane":plane,"name":"Tube"})).unwrap();
            app.session.execute("sketch.circle.center", &json!({"center":[15,0],"radius":5})).unwrap();
            app.session.execute("sketch.finish", &json!({})).unwrap();
            app.start("form.revolve");
            let state = app.forms_prototype.tool_panel.take().unwrap();
            assert_eq!(pipe_panel::revolve_axes_for_test(&state), (vec!["X".to_owned(), "Y".into(), "Z".into()], chosen), "{plane}");
            assert_eq!(params(&app, &state).unwrap()["revolve"]["axis"], ["X", "Y"][chosen], "{plane}");
            app.forms_prototype.tool_panel = Some(state);
            cancel(&mut app);
        }
    }
    #[test]
    fn revolve_settings_reopened_choose_the_axis_of_the_form_or_keep_one_the_panel_does_not_offer() {
        use solidcraft_engine::doc::AxisRef;
        use solidcraft_engine::doc::forms::Generator;
        let axis_of = |app: &SolveApp| {
            let pipe = app.session.forms_prototype.as_ref().unwrap().pipe.as_ref().unwrap();
            let Some(Generator::Revolve(revolve)) = &pipe.generator else { panic!("a revolve") };
            revolve.axis.clone()
        };
        // What the reopened panel chooses for the axis that the command `named`, given the
        // profile's sketch, and what it sends.
        let reopened = |named: &dyn Fn(u64) -> serde_json::Value| {
            let mut app = SolveApp::new(Default::default(), Default::default());
            let sketch = revolve_sketch(&mut app);
            let request = json!({"sketch":sketch,"angle":123.456789123456,"axis":named(sketch)});
            app.session.execute("form.revolve", &request).unwrap();
            start(&mut app, Mode::Revolve);
            let state = app.forms_prototype.tool_panel.take().unwrap();
            let (_, chosen) = pipe_panel::revolve_axes_for_test(&state);
            let given = params(&app, &state).unwrap();
            (app, state, chosen, given)
        };
        // A line of the sketch, named with its sketch or without, and a world axis are chosen in
        // the list. While the Form's axis stays chosen none is sent and the command keeps the
        // Form's, as it was named. A script gives the angle more digits than the nine a typed
        // angle is rounded to, and the field left alone keeps them.
        let own_line = |_: u64| json!("axis");
        let line_of_sketch = |sketch: u64| json!({"sketch":sketch,"curve":"axis"});
        let world = |_: u64| json!("Z");
        let cases: [(&str, &dyn Fn(u64) -> serde_json::Value, usize); 3] =
            [("own line", &own_line, 0), ("line of sketch", &line_of_sketch, 0), ("Z", &world, 5)];
        for (named, axis, at) in cases {
            let (mut app, mut state, chosen, given) = reopened(axis);
            assert_eq!(chosen, at, "{named}");
            assert!(given["revolve"].get("axis").is_none(), "{named}: {given}");
            assert_eq!(given["revolve"]["angle"], 123.456789123456);
            let kept = axis_of(&app);
            let saved = serde_json::to_value(&kept).unwrap();
            match named {
                "own line" => assert_eq!(saved, json!({"type":"sketch_line","curve":"axis"})),
                "line of sketch" => assert_eq!(saved, json!({"type":"sketch_line","curve":"axis","sketch":given["revolve"]["sketch"]})),
                _ => assert_eq!(saved, json!({"type":"world","axis":"Z"})),
            }
            // Another axis of the list is sent, and so is the Form's own once it is chosen again.
            pipe_panel::choose_revolve_axis_for_test(&mut state, 1);
            assert_eq!(params(&app, &state).unwrap()["revolve"]["axis"], json!({"curve":"a"}), "{named}");
            pipe_panel::choose_revolve_axis_for_test(&mut state, at);
            let given = params(&app, &state).unwrap();
            assert!(given["revolve"].get("axis").is_none(), "{named}: {given}");
            app.forms_prototype.tool_panel = Some(state);
            preview(&mut app, given);
            assert_eq!(axis_of(&app), kept, "{named}");
            cancel(&mut app);
        }
        // A line beside the origin is none of the list: nothing is chosen, no axis is sent and
        // the command keeps the Form's.
        let (mut app, state, chosen, given) = reopened(&|_| json!({"origin":[0,0,5],"dir":[0,0,1]}));
        let kept = AxisRef::Line { origin: solidcraft_engine::doc::point_expr(Vec3::new(0.0, 0.0, 5.0)), dir: solidcraft_engine::doc::Dir(Vec3::Z) };
        assert_eq!(axis_of(&app), kept);
        assert_eq!(chosen, usize::MAX);
        assert!(given["revolve"].get("axis").is_none(), "{given}");
        app.forms_prototype.tool_panel = Some(state);
        preview(&mut app, given);
        assert_eq!(axis_of(&app), kept);
        cancel(&mut app);
        // Sculpted, the Form takes the settings it already has from the reopened panel, with the
        // axis it keeps, and keeps its shape.
        let form = app.session.forms_prototype.as_ref().unwrap();
        let moved = form.control_positions()[0] + Vec3::Z * -1.0;
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[moved.x,moved.y,moved.z]]})).unwrap();
        let sculpted = app.session.forms_prototype.as_ref().unwrap().definition();
        assert!(!sculpted.pipe.as_ref().unwrap().follow_path);
        start(&mut app, Mode::Revolve);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        let given = params(&app, &state).unwrap();
        let mut scratch = app.session.scratch();
        scratch.forms_prototype = app.session.forms_prototype.clone();
        scratch.execute("form.prototype.tool.preview", &given).unwrap();
        assert_eq!(scratch.forms_prototype.as_ref().unwrap().definition(), sculpted);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), sculpted);
    }
    #[test]
    fn loft_rows_take_a_sketch_for_each_section_and_keep_the_sections_of_a_reopened_form() {
        use solidcraft_engine::doc::forms::Generator;
        let mut app = SolveApp::new(Default::default(), Default::default());
        let mut square = |name: &str, offset: f64, half: f64| {
            let sketch =
                app.session.execute("sketch.create", &json!({"plane":"XY","offset":offset,"name":name})).unwrap()["sketch"].as_u64().unwrap();
            app.session.execute("sketch.rectangle.two_point", &json!({"p0":[-half,-half],"p1":[half,half]})).unwrap();
            app.session.execute("sketch.finish", &json!({})).unwrap();
            sketch
        };
        let (base, middle, top) = (square("Base", 0.0, 20.0), square("Middle", 10.0, 15.0), square("Top", 30.0, 10.0));
        app.start("form.loft");
        assert!(app.dialog.is_none());
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.mode == Mode::Loft);
        // A new loft offers the first two sketches, each whole, with the defaults of the fields.
        assert_eq!(pipe_panel::loft_rows_for_test(&state), [Some(base), Some(middle)]);
        let given = params(&app, &state).unwrap();
        let expected = json!({"segments":16,"layers":16,"corner_angle":30.0,"caps":true,"regenerate":false,
            "sections":[{"sketch":base},{"sketch":middle}]});
        assert_eq!(given, json!({"loft":expected}));
        // Three sections, eight around and four along, typed as expressions.
        pipe_panel::set_loft_rows_for_test(&mut state, &[base, middle, top]);
        pipe_panel::set_loft_field_for_test(&mut state, "segments", "2 * 4");
        pipe_panel::set_loft_field_for_test(&mut state, "layers", "4");
        let given = params(&app, &state).unwrap();
        assert_eq!(given["loft"]["sections"], json!([{"sketch":base},{"sketch":middle},{"sketch":top}]));
        assert_eq!((&given["loft"]["segments"], &given["loft"]["layers"]), (&json!(8), &json!(4)));
        app.forms_prototype.tool_panel = Some(state);
        // Five rings of 8 and a cap of 2 by 2 quads with one control inside at each end.
        let form = preview(&mut app, given);
        assert!(matches!(form.pipe.as_ref().unwrap().generator, Some(Generator::Loft(_))));
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (5 * 8 + 2, 4 * 8 + 2 * 4));
        // A value out of the range of its field, and a row without a sketch, are refused before
        // they are sent.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        for (field, wrong, right) in [("segments", "2", "8"), ("layers", "0", "4"), ("layers", "65", "4"), ("corner_angle", "0", "30")] {
            pipe_panel::set_loft_field_for_test(&mut state, field, wrong);
            assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.prototype.invalid_number"), "{field} {wrong}");
            pipe_panel::set_loft_field_for_test(&mut state, field, right);
            assert!(params(&app, &state).is_ok(), "{field} {right}");
        }
        pipe_panel::set_loft_rows_for_test(&mut state, &[base]);
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.loft.sections_required"));
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);

        // Reopened, the rows read the Form's sections, and while they do none are sent: the
        // command keeps the Form's as they are saved.
        app.session.execute("form.loft", &json!({"sections":[{"sketch":base},{"sketch":top}],"layers":3})).unwrap();
        start(&mut app, Mode::Loft);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(pipe_panel::loft_rows_for_test(&state), [Some(base), Some(top)]);
        let given = params(&app, &state).unwrap();
        assert!(given["loft"].get("sections").is_none(), "{given}");
        assert_eq!(given["loft"]["layers"], 3);
        pipe_panel::set_loft_rows_for_test(&mut state, &[base, middle, top]);
        assert_eq!(params(&app, &state).unwrap()["loft"]["sections"].as_array().unwrap().len(), 3);
        app.forms_prototype.tool_panel = Some(state);
        cancel(&mut app);
    }
    /// A 20 mm cube "Support" from (-10, -10, 0) to (10, 10, 20), and the edges of its mesh
    /// around its bottom and around its top, found by where they lie.
    fn loft_cube(app: &mut SolveApp) -> (Vec<usize>, Vec<usize>) {
        let request = json!({"corner":[-10,-10,0],"length":20,"width":20,"height":20,"body_name":"Support","operation":"new"});
        app.session.execute("solid.box", &request).unwrap();
        let mesh = app.session.model.state().body("Support").unwrap().mesh();
        let at = |z: f64| -> Vec<usize> {
            mesh.edges.iter().enumerate().filter(|(_, e)| e.iter().all(|p| (p.z - z).abs() < 1e-9)).map(|(i, _)| i).collect()
        };
        let (bottom, top) = (at(0.0), at(20.0));
        assert_eq!((bottom.len(), top.len()), (4, 4));
        (bottom, top)
    }
    #[test]
    fn loft_rows_offer_the_bodies_without_sketches_and_take_the_edges_picked_for_each_row() {
        use solidcraft_engine::doc::forms::{Generator, PipeSource};
        let mut app = SolveApp::new(Default::default(), Default::default());
        let (bottom, top) = loft_cube(&mut app);
        app.start("form.loft");
        assert!(app.dialog.is_none());
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert!(state.mode == Mode::Loft);
        // Without sketches both rows are CAD edges of the one body, with none picked yet.
        assert_eq!(pipe_panel::loft_rows_for_test(&state), [None, None]);
        let support = Some(("Support".to_owned(), Vec::new()));
        assert_eq!(pipe_panel::loft_bodies_for_test(&state), [support.clone(), support]);
        assert!(pipe_panel::cad(&state), "the view takes edges for the first row");
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.loft.sections_required"));
        // The bottom edges clicked for the first row, the top ones for the second: each row keeps
        // its own, and the view outlines those of the row being picked.
        pipe_panel::begin_loft_pick_for_test(&mut state, 0);
        for &edge in &bottom {
            pick_support(&mut state, 0, 0, Some(edge));
        }
        pipe_panel::begin_loft_pick_for_test(&mut state, 1);
        assert!(state.support_edges.is_empty(), "the second row has no edges yet");
        for &edge in &top {
            pick_support(&mut state, 0, 0, Some(edge));
        }
        assert!(top.iter().all(|&edge| pipe_panel::highlight(&state, edge)));
        assert!(!pipe_panel::highlight(&state, bottom[0]));
        let rows = pipe_panel::loft_bodies_for_test(&state);
        assert_eq!(rows, [Some(("Support".to_owned(), bottom.clone())), Some(("Support".to_owned(), top.clone()))]);
        // A second click takes an edge away again.
        pick_support(&mut state, 0, 0, Some(top[0]));
        assert_eq!(pipe_panel::loft_bodies_for_test(&state)[1].as_ref().unwrap().1, top[1..]);
        pick_support(&mut state, 0, 0, Some(top[0]));
        let given = params(&app, &state).unwrap();
        let expected = json!([{"body":"Support","edges":bottom},{"body":"Support","edges":top}]);
        assert_eq!(given["loft"]["sections"], expected);
        app.forms_prototype.tool_panel = Some(state);
        // The engine takes them: a loft of two squares 20 mm apart, of 17 rings of 16 controls
        // and a closed end of 3 by 3 controls inside at each end, as two sketch squares make.
        let form = preview(&mut app, given);
        assert!(app.forms_prototype.tool_panel.as_ref().unwrap().error.is_none());
        let pipe = form.pipe.as_ref().unwrap();
        assert!(matches!(&pipe.source, PipeSource::Edges { body, edges } if body.as_ref() == "Support" && edges.len() == 4));
        let Some(Generator::Loft(loft)) = &pipe.generator else { panic!("a loft") };
        assert!(matches!(&loft.sections[..], [PipeSource::Edges { edges, .. }] if edges.len() == 4));
        assert_eq!((form.cage.points.len(), form.cage.faces.len()), (17 * 16 + 2 * 9, 16 * 16 + 2 * 16));
        cancel(&mut app);
    }
    #[test]
    fn loft_rows_keep_every_other_saved_section_when_one_row_changes_or_a_row_comes_and_goes() {
        use solidcraft_engine::doc::forms::{Generator, PipeSource};
        let mut app = SolveApp::new(Default::default(), Default::default());
        let (bottom, _) = loft_cube(&mut app);
        let mut square = |name: &str, offset: f64, half: f64, extra: bool| {
            let sketch =
                app.session.execute("sketch.create", &json!({"plane":"XY","offset":offset,"name":name})).unwrap()["sketch"].as_u64().unwrap();
            let sides = app.session.execute("sketch.rectangle.two_point", &json!({"p0":[-half,-half],"p1":[half,half]})).unwrap()["curves"].clone();
            if extra {
                app.session.execute("sketch.line", &json!({"points":[[20,20],[30,20]]})).unwrap();
            }
            app.session.execute("sketch.finish", &json!({})).unwrap();
            (sketch, sides)
        };
        // "Top" holds a line beside its square, which its section leaves out by naming the sides.
        let (top, sides) = square("Top", 30.0, 8.0, true);
        let (higher, _) = square("Higher", 45.0, 6.0, false);
        let (other, _) = square("Other", 50.0, 4.0, false);
        let sections = json!([{"body":"Support","edges":bottom},{"sketch":top,"curves":sides},{"sketch":higher}]);
        app.session.execute("form.loft", &json!({"sections":sections})).unwrap();
        let saved = app.session.forms_prototype.as_ref().unwrap().definition();
        let sources =
            |form: &solidcraft_engine::forms_prototype::Form| -> Vec<PipeSource> { form.pipe.as_ref().unwrap().sources().cloned().collect() };
        let saved_sources: Vec<PipeSource> = saved.pipe.as_ref().unwrap().sources().cloned().collect();
        assert!(matches!(saved_sources[0], PipeSource::Edges { .. }));

        // Reopened, the rows read the CAD edges, the chosen curves and the sketch, and send none.
        start(&mut app, Mode::Loft);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(pipe_panel::loft_rows_for_test(&state), [None, Some(top), Some(higher)]);
        assert_eq!(pipe_panel::loft_bodies_for_test(&state), [Some(("Support".to_owned(), bottom.clone())), None, None]);
        let given = params(&app, &state).unwrap();
        assert!(given["loft"].get("sections").is_none(), "{given}");
        // Add section, then Remove last: the rows are the Form's again and still send none.
        pipe_panel::add_or_remove_loft_section_for_test(&mut state, true);
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.loft.sections_required"));
        pipe_panel::add_or_remove_loft_section_for_test(&mut state, false);
        let given = params(&app, &state).unwrap();
        assert!(given["loft"].get("sections").is_none(), "{given}");
        app.forms_prototype.tool_panel = Some(state);
        let form = preview(&mut app, given);
        assert_eq!(sources(&form), saved_sources);
        // Only the last row changes: the CAD edges and the chosen curves of the others are sent
        // as they are saved.
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        pipe_panel::choose_loft_sketch_for_test(&mut state, 2, other);
        let given = params(&app, &state).unwrap();
        let expected = json!([{"body":"Support","edges":bottom},{"sketch":top,"curves":sides},{"sketch":other}]);
        assert_eq!(given["loft"]["sections"], expected);
        // The same after a row came and went.
        pipe_panel::add_or_remove_loft_section_for_test(&mut state, true);
        pipe_panel::add_or_remove_loft_section_for_test(&mut state, false);
        assert_eq!(params(&app, &state).unwrap()["loft"]["sections"], expected);
        app.forms_prototype.tool_panel = Some(state);
        let form = preview(&mut app, given);
        assert!(app.forms_prototype.tool_panel.as_ref().unwrap().error.is_none());
        let made = sources(&form);
        assert_eq!(made[..2], saved_sources[..2]);
        assert!(matches!(&made[2], PipeSource::Sketch { sketch, .. } if sketch.0 == other));
        assert!(matches!(form.pipe.as_ref().unwrap().generator, Some(Generator::Loft(_))));
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), saved);
    }
    #[test]
    fn pipe_panel_requires_reselection_for_missing_saved_sketches_and_edges() {
        use solidcraft_engine::doc::forms::{NamedEdge, Pipe, PipeSource};
        use solidcraft_feature_forms::pipe_network::PipeSettings;

        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Support"})).unwrap();
        app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        app.run("sketch.line", json!({"points":[[0,0],[20,0]]})).unwrap();
        app.finish_sketch();
        app.run("form.prototype.create", json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();

        let missing_sketch = PipeSource::Sketch { sketch: u64::MAX.into(), curves: vec!["missing".into()] };
        app.session.forms_prototype.as_mut().unwrap().pipe =
            Some(Box::new(Pipe { source: missing_sketch, settings: PipeSettings::default(), follow_path: true, generator: None }));
        start(&mut app, Mode::Pipe);
        let source_required = tr!(app, "forms.prototype.pipe_source_required").to_owned();
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap_err(), source_required);
        cancel(&mut app);

        let model = app.session.model.state();
        let PipeSource::Edges { body, mut edges } = PipeSource::from_edges(model.body("Support").unwrap(), &[0]).unwrap() else {
            panic!("expected a CAD edge source");
        };
        edges.push(NamedEdge { name: "missing edge".into(), pick: Vec3::new(1000.0, 1000.0, 1000.0) });
        let missing_edge = PipeSource::Edges { body, edges };
        app.session.forms_prototype.as_mut().unwrap().pipe =
            Some(Box::new(Pipe { source: missing_edge.clone(), settings: PipeSettings::default(), follow_path: true, generator: None }));
        start(&mut app, Mode::Pipe);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap_err(), source_required);
        cancel(&mut app);

        app.session.forms_prototype.as_mut().unwrap().pipe =
            Some(Box::new(Pipe { source: missing_edge, settings: PipeSettings::default(), follow_path: false, generator: None }));
        start(&mut app, Mode::Pipe);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let values = params(&app, &state).unwrap();
        assert!(values["pipe"].get("body").is_none(), "a sculpted cage can keep its original association");
        pipe_panel::set_regenerate_for_test(&mut state);
        assert_eq!(params(&app, &state).unwrap_err(), source_required);
    }
    #[test]
    fn matching_preview_keeps_context_identity_while_drawing_and_cancels_the_association() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session
            .execute("solid.box", &json!({"length":4,"width":6,"height":8,"corner":[-2,-3,0],"body_name":"Support","operation":"new"}))
            .unwrap();
        let body = app.session.model.state().bodies[0].clone();
        let top = (0..body.body.face_count()).find(|&i| body.body.planar_face(i).is_some_and(|p| p.normal().dot(Vec3::Z) > 0.99)).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[2,2,2],"levels":2})).unwrap();
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        start(&mut app, Mode::Match);
        assert!(matching(&app));
        let key = context::key(&app);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(context::key(&app), key, "drawing the tool must not invalidate its context preview");
        state.support_face = top;
        state.match_order = 1;
        state.match_tolerances[1] = "0.1 deg".into();
        let given = params(&app, &state).unwrap();
        assert!((given["matching"]["tangent_deg"].as_f64().unwrap() - 0.1).abs() < 1e-12);
        app.forms_prototype.tool_panel = Some(state);
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(form.matching.is_some());
        assert!(form.match_report.as_ref().unwrap().position_mm <= 0.001);
        // A bevel adds points, which a matched opening does not take.
        assert_eq!(unavailable(&app, Mode::Bevel), Some("forms.symmetry.detach_match"));
        assert_eq!(app.session.doc.features.len(), 1);
        cancel(&mut app);
        assert!(!matching(&app));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }
    fn inject(app: &mut SolveApp, revision: u64, given: serde_json::Value, result: solidcraft_engine::ComputedCommands) {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(result)).unwrap();
        let state = app.forms_prototype.tool_panel.as_mut().unwrap();
        state.desired = Some(given.clone());
        state.pending = Some(Pending { revision, params: given, done: rx });
    }
    #[test]
    fn prepared_preview_changes_only_the_form_and_cancel_restores_it() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","levels":1})).unwrap();
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        start(&mut app, Mode::Thicken);
        let given = json!({"topology":{"tool":"thicken","distance":2.0}});
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        let f = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points.len(), original.cage.points.len() * 2);
        assert_eq!(f.inspect()["undo"], 1);
        assert!(app.session.doc.features.is_empty());
        assert!(app.session.undo.is_empty());
        cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
        assert!(!active(&app));
    }
    #[test]
    fn make_symmetric_panel_requests_each_plane_kind_and_applies_one_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let corner = f.cage.points.iter().position(|p| p.x > 1.0).unwrap();
        let p = f.cage.points[corner];
        app.run("form.prototype.set_vertices", json!({"vertices":[corner],"positions":[[p.x + 4.0,p.y,p.z]]})).unwrap();
        start(&mut app, Mode::MakeSymmetric);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap(), json!({"make_symmetric":{"axis":0,"keep":"positive"}}));
        let inputs = state.mirror.as_mut().unwrap();
        inputs.plane = 3;
        inputs.keep = 1;
        assert_eq!(params(&app, &state).unwrap(), json!({"make_symmetric":{"plane":"YZ","keep":"negative"}}));
        let inputs = state.mirror.as_mut().unwrap();
        inputs.plane = 4;
        assert!(params(&app, &state).is_err());
        let inputs = state.mirror.as_mut().unwrap();
        inputs.face = Some(("Body1".into(), 2, Vec3::new(1.0, 2.0, 3.0)));
        inputs.keep = 2;
        assert_eq!(
            params(&app, &state).unwrap(),
            json!({"make_symmetric":{"plane":{"face":[1.0,2.0,3.0],"body":"Body1","index":2},"keep":"average"}})
        );
        let inputs = state.mirror.as_mut().unwrap();
        inputs.plane = 0;
        inputs.keep = 1;
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        compute_sync(&mut app, &mut state, given);
        assert!(can_apply(&state));
        assert!(app.run("form.prototype.tool.apply", json!({})).is_ok());
        let f = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[corner].x, p.x);
        assert_eq!(f.symmetry.as_ref().map(|s| s.axis), Some(0));
        assert_eq!(f.inspect()["undo"], 2);
        let mut refined = SolveApp::new(Default::default(), Default::default());
        refined.run("form.prototype.create", json!({"levels":1})).unwrap();
        refined.run("form.prototype.refine", json!({"faces":[0],"counts":[2,1]})).unwrap();
        assert_eq!(unavailable(&refined, Mode::MakeSymmetric), Some("forms.symmetry.unrefined_required"));
    }
    #[test]
    fn make_circular_panel_requests_the_axis_count_and_kept_sector_and_applies_one_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"tube","dimensions":[40,40,30],"radii":[20,12],"segments":[2,1,1],"levels":0})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let point = f.cage.points.iter().position(|p| p.x > 15.0 && p.y.abs() < 1e-9).unwrap();
        let pulled = f.cage.points.iter().position(|p| p.y > 15.0 && p.x.abs() < 1e-9).unwrap();
        let (kept, p) = (f.cage.points[point], f.cage.points[pulled]);
        app.run("form.prototype.set_vertices", json!({"vertices":[pulled],"positions":[[p.x,p.y + 5.0,p.z]]})).unwrap();
        start(&mut app, Mode::MakeCircular);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap(), json!({"make_circular":{"axis":2,"sectors":4,"keep":"average"}}));
        let inputs = state.circular.as_mut().unwrap();
        inputs.keep = 1;
        // Nothing was selected when the tool opened, so no sector can be kept.
        assert!(params(&app, &state).is_err());
        let inputs = state.circular.as_mut().unwrap();
        inputs.point = Some(point);
        inputs.sectors = "8".into();
        assert_eq!(params(&app, &state).unwrap(), json!({"make_circular":{"axis":2,"sectors":8,"keep":"sector","sector_point":point}}));
        for sectors in ["1", "65", "2.5"] {
            state.circular.as_mut().unwrap().sectors = sectors.into();
            assert!(params(&app, &state).is_err(), "{sectors}");
        }
        let inputs = state.circular.as_mut().unwrap();
        inputs.sectors = "8".into();
        inputs.axis = 3;
        assert!(params(&app, &state).is_err());
        state.circular.as_mut().unwrap().axis = 2;
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        compute_sync(&mut app, &mut state, given);
        assert!(can_apply(&state));
        assert!(app.run("form.prototype.tool.apply", json!({})).is_ok());
        let f = app.session.forms_prototype.as_ref().unwrap();
        assert_eq!(f.cage.points[point], kept);
        assert!(f.cage.points[pulled].dist(p) < 1e-9);
        assert_eq!(f.symmetry.as_ref().and_then(|s| s.circular).map(|c| c.sectors), Some(8));
        assert_eq!(f.inspect()["undo"], 2);
        let mut refined = SolveApp::new(Default::default(), Default::default());
        refined.run("form.prototype.create", json!({"levels":1})).unwrap();
        refined.run("form.prototype.refine", json!({"faces":[0],"counts":[2,1]})).unwrap();
        assert_eq!(unavailable(&refined, Mode::MakeCircular), Some("forms.symmetry.unrefined_required"));
    }
    /// Keep Sector takes the one selected point. The cap face of a sphere names its pole with its
    /// other corners, and the pole, the lowest of them, has no sector; two points name two sectors.
    #[test]
    fn the_circular_panel_keeps_the_sector_of_one_selected_point_only() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"sphere","dimensions":[40,40,40],"segments":[1,1,1],"levels":0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let pole = form.cage.points.iter().position(|p| p.x == 0.0 && p.y == 0.0 && p.z > 0.0).unwrap();
        let cap = form.logical.faces.iter().position(|face| face.contains(&pole)).unwrap();
        let corners = form.logical.faces[cap].clone();
        let at = corners.iter().position(|&v| v == pole).unwrap();
        let (beside, next) = (corners[(at + 1) % corners.len()], corners[(at + corners.len() - 1) % corners.len()]);
        assert!(pole < beside && pole < next && beside != next);
        let mut opened = |elements: &[Element]| {
            app.forms_prototype.elements = elements.iter().copied().collect();
            selection::sync(&mut app);
            (app.forms_prototype.selected.len(), circular_panel::Inputs::new(&app).point)
        };
        assert_eq!(opened(&[Element::Vertex(beside)]), (1, Some(beside)));
        assert_eq!(opened(&[Element::Vertex(beside), Element::Face(cap)]), (corners.len(), Some(beside)));
        assert_eq!(opened(&[Element::Vertex(beside), Element::Vertex(next)]), (2, None));
        assert_eq!(opened(&[Element::Edge([pole, beside])]), (2, None));
        assert_eq!(opened(&[]), (0, None));
        assert_eq!(opened(&[Element::Face(cap)]), (corners.len(), None));
        // So with the face alone the panel asks for a point, and does not send the pole.
        start(&mut app, Mode::MakeCircular);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        state.circular.as_mut().unwrap().keep = 1;
        assert_eq!(params(&app, &state).unwrap_err(), tr!(app, "forms.circular.point_required"));
    }
    /// x = 5 is parallel to the Form's YZ plane.
    #[test]
    fn the_reopened_mirror_panel_keeps_a_plane_that_is_not_the_forms_own() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let plane = json!({"origin":[5.0,0.0,0.0],"normal":[1.0,0.0,0.0]});
        app.run("form.prototype.make_symmetric", json!({"plane":plane})).unwrap();
        let symmetry = app.session.forms_prototype.as_ref().unwrap().symmetry.clone();
        start(&mut app, Mode::MakeSymmetric);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        let reopened = params(&app, &state).unwrap()["make_symmetric"].clone();
        assert_eq!((&reopened["plane"], reopened.get("axis")), (&plane, None));
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.run("form.prototype.make_symmetric", reopened).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().symmetry, symmetry);
    }
    /// The axis through (5, 0, 0) is parallel to the Form's Z axis.
    #[test]
    fn the_reopened_circular_panel_keeps_an_axis_that_is_not_the_forms_own() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let line = json!({"origin":[5.0,0.0,0.0],"dir":[0.0,0.0,1.0]});
        app.run("form.prototype.make_circular", json!({"line":line,"sectors":2})).unwrap();
        let symmetry = app.session.forms_prototype.as_ref().unwrap().symmetry.clone();
        start(&mut app, Mode::MakeCircular);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        let reopened = params(&app, &state).unwrap()["make_circular"].clone();
        assert_eq!((&reopened["line"], reopened.get("axis"), &reopened["sectors"]), (&line, None, &json!(2)));
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.run("form.prototype.make_circular", reopened).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().symmetry, symmetry);
        // The Form's Z axis the other way round turns the other way: it is not the choice "Z".
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let line = json!({"origin":[0.0,0.0,0.0],"dir":[0.0,0.0,-1.0]});
        app.run("form.prototype.make_circular", json!({"line":line,"sectors":2})).unwrap();
        let symmetry = app.session.forms_prototype.as_ref().unwrap().symmetry.clone();
        assert_eq!(symmetry.as_ref().and_then(|s| s.circular).map(|c| (c.point, c.direction)), Some((Vec3::ZERO, -Vec3::Z)));
        start(&mut app, Mode::MakeCircular);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        let reopened = params(&app, &state).unwrap()["make_circular"].clone();
        assert_eq!((&reopened["line"], reopened.get("axis")), (&line, None));
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.run("form.prototype.make_circular", reopened).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().symmetry, symmetry);
    }
    #[test]
    fn pull_panel_requests_target_faces_direction_offset_and_reach_and_applies_one_edit() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","size":20,"levels":0})).unwrap();
        // Without a CAD body there is nothing to pull onto.
        start(&mut app, Mode::Pull);
        assert!(app.forms_prototype.tool_panel.is_none());
        app.run("solid.box", json!({"length":30,"width":30,"height":10,"corner":[-15,-15,20],"operation":"new","body_name":"Target"})).unwrap();
        start(&mut app, Mode::Pull);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap(), json!({"pull":{"body":"Target","points":"surface","offset":0.0,"clearance":true}}));
        state.controls = true;
        let inputs = state.pull.as_mut().unwrap();
        inputs.clearance = false;
        inputs.direction = 4;
        inputs.offset = "1 mm".into();
        inputs.reach = "15".into();
        inputs.faces.insert(2);
        state.vertices = vec![4, 5];
        assert_eq!(
            params(&app, &state).unwrap(),
            json!({"pull":{"body":"Target","points":"control","offset":1.0,"clearance":false,"vertices":[4,5],"faces":[2],"direction":[0.0,0.0,1.0],"max_distance":15.0}})
        );
        state.pull.as_mut().unwrap().direction = 1;
        assert_eq!(params(&app, &state).unwrap()["pull"]["direction"], "normal");
        for (offset, reach) in [("2000", ""), ("0", "-1"), ("0", "x")] {
            let inputs = state.pull.as_mut().unwrap();
            inputs.offset = offset.into();
            inputs.reach = reach.into();
            assert!(params(&app, &state).is_err(), "{offset} {reach}");
        }
        // The whole top of the box Form, straight up onto the target's bottom face, 1 mm short.
        let top: Vec<usize> = {
            let f = app.session.forms_prototype.as_ref().unwrap();
            (0..f.cage.points.len()).filter(|&i| f.cage.points[i].z > 9.0).collect()
        };
        state.vertices = top.clone();
        let inputs = state.pull.as_mut().unwrap();
        inputs.faces.clear();
        inputs.direction = 4;
        inputs.offset = "1".into();
        inputs.reach = String::new();
        let given = params(&app, &state).unwrap();
        update_request(&mut state, Ok(given.clone()), 0.0);
        compute_sync(&mut app, &mut state, given);
        assert!(can_apply(&state), "{:?}", state.error);
        assert!(app.run("form.prototype.tool.apply", json!({})).is_ok());
        let f = app.session.forms_prototype.as_ref().unwrap();
        // The bottom face of the target is at z = 20 and faces down: 1 mm below it.
        assert!(top.iter().all(|&i| (f.cage.points[i].z - 19.0).abs() < 1e-9));
        assert_eq!(f.inspect()["undo"], 1);
        // Pull control points is the Align points section's choice, as for Flatten and
        // Straighten: checked there, the panel opens with it checked.
        app.forms_prototype.controls.projection_controls = true;
        start(&mut app, Mode::Pull);
        let state = app.forms_prototype.tool_panel.take().unwrap();
        assert_eq!(params(&app, &state).unwrap()["pull"]["points"], "control");
    }
    #[test]
    fn pull_panel_tells_the_result_of_the_preview_on_screen() {
        // A ball pulled 1 mm off a box inside it, points only: the Form between them comes nearer,
        // and the panel says so, with the place to mark; raised, it is proved.
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[-10,-10,-10],"operation":"new","body_name":"Target"})).unwrap();
        app.run("form.prototype.create", json!({"primitive":"quadball","size":40,"levels":2})).unwrap();
        start(&mut app, Mode::Pull);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let mut told = |state: &mut State, clearance: bool, reach: &str| {
            let inputs = state.pull.as_mut().unwrap();
            inputs.offset = "1".into();
            inputs.clearance = clearance;
            inputs.reach = reach.into();
            let given = params(&app, state).unwrap();
            update_request(state, Ok(given.clone()), 0.0);
            compute_sync(&mut app, state, given);
            assert!(state.error.is_none(), "{:?}", state.error);
            let report = shown_report(state).unwrap().clone();
            (pull_panel::lines(&app, &report), pull_panel::marks(&report).len())
        };
        let (lines, marks) = told(&mut state, false, "");
        assert!(lines[0].0.starts_with("Offset not kept") && !lines[0].1, "{lines:?}");
        assert_eq!((lines.len(), marks), (1, 1), "{lines:?}");
        let (lines, marks) = told(&mut state, true, "");
        assert!(lines[0].0.starts_with("Offset kept") && lines[0].0.contains("0.005") && lines[0].1, "{lines:?}");
        let raised = &shown_report(&state).unwrap()["clearance"]["raised"];
        assert!(lines[1].0.starts_with(&format!("Points raised: {raised}, ")), "{raised}: {lines:?}");
        assert_eq!(marks, 0);
        // The six points over the middles of the box's faces are 6.5 mm off it, the others nearer.
        let (lines, _) = told(&mut state, false, "5");
        assert!(lines.last().unwrap().0.ends_with("6 (out of reach)."), "{lines:?}");
        // With other inputs in the panel the result is not shown.
        update_request(&mut state, Ok(json!({"pull":{}})), 1.0);
        assert!(shown_report(&state).is_none());
        // What the rest of the Form does is a line of its own, and every verdict has words.
        for (verdict, reason, says) in
            [("unproven", "work_limit", "not proved"), ("not_measured", "sheet", "surface body"), ("not_measured", "form_kind", "refinement")]
        {
            let report = json!({"clearance":{"verdict":verdict,"reason":reason,"minimum":1.0,"rest":{"verdict":"broken","minimum":0.25,"at":[1,2,3]},"tried":{}}});
            let lines = pull_panel::lines(&app, &report);
            assert!(lines[0].0.contains(says), "{lines:?}");
            assert!(lines[1].0.contains("rest of the Form does not keep") && lines[1].0.contains("0.250"), "{lines:?}");
            assert!(lines[2].0.contains("not raised"), "{lines:?}");
            assert_eq!(pull_panel::marks(&report), [Vec3::new(1.0, 2.0, 3.0)]);
        }
        // Each reason a point stays for has its own words: the fixed rim of a Form Surface, and
        // a place across a surface body (no place at the offset on the point's side).
        let report = json!({"skipped_points":[{"vertex":0,"reason":"locked"},{"vertex":4,"reason":"across_sheet"},{"vertex":5,"reason":"touching"}]});
        let lines = pull_panel::lines(&app, &report);
        let last = &lines.last().unwrap().0;
        assert!(last.contains("3 (") && last.contains("fixed rim of the Form Surface"), "{lines:?}");
        assert!(last.contains("no place at that offset") && last.contains("not measurable there"), "{lines:?}");
        // A point the mirror plane holds has no place at the offset either.
        let report = json!({"skipped_points":[{"vertex":2,"reason":"mirror_plane"}]});
        let lines = pull_panel::lines(&app, &report);
        let last = &lines.last().unwrap().0;
        assert!(last.contains("1 (") && last.contains("no place at that offset") && !last.contains("not measurable there"), "{lines:?}");
        // A frozen point says so, and how to pull it.
        let report = json!({"skipped_points":[{"vertex":3,"reason":"frozen"}]});
        let lines = pull_panel::lines(&app, &report);
        let last = &lines.last().unwrap().0;
        assert!(last.contains("1 (frozen, unfreeze them to pull them)"), "{lines:?}");
    }
    /// Pull has no list of faces to choose from and its command no limit of them, so a body of
    /// more than 4096 faces is a target; the tools that list faces take up to 4096.
    #[test]
    fn a_body_of_many_faces_is_a_pull_target_only() {
        assert!(takes_faces(Mode::Pull, 4097));
        assert!(takes_faces(Mode::Pull, 1));
        assert!(!takes_faces(Mode::Pull, 0));
        for mode in [Mode::Match, Mode::Surface, Mode::Pipe] {
            assert!(takes_faces(mode, 4096));
            assert!(!takes_faces(mode, 4097));
            assert!(!takes_faces(mode, 0));
        }
    }
    /// With a Form Surface open its source body is drawn without the face it replaces: five
    /// faces of a box's six, whose indices are not the body's
    /// (`surface_context_omits_its_source_face_but_keeps_it_pickable_in_source_settings`). Pull
    /// picks faces by the body's own indices, so while it is open the context is the one that
    /// shows the body whole, and a new one is built for it. Any other Form's context shows
    /// every body whole already: Pull opens and closes on it without another being built.
    #[test]
    fn pull_shows_a_form_surfaces_support_whole_and_keeps_another_forms_context() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.session.execute("form.surface", &json!({"body":"Support","face":top})).unwrap();
        assert!(!matching(&app));
        let editing = context::key(&app);
        start(&mut app, Mode::Pull);
        assert!(app.forms_prototype.tool_panel.is_some(), "the support is a target");
        assert!(matching(&app));
        assert_ne!(context::key(&app), editing);
        cancel(&mut app);
        assert!(!matching(&app));
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Target","operation":"new"})).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"box","size":20,"levels":1})).unwrap();
        let editing = context::key(&app);
        start(&mut app, Mode::Pull);
        assert!(app.forms_prototype.tool_panel.is_some(), "the box is a target");
        assert!(!matching(&app));
        assert_eq!(context::key(&app), editing);
        cancel(&mut app);
    }
    /// A construction plane called "1" in a design whose feature 1 is a box: a command given that
    /// name finds the box, so the panel gives the plane's feature id.
    #[test]
    fn the_mirror_panel_gives_a_construction_plane_by_its_feature_id() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("solid.box", json!({"corner":[0,-50,-50],"length":20,"width":100,"height":100,"operation":"new"})).unwrap();
        app.run("construct.plane.offset", json!({"base":"YZ","offset":0,"name":"1"})).unwrap();
        let (plane, name, _) = solidcraft_engine::view::construction_planes(&app.session).into_iter().next().unwrap();
        assert_eq!(name, "1");
        assert_ne!(app.session.doc.find_feature(&name).map(|feature| feature.id), Some(plane));
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        start(&mut app, Mode::MakeSymmetric);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.mirror.as_mut().unwrap();
        // The first choice after YZ, XZ and XY.
        (inputs.plane, inputs.name) = (3, 3);
        let given = params(&app, &state).unwrap()["make_symmetric"].clone();
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.run("form.prototype.make_symmetric", given.clone()).unwrap();
        assert_eq!(given, json!({"plane":plane.to_string(),"keep":"positive"}));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().symmetry.as_ref().and_then(|s| s.own_plane()), Some(0));
    }
    /// Two construction axes of an older design share a name, the first on the design's X axis and
    /// the second on its Z axis: a command given that name is refused, so the panel gives the
    /// chosen axis's feature id.
    #[test]
    fn the_circular_panel_gives_a_construction_axis_by_its_feature_id() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("construct.axis.two_planes", json!({"a":"XY","b":"XZ","name":"Spindle"})).unwrap();
        app.run("construct.axis.two_planes", json!({"a":"XZ","b":"YZ","name":"Upright"})).unwrap();
        let upright = app.session.doc.find_feature("Upright").unwrap().id;
        if let Some(feature) = std::sync::Arc::make_mut(&mut app.session.doc).features.iter_mut().find(|feature| feature.id == upright) {
            feature.name = "Spindle".into();
        }
        app.session.refresh();
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let by_name = app.run("form.prototype.make_circular", json!({"line":"Spindle","sectors":2})).unwrap_err().to_string();
        assert!(by_name.contains("several construction features are called `Spindle`"), "{by_name}");
        start(&mut app, Mode::MakeCircular);
        let mut state = app.forms_prototype.tool_panel.take().unwrap();
        let inputs = state.circular.as_mut().unwrap();
        assert_eq!(inputs.names.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Spindle", "Spindle"]);
        // The construction axes come after the Form's own X, Y and Z; the second of the two.
        (inputs.axis, inputs.name) = (3, 1);
        inputs.sectors = "2".into();
        let given = params(&app, &state).unwrap()["make_circular"].clone();
        app.run("form.prototype.tool.cancel", json!({})).unwrap();
        app.run("form.prototype.make_circular", given.clone()).unwrap();
        assert_eq!(given, json!({"line":upright.to_string(),"sectors":2,"keep":"average"}));
        // The design's Z axis, whichever way round that construction axis runs.
        let circular = app.session.forms_prototype.as_ref().unwrap().symmetry.as_ref().and_then(|s| s.circular);
        assert_eq!(circular.map(|c| (c.point, c.direction.z.abs())), Some((Vec3::ZERO, 1.0)));
    }
    /// A box of 2 x 2 x 2 segments mirrored about YZ. Unweld along the mirror plane leaves two parts
    /// that are not mirrored; along the ring at z = 0, two that are, unless both stay in one Form.
    #[test]
    fn unweld_and_weld_say_in_the_panel_and_the_status_bar_that_symmetry_went_off() {
        use crate::scenario::Harness;
        // Read once the app has set its language.
        let message = || tr!("forms.symmetry.turned_off");
        let drawn = |h: &Harness| {
            let mut found = false;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    found |= matches!(shape, egui::Shape::Text(text) if text.galley.text().contains(message()));
                });
            }
            found
        };
        let said = |app: &SolveApp| app.status.as_ref().is_some_and(|(text, _, error)| text == message() && !error);
        let symmetric = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().symmetry.is_some();
        let click = |h: &mut Harness, handle: &str| {
            crate::test_support::click(h, handle);
            crate::forms_prototype::settle(h);
        };
        let box_with_ring = |axis: usize| {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("form.prototype.create", json!({"primitive":"box","dimensions":[40,40,40],"segments":[2,2,2],"levels":0})).unwrap();
            h.app.run("form.prototype.symmetry", json!({"axis":0})).unwrap();
            let cage = &h.app.session.forms_prototype.as_ref().unwrap().cage;
            let on = |v: usize| [cage.points[v].x, cage.points[v].y, cage.points[v].z][axis] == 0.0;
            let ring: Vec<_> = cage.edges().unwrap().into_iter().filter(|edge| edge.iter().all(|&v| on(v))).collect();
            assert_eq!(ring.len(), 8);
            (h, ring)
        };
        let unweld = |h: &mut Harness, ring: &[[usize; 2]]| {
            h.app.forms_prototype.elements = ring.iter().map(|&edge| Element::Edge(edge)).collect();
            selection::sync(&mut h.app);
            start(&mut h.app, Mode::Unweld);
            crate::forms_prototype::settle(h);
        };

        let (mut h, along) = box_with_ring(0);
        unweld(&mut h, &along);
        assert!(drawn(&h), "the open tool's panel");
        click(&mut h, "forms_tool_apply");
        assert!(!active(&h.app) && !symmetric(&h.app) && said(&h.app));
        assert!(drawn(&h), "the status bar");
        // The Undo key takes the message back with the cut.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(symmetric(&h.app) && h.app.status.is_none());
        // A preview a script began, applied by the script and by the panel's button.
        for button in [false, true] {
            h.app.run("form.prototype.tool.begin", json!({})).unwrap();
            h.app.run("form.prototype.tool.preview", json!({"unweld":{"edges":along}})).unwrap();
            crate::forms_prototype::settle(&mut h);
            assert!(drawn(&h) && !said(&h.app), "the panel of a tool begun elsewhere");
            if button {
                click(&mut h, "forms_tool_apply");
            } else {
                h.app.run("form.prototype.tool.apply", json!({})).unwrap();
            }
            assert!(!active(&h.app) && !symmetric(&h.app) && said(&h.app), "button {button}");
            h.app.run("edit.undo", json!({})).unwrap();
        }

        let (mut h, across) = box_with_ring(2);
        unweld(&mut h, &across);
        assert!(!drawn(&h));
        for off in [true, false] {
            click(&mut h, "forms_unweld_separate");
            assert_eq!(drawn(&h), off, "both parts in one Form: {off}");
        }
        click(&mut h, "forms_tool_apply");
        assert!(!active(&h.app) && symmetric(&h.app) && !drawn(&h) && h.app.status.is_none());
        // The staged part with a corner pulled out of the mirror no longer continues it.
        let form = h.app.session.forms_prototype.as_mut().unwrap();
        let (&part, staged) = form.parts.iter_mut().next().unwrap();
        let mut definition = staged.definition.as_ref().clone();
        let corner = definition.cage.points.iter().position(|p| p.x == 20.0 && p.z.abs() == 20.0).unwrap();
        definition.cage.points[corner].x += 3.0;
        definition.symmetry = None;
        let second = definition.cage.boundary_loops().unwrap().remove(0);
        staged.definition = std::sync::Arc::new(definition);
        let first = form.cage.boundary_loops().unwrap().remove(0);
        start(&mut h.app, Mode::Weld);
        crate::forms_prototype::settle(&mut h);
        assert!(can_apply(h.app.forms_prototype.tool_panel.as_ref().unwrap()), "{:?}", inspect(&h.app));
        assert!(drawn(&h), "the open Weld's panel");
        cancel(&mut h.app);
        crate::forms_prototype::settle(&mut h);
        assert!(!drawn(&h) && symmetric(&h.app));
        // The command, as a script or an agent runs it in the window, says it as well.
        let edges = json!({"other":{"kind":"draft","part":part},"first_edge":[first[0],first[1]],"second_edge":[second[0],second[1]]});
        h.app.run("form.prototype.weld", edges).unwrap();
        assert!(!symmetric(&h.app) && said(&h.app));
    }
    #[test]
    fn make_symmetric_shows_the_design_of_an_isolated_form_only_while_its_mirror_face_is_picked() {
        use crate::scenario::Harness;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"corner":[30,0,0],"length":10,"width":10,"height":10,"body_name":"Support","operation":"new"})).unwrap();
        h.app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        crate::forms_prototype::settle(&mut h);
        let pick = |h: &mut Harness| {
            // Since the Form is edited in the main view (#33352), a context rebuild or preview can
            // still be landing and move the panel's rows: click only once the Form's workers have
            // answered and the panel holds still.
            crate::forms_prototype::settle(h);
            let p = crate::scenario::handle_at("forms_mirror_pick_face").unwrap();
            h.call("ui.click", json!({"x":p.x,"y":p.y}));
            crate::forms_prototype::settle(h);
        };
        let plane = |h: &mut Harness, plane: usize| {
            h.app.forms_prototype.tool_panel.as_mut().unwrap().mirror.as_mut().unwrap().plane = plane;
            crate::forms_prototype::settle(h);
        };
        let picking = |h: &Harness| h.app.forms_prototype.tool_panel.as_ref().unwrap().picking_support;
        h.app.run("form.prototype.isolate", json!({"isolated":true})).unwrap();
        crate::forms_prototype::settle(&mut h);
        assert!(context::isolated(&h.app));
        start(&mut h.app, Mode::MakeSymmetric);
        crate::forms_prototype::settle(&mut h);
        // The Form's own planes, a named plane and a face not being picked read no hidden body.
        for choice in [0, 3, 4] {
            plane(&mut h, choice);
            assert!(context::isolated(&h.app), "plane choice {choice}");
        }
        pick(&mut h);
        assert!(picking(&h) && !context::isolated(&h.app), "the face to pick is on a body the isolation hides");
        pick(&mut h);
        assert!(!picking(&h) && context::isolated(&h.app));
        pick(&mut h);
        assert!(!context::isolated(&h.app));
        plane(&mut h, 0);
        assert!(!picking(&h) && context::isolated(&h.app));
        plane(&mut h, 4);
        pick(&mut h);
        assert!(!context::isolated(&h.app));
        cancel(&mut h.app);
        crate::forms_prototype::settle(&mut h);
        assert!(context::isolated(&h.app));
        // With the design shown, neither the tool nor its pick rebuilds what is drawn around the Form.
        h.app.run("form.prototype.isolate", json!({"isolated":false})).unwrap();
        crate::forms_prototype::settle(&mut h);
        let shown = context::key(&h.app);
        start(&mut h.app, Mode::MakeSymmetric);
        plane(&mut h, 4);
        pick(&mut h);
        assert!(picking(&h));
        assert_eq!(context::key(&h.app), shown);
        cancel(&mut h.app);
    }
    #[test]
    fn late_results_cannot_replace_a_cancelled_and_reopened_tool() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","levels":1})).unwrap();
        let original = app.session.forms_prototype.as_ref().unwrap().definition();
        start(&mut app, Mode::Thicken);
        let given = json!({"topology":{"tool":"thicken","distance":3.0}});
        let revision = app.session.forms_prototype.as_ref().unwrap().revision;
        let prepared = app.session.scratch().compute_commands(&[("form.prototype.tool.preview".into(), given.clone())], None).unwrap();
        cancel(&mut app);
        start(&mut app, Mode::Thicken);
        inject(&mut app, revision, given, prepared);
        tick(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), original);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
        assert!(active(&app));
        cancel(&mut app);
    }
}

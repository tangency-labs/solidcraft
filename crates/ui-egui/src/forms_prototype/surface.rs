//! Picking and feedback use evaluated logical elements, never tessellation triangle IDs.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Element {
    Vertex(usize),
    Edge([usize; 2]),
    Face(usize),
    Surface,
}
impl Element {
    pub fn vertices(self, cage: &solidcraft_feature_forms::Cage) -> Vec<usize> {
        match self {
            Self::Vertex(v) => vec![v],
            Self::Edge(e) => e.to_vec(),
            Self::Face(f) => cage.faces.get(f).map(|v| v.to_vec()).unwrap_or_default(),
            Self::Surface => (0..cage.points.len()).collect(),
        }
    }
}
/// The section the view shows. The one of the frame while a dialog is open, whose preview runs its
/// command: too much to ask at each point.
pub(super) fn section(app: &SolveApp) -> std::borrow::Cow<'_, [solidcraft_engine::SectionPlane]> {
    if app.dialog.is_some() { app.forms_prototype.section.as_slice().into() } else { crate::viewport::section_planes(app).into() }
}
/// What the ray meets first of the Form's own `mesh` under the section. A cut Form is drawn open, so
/// the ray reaches its inside. The bodies around it are drawn with cut faces: [`kept_hit`].
pub(super) fn visible_hit(
    section: &[solidcraft_engine::SectionPlane],
    index: &solidcraft_engine::geom::MeshIndex,
    mesh: &Mesh,
    o: Vec3,
    d: Vec3,
) -> Option<(f64, Option<u32>)> {
    let (span, _) = crate::view_pick::section_ray(section, o, d)?;
    let ray = solidcraft_kernel::form_maths::SectionRay::new(o, d, span)?;
    let (t, face) = index.face_hit(mesh, ray.origin(), d)?;
    ray.depth(t).map(|depth| (depth, face))
}

pub(super) fn visible(app: &SolveApp, proj: &Proj, point: Vec3) -> bool {
    let Some(form) = &app.session.forms_prototype else { return false };
    let (mesh, index) = live_cad::occlusion(app).unwrap_or((&form.surface.mesh, &form.surface.index));
    visible_on(app, proj, point, mesh, index)
}
/// [`visible`] in front of `mesh`, the Form as drawn.
pub(super) fn visible_on(app: &SolveApp, proj: &Proj, point: Vec3, mesh: &Mesh, index: &solidcraft_engine::geom::MeshIndex) -> bool {
    // What a section view cuts away is neither seen nor picked (#43453).
    let section = section(app);
    if !crate::view_pick::section_keeps(&section, point) {
        return false;
    }
    let Some(p) = proj.to_screen(point) else { return false };
    let (o, d) = proj.ray(p);
    // The CAD tessellation and exact limit samples differ by their display/fit tolerances.
    // A subpixel depth bias must not hide every surface point or curved boundary.
    let fit = controls::tolerance(app).unwrap_or(0.01);
    let (near, _) = proj.ray(p + egui::vec2(2.0, 0.0));
    let Some(visibility) = solidcraft_kernel::form_maths::visibility(point, o, d, near, fit, proj.cam.fov > 0.0) else {
        return false;
    };
    let hit = visible_hit(&section, index, mesh, o, d);
    // Test the exact world point rather than a ray quantized through f32 screen
    // coordinates: a touching support rim must not become a false nearer wall.
    let (context_origin, context_direction, context_depth) = visibility.context_ray();
    visibility.own_surface_visible(hit.map(|(depth, _)| depth)) && !context::occludes(app, context_origin, context_direction, context_depth)
}
/// What the ray meets first of `mesh`, a body around the Form, under the section: the ray comes in where the section
/// begins to keep material. Where it comes in inside a closed mesh it meets the cut face there,
/// which is no face to pick (`None` for its owner) and hides what lies behind it.
pub(super) fn kept_hit(
    section: &[solidcraft_engine::SectionPlane],
    index: &solidcraft_engine::geom::MeshIndex,
    mesh: &Mesh,
    o: Vec3,
    d: Vec3,
) -> Option<(f64, Option<u32>)> {
    let start = if crate::view_pick::section_keeps(section, o) { 0.0 } else { crate::view_pick::section_entry(section, o, d)?.0 };
    // The crossings before and after that place: both odd inside a closed mesh.
    let count = |mut from: f64, to: f64| {
        let mut crossings = 0_usize;
        while let Some((depth, _)) = index.face_hit(mesh, o + d * from, d) {
            let t = from + depth;
            if t >= to || crossings == 256 {
                break;
            }
            crossings += 1;
            from = t + 1e-6 * (1.0 + t.abs());
        }
        crossings
    };
    if start > 0.0 && count(0.0, start) % 2 == 1 && count(start, f64::INFINITY) % 2 == 1 {
        return Some((start, None));
    }
    let (depth, owner) = index.face_hit(mesh, o + d * start, d)?;
    let t = start + depth;
    crate::view_pick::section_keeps(section, o + d * t).then_some((t, owner))
}
/// The element under `pos` that a press picks: of the control cage with Cage chosen, else of the
/// surface.
pub(super) fn nearest(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Element> {
    if cage::on(app) {
        return cage::nearest(app, proj, pos);
    }
    nearest_with(app, proj, pos, app.forms_prototype.pick)
}
/// The element of the surface under `pos`, whatever the panel's choice: what the tools that work on
/// the surface pick.
pub(super) fn nearest_with(app: &SolveApp, proj: &Proj, pos: Pos2, mode: Pick) -> Option<Element> {
    let form = app.session.forms_prototype.as_ref()?;
    let retained_collapse = form.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse());
    if matches!(mode, Pick::Vertex | Pick::All) {
        let mut candidates: Vec<_> = form
            .surface
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| {
                if !form.selectable_control(i) || !live_cad::handle_available(app, i) {
                    return None;
                }
                let p = control_position(app, i, p)?;
                let q = proj.to_screen(p)?;
                let distance = q.distance_sq(pos);
                (distance < 100.0 && visible(app, proj, p)).then(|| (distance, solidcraft_kernel::form_maths::distance2(p, proj.cam.eye()), i))
            })
            .collect();
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        if let Some(&(_, _, v)) = candidates.first() {
            return Some(Element::Vertex(v));
        }
    }
    if matches!(mode, Pick::Edge | Pick::All) {
        if curves::exact_picking(app) {
            if let Some((edge, _, _)) = curves::nearest(app, proj, pos) {
                return Some(Element::Edge(edge));
            }
        } else if !retained_collapse {
            let projection = curves::projection(proj);
            let mut best: Option<(f32, [usize; 2])> = None;
            for (i, (edge, initial)) in form.surface.boundaries.iter().enumerate() {
                let curve = boundary_curve(app, i, initial);
                for segment in curve.windows(2) {
                    let Some((distance2, point)) = solidcraft_kernel::form_maths::segment_hit(projection, [pos.x, pos.y], [segment[0], segment[1]])
                    else {
                        continue;
                    };
                    if distance2 < curves::HIT_PIXELS * curves::HIT_PIXELS
                        && best.as_ref().is_none_or(|(d, _)| distance2 < *d)
                        && visible(app, proj, point)
                    {
                        best = Some((distance2, *edge));
                    }
                }
            }
            if let Some((_, e)) = best {
                return Some(Element::Edge(e));
            }
        }
    }
    if matches!(mode, Pick::Face | Pick::All) {
        // The evaluator omits derived material. Picking from it could
        // select a face behind an exact native cap or Collapse trim.
        if retained_collapse || form.hierarchy.as_ref().is_some_and(|h| h.has_quad_cap()) {
            return None;
        }
        let (o, d) = proj.ray(pos);
        let (mesh, index) = if form.profile.is_some() {
            live_cad::occlusion(app).unwrap_or((&form.surface.mesh, &form.surface.index))
        } else {
            (&form.surface.mesh, &form.surface.index)
        };
        let (depth, owner) = visible_hit(&section(app), index, mesh, o, d)?;
        if context::occludes(app, o, d, depth) {
            return None;
        }
        return owner.map(|face| if form.profile.is_some() && face == u32::MAX { Element::Surface } else { Element::Face(face as usize) });
    }
    None
}
pub(super) fn selected_cap(app: &SolveApp) -> Option<usize> {
    let hierarchy = app.session.forms_prototype.as_ref()?.hierarchy.as_ref()?;
    app.forms_prototype.elements.iter().find_map(|element| match *element {
        Element::Face(face) if hierarchy.is_quad_cap_face(face) => Some(face),
        _ => None,
    })
}
pub(super) fn cap_selected(app: &SolveApp) -> bool {
    selected_cap(app).is_some()
}
pub(super) fn selected_faces(app: &SolveApp) -> BTreeSet<usize> {
    let mut faces: BTreeSet<_> = app
        .forms_prototype
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Face(f) => Some(*f),
            Element::Surface => Some(u32::MAX as usize),
            _ => None,
        })
        .collect();
    if app.forms_prototype.elements.contains(&Element::Surface)
        && let Some(form) = &app.session.forms_prototype
    {
        faces.extend(0..form.logical.faces.len());
    }
    faces
}
pub(super) fn boundary_curve<'a>(app: &'a SolveApp, index: usize, initial: &'a Vec<Vec3>) -> &'a Vec<Vec3> {
    if app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some()) {
        live_cad::mesh(app).and_then(|m| m.edges.get(index)).unwrap_or(initial)
    } else {
        initial
    }
}
pub(super) fn highlight_curve(app: &SolveApp, edge: [usize; 2]) -> Option<Vec<Vec3>> {
    if !curves::exact_picking(app) {
        return None;
    }
    let curve = curves::get(app, edge)?;
    (0..=64).map(|i| curve.at(i as f64 / 64.0)).collect::<Result<_, _>>().ok()
}
fn control_position(app: &SolveApp, id: usize, evaluated: Vec3) -> Option<Vec3> {
    let form = app.session.forms_prototype.as_ref()?;
    if form.hierarchy.as_ref().is_some_and(|h| h.has_boundary_collapse()) {
        return live_cad::selection_geometry(app)?.points.as_ref().ok()?.get(&id).copied();
    }
    Some(evaluated)
}

pub(super) fn overlay(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    let Some(form) = &app.session.forms_prototype else { return };
    let tokens = Tokens::get();
    if extrusion::preview(app).is_some() {
        // Pending topology is display-only and cannot provide new pick handles.
        app.forms_prototype.projected.clear();
        return;
    }
    if cage::on(app) && !(form.pipe.is_some() && tool_panel::active(app)) {
        cage::overlay(app, ui, proj);
        return;
    }
    app.forms_prototype.projected = form
        .surface
        .vertices
        .iter()
        .enumerate()
        .filter(|(i, _)| form.selectable_control(*i) && live_cad::handle_available(app, *i))
        .filter_map(|(i, &p)| {
            let p = control_position(app, i, p)?;
            visible(app, proj, p).then(|| proj.to_screen(p).map(|screen| (i, p, screen))).flatten()
        })
        .collect();
    // The cage check's marks, while it is on (`cage_check`): under the selection and hover.
    let marks = cage_check::marks(app, ui.ctx());
    for (i, (edge, initial)) in form.surface.boundaries.iter().enumerate() {
        let curve = boundary_curve(app, i, initial);
        let selected = app.forms_prototype.elements.contains(&Element::Edge(*edge));
        let hovered = app.forms_prototype.hover == Some(Element::Edge(*edge));
        let marked = marks.and_then(|marks| marks.edge(*edge, &tokens));
        if selected || hovered || marked.is_some() {
            let exact = if selected || hovered { highlight_curve(app, *edge) } else { None };
            let curve = exact.as_ref().unwrap_or(curve);
            let stroke = match marked {
                Some(color) if !selected && !hovered => Stroke::new(2.0, color),
                _ => Stroke::new(2.5, if selected { tokens.sel_edge } else { tokens.hover_edge }),
            };
            for pair in curve.windows(2) {
                if !visible(app, proj, (pair[0] + pair[1]) * 0.5) {
                    continue;
                }
                if let (Some(a), Some(b)) = (proj.to_screen(pair[0]), proj.to_screen(pair[1])) {
                    ui.painter().line_segment([a, b], stroke);
                }
            }
        }
    }
    for &(i, _, p) in &app.forms_prototype.projected {
        let selected = app.forms_prototype.selected.contains(&i);
        let hover = app.forms_prototype.hover == Some(Element::Vertex(i));
        // Frozen points always show, in the colour of locked sketch geometry.
        let frozen = form.frozen.contains(&i);
        // A star point or T-point of the cage check shows too, with a ring of its colour.
        let marked = marks.and_then(|marks| marks.point(i, &tokens));
        if !(form.pipe.is_some() && tool_panel::active(app))
            && (selected || hover || frozen || marked.is_some() || app.forms_prototype.points || app.forms_prototype.pick == Pick::Vertex)
        {
            let color = if selected {
                tokens.sel_vertex
            } else if frozen {
                tokens.sketch_locked
            } else {
                tokens.body_edge
            };
            let radius = if selected || hover { 5.0 } else { 3.5 };
            let ring = if frozen && selected { Stroke::new(2.0, tokens.sketch_locked) } else { Stroke::new(1.0, tokens.viewport_top) };
            ui.painter().circle_filled(p, radius, color);
            ui.painter().circle_stroke(p, radius, ring);
            if let Some(mark) = marked {
                ui.painter().circle_stroke(p, radius + 3.0, Stroke::new(2.0, mark));
            }
        }
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;
    use solidcraft_engine::geom::MeshIndex;

    /// #43453: the cut face of a closed mesh hides the far wall from a ray through it.
    #[test]
    fn a_ray_through_a_cut_face_does_not_reach_the_far_wall() {
        let mut s = solidcraft_engine::Session::default();
        s.execute("solid.box", &serde_json::json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let world = s.world_state().unwrap();
        let (mesh, _) = world.bodies[0].mesh_in_place();
        let index = MeshIndex::new(&mesh);
        // The half with x above 5 is cut away; the eye looks along -x from that side.
        let section = [solidcraft_engine::SectionPlane { id: 0, origin: Vec3::new(5.0, 0.0, 0.0), normal: Vec3::new(1.0, 0.0, 0.0) }];
        let (o, d) = (Vec3::new(30.0, 4.0, 6.0), Vec3::new(-1.0, 0.0, 0.0));
        let (depth, owner) = kept_hit(&section, &index, &mesh, o, d).unwrap();
        assert!((depth - 25.0).abs() < 1e-9 && owner.is_none(), "{depth} {owner:?}");
        assert!(kept_hit(&[], &index, &mesh, o, d).unwrap().1.is_some());
    }
}

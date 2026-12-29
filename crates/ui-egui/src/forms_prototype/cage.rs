//! The Cage choice of the Edit Form panel: the control cage itself is drawn, picked and moved, off
//! the surface, by the cage editor it shares with T-spline Surfaces ([`crate::cage_edit`]).
//! With Surface, the default, the points on the surface are. Both pick the same logical elements,
//! so a selection stays when the choice changes; only where a point stands, and which command moves
//! it, differ. The choice is a view setting (`UiState::forms_cage`): no Form saves it.
use super::*;
use crate::cage_edit::{self, Cage, CageEditor, Grab, Kinds, Part, Picks};
use std::borrow::Cow;

/// Why this Form has no cage to edit; then Surface is used whatever is chosen.
pub(super) fn unavailable(form: &solidcraft_engine::forms_prototype::Form) -> Option<solidcraft_ui_text::Msg> {
    if form.profile.is_some() {
        // Its interior guides are points of the surface already.
        Some(msg!("forms.cage.none_on_surface_grid"))
    } else if form.needs_fitted_transform() || form.hierarchy.as_ref().is_some_and(|h| h.has_trim_wall()) {
        // Some of its faces and rim points are made from the fitted surface; no control point holds them.
        Some(msg!("forms.cage.none_on_fitted_faces"))
    } else {
        None
    }
}

/// Whether the open Form's control cage is what is picked and moved.
pub(super) fn on(app: &SolveApp) -> bool {
    app.ui.forms_cage && app.session.forms_prototype.as_ref().is_some_and(|form| unavailable(form).is_none())
}

/// Whether the Form is drawn as its cage's faces ([`mesh`]), as `UiState::forms_cage_only` says.
pub(super) fn draws_cage(app: &SolveApp) -> bool {
    app.ui.forms_cage_only && on(app) && !tools::active(app) && !tool_panel::active(app) && extrusion::preview(app).is_none()
}

/// The cage as drawn ([`mesh`]) and the index that finds what it hides.
pub(super) type Drawn = (Mesh, solidcraft_engine::geom::MeshIndex);

/// The cage as drawn while [`draws_cage`], made again only when the cage changed shape.
pub(super) fn drawn(app: &SolveApp) -> Option<Arc<Drawn>> {
    use std::hash::{Hash, Hasher};
    let form = app.session.forms_prototype.as_ref().filter(|_| draws_cage(app))?;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    form.revision.hash(&mut hash);
    form.logical.faces.len().hash(&mut hash);
    for p in form.control_positions() {
        [p.x, p.y, p.z].map(f64::to_bits).hash(&mut hash);
    }
    let key = hash.finish();
    let mut slot = app.forms_prototype.cage_mesh.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((made, drawn)) = slot.as_ref()
        && *made == key
    {
        return Some(drawn.clone());
    }
    let mesh = mesh(form);
    let index = solidcraft_engine::geom::MeshIndex::triangles_only(&mesh);
    let drawn = Arc::new((mesh, index));
    *slot = Some((key, drawn.clone()));
    Some(drawn)
}

/// The cage's faces as the cage editor picks them ([`CageEditor::cage`]'s squares): each face as
/// the triangles round its middle, lit flat with the face's normal, `tri_face` the face.
pub(super) fn mesh(form: &solidcraft_engine::forms_prototype::Form) -> Mesh {
    let points = form.control_positions();
    let mut mesh = Mesh::default();
    for (k, face) in form.logical.faces.iter().enumerate() {
        let corners: Vec<Vec3> = face.iter().filter_map(|&id| points.get(id).copied()).collect();
        if corners.len() != face.len() || corners.len() < 3 {
            continue;
        }
        let middle = corners.iter().fold(Vec3::ZERO, |a, p| a + *p) / corners.len() as f64;
        // A face with no area is drawn unlit (a zero normal).
        let normal = cad_geom::loop_flatten::newell_plane(&corners).map_or(Vec3::ZERO, |(_, normal)| normal);
        let first = mesh.positions.len() as u32;
        mesh.positions.push(middle);
        mesh.positions.extend(&corners);
        mesh.normals.resize(mesh.positions.len(), normal);
        let n = corners.len() as u32;
        for i in 0..n {
            mesh.push_triangle([first, first + 1 + i, first + 1 + (i + 1) % n], k as u32);
        }
    }
    mesh
}

/// Where the points the editor picks and moves stand, by logical ID: control points or points on
/// the surface.
pub(super) fn positions(app: &SolveApp) -> Cow<'_, [Vec3]> {
    match &app.session.forms_prototype {
        Some(form) if on(app) => Cow::Owned(form.control_positions()),
        Some(form) => Cow::Borrowed(&form.surface.vertices),
        None => Cow::Borrowed(&[]),
    }
}

/// Each frame, before input: when Surface and Cage changed places, what was measured on the other
/// points ends (a pivot at their middle, a box being drawn, the gesture under way). The selection stays.
pub(super) fn follow_choice(app: &mut SolveApp, ctx: &egui::Context, drag: egui::Id) {
    let on = on(app);
    if app.forms_prototype.cage_shown == on {
        return;
    }
    app.forms_prototype.cage_shown = on;
    if app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some() {
        // Taking the drag back is an undo, which would drop the selection.
        let picked = app.forms_prototype.elements.clone();
        cancel_transform_gesture(app, ctx, drag);
        app.forms_prototype.elements = picked;
        selection::sync(app);
    }
    selection::cancel_region_work(app);
    face_press::cancel(app);
    app.forms_prototype.pivot = None;
    app.forms_prototype.hover = None;
}

/// The Forms editor's cage. Line `k` is boundary `k` of the surface; square `k` is face `k`.
pub(super) struct FormCage;

fn part(form: &solidcraft_engine::forms_prototype::Form, element: Element) -> Option<Part> {
    match element {
        Element::Vertex(id) => Some(Part::Point(id)),
        Element::Edge(edge) => form.surface.boundaries.iter().position(|(line, _)| *line == edge).map(Part::Line),
        Element::Face(id) => Some(Part::Square(id)),
        Element::Surface => None,
    }
}

fn element(form: &solidcraft_engine::forms_prototype::Form, part: Part) -> Option<Element> {
    match part {
        Part::Point(id) => Some(Element::Vertex(id)),
        Part::Line(k) => form.surface.boundaries.get(k).map(|(edge, _)| Element::Edge(*edge)),
        Part::Square(id) => Some(Element::Face(id)),
    }
}

impl CageEditor for FormCage {
    const HANDLES: &'static str = "forms_cage";

    fn cage<R>(app: &SolveApp, with: impl FnOnce(&Cage) -> R) -> Option<R> {
        let form = app.session.forms_prototype.as_ref().filter(|_| on(app))?;
        let points = form.control_positions();
        let section = crate::viewport::section_planes(app);
        let lines: Vec<[usize; 2]> = form.surface.boundaries.iter().map(|(edge, _)| *edge).collect();
        let squares: Vec<&[usize]> = form.logical.faces.iter().map(|face| face.as_slice()).collect();
        let pick = app.forms_prototype.pick;
        // Behind what is drawn: the cage's faces, or the surface.
        let drawn = drawn(app);
        let visible = |proj: &Proj, p: Vec3| match drawn.as_deref() {
            Some((mesh, index)) => surface::visible_on(app, proj, p, mesh, index),
            None => surface::visible(app, proj, p),
        };
        Some(with(&Cage {
            points: &points,
            // A point a section view cuts away is not there to pick (#43453).
            shown: &|id| form.selectable_control(id) && points.get(id).is_some_and(|p| crate::view_pick::section_keeps(&section, *p)),
            locked: &|id| form.frozen.contains(&id),
            pick_locked: true,
            behind: &|proj, id| points.get(id).is_some_and(|p| !visible(proj, *p)),
            pickable: Kinds {
                points: matches!(pick, Pick::All | Pick::Vertex),
                lines: matches!(pick, Pick::All | Pick::Edge),
                squares: matches!(pick, Pick::All | Pick::Face),
            },
            closed: true,
            lines: &lines,
            squares: &squares,
            // A drag moves the Form itself as it goes.
            preview: Vec3::ZERO,
        }))
    }

    fn picks(app: &SolveApp) -> Picks {
        let mut picks = Picks::default();
        if let Some(form) = &app.session.forms_prototype {
            let elements = &app.forms_prototype.elements;
            let any_edge = elements.iter().any(|e| matches!(e, Element::Edge(_)));
            let boundaries = form.surface.boundaries.iter().enumerate().filter(|_| any_edge);
            let lines: std::collections::BTreeMap<[usize; 2], usize> = boundaries.map(|(k, (edge, _))| (*edge, k)).collect();
            let parts = elements.iter().filter_map(|e| match e {
                Element::Edge(edge) => lines.get(edge).copied().map(Part::Line),
                other => part(form, *other),
            });
            picks.pick(parts, false, false);
        }
        picks
    }

    fn set_picks(app: &mut SolveApp, picks: Picks) {
        let Some(form) = &app.session.forms_prototype else { return };
        let elements: BTreeSet<Element> = picks.parts().filter_map(|part| element(form, part)).collect();
        app.forms_prototype.selected = elements.iter().flat_map(|e| e.vertices(&form.logical)).collect();
        app.forms_prototype.elements = elements;
    }

    fn hovered(app: &SolveApp) -> Option<Part> {
        part(app.session.forms_prototype.as_ref()?, app.forms_prototype.hover?)
    }

    fn triad(app: &SolveApp, middle: Vec3) -> Option<crate::gizmo::Triad> {
        Some(crate::gizmo::Triad { frame: basis(app).ok()?, ..triad_at(app, middle)? })
    }

    fn triad_id(app: &SolveApp, ui: &egui::Ui) -> egui::Id {
        transform_drag_id(app, ui)
    }

    fn scales(app: &SolveApp, ui: &egui::Ui) -> bool {
        app.forms_prototype.scale && !shift_extrudes(app, ui)
    }

    fn moved(app: &mut SolveApp, grab: Grab) {
        triad_dragged(app, grab.ui, grab.proj, grab.triad, grab.drag);
    }
}

/// The cage element under `pos`, as the selection filter allows.
pub(super) fn nearest(app: &SolveApp, proj: &Proj, pos: Pos2) -> Option<Element> {
    element(app.session.forms_prototype.as_ref()?, cage_edit::hit::<FormCage>(app, proj, pos)?)
}

/// Whether a press at `pos` with the filter on points or edges is for the cage before the triad on
/// it. What is behind the Form is behind the triad too, so the triad keeps the press there.
pub(super) fn before_triad(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    cage_edit::in_front::<FormCage>(app, proj, pos)
}

/// What a box or lasso takes of the cage: its points, or with the filter on edges or faces, those.
pub(super) fn boxed(app: &SolveApp, proj: &Proj, region: &crate::selection::BoxSel) -> BTreeSet<Element> {
    let Some(form) = &app.session.forms_prototype else { return BTreeSet::new() };
    cage_edit::boxed::<FormCage>(app, proj, region).into_iter().filter_map(|part| element(form, part)).collect()
}

/// Pick `hit`, keeping the other picks with `add`.
pub(super) fn pick(app: &mut SolveApp, hit: Element, add: bool) {
    if let Some(part) = app.session.forms_prototype.as_ref().and_then(|form| part(form, hit)) {
        cage_edit::pick::<FormCage>(app, [part], add, false);
    }
}

/// Draw the cage over the view, and note where its points are ([`State::projected`]).
pub(super) fn overlay(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    cage_edit::draw::<FormCage>(app, ui.painter(), proj);
    let Some(form) = &app.session.forms_prototype else { return };
    let section = crate::viewport::section_planes(app);
    let points = form.control_positions().into_iter().enumerate();
    let points = points.filter(|(id, p)| form.selectable_control(*id) && crate::view_pick::section_keeps(&section, *p));
    app.forms_prototype.projected = points.filter_map(|(id, p)| proj.to_screen(p).map(|screen| (id, p, screen))).collect();
}

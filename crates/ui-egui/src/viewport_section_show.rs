//! What a Section Analysis shows of the model it cuts (#40154), in the window: the model cut
//! open, its cut faces alone, or the whole model with the outlines of the cut over it
//! ([`SectionShow`]). Here is how each is drawn and picked, and the dialog's Show choice.

use cad_values::Vec3;
use solidcraft_engine::doc::SavedSection;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{SectionPlane, SectionShow};

use super::{GpuScene, SolveApp};
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::Field;

/// The choice's key in a dialog's extras and in `inspect.section`'s parameters.
const KEY: &str = "show_as";

fn section_dialog(app: &SolveApp) -> Option<&Dialog> {
    app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Section { .. }))
}

/// What the section shown now draws of the model: the open Section Analysis dialog's preview,
/// else the session's. A sketch's Slice cuts the model open.
pub(crate) fn show(app: &SolveApp) -> SectionShow {
    match section_dialog(app) {
        Some(d) => super::section_preview_state(app, d).show_as,
        None if super::slice_plane(app).is_some() => SectionShow::Model,
        None => app.session.section_show,
    }
}

/// The walls the section shown now is drawn with: those it cuts with
/// ([`super::section_planes`]), and those whose outlines lie on the uncut model.
pub(crate) fn drawn(app: &SolveApp) -> Vec<SectionPlane> {
    match section_dialog(app) {
        Some(d) => super::section_preview_state(app, d).drawn(),
        None if super::slice_plane(app).is_some() => super::section_planes(app),
        None => app.session.section_drawn(),
    }
}

/// Whether only the cut faces and their outlines show, the model hidden.
pub(crate) fn faces_only(app: &SolveApp) -> bool {
    show(app) == SectionShow::Face && !super::section_planes(app).is_empty()
}

/// What the model scene is drawn from besides the planes it cuts with.
pub(super) fn key(app: &SolveApp) -> (SectionShow, Vec<[u64; 6]>) {
    let bits = |c: SectionPlane| [c.origin.x, c.origin.y, c.origin.z, c.normal.x, c.normal.y, c.normal.z].map(f64::to_bits);
    match show(app) {
        SectionShow::Outline => (SectionShow::Outline, drawn(app).into_iter().map(bits).collect()),
        show => (show, Vec::new()),
    }
}

/// Whether a point of the model is there to pick: where the section keeps it, and nowhere while
/// the model is hidden.
pub(crate) fn kept<'a>(app: &SolveApp, planes: &'a [SectionPlane]) -> impl Fn(Vec3) -> bool + Copy + use<'a> {
    let hidden = faces_only(app);
    move |p| !hidden && crate::view_pick::section_keeps(planes, p)
}

/// The plane of the section a cut face on `wall` stands for. From behind, a cut face alone lies on
/// the sliver's other wall, a hair off the plane it is the cut of.
pub(crate) fn own_plane(app: &SolveApp, wall: SectionPlane) -> SectionPlane {
    let sliver = faces_only(app) && !app.session.section_slices.contains_key(&wall.id);
    match app.session.section.iter().find(|c| sliver && c.id == wall.id) {
        Some(c) => SectionPlane { origin: c.origin, ..wall },
        None => wall,
    }
}

/// `point` of a cut face on `wall`, on the plane it stands for ([`own_plane`]).
pub(crate) fn on_own_plane(app: &SolveApp, wall: SectionPlane, point: Vec3) -> Vec3 {
    let own = own_plane(app, wall);
    match cad_values::Plane::from_normal(own.origin, own.normal) {
        Some(plane) if own.origin != wall.origin => plane.to_world(plane.to_local(point)),
        _ => point,
    }
}

/// The move from the section's plane `id` to the other wall of the sliver its cut face is drawn as,
/// while that shows alone.
pub(crate) fn behind(app: &SolveApp, id: u64) -> Option<solidcraft_engine::doc::Mat> {
    let sliver = faces_only(app) && !app.session.section_slices.contains_key(&id);
    match app.session.section_cuts()[..] {
        [wall, back] if sliver && wall.id == id && back.id == id => {
            let at = |c: SectionPlane| [c.origin.x, c.origin.y, c.origin.z];
            solidcraft_kernel::affine::translation_between(at(wall), at(back)).ok()
        }
        _ => None,
    }
}

/// A closed body's triangles, for its cut face alone.
pub(super) fn cut_face(sc: &mut GpuScene, mesh: &solidcraft_engine::geom::Mesh, color: crate::gpu::PaletteIndex) {
    super::mesh_faces(mesh, |_| true, |_, p, n| sc.cut_tri(p, n, color));
}

/// The dialog's own choice, once one is made there.
fn chosen(extra: &serde_json::Map<String, serde_json::Value>) -> Option<SectionShow> {
    extra.get(KEY).and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Give the dialog the choice of a saved section it opens.
pub(crate) fn choose(d: &mut Dialog, saved: &SavedSection) {
    d.extra.insert(KEY.into(), serde_json::json!(saved.show_as));
}

/// Whether what is on show on `planes`, all the planes of the saved section `name`, is another
/// saved section: one of the same planes with the section's Show choice, which this one lacks.
pub(crate) fn another_shows(app: &SolveApp, name: &str, planes: &[SectionPlane]) -> bool {
    let now = app.session.section_show;
    let saved = &app.session.doc.saved_sections;
    let ids = |planes: &[SectionPlane]| planes.iter().map(|c| c.id).collect::<Vec<_>>();
    saved.iter().any(|x| x.name == name && x.show_as != now)
        && saved.iter().any(|x| x.show_as == now && ids(&crate::dialogs::saved_section_planes(app, &x.name)) == ids(planes))
}

/// Let the dialog show what the section on show does.
pub(crate) fn follow_section(d: &mut Dialog) {
    d.extra.remove(KEY);
}

/// Ask `inspect.section` for the dialog's choice; without one it keeps the section's.
pub(crate) fn ask(d: &Dialog, params: &mut serde_json::Value) {
    if let Some(show) = chosen(&d.extra) {
        params[KEY] = serde_json::json!(show);
    }
}

/// The section `state` as the dialog's choice shows it, before the dialog has a plane.
pub(super) fn over(d: &Dialog, mut state: solidcraft_engine::SectionState) -> solidcraft_engine::SectionState {
    if let Some(show) = chosen(&d.extra) {
        state.show_as = show;
    }
    state
}

/// The dialog's Show choice.
pub(crate) fn row(app: &SolveApp, extra: &mut serde_json::Map<String, serde_json::Value>, host: &mut impl ToolBody) {
    const SHOWS: [SectionShow; 3] = [SectionShow::Model, SectionShow::Face, SectionShow::Outline];
    let none = app.session.section.is_empty() && app.session.section_hidden.is_empty();
    let now = chosen(extra).unwrap_or(if none { SectionShow::Model } else { app.session.section_show });
    let before = SHOWS.iter().position(|s| *s == now).unwrap_or(0);
    let mut n = before;
    let labels = ["section.show_model", "section.show_face", "section.show_outline"];
    render(host, [Field::choice("section_show", "section.show_as", &mut n, &labels).with_help(tr!("section.show_as_tip"))]);
    if n != before
        && let Some(show) = SHOWS.get(n)
    {
        extra.insert(KEY.into(), serde_json::json!(show));
    }
}

//! Make Symmetric: mirror plane and kept side for the shared modal preview.
use super::*;

/// Plane choices after the Form's own YZ, XZ and XY planes.
const NAMED: usize = 3;
const FACE: usize = 4;
const CURRENT: usize = 5;
const KEEP: [&str; 3] = ["positive", "negative", "average"];

pub(super) struct Inputs {
    pub(super) plane: usize,
    /// The planes to choose by name; a construction plane with its feature id.
    pub(super) names: Vec<(String, Option<u64>)>,
    pub(super) name: usize,
    /// Picked planar face: body name, face index and the picked point on it.
    pub(super) face: Option<(String, usize, Vec3)>,
    /// The plane the Form is mirrored about, when it is none of its own.
    current: Option<serde_json::Value>,
    pub(super) keep: usize,
}
impl Inputs {
    pub(super) fn new(app: &SolveApp) -> Self {
        let mut names: Vec<(String, Option<u64>)> = ["YZ", "XZ", "XY"].map(|name| (name.to_owned(), None)).into();
        names.extend(solidcraft_engine::view::construction_planes(&app.session).into_iter().map(|(feature, name, _)| (name, Some(feature))));
        let form = app.session.forms_prototype.as_ref();
        let own = form.and_then(|f| f.symmetry.as_ref()).and_then(|s| s.own_plane());
        let current = form
            .and_then(|f| f.symmetry_plane())
            .filter(|_| own.is_none())
            .map(|(origin, normal)| json!({"origin":[origin.x,origin.y,origin.z],"normal":[normal.x,normal.y,normal.z]}));
        let plane = own.unwrap_or(if current.is_some() { CURRENT } else { 0 });
        Self { plane, names, name: 0, face: None, current, keep: 0 }
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.mirror.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let mut given = json!({"keep":KEEP.get(inputs.keep)});
    match inputs.plane {
        0..=2 => given["axis"] = json!(inputs.plane),
        // A construction plane goes by its feature id: its name may be read as another feature's id.
        NAMED => given["plane"] = json!(inputs.names.get(inputs.name).map(|(name, feature)| solidcraft_engine::Sel::pick_key(name, *feature))),
        CURRENT => given["plane"] = json!(inputs.current),
        _ => {
            let (body, index, point) = inputs.face.as_ref().ok_or_else(|| tr!(app, "forms.symmetry.face_required").to_owned())?;
            given["plane"] = json!({"face":[point.x,point.y,point.z],"body":body,"index":index});
        }
    }
    Ok(json!({"make_symmetric":given}))
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.mirror.take() else {
        return;
    };
    let mut planes = vec![
        tr!(app, "forms.prototype.yz"),
        tr!(app, "forms.prototype.xz"),
        tr!(app, "forms.prototype.xy"),
        tr!(app, "forms.symmetry.named_plane"),
        tr!(app, "forms.symmetry.picked_face"),
    ];
    if inputs.current.is_some() {
        planes.push(tr!(app, "forms.symmetry.current"));
    }
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.symmetry.mirror_plane"), "forms_mirror_plane", &mut inputs.plane, &planes);
    crate::scenario::publish_handle("forms_mirror_plane", r.rect.center());
    state.picking_support &= inputs.plane == FACE;
    if inputs.plane == NAMED {
        let names: Vec<_> = inputs.names.iter().map(|(name, _)| name.as_str()).collect();
        let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.plane"), "forms_mirror_plane_name", &mut inputs.name, &names);
        crate::scenario::publish_handle("forms_mirror_plane_name", r.rect.center());
    }
    if inputs.plane == FACE {
        let text = match &inputs.face {
            Some((body, index, _)) => tr!(app, "forms.symmetry.face_picked", body = body, face = &(index + 1).to_string()),
            None => tr!(app, "forms.symmetry.face_required").to_owned(),
        };
        ui.add(egui::Label::new(text).wrap());
        let label = if state.picking_support { tr!(app, "forms.symmetry.picking_face") } else { tr!(app, "forms.symmetry.pick_face") };
        let r = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_mirror_pick_face", r.rect.center());
        if r.clicked() {
            state.picking_support = !state.picking_support;
        }
    }
    let sides = [tr!(app, "forms.symmetry.keep_positive"), tr!(app, "forms.symmetry.keep_negative"), tr!(app, "forms.symmetry.keep_average")];
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.symmetry.keep"), "forms_mirror_keep", &mut inputs.keep, &sides);
    crate::scenario::publish_handle("forms_mirror_keep", r.rect.center());
    ui.add(egui::Label::new(tr!(app, "forms.symmetry.help")).wrap());
    state.mirror = Some(inputs);
}
/// Pick a planar face of a document body in the viewport, and outline the hovered and the
/// picked face.
pub(super) fn pointer(app: &SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, state: &mut State) {
    let Some(inputs) = state.mirror.as_mut().filter(|inputs| inputs.plane == FACE) else { return };
    let entries = &app.forms_prototype.context.entries;
    let hit = if state.picking_support && input.inside && input.mode.is_none() {
        input.hover.and_then(|pos| {
            let (origin, direction) = proj.ray(pos);
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    let name = entry.name.as_ref()?;
                    let (depth, Some(face)) = super::super::surface::kept_hit(
                        &entry.section(&crate::viewport::section_scopes(app), &crate::viewport::section_planes(app)),
                        entry.index.as_ref()?,
                        &entry.mesh,
                        origin,
                        direction,
                    )?
                    else {
                        return None;
                    };
                    let face = face as usize;
                    entry.exact.as_ref()?.planar_face(face)?;
                    Some((depth, i, name.clone(), face, origin + direction * depth))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        })
    } else {
        None
    };
    if input.primary_pressed
        && let Some((_, _, name, face, point)) = &hit
    {
        inputs.face = Some((name.clone(), *face, *point));
        state.picking_support = false;
    }
    for (i, entry) in entries.iter().enumerate() {
        let hovered = hit.as_ref().filter(|h| h.1 == i).map(|h| h.3);
        let picked = inputs.face.as_ref().filter(|(name, _, _)| entry.name.as_ref() == Some(name)).map(|(_, face, _)| *face);
        for (edge, curve) in entry.mesh.edges.iter().enumerate() {
            let [hover, highlight] = [hovered, picked].map(|face| face.is_some_and(|face| entry_faces(&entry.mesh, edge, face)));
            if hover || highlight {
                outline(ui, proj, curve, hover);
            }
        }
    }
}

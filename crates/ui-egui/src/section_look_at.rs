//! Look At on a section (#40153): the section whose row was clicked in the Browser's Analysis
//! folder, and the turn that faces its cut squarely. Like a joint's, the row's pick is no part of
//! the selection, so a section picked never changes what a command acts on.

use serde_json::{Value, json};

use crate::SolveApp;

/// A row of the Analysis folder: a plane of the section, or a saved section.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Section {
    Plane(u64),
    Saved(String),
}

impl Section {
    /// As `view.normal_to` takes it.
    fn param(&self) -> Value {
        match self {
            Section::Plane(id) => json!(id),
            Section::Saved(name) => json!(name),
        }
    }

    fn exists(&self, app: &SolveApp) -> bool {
        match self {
            Section::Plane(id) => app.session.section.iter().chain(&app.session.section_hidden).any(|c| c.id == *id),
            Section::Saved(name) => app.session.doc.saved_sections.iter().any(|s| s.name == *name),
        }
    }
}

/// A click on a section's row picks it, alone. It turns nothing: Look At does.
pub(crate) fn pick(app: &mut SolveApp, section: Section) {
    crate::browser::let_go_of_picks(app);
    crate::browser::let_go_of_welds(app);
    crate::model_notes::select(app, None);
    crate::sketch3d::pick(app, None);
    app.tree.clear_folder_pick();
    app.tree.picked_components.clear();
    app.tree.picked_timeline_groups.clear();
    app.tree.timeline_anchor = None;
    let _ = app.run("select.clear", json!({}));
    app.tree.picked_section = Some((app.session.uid, section));
}

/// The section picked in the Browser, while nothing has been selected or picked since.
pub(crate) fn picked(app: &SolveApp) -> Option<&Section> {
    let (session, section) = app.tree.picked_section.as_ref()?;
    let t = &app.tree;
    let alone = !app.session.has_selection()
        && app.viewport.notes.selected.is_none()
        && crate::browser::selected_weld(app).is_none()
        && crate::browser::picked_view(app).is_none()
        && t.picked_components.is_empty()
        && t.picked_canvases.is_empty()
        && t.picked_joints.is_empty()
        && t.picked_links.is_empty()
        && t.picked_timeline_groups.is_empty()
        && crate::sketch3d::selected(app).is_none();
    (*session == app.session.uid && alone && section.exists(app)).then_some(section)
}

/// Forget a pick that no longer holds, so it can't come back once the later selection is gone.
pub(crate) fn drop_stale(app: &mut SolveApp) {
    if app.tree.picked_section.is_some() && picked(app).is_none() {
        app.tree.picked_section = None;
    }
}

/// A saved section renamed from `old` to `new` stays picked under its new name.
pub(crate) fn follow_rename(app: &mut SolveApp, old: &str, new: &str) {
    if let Some((_, Section::Saved(name))) = app.tree.picked_section.as_mut().filter(|(_, s)| matches!(s, Section::Saved(name) if name == old)) {
        *name = new.to_owned();
    }
}

/// Turn the view to face `section` (a plane's id, or a saved section's name), its cut in the
/// middle of the free view; asked again, from the other side. A plane that cuts nothing keeps the
/// view where it looks. A refusal is on the status line.
pub(crate) fn look_at(app: &mut SolveApp, section: &Value) {
    let Ok(reply) = app.run("view.normal_to", json!({ "camera": app.cam, "section": section })) else { return };
    if reply["cuts"] == json!(false) {
        // The view keeps looking where it did. Centring that point again would move the view along
        // the plane with every turn.
        app.follow_view_request(true);
        app.home.open = false;
    } else {
        app.show_normal_view(None);
    }
}

/// Look At's part for a section picked in the Browser. Whether one was.
pub(crate) fn look_at_picked(app: &mut SolveApp) -> bool {
    let Some(section) = picked(app).map(Section::param) else { return false };
    look_at(app, &section);
    true
}

/// Show/Hide (V), as its row's menu has it: the eye of the section picked. Whether one was.
pub(crate) fn toggle_picked(app: &mut SolveApp) -> bool {
    match picked(app).cloned() {
        Some(Section::Plane(id)) => {
            let shown = crate::browser::section_plane_shown(app, id);
            crate::browser::set_section_shown(app, id, !shown);
        }
        Some(Section::Saved(name)) => {
            let shown = crate::browser::saved_section_shown(app, &name);
            crate::browser::set_saved_section_shown(app, &name, !shown);
        }
        None => return false,
    }
    true
}

/// The saved section picked, for F2 to rename.
pub(crate) fn picked_saved(app: &SolveApp) -> Option<String> {
    match picked(app)? {
        Section::Saved(name) => Some(name.clone()),
        Section::Plane(_) => None,
    }
}

/// Whether Delete takes the section picked: not while a dialog or a tool is open.
pub(crate) fn deletable(app: &SolveApp) -> bool {
    picked(app).is_some() && app.dialog.is_none() && app.tool.is_none() && !crate::drawing_workspace::active(app)
}

/// Delete, as its row's menu has it: the section picked goes. Whether one was.
pub(crate) fn delete_picked(app: &mut SolveApp) -> bool {
    if !deletable(app) {
        return false;
    }
    match picked(app).cloned() {
        Some(Section::Plane(id)) => drop(app.run("inspect.section", json!({ "remove": id }))),
        Some(Section::Saved(name)) => crate::browser::delete_saved_section(app, &name),
        None => return false,
    }
    true
}

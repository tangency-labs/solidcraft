//! Sheet view identities and opening policy. Authored drawings stay in the document.
use crate::SolveApp;
use solidcraft_engine::doc::ids;
use solidcraft_views::{DesignView, ViewKind};

pub(crate) fn subject(drawing: u64, sheet: u64) -> String {
    format!("{}/{}", ids::encode(drawing), ids::encode(sheet))
}

pub(crate) fn resolve_for_session(session: &solidcraft_engine::Session, subject: Option<&str>) -> Option<(u64, u64)> {
    let subject = subject?;
    if let Some((drawing, sheet)) = subject.split_once('/') {
        let (drawing, sheet) = (ids::decode(drawing)?, ids::decode(sheet)?);
        return session.doc.drawing(drawing)?.sheets.iter().any(|record| record.id == sheet).then_some((drawing, sheet));
    }
    let sheet = ids::decode(subject)?;
    let mut owners = session.doc.drawings.iter().filter(|drawing| drawing.sheets.iter().any(|record| record.id == sheet));
    let owner = owners.next()?;
    owners.next().is_none().then_some((owner.id, sheet))
}

/// Whether a Sheet view's subject names a sheet the design no longer has: deleted, not merely
/// ambiguous (that stays an error to show). Subjects that are not sheet ids never count.
fn gone(session: &solidcraft_engine::Session, view: &DesignView) -> bool {
    if view.kind != ViewKind::Sheet {
        return false;
    }
    let Some(subject) = view.subject.as_deref() else { return false };
    match subject.split_once('/') {
        Some((drawing, sheet)) => {
            ids::decode(drawing).is_some() && ids::decode(sheet).is_some() && resolve_for_session(session, Some(subject)).is_none()
        }
        None => ids::decode(subject).is_some_and(|sheet| !session.doc.drawings.iter().any(|drawing| drawing.sheets.iter().any(|s| s.id == sheet))),
    }
}

/// Close the Sheet views of sheets a command deleted, so the canvas falls back to a sheet that is
/// still there (the view to the left, as when any view closes) instead of showing a stale one.
pub(crate) fn drop_deleted(app: &mut SolveApp) {
    let doomed: Vec<u64> = app
        .docs
        .views
        .views()
        .iter()
        .chain(app.docs.views.windows().iter().flat_map(|window| window.views.views()))
        .filter(|view| gone(&app.session, view))
        .map(|view| view.id)
        .collect();
    if !doomed.is_empty() {
        crate::documents::change_views(app, |views| views.drop_views(|view| !doomed.contains(&view.id)));
    }
}

pub(crate) fn filter_selection(session: &solidcraft_engine::Session, owner: (u64, u64), picks: &mut Vec<solidcraft_engine::Sel>) {
    let on = session.doc.drawing(owner.0).map(|drawing| drawing.on_sheet(owner.1));
    picks.retain(|pick| match pick {
        solidcraft_engine::Sel::Drawing { drawing, object } => *drawing == owner.0 && on.as_ref().is_some_and(|on| on.contains(*object)),
        _ => true,
    });
}

/// Resolve an exact sheet identity, with an explicit error for deleted or ambiguous subjects.
pub(crate) fn resolve(app: &SolveApp, subject: Option<&str>) -> Result<(u64, u64), String> {
    if let Some(subject) = subject {
        if let Some((drawing, sheet)) = subject.split_once('/') {
            let drawing = ids::decode(drawing).ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())?;
            let sheet = ids::decode(sheet).ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())?;
            if app.session.doc.drawing(drawing).is_some_and(|record| record.sheets.iter().any(|record| record.id == sheet)) {
                return Ok((drawing, sheet));
            }
            return Err(tr!(app, "sheet_views.missing").to_owned());
        }
        let sheet = ids::decode(subject).ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())?;
        let mut owners = app.session.doc.drawings.iter().filter(|drawing| drawing.sheets.iter().any(|record| record.id == sheet));
        let owner = owners.next().ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())?;
        if owners.next().is_some() {
            return Err(tr!(app, "sheet_views.ambiguous").to_owned());
        }
        return Ok((owner.id, sheet));
    }
    app.session
        .open_drawing
        .and_then(|id| app.session.doc.drawing(id))
        .or_else(|| app.session.doc.drawings.first())
        .and_then(|drawing| drawing.sheets.first().map(|sheet| (drawing.id, sheet.id)))
        .ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())
}

/// Borrow a Sheet receiver without committing a selection or focus transition.
pub(crate) fn bind(app: &mut SolveApp, view: &DesignView) -> Result<(), String> {
    if view.kind != ViewKind::Sheet {
        return Ok(());
    }
    let (drawing, sheet) = resolve(app, view.subject.as_deref())?;
    crate::drawing_sheet_page::activate_view(app, view.id);
    app.session.open_drawing = Some(drawing);
    crate::drawing_sheet_page::select_sheet(app, sheet);
    Ok(())
}

/// Bind a real focus transition to its drawing receiver, without fitting or authoring anything.
pub(crate) fn focus(app: &mut SolveApp, view: &DesignView) -> Result<(), String> {
    if view.kind != ViewKind::Sheet {
        return Ok(());
    }
    bind(app, view)?;
    crate::drawing_workspace::focus_sheet_selection(app);
    Ok(())
}

/// Open beside the focused view, or focus this window's existing view of the sheet.
pub(crate) fn open_in(app: &mut SolveApp, drawing: u64, sheet: u64, new: bool) -> Result<u64, String> {
    let window = crate::view_windows::opening_window(app);
    crate::view_windows::with_strip(app, Some(window), |app| open_local(app, drawing, sheet, new, false))
}

/// [`open_in`] for a sheet sketch that needs a view of its own: the view shown stays, with the
/// Sheet in a card beside it, so starting the sketch doesn't take the person's view away.
pub(crate) fn open_beside(app: &mut SolveApp, drawing: u64, sheet: u64) -> Result<u64, String> {
    let window = crate::view_windows::opening_window(app);
    crate::view_windows::with_strip(app, Some(window), |app| open_local(app, drawing, sheet, false, true))
}

fn open_local(app: &mut SolveApp, drawing: u64, sheet: u64, new: bool, beside: bool) -> Result<u64, String> {
    let subject = subject(drawing, sheet);
    resolve(app, Some(&subject))?;
    if !new
        && let Some(id) = app
            .docs
            .views
            .views()
            .iter()
            .find(|view| view.kind == ViewKind::Sheet && resolve(app, view.subject.as_deref()) == Ok((drawing, sheet)))
            .map(|view| view.id)
    {
        crate::view_windows::focus_view(app, id, None)?;
        return Ok(id);
    }
    if (app.preferences.workspace_follows_view || app.preferences.design_sub_tab_sheets)
        && crate::view_windows::layout_views(app).len() >= solidcraft_views::MAX_VIEWS
    {
        return Err(tr!(app, "sheet_views.limit").to_owned());
    }
    let previous = app.docs.views.active().id;
    let tiled = app.docs.views.is_tiled();
    let window = app.view_windows.current_window();
    let reply = app.run("tab.view.open", serde_json::json!({"kind":"sheet","subject":subject,"reuse":false,"window":window}))?;
    let id = reply.get("id").and_then(serde_json::Value::as_u64).ok_or_else(|| tr!(app, "sheet_views.missing").to_owned())?;
    // Drawing keeps the whole free sheet area (docs/design/drawing-ui D05, D07, D22): a new
    // Sheet becomes the view shown. Only where the person has tiled views does the existing
    // ground keep its place, with the Sheet in a neighbouring card.
    if previous != id && (tiled || beside) && app.docs.views.get(previous).is_some_and(|view| view.kind.can_tile()) {
        crate::documents::view_activate(app, previous);
        crate::documents::change_views(app, |views| {
            let mut next = views.clone();
            let placed = next.fill_empty(0, id) || next.show_beside(id, solidcraft_views::Edge::Right);
            let placed = placed || {
                let park = next
                    .tiles()
                    .filter(|tiles| tiles.len() >= solidcraft_views::MAX_TILES)
                    .and_then(|tiles| tiles.views().into_iter().rev().find(|other| *other != previous && *other != solidcraft_views::EMPTY));
                park.is_some_and(|park| next.unshow(park) && next.show_beside(id, solidcraft_views::Edge::Right))
            };
            if placed {
                *views = next;
            }
        });
        crate::view_windows::focus_view(app, id, None)?;
    } else if previous != id {
        crate::view_windows::focus_view(app, id, None)?;
    }
    Ok(id)
}

/// Window effects of `drawing.close` (#31548): the drawing's Sheet views go with the close, so
/// its focused tab cannot bind the closed drawing open again (`bind`) and leave Drawing's undo
/// refusing the model's steps. New drawing… keeps them: it sets `return_to` to show its setup
/// page in place of the focused Sheet, so those views are not this close's.
pub(crate) fn command_closed(app: &mut SolveApp, reply: &serde_json::Value) {
    if let Some(closed) = reply.get("closed").and_then(serde_json::Value::as_str).and_then(ids::decode) {
        close_views(app, closed);
    }
}

/// [`command_closed`] for the drawing `closed`.
fn close_views(app: &mut SolveApp, closed: u64) {
    if !app.preferences.design_sub_tab_sheets {
        return; // the close's mirror of [`command_opened`]: sheet views the design manages itself
    }
    if app.drawing_workspace.return_to == Some(closed) {
        return;
    }
    let doomed: Vec<u64> = app
        .docs
        .views
        .views()
        .iter()
        .chain(app.docs.views.windows().iter().flat_map(|window| window.views.views()))
        .filter(|view| owned_by(&app.session, view, closed))
        .map(|view| view.id)
        .collect();
    if doomed.is_empty() {
        return; // no view of this drawing is open
    }
    crate::documents::change_views(app, |views| views.drop_views(|view| !doomed.contains(&view.id)));
}

/// Whether a view is a Sheet view of this drawing.
fn owned_by(session: &solidcraft_engine::Session, view: &DesignView, drawing: u64) -> bool {
    view.kind == ViewKind::Sheet && resolve_for_session(session, view.subject.as_deref()).is_some_and(|(owner, _)| owner == drawing)
}

/// Window effects of public drawing commands. Headless Session execution has no UI effects.
pub(crate) fn command_opened(app: &mut SolveApp, id: &str, reply: &serde_json::Value) {
    // A drawing opened or made by any path ends New drawing…'s setup page: the drawing it left is
    // no longer the one to go back to, and a later close must take the views (#31733).
    if matches!(id, "drawing.open" | "drawing.create") {
        app.drawing_workspace.return_to = None;
    }
    if id == "drawing.create"
        && let Some(made) = app.session.open_drawing
    {
        app.drawing_workspace.projection_seen.insert((app.session.uid, made));
    }
    if !matches!(id, "drawing.open" | "drawing.create" | "drawing.sheet.add") {
        return;
    }
    let drawing =
        if id == "drawing.sheet.add" { app.session.open_drawing } else { reply.get("id").and_then(serde_json::Value::as_str).and_then(ids::decode) };
    let sheet = if id == "drawing.sheet.add" {
        reply.get("sheet")
    } else {
        reply.get("sheets").and_then(|sheets| sheets.get(0)).and_then(|sheet| sheet.get("id"))
    }
    .and_then(serde_json::Value::as_str)
    .and_then(ids::decode);
    if let Some((drawing, sheet)) = drawing.zip(sheet) {
        show_sheet(app, drawing, sheet);
    }
}

/// [`command_opened`]'s view of `sheet` of `drawing`.
fn show_sheet(app: &mut SolveApp, drawing: u64, sheet: u64) {
    if !app.preferences.design_sub_tab_sheets {
        return;
    }
    if let Err(error) = open_in(app, drawing, sheet, false) {
        app.set_status(error, true);
    }
}

/// The window effects of the drawing commands an accepted plugin run called (#35874): its
/// `drawing_steps`, in call order, as for the same commands sent directly. The window shows what
/// the run left: no sheet of a drawing a later step closed, nor one the run deleted.
pub(crate) fn plugin_steps(app: &mut SolveApp, reply: &serde_json::Value) {
    let Some(steps) = reply.get("drawing_steps").and_then(serde_json::Value::as_array) else { return };
    let id = |step: &serde_json::Value, key: &str| step.get(key).and_then(serde_json::Value::as_str).and_then(ids::decode);
    for (k, step) in steps.iter().enumerate() {
        let command = command_of(step);
        let Some(drawing) = id(step, "drawing") else { continue };
        if command == "drawing.close" {
            close_views(app, drawing);
            continue;
        }
        if matches!(command, "drawing.open" | "drawing.create") {
            app.drawing_workspace.return_to = None;
        }
        if command == "drawing.create" {
            app.drawing_workspace.projection_seen.insert((app.session.uid, drawing));
        }
        let closed_later = steps[k + 1..].iter().any(|later| command_of(later) == "drawing.close" && id(later, "drawing") == Some(drawing));
        let Some(sheet) = id(step, "sheet") else { continue };
        let kept = app.session.doc.drawing(drawing).is_some_and(|d| d.sheets.iter().any(|s| s.id == sheet));
        if kept && !closed_later {
            show_sheet(app, drawing, sheet);
        }
    }
}

/// The command of a step of [`plugin_steps`]; empty when it names none.
fn command_of(step: &serde_json::Value) -> &str {
    step.get("command").and_then(serde_json::Value::as_str).unwrap_or_default()
}

pub(crate) fn menu_entries(app: &SolveApp) -> Vec<(String, String)> {
    app.session
        .doc
        .drawings
        .iter()
        .flat_map(|drawing| {
            drawing.sheets.iter().map(|sheet| {
                let name = crate::i18n::tr_sheet_name(&sheet.name);
                (format!("sheet.open:{}", subject(drawing.id, sheet.id)), format!("{} · {name}", drawing.name))
            })
        })
        .collect()
}

pub(crate) fn menu_action(app: &mut SolveApp, action: &str) -> bool {
    if action == "sheet.new" {
        if let Err(error) = crate::drawing_workspace::new_sheet_from_view_menu(app) {
            app.set_status(error, true);
        }
        return true;
    }
    let Some(subject) = action.strip_prefix("sheet.open:") else { return false };
    let result = resolve(app, Some(subject)).and_then(|(drawing, sheet)| open_in(app, drawing, sheet, false));
    if let Err(error) = result {
        app.set_status(error, true);
    }
    true
}

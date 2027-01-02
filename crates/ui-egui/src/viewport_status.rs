//! Thin presentation adapter: persistent effects and activation order belong to the session.
use crate::ui_intent::{Arg, MessageId, Node, Text};
use crate::{
    SolveApp,
    ui_kit::{self, StatusAction, StatusItem, StatusKind},
};
use cad_geom::det::DetMath;
use solidcraft_engine::schema::surface_analysis::ZebraPattern;
use solidcraft_engine::status_items::{StatusId, StatusItem as Effect, StatusSetting};

/// An Isolate is in effect and no navigation bar shows an Isolate slot for it (the bar has none,
/// or the bar is hidden), so a status pill does (#8120).
pub(crate) fn isolate_pill(app: &SolveApp) -> bool {
    let on_bar = app.ui.show_navigation_bar && app.preferences.navigation_bar.slots.iter().any(|id| id == "isolate");
    app.session.visibility.before_isolate.is_some() && !on_bar
}

fn allowed(app: &SolveApp) -> Vec<StatusId> {
    let mut ids = Vec::new();
    if isolate_pill(app) {
        ids.push(StatusId::Isolate);
    }
    if app.session.visibility.swapped {
        ids.push(StatusId::SwappedVisibility);
    }
    if app.preferences.viewport_analysis_status {
        ids.extend([StatusId::SurfaceAnalysis, StatusId::Continuity, StatusId::ControlNet]);
    }
    if app.preferences.viewport_section_status {
        ids.push(StatusId::Section);
    }
    ids
}

/// Whether a pill shows whatever the analysis and section preferences say: it tells why parts of
/// the design are not on screen.
fn visibility_pill(app: &SolveApp) -> bool {
    isolate_pill(app) || app.session.visibility.swapped
}

/// The effects Escape may end: what an Isolate or a swap hides never comes back by Escape.
fn eligible(app: &SolveApp) -> Vec<StatusId> {
    app.session
        .status_items()
        .iter()
        .filter(|effect| !matches!(effect.id, StatusId::Isolate | StatusId::SwappedVisibility) && presentation(app, effect).is_some())
        .map(|effect| effect.id)
        .collect()
}

pub(crate) fn enabled(app: &SolveApp) -> bool {
    app.preferences.viewport_analysis_status || app.preferences.viewport_section_status
}

/// Canonical plane coordinates: reversing the clipping side never reverses the offset.
/// Axis planes use world coordinates; other planes use signed distance to the origin.
pub(crate) fn section_coordinates(origin: [f64; 3], normal: [f64; 3]) -> Option<(Option<&'static str>, f64, [f64; 3])> {
    let scale = normal.iter().fold(0.0_f64, |a, b| a.max(b.abs()));
    if !normal.iter().chain(origin.iter()).all(|v| v.is_finite()) || !scale.is_finite() || scale == 0.0 {
        return None;
    }
    let scaled = normal.map(|n| n / scale);
    let length = scaled.iter().map(|n| n * n).sum::<f64>().sqrt();
    let mut n = scaled.map(|n| n / length);
    if n.iter().find(|v| v.abs() > 1e-8).is_some_and(|v| *v < 0.0) {
        n = n.map(|v| -v);
    }
    for (i, axis) in ["X", "Y", "Z"].into_iter().enumerate() {
        if n.iter().enumerate().all(|(j, v)| (*v - if i == j { 1.0 } else { 0.0 }).abs() < 1e-8) {
            return Some((Some(axis), *origin.get(i)?, n));
        }
    }
    let distance = origin.iter().zip(n).map(|(o, n)| o * n).sum::<f64>();
    distance.is_finite().then_some((None, distance, n))
}

/// The chip: the origin plane's axis and the distance, and its X / Y Angle once it is turned.
pub(crate) fn section_setting(app: &SolveApp, origin: [f64; 3], normal: [f64; 3]) -> Option<String> {
    let (_, offset, n) = section_coordinates(origin, normal)?;
    let (i, [a, b]) = section_turn(n)?;
    let mut text = format!("{} · {}", ["X", "Y", "Z"][i], crate::prefs::show_mm(app, offset, 1));
    if a != 0.0 || b != 0.0 {
        text = format!("{text} · {}° / {}°", short_angle(a), short_angle(b));
    }
    Some(text)
}

/// An angle to a tenth of a degree, without a trailing ".0".
pub(crate) fn short_angle(deg: f64) -> String {
    let s = format!("{deg:.1}");
    let s = s.strip_suffix(".0").unwrap_or(&s);
    if s == "-0" { "0".into() } else { s.into() }
}

/// The origin plane a normal is nearest ("YZ" for X, "XZ" for Y, "XY" for Z) and the X and Y
/// Angle in degrees that turn that plane to it, as the Section Analysis dialog sets them.
pub(crate) fn section_turn(normal: [f64; 3]) -> Option<(usize, [f64; 2])> {
    let len = normal.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !len.is_finite() || len == 0.0 {
        return None;
    }
    let n = normal.map(|v| v / len);
    let i = (0..3).max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs()))?;
    let (x, y, n0) = origin_frame(i)?;
    let dot = |u: [f64; 3]| solidcraft_kernel::affine::distance_along([0.0; 3], u, n);
    let s = dot(n0).signum();
    let (cx, cy, cz) = (s * dot(x), s * dot(y), s * dot(n0));
    // Rounded to a hundredth of a degree, so a plane on its origin plane reads 0° and not 1e-14°.
    let deg = |r: f64| (r.to_degrees() * 100.0).round() / 100.0 + 0.0;
    // X Angle: the turn from the origin plane's normal towards -y, as the kernel measures it
    // (counter-clockwise, folded into a half turn either way).
    use solidcraft_kernel::api::Vec2;
    let a = solidcraft_kernel::affine::counterclockwise_sweep(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(cz, -cy)).unwrap_or(0.0);
    let a = if a > std::f64::consts::PI { a - std::f64::consts::TAU } else { a };
    Some((i, [deg(a), deg(cx.clamp(-1.0, 1.0).det_asin())]))
}

/// The x, y and normal of origin plane `i` (0 "YZ", 1 "XZ", 2 "XY").
pub(crate) fn origin_frame(i: usize) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    let p = solidcraft_kernel::api::Plane::named(["YZ", "XZ", "XY"].get(i)?)?;
    let (x, y) = ([p.x.x, p.x.y, p.x.z], [p.y.x, p.y.y, p.y.z]);
    Some((x, y, [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]]))
}

/// The normal of origin plane `i` turned by X Angle `turn[0]` and Y Angle `turn[1]` (degrees).
pub(crate) fn turned_normal(i: usize, turn: [f64; 2]) -> Option<[f64; 3]> {
    let (x, y, n0) = origin_frame(i)?;
    let (a, b) = (turn[0].to_radians(), turn[1].to_radians());
    Some(std::array::from_fn(|k| x[k] * b.det_sin() - y[k] * a.det_sin() * b.det_cos() + n0[k] * a.det_cos() * b.det_cos()))
}

pub(crate) fn identity(effect: &Effect) -> String {
    format!("{:?}:{}", effect.id, effect.command)
}

pub(crate) fn direction(value: [f64; 3]) -> String {
    for (axis, vector) in [("X", [1.0, 0.0, 0.0]), ("Y", [0.0, 1.0, 0.0]), ("Z", [0.0, 0.0, 1.0])] {
        if value.iter().zip(vector).all(|(a, b)| (*a - b).abs() < 1e-8) {
            return axis.into();
        }
        if value.iter().zip(vector).all(|(a, b)| (*a + b).abs() < 1e-8) {
            return format!("−{axis}");
        }
    }
    let [x, y, z] = value;
    format!("({x:.2}, {y:.2}, {z:.2})")
}

pub(crate) fn presentation(app: &SolveApp, effect: &Effect) -> Option<StatusItem> {
    let (node, controls) = description(app, effect)?;
    controls.item(node)
}

fn description(app: &SolveApp, effect: &Effect) -> Option<(Node, StatusControls)> {
    let formatted = |key: &str, arg: &str, value: String| Text::Msg { id: MessageId(key.into()), args: [(arg.into(), Arg::Text(value))].into() };
    if !allowed(app).contains(&effect.id) {
        return None;
    }
    let command = solidcraft_engine::find_command(&effect.command)?;
    let setting = match effect.setting {
        StatusSetting::Zebra { stripes, pattern, .. } => {
            let text = match pattern {
                ZebraPattern::Reflection => "ui.viewport_status_stripes",
                ZebraPattern::Isophote => "ui.viewport_status_isophotes",
            };
            formatted(text, "count", stripes.to_string())
        }
        StatusSetting::Draft { pull, angle_deg } | StatusSetting::Overhang { direction: pull, angle_deg, .. } => {
            Text::User(format!("{} · {angle_deg}°", direction(pull)))
        }
        StatusSetting::Environment | StatusSetting::SwappedVisibility => Text::User(String::new()),
        StatusSetting::Accessibility { direction: from } => formatted("ui.viewport_status_from", "direction", direction(from)),
        StatusSetting::Curvature { radius_mm } => Text::User(format!("R {}", crate::prefs::show_mm(app, radius_mm, 1))),
        StatusSetting::Thickness { min_mm, max_mm, .. } => Text::User(match max_mm {
            Some(max) => format!("{} … {}", crate::prefs::show_mm(app, min_mm, 1), crate::prefs::show_mm(app, max, 1)),
            None => format!("≥ {}", crate::prefs::show_mm(app, min_mm, 1)),
        }),
        StatusSetting::Continuity { edge_count } => formatted("ui.viewport_status_edges", "count", edge_count.to_string()),
        StatusSetting::Section { origin_mm, normal, .. } => Text::User(section_setting(app, origin_mm, normal)?),
        StatusSetting::Isolate { hidden } => formatted("ui.viewport_status_hidden", "count", hidden.to_string()),
        StatusSetting::ControlNet { face_count } => formatted("ui.viewport_status_faces", "count", face_count.to_string()),
    };
    let id = identity(effect);
    let name = if effect.id == StatusId::Isolate {
        Text::Msg { id: MessageId("ui.isolation".into()), args: Default::default() }
    } else {
        Text::User(crate::toolbar::persistent_button_name(app, command))
    };
    let node = crate::modules::viewport_overlay::status_node(&id, name, setting, false, false)?;
    Some((
        node,
        StatusControls {
            id,
            kind: StatusKind::Mode,
            has_key: if app.preferences.viewport_status_details { effect.has_details() } else { effect.has_key },
            editable: if app.preferences.viewport_status_details { effect.has_details() } else { effect.id == StatusId::Section },
            // Escape never ends an isolation or a swap; their own keys do (#8120).
            clear_key: match effect.id {
                StatusId::Isolate => crate::keymap::display_for(app, "browser.unisolate"),
                StatusId::SwappedVisibility => crate::keymap::display_for(app, "browser.swap_visibility"),
                _ => None,
            },
        },
    ))
}

fn clear(app: &mut SolveApp, effect: &Effect) {
    // Closing the section hides its planes (the Analysis folder's eye), keeping them in the
    // browser to show or edit again; the folder's menu turns the section off for good.
    let (command, params) = if effect.id == StatusId::Section {
        ("inspect.section", serde_json::json!({"folder": false}))
    } else if effect.id == StatusId::SwappedVisibility {
        // It judges the Origin by what the view shows, as its key and menu item do.
        (&*effect.clear.command, serde_json::json!({"clear": effect.clear.params.clear, "origin_shown": app.origin_shown()}))
    } else {
        (&*effect.clear.command, serde_json::json!({"clear": effect.clear.params.clear}))
    };
    if let Err(error) = app.run(command, params) {
        app.set_status(error, true);
    }
}

pub(crate) fn has_effect(app: &SolveApp) -> bool {
    app.session.newest_status_item(&eligible(app)).is_some()
}

/// Whether an idle Escape is this row's: an open key card always is; an analysis or section
/// only with the `escape_closes_analyses` preference (off by default, so Escape keeps them).
pub(crate) fn owns_escape(app: &SolveApp) -> bool {
    app.viewport_status.open_key.is_some() || (app.preferences.escape_closes_analyses && has_effect(app))
}

/// Called only after existing Escape owners have yielded. A repeat cannot cascade clears.
pub(crate) fn escape(app: &mut SolveApp, repeat: bool) -> bool {
    if repeat {
        return owns_escape(app);
    }
    if let Some(open) = app.viewport_status.open_key.clone()
        && app.session.status_items().iter().any(|effect| presentation(app, effect).is_some_and(|item| item.has_key && item.id == open))
    {
        app.viewport_status.close_details();
        return true;
    }
    if !app.preferences.escape_closes_analyses {
        return false;
    }
    if let Some(effect) = app.session.newest_status_item(&eligible(app)) {
        clear(app, &effect);
        return true;
    }
    false
}

/// Reconcile before shortcut routing so a vanished native popup cannot own Escape invisibly.
pub(crate) fn reconcile(app: &mut SolveApp, ctx: &egui::Context) {
    app.viewport_status.reconcile_session(ctx, app.session.uid);
    // A visible native field must retain focus through a completed input frame before
    // consuming the request; hidden Area measurement is not a focus acknowledgement.
    if ui_kit::details_field_owns_focus(ctx) || ui_kit::details_control_owns_focus(ctx) {
        app.viewport_status.focus_field = None;
    }
    if app.viewport_status.live_details != app.preferences.viewport_status_details && app.viewport_status.open_key.is_some() {
        ui_kit::dismiss_details_popups(ctx);
        if ui_kit::details_field_owns_focus(ctx) || ui_kit::details_control_owns_focus(ctx) {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
        app.viewport_status.open_key = None;
        app.viewport_status.focus_field = None;
    }
    app.viewport_status.live_details = app.preferences.viewport_status_details;
    let items: Vec<_> = app.session.status_items().iter().filter_map(|effect| presentation(app, effect)).collect();
    if app.viewport_status.open_key.as_ref().is_some_and(|open| !items.iter().any(|item| item.has_key && &item.id == open)) {
        ui_kit::dismiss_details_popups(ctx);
        if ui_kit::details_field_owns_focus(ctx) || ui_kit::details_control_owns_focus(ctx) {
            ctx.memory_mut(|memory| {
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
        }
        app.viewport_status.open_key = None;
        app.viewport_status.focus_field = None;
    }
    let members =
        if app.preferences.viewport_status_summary && items.len() >= 3 { items.into_iter().map(|item| item.id).collect() } else { Vec::new() };
    app.viewport_status.reconcile_summary(ctx, members);
    // The popup is a separate foreground host: the badge's Background layer cannot
    // shield it. Tools deliberately remain eligible for their existing row actions.
    // A command dialog dismisses a popup open when it starts, but is no higher owner afterwards:
    // a popup the user opens while it is open sits beside it and edits live (#25927).
    let dialog_started = app.dialog.is_some() && !app.viewport_status.dialog_open;
    app.viewport_status.dialog_open = app.dialog.is_some();
    if dialog_started {
        app.viewport_status.close_details();
    }
    let higher_owner = app.prefs_window.shell.open
        || dialog_started
        || app.keymap.open
        || app.ui.palette_open
        || ctx.memory(|memory| memory.top_modal_layer().is_some());
    app.viewport_status.suspend_summary(ctx, higher_owner);
}

type StatusControls = ui_kit::present::viewport_overlay::StatusControls;

pub(crate) fn describe_item(item: &StatusItem, fixture: bool) -> Option<(crate::ui_intent::Node, StatusControls)> {
    let node = crate::modules::viewport_overlay::status_node(
        &item.id,
        Text::User(item.name.clone()),
        Text::User(item.setting.clone()),
        item.kind == StatusKind::Attention,
        fixture,
    )?;
    Some((
        node,
        StatusControls { id: item.id.clone(), kind: item.kind, has_key: item.has_key, editable: item.editable, clear_key: item.clear_key.clone() },
    ))
}

pub(crate) fn described(app: &SolveApp) -> Vec<crate::ui_intent::Node> {
    app.session.status_items().iter().filter_map(|effect| description(app, effect).map(|(node, _)| node)).collect()
}

/// `free` without the sides where one of `panels` would lie under the statuses, a row of twice
/// `half` centred at its top. All of `free` when nothing would be left.
pub(crate) fn beside_panels(free: egui::Rect, half: f32, panels: &[egui::Rect]) -> egui::Rect {
    let t = solidcraft_theme::Tokens::get();
    let mut room = free;
    // Room taken on one side moves the row towards the panels on the other.
    for panel in panels.iter().chain(panels) {
        let middle = egui::pos2(room.center().x, room.top() + t.space_8 + t.control_height / 2.0);
        let row = egui::Rect::from_center_size(middle, egui::vec2(half * 2.0, t.control_height));
        if !row.expand(t.space_8).intersects(*panel) {
            continue;
        }
        if panel.center().x < free.center().x {
            room.min.x = room.left().max(panel.right() + t.space_8);
        } else {
            room.max.x = room.right().min(panel.left() - t.space_8);
        }
    }
    if room.is_positive() { room } else { free }
}

pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context, viewport: egui::Rect) {
    reconcile(app, ctx);
    // The Isolate and swap pills show with the analysis and section statuses off too; only they then.
    if !enabled(app) && !visibility_pill(app) {
        app.viewport_status.open_key = None;
        return;
    }
    let effects = app.session.status_items();
    let items: Vec<_> = effects.iter().filter_map(|effect| description(app, effect)).collect();
    if items.is_empty() {
        app.viewport_status = Default::default();
        return;
    }
    let content = crate::shell::content_rect(app, viewport);
    if !content.is_finite() || !content.is_positive() {
        return;
    }
    let mut free = crate::shell::workspace_content(app, content);
    for card in &app.shell.cards {
        free.min.y = free.top().max(card.bottom()).min(free.bottom());
    }
    if let Some(layout) = &app.viewport.layout
        && layout.axis_view.is_positive()
        && app.preferences.navigator_position.is_top()
    {
        if app.preferences.navigator_position.is_left() {
            free.min.x = free.left().max(layout.axis_view.right()).min(free.right());
        } else {
            free.max.x = free.right().min(layout.axis_view.left()).max(free.left());
        }
    }
    if !free.is_finite() || !free.is_positive() {
        return;
    }
    // Before the statuses are first drawn their width is unknown, so any of the row counts.
    let summary = app.preferences.viewport_status_summary && items.len() >= 3;
    let half = ui_kit::viewport_status_width(ctx, summary).unwrap_or(free.width()) / 2.0;
    // The panels beside the view, such as the Browser, keep their buttons free: statuses that would
    // cover them stand in the room between the panels (#44905).
    free = beside_panels(free, half, &crate::shell::side_panels(app));
    // A navigation bar on the top edge keeps its place, and statuses that would cover it go under
    // it (#28996).
    if let Some(bar) = app.viewport.layout.as_ref().map(|layout| layout.navigation) {
        let reach = egui::Rangef::new(free.center().x - half, free.center().x + half);
        if bar.is_positive() && bar.center().y < free.center().y && bar.x_range().intersects(reach) {
            free.min.y = free.top().max(bar.bottom()).min(free.bottom());
        }
    }
    let modern = app.preferences.viewport_status_details;
    let descriptions: Vec<_> = effects
        .iter()
        .filter_map(|effect| {
            presentation(app, effect).map(|item| {
                let details =
                    if modern { crate::viewport_details::description(app, effect) } else { crate::viewport_details::legacy_description(app) };
                (item.id, details)
            })
        })
        .collect();
    if let Some(field) = app.viewport_status.focus_field.as_deref()
        && !descriptions.iter().any(|(owner, details)| {
            Some(owner.as_str()) == app.viewport_status.open_key.as_deref()
                && details.settings.iter().any(|setting| setting.id == field && setting.enabled)
        })
    {
        app.viewport_status.focus_field = None;
    }
    let focus = app.viewport_status.focus_field.clone();
    let session_uid = app.session.uid;
    let mut edits = Vec::new();
    // Down to the navigation bar, when that stands at the bottom.
    let navigation = app.viewport.layout.as_ref().map(|layout| layout.navigation);
    let floor =
        navigation.filter(|bar| bar.is_positive() && bar.center().y > free.center().y).map_or(free.bottom(), |bar| bar.top().min(free.bottom()));
    let key_contents = |ui: &mut egui::Ui, id: &str| {
        if let Some((_, description)) = descriptions.iter().find(|(owner, _)| owner == id) {
            // A list of findings or values can be long and scrolls in part of the view. Settings and a
            // colour key are short, and a key cut off leaves a colour unexplained (#39158): they get
            // the room below the pill, less the card's lower margin and a gap.
            let listed = !description.findings.is_empty() || !description.readout.is_empty();
            let below = floor - ui.cursor().top() - solidcraft_theme::Tokens::get().space_24;
            // (in a very low window some of the card shows, over the navigation bar if it must)
            let max_height = if listed { free.height() * 0.6 } else { below.max(free.height() * 0.3) };
            ui.push_id(session_uid, |ui| {
                edits.extend(ui_kit::details(ui, id, description, max_height, focus.as_deref()).into_iter().map(|event| (id.to_owned(), event)));
            });
        }
    };
    let newest = app.session.newest_status_item(&eligible(app)).map(|effect| identity(&effect));
    let actions = ui_kit::present::viewport_overlay::row(
        ctx,
        free,
        items,
        summary.then(|| newest.as_deref().unwrap_or_default()),
        &mut app.viewport_status,
        key_contents,
    );
    dispatch(app, actions);
    for (owner, event) in edits {
        crate::viewport_details::dispatch(app, ctx, &owner, event);
    }
}

/// Resolve requests against current represented effects, never a menu-open snapshot.
pub(crate) fn dispatch(app: &mut SolveApp, actions: Vec<StatusAction>) {
    for action in actions {
        let effects: Vec<_> = app.session.status_items().into_iter().filter(|effect| presentation(app, effect).is_some()).collect();
        match action {
            StatusAction::ClearAll => {
                for effect in effects {
                    clear(app, &effect);
                }
                app.viewport_status.open_key = None;
            }
            StatusAction::Clear(id) => {
                if let Some(effect) = effects.iter().find(|effect| identity(effect) == id) {
                    clear(app, effect);
                    app.viewport_status.open_key = None;
                }
            }
            StatusAction::Edit(id) => {
                if app.preferences.viewport_status_details {
                    if let Some(effect) = effects.iter().find(|effect| identity(effect) == id) {
                        // Beside an open command dialog the popup leaves its focus alone.
                        app.viewport_status.focus_field = app.dialog.is_none().then(|| crate::viewport_details::primary(effect).into());
                        app.viewport_status.open_key = Some(id);
                    }
                } else if effects.iter().any(|effect| effect.id == StatusId::Section && identity(effect) == id) {
                    // The plane the setting shows: the first on show.
                    let shown = app.session.section.first().map(|c| c.id);
                    crate::dialogs::edit_section_plane(app, shown);
                }
            }
        }
    }
}

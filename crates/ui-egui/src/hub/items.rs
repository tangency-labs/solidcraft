//! The Hub panel's list: a project's folders and files in each of the four views, on their way to
//! their places when the view, the folder or the search changes.

use std::collections::HashMap;
use std::time::SystemTime;

use egui::{Align2, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

use super::tree::{Form, Format, Kind, Node, Sync};
use super::{Act, HubState, View, animated, details, name_error, name_field};
use crate::SolveApp;
use crate::ui_kit::{self, FileRow, Item, Menu, PartCard, PartCardSize, PartFace, PreviewArt, SyncState};

/// The room the list keeps clear on the right for its scroll bar.
pub(super) const SCROLL_BAR: f32 = 10.0;

/// Seconds: an item's move to its place, the delay between one item and the next (up to
/// [`STAGGERED`] of them), and how long a new item stays lit.
const MOVE_S: f32 = 0.26;
const STAGGER_S: f32 = 0.016;
const STAGGERED: usize = 14;
const FLASH_S: f32 = 1.4;

/// What an item needs to be drawn, whichever view draws it.
struct Face {
    art: Option<PreviewArt>,
    selected: bool,
    /// Being opened.
    busy: bool,
    renaming: bool,
    /// Where a search found it, else what a folder holds, or when a file was saved.
    detail: String,
    /// Why it can't be put in the open design; `None` when it can.
    no_insert: Option<String>,
}

pub(super) fn show(app: &mut SolveApp, hub: &mut HubState, ui: &mut Ui, now: f64) -> Option<Act> {
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    if hub.motion.as_ref().is_some_and(|m| (now - m.start) as f32 > MOVE_S + STAGGER_S * STAGGERED as f32) || !animated(&ctx) {
        hub.motion = None;
    }
    if hub.flash.is_some_and(|(_, at)| (now - at) as f32 > FLASH_S) {
        hub.flash = None;
    }
    let width = (ui.available_width() - SCROLL_BAR).max(1.0);
    let (places, height) = hub.layout(width);
    if places.is_empty() {
        nothing_here(hub, ui);
        hub.places.clear();
        hub.details = None;
        return None;
    }
    let view = hub.shown_view();
    let mut act = None;
    // The card hangs from its item: with the item out of sight (scrolled away, moved by a reading,
    // left out by a search) it closes, so it doesn't keep Esc from the rest of the window.
    let mut anchored = false;
    // Each folder keeps its own scroll position; the tree has one for the whole hub.
    let salt = ("sc_hub_list", hub.active, hub.folder.filter(|_| view != View::Tree));
    egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show(ui, |ui| {
        let (list, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let mut drawn = HashMap::with_capacity(places.len());
        for (i, place) in places.iter().enumerate() {
            let (rect, opacity) = match &hub.motion {
                None => (place.rect, 1.0),
                Some(motion) => {
                    let late = i.min(STAGGERED) as f32 * STAGGER_S;
                    let p = solidcraft_theme::panel_motion_ease(((now - motion.start) as f32 - late) / MOVE_S);
                    match motion.from.get(&place.id) {
                        Some(from) => (from.lerp_towards(&place.rect, p), 1.0),
                        None => (place.rect.translate(vec2(motion.shift * (1.0 - p), 0.0)), p),
                    }
                }
            };
            drawn.insert(place.id, rect);
            let rect = rect.translate(list.min.to_vec2());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let Some(node) = hub.tree().and_then(|t| t.node(place.id)).cloned() else { continue };
            anchored |= hub.details.as_ref().is_some_and(|d| d.node == node.id);
            let face = face(app, hub, &node);
            let mut cell = ui.new_child(UiBuilder::new().id_salt(("sc_hub_item", hub.active, node.id)).max_rect(rect));
            cell.multiply_opacity(opacity);
            let asked = match view {
                View::Large => large_row(hub, &mut cell, rect, &node, &face),
                View::Compact => tree_row(hub, &mut cell, rect, &node, &face, 0, false, now),
                View::Grid => card(hub, &mut cell, rect, &node, &face),
                View::Tree => tree_row(hub, &mut cell, rect, &node, &face, place.depth, true, now),
            };
            act = act.take().or(asked);
            if let Some((_, at)) = hub.flash.filter(|(id, _)| *id == node.id) {
                let left = 1.0 - solidcraft_theme::panel_motion_ease((now - at) as f32 / FLASH_S);
                let ink = t.accent.gamma_multiply(left);
                cell.painter().rect(rect, t.radius_md, ink.gamma_multiply(0.22), Stroke::new(1.5, ink), StrokeKind::Inside);
            }
            crate::scenario::publish_target(&format!("hub:item:{}", node.name), rect.intersect(ui.clip_rect()));
        }
        hub.places = drawn;
    });
    if !anchored {
        hub.details = None;
    }
    act
}

fn face(app: &mut SolveApp, hub: &mut HubState, node: &Node) -> Face {
    let art = match node.kind {
        Kind::Design { .. } | Kind::Import { .. } => match hub.project().and_then(|p| p.local_path(&node.location)) {
            Some(path) => hub.picture(&path, node.modified),
            None => None,
        },
        Kind::Folder | Kind::Drawing | Kind::Package => None,
    };
    let detail = match hub.tree() {
        Some(tree) if hub.query().is_some() => {
            let names: Vec<&str> = tree.path(node.parent).into_iter().filter_map(|id| tree.node(id)).map(|n| n.name.as_str()).collect();
            if names.is_empty() { hub.name().to_string() } else { names.join(" › ") }
        }
        Some(tree) if node.is_folder() => match tree.files_in(node.id) {
            1 => tr!("hub.files_one").to_string(),
            n => tr!("hub.files", n = &n.to_string()),
        },
        _ => file_detail(hub, node),
    };
    let local = hub.project().and_then(|p| p.local_root()).is_some();
    let no_insert = match node.kind {
        Kind::Drawing | Kind::Package | Kind::Folder => Some(tr!("hub.insert_not_model").to_string()),
        _ if !local => Some(tr!("hub.insert_open_first").to_string()),
        _ if app.home.open => Some(tr!("hub.insert_needs_design").to_string()),
        _ => None,
    };
    Face {
        art,
        selected: hub.selected == Some(node.id),
        busy: hub.opening.as_ref().is_some_and(|o| o.location == node.location),
        renaming: hub.edit.as_ref().is_some_and(|e| e.node == Some(node.id)),
        detail,
        no_insert,
    }
}

/// A file's line under its name: its version, who saved it and when, where the source keeps
/// versions; else what the source knows of it and when it was saved.
fn file_detail(hub: &HubState, node: &Node) -> String {
    if hub.caps().versions
        && let Some(v) = node.latest()
    {
        return format!("v{} · {} · {}", v.number, author(&v.author), when(v.saved));
    }
    let mut parts: Vec<String> = Vec::new();
    if let Some(info) = &node.info {
        parts.extend([info.version.clone(), info.author.clone()].into_iter().filter(|p| !p.is_empty()));
    } else {
        parts.push(kind_name(node).to_string());
    }
    parts.push(when(node.modified));
    parts.retain(|p| !p.is_empty());
    parts.join(" · ")
}

/// An author's name, or the panel's word for the person using the app.
pub(super) fn author(name: &str) -> &str {
    if name.is_empty() { tr!("hub.you") } else { name }
}

/// When a file was saved, in words: a moment, minutes or hours ago, yesterday, or its date.
pub(super) fn when(time: Option<SystemTime>) -> String {
    let Some(secs) = time.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs()) else { return String::new() };
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(secs, |d| d.as_secs());
    let seconds = now.saturating_sub(secs);
    let (key, count) = match seconds {
        0..60 => return tr!("home.opened_just_now").to_string(),
        60..3600 => ("home.opened_minutes_ago", seconds / 60),
        3600..86400 => ("home.opened_hours_ago", seconds / 3600),
        86400..172800 => return tr!("home.yesterday").to_string(),
        _ => {
            let date = solidcraft_engine::crash::utc(secs);
            let date = date.split_once('T').map_or(date.as_str(), |(date, _)| date);
            let mut parts = date.rsplitn(3, '-');
            let day = parts.next().unwrap_or("").trim_start_matches('0');
            let month = solidcraft_ui_text::tr_by_id(&format!("home.month_{}", parts.next().unwrap_or(""))).to_string();
            return tr!("home.short_date", day = day, month = &month);
        }
    };
    solidcraft_ui_text::format(key, &[("count", &count.to_string())])
}

/// What a file is, in words.
pub(super) fn kind_name(node: &Node) -> &'static str {
    match node.kind {
        Kind::Design { form: Some(Form::Part) } => tr!("hub.kind_part"),
        Kind::Design { form: Some(Form::Assembly) } => tr!("hub.kind_assembly"),
        Kind::Design { form: Some(Form::Unified) } => tr!("hub.kind_unified"),
        Kind::Design { form: None } => tr!("hub.kind_design"),
        Kind::Drawing => tr!("hub.kind_drawing"),
        Kind::Import { format: Format::Step } => tr!("hub.kind_step"),
        Kind::Import { format: Format::Mesh } => tr!("hub.kind_mesh"),
        Kind::Package => tr!("hub.kind_package"),
        Kind::Folder => tr!("hub.kind_folder"),
    }
}

pub(super) fn kind_icon(node: &Node) -> &'static str {
    match node.kind {
        Kind::Design { form: Some(Form::Part) } => "body",
        Kind::Design { form: Some(Form::Assembly) } => "component",
        Kind::Design { form: Some(Form::Unified) | None } => "box",
        Kind::Drawing => "drawing_base_view",
        Kind::Import { .. } => "import",
        Kind::Package => "hub",
        Kind::Folder => "folder",
    }
}

/// The menu on an item's right button: what the project's source can do with it.
fn menu_items(hub: &HubState, node: &Node, face: &Face) -> Vec<Item> {
    let caps = hub.caps();
    let item = |id: &str, label: &str, icon: &str| Item::action(id, label, icon).alias(id);
    let read_only = (!caps.write).then(|| tr!("hub.read_only").to_string());
    let open_label = if node.kind == Kind::Package { tr!("hub.install") } else { tr!("hub.open") };
    let open = item("hub:menu_open", open_label, "open");
    let copy = item("hub:menu_copy", tr!("hub.copy"), "copy");
    let rename = item("hub:menu_rename", tr!("hub.rename"), "rename").off_because(read_only.clone());
    let delete = item("hub:menu_delete", tr!("hub.delete"), "delete").off_because(read_only.clone());
    if node.is_folder() {
        return vec![open, Item::sep(), copy, rename, Item::sep(), delete];
    }
    let mut items = vec![open];
    if node.is_model() {
        items.push(item("hub:menu_insert", tr!("hub.insert"), "import").off_because(face.no_insert.clone()));
    }
    items.push(item("hub:menu_details", tr!("hub.details"), "document_browser"));
    items.push(Item::sep());
    // Versioning is not connected yet: the entry is shown, off, until a source keeps versions.
    let versions = if !caps.versions {
        Some(tr!("hub.versions_soon").to_string())
    } else {
        (node.sync == Sync::ToReceive).then(|| tr!("hub.version_behind").to_string())
    };
    items.push(item("hub:menu_version", tr!("hub.new_version"), "save").off_because(versions));
    if matches!(node.kind, Kind::Design { .. }) && hub.project().and_then(|p| p.local_root()).is_some() {
        items.push(item("hub:menu_drawing", tr!("hub.create_drawing"), "drawing_base_view"));
    }
    items.extend([Item::sep(), copy, item("hub:menu_move", tr!("hub.move"), "move").off_because(read_only), rename, Item::sep(), delete]);
    items
}

fn picked(node: &Node, item: Option<Item>) -> Option<Act> {
    match item?.id.as_str() {
        "hub:menu_open" if node.is_folder() => Some(Act::Show(Some(node.id))),
        "hub:menu_open" => Some(Act::Open(node.id)),
        "hub:menu_insert" => Some(Act::Insert(node.id)),
        "hub:menu_details" => Some(Act::Details(node.id)),
        "hub:menu_drawing" => Some(Act::CreateDrawing(node.id)),
        "hub:menu_copy" => Some(Act::Carry(node.id, false)),
        "hub:menu_move" => Some(Act::Carry(node.id, true)),
        "hub:menu_rename" => Some(Act::Rename(node.id)),
        "hub:menu_delete" => Some(Act::Delete(node.id)),
        _ => None,
    }
}

/// What a click on an item asks for: a folder shows what it holds, a file is selected and a
/// double click opens it. The right button has the item's menu, and a design, STEP or mesh file on
/// this computer can be dragged into the view to insert it there.
fn clicks(hub: &HubState, response: &Response, node: &Node, face: &Face) -> Option<Act> {
    if node.is_model()
        && response.drag_started()
        && let Some(path) = hub.project().and_then(|p| p.local_path(&node.location))
    {
        egui::DragAndDrop::set_payload(&response.ctx, super::Dragged { path, name: node.name.clone() });
    }
    if let Some(act) = picked(node, Menu::context_items(response, &menu_items(hub, node, face))) {
        return Some(act);
    }
    if node.is_folder() {
        return response.clicked().then_some(Act::Show(Some(node.id)));
    }
    if response.double_clicked() {
        return Some(Act::Open(node.id));
    }
    response.clicked().then_some(Act::Select(node.id))
}

/// The button at the end of a design's row that opens the design's card.
fn arrow(hub: &mut HubState, ui: &mut Ui, item: Rect, rect: Rect, node: &Node) -> Option<Act> {
    // The kit's disclosure: right while the card is closed, down while it is open.
    let open = hub.details.as_ref().is_some_and(|d| d.node == node.id);
    let response = ui.push_id(("hub_details", node.id), |ui| ui_kit::disclosure_button_at(ui, rect, open, tr!("hub.details"))).inner;
    crate::scenario::publish_target(&format!("hub:more:{}", node.name), rect);
    // The click that closes the card is the button's: the card is not drawn to take it as well.
    if response.clicked() { Some(Act::Details(node.id)) } else { details::show(hub, &response, item, node) }
}

/// How a file stands with the project's storage, as the kit's mark at `centre`; `backed` sets it
/// on a disc, over a picture. Only a source that synchronises has marks; a file being opened has
/// the busy one.
fn sync_mark(hub: &HubState, ui: &Ui, centre: Pos2, node: &Node, face: &Face, backed: bool) {
    if node.is_folder() || !(face.busy || hub.caps().sync_remote) {
        return;
    }
    let (state, tip) = if face.busy {
        (SyncState::Busy, tr!("hub.syncing"))
    } else {
        match node.sync {
            Sync::Synced => (SyncState::Synced, tr!("hub.synced")),
            Sync::ToSend => (SyncState::ToSend, tr!("hub.to_send")),
            Sync::ToReceive => (SyncState::ToReceive, tr!("hub.to_receive")),
        }
    };
    ui_kit::sync_mark(ui, Id::unique(("sc_hub_mark", node.id)), centre, state, tip, backed);
}

/// The field that renames the item, in `rect`, with what is wrong with the name under it.
fn rename(hub: &mut HubState, ui: &mut Ui, rect: Rect) {
    let t = Tokens::get();
    let field = Rect::from_center_size(rect.center(), vec2(rect.width(), t.control_height));
    if let Some(error) = hub.edit.as_ref().and_then(|e| e.error) {
        let at = field.left_bottom() + vec2(0.0, t.space_2);
        ui.painter().text(at, Align2::LEFT_TOP, name_error(error), FontId::proportional(t.font_small), t.form_error);
    }
    name_field(hub, ui, field, "");
}

fn large_row(hub: &mut HubState, ui: &mut Ui, rect: Rect, node: &Node, face: &Face) -> Option<Act> {
    let t = Tokens::get();
    let folder = node.is_folder();
    let more = Rect::from_center_size(pos2(rect.right() - t.space_16, rect.center().y), Vec2::splat(t.form_close_size));
    let mark = pos2(more.left() - t.space_10, rect.center().y);
    let row = FileRow {
        name: if face.renaming { "" } else { &node.name },
        detail: &face.detail,
        folder,
        picture: face.art,
        icon: kind_icon(node),
        selected: face.selected,
        progress: None,
        trailing: if folder { 0.0 } else { rect.right() - mark.x },
        accent: accent(),
    };
    let out = ui_kit::file_row(ui, Id::unique(("sc_hub_row", hub.active, node.id)), rect, &row);
    let act = clicks(hub, &out.response, node, face);
    if face.renaming {
        rename(hub, ui, out.name);
    }
    sync_mark(hub, ui, mark, node, face, false);
    // A folder has only its right-click menu.
    let asked = if folder { None } else { arrow(hub, ui, rect, more, node) };
    act.or(asked)
}

fn card(hub: &mut HubState, ui: &mut Ui, rect: Rect, node: &Node, face: &Face) -> Option<Act> {
    let t = Tokens::get();
    let size = PartCardSize::Medium;
    let part = if node.is_folder() { PartFace::Folder { count: &face.detail } } else { PartFace::Part { picture: face.art, badge: None } };
    let shown = if face.renaming { "" } else { node.name.as_str() };
    let card = PartCard { name: shown, face: part, size, width: rect.width(), selected: face.selected, dragging: false, accent: accent() };
    let response = ui_kit::part_card(ui, card);
    let act = clicks(hub, &response, node, face);
    let picture = rect.with_max_y(rect.top() + size.picture());
    if face.renaming {
        rename(hub, ui, rect.with_min_y(picture.bottom()));
    }
    sync_mark(hub, ui, picture.right_top() + vec2(-t.space_12, t.space_12), node, face, true);
    if face.art.is_none() && !node.is_folder() {
        crate::icons::paint_icon(ui.painter(), Rect::from_center_size(picture.center(), Vec2::splat(56.0)), kind_icon(node), 1.0);
    }
    // The card's own arrow sits on the picture's bottom right corner, over a disc of the panel.
    let asked = if node.is_folder() {
        details::show(hub, &response, rect, node)
    } else {
        let side = t.form_close_size;
        let more = Rect::from_min_size(picture.right_bottom() - vec2(side + t.space_6, side + t.space_6), Vec2::splat(side));
        ui.painter().circle_filled(more.center(), side / 2.0, t.panel.gamma_multiply(0.85));
        arrow(hub, ui, rect, more, node)
    };
    act.or(asked)
}

/// A row of the compact list, or of the tree at `depth` (`tree`), where a folder folds.
fn tree_row(hub: &mut HubState, ui: &mut Ui, rect: Rect, node: &Node, face: &Face, depth: usize, tree: bool, now: f64) -> Option<Act> {
    let t = Tokens::get();
    let folder = node.is_folder();
    // A design's arrow ends the row, its sync mark just before it.
    let side = t.form_close_size.min(rect.height());
    let more = Rect::from_center_size(pos2(rect.right() - side / 2.0, rect.center().y), Vec2::splat(side));
    let mark = pos2(if folder { rect.right() } else { more.left() } - t.space_10, rect.center().y);
    let end = mark.x - t.space_10;
    let handle = format!("hub:{}", node.name);
    let secondary = if folder || hub.query().is_some() { face.detail.clone() } else { when(node.modified) };
    let row = ui_kit::Row {
        depth,
        compact: !tree,
        fold: (tree && folder).then(|| hub.unfolded.contains(&node.id)),
        icon: kind_icon(node),
        icon_ink: folder.then_some(accent().color),
        label: if face.renaming { "" } else { &node.name },
        handle: Some(&handle),
        name: true,
        // In the tree, the folder shown is where Upload and New folder put things.
        selected: face.selected || (tree && folder && hub.selected.is_none() && hub.folder == Some(node.id)),
        secondary: &secondary,
        ..Default::default()
    };
    // The sync marks have a column of their own at the right.
    let mut line = ui.new_child(UiBuilder::new().id_salt("row").max_rect(rect.with_max_x(end)));
    let out = ui_kit::tree_row(&mut line, Id::unique(("sc_hub_tree", hub.active, node.id)), &row);
    let mut act = out.resp.as_ref().and_then(|response| clicks(hub, response, node, face));
    if tree && folder && (out.fold || out.clicked) {
        hub.show_folder(Some(node.id), now);
        act = Some(Act::Fold(node.id));
    }
    if face.renaming {
        let left = out.label_left.unwrap_or(rect.left() + t.space_24 * 2.0);
        rename(hub, ui, Rect::from_min_max(pos2(left, rect.top()), pos2(end, rect.bottom())));
    }
    sync_mark(hub, ui, mark, node, face, false);
    let asked =
        if folder { out.resp.as_ref().and_then(|response| details::show(hub, response, rect, node)) } else { arrow(hub, ui, rect, more, node) };
    act.or(asked)
}

/// The accent folders and selections take: the model workspace's.
fn accent() -> solidcraft_theme::TabAccent {
    crate::workspace::tab_accent(&Tokens::get(), "MODEL")
}

/// An empty folder, or a search that found nothing.
fn nothing_here(hub: &HubState, ui: &mut Ui) {
    let text = if hub.query().is_some() { tr!("hub.no_match") } else { tr!("hub.empty") };
    ui.add_space(Tokens::get().space_8);
    ui_kit::empty_box(ui, "hub_empty", text);
}

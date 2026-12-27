//! Render the checked snapshot only. An action takes the same command-worker path as
//! a regular panel button, including document, package approval and grant checks.
use super::{Actions, Draft, PanelSnapshot, event, model};
use crate::ui_kit::{
    self, Item, Menu,
    plugin_ui::surface::{Region, region},
};
use egui::{Id, Key, Modifiers, Rect, Ui, UiBuilder, pos2, vec2};
use model::surface::{Element, View};
use model::{EventKind, UiValue};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy)]
struct Pass<'a> {
    root: Id,
    panel: &'a PanelSnapshot,
    view: &'a View,
    focus: Option<&'a str>,
    source: Option<(&'a str, &'a str)>,
    images: Option<&'a BTreeMap<String, String>>,
}

/// A preview reference can only name a design inside a read grant. No guest
/// path goes through the desktop's file drop handler.
struct SurfaceDrag {
    instance: String,
    document: String,
    approval: String,
    binding: super::DropBinding,
    entry: String,
    row: String,
    #[cfg(not(target_arch = "wasm32"))]
    preview: crate::panel_runtime::preview::DragPreview,
}

pub(crate) fn surface_dragged(ctx: &egui::Context) -> bool {
    if !egui::DragAndDrop::has_payload_of_type::<SurfaceDrag>(ctx) {
        return false;
    }
    // A pointer gesture need not acquire keyboard focus (e.g. a second
    // viewport). Cancel when the window actually loses focus mid-drag.
    if ctx.input(|i| i.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false)))) {
        egui::DragAndDrop::clear_payload(ctx);
        return false;
    }
    true
}

/// Offer the same world-space point as the parts library, only to a still-visible
/// source on this document. Recheck the binding here and again at worker dispatch.
pub(crate) fn surface_drop(app: &crate::SolveApp, ctx: &egui::Context, point_mm: [f64; 3], at: egui::Pos2) -> Option<crate::parts_library::Landing> {
    let drag = egui::DragAndDrop::payload::<SurfaceDrag>(ctx)?;
    if drag.document != app.session.document_id
        || app.home.open
        || crate::workspace::current_workspace(app) != "design"
        || app.session.read_only
        || app.session.active_sketch.is_some()
        || app.session.active_component != 0
        || app.tool.is_some()
        || app.dialog.is_some()
        || crate::dialogs_sheet::flat_active(app)
        || crate::plugin_menu::editing_dialog_open(app)
        || !app.file_load.idle()
        || app.file_picker_busy()
        || app.session.rechecking()
        || Menu::any_open(ctx)
        || ctx.input(|i| i.key_pressed(Key::Escape))
        || !point_mm.into_iter().all(|v| (v as f32).is_finite())
    {
        return None;
    }
    let integration = app.panel_runtime.as_ref()?;
    let instance = super::InstanceId(drag.instance.clone());
    let layout = integration.runtime.layout().layout();
    let section = layout.containing(&instance).ok()?;
    if section.collapsed || section.active != instance || !layout.instance(&instance).ok()?.requested_open {
        return None;
    }
    let snapshot = integration.plugins.0.try_borrow().ok()?;
    let panel = snapshot.panels.get(&drag.instance)?;
    let view = panel.data.surface()?;
    if snapshot.document != drag.document || panel.approval != drag.approval || !drag.binding.matches(view, &drag.row, &drag.entry) {
        return None;
    }
    if ctx.input(|i| i.pointer.primary_released()) {
        egui::DragAndDrop::take_payload::<SurfaceDrag>(ctx)?;
        let value = UiValue::Text(serde_json::json!({"point_mm":point_mm}).to_string());
        let event = event(panel, EventKind::Press, &drag.entry, Some(drag.row.clone()), Some(value));
        let plugin = panel.plugin.clone();
        drop(snapshot);
        super::queue_action(
            app,
            super::QueuedAction {
                document: drag.document.clone(),
                approval: drag.approval.clone(),
                plugin,
                entry: drag.entry.clone(),
                event,
                expected_drop: Some(drag.binding.clone()),
            },
        );
        ctx.request_repaint();
        return Some(crate::parts_library::Landing { marker: at, preview: None });
    }
    #[cfg(not(target_arch = "wasm32"))]
    let preview = drag.preview.at(app, ctx, panel, &drag.binding.reference, point_mm);
    #[cfg(target_arch = "wasm32")]
    let preview = None;
    Some(crate::parts_library::Landing { marker: at, preview })
}

pub(super) fn draw(
    ui: &mut Ui,
    panel: &PanelSnapshot,
    view: &View,
    actions: &mut Actions,
    source: Option<(&str, &str)>,
    images: Option<&BTreeMap<String, String>>,
) {
    let panel_id = ui.scope_id().with(("surface", &panel.plugin, &panel.panel.id));
    let size = ui.available_size_before_wrap();
    if !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
        editor_focus(ui, panel_id, None);
        return;
    }
    let (_, bounds) = ui.allocate_space(size);
    let root = panel_id.with(&view.id);
    let first_action = actions.len();
    // Only a gesture within this exact panel, approval and document can
    // hand off focus to a newly opened editor. A refresh cannot take it.
    let handoff = panel_id.with("editor-handoff");
    let (now, interrupted) = ui.input(|input| {
        (
            input.time,
            input.pointer.any_pressed()
                || !input.focused
                || input.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { pressed: true, .. } | egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_))
                }),
        )
    });
    let mut focus = None;
    if let Some((source, time)) = ui.ctx().data(|d| d.get_temp::<(Id, f64)>(handoff))
        && (interrupted || now - time > 2.0 || source != root)
    {
        ui.ctx().data_mut(|d| d.remove::<(Id, f64)>(handoff));
        if source != root && !interrupted && now - time <= 2.0 && ui.is_enabled() {
            focus = view.focus.as_deref();
        }
    }
    let pass = Pass { root, panel, view, focus, source, images };
    let header = view.header.min(size.y);
    let footer = view.footer.min(size.y - header);
    let mut body = bounds;
    body.min.y += header;
    body.max.y -= footer;

    let mut editor = None;
    if header > 0.0 {
        let rect = Rect::from_min_max(bounds.min, body.right_top());
        zone(ui, rect, pass, "header", actions, &mut editor);
    }
    if body.is_positive() {
        // Pinned sections can occupy the entire panel. Keep a pending reveal
        // until the body can actually scroll to its target.
        let reveal_id = root.with("reveal");
        let reveal = ui.ctx().data_mut(|data| {
            let previous = data.get_temp::<Option<String>>(reveal_id).flatten();
            if previous != view.reveal || focus.is_some() {
                data.insert_temp(reveal_id, view.reveal.clone());
                view.reveal.as_deref()
            } else {
                None
            }
        });
        let mut scroll = egui::ScrollArea::vertical().id_salt(root).min_scrolled_height(0.0).auto_shrink([false, false]);
        if let Some(target) = reveal.and_then(|id| view.elements.iter().find(|e| e.id == id && (e.zone.is_empty() || e.zone == "body"))) {
            let offset = target.y + (target.h - body.height()) / 2.0;
            scroll = scroll.vertical_scroll_offset(offset.clamp(0.0, (view.height - body.height()).max(0.0)));
        }
        let mut area = child(ui, body, root.with("body"));
        scroll.show_viewport(&mut area, |ui, _| {
            let rect = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), view.height));
            ui.set_min_height(view.height);
            zone(ui, rect, pass, "body", actions, &mut editor);
        });
    }
    if footer > 0.0 {
        let rect = Rect::from_min_max(body.left_bottom(), bounds.max);
        zone(ui, rect, pass, "footer", actions, &mut editor);
    }
    editor_focus(ui, panel_id, editor);
    if actions.iter().skip(first_action).any(|(_, e)| e.event == EventKind::Press) {
        ui.ctx().data_mut(|d| d.insert_temp(handoff, (root, now)));
    }
}

/// An editor can disappear between snapshots without rendering a lost-focus
/// response. Retain a pending draft only for the live, focused input.
fn editor_focus(ui: &Ui, panel: Id, editor: Option<Id>) {
    let key = panel.with("editor");
    let current = editor.filter(|id| ui.memory(|m| m.has_focus(*id)));
    let previous = ui.ctx().data_mut(|data| {
        let previous = data.remove_temp::<Option<Id>>(key).flatten();
        if current.is_some() {
            data.insert_temp(key, current);
        }
        previous
    });
    if let Some(id) = previous
        && Some(id) != current
    {
        ui.memory_mut(|m| m.surrender_focus(id));
        ui.ctx().data_mut(|data| data.remove::<Draft<String>>(id.with("draft")));
    }
}

/// Only one small decoded picture may be retained per panel. Replace its
/// texture when the pixels change, even if the element keeps the same ID.
fn picture(ui: &Ui, panel: &PanelSnapshot, image: &Arc<model::surface::Picture>) -> egui::load::SizedTexture {
    type Cached = (Arc<model::surface::Picture>, egui::TextureHandle);
    let key = Id::unique(("panel-picture", &panel.plugin, &panel.panel.id, &panel.approval));
    if let Some((old, handle)) = ui.ctx().data(|d| d.get_temp::<Cached>(key))
        && old == *image
    {
        return egui::load::SizedTexture::new(handle.id(), handle.resolution_vec2());
    }
    let color = egui::ColorImage::from_rgba_unmultiplied(image.size, &image.rgba);
    let handle = ui.ctx().load_texture("panel preview", color, egui::TextureOptions::LINEAR);
    let size = egui::load::SizedTexture::new(handle.id(), handle.resolution_vec2());
    ui.ctx().data_mut(|d| d.insert_temp(key, (image.clone(), handle)));
    size
}

fn child(ui: &mut Ui, rect: Rect, id: Id) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().scope_id(id).max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

fn bounds(zone: Rect, e: &Element) -> Rect {
    let anchor = if e.x < 0.0 { zone.right_top() } else { zone.left_top() };
    let min = anchor + vec2(e.x, e.y);
    let rect = if e.w > 0.0 { Rect::from_min_size(min, vec2(e.w, e.h)) } else { Rect::from_min_max(min, pos2(zone.right() + e.w, min.y + e.h)) };
    rect.intersect(zone)
}

fn control_id(root: Id, item: &Element) -> Id {
    // A new binding or menu must not inherit an editor's focus or a pending click.
    let bindings = (&item.action, &item.double, &item.drop, &item.submit, &item.cancel, &item.context);
    root.with((&item.id, &item.row, item.input, bindings))
}

fn zone(ui: &mut Ui, area: Rect, pass: Pass<'_>, name: &str, actions: &mut Actions, editor: &mut Option<Id>) {
    let Pass { root, panel, view, focus, source, images } = pass;
    let mut zone = child(ui, area, root.with(("zone", name)));
    let ui = &mut zone;
    let in_zone = |item: &Element| item.zone == name || (name == "body" && item.zone.is_empty());
    for (index, item) in view.elements.iter().enumerate() {
        if !in_zone(item) {
            continue;
        }
        let rect = bounds(area, item);
        if !rect.is_positive() || !ui.is_rect_visible(rect) {
            continue;
        }
        let id = control_id(root, item);
        crate::scenario::publish_target(
            &format!("plugin-panel:{}:{}:surface:{}", panel.plugin, panel.panel.id, item.id),
            rect.intersect(ui.clip_rect()),
        );
        let row = (!item.row.is_empty()).then(|| item.row.clone());
        if item.input {
            // A refresh must not let a previously focused editor keep typing
            // through an overlay. Scan for overlap only for a focus candidate.
            let visible = rect.intersect(ui.clip_rect());
            let requested = focus == Some(item.id.as_str());
            let active = requested || ui.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id));
            let covered = || view.elements[index + 1..].iter().any(|e| in_zone(e) && bounds(area, e).intersect(visible).is_positive());
            let enabled = ui.is_enabled() && !item.disabled && visible.width() >= 32.0 && visible.height() >= 16.0 && !(active && covered());
            if !enabled {
                ui.memory_mut(|m| m.ignore_focus(id));
            } else if requested {
                ui.ctx().data_mut(|d| d.remove::<Draft<String>>(id.with("draft")));
                ui.memory_mut(|m| m.request_focus(id));
                ui_kit::select_all_text(ui.ctx(), id, &item.text);
            }
            let edit = field(ui, rect, id, item, enabled);
            let focused = ui.memory(|m| m.has_focus(id));
            // Tab, a click or an accessibility action can reach an editor
            // during the widget pass, after the initial eligibility check.
            if !active && (focused || edit.is_some()) && covered() {
                ui.memory_mut(|m| m.ignore_focus(id));
                ui.ctx().data_mut(|d| d.remove::<Draft<String>>(id.with("draft")));
                continue;
            }
            if focused {
                *editor = Some(id);
            }
            if let Some((entry, value)) = edit {
                actions.push((entry.clone(), event(panel, EventKind::Change, &entry, row, Some(UiValue::Text(value)))));
            }
            continue;
        }
        let photo = item.picture.as_ref().map(|image| picture(ui, panel, image));
        // Consecutive buttons touching edge to edge make one segmented control.
        let peer = |other: &Element| {
            matches!(item.style.as_str(), "primary" | "button")
                && !other.input
                && in_zone(other)
                && item.style == other.style
                && item.y == other.y
                && item.h == other.h
        };
        let before = index.checked_sub(1).and_then(|i| view.elements.get(i));
        let after = view.elements.get(index + 1);
        let response = region(
            ui,
            rect,
            id,
            Region {
                label: &item.text,
                // Resolve from approved, preloaded artwork only. Rendering never opens a path.
                icon: super::resolve_icon(Some(&item.icon), images).unwrap_or_default(),
                picture: photo,
                style: &item.style,
                tip: &item.tip,
                interactive: !item.action.is_empty() || !item.double.is_empty() || !item.context.is_empty(),
                draggable: source.is_some() && !item.drop.is_empty(),
                joined_left: before.is_some_and(|e| peer(e) && bounds(area, e).right() == rect.left()),
                joined_right: after.is_some_and(|e| peer(e) && bounds(area, e).left() == rect.right()),
                disabled: item.disabled,
            },
        );
        if item.disabled || !response.enabled() {
            continue;
        }
        if let Some((instance, document)) = source
            && !item.drop.is_empty()
            && response.dragged_by(egui::PointerButton::Primary)
        {
            if response.drag_started_by(egui::PointerButton::Primary) {
                egui::DragAndDrop::set_payload(
                    ui.ctx(),
                    SurfaceDrag {
                        instance: instance.into(),
                        document: document.into(),
                        approval: panel.approval.clone(),
                        binding: super::DropBinding { view: view.id.clone(), element: item.id.clone(), reference: item.drag_preview.clone() },
                        entry: item.drop.clone(),
                        row: item.row.clone(),
                        #[cfg(not(target_arch = "wasm32"))]
                        preview: Default::default(),
                    },
                );
            }
            if surface_dragged(ui.ctx()) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                crate::parts_library::drag_chip(ui, &item.text, Some(240.0));
            }
            continue;
        }
        if !item.context.is_empty() && Menu::context_active(&response) {
            let items: Vec<_> =
                item.context.iter().enumerate().map(|(index, option)| Item::action(&format!("plugin-surface-{index}"), &option.label, "")).collect();
            if let Some(picked) = Menu::context_items(&response, &items)
                && let Some(index) = items.iter().position(|i| i.id == picked.id)
                && let Some(option) = item.context.get(index)
            {
                actions.push((option.action.clone(), event(panel, EventKind::Press, &option.action, row, None)));
            }
            continue;
        }
        let focused = response.has_focus() && !Menu::any_open(ui.ctx());
        // egui synthesizes a click for Enter. On a row it is reserved for
        // the double binding, even if the row offers selection only.
        let body_row = name == "body" && (row.is_some() || !item.double.is_empty());
        let enter = focused && (body_row || !item.double.is_empty()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let activate = !item.double.is_empty() && (response.double_clicked() || enter);
        if activate || (!enter && response.clicked() && !item.action.is_empty()) {
            let entry = if activate { &item.double } else { &item.action };
            actions.push((entry.clone(), event(panel, EventKind::Press, entry, row, None)));
        } else if focused && body_row && !item.action.is_empty() {
            navigate(ui, area, root, panel, view, item, actions);
        }
    }
}

/// Arrow keys move between targets sharing a binding, including targets just outside the clip.
fn navigate(ui: &mut Ui, area: Rect, root: Id, panel: &PanelSnapshot, view: &View, current: &Element, actions: &mut Actions) {
    ui.memory_mut(|m| m.set_focus_lock_filter(control_id(root, current), egui::EventFilter { vertical_arrows: true, ..Default::default() }));
    let down = if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
        true
    } else if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
        false
    } else {
        return;
    };
    // egui already queued a spatial focus move at the start of this pass.
    // A freshly clicked row does not yet have its arrow lock installed.
    ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    let next = view
        .elements
        .iter()
        .filter(|e| {
            !e.disabled
                && !e.input
                && (!e.row.is_empty() || !e.double.is_empty())
                && (e.zone.is_empty() || e.zone == "body")
                && e.action == current.action
                && bounds(area, e).is_positive()
                && if down { e.y > current.y } else { e.y < current.y }
        })
        .min_by(|a, b| if down { a.y.total_cmp(&b.y) } else { b.y.total_cmp(&a.y) });
    if let Some(target) = next {
        ui.memory_mut(|m| m.request_focus(control_id(root, target)));
        ui.scroll_to_rect(bounds(area, target), None);
        let row = (!target.row.is_empty()).then(|| target.row.clone());
        actions.push((target.action.clone(), event(panel, EventKind::Press, &target.action, row, None)));
    }
}

fn field(ui: &mut Ui, rect: Rect, id: Id, item: &Element, enabled: bool) -> Option<(String, String)> {
    let mut field = child(ui, rect, id.with("field"));
    if !enabled {
        field.disable();
    }
    let draft_id = id.with("draft");
    let mut draft = Draft::load(&field, draft_id, item.text.clone());
    // egui can clear focus at the start of an Escape pass, before a
    // newly focused editor's lock filter takes effect.
    let focused = field.memory(|m| m.has_focus(id));
    let escaped = !item.cancel.is_empty()
        && field.input(|i| i.key_pressed(Key::Escape))
        && field.memory(|m| m.focused().is_none() && m.had_focus_last_frame(id));
    let command = if field.is_enabled() && (focused || escaped) && !Menu::any_open(ui.ctx()) {
        field.input_mut(|input| {
            [(Key::Escape, &item.cancel), (Key::Enter, &item.submit)]
                .into_iter()
                .find(|(key, action)| !action.is_empty() && input.consume_key(Modifiers::NONE, *key))
                .map(|(_, entry)| entry.clone())
        })
    } else {
        None
    };
    let response = ui_kit::bounded_cell_editor(&mut field, id, &mut draft.value, &item.tip, false, 1024);
    if response.has_focus() && !item.cancel.is_empty() {
        field.memory_mut(|m| {
            m.set_focus_lock_filter(id, egui::EventFilter { escape: true, horizontal_arrows: true, vertical_arrows: true, ..Default::default() });
        });
    }
    let changed = response.changed() && response.enabled();
    if changed {
        // Single-line paste still admits tabs. A rejected value would
        // prevent the guest from receiving even the subsequent cancel.
        draft.value.retain(|c| !c.is_control());
    }
    let cancel = command.as_ref() == Some(&item.cancel);
    let action = command.or_else(|| changed.then(|| item.action.clone())).map(|entry| (entry, draft.value.clone()));
    if response.has_focus() && !cancel && (changed || !draft.submitted.is_empty()) {
        let submitted = changed.then(|| draft.value.clone());
        draft.store(&field, draft_id, submitted, false);
    } else {
        field.ctx().data_mut(|d| d.remove::<Draft<String>>(draft_id));
    }
    action
}

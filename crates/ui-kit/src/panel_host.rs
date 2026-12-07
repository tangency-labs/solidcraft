//! Bounded universal workspace chrome. Placement and transactions are owned by
//! panel_runtime; every outer surface here uses the common Container policy.
use super::{BackingTooltipExt as _, Container, Surface};
use solidcraft_theme::Tokens;

pub struct HostChrome<'a> {
    pub label: &'a str,
    pub icon: Option<&'a str>,
    pub icon_only: bool,
    pub attention: bool,
    pub selected: bool,
    pub enabled: bool,
    pub drag: bool,
    pub title: bool,
    /// A tab group's header target paints only its section grip, retaining its label for accessibility.
    pub grip_only: bool,
    pub rtl: bool,
}

pub fn panel_host_container(ctx: &egui::Context, floating: bool) -> Container {
    if floating { Container::floating_card(Surface::Panel) } else { Container::new(ctx, Surface::Panel) }
}

/// The same adaptive frame supplies both paint and the content's safe clip.
pub fn panel_host_frame(ctx: &egui::Context, floating: bool) -> egui::Frame {
    panel_host_container(ctx, floating).frame(ctx, Tokens::get().toolbar, crate::frame::Side::Left).inner_margin(0).outer_margin(0)
}

pub fn panel_host_surface<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    floating: bool,
    fill: egui::Color32,
    palette: Option<&Tokens>,
    body: impl FnOnce(&mut egui::Ui, egui::Rect) -> R,
) -> R {
    panel_host_surface_reaching(ui, id, bounds, floating, 0.0, false, fill, palette, body)
}

/// `bare`: no card at all (no fill, outline or inset); what the body draws stands on the view, each
/// piece with its own backing (`begin_row_backings`).
#[allow(clippy::too_many_arguments)]
pub fn panel_host_surface_reaching<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    floating: bool,
    reach: f32,
    bare: bool,
    fill: egui::Color32,
    palette: Option<&Tokens>,
    body: impl FnOnce(&mut egui::Ui, egui::Rect) -> R,
) -> R {
    let _tokens = palette.map(|tokens| solidcraft_theme::scoped_panel_tokens(*tokens));
    let container = panel_host_container(ui.ctx(), floating);
    let mut frame = panel_host_frame(ui.ctx(), floating);
    frame.fill = fill;
    let clip = ui.clip_rect().intersect(bounds);
    // egui clips to rectangles. This inscribed rectangle keeps arbitrary content
    // fills inside the rounded frame without changing any header hit target.
    let radius = frame.corner_radius;
    let radius = f32::from(radius.nw.max(radius.ne).max(radius.sw).max(radius.se));
    let inset = frame.stroke.width + (radius - frame.stroke.width).max(0.0) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    let content_clip = bounds.shrink(inset.min(bounds.width().min(bounds.height()).max(0.0) / 2.0)).intersect(clip);
    let paint = |ui: &mut egui::Ui| {
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(bounds));
        child.set_clip_rect(clip);
        if !bare {
            container.paint_background(child.painter(), frame, bounds - frame.total_margin());
        }
        if let Some(tokens) = palette {
            let visuals = child.visuals_mut();
            visuals.override_text_color = Some(tokens.text);
            visuals.weak_text_color = Some(tokens.form_dim);
            visuals.widgets.noninteractive.fg_stroke.color = tokens.text;
            for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] {
                state.fg_stroke.color = tokens.form_ink;
            }
        }
        let result = body(&mut child, content_clip);
        if !bare {
            Container::paint_inset_clipped(child.painter(), bounds, frame, clip);
        }
        result
    };
    if floating {
        let layer = egui::LayerId::new(egui::Order::Background, id.with("area"));
        Container::bring_to_front(ui.ctx(), layer);
        let mut area = container.area(id.with("area")).fixed_pos(bounds.min - egui::vec2(reach, reach)).movable(false).fade_in(false);
        // A pointer in one of the card's holes is the view's this pass ([`pass_through_holes`]).
        if passes_pointer_through(ui.ctx(), layer) {
            area = area.interactable(false);
        }
        if reach > 0.0 {
            area = area.constrain(false);
        }
        area.show(ui.ctx(), |ui| {
            ui.set_min_size(bounds.size() + egui::vec2(2.0 * reach, 2.0 * reach));
            paint(ui)
        })
        .inner
    } else {
        paint(ui)
    }
}

/// The cards drawn with no backing of their own (`set_row_backings`) and the holes in them, where
/// the pointer is the view's: this pass's so far, and the last whole pass's, which
/// [`see_through_cards`] reads.
#[derive(Clone, Default)]
struct SeeThrough {
    pass: u64,
    current: Vec<(egui::Rect, Vec<egui::Rect>)>,
    last: Vec<(egui::Rect, Vec<egui::Rect>)>,
}

fn see_through_id() -> egui::Id {
    egui::Id::unique("sc_see_through_cards")
}

/// Records that `card` was drawn this pass with no backing, and where in it (`holes`) the pointer
/// goes to the view behind.
pub fn publish_see_through(ctx: &egui::Context, card: egui::Rect, holes: Vec<egui::Rect>) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let seen = d.get_temp_mut_or_default::<SeeThrough>(see_through_id());
        if seen.pass != pass {
            seen.last = if seen.pass + 1 == pass { std::mem::take(&mut seen.current) } else { Vec::new() };
            seen.current.clear();
            seen.pass = pass;
        }
        seen.current.push((card, holes));
    });
}

/// The cards with no backing the last whole pass drew, each with its holes
/// ([`publish_see_through`]): what egui's own hit test reads, the last pass's widgets.
pub fn see_through_cards(ctx: &egui::Context) -> Vec<(egui::Rect, Vec<egui::Rect>)> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<SeeThrough>(see_through_id()))
        .map(|seen| {
            if seen.pass == pass {
                seen.last
            } else if seen.pass + 1 == pass {
                seen.current
            } else {
                Vec::new()
            }
        })
        .unwrap_or_default()
}

/// Whether `at` is in a hole of a card drawn with no backing ([`see_through_cards`]).
pub fn pointer_in_see_through_hole(ctx: &egui::Context, at: egui::Pos2) -> bool {
    see_through_cards(ctx).iter().any(|(_, holes)| holes.iter().any(|hole| hole.contains(at)))
}

/// A floating card with no backing is its own layer, and egui gives the pointer to the topmost
/// interactable layer under it. Where the card has a hole the pointer belongs to the view behind,
/// so for a pass whose pointer is in a hole the card's layer is not interactable: egui's own hit
/// test then passes it by. Call each pass the card is drawn, with its holes; the next pass's
/// decision reads them, as egui's hit test reads the last pass's widgets.
pub fn pass_through_holes(ctx: &egui::Context, layer: egui::LayerId, holes: Vec<egui::Rect>) {
    if ctx.plugin_opt::<PassThrough>().is_none() {
        ctx.add_plugin(PassThrough::default());
    }
    let (pass, viewport) = (ctx.cumulative_pass_nr(), ctx.viewport_id());
    ctx.data_mut(|d| {
        let drawn = d.get_temp_mut_or_default::<DrawnHoles>(drawn_holes_id());
        drawn.retain(|(seen, ..)| seen.saturating_add(1) >= pass);
        drawn.retain(|(seen, v, l, _)| !(*seen == pass && *v == viewport && *l == layer));
        drawn.push((pass, viewport, layer, holes));
    });
}

/// Whether the pointer goes through `layer` this pass ([`pass_through_holes`]): the card's area
/// is then not interactable for the whole pass.
pub fn passes_pointer_through(ctx: &egui::Context, layer: egui::LayerId) -> bool {
    ctx.plugin_opt::<PassThrough>().is_some_and(|p| p.lock().open.contains(&(ctx.viewport_id(), layer)))
}

/// The holes cards drew: (pass, viewport, layer, holes).
type DrawnHoles = Vec<(u64, egui::ViewportId, egui::LayerId, Vec<egui::Rect>)>;

fn drawn_holes_id() -> egui::Id {
    egui::Id::unique("sc_pass_through_holes")
}

/// Before egui's hit test, decides which cards the pointer goes through this pass and makes their
/// layers not interactable ([`pass_through_holes`]). A held button keeps the decision it was
/// pressed with, so a drag stays with the row or the view it started on.
#[derive(Default)]
struct PassThrough {
    open: std::collections::HashSet<(egui::ViewportId, egui::LayerId)>,
}

impl egui::Plugin for PassThrough {
    fn debug_name(&self) -> &'static str {
        "solidcraft_pass_through"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let viewport = input.viewport_id;
        let drawn = ctx.data(|d| d.get_temp::<DrawnHoles>(drawn_holes_id())).unwrap_or_default();
        let pass = ctx.cumulative_pass_nr();
        let cards: Vec<(egui::LayerId, Vec<egui::Rect>)> = drawn
            .into_iter()
            .filter(|(seen, v, ..)| *v == viewport && seen.saturating_add(1) >= pass)
            .map(|(_, _, layer, holes)| (layer, holes))
            .collect();
        // Where egui's hit test will look: the first press of this input, else the pointer's
        // last position, as egui moves it through the events.
        let (mut at, held) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let mut press = None;
        for event in &input.events {
            match event {
                egui::Event::PointerMoved(pos) => at = Some(*pos),
                egui::Event::PointerButton { pos, pressed, .. } => {
                    at = Some(*pos);
                    if *pressed && press.is_none() {
                        press = Some(*pos);
                    }
                }
                egui::Event::PointerGone => at = None,
                _ => {}
            }
        }
        let decide = press.or(if held { None } else { at });
        let was: Vec<egui::LayerId> = self.open.iter().filter(|(v, _)| *v == viewport).map(|(_, l)| *l).collect();
        let open: Vec<egui::LayerId> = match decide {
            Some(p) => cards.iter().filter(|(_, holes)| holes.iter().any(|h| h.contains(p))).map(|(l, _)| *l).collect(),
            // A held button keeps the layers its press opened, while they still have holes.
            None => was.iter().copied().filter(|l| cards.iter().any(|(c, _)| c == l)).collect(),
        };
        self.open.retain(|(v, _)| *v != viewport);
        self.open.extend(open.iter().map(|l| (viewport, *l)));
        // egui's hit test reads each area's state as the last pass left it: set it for this one.
        for layer in cards.iter().map(|(l, _)| *l).chain(was) {
            if let Some(mut state) = egui::AreaState::load(ctx, layer.id) {
                let interactable = !open.contains(&layer);
                if state.interactable != interactable {
                    state.interactable = interactable;
                    ctx.memory_mut(|m| m.areas_mut().set_state(layer, state));
                }
            }
        }
    }
}

/// Whether a rectangle of `covers` holds `at`, leaving out a card with no backing
/// ([`see_through_cards`]) where `at` is in one of its holes. Only the card's own rectangle is
/// left out: a window or menu over the hole still covers it.
pub fn covered_except_holes(covers: &[egui::Rect], see_through: &[(egui::Rect, Vec<egui::Rect>)], at: egui::Pos2) -> bool {
    let same = |a: egui::Rect, b: egui::Rect| (a.min - b.min).abs().max_elem() <= 1.0 && (a.max - b.max).abs().max_elem() <= 1.0;
    covers
        .iter()
        .any(|cover| cover.contains(at) && !see_through.iter().any(|(card, holes)| same(*card, *cover) && holes.iter().any(|hole| hole.contains(at))))
}

/// Actual accessible egui targets, with IDs independent of ordering and labels.
pub fn panel_host_control(ui: &mut egui::Ui, id: egui::Id, bounds: egui::Rect, chrome: HostChrome<'_>) -> egui::Response {
    panel_host_control_label_opacity(ui, id, bounds, chrome, 1.0)
}

/// Only the label ink changes; the grip, icons, fills and response stay intact.
pub fn panel_host_control_label_opacity(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    chrome: HostChrome<'_>,
    label_opacity: f32,
) -> egui::Response {
    let t = Tokens::get();
    let enabled = chrome.enabled && ui.is_enabled();
    let sense = if enabled { if chrome.drag { egui::Sense::click_and_drag() } else { egui::Sense::click() } } else { egui::Sense::hover() };
    let response = ui.interact(bounds, id, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, chrome.label));
    let fill = if chrome.selected {
        Some(t.selected_bg)
    } else if response.hovered() && chrome.enabled {
        Some(t.hover)
    } else {
        None
    };
    let ink = if !chrome.enabled {
        t.form_dim
    } else if chrome.attention {
        t.form_primary
    } else {
        t.form_ink
    };
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(bounds));
    let inset = if chrome.icon_only { t.space_2 } else { t.space_4 };
    let paint_bounds = bounds.shrink2(egui::vec2(inset.min(bounds.width() / 2.0), inset.min(bounds.height() / 2.0)));
    if let Some(fill) = fill {
        if chrome.title {
            super::panel::panel_header_hover(&painter, paint_bounds);
        } else {
            let radius = if chrome.icon_only {
                // The button inset and header margin share the panel corner's center.
                t.radius_lg.saturating_sub(t.space_4.round() as u8)
            } else {
                t.control_radius
            };
            painter.rect_filled(paint_bounds, radius, fill);
        }
    }
    if response.has_focus() {
        painter.rect_stroke(bounds.shrink(t.space_2), t.radius_sm, t.control_border_stroke(t.form_primary), egui::StrokeKind::Inside);
    }
    let text_inset = if chrome.title { t.space_12 } else { t.space_4 };
    let mut text = bounds.shrink2(egui::vec2(text_inset.min(bounds.width() / 2.0), 0.0));
    if chrome.title {
        let size =
            egui::vec2(t.space_10.min(if chrome.grip_only { bounds.width() } else { text.width() }), (t.space_16 + t.space_2).min(bounds.height()));
        let center = if chrome.grip_only {
            bounds.center()
        } else {
            egui::pos2(if chrome.rtl { text.right() - size.x / 2.0 } else { text.left() + size.x / 2.0 }, bounds.center().y)
        };
        let grip = egui::Rect::from_center_size(center, size);
        let mut grip_ui = ui.new_child(egui::UiBuilder::new().max_rect(grip));
        grip_ui.set_clip_rect(grip.intersect(ui.clip_rect()));
        super::panel_grip(&mut grip_ui);
        if chrome.rtl {
            text.max.x = (grip.left() - t.space_8).max(text.left());
        } else {
            text.min.x = (grip.right() + t.space_8).min(text.right());
        }
    }
    let icon = chrome.icon.filter(|icon| !icon.is_empty());
    if let Some(icon) = icon {
        let extent = if chrome.icon_only {
            (bounds.width().min(bounds.height()).min(t.control_height) - t.form_icon_inset * 2.0).max(0.0)
        } else {
            t.form_icon_size.min(bounds.height()).min(text.width())
        };
        let center = if chrome.icon_only {
            bounds.center()
        } else {
            egui::pos2(if chrome.rtl { text.right() - extent / 2.0 } else { text.left() + extent / 2.0 }, bounds.center().y)
        };
        let icon_rect = egui::Rect::from_center_size(center, egui::vec2(extent, extent));
        if chrome.icon_only {
            if let Some(transport) = icon.strip_prefix("timeline_").filter(|name| matches!(*name, "first" | "back" | "play" | "forward" | "last")) {
                let glyph = if transport == "play" && chrome.selected { "pause" } else { transport };
                crate::icons::glyphs::transport_glyph(&painter, icon_rect.center(), glyph, ink);
            } else if matches!(icon, "timeline_1d" | "timeline_2d") {
                // The timeline view switch keeps its blue chips, so it reads as timeline steps, not as the menu's dots.
                crate::icons::paint_icon(&painter, icon_rect, icon, if chrome.enabled { 1.0 } else { 0.5 });
            } else {
                crate::icons::paint_ink(&painter, icon_rect, icon, ink);
            }
        } else {
            crate::icons::paint_icon(&painter, icon_rect, icon, if chrome.enabled { 1.0 } else { 0.5 });
        }
        let gap = if chrome.title { t.space_8 } else { t.space_4 };
        if chrome.rtl {
            text.max.x = (icon_rect.left() - gap).max(text.left());
        } else {
            text.min.x = (icon_rect.right() + gap).min(text.right());
        }
    }
    if chrome.attention && !chrome.grip_only {
        painter.circle_filled(
            egui::pos2(if chrome.rtl { paint_bounds.left() } else { paint_bounds.right() }, paint_bounds.top()),
            t.space_2,
            t.form_primary,
        );
    }
    if !chrome.icon_only && !chrome.grip_only {
        let ink = ink.gamma_multiply(label_opacity);
        let font = if chrome.title {
            crate::type_face::semibold(t.font_heading)
        } else if chrome.selected {
            crate::type_face::semibold(t.font_label)
        } else {
            egui::FontId::proportional(t.font_label)
        };
        if chrome.rtl {
            let width = painter.layout_no_wrap(chrome.label.to_owned(), font.clone(), ink).size().x.min(text.width());
            text.min.x = text.right() - width;
        }
        super::text::paint_text(ui, text, chrome.label, font, ink, false);
    }
    if chrome.enabled && response.hovered() {
        ui.ctx().set_cursor_icon(if chrome.drag { egui::CursorIcon::Grab } else { egui::CursorIcon::PointingHand });
    }
    response.backing_on_hover_text(chrome.label)
}

/// The same full-header affordance collapses and restores with one click.
/// Reuse the existing chevron master, with the kit's vertical mirror helper.
#[allow(clippy::too_many_arguments)]
pub fn panel_expand_menu_icon(painter: &egui::Painter, rect: egui::Rect, opacity: f32) {
    crate::icons::paint_ink(painter, rect, "chevron", Tokens::get().form_ink.gamma_multiply(opacity));
}

pub fn panel_collapse_menu_icon(painter: &egui::Painter, rect: egui::Rect, opacity: f32) {
    crate::icons::paint_ink_flipped(painter, rect, "chevron", Tokens::get().form_ink.gamma_multiply(opacity));
}

pub fn panel_host_disclosure(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    label: &str,
    enabled: bool,
    collapsed: bool,
    reduced: bool,
) -> egui::Response {
    let response = panel_host_control(
        ui,
        id,
        bounds,
        HostChrome {
            label,
            icon: None,
            icon_only: true,
            attention: false,
            selected: false,
            enabled,
            drag: false,
            title: false,
            grip_only: false,
            rtl: false,
        },
    );
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(!collapsed));
    let t = Tokens::get();
    let ink = if enabled { t.form_ink } else { t.form_dim };
    let extent = (bounds.width().min(bounds.height()).min(t.control_height) - t.form_icon_inset * 2.0).max(0.0);
    let icon = egui::Rect::from_center_size(bounds.center(), egui::vec2(extent, extent));
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(bounds));
    // Only the two existing glyphs blend. The response, expanded state and
    // allocated body already reflect the committed collapse state this pass.
    let duration = solidcraft_theme::panel_motion_duration(ui.ctx(), reduced);
    let expanded = ui.ctx().animate_bool_with_time_and_easing(id.with("disclosure_ink"), !collapsed, duration, solidcraft_theme::panel_motion_ease);
    if expanded < 1.0 {
        crate::icons::paint_ink(&painter, icon, "chevron", ink.linear_multiply(1.0 - expanded));
    }
    if expanded > 0.0 {
        crate::icons::paint_ink_flipped(&painter, icon, "chevron", ink.linear_multiply(expanded));
    }
    response
}

/// Which way a sash splits, and so which resize cursor it shows.
/// `Horizontal` is a horizontal divider (it moves vertically).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SashAxis {
    Horizontal,
    Vertical,
    NorthwestSoutheast,
    NortheastSouthwest,
}

/// The owner supplies the controlled extent and axis; clipping or scrolling
/// the sash must not change its accessible value or orientation. `bounds` is
/// the grab area; only `ink` is drawn. Without `keyboard` the handle takes
/// pointer drags only: it is not a Tab stop.
#[allow(clippy::too_many_arguments)]
pub fn panel_host_sash(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    ink: egui::Rect,
    name: &str,
    axis: SashAxis,
    extent: f32,
    keyboard: bool,
) -> egui::Response {
    let t = Tokens::get();
    let response = ui.interact(bounds, id, if keyboard { egui::Sense::click_and_drag() } else { egui::Sense::DRAG });
    if keyboard && response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: bounds.height() >= bounds.width(),
                    vertical_arrows: bounds.width() >= bounds.height(),
                    ..Default::default()
                },
            )
        });
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Unknown, ui.is_enabled(), name));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Splitter);
        match axis {
            SashAxis::Horizontal => node.set_orientation(egui::accesskit::Orientation::Horizontal),
            SashAxis::Vertical => node.set_orientation(egui::accesskit::Orientation::Vertical),
            SashAxis::NorthwestSoutheast | SashAxis::NortheastSouthwest => {}
        }
        node.set_numeric_value(f64::from(extent));
    });
    if response.hovered() || response.has_focus() || response.dragged() {
        ui.painter().rect_filled(ink.intersect(ui.clip_rect()), t.radius_sm, t.form_primary);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(match axis {
            SashAxis::Horizontal => egui::CursorIcon::ResizeVertical,
            SashAxis::Vertical => egui::CursorIcon::ResizeHorizontal,
            SashAxis::NorthwestSoutheast => egui::CursorIcon::ResizeNwSe,
            SashAxis::NortheastSouthwest => egui::CursorIcon::ResizeNeSw,
        });
    }
    if keyboard { response.backing_on_hover_text(name) } else { response }
}

/// A scrollbar owns only its narrow track. The surrounding canvas has no
/// response or scroll area, so uncovered gaps remain available to navigation.
#[allow(clippy::too_many_arguments)]
pub fn panel_host_scrollbar(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    horizontal: bool,
    visible: f32,
    total: f32,
    offset: f32,
    name: &str,
) -> (egui::Response, Option<f32>) {
    let t = Tokens::get();
    let response = ui.interact(bounds, id, egui::Sense::click_and_drag());
    if response.has_focus() {
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: horizontal, vertical_arrows: !horizontal, ..Default::default() })
        });
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, ui.is_enabled(), name));
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::ScrollBar);
        node.set_orientation(if horizontal { egui::accesskit::Orientation::Horizontal } else { egui::accesskit::Orientation::Vertical });
        node.set_numeric_value(f64::from(offset));
        node.set_min_numeric_value(0.0);
        node.set_max_numeric_value(f64::from((total - visible).max(0.0)));
    });
    let length = if horizontal { bounds.width() } else { bounds.height() };
    let maximum = (total - visible).max(0.0);
    if length <= 0.0 || maximum <= 0.0 {
        return (response, None);
    }
    let thumb_length = (length * visible / total).max(t.control_height.min(length)).min(length);
    let travel = length - thumb_length;
    let start = if horizontal { bounds.left() } else { bounds.top() };
    let thumb_start = start + travel * offset.clamp(0.0, maximum) / maximum;
    let thumb = if horizontal {
        egui::Rect::from_min_size(egui::pos2(thumb_start, bounds.top()), egui::vec2(thumb_length, bounds.height()))
    } else {
        egui::Rect::from_min_size(egui::pos2(bounds.left(), thumb_start), egui::vec2(bounds.width(), thumb_length))
    };
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(bounds));
    painter.rect_filled(bounds, t.radius_sm, t.panel_header);
    painter.rect_filled(thumb, t.radius_sm, if response.dragged() || response.hovered() { t.form_primary } else { t.form_dim });
    let mut next = None;
    if travel > 0.0
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let coordinate = if horizontal { pointer.x } else { pointer.y };
        let grab_id = id.with("scroll_grab");
        if response.drag_started() {
            ui.ctx().data_mut(|data| data.insert_temp(grab_id, (coordinate - thumb_start).clamp(0.0, thumb_length)));
        }
        if response.dragged() || response.clicked() {
            let grab = ui.ctx().data(|data| data.get_temp::<f32>(grab_id)).unwrap_or(thumb_length / 2.0);
            next = Some(((coordinate - start - grab) / travel * maximum).clamp(0.0, maximum));
        }
        if response.drag_stopped() {
            ui.ctx().data_mut(|data| data.remove::<f32>(grab_id));
        }
    }
    if response.has_focus() {
        painter.rect_stroke(bounds.shrink(t.space_2), t.radius_sm, t.control_border_stroke(t.form_primary), egui::StrokeKind::Inside);
        let delta = ui.input_mut(|input| {
            let back = if horizontal { egui::Key::ArrowLeft } else { egui::Key::ArrowUp };
            let forward = if horizontal { egui::Key::ArrowRight } else { egui::Key::ArrowDown };
            u8::from(input.consume_key(egui::Modifiers::NONE, forward)) as f32 - u8::from(input.consume_key(egui::Modifiers::NONE, back)) as f32
        });
        if delta != 0.0 {
            next = Some((offset + delta * t.control_height).clamp(0.0, maximum));
        }
    }
    (response.backing_on_hover_text(name), next)
}

pub fn panel_host_preview(ui: &egui::Ui, bounds: egui::Rect, valid: bool, reason: Option<&str>, opacity: f32) {
    let t = Tokens::get();
    let ink = if valid { t.form_primary } else { t.form_error };
    let painter =
        ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("panel_preview"))).with_clip_rect(ui.clip_rect());
    painter.rect_filled(bounds, t.radius_md, ink.gamma_multiply(0.12 * opacity));
    let mut stroke = t.control_border_stroke(ink);
    stroke.color = stroke.color.gamma_multiply(opacity);
    painter.rect_stroke(bounds, t.radius_md, stroke, egui::StrokeKind::Inside);
    if let Some(reason) = reason {
        let galley = painter.layout(
            reason.to_owned(),
            egui::FontId::proportional(t.font_small),
            t.form_ink,
            (bounds.width() - t.space_8 * 2.0).max(t.space_2),
        );
        // Keep the rejection legible over the retained content beneath it.
        // This is paint on the existing preview layer, never an input surface.
        let reason_painter = painter.with_clip_rect(bounds.intersect(ui.clip_rect()));
        let backing = egui::Rect::from_center_size(bounds.center(), galley.size()).expand2(egui::vec2(t.space_8, t.space_4)).intersect(bounds);
        reason_painter.rect_filled(backing, t.radius_sm, t.dialog_body.to_opaque());
        reason_painter.rect_stroke(backing, t.radius_sm, t.control_border_stroke(ink.gamma_multiply(0.65)), egui::StrokeKind::Inside);
        reason_painter.galley(bounds.center() - galley.size() / 2.0, galley, t.form_ink);
    }
}

/// Paint identity on the existing preview layer without allocating a widget or
/// registering an input/occlusion footprint. Titles are already in display order;
/// never automatically wrap or reorder them. Oversized text clips to the badge.
pub fn panel_host_drag_title(ui: &egui::Ui, title: &str, at: egui::Pos2, domain: egui::Rect, rtl: bool) {
    let clip = ui.clip_rect().intersect(domain);
    if !clip.is_finite() || !clip.is_positive() || !at.is_finite() || !clip.contains(at) {
        return;
    }
    let t = Tokens::get();
    let padding = egui::vec2(t.space_8.min(clip.width() / 4.0), t.space_4.min(clip.height() / 4.0));
    let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("panel_preview"))).with_clip_rect(clip);
    let galley = painter.layout_no_wrap(title.to_owned(), egui::FontId::proportional(t.font_label), t.form_ink);
    let size = (galley.size() + padding * 2.0).min(clip.size());
    let x = if rtl { at.x - t.space_12 - size.x } else { at.x + t.space_12 };
    let min = egui::pos2(
        x.clamp(clip.left(), (clip.right() - size.x).max(clip.left())),
        (at.y + t.space_12).clamp(clip.top(), (clip.bottom() - size.y).max(clip.top())),
    );
    let bounds = egui::Rect::from_min_size(min, size);
    painter.rect_filled(bounds, t.radius_sm, t.dialog_body.to_opaque());
    painter.rect_stroke(bounds, t.radius_sm, t.control_border_stroke(t.dialog_border), egui::StrokeKind::Inside);
    let text_at = egui::pos2(if rtl { bounds.right() - padding.x - galley.size().x } else { min.x + padding.x }, min.y + padding.y);
    painter.with_clip_rect(bounds.intersect(clip)).galley(text_at, galley, t.form_ink);
}

pub fn panel_host_neighbour_preview(ui: &egui::Ui, bounds: egui::Rect, removed: bool, opacity: f32) {
    let t = Tokens::get();
    let painter =
        ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("panel_preview"))).with_clip_rect(ui.clip_rect());
    let stroke = egui::Stroke::new(1.0, t.form_primary.gamma_multiply(0.7 * opacity));
    painter.rect_stroke(bounds, t.radius_sm, stroke, egui::StrokeKind::Inside);
    if removed {
        painter.line_segment([bounds.left_top(), bounds.right_bottom()], stroke);
    }
}

/// A panel tab uses the same chip and text treatment as a document tab.
#[allow(clippy::too_many_arguments)]
pub fn paint_panel_tab(ui: &egui::Ui, bounds: egui::Rect, label: &str, active: bool, lit: bool, incoming: bool, rtl: bool, label_opacity: f32) {
    let t = Tokens::get();
    let chip = bounds.shrink2(egui::vec2((t.space_2 / 2.0).min(bounds.width() / 2.0), t.space_4.min(bounds.height() / 2.0)));
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(chip));
    crate::app_bar::tab_shape(&painter, &t, chip, active || incoming, lit);
    if incoming {
        painter.rect_stroke(chip, t.radius_md, t.control_border_stroke(t.form_primary), egui::StrokeKind::Inside);
    }
    let ink = t.app_bar_text.gamma_multiply(label_opacity * if active || lit || incoming { 1.0 } else { 0.7 });
    let font = if active { crate::type_face::semibold(t.font_button) } else { egui::FontId::proportional(t.font_button) };
    let mut text = chip.shrink2(egui::vec2(t.space_8.min(chip.width() / 2.0), 0.0));
    if rtl {
        let width = painter.layout_no_wrap(label.to_owned(), font.clone(), ink).size().x;
        text.min.x = text.right() - width.min(text.width());
    }
    crate::paint_text(ui, text, label, font, ink, false);
}

#[allow(clippy::too_many_arguments)]
pub fn panel_tab(
    ui: &mut egui::Ui,
    id: egui::Id,
    bounds: egui::Rect,
    label: &str,
    active: bool,
    enabled: bool,
    rtl: bool,
    label_opacity: f32,
) -> egui::Response {
    let enabled = enabled && ui.is_enabled();
    let response = ui.interact(bounds, id, if enabled { egui::Sense::click_and_drag() } else { egui::Sense::hover() });
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    paint_panel_tab(ui, bounds, label, active, enabled && (response.hovered() || response.has_focus()), false, rtl, label_opacity);
    response.backing_on_hover_text(label)
}

pub fn panel_host_tab_insertion(ui: &egui::Ui, bounds: egui::Rect, opacity: f32) {
    let painter =
        ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("panel_preview"))).with_clip_rect(ui.clip_rect());
    painter.rect_filled(bounds, 0, Tokens::get().form_primary.gamma_multiply(opacity));
}

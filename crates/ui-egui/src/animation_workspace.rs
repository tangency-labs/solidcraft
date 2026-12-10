//! Experimental animation workspace entry for native motion tools.
//! The existing Motion Study dialog owns transport, editing, pose preview, and
//! timeline semantics. This module owns only selection and workspace navigation.

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, HistoryTransport};
use serde_json::{Value, json};
use solidcraft_engine::panels::Direction;
use solidcraft_theme::Tokens;
use solidcraft_views::ViewKind;
use std::sync::{Arc, mpsc};

#[path = "animation_movement_tools.rs"]
mod movement_tools;
use std::time::Duration;

pub(crate) fn enabled() -> bool {
    std::env::var_os("SOLIDCRAFT_EXPERIMENTAL_ANIMATION").as_deref() == Some(std::ffi::OsStr::new("1"))
}

pub(crate) fn available(app: &SolveApp) -> bool {
    enabled() && app.preferences.workspace_follows_view
}

pub(crate) fn active(app: &SolveApp) -> bool {
    available(app) && app.docs.views.active().kind == ViewKind::Animation
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Study(u64),
    Exploded(u64),
}

impl Clip {
    fn selector(self, back: bool) -> Value {
        match self {
            Self::Study(id) => json!({"study":id}),
            Self::Exploded(id) => json!({"view":id,"back":back}),
        }
    }
}

fn choose(clips: &[(Clip, String)], prior: Option<Clip>) -> Option<Clip> {
    prior.filter(|id| clips.iter().any(|(clip, _)| clip == id)).or_else(|| clips.first().map(|(clip, _)| *clip))
}

fn open_timeline(app: &mut SolveApp, selected: Option<Clip>, at: f64) {
    app.start("motion.study");
    if let Some(Clip::Study(id)) = selected
        && let Some(crate::dialogs::Kind::Motion(dialog)) = app.dialog.as_mut().map(|d| &mut d.kind)
    {
        match crate::dialogs_motion::preset(&app.session, dialog, &json!({"study":id})) {
            Ok(()) => {
                if let crate::dialogs_motion::Mo::MotionStudy { step, .. } = dialog {
                    *step = at;
                }
            }
            Err(error) => app.set_status(error, true),
        }
    }
}

const FPS: f64 = 24.0;
// Limit solver replay for interactive previews. The time ruler retains the
// native study duration; export is still the native command, not this cache.
const INTERACTIVE_LAST: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq)]
struct PoseKey {
    owner: (u64, u64),
    revision: u64,
    clip: Clip,
    back: bool,
    index: usize,
    last: usize,
}

pub(crate) struct Pose {
    pub(crate) doc: Arc<solidcraft_engine::doc::Document>,
    pub(crate) world: Arc<solidcraft_engine::doc::ModelState>,
}

#[derive(Default)]
pub(crate) struct State {
    owner: Option<(u64, u64)>,
    selected: Option<Clip>,
    back: bool,
    cursor: f64,
    playing: bool,
    looping: bool,
    timeline_panel: TimelinePanel,
    pending_track_delete: Option<movement_tools::PendingDelete>,
    pending: Option<(PoseKey, mpsc::Receiver<Result<Pose, String>>)>,
    shown: Option<(PoseKey, Pose)>,
    failed: Option<PoseKey>,
}

#[derive(Clone, Copy, Default)]
struct TimelinePanel {
    minimized: bool,
    height: Option<f32>,
    floating_origin: Option<egui::Pos2>,
}

impl TimelinePanel {
    fn rect(self, bounds: egui::Rect, t: &Tokens) -> egui::Rect {
        if !bounds.is_positive() {
            return egui::Rect::from_min_size(bounds.min, egui::Vec2::ZERO);
        }
        let header = t.control_height + t.space_4 * 3.0 + t.space_6;
        let max_height = (bounds.height() * 0.62).max(header).min(bounds.height());
        let min_height = (header + t.control_height * 2.0).min(max_height);
        let height =
            if self.minimized { header.min(max_height) } else { self.height.unwrap_or(t.control_height * 6.0).clamp(min_height, max_height) };
        let width = if self.floating_origin.is_some() { bounds.width().min(t.form_label_width * 4.5) } else { bounds.width() };
        let origin = self.floating_origin.unwrap_or(egui::pos2(bounds.left(), bounds.bottom() - height));
        let extent = bounds.max - egui::vec2(width, height);
        // Rectangular bounds can be thinner than the header on very small windows.
        let origin = egui::pos2(origin.x.clamp(bounds.left(), extent.x.max(bounds.left())), origin.y.clamp(bounds.top(), extent.y.max(bounds.top())));
        egui::Rect::from_min_size(origin, egui::vec2(width, height))
    }
}

/// Keep the drag anchored to its initial size/origin, even when a window edge
/// clamps it or the pointer leaves the grip.
fn panel_drag(ui: &egui::Ui, response: &egui::Response, initial: egui::Vec2, direction: egui::Vec2) -> Option<egui::Vec2> {
    let drag = response.id.with("animation_panel_drag");
    if response.drag_started() {
        ui.ctx().data_mut(|data| data.insert_temp(drag, initial));
    }
    if response.dragged() {
        let initial = ui.ctx().data(|data| data.get_temp::<egui::Vec2>(drag))?;
        let delta = response.interact_pointer_pos()? - ui.input(|input| input.pointer.press_origin())?;
        return Some(initial + delta * direction);
    }
    ui.ctx().data_mut(|data| data.remove::<egui::Vec2>(drag));
    None
}

fn frame_at(cursor: f64, duration_steps: u32) -> (usize, usize) {
    let source_last = duration_steps.max(1) as usize;
    let last = source_last.min(INTERACTIVE_LAST);
    let at = (cursor / source_last as f64).clamp(0.0, 1.0);
    ((last as f64 * at).round() as usize, last)
}

fn queue_pose(app: &SolveApp, key: PoseKey, window: egui::Context) -> mpsc::Receiver<Result<Pose, String>> {
    let (send, receive) = mpsc::sync_channel(1);
    let session = app.session.scratch();
    std::thread::spawn(move || {
        let mut frame = None;
        let result = session
            .visit_animation_poses(
                &key.clip.selector(key.back),
                key.last + 1,
                key.index..key.index + 1,
                || false,
                |_, pose| {
                    frame = Some(Pose { doc: pose.doc.clone(), world: pose.world_state()? });
                    Ok(())
                },
            )
            .map_err(|error| error.to_string())
            .and_then(|_| frame.ok_or_else(|| "No native pose was evaluated.".to_owned()));
        let _ = send.send(result);
        window.request_repaint();
    });
    receive
}

type KeyTrack<'a> = &'a [(f64, f64)];

const EXPLODED_KEYS: &[(f64, f64)] = &[(0.0, 0.0), (40.0, 1.0), (80.0, 0.0)];

// Native motion tracks are ordered by time. Search them in place: the
// workspace never copies a dense study or writes keys from the ruler.
fn adjacent_key(tracks: &[KeyTrack<'_>], cursor: f64, last: f64, forward: bool) -> Option<f64> {
    tracks
        .iter()
        .filter_map(|track| {
            let at = track.partition_point(|(step, _)| if forward { *step <= cursor } else { *step < cursor });
            let index = if forward { at } else { at.checked_sub(1)? };
            track.get(index).map(|point| point.0).filter(|v| (0.0..=last).contains(v))
        })
        .reduce(|a, b| if forward { a.min(b) } else { a.max(b) })
}

fn nearby_key(tracks: &[KeyTrack<'_>], at: f64, last: f64, radius: f64) -> Option<f64> {
    tracks
        .iter()
        .flat_map(|track| {
            let at = track.partition_point(|(step, _)| *step < at);
            [at.checked_sub(1).and_then(|i| track.get(i)), track.get(at)]
        })
        .flatten()
        .map(|point| point.0)
        .filter(|key| (0.0..=last).contains(key) && (*key - at).abs() <= radius)
        .min_by(|a, b| (*a - at).abs().total_cmp(&(*b - at).abs()))
}

fn ruler_spacing(last: f64, width: f32) -> f64 {
    // At very short durations label frames; otherwise prefer clean fractions
    // of seconds and standard whole-second intervals.
    let target = last / f64::from((width / 90.0).floor().max(1.0));
    const INTERVALS: &[f64] = &[1.0, 2.0, 4.0, 6.0, 12.0, 24.0, 48.0, 120.0, 240.0, 480.0, 720.0, 1440.0, 2880.0, 7200.0];
    INTERVALS.iter().copied().find(|step| *step >= target).unwrap_or_else(|| (target / 14_400.0).ceil() * 14_400.0)
}

fn time_text(step: f64) -> String {
    format!("{:.2}", step / FPS).trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn key_bins(tracks: &[KeyTrack<'_>], last: f64, count: usize) -> Vec<Option<f64>> {
    let mut bins = vec![None; count + 1];
    let span = last / count as f64;
    for track in tracks {
        let start = track.partition_point(|(step, _)| *step < 0.0);
        let end = track.partition_point(|(step, _)| *step < last);
        if track.get(end).is_some_and(|point| point.0 == last) {
            bins[count] = Some(last);
        }
        let mut tail = &track[start..end.max(start)];
        while let Some(&(step, _)) = tail.first() {
            if !step.is_finite() {
                break;
            }
            let bin = ((step / span).floor() as usize).min(count - 1);
            let slot = &mut bins[bin];
            // Use one actual key as the representative, not the bin centre.
            if slot.is_none_or(|old| step < old) {
                *slot = Some(step);
            }
            let upper = (bin + 1) as f64 * span;
            let skip = tail.partition_point(|(s, _)| *s < upper).max(1);
            tail = &tail[skip..];
        }
    }
    bins
}

fn key_lane(ui: &mut egui::Ui, last: f64, cursor: f64, tracks: &[KeyTrack<'_>], label: &str) -> Option<f64> {
    let t = Tokens::get();
    let width = ui.available_width();
    if width <= 2.0 * t.space_12 {
        return None;
    }
    let (r, hit) = ui.allocate_exact_size(egui::vec2(width, t.control_height + t.space_16), egui::Sense::click_and_drag());
    let left = r.left() + t.space_12;
    let right = r.right() - t.space_12;
    let y = r.bottom() - t.space_10;
    crate::scenario::publish_handle("animation:lane:start", egui::pos2(left, y));
    crate::scenario::publish_handle("animation:lane:end", egui::pos2(right, y));
    // Time increases left to right, including with RTL chrome.
    let x_at = |step: f64| egui::lerp(left..=right, (step / last).clamp(0.0, 1.0) as f32);
    let step_at = |x: f32| f64::from(((x - left) / (right - left)).clamp(0.0, 1.0)) * last;
    let hover_radius = last * f64::from(t.space_8 / (right - left));
    let hovered_key = hit.hover_pos().filter(|p| (p.y - y).abs() <= t.space_8).and_then(|p| nearby_key(tracks, step_at(p.x), last, hover_radius));
    let painter = ui.painter_at(r);
    let accent = if ui.is_enabled() { t.accent } else { t.text_dim };
    let ruler_y = r.top() + t.space_8;
    let font = egui::FontId::monospace(t.font_small);
    painter.rect_filled(r, t.radius_sm, t.panel);
    painter.line_segment([egui::pos2(left, y), egui::pos2(right, y)], egui::Stroke::new(1.0, t.text_dim));
    let spacing = ruler_spacing(last, right - left);
    let mut tick = spacing;
    while tick < last && x_at(tick) < right - t.space_24 * 2.0 {
        let x = x_at(tick);
        painter.line_segment([egui::pos2(x, ruler_y + t.space_8), egui::pos2(x, y - t.space_6)], egui::Stroke::new(1.0, t.border));
        ui_kit::paint_anchored(&painter, egui::pos2(x, ruler_y), egui::Align2::CENTER_CENTER, time_text(tick), font.clone(), t.text_dim);
        tick += spacing;
    }
    if right - left >= 60.0 {
        ui_kit::paint_anchored(&painter, egui::pos2(left, ruler_y), egui::Align2::LEFT_CENTER, "0", font.clone(), t.text);
        ui_kit::paint_anchored(&painter, egui::pos2(right, ruler_y), egui::Align2::RIGHT_CENTER, format!("{} s", time_text(last)), font, t.text);
    }

    let x = x_at(cursor);
    let tip = ruler_y + t.space_6;
    painter.line_segment([egui::pos2(x, tip), egui::pos2(x, r.bottom() - t.space_2)], egui::Stroke::new(1.5, accent));
    painter.add(egui::Shape::convex_polygon(
        vec![egui::pos2(x - 4.0, tip), egui::pos2(x + 4.0, tip), egui::pos2(x, tip + 5.0)],
        accent,
        egui::Stroke::NONE,
    ));
    let count = (((right - left) / t.space_8) as usize).clamp(1, 512);
    for step in key_bins(tracks, last, count).into_iter().flatten() {
        let x = x_at(step);
        let highlighted = hovered_key == Some(step) || (step - cursor).abs() < 1e-6;
        let size = if highlighted { t.space_6 } else { t.space_4 + 1.0 };
        let ink = if highlighted { accent } else { t.text };
        painter.add(egui::Shape::convex_polygon(
            vec![egui::pos2(x, y - size), egui::pos2(x + size, y), egui::pos2(x, y + size), egui::pos2(x - size, y)],
            ink,
            egui::Stroke::new(1.0, t.panel),
        ));
    }
    let tip = if let Some(step) = hovered_key { format!("{:.3} s", step / FPS) } else { label.to_owned() };
    let hit = hit.backing_on_hover_text(tip);
    hit.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), cursor, label));
    if (hit.clicked() || hit.dragged() || hit.drag_started())
        && let Some(p) = hit.interact_pointer_pos()
    {
        if hit.clicked()
            && let Some(key) = hovered_key
        {
            return Some(key);
        }
        return Some(step_at(p.x).round());
    }
    if hit.has_focus() && ui.is_enabled() {
        let (movement, key_jump) = ui.input(|input| {
            let direction = i32::from(input.key_pressed(egui::Key::ArrowRight)) - i32::from(input.key_pressed(egui::Key::ArrowLeft));
            (direction, input.modifiers.shift)
        });
        if movement != 0 {
            return if key_jump {
                adjacent_key(tracks, cursor, last, movement > 0)
            } else {
                Some((cursor.round() + f64::from(movement)).clamp(0.0, last))
            };
        }
    }
    None
}

fn clip_action(ui: &mut egui::Ui, label: &str, icon: &str, enabled: bool, row_width: f32) -> egui::Response {
    if ui_kit::icon_label_width(ui, label, Some(icon), false) > row_width {
        ui_kit::icon_action(ui, label, icon, enabled, false)
    } else {
        ui_kit::compact_icon_label_button(ui, label, icon, enabled)
    }
}

pub(crate) fn actions_enabled(app: &SolveApp) -> bool {
    crate::workspace::switcher_available(app) && app.dialog.is_none() && app.tool.is_none()
}

/// The ribbon can paint before this view's timeline. Resolve the study
/// against the current owner/document, never a previous view's selection.
pub(crate) fn edit_keys_from_ribbon(app: &mut SolveApp) {
    let owner = (app.session.uid, app.docs.views.active().id);
    let state = &app.animation_workspace_state;
    let sources = &app.session.doc.assembly;
    let prior = (state.owner == Some(owner)).then_some(state.selected).flatten();
    let selected = prior
        .filter(|clip| match clip {
            Clip::Study(id) => sources.studies.iter().any(|study| study.id == *id),
            Clip::Exploded(id) => sources.exploded.iter().any(|view| view.id == *id),
        })
        .or_else(|| {
            sources.studies.first().map(|study| Clip::Study(study.id)).or_else(|| sources.exploded.first().map(|view| Clip::Exploded(view.id)))
        });
    let cursor = if selected == prior && prior.is_some() { state.cursor } else { 0.0 };
    open_timeline(app, selected, cursor);
}

/// Keep the timeline in the top band, next to the shared Browser instead of
/// drawing underneath it. This does not re-dock or resize a saved panel.
fn timeline_bounds(mut bounds: egui::Rect, left_panels: &[egui::Rect], gap: f32) -> egui::Rect {
    bounds.min.x = left_panels
        .iter()
        .filter(|panel| panel.is_finite() && panel.intersect(bounds).is_positive())
        .map(|panel| panel.right() + gap)
        .fold(bounds.left(), f32::max)
        .min(bounds.right());
    bounds
}

/// Document-space card slot, below the current compass rather than over it.
fn export_card_bounds(free: egui::Rect, axis: egui::Rect, gap: f32, min_height: f32) -> Option<egui::Rect> {
    let right = free.right() - gap;
    let left = (right - 232.0).max(free.left() + gap);
    let mut bounds = egui::Rect::from_min_max(egui::pos2(left, free.top() + gap), egui::pos2(right, free.bottom() - gap));
    if axis.is_positive() && axis.intersects(bounds) {
        bounds.min.y = axis.bottom() + gap;
    }
    (bounds.is_finite() && bounds.width() >= 96.0 && bounds.height() >= min_height).then_some(bounds)
}

fn show_viewport_export(app: &mut SolveApp, ui: &mut egui::Ui, id: egui::Id, viewport: egui::Rect, enabled: bool) -> bool {
    let t = Tokens::get();
    let free = crate::shell::workspace_content(app, viewport);
    let free = timeline_bounds(free, &crate::shell::left_panels(app), t.space_8);
    let free = crate::shell::bottom_readout_rect(app, free);
    let compass = crate::viewport::axis_rect(app, viewport);
    let ctx = ui.ctx().clone();
    let label = tr!(app, "animation.workspace.export_viewport");
    let card = export_card_bounds(free, compass, t.space_8, t.control_height + 2.0 * t.space_8 + 2.0).map(|bounds| {
        let container = ui_kit::Container::floating_card(ui_kit::Surface::Panel);
        let frame = container.frame(&ctx, t.dialog_body, crate::frame::Side::Right).inner_margin(t.space_8);
        let inset = 2.0 * (t.space_8 + frame.stroke.width);
        let shown = container
            .area(id.with("animation_export_card"))
            .order(egui::Order::Middle)
            .fixed_pos(bounds.min)
            .constrain_to(bounds)
            .default_size(bounds.size())
            .movable(false)
            .fade_in(false)
            .show(&ctx, |ui| {
                container
                    .show_frame(ui, frame, bounds, |ui| {
                        let width = (bounds.width() - inset).max(0.0);
                        ui.set_width(width);
                        let button = clip_action(ui, label, "export", enabled, width);
                        crate::scenario::publish_target("animation:export:viewport", button.rect);
                        button.clicked()
                    })
                    .inner
            });
        crate::scenario::publish_rect("animation:export:card", shown.response.rect);
        shown
    });
    crate::shell::register_panel(app, "animation:export:card", card.as_ref().map(|card| card.response.rect));
    card.is_some_and(|card| card.inner)
}

/// Join the timeline to the bottom of the measured command ribbon. Only
/// intersecting ribbon cards at the top of this view can shift its second band.
fn timeline_ribbon_bottom(domain: egui::Rect, cards: &[egui::Rect]) -> f32 {
    cards
        .iter()
        .filter(|card| {
            card.left() < domain.right() && card.right() > domain.left() && card.top() <= domain.top() + 16.0 && card.bottom() > domain.top()
        })
        .map(|card| card.bottom())
        .fold(domain.top(), f32::max)
        .min(domain.top() + domain.height() / 2.0)
}

pub(crate) const TIMELINE_PANEL: &str = "animation:timeline";
const FLOATING_TIMELINE: &str = "animation:timeline:floating";

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let domain = ui.available_rect_before_wrap();
    let top = timeline_ribbon_bottom(domain, &app.shell.cards);
    if top > domain.top() {
        ui.add_space(top - domain.top());
    }
    let source_doc = Arc::clone(&app.session.doc);
    let sources = &source_doc.assembly;
    let clips: Vec<_> = sources
        .studies
        .iter()
        .map(|s| (Clip::Study(s.id), s.name.clone()))
        .chain(sources.exploded.iter().map(|v| (Clip::Exploded(v.id), v.name.clone())))
        .collect();
    let owner = (app.session.uid, app.docs.views.active().id);
    let id = ui.scope_id().with(("native_animation", owner));
    let mut state = std::mem::take(&mut app.animation_workspace_state);
    if state.owner != Some(owner) {
        // Keep only an in-flight reply to drain the worker. Never show its pose in a different view.
        state = State { owner: Some(owner), pending: state.pending.take(), timeline_panel: state.timeline_panel, ..State::default() };
    }
    let prior = state.selected;
    let was_back = state.back;
    state.selected = choose(&clips, prior);
    let idle = actions_enabled(app);
    let t = Tokens::get();
    let rtl = crate::i18n::panel_direction(&app.preferences.language) == Direction::Rtl;
    let row = if rtl { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
    let row = row.with_main_wrap(true);
    let chrome = ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Chrome);
    crate::shell::register_panel(app, TIMELINE_PANEL, None);
    crate::shell::register_panel(app, FLOATING_TIMELINE, None);
    let bounds = crate::shell::bottom_readout_rect(app, crate::shell::workspace_content(app, ui.available_rect_before_wrap()));
    let bounds = timeline_bounds(bounds, &crate::shell::left_panels(app), t.space_8);
    let timeline_label = tr!(app, "animation.workspace.timeline");
    let panel = state.timeline_panel;
    let floating = panel.floating_origin.is_some();
    let band = panel.rect(bounds, &t);
    let mut study_action = None;
    let mut new_study = false;
    let frame = chrome.edge_frame(t.toolbar).inner_margin(egui::Margin::symmetric(t.space_12 as i8, t.space_4 as i8));
    let shown = chrome
        .area(id.with("animation_timeline_bottom"))
        .order(if floating { egui::Order::Foreground } else { egui::Order::Middle })
        .fixed_pos(band.min)
        .default_size(band.size())
        .constrain(false)
        .movable(false)
        .fade_in(false)
        .show(ui.ctx(), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(band));
            chrome
                .show_frame(ui, frame, band, |ui| {
                    let inset = 2.0 * (frame.inner_margin.leftf() + frame.stroke.width);
                    ui.set_width((band.width() - inset).max(0.0));
                    ui.set_min_height((band.height() - 2.0 * (frame.inner_margin.topf() + frame.stroke.width)).max(0.0));
                    ui.spacing_mut().item_spacing = egui::vec2(t.space_8, t.space_4);
                    if !panel.minimized {
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.space_6), egui::Sense::click_and_drag());
                        let response =
                            response.on_hover_cursor(egui::CursorIcon::ResizeVertical).backing_on_hover_text(tr!(app, "ui.panel_host.resize"));
                        crate::scenario::publish_target("animation:timeline:resize", rect);
                        let centre = rect.center();
                        ui.painter().line_segment(
                            [centre - egui::vec2(t.space_12, 0.0), centre + egui::vec2(t.space_12, 0.0)],
                            egui::Stroke::new(t.space_2, t.form_dim),
                        );
                        if response.double_clicked() {
                            state.timeline_panel.height = None;
                        } else if let Some(size) = panel_drag(ui, &response, egui::vec2(band.bottom(), band.height()), egui::vec2(0.0, -1.0)) {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                            state.timeline_panel.height = Some(size.y);
                            let height = state.timeline_panel.rect(bounds, &t).height();
                            state.timeline_panel.height = Some(height);
                            if floating {
                                state.timeline_panel.floating_origin = Some(egui::pos2(band.left(), size.x - height));
                            }
                        }
                    }
                    let row_width = ui.available_width().max(0.0);
                    ui.allocate_ui_with_layout(egui::vec2(row_width, t.control_height), row, |ui| {
                        let (label, icon) =
                            if panel.minimized { (tr!(app, "ui.expand"), "panel_dock_bottom") } else { (tr!(app, "ui.collapse"), "chevron") };
                        let minimize = ui_kit::icon_action(ui, label, icon, true, false);
                        crate::scenario::publish_target(
                            if panel.minimized { "animation:timeline:restore" } else { "animation:timeline:minimize" },
                            minimize.rect,
                        );
                        if minimize.clicked() {
                            state.timeline_panel.minimized = !panel.minimized;
                        }
                        let (label, icon) = if floating {
                            (tr!(app, "ui.panel_host.move_tab_bottom"), "panel_dock_bottom")
                        } else {
                            (tr!(app, "ui.panel_host.move_tab_floating"), "panel_float")
                        };
                        let docking = ui_kit::icon_action(ui, label, icon, true, false);
                        crate::scenario::publish_target(if floating { "animation:timeline:dock" } else { "animation:timeline:undock" }, docking.rect);
                        if docking.clicked() {
                            state.timeline_panel.floating_origin = (!floating).then_some(band.min);
                        }
                        let heading = ui.add(
                            egui::Label::new(egui::RichText::new(timeline_label.to_uppercase()).strong().size(t.font_caption).color(t.form_dim))
                                .truncate()
                                .sense(if floating { egui::Sense::drag() } else { egui::Sense::hover() }),
                        );
                        crate::scenario::publish_rect(&format!("dialog:heading:{timeline_label}"), heading.rect);
                        if floating {
                            crate::scenario::publish_target("animation:timeline:move", heading.rect);
                            let heading = heading.on_hover_cursor(egui::CursorIcon::Grab);
                            if let Some(origin) = panel_drag(ui, &heading, band.min.to_vec2(), egui::Vec2::splat(1.0)) {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                state.timeline_panel.floating_origin = Some(egui::pos2(origin.x, origin.y));
                            }
                        }
                        if panel.minimized {
                            return;
                        }
                        let selected_text = state
                            .selected
                            .and_then(|id| clips.iter().find(|(clip, _)| *clip == id))
                            .map_or_else(|| tr!(app, "animation.workspace.empty"), |(_, name)| name.as_str());
                        let caption = ui_kit::ellipsize_middle(
                            ui,
                            selected_text,
                            egui::FontId::proportional(t.font_label),
                            (row_width.min(t.form_label_width * 2.0) - t.space_24 - t.space_16).max(0.0),
                        );
                        ui.add_enabled_ui(idle && !clips.is_empty(), |ui| {
                            let menu = ui_kit::compact_dropdown_menu(ui, id, &caption, |ui| {
                                for (clip, name) in &clips {
                                    let (kind, numeric_id, group) = match clip {
                                        Clip::Study(id) => ("study", id, tr!(app, "cmd.motion_study")),
                                        Clip::Exploded(id) => ("exploded", id, tr!(app, "cmd.explode_create")),
                                    };
                                    let item = ui_kit::list_picker(
                                        ui,
                                        &format!("{kind}:{numeric_id}"),
                                        &format!("{group} · {name}"),
                                        state.selected == Some(*clip),
                                    );
                                    crate::scenario::publish_handle(&format!("animation:clip:{name}"), item.rect.center());
                                    if item.clicked() {
                                        state.selected = Some(*clip);
                                    }
                                }
                            })
                            .backing_on_hover_text(selected_text);
                            crate::scenario::publish_handle("animation:clips", menu.rect.center());
                        });
                        let new = ui_kit::text_button(ui, tr!(app, "animation.tracks.new_study"), idle && !state.playing);
                        crate::scenario::publish_target("animation:tracks:new-study", new.rect);
                        new_study = new.clicked();
                        if matches!(state.selected, Some(Clip::Exploded(_))) {
                            ui.add_enabled_ui(idle, |ui| ui_kit::checkbox(ui, tr!(app, "animation.workspace.reassemble"), &mut state.back));
                        }
                    });
                    if prior != state.selected || was_back != state.back {
                        state.cursor = 0.0;
                        state.playing = false;
                        state.shown = None;
                        state.failed = None;
                    }
                    let steps = match state.selected {
                        Some(Clip::Study(id)) => app.session.doc.assembly.studies.iter().find(|s| s.id == id).map_or(1, |s| s.steps).max(1),
                        Some(Clip::Exploded(_)) if state.back => 80,
                        Some(Clip::Exploded(_)) => 40,
                        None => 1,
                    };
                    let last = f64::from(steps);
                    state.cursor = state.cursor.min(last);
                    if panel.minimized {
                        return steps;
                    }
                    let body_height = (band.bottom() - ui.cursor().top() - frame.inner_margin.bottomf() - frame.stroke.width).max(0.0);
                    egui::ScrollArea::vertical()
                        .id_salt(id.with("timeline_controls"))
                        .max_height(body_height)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if let Some(Clip::Study(id)) = state.selected
                                && let Some(study) = sources.studies.iter().find(|study| study.id == id)
                            {
                                study_action =
                                    ui.add_enabled_ui(idle && !state.playing, |ui| movement_tools::show(app, ui, &source_doc, study)).inner;
                            }
                            let mut model_keys = Vec::new();
                            let tracks: Vec<KeyTrack<'_>> = match state.selected {
                                Some(Clip::Study(id)) => {
                                    let study = app.session.doc.assembly.studies.iter().find(|study| study.id == id);
                                    if let Some(study) = study {
                                        model_keys.extend(study.configs.iter().map(|key| (f64::from(key.step), 0.0)));
                                        model_keys.extend(study.params.iter().map(|key| (f64::from(key.step), 0.0)));
                                        model_keys.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                                        model_keys.dedup_by_key(|key| key.0 as u32);
                                        let mut tracks: Vec<KeyTrack<'_>> = study.keys.iter().map(|track| track.points.as_slice()).collect();
                                        tracks.push(&model_keys);
                                        tracks
                                    } else {
                                        Vec::new()
                                    }
                                }
                                Some(Clip::Exploded(_)) if state.back => vec![EXPLODED_KEYS],
                                Some(Clip::Exploded(_)) => vec![&EXPLODED_KEYS[..2]],
                                None => Vec::new(),
                            };
                            ui.allocate_ui_with_layout(egui::vec2(row_width, t.control_height), row, |ui| {
                                let interactive = idle && state.selected.is_some();
                                let labels = ui_kit::PlayLabels { play: tr!(app, "ui.point_cloud_play"), stop: tr!(app, "ui.point_cloud_pause") };
                                ui.add_enabled_ui(interactive, |ui| {
                                    for control in HistoryTransport::WITH_PLAY {
                                        let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                                        if !control.show_as(ui, rect, state.playing, "animation:transport:", labels).clicked() {
                                            continue;
                                        }
                                        (state.cursor, state.playing) = match control {
                                            HistoryTransport::Play if !state.playing && state.cursor >= last => (0.0, true),
                                            HistoryTransport::Play => (state.cursor, !state.playing),
                                            HistoryTransport::First => (0.0, false),
                                            HistoryTransport::Back => ((state.cursor.round() - 1.0).max(0.0), false),
                                            HistoryTransport::Forward => ((state.cursor.round() + 1.0).min(last), false),
                                            HistoryTransport::Last => (last, false),
                                        };
                                    }
                                    ui_kit::checkbox(ui, tr!(app, "animation.workspace.loop"), &mut state.looping);
                                });
                                ui.label(format!("{:.2} / {:.2} s", state.cursor / FPS, last / FPS));
                                for (forward, label, icon, handle) in [
                                    (false, tr!(app, "animation.workspace.previous_key"), "animation_previous_key", "animation:key:previous"),
                                    (true, tr!(app, "animation.workspace.next_key"), "animation_next_key", "animation:key:next"),
                                ] {
                                    let key = adjacent_key(&tracks, state.cursor, last, forward);
                                    let response = clip_action(ui, label, icon, interactive && key.is_some(), row_width);
                                    crate::scenario::publish_target(handle, response.rect);
                                    if response.clicked()
                                        && let Some(key) = key
                                    {
                                        state.cursor = key;
                                        state.playing = false;
                                    }
                                }
                            });
                            if state.selected.is_some() {
                                let scrub = ui.add_enabled_ui(idle, |ui| key_lane(ui, last, state.cursor, &tracks, timeline_label)).inner;
                                if let Some(at) = scrub {
                                    state.cursor = at;
                                    state.playing = false;
                                }
                            }
                        });
                    steps
                })
                .inner
        });
    let steps = shown.inner;
    crate::scenario::publish_rect("animation:timeline:band", band);
    crate::shell::register_panel(app, if floating { FLOATING_TIMELINE } else { TIMELINE_PANEL }, Some(band));
    if new_study {
        match app.run("motion.study", json!({})) {
            Ok(reply) => {
                if let Some(id) = reply.get("study").and_then(Value::as_u64) {
                    state.selected = Some(Clip::Study(id));
                    state.cursor = 0.0;
                    state.playing = false;
                    state.shown = None;
                    state.failed = None;
                    state.pending_track_delete = None;
                    ui.ctx().request_repaint();
                }
            }
            Err(error) => app.set_status(error, true),
        }
    }
    match study_action {
        Some(movement_tools::Action::Edit) => open_timeline(app, state.selected, state.cursor),
        Some(movement_tools::Action::Delete(delete)) => state.pending_track_delete = Some(delete),
        None => {}
    }
    let track_study = match state.selected {
        Some(Clip::Study(study)) => Some(study),
        _ => None,
    };
    movement_tools::confirm(app, ui.ctx(), track_study, &mut state.pending_track_delete);
    let target = state.selected.filter(|_| idle && app.dialog.is_none()).map(|clip| {
        let (index, last) = frame_at(state.cursor, steps);
        PoseKey { owner, revision: app.session.revision, clip, back: state.back, index, last }
    });
    if let Some((key, receiver)) = state.pending.take() {
        match receiver.try_recv() {
            Ok(Ok(pose)) if Some(key) == target => state.shown = Some((key, pose)),
            Ok(Err(error)) if Some(key) == target => {
                state.failed = Some(key);
                state.playing = false;
                app.set_status(error, true);
            }
            Err(mpsc::TryRecvError::Empty) => state.pending = Some((key, receiver)),
            Err(mpsc::TryRecvError::Disconnected) if Some(key) == target => {
                state.failed = Some(key);
                state.playing = false;
                let message = tr!(app, "animation.workspace.preview_stopped").to_owned();
                app.set_status(message, true);
            }
            _ => {}
        }
    }
    if let Some(key) = target
        && state.pending.is_none()
        && state.shown.as_ref().map(|(shown, _)| *shown) != Some(key)
        && state.failed != Some(key)
    {
        state.pending = Some((key, queue_pose(app, key, ui.ctx().clone())));
    }
    if state.playing && state.pending.is_none() && target.is_some() {
        let elapsed = ui.input(|input| f64::from(input.stable_dt)).clamp(0.0, 0.1);
        (state.cursor, state.playing) = crate::dialogs_motion::advance(state.cursor, elapsed * FPS, steps, state.looping);
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    if state.pending.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(32));
    }
    let rect = ui.available_rect_before_wrap();
    let selected = state.selected.and_then(|id| clips.iter().find(|(clip, _)| *clip == id));
    let export_rect = crate::shell::bottom_readout_rect(app, rect);
    let export = show_viewport_export(app, ui, id, export_rect, idle && selected.is_some())
        .then(|| selected.map(|(clip, name)| (clip.selector(state.back), name.clone())))
        .flatten();
    // A read-only scratch pose is visible only while drawing this animation canvas.
    // Leaving the view or entering a native tool exposes the real CAD session again.
    app.animation_preview = state.shown.as_ref().and_then(|(key, pose)| {
        let t = target?;
        (key.owner == t.owner && key.revision == t.revision && key.clip == t.clip && key.back == t.back)
            .then(|| Pose { doc: pose.doc.clone(), world: pose.world.clone() })
    });
    let mut viewport = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    crate::viewport::show(app, &mut viewport);
    app.animation_preview = None;
    app.animation_workspace_state = state;
    if let Some((selector, name)) = export {
        crate::dialogs_motion::export_saved_animation(app, selector, &name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_timeline_joins_the_measured_ribbon_without_a_gap() {
        let r = |x0, y0, x1, y1| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        for (width, height) in [(1280.0, 720.0), (900.0, 560.0)] {
            let domain = r(0.0, 40.0, width, height);
            let ribbon = r(96.0, 40.0, width - 8.0, 154.0);
            let browser = r(8.0, 166.0, 257.0, 408.0);
            assert_eq!(timeline_ribbon_bottom(domain, &[ribbon, browser]), ribbon.bottom());
            assert_eq!(timeline_ribbon_bottom(domain, &[browser]), domain.top());
            let tile = r(0.0, 200.0, width, height);
            assert_eq!(timeline_ribbon_bottom(tile, &[ribbon]), tile.top());
        }
    }

    #[test]
    fn public_animation_layout_clears_the_browser_and_places_cad_export_below_the_compass() {
        let r = |x0, y0, x1, y1| egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        for (width, height) in [(1280.0, 720.0), (900.0, 560.0)] {
            let workspace = r(0.0, 120.0, width, height);
            let browser = r(8.0, 124.0, 258.0, 340.0);
            let timeline = timeline_bounds(workspace, &[browser], 8.0);
            assert_eq!(timeline, r(266.0, 120.0, width, height));
            let view = r(timeline.left(), 300.0, width, height - 32.0);
            let compass = r(width - 120.0, 304.0, width, 424.0);
            let export = export_card_bounds(view, compass, 8.0, 44.0).unwrap();
            assert!(view.contains_rect(export));
            assert_eq!(export.top(), 432.0);
            assert_eq!(export.right(), width - 8.0);
            assert!(!export.intersects(browser));
            assert!(!export.intersects(compass));
        }
    }

    #[test]
    fn selection_is_stable_across_reorder_and_revalidates_deleted_clip() {
        let study = Clip::Study(31);
        let exploded = Clip::Exploded(31);
        let clips = [(exploded, "same name".into()), (study, "same name".into())];
        assert_eq!(choose(&clips, Some(study)), Some(study));
        assert_eq!(choose(&clips[..1], Some(study)), Some(exploded));
        assert_eq!(choose(&[], Some(study)), None);
    }
    #[test]
    fn bounded_interactive_frames_preserve_time_endpoints() {
        assert_eq!(frame_at(0.0, 1440), (0, 120));
        assert_eq!(frame_at(720.0, 1440), (60, 120));
        assert_eq!(frame_at(1440.0, 1440), (120, 120));
        assert_eq!(frame_at(40.0, 80), (40, 80));
    }

    #[test]
    fn timeline_navigates_native_keys_without_rounding_or_inventing_keys() {
        let a = [(0.0, 0.0), (3.25, 0.4), (12.0, 1.0)];
        let b = [(-1.0, 0.0), (3.25, 0.2), (9.5, 0.4), (20.0, 1.0)];
        let tracks: &[KeyTrack<'_>] = &[&a, &b];
        assert_eq!(adjacent_key(tracks, 0.0, 12.0, false), None);
        assert_eq!(adjacent_key(tracks, 0.0, 12.0, true), Some(3.25));
        assert_eq!(adjacent_key(tracks, 12.0, 12.0, false), Some(9.5));
        assert_eq!(adjacent_key(tracks, 12.0, 12.0, true), None);
        assert_eq!(nearby_key(tracks, 3.2, 12.0, 0.1), Some(3.25));
        assert_eq!(nearby_key(tracks, 9.5, 12.0, 7.0), Some(9.5));
        assert_eq!(nearby_key(tracks, 0.25, 12.0, 0.25), Some(0.0));
        assert_eq!(nearby_key(tracks, 6.0, 12.0, 0.1), None);
        let bins = key_bins(tracks, 12.0, 12);
        assert_eq!(bins[0], Some(0.0));
        assert_eq!(bins[3], Some(3.25));
        assert_eq!(bins[12], Some(12.0));
    }

    #[test]
    fn ruler_stays_legible_when_widened_or_zoomed_out() {
        assert_eq!(ruler_spacing(72.0, 720.0), 12.0);
        assert_eq!(ruler_spacing(72.0, 240.0), 48.0);
        assert_eq!(ruler_spacing(100_000.0, 75.0), 100_800.0);
        assert_eq!(time_text(24.0), "1");
        assert_eq!(time_text(6.0), "0.25");
    }

    #[test]
    fn saved_motion_selectors_do_not_confuse_studies_with_explosion() {
        assert_eq!(Clip::Study(3).selector(true), json!({"study":3}));
        assert_eq!(Clip::Exploded(3).selector(true), json!({"view":3,"back":true}));
    }
    #[test]
    fn timeline_panel_recovers_saved_height_and_bounds_when_restored_or_docked() {
        let t = Tokens::get();
        for (height, max_y) in [(720.0, 632.0), (560.0, 490.0), (190.0, 102.0)] {
            let bounds = egui::Rect::from_min_max(egui::pos2(230.0, 88.0), egui::pos2(900.0, max_y));
            let original = TimelinePanel { height: Some(height / 3.0), ..Default::default() };
            let docked = original.rect(bounds, &t);
            let minimized = TimelinePanel { minimized: true, ..original }.rect(bounds, &t);
            assert_eq!(docked.bottom(), bounds.bottom());
            assert_eq!(minimized.bottom(), bounds.bottom());
            assert!(minimized.height() <= docked.height());
            let floating = TimelinePanel { floating_origin: Some(egui::pos2(4_000.0, -900.0)), ..original };
            assert!(bounds.contains_rect(floating.rect(bounds, &t)));
            assert_eq!(TimelinePanel { floating_origin: None, ..floating }.rect(bounds, &t), docked);
        }
    }
}

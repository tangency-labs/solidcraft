//! Classic notice placements. The returned-views card has its own window anchor.
use super::super::text::{availability, help, reason, resolve};
use crate::{Container, Surface, toast};
use egui::{Context, Rect, Ui};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Act, Action, Availability, Described, Emphasis, Intent, IntentSink, Lifetime, Node, NodeId, NodeKind, Phase, Severity};
use std::time::Duration;

pub fn source(id: &NodeId) -> &str {
    id.as_str().split('/').nth(1).unwrap_or_default().split(':').next().unwrap_or_default()
}

fn leaf(id: &NodeId) -> &str {
    id.as_str().rsplit('/').next().unwrap_or_default()
}

fn post(sink: &IntentSink, module: &Described, id: &NodeId) {
    if let Err(error) = sink.post(Intent { node: id.clone(), instance: module.instance.clone(), act: Act::Activate, phase: Phase::Commit }) {
        log::warn!("Notice input for {id}: {error}");
    }
}

fn action(n: &Node) -> Option<&Action> {
    if let NodeKind::Action(a) = &n.kind { Some(a) } else { None }
}

pub const STATUS_MS: u64 = 6000;
pub const STAND_UP_SECONDS: f64 = 10.0;
pub const OFFER_SECONDS: f64 = 30.0;
pub const RETURNED_SECONDS: f64 = 8.0;

/// A background gap restarts device offers when the user returns.
pub fn device_offer_start(previous: Option<f64>, last_seen: f64, now: f64) -> f64 {
    previous.filter(|_| now - last_seen <= 2.0).unwrap_or(now)
}

pub fn expired(start: f64, now: f64, seconds: f64) -> bool {
    let elapsed = now - start;
    !elapsed.is_finite() || elapsed >= seconds
}

/// Hovering keeps timed offers visible for their full lifetime.
pub fn hover_time(ctx: &Context, rect: Rect) -> Option<f64> {
    ctx.input(|i| i.pointer.hover_pos().filter(|pos| rect.contains(*pos)).map(|_| i.time))
}

/// The status clock is in milliseconds. One wake, just after expiry, is enough.
pub fn status_remaining(ctx: &Context, elapsed: f64) -> Option<f32> {
    let ms = STATUS_MS as f64;
    if elapsed.is_nan() || elapsed >= ms {
        return None;
    }
    let left = ms - elapsed;
    let left = if (0.0..=ms).contains(&left) { left } else { ms };
    ctx.request_repaint_after(Duration::from_secs_f64(left / 1000.0 + 0.01));
    Some(toast::countdown_left(0.0, elapsed / 1000.0, ms / 1000.0))
}

pub struct Painted<'a> {
    pub id: &'a NodeId,
    pub toast: toast::Shown,
}

/// One notice of the stack, ready to lay out and draw.
struct Card<'a> {
    node: &'a Node,
    name: &'static str,
    text: String,
    lead: toast::Lead,
    close: Option<&'a Node>,
    close_handle: Option<String>,
    card: Option<&'a Node>,
    card_hint: Option<String>,
    buttons: Vec<&'a Node>,
    labels: Vec<(String, toast::Action)>,
    tips: Vec<String>,
    countdown: Option<(f32, f64)>,
}

impl Card<'_> {
    fn extras(&self) -> (Vec<(&str, toast::Action)>, Vec<&str>) {
        (self.labels.iter().map(|(s, k)| (s.as_str(), *k)).collect(), self.tips.iter().map(String::as_str).collect())
    }
}

/// The room for the notice drawn at `last` in the last frame, in `free`: while the pointer is on it, it stays where
/// it is although what was below it went (a finished operation's row, a notice that timed out). A button that
/// dropped away under the pointer would miss the click. Where its place isn't free any more, it moves.
fn kept_room(free: Rect, place: toast::Place, last: Rect, pointer: Option<egui::Pos2>) -> Option<Rect> {
    // Where a toast is held across: the corner's by its right edge, the centre's by its middle.
    let held = |r: Rect| match place {
        toast::Place::Corner => r.right(),
        toast::Place::Centre => r.center().x,
    };
    let stays = pointer.is_some_and(|p| last.contains(p))
        && (held(last) - held(free)).abs() < 0.5
        && last.top() >= free.top() - 0.5
        && last.bottom() < free.bottom() - 0.5;
    stays.then(|| Rect::from_min_max(free.min, egui::pos2(free.right(), last.bottom())))
}

/// The notices of `module` (only `only`, where given), each a toast, stacked up from the bottom of
/// `free`; one the pointer is on keeps its place while that is free (`kept_room`) and leaves room for
/// the ones above it. Where `fallback`
/// is given, the whole stack goes there instead unless every toast fits in `free` (a corner below a
/// tool's window can be too short for all of them, #27918).
#[allow(clippy::too_many_arguments)]
pub fn stack<'a>(
    ui: &Ui,
    free: Rect,
    fallback: Option<Rect>,
    place: toast::Place,
    module: &'a Described,
    sink: &IntentSink,
    only: Option<&str>,
    remaining: impl Fn(&str) -> Option<f32>,
) -> (Vec<Painted<'a>>, bool) {
    let NodeKind::Feed { entries } = &module.root.kind else { return (Vec::new(), false) };
    if *availability(&module.root) == Availability::Hidden {
        return (Vec::new(), false);
    }
    let mut cards = Vec::new();
    for name in ["safe_graphics", "stand_up", "usage_stats", "space_mouse_offer", "pen_offer", "wheel_hint", "placement", "status", "computing"] {
        if only.is_some_and(|one| one != name) {
            continue;
        }
        let Some(node) = entries.iter().find(|node| source(&node.id) == name) else { continue };
        let NodeKind::Notice { actions, text, severity, lifetime } = &node.kind else { continue };
        if *availability(node) == Availability::Hidden {
            continue;
        }
        let visible = actions.iter().filter(|n| *availability(n) != Availability::Hidden);
        let close = visible.clone().find(|a| leaf(&a.id) == "dismiss" && !matches!(name, "placement" | "computing"));
        let card = visible.clone().find(|a| leaf(&a.id) == "messages");
        let card_hint = reason(availability(node)).or_else(|| help(node).map(resolve)).or_else(|| card.and_then(action).map(|a| resolve(&a.label)));
        let close_handle = close.map(|_| format!("toast:{name}:close"));
        let buttons: Vec<_> = visible.filter(|n| !matches!(leaf(&n.id), "dismiss" | "messages")).filter_map(|n| Some((n, action(n)?))).collect();
        let labels = buttons
            .iter()
            .map(|(n, a)| {
                let kind = if n.hints.emphasis == Some(Emphasis::Accent) {
                    toast::Action::Primary
                } else if matches!(name, "space_mouse_offer" | "wheel_hint") && leaf(&n.id) == "never" {
                    toast::Action::Dismiss
                } else {
                    toast::Action::Secondary
                };
                (resolve(&a.label), kind)
            })
            .collect();
        let tips = buttons.iter().map(|(node, _)| reason(availability(node)).or_else(|| help(node).map(resolve)).unwrap_or_default()).collect();
        let countdown = match lifetime {
            Lifetime::Timed { ms } => remaining(name).map(|left| (left, *ms as f64 / 1000.0)),
            Lifetime::Persistent => None,
        };
        let lead = if name == "computing" { toast::Lead::Spinner } else { toast::Lead::Dot(*severity == Severity::Error) };
        cards.push(Card {
            node,
            name,
            text: resolve(text),
            lead,
            close,
            close_handle,
            card,
            card_hint,
            buttons: buttons.into_iter().map(|(n, _)| n).collect(),
            labels,
            tips,
            countdown,
        });
    }
    let gap = Tokens::get().space_8;
    // Whether every one of `cards` fits in `room`, laid out as it would be drawn there, one above the other.
    let fits = |mut room: Rect, cards: &[Card]| {
        cards.iter().all(|card| {
            let (labels, tips) = card.extras();
            let extras =
                toast::Extras { close: card.close_handle.as_deref(), card_hint: card.card_hint.as_deref(), countdown: card.countdown, tips: &tips };
            toast::height(ui, room, place, card.text.clone(), &labels, extras).is_some_and(|height| {
                room.max.y -= height + gap;
                true
            })
        })
    };
    let mut free = match fallback {
        Some(other) if !fits(free, &cards) => other,
        _ => free,
    };
    let mut shown = Vec::new();
    let mut activated = false;
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let frame = ui.ctx().cumulative_frame_nr();
    for (i, card) in cards.iter().enumerate() {
        let (labels, tips) = card.extras();
        let extras =
            toast::Extras { close: card.close_handle.as_deref(), card_hint: card.card_hint.as_deref(), countdown: card.countdown, tips: &tips };
        let drawn = egui::Id::unique(("sc_notice_drawn", card.name));
        let last = ui.data(|d| d.get_temp::<(Rect, u64)>(drawn)).filter(|(_, at)| frame.saturating_sub(*at) <= 1);
        let kept = last.and_then(|(last, _)| kept_room(free, place, last, pointer));
        // Not where it, or one above it, would have no room to be drawn.
        let kept = kept.filter(|room| cards.get(i..).is_some_and(|rest| fits(*room, rest)));
        let painted = toast::show(ui, kept.unwrap_or(free), place, card.text.clone(), card.lead, &labels, extras);
        match card.name {
            "computing" => ui.ctx().request_repaint_after(Duration::from_millis(100)),
            "stand_up" => ui.ctx().request_repaint_after(Duration::from_millis(500)),
            "space_mouse_offer" | "pen_offer" | "wheel_hint" if painted.is_some() => ui.ctx().request_repaint_after(Duration::from_millis(500)),
            _ => {}
        }
        let Some(toast) = painted else { continue };
        ui.data_mut(|d| d.insert_temp(drawn, (toast.rect, frame)));
        let clicked = if toast.closed {
            card.close
        } else if toast.card_clicked {
            card.card
        } else {
            toast.clicked.and_then(|i| card.buttons.get(i).copied())
        };
        if let Some(target) = clicked
            && [&module.root, card.node, target].into_iter().all(|n| *availability(n) == Availability::Enabled)
        {
            post(sink, module, &target.id);
            activated = true;
        }
        free.max.y = toast.rect.top() - gap;
        shown.push(Painted { id: &card.node.id, toast });
    }
    (shown, activated)
}

pub fn returned(ctx: &Context, module: &Described, sink: &IntentSink, seconds_left: f64) -> bool {
    let NodeKind::Feed { entries } = &module.root.kind else { return false };
    let Some(node) = entries.iter().find(|n| source(&n.id) == "returned") else { return false };
    let NodeKind::Notice { text, actions, .. } = &node.kind else { return false };
    let Some(button) = actions.first() else { return false };
    let Some(undo) = action(button) else { return false };
    let edge = Container::new(ctx, Surface::ViewportStatus)
        .area(egui::Id::unique("returned_design_views"))
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0));
    let clicked = edge
        .show(ctx, |ui| {
            Container::new(ui.ctx(), Surface::ViewportStatus)
                .show_frame(ui, Container::menu_frame(), ui.max_rect(), |ui| {
                    ui.set_width(280.0);
                    ui.horizontal(|ui| {
                        ui.label(resolve(text));
                        crate::button(ui, resolve(&undo.label), crate::Button::Normal).clicked()
                    })
                    .inner
                })
                .inner
        })
        .inner;
    if clicked {
        post(sink, module, &button.id);
    }
    if seconds_left.is_finite() {
        ctx.request_repaint_after(Duration::from_secs_f64(seconds_left.clamp(0.0, RETURNED_SECONDS)));
    }
    clicked
}

/// The compact sketch completion link and its hover/focus-paused clock.
pub fn sketch_finished(
    ui: &Ui,
    node: &Node,
    widget: egui::Id,
    width: f32,
    fit: impl FnOnce(egui::Vec2) -> Rect,
    lifetime: &mut toast::NoticeLifetime,
) -> Option<(toast::InlineNoticeShown, bool)> {
    let NodeKind::Notice { text, actions, .. } = &node.kind else { return None };
    let edit = actions.iter().find(|a| leaf(&a.id) == "edit").and_then(action)?;
    let (text, label) = (resolve(text), resolve(&edit.label));
    let free = fit(crate::measure_inline_notice(ui, &text, &label, width));
    let shown = toast::inline_notice(ui, free, widget, &text, &label)?;
    let expired = lifetime.advance(ui.input(|input| input.time), shown.held);
    if expired {
        ui.ctx().request_repaint();
    } else if !shown.held {
        ui.ctx().request_repaint_after(Duration::from_secs_f64(lifetime.remaining().clamp(0.01, STATUS_MS as f64 / 1000.0)));
    }
    Some((shown, expired))
}

pub fn loading_parts(ctx: &Context, view: Rect, node: &Node) {
    let NodeKind::Notice { text, .. } = &node.kind else { return };
    let t = Tokens::get();
    let at = egui::pos2(view.left() + 12.0, view.bottom() - 12.0);
    Container::new(ctx, Surface::Toast)
        .area(egui::Id::unique("open_meshing"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(at)
        .interactable(false)
        .show(ctx, |ui| {
            let frame = Container::popup_frame(ui.style()).fill(t.panel);
            Container::show_backing(ui, frame, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new(resolve(text)).color(t.text));
                });
            });
        });
}

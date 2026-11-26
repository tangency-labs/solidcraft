use std::collections::BTreeMap;

use crate as ui_kit;
use egui::{
    Context, LayerId, Rect, Ui,
    epaint::{ClippedShape, Shape},
    layers::{PaintList, ShapeIdx},
};
use solidcraft_panel_layout::{Destination, Direction, InstanceId, Zone};
use solidcraft_theme::Tokens;

use super::interaction::{HostDropTargetId, HostPreview};
use super::layout::{HostLayout, HostSection};
use super::workspace::egui_rect;

/// The draw range of a real panel from this egui pass. Widget input and the
/// runtime's published geometry retain their committed identities.
pub(super) struct CardPaint {
    pub instance: InstanceId,
    pub layer: LayerId,
    pub bounds: Rect,
    pub committed_bounds: Rect,
    pub start: usize,
    pub end: usize,
}

pub(super) fn shape_count(ctx: &Context, layer: LayerId) -> usize {
    ctx.graphics(|graphics| graphics.get(layer).map_or(0, |list| list.next_idx().0))
}

#[derive(Default)]
pub(super) struct DragPaint {
    slides: BTreeMap<InstanceId, Slide>,
    floating: bool,
    /// Where the held panel was drawn this pass.
    pub shown: Option<Rect>,
}

struct Slide {
    from: Rect,
    to: Rect,
    started: f64,
}

impl Slide {
    fn current(&self, now: f64, duration: f32) -> (Rect, bool) {
        if duration <= 0.0 || self.from == self.to {
            return (self.to, false);
        }
        let time = ((now - self.started) as f32 / duration).clamp(0.0, 1.0);
        let progress = solidcraft_theme::panel_motion_ease(time);
        (Rect::from_min_max(self.from.min.lerp(self.to.min, progress), self.from.max.lerp(self.to.max, progress)), time < 1.0)
    }
}

impl DragPaint {
    pub fn active(&self) -> bool {
        !self.slides.is_empty()
    }

    pub fn clear(&mut self) {
        self.slides.clear();
        self.floating = false;
        self.shown = None;
    }

    /// Reuse the shapes painted by the retained panels. The proposed layout
    /// cannot run a second body, move focus, publish input, or write preferences.
    pub fn show(
        &mut self,
        ui: &Ui,
        cards: &[CardPaint],
        layout: &HostLayout,
        source: Option<&InstanceId>,
        landing: Option<&HostPreview>,
        carried: Option<Rect>,
        reduced_motion: bool,
    ) -> Option<Rect> {
        let now = ui.input(|input| input.time);
        let duration = solidcraft_theme::panel_motion_duration(ui.ctx(), reduced_motion);
        let clip = ui.clip_rect().intersect(egui_rect(layout.capacity));
        let mut moving = false;
        let mut highlight_bounds = None;
        // `carried` (float on empty drop) keeps the held panel drawn, as it is,
        // under the pointer wherever it has no landing yet.
        let full = carried.is_some();
        let carried = carried.filter(|_| landing.is_none());
        let floating = carried.is_some() || landing.is_some_and(|preview| preview.target == Some(HostDropTargetId::Float));
        self.shown = None;
        let receiver = landing.and_then(|preview| match &preview.destination {
            Some(Destination::JoinTab { section, .. }) => layout.sections.iter().find(|card| card.section == *section).map(|card| &card.instance),
            _ => None,
        });

        for card in cards {
            let preview = source == Some(&card.instance) && receiver != Some(&card.instance);
            let target = (!preview || landing.is_some())
                .then(|| layout.sections.iter().find(|section| section.instance == card.instance).map(|section| egui_rect(section.outer)))
                .flatten()
                .or(carried.filter(|_| preview));
            let Some(target) = target else {
                if preview {
                    self.slides.remove(&card.instance);
                }
                replace_shapes(ui.ctx(), card, None, clip, 1.0);
                continue;
            };
            // The title follows the pointer between destinations. Once there is
            // a landing, reveal the preview there instead of flashing the old dock.
            let initial = if preview { target } else { card.committed_bounds };
            let slide = self.slides.entry(card.instance.clone()).or_insert(Slide { from: initial, to: initial, started: now });
            let (current, _) = slide.current(now, duration);
            if slide.to != target {
                // A floating landing moves with the pointer; easing would trail it.
                let from = if preview && floating && self.floating { target } else { current };
                *slide = Slide { from, to: target, started: now };
            }
            let (bounds, animated) = slide.current(now, duration);
            moving |= animated;
            if receiver.or(source) == Some(&card.instance) {
                highlight_bounds = Some(bounds);
            }
            if preview {
                self.shown = Some(bounds);
            }
            if preview && carried.is_some() {
                replace_shapes(ui.ctx(), card, Some(bounds), ui.clip_rect(), 1.0);
            } else if bounds != card.bounds || preview {
                replace_shapes(ui.ctx(), card, Some(bounds), clip, if preview && !full { 0.68 } else { 1.0 });
            }
        }
        self.floating = floating;
        if moving {
            ui.ctx().request_repaint();
        } else if source.is_none() {
            self.clear();
        }
        highlight_bounds
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// A copy of a panel's body paint from this pass, for the desktop window a
/// drag would open it in. Like the in-app preview, it runs no second body.
pub struct WindowCard {
    bounds: Rect,
    shapes: Vec<ClippedShape>,
    /// How high the card's row of actions is at the top of the copy; 0 without one.
    action_row: f32,
}

#[cfg(not(target_arch = "wasm32"))]
impl WindowCard {
    /// `body` is the part of the card below its header, whose top `action_row`
    /// is the card's row of actions.
    pub(super) fn copy(ctx: &Context, card: &CardPaint, body: Rect, action_row: f32) -> Self {
        let shapes = ctx.graphics(|graphics| graphics.get(card.layer).map_or_else(Vec::new, |list| card_entries(list, card).cloned().collect()));
        Self { bounds: body, shapes, action_row: action_row.clamp(0.0, body.height().max(0.0)) }
    }

    /// A copy made of `shapes` painted in `body`, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn of(body: Rect, shapes: Vec<ClippedShape>, action_row: f32) -> Self {
        Self { bounds: body, shapes, action_row }
    }

    /// Paint the panel's body at `bounds` on `ui`'s layer.
    pub fn paint(&self, ui: &Ui, bounds: Rect) {
        self.paint_clipped(ui, bounds, ui.clip_rect());
    }

    /// As `paint`, without the card's row of actions: what is below that row
    /// starts at the top of `bounds`.
    pub fn paint_body(&self, ui: &Ui, bounds: Rect) {
        let whole = Rect::from_min_max(bounds.min - egui::vec2(0.0, self.action_row), bounds.max);
        self.paint_clipped(ui, whole, ui.clip_rect().intersect(bounds));
    }

    fn paint_clipped(&self, ui: &Ui, bounds: Rect, clip: Rect) {
        ui.ctx().graphics_mut(|graphics| {
            let list = graphics.entry(ui.layer_id());
            for (clip, shape) in relocated(self.shapes.iter().cloned(), self.bounds, bounds, clip, 1.0) {
                list.add(clip, shape);
            }
        });
    }
}

fn card_entries<'a>(list: &'a PaintList, card: &CardPaint) -> impl Iterator<Item = &'a ClippedShape> {
    list.all_entries().skip(card.start).take(card.end.saturating_sub(card.start))
}

fn replace_shapes(ctx: &Context, card: &CardPaint, bounds: Option<Rect>, clip: Rect, opacity: f32) {
    ctx.graphics_mut(|graphics| {
        let Some(list) = graphics.get_mut(card.layer) else { return };
        let shapes: Vec<_> = if bounds.is_some() { card_entries(list, card).cloned().collect() } else { Vec::new() };
        for index in card.start..card.end {
            list.set(ShapeIdx(index), Rect::NOTHING, Shape::Noop);
        }
        let Some(bounds) = bounds else { return };
        for (clip, shape) in relocated(shapes, card.bounds, bounds, clip, opacity) {
            list.add(clip, shape);
        }
    });
}

/// `shapes` painted inside `original`, moved to `bounds` and clipped to `clip`.
fn relocated(
    shapes: impl IntoIterator<Item = ClippedShape>,
    original: Rect,
    bounds: Rect,
    clip: Rect,
    opacity: f32,
) -> impl Iterator<Item = (Rect, Shape)> {
    let visible = bounds.intersect(clip);
    let offset = bounds.min - original.min;
    shapes.into_iter().filter(move |_| visible.is_positive()).filter_map(move |ClippedShape { clip_rect, mut shape, .. }| {
        let old = clip_rect.intersect(original);
        let translated = if relocate_shape(&mut shape, original, bounds) { visible } else { old.translate(offset).intersect(visible) };
        if !translated.is_positive() {
            return None;
        }
        if opacity < 1.0 {
            egui::epaint::shape_transform::adjust_colors(&mut shape, move |color| {
                if *color != egui::Color32::PLACEHOLDER {
                    *color = color.gamma_multiply(opacity);
                }
            });
        }
        Some((translated, shape))
    })
}

// The captured frame already carries the correct fill, stroke, radius
// and transparency. Resize that rectangle instead of painting a second frame.
fn relocate_shape(shape: &mut Shape, original: Rect, bounds: Rect) -> bool {
    if let Shape::Vec(shapes) = shape {
        return shapes.iter_mut().fold(false, |resized, shape| relocate_shape(shape, original, bounds) | resized);
    }
    let inset = Tokens::get().space_4;
    if let Shape::Rect(frame) = shape
        && (frame.rect.min - original.min).abs().max_elem() <= inset
        && (frame.rect.max - original.max).abs().max_elem() <= inset
    {
        frame.rect = Rect::from_min_max(bounds.min + (frame.rect.min - original.min), bounds.max + (frame.rect.max - original.max));
        return true;
    }
    shape.translate(bounds.min - original.min);
    false
}

pub(super) fn paint_unmounted(ui: &Ui, layout: &HostLayout, section: &HostSection, title: &str, dragged: bool) {
    let bounds = egui_rect(section.outer);
    let clip = bounds.intersect(egui_rect(layout.capacity)).intersect(ui.clip_rect());
    if !clip.is_positive() {
        return;
    }
    let mut painter = ui.painter().with_clip_rect(clip);
    if dragged {
        painter.multiply_opacity(0.68);
    }
    let tokens = Tokens::get();
    let frame = ui_kit::panel_host_frame(ui.ctx(), section.zone == Zone::Floating);
    ui_kit::Container::paint_frame(&painter, frame, bounds);
    let header = egui_rect(section.header);
    let title = painter.layout_no_wrap(title.to_owned(), egui::FontId::proportional(tokens.font_heading), tokens.form_ink);
    let x = if layout.direction == Direction::Rtl { header.right() - tokens.space_8 - title.size().x } else { header.left() + tokens.space_8 };
    painter.with_clip_rect(header.intersect(clip)).galley(egui::pos2(x, header.center().y - title.size().y / 2.0), title, tokens.form_ink);
}

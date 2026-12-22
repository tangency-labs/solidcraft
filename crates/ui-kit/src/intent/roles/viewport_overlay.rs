use super::super::text::resolve;
use crate::{StatusAction, StatusItem, StatusKind, StatusPresentation};
use egui::{Align2, Context, FontId, Painter, Rect, Ui, pos2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Node, NodeKind};

/// Keep the swap cue at the edges, even when a face fills the entire view. Paint only,
/// so picking and navigation still reach the model underneath.
pub fn swapped_visibility(painter: &Painter, rect: Rect) {
    let t = Tokens::view();
    let inner = rect.shrink(t.space_6);
    if !inner.is_finite() || !inner.is_positive() {
        return;
    }
    let bands = [
        Rect::from_min_max(rect.min, pos2(rect.right(), inner.top())),
        Rect::from_min_max(pos2(rect.left(), inner.bottom()), rect.max),
        Rect::from_min_max(pos2(rect.left(), inner.top()), inner.left_bottom()),
        Rect::from_min_max(inner.right_top(), pos2(rect.right(), inner.bottom())),
    ];
    let stroke = egui::Stroke::new(1.5, t.accent);
    for band in bands {
        painter.rect_filled(band, 0.0, t.panel.gamma_multiply(0.85));
        crate::dash::hatch(painter, band, stroke);
    }
}

pub fn note(painter: &Painter, rect: Rect, node: &Node) {
    let NodeKind::Text { text, .. } = &node.kind else { return };
    let t = Tokens::get();
    let text = resolve(text);
    match node.id.as_str() {
        "viewport_overlay/placement" => {
            painter.text(pos2(rect.center().x, rect.bottom() - 24.0), Align2::CENTER_BOTTOM, text, FontId::proportional(t.font_button), t.error);
        }
        "viewport_overlay/unavailable" => {
            let galley = painter.layout(text, FontId::proportional(t.font_body), t.text, (rect.width() * 0.6).max(200.0));
            painter.galley(rect.center() - galley.size() / 2.0, galley, t.text);
        }
        "viewport_overlay/preparing" => {
            painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(t.font_body), t.text_dim);
        }
        _ => {}
    }
}

/// Host interaction state for one Classic pill. Its text comes from the module.
pub struct StatusControls {
    pub id: String,
    pub kind: StatusKind,
    pub has_key: bool,
    pub editable: bool,
    pub clear_key: Option<String>,
}

impl StatusControls {
    pub fn item(self, node: Node) -> Option<StatusItem> {
        let NodeKind::StatusItem { label, value, .. } = node.kind else { return None };
        Some(StatusItem {
            id: self.id,
            kind: self.kind,
            name: resolve(&label),
            setting: resolve(&value),
            has_key: self.has_key,
            editable: self.editable,
            clear_key: self.clear_key,
        })
    }
}

pub fn row(
    ctx: &Context,
    free: Rect,
    described: Vec<(Node, StatusControls)>,
    summary: Option<&str>,
    state: &mut StatusPresentation,
    details: impl FnMut(&mut Ui, &str),
) -> Vec<StatusAction> {
    let items: Vec<_> = described.into_iter().filter_map(|(node, c)| c.item(node)).collect();
    if let Some(newest) = summary {
        crate::viewport_status_summary(ctx, free, &items, newest, state, details)
    } else {
        crate::viewport_status_row(ctx, free, &items, state, details)
    }
}

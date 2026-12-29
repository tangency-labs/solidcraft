//! One screen-space value, with a fixed suffix and an expanding caption.
//! Measurement is independent of hover, focus and the edit buffer.
use super::{Editor, Label, editable, resolve, semantics, widget_id};
use egui::{Align2, FontId, Id, Rect, Response, Stroke, Ui, Vec2, vec2};
use solidcraft_theme::{TabAccent, Tokens};
use solidcraft_ui_intent::{InstanceEpoch, NodeKind, ValueType};

pub(super) struct Reading<'a> {
    pub size: Vec2,
    id: Id,
    input: Id,
    name: String,
    number: &'a str,
    unit: &'a str,
    unit_width: f32,
    compact: f32,
    number_width: f32,
}

impl<'a> Reading<'a> {
    pub fn new(ui: &Ui, instance: &InstanceEpoch, label: &Label<'a>, primary: Id) -> Option<Self> {
        let NodeKind::Value(v) = &label.field.kind else { return None };
        if !editable(v) {
            return None;
        }
        let name = resolve(v.label.as_ref()?);
        let id = widget_id(instance, &label.field.id).with(("reading", ui.scope_id()));
        let (number, unit, input) = match v.ty {
            ValueType::Angle => (label.text.strip_suffix('\u{b0}')?, "\u{b0}", id.with("input")),
            ValueType::Length => {
                let (value, unit) = label.text.rsplit_once(' ')?;
                (value, unit, primary)
            }
            _ => return None,
        };
        let t = Tokens::get();
        let measure = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), FontId::proportional(t.font_body), t.text).size();
        let digits = measure(number);
        let unit_width = measure(unit).x;
        let number_width = digits.x.max(measure("000.00").x) + t.space_4;
        let fixed = unit_width + t.space_3 + 2.0 * t.space_6;
        let compact = fixed + digits.x;
        let size = vec2(fixed + number_width + measure(&name).x + t.space_6, digits.y + t.space_8);
        Some(Self { size, id, input, name, number, unit, unit_width, compact, number_width })
    }

    pub fn show(self, ui: &mut Ui, bounds: Rect, editor: Option<&mut Editor>) -> Response {
        let t = Tokens::get();
        let motion = self.id.with("expand");
        let reveal =
            |fraction: f32| Rect::from_min_max(bounds.right_top() - vec2(egui::lerp(self.compact..=bounds.width(), fraction), 0.0), bounds.max);
        // Hit-test only the visible surface. Once revealed, the caption is
        // part of that surface too, so crossing onto it never closes it.
        let last = ui.ctx().data(|d| d.get_temp::<f32>(motion)).unwrap_or_default();
        let editing = editor.is_some();
        let hot = ui.rect_contains_pointer(reveal(last));
        let amount = ui.ctx().animate_bool_with_time(motion, hot || editing, 0.1);
        ui.ctx().data_mut(|d| d.insert_temp(motion, amount));
        let rect = reveal(amount);
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        let font = FontId::proportional(t.font_body);
        let accent = TabAccent::number_focus_color(ui);
        painter.rect_filled(rect, t.radius_sm, t.input_fill());
        if hot || editing {
            painter.rect_stroke(
                rect,
                t.radius_sm,
                Stroke::new(if editing { 1.5 } else { 1.0 }, if editing { accent } else { t.text_dim }),
                egui::StrokeKind::Inside,
            );
        }
        let end = bounds.right_center() - vec2(t.space_6, 0.);
        painter.text(end, Align2::RIGHT_CENTER, self.unit, font.clone(), t.text_dim);
        let right = end - vec2(self.unit_width + t.space_3, 0.);
        if amount > 0.0 {
            painter.text(
                bounds.left_center() + vec2(t.space_6, 0.),
                Align2::LEFT_CENTER,
                &self.name,
                font.clone(),
                t.text_dim.gamma_multiply(amount),
            );
        }
        if let Some(edit) = editor {
            let area = Rect::from_center_size(right - vec2(self.number_width * 0.5, 0.), vec2(self.number_width, bounds.height() - t.space_4));
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(self.id).max_rect(area));
            child.set_clip_rect(painter.clip_rect().intersect(area));
            if std::mem::take(&mut edit.focus_on_open) {
                child.memory_mut(|m| m.request_focus(self.input));
                crate::select_all_text(child.ctx(), self.input, &edit.text);
            }
            let mut response = child.put(
                area,
                egui::TextEdit::singleline(&mut edit.text)
                    .id(self.input)
                    .frame(egui::Frame::NONE)
                    .margin(0)
                    .font(font)
                    .text_color(t.text)
                    .desired_width(area.width())
                    .align(Align2::RIGHT_CENTER),
            );
            crate::text_menu::menu(&child, &mut response, &mut edit.text, crate::text_menu::Field::LINE);
            crate::note_value_focus(ui.ctx(), &response);
            semantics(&response, egui::accesskit::Role::TextInput, &self.name);
            response
        } else {
            painter.text(right, Align2::RIGHT_CENTER, self.number, font, t.text);
            let response = ui.interact(rect, self.id, egui::Sense::click()).on_hover_cursor(egui::CursorIcon::Text);
            semantics(&response, egui::accesskit::Role::Button, &format!("{} {} {}", self.name, self.number, self.unit));
            response
        }
    }
}

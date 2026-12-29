//! One screen-space value, with a fixed suffix and an expanding caption.
//! Measurement is independent of hover, focus and the edit buffer.
use super::{Editor, Label, editable, resolve, semantics, widget_id};
use egui::{Align2, FontId, Id, Rect, Response, Stroke, Ui, Vec2, vec2};
use solidcraft_theme::{TabAccent, Tokens};
use solidcraft_ui_intent::{InstanceEpoch, NodeKind, ValueType};

pub(super) struct Reading<'a> {
    pub compact_size: Vec2,
    pub last_reveal: f32,
    id: Id,
    input: Id,
    name: String,
    number: &'a str,
    unit: &'a str,
    unit_width: f32,
    expanded_width: f32,
    number_width: f32,
    spare: f32,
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
        let compact_size = vec2(fixed + digits.x, digits.y + t.space_8);
        let expanded_width = fixed + number_width + measure(&name).x + t.space_6;
        let last_reveal = ui.ctx().data(|d| d.get_temp::<f32>(id.with("expand"))).unwrap_or_default();
        Some(Self {
            spare: number_width - digits.x,
            compact_size,
            last_reveal,
            id,
            input,
            name,
            number,
            unit,
            unit_width,
            expanded_width,
            number_width,
        })
    }

    pub fn show(self, ui: &mut Ui, compact: Rect, editor: Option<&mut Editor>, panels: &[Rect]) -> Response {
        let t = Tokens::get();
        let motion = self.id.with("expand");
        // A foreground panel would hide the caption. Use the spare space
        // in the numeric field first, keeping the suffix stationary.
        let edge = panels
            .iter()
            .filter(|p| p.right() <= compact.left() && p.top() < compact.bottom() && p.bottom() > compact.top())
            .map(|p| p.right() + t.space_2)
            .fold(ui.clip_rect().left(), f32::max);
        let left = edge.max(compact.right() - self.expanded_width);
        let trim = (self.expanded_width - (compact.right() - left)).clamp(0., self.spare);
        let number_width = self.number_width - trim;
        let expanded_width = self.expanded_width - trim;
        let reveal = |fraction: f32| {
            let x = egui::lerp(compact.left()..=left, fraction);
            let right = egui::lerp(compact.right()..=compact.right().max(left + expanded_width), fraction);
            Rect::from_min_max(egui::pos2(x, compact.top()), egui::pos2(right, compact.bottom()))
        };
        // Hit-test only the visible surface. Once revealed, the caption is
        // part of that surface too, so crossing onto it never closes it.
        let editing = editor.is_some();
        let hot = ui.rect_contains_pointer(reveal(self.last_reveal));
        let amount = ui.ctx().animate_bool_with_time(motion, hot || editing, 0.05);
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
        let end = rect.right_center() - vec2(t.space_6, 0.);
        painter.text(end, Align2::RIGHT_CENTER, self.unit, font.clone(), t.text_dim);
        let right = end - vec2(self.unit_width + t.space_3, 0.);
        if amount > 0.0 {
            painter.text(
                reveal(1.).left_center() + vec2(t.space_6, 0.),
                Align2::LEFT_CENTER,
                &self.name,
                font.clone(),
                t.text_dim.gamma_multiply(amount),
            );
        }
        if let Some(edit) = editor {
            let area = Rect::from_center_size(right - vec2(number_width * 0.5, 0.), vec2(number_width, rect.height() - t.space_4));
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

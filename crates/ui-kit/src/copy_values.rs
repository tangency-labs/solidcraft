//! A cell whose numbers can be copied one by one ([`copy_values`], #45709).

use egui::{Rect, Response, Ui, pos2, vec2};
use solidcraft_theme::Tokens;

use super::BackingTooltipExt as _;

/// How far the target around a number reaches past its digits to the left and right.
const REACH: f32 = 3.0;

/// A number in the text of [`Values`].
#[derive(Clone, Debug)]
struct Number {
    /// Its place in the text, in characters.
    from: usize,
    to: usize,
    /// Its digits as shown, the unit it is copied with (empty for none) and what it reads as.
    digits: String,
    unit: String,
    name: String,
}

impl Number {
    fn with_unit(&self) -> String {
        // The degree sign stands at its number, any other unit after a space.
        let gap = if self.unit.is_empty() || self.unit == "°" { "" } else { " " };
        format!("{}{gap}{}", self.digits, self.unit)
    }

    /// The number alone, for a spreadsheet: with a decimal point and, where it has one, with a
    /// decimal comma.
    fn alone(&self) -> Vec<String> {
        let mut forms = vec![self.digits.clone()];
        if self.digits.contains('.') {
            forms.push(self.digits.replace('.', ","));
        }
        forms
    }
}

/// The text of a [`copy_values`] cell, piece by piece: plain text and the numbers in it.
#[derive(Clone, Debug, Default)]
pub struct Values {
    text: String,
    numbers: Vec<Number>,
}

impl Values {
    /// Text that is no number of its own: brackets, separators, units, words.
    pub fn text(mut self, text: &str) -> Self {
        self.text.push_str(text);
        self
    }

    /// `digits` as shown, copied with `unit` (which the text shows where it wants to) and read
    /// as `name` ("Center of mass Y"). A reading that is no number shows and is never copied
    /// alone.
    pub fn number(mut self, digits: &str, unit: &str, name: &str) -> Self {
        let from = self.text.chars().count();
        self.text.push_str(digits);
        if digits.parse::<f64>().is_ok_and(f64::is_finite) {
            let to = self.text.chars().count();
            self.numbers.push(Number { from, to, digits: digits.to_owned(), unit: unit.to_owned(), name: name.to_owned() });
        }
        self
    }

    /// The whole text, as shown and as copied together.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The numbers with a target of their own: none when the only one is all the cell says.
    fn targets(&self) -> &[Number] {
        match self.numbers.as_slice() {
            [one] if one.with_unit() == self.text => &[],
            numbers => numbers,
        }
    }
}

/// A row in the menu that copies `text` and says exactly that.
fn copy_item(index: usize, text: &str) -> super::Item {
    super::Item::action(&format!("copy_value_{index}"), &solidcraft_ui_text::tr_by_id("ui.copy_text").replace("{text}", text), "copy")
}

/// The right-click (or Shift+F10) menu of `response`: a row for each text in `groups`, with a line
/// between the groups. The text picked.
fn copy_menu(response: &Response, groups: &[Vec<String>]) -> Option<String> {
    if !super::Menu::context_active(response) {
        return None;
    }
    let mut items = Vec::new();
    let mut texts = Vec::new();
    for group in groups.iter().filter(|g| !g.is_empty()) {
        if !items.is_empty() {
            items.push(super::Item::sep());
        }
        for text in group {
            items.push(copy_item(texts.len(), text));
            texts.push(text.clone());
        }
    }
    let picked = super::Menu::context_items(response, &items)?;
    texts.into_iter().enumerate().find(|(i, _)| picked.id == format!("copy_value_{i}")).map(|(_, text)| text)
}

/// A copy target over `rect`: hover and focus mark it, and it keeps a press that moves, which then
/// copies nothing and drags nothing.
fn target(ui: &Ui, rect: Rect, id: egui::Id, (name, text): (&str, &str), tip: &str) -> Response {
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    let name = format!("{name}: {text}");
    // Its value is the text, as a label's is; it is named and acts as a button.
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name));
    let t = Tokens::get();
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, t.radius_sm, t.form_primary.gamma_multiply(0.18));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.0, t.form_primary), egui::StrokeKind::Inside);
    }
    solidcraft_ui_registry::publish_handle(&format!("dialog:value:{name}"), rect.center());
    response.backing_on_hover_text(tip)
}

/// A value cell with several numbers in it (a point, a size, a mass and a volume): a click on a
/// number copies that number with its unit, a click beside the numbers the whole text, as
/// [`super::copy_cell`] does. Each tooltip gives the text it copies, and the right-click menu
/// copies a number without its unit too. `name` is what the cell reads as ("Center of mass"). The
/// targets take keyboard focus: Enter or Space copies, Shift+F10 opens the menu. A press that
/// moves copies nothing and does not drag the window. True when something was copied.
///
/// A number the cell has no room for has no target; the cell's menu copies it.
pub fn copy_values(ui: &mut Ui, values: &Values, name: &str) -> bool {
    let t = Tokens::get();
    let font = egui::FontId::proportional(t.font_label);
    let rect = ui.allocate_space(vec2(super::dimension(ui.available_width()), super::row_height())).1;
    let line = ui.painter().layout_no_wrap(values.text.clone(), font.clone(), t.form_ink);
    let elided = line.size().x > rect.width();
    let room = if elided { rect.width() - ui.painter().layout_no_wrap("…".to_owned(), font.clone(), t.form_ink).size().x } else { rect.width() };
    let hint = |text: &str| {
        let click = solidcraft_ui_text::tr_by_id("ui.copy_text_hint").replace("{text}", text);
        format!("{click}\n{}", solidcraft_ui_text::tr_by_id("ui.copy_text_more"))
    };
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let numbers = values.targets();
    let cell = target(ui, rect, id, (name, &values.text), &hint(&values.text));
    solidcraft_ui_registry::publish_rect(&format!("dialog:cell:{}", values.text), rect);
    solidcraft_ui_registry::publish_handle(&format!("dialog:cell:{}", values.text), rect.center());
    let mut copied = cell.clicked().then(|| values.text.clone());
    let whole = vec![values.text.clone()];
    let mut on_number = false;
    for (i, number) in numbers.iter().enumerate() {
        let x = |at: usize| line.pos_from_cursor(egui::text::CCursor::new(at)).left();
        let (from, to) = (x(number.from), x(number.to));
        if to > room {
            break;
        }
        let around = Rect::from_min_max(
            pos2(rect.left() + (from - REACH).max(0.0), rect.top() + t.space_4),
            pos2((rect.left() + to + REACH).min(rect.right()), rect.bottom() - t.space_4),
        );
        let with_unit = number.with_unit();
        // Not `id.with(i)`: egui names the cell's own tooltips so.
        let response = target(ui, around, id.with(("number", i)), (&number.name, &with_unit), &hint(&with_unit));
        on_number |= response.contains_pointer();
        if response.clicked() {
            copied = Some(with_unit.clone());
        }
        let mut own = vec![with_unit];
        own.extend(number.alone());
        own.dedup();
        copied = copy_menu(&response, &[own, whole.clone()]).or(copied);
    }
    // The cell lies under its numbers too: a right-click on one of them is not for the cell.
    let right = egui::PointerButton::Secondary;
    if !on_number || !ui.input(|i| i.pointer.button_pressed(right) || i.pointer.button_down(right) || i.pointer.button_released(right)) {
        let more = match values.numbers.as_slice() {
            [one] => one.alone(),
            several => several.iter().map(Number::with_unit).collect(),
        };
        copied = copy_menu(&cell, &[whole, more]).or(copied);
    }
    super::text::paint_text(ui, rect, &values.text, font, t.form_ink, false);
    let Some(text) = copied else { return false };
    ui.ctx().copy_text(text);
    true
}

#[cfg(test)]
#[path = "copy_values_tests.rs"]
mod tests;

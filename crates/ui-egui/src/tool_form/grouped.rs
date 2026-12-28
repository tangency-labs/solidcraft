//! A searchable list under headings, each row with a dimmed detail at its end.
use super::GroupedOption;
use crate::ui_kit::{self as kit, SearchOption, SearchRowPaint, SearchRowPainter};
use egui::{Align2, Color32, FontId, Rect, Ui};
use solidcraft_theme::Tokens;

struct Rows<'a>(&'a [GroupedOption]);

impl Rows<'_> {
    fn row(&self, option: &SearchOption<'_>) -> Option<&GroupedOption> {
        self.0.iter().find(|row| row.key == option.value)
    }
}

impl SearchRowPainter for Rows<'_> {
    fn heading(&self, option: &SearchOption<'_>) -> Option<&str> {
        self.row(option).map(|row| row.heading.as_str()).filter(|heading| !heading.is_empty())
    }
    fn paint_row(&mut self, ui: &mut Ui, rect: Rect, option: &SearchOption<'_>, ink: Color32) -> SearchRowPaint {
        let Some(row) = self.row(option).filter(|row| !row.detail.is_empty()) else { return SearchRowPaint::Fallback };
        let t = Tokens::get();
        let detail =
            kit::paint_anchored(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, &row.detail, FontId::proportional(t.font_small), t.form_dim);
        let galley = super::catalog::fitted(ui, &row.label, detail.left() - t.space_6 - rect.left(), ink);
        let elided = galley.elided;
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        ui.painter().galley(egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0 - rise), galley, ink);
        if elided { SearchRowPaint::PaintedTruncated } else { SearchRowPaint::Painted }
    }
}

pub(super) fn show(
    ui: &mut Ui,
    id: &str,
    label: &str,
    current: &str,
    options: &dyn Fn() -> Vec<GroupedOption>,
    selected: &mut Option<String>,
) -> Rect {
    kit::row(ui, label, |ui| {
        let widget = ui.make_persistent_id(egui::IdSalt::new(id));
        let rows = if egui::ComboBox::is_open(ui.ctx(), widget) { options() } else { Vec::new() };
        let targets: Vec<String> = rows.iter().map(|row| format!("dialog:{id}:{}", row.key)).collect();
        let listed: Vec<_> =
            rows.iter().zip(&targets).map(|(row, target)| SearchOption { value: &row.key, label: &row.label, handle: Some(target) }).collect();
        let mut filter = ui.data(|data| data.get_temp::<String>(widget.with("filter"))).unwrap_or_default();
        *selected = kit::searchable_dropdown_fitting_with_painter(ui, id, current, &mut filter, &listed, None, true, &mut Rows(&rows));
        if selected.is_some() {
            filter.clear();
        }
        ui.data_mut(|data| data.insert_temp(widget.with("filter"), filter));
        ui.response()
    })
    .rect
}

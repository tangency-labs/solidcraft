//! What an exported FBX file leaves out or changes: a window that lists it once the file is written,
//! so that nothing is missing unnoticed. Each line is in Messages too.

use solidcraft_ui_text::Locale;

use crate::{SolveApp, ui_kit};

/// What the exporters say of a file, as `file.export` words it in English, by the ids that
/// translate it.
const NOTES: [&str; 8] = [
    "scene_note.point_clouds",
    "scene_note.joints",
    "scene_note.threads",
    "scene_note.sketches",
    "scene_note.renamed",
    "scene_note.glass_blender",
    "scene_note.glass_unity",
    "scene_note.render_setup",
];

/// `text` in the language `locale`, when it is one of [`NOTES`].
pub(crate) fn translated(locale: Locale, text: &str) -> Option<String> {
    let english = Locale::for_language("en");
    NOTES.iter().find_map(|id| Some(locale.format(id, &filled(english.text(id), text)?)))
}

/// What stands in `text` for each `{name}` of `template`, when it is the template filled in. A name
/// of the design may hold words of the template too, so a number has to be one.
fn filled<'a>(template: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let (start, template) = template.split_once('{')?;
    let text = text.strip_prefix(start)?;
    let (name, rest) = template.split_once('}')?;
    let fits = |value: &str| !matches!(name, "count" | "width" | "bytes") || value.parse::<f64>().is_ok();
    let Some((between, _)) = rest.split_once('{') else {
        return Some(vec![(name, text.strip_suffix(rest).filter(|value| fits(value))?)]);
    };
    text.match_indices(between).filter_map(|(at, _)| text.split_at_checked(at)).filter(|(value, _)| fits(value)).find_map(|(value, after)| {
        let mut out = vec![(name, value)];
        out.extend(filled(rest, after)?);
        Some(out)
    })
}

/// A file written, and what its writer says of it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportReport {
    pub file: String,
    pub lines: Vec<String>,
}

/// Keeps `lines` for [`show`] when the file is an FBX one.
pub(crate) fn offer(app: &mut SolveApp, path: &str, format: Option<&str>, lines: Vec<String>) {
    use solidcraft_engine::io::Format;
    if Format::from_name(format.unwrap_or(path)).is_ok_and(|format| format == Format::FBX) && !lines.is_empty() {
        app.export_report = Some(ExportReport { file: crate::display_user_path(path).to_string(), lines });
    }
}

/// The window, until it is closed.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(report) = app.export_report.as_ref() else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let title = tr!("export_report.title");
    let mut confirm = ui_kit::Confirm::new(egui::Id::unique("sc_export_report"), "export", title).tone(ui_kit::Tone::Warning).actions(
        tr!("import_report.ok"),
        "",
        None,
    );
    confirm.window = confirm.window.cards(2.5);
    let heading = tr!("export_report.heading", file = &report.file);
    let (closed, action) = confirm.show(ctx, true, |ui| {
        ui_kit::text(ui, &heading, ui_kit::Text::Report("export_report_heading", false));
        let columns = [ui_kit::Column::new(tr!("report.description"), 1.0).flex()];
        egui::ScrollArea::vertical().id_salt("export_report_lines").max_height(ui_kit::table_row_height() * 10.0).show(ui, |ui| {
            ui_kit::table_custom(ui, "export_report", &columns, "", |ui, table| {
                for (i, line) in report.lines.iter().enumerate() {
                    table.row(ui, &i.to_string(), false, |row| {
                        row.cell(|ui| ui_kit::text(ui, line, ui_kit::Text::Report("export_report_line", false)));
                    });
                }
            });
        });
    });
    if closed || action != ui_kit::Action::None {
        app.export_report = None;
    }
}

//! Drawing's entry choices before a sheet is open (D19).

use egui::{Rect, RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::{Drawing, gost, template};
use solidcraft_engine::geom::cell::Projection;
use solidcraft_engine::geom::drawing_sheet::{DrawingBorderProfile, Orientation, PaperSize, Sheet, SheetSize};
use solidcraft_engine::geom::title_block::TitleBlock;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Container, Surface, type_face::RichTextExt as _};

use super::panels::{self, PaperChoice};

pub(super) struct BlankSheet {
    paper: PaperChoice,
    name: String,
    /// An explicit replacement border; none keeps the preferred template's profile.
    border: Option<usize>,
    /// An explicit title block choice: an index into `NAMED_BLOCKS`, or its length for none;
    /// none keeps the preferred template's block.
    title_block: Option<usize>,
    /// The preferred template's own sheet settings, what an untouched choice keeps.
    template_border: Option<Option<DrawingBorderProfile>>,
    template_block: Option<Option<TitleBlock>>,
    /// The user edited the paper before the preferred template finished loading.
    paper_edited: bool,
    /// The user chose a border before the preferred template finished loading.
    border_edited: bool,
    /// The user chose a title block before the preferred template finished loading.
    title_block_edited: bool,
    /// The template request the form displays: the preferred template at open, its language and
    /// the app's projection and font defaults for it. Creation stays bound to this request even if
    /// the preference changes while the form is open.
    template_request: Value,
    /// A template file on its own thread; its result is applied only while this same form is open.
    #[cfg(not(target_arch = "wasm32"))]
    template_load: Option<crate::starting::Worker<Option<Drawing>>>,
}

impl BlankSheet {
    fn defaults(assembly: bool) -> Self {
        let size = if assembly { PaperSize::A2 } else { PaperSize::A3 };
        Self {
            paper: PaperChoice::new(Sheet { size: SheetSize::Standard(size), orientation: Orientation::Landscape }),
            name: String::new(),
            border: Some(0),
            title_block: Some(0),
            template_border: None,
            template_block: None,
            paper_edited: false,
            border_edited: false,
            title_block_edited: false,
            template_request: Value::Null,
            #[cfg(not(target_arch = "wasm32"))]
            template_load: None,
        }
    }

    fn new(app: &SolveApp, ctx: &egui::Context) -> Self {
        let mut form = Self::defaults(template::is_assembly(&app.session.doc));
        let mut request = crate::prefs::new_drawing_params_for(&app.session.doc, &app.preferences, json!({}));
        // Built-in ISO templates take the app's language, as drawing_started_in_app does; GOST's
        // built-ins keep their standard's Russian, and a template file keeps its own.
        if request.get("template").and_then(Value::as_str).is_some_and(|name| template::BUILT_INS.contains(&name) && !name.starts_with("gost-")) {
            request["language"] = json!(solidcraft_ui_text::effective_language(&app.preferences.language));
        }
        form.template_request = request;
        let name = crate::prefs::new_drawing_template(&app.session.doc, &app.preferences);
        if let Some(made) = template::built_in(name) {
            form.apply_template(made.ok());
            return form;
        }
        if !crate::prefs::is_template_file(name) {
            return form;
        }
        // A template file can be large or on slow storage: read and parse it beside the window.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let scope = solidcraft_engine::io::vfs::current_scope();
            let owned = name.to_owned();
            if let Ok(worker) = crate::starting::Worker::spawn("drawing template", ctx.clone(), move || {
                solidcraft_engine::io::vfs::scoped(scope, || load_template_named(&owned))
            }) {
                form.template_load = Some(worker);
                return form;
            }
        }
        // The browser's VFS is in memory, and a thread that cannot start falls back to reading now.
        let _ = ctx;
        form.apply_template(load_template_named(name));
        form
    }

    /// Whether the preferred template file is still being read on its worker. Sheet controls stay
    /// editable meanwhile, but creation waits so fallback sheet settings never override the file.
    fn template_loading(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.template_load.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }

    /// Apply a loaded preferred template without replacing choices the user already made in its
    /// form. Unreadable files leave the built-in defaults as they are.
    fn apply_template(&mut self, drawing: Option<Drawing>) {
        let Some(sheet) = drawing.as_ref().and_then(|drawing| drawing.sheets.first()) else { return };
        self.template_border = Some(sheet.border);
        self.template_block = Some(sheet.title_block.clone());
        if !self.border_edited {
            self.border = None;
        }
        if !self.title_block_edited {
            self.title_block = None;
        }
        // GOST's built-in templates bring their own paper; ISO keeps the old Blank Sheet
        // default (A3 for a part, A2 for an assembly) and its template's border and block.
        if !self.paper_edited && (sheet.border.is_some_and(|border| border.gost_2_104) || gost::is_gost_block(sheet.title_block.as_ref())) {
            self.paper = PaperChoice::new(sheet.sheet);
        }
    }

    /// Take the template worker's result when ready, without waiting; a result is applied only to
    /// this open form, and dropping the form discards any late answer.
    fn poll_template(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.template_load.take() {
            match worker.poll() {
                crate::starting::Poll::Running => self.template_load = Some(worker),
                crate::starting::Poll::Done(drawing) => self.apply_template(drawing),
                crate::starting::Poll::Failed => {}
            }
        }
    }
}

/// A built-in template, or a readable template file loaded away from the window thread.
fn load_template_named(name: &str) -> Option<Drawing> {
    if let Some(made) = template::built_in(name) {
        return made.ok();
    }
    let bytes = solidcraft_engine::io::vfs::read(name, solidcraft_engine::io::MAX_DESIGN_BYTES).ok()?;
    if solidcraft_engine::io::is_design_container(&bytes) {
        let drawing = solidcraft_engine::io::read_drawing(&bytes).ok()?;
        template::check(&drawing).ok()?;
        Some(drawing)
    } else {
        std::str::from_utf8(&bytes).ok().and_then(|text| template::read(text).ok())
    }
}

enum Choice {
    Standard,
    Blank,
    Template,
}

fn tr(key: &str) -> &str {
    solidcraft_ui_text::tr_by_id(key)
}

fn can_create(app: &SolveApp) -> bool {
    app.session.open_drawing.is_none() && !app.session.doc.features.is_empty() && !app.file_picker_busy()
}

fn default_caption(app: &SolveApp) -> String {
    let chosen = crate::prefs::new_drawing_template(&app.session.doc, &app.preferences);
    let projection = match app.preferences.default_projection {
        Projection::First => tr!("ui.first_angle"),
        Projection::Third => tr!("ui.third_angle"),
    };
    if let Some(paper) = template::title(chosen) {
        tr!("ui.drawing_first.builtin_template_summary", paper = &paper, projection = projection)
    } else {
        // A file can set its own paper and units. Its contents are only read on creation.
        let name = std::path::Path::new(chosen).file_name().and_then(|name| name.to_str()).unwrap_or(chosen);
        tr!("ui.drawing_first.file_template_summary", name = name, projection = projection)
    }
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, bounds: Rect) {
    let t = Tokens::get();
    let room = bounds.shrink(t.space_16);
    if !room.is_positive() {
        return;
    }
    let width = room.width().min(830.0);
    let columns = width >= 590.0;
    let top = room.top() + if columns { (room.height() - 345.0).max(0.0) * 0.5 } else { 0.0 };
    let bounds = Rect::from_min_max(pos2(room.center().x - width * 0.5, top), pos2(room.center().x + width * 0.5, room.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(bounds));
        let container = Container::new(ui.ctx(), Surface::Panel);
        let frame = container.edge_frame(t.dialog_body).corner_radius(t.radius_lg).stroke(Stroke::new(1.0, t.dialog_border)).inner_margin(t.space_24);
        container.show_frame(ui, frame, bounds, |ui| {
            egui::ScrollArea::vertical().id_salt("drawing_first_sheet").min_scrolled_height(0.0).show(ui, |ui| {
                ui.set_width((width - t.space_24 * 2.0).max(0.0));
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tr!("ui.drawing_first.title")).size(t.font_page_heading).semibold().color(t.form_ink));
                    let subtitle = if app.session.doc.features.is_empty() {
                        tr!("ui.drawing_first.empty_model").to_owned()
                    } else {
                        tr!("ui.drawing_first.subtitle", name = &app.session.doc.name)
                    };
                    ui.label(RichText::new(subtitle).size(t.font_heading).color(t.form_dim));
                });
                if let Some(left) = super::left_for_new(app).map(|drawing| (drawing.id, drawing.name.clone())) {
                    let back = tr!("ui.drawing_picker.back", name = &left.1);
                    let button = ui.vertical_centered(|ui| ui_kit::text_button(ui, &back, true)).inner;
                    crate::scenario::publish_target("drawing:first:back", button.rect);
                    if button.clicked() {
                        super::open_drawing(app, left.0);
                        return;
                    }
                }
                ui.add_space(t.space_16);
                let enabled = can_create(app);
                let picker = app.services.pick_open.is_some();
                let options = [Choice::Standard, Choice::Blank, Choice::Template];
                let chosen = if columns {
                    ui.columns(3, |uis| options.into_iter().zip(uis).fold(None, |chosen, (option, ui)| card(ui, option, enabled, picker).or(chosen)))
                } else {
                    options.into_iter().fold(None, |chosen, option| card(ui, option, enabled, picker).or(chosen))
                };
                if enabled {
                    ui.add_space(t.space_12);
                    let defaults = default_caption(app);
                    ui.vertical_centered(|ui| ui.label(RichText::new(defaults).size(t.font_caption).color(t.form_dim)));
                }
                match chosen {
                    Some(Choice::Standard) => {
                        create(app, json!({"standard_views": true}));
                    }
                    Some(Choice::Blank) => app.drawing_workspace.first_sheet = Some(BlankSheet::new(app, ui.ctx())),
                    Some(Choice::Template) => choose_template(app),
                    None => {}
                }
            });
        });
    });
}

fn card(ui: &mut egui::Ui, choice: Choice, enabled: bool, picker: bool) -> Option<Choice> {
    let t = Tokens::get();
    let (title, description, action, enabled, target) = match choice {
        Choice::Standard => ("ui.drawing_first.standard", "ui.drawing_first.standard_description", "ui.drawing_first.make", enabled, "standard"),
        Choice::Blank => ("ui.drawing_first.blank", "ui.drawing_first.blank_description", "ui.drawing_first.choose_sheet", enabled, "blank"),
        Choice::Template => {
            ("ui.drawing_first.template", "ui.drawing_first.template_description", "ui.drawing_first.choose_template", enabled && picker, "template")
        }
    };
    let container = Container::new(ui.ctx(), Surface::Panel);
    let frame = container.edge_frame(t.panel).corner_radius(t.radius_md).stroke(Stroke::new(1.0, t.border)).inner_margin(t.space_12);
    let bounds = ui.available_rect_before_wrap();
    container
        .show_frame(ui, frame, bounds, |ui| {
            thumbnail(ui, &choice);
            ui.add_space(t.space_8);
            ui.label(RichText::new(tr(title)).size(t.font_subtitle).medium().color(t.form_ink));
            ui.label(RichText::new(tr(description)).size(t.font_label).color(t.form_dim));
            ui.add_space(t.space_8);
            let id = format!("drawing:first:{target}");
            let button = ui_kit::wide_form_button(ui, tr(action), matches!(choice, Choice::Standard), enabled);
            crate::scenario::publish_target(&id, button.rect);
            button.backing_on_disabled_hover_text(tr!("ui.drawing_first.unavailable")).clicked().then_some(choice)
        })
        .inner
}

fn thumbnail(ui: &mut egui::Ui, choice: &Choice) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.space_24 * 4.0), Sense::hover());
    ui.painter().rect_filled(rect, t.radius_sm, t.pref_well);
    let width = (rect.width() - t.space_16).clamp(0.0, t.space_24 * 5.0);
    if width <= 0.0 {
        return;
    }
    let paper = Rect::from_center_size(rect.center(), vec2(width, width * 0.7));
    let line = Stroke::new(1.0, t.figure_line);
    ui.painter().rect(paper, t.radius_sm, t.paper_white, line, egui::StrokeKind::Inside);
    let content = paper.shrink(width * 0.10);
    match choice {
        Choice::Standard => {
            for (x, y) in [(0.15, 0.05), (0.15, 0.57), (0.6, 0.57)] {
                let view = Rect::from_min_size(content.min + vec2(x * content.width(), y * content.height()), content.size() * 0.32);
                ui.painter().rect_stroke(view, 0.0, line, egui::StrokeKind::Inside);
            }
        }
        Choice::Blank | Choice::Template => {
            ui.painter().rect_stroke(content, 0.0, line, egui::StrokeKind::Inside);
            if matches!(choice, Choice::Template) {
                let block = Rect::from_min_max(content.max - content.size() * 0.30, content.max);
                ui.painter().rect_stroke(block, 0.0, line, egui::StrokeKind::Inside);
            }
        }
    }
}

fn choose_template(app: &mut SolveApp) {
    super::templates::pick_template_file(app, |app, path| {
        if app.session.open_drawing.is_none() {
            create(app, json!({"template":path}));
        }
    });
}

pub(super) fn show_picker(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut form) = app.drawing_workspace.first_sheet.take() else { return };
    if !super::active(app) || app.session.open_drawing.is_some() {
        return;
    }
    form.poll_template();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_drawing_first_sheet"), "new", tr!("ui.drawing_first.choose_sheet"))
        .cards(2.5)
        .fields()
        .actions(tr!("cmd.drawing_create"), tr!("ui.cancel"), None)
        .show(ctx, can_create(app) && !form.template_loading() && panels::valid_sheet_name(&form.name) && form.paper.selected().is_some(), |ui| {
            let paper_before = form.paper.selected();
            panels::sheet_columns(ui, &mut form.paper, |fields, paper| {
                let border = form.border.is_some() || form.template_border.is_some_and(|border| border.is_some());
                let block = match form.title_block {
                    Some(choice) => choice < panels::NAMED_BLOCKS.len(),
                    None => form.template_block.as_ref().is_some_and(Option::is_some),
                };
                panels::paper_preview(fields, paper, border, block);
                ui_kit::text_row(fields, tr!("ui.drawing_panel.name"), &mut form.name, "Sheet 1");
                let border_labels = [panels::standard_border_label("iso", paper), panels::standard_border_label("gost", paper)];
                let current_border = match form.border {
                    Some(choice) => border_labels.get(choice).cloned().unwrap_or_else(|| border_labels[0].clone()),
                    None => panels::border_label(paper, form.template_border.as_ref().and_then(|border| border.as_ref())),
                };
                ui_kit::row(fields, tr!("ui.drawing_panel.border"), |ui| {
                    ui_kit::dropdown_menu(ui, "drawing_first_border", &current_border, |ui| {
                        for (index, label) in border_labels.iter().enumerate() {
                            if ui_kit::list_picker(ui, &format!("drawing_first_border_{index}"), label, form.border == Some(index)).clicked() {
                                form.border = Some(index);
                                form.border_edited = true;
                                ui.close();
                            }
                        }
                    })
                });
                let none = tr!("ui.drawing_panel.none");
                let blocks = panels::NAMED_BLOCKS.iter().map(|(name, _)| panels::named_label(name)).chain([none]).collect::<Vec<_>>();
                let current_block = match form.title_block {
                    Some(choice) => blocks.get(choice).copied().unwrap_or(none),
                    None => form.template_block.as_ref().map_or(none, |block| panels::block_label(block.as_ref())),
                };
                ui_kit::row(fields, tr!("ui.drawing_panel.title_block"), |ui| {
                    ui_kit::dropdown_menu(ui, "drawing_first_title_block", current_block, |ui| {
                        for (index, label) in blocks.iter().enumerate() {
                            if ui_kit::list_picker(ui, &format!("drawing_first_title_block_{index}"), label, form.title_block == Some(index))
                                .clicked()
                            {
                                form.title_block = Some(index);
                                form.title_block_edited = true;
                                // A GOST form brings its standard's frame; ISO forms and None leave
                                // the chosen or inherited border alone.
                                if let Some((name, _)) = panels::NAMED_BLOCKS.get(index)
                                    && panels::named_border(name) == Some("gost")
                                {
                                    form.border = Some(1);
                                    form.border_edited = true;
                                }
                                ui.close();
                            }
                        }
                    })
                });
            });
            if form.paper.selected() != paper_before {
                form.paper_edited = true;
            }
        });
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if action == ui_kit::Action::Ok
        && can_create(app)
        && !form.template_loading()
        && panels::valid_sheet_name(&form.name)
        && let Some(paper) = form.paper.selected()
    {
        let mut params = if form.template_request.is_object() { form.template_request.clone() } else { json!({}) };
        params["first_sheet_paper"] = json!(paper);
        // Untouched preferred-template settings are omitted, so the engine keeps the template's
        // complete border profile and title block, including custom or missing ones.
        if let Some(border) = form.border {
            params["first_sheet_border"] = json!(if border == 0 { "iso" } else { "gost" });
        }
        if let Some(choice) = form.title_block {
            params["first_sheet_title_block"] = panels::NAMED_BLOCKS.get(choice).map_or(Value::Null, |(name, _)| json!(name));
        }
        if !form.name.is_empty() {
            params["first_sheet_name"] = json!(form.name);
        }
        if create(app, params) {
            return;
        }
    }
    app.drawing_workspace.first_sheet = Some(form);
}

/// A name for another drawing of a design that has drawings: the design's name, as a first
/// drawing is named, with the first number from 2 that no drawing of it has, so the drawing
/// picker tells them apart. None for a design's first drawing.
fn another_name(app: &SolveApp) -> Option<String> {
    let drawings = &app.session.doc.drawings;
    if drawings.is_empty() {
        return None;
    }
    let base = &app.session.doc.name;
    (2..=drawings.len() + 2).map(|n| format!("{base} {n}")).find(|name| drawings.iter().all(|d| d.name != *name))
}

fn create(app: &mut SolveApp, mut params: Value) -> bool {
    if params.get("name").is_none()
        && let Some(name) = another_name(app)
    {
        params["name"] = json!(name);
    }
    match app.run("drawing.create", crate::prefs::drawing_started_in_app(app, params)) {
        Ok(_) => {
            app.drawing_workspace.return_to = None;
            crate::drawing_sheet_page::fit(app);
            if app.preferences.design_sub_tab_sheets {
                let owner = app
                    .session
                    .open_drawing
                    .and_then(|id| app.session.doc.drawing(id))
                    .and_then(|drawing| drawing.sheets.first().map(|sheet| (drawing.id, sheet.id)));
                if let Some((drawing, sheet)) = owner
                    && let Err(error) = crate::sheet_views::open_in(app, drawing, sheet, false)
                {
                    app.set_status(error, true);
                }
            }
            true
        }
        Err(error) => {
            super::say_refused(app, "drawing.create", &error);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_template_keeps_user_choices_and_updates_untouched_ones() {
        let gost = template::built_in("gost-a4-part").unwrap().unwrap();
        let gost_paper = Sheet { size: SheetSize::Standard(PaperSize::A4), orientation: Orientation::Portrait };

        let mut untouched = BlankSheet::defaults(false);
        untouched.apply_template(Some(gost.clone()));
        assert_eq!(untouched.paper.selected(), Some(gost_paper));
        assert_eq!((untouched.border, untouched.title_block), (None, None));
        assert_eq!((untouched.template_border, untouched.template_block), (Some(Some(gost::border())), Some(Some(gost::form_1(false)))));

        let mut edited = BlankSheet::defaults(false);
        let chosen_paper = Sheet { size: SheetSize::Standard(PaperSize::A5), orientation: Orientation::Landscape };
        edited.paper = PaperChoice::new(chosen_paper);
        edited.paper_edited = true;
        edited.border = Some(0);
        edited.border_edited = true;
        edited.title_block = Some(0);
        edited.title_block_edited = true;
        edited.apply_template(Some(gost.clone()));
        assert_eq!(edited.paper.selected(), Some(chosen_paper), "paper chosen before the load is kept");
        assert_eq!((edited.border, edited.title_block), (Some(0), Some(0)), "border and block choices are kept");
        assert_eq!(edited.template_block, Some(Some(gost::form_1(false))), "the template arrived");

        let mut partly_edited = BlankSheet::defaults(false);
        partly_edited.border = Some(0);
        partly_edited.border_edited = true;
        partly_edited.apply_template(Some(gost));
        assert_eq!(partly_edited.border, Some(0));
        assert_eq!(partly_edited.title_block, None, "an untouched choice still follows the loaded template");
        assert_eq!(partly_edited.paper.selected(), Some(gost_paper), "as does untouched paper");

        let mut unreadable = BlankSheet::defaults(false);
        let before = unreadable.paper.selected();
        unreadable.apply_template(None);
        assert_eq!(unreadable.paper.selected(), before);
        assert_eq!((unreadable.border, unreadable.title_block), (Some(0), Some(0)), "an unreadable file leaves defaults");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn creation_waits_for_the_template_worker_and_resumes_when_it_finishes() {
        let (release, wait) = std::sync::mpsc::channel();
        let worker = crate::starting::Worker::spawn("first-sheet-test-template", egui::Context::default(), move || {
            let _ = wait.recv();
            None
        })
        .unwrap();
        let mut form = BlankSheet::defaults(false);
        form.template_load = Some(worker);
        assert!(form.template_loading());
        form.poll_template();
        assert!(form.template_loading(), "a running worker keeps creation waiting");
        release.send(()).unwrap();
        for _ in 0..200 {
            form.poll_template();
            if !form.template_loading() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!form.template_loading(), "a finished or failed load releases the gate");
    }
}

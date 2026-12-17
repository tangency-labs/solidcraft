//! Drawing's entry choices before a sheet is open (D19).

use egui::{Rect, RichText, Sense, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::geom::drawing_sheet::{DrawingBorderProfile, Orientation, PaperSize, Sheet, SheetSize};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Container, Surface, type_face::RichTextExt as _};

use super::panels::{self, PaperChoice};

pub(super) struct BlankSheet {
    paper: PaperChoice,
    name: String,
    title_block: usize,
}

impl BlankSheet {
    fn new(app: &SolveApp) -> Self {
        let size = if solidcraft_engine::doc::drawing::template::is_assembly(&app.session.doc) { PaperSize::A2 } else { PaperSize::A3 };
        Self {
            paper: PaperChoice::new(Sheet { size: SheetSize::Standard(size), orientation: Orientation::Landscape }),
            name: String::new(),
            title_block: 0,
        }
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Standard,
    Blank,
    Template,
}

impl Choice {
    const ALL: [Choice; 3] = [Choice::Standard, Choice::Blank, Choice::Template];

    /// The card's title, description and button text, and its scenario name.
    fn text(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Choice::Standard => ("ui.drawing_first.standard", "ui.drawing_first.standard_description", "ui.drawing_first.make", "standard"),
            Choice::Blank => ("ui.drawing_first.blank", "ui.drawing_first.blank_description", "ui.drawing_first.choose_sheet", "blank"),
            Choice::Template => {
                ("ui.drawing_first.template", "ui.drawing_first.template_description", "ui.drawing_first.choose_template", "template")
            }
        }
    }
}

fn tr(key: &str) -> &str {
    solidcraft_ui_text::tr_by_id(key)
}

/// Why `choice` can't start a drawing of this design, as its card says, or None when it can. A
/// blank sheet or a template needs nothing in the design; standard views need something to show.
fn why_off(app: &SolveApp, choice: Choice) -> Option<&'static str> {
    (matches!(choice, Choice::Standard) && !app.session.doc.has_something_to_draw()).then(|| tr!("ui.drawing_first.standard_needs_part"))
}

fn can_create(app: &SolveApp, choice: Choice) -> bool {
    app.session.open_drawing.is_none() && !app.file_picker_busy() && why_off(app, choice).is_none()
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, bounds: Rect) {
    let t = Tokens::get();
    let room = bounds.shrink(t.space_16);
    if !room.is_positive() {
        return;
    }
    let width = room.width().min(830.0);
    // The cards' row: the page less its frame's inset.
    let row = (width - t.space_24 * 2.0).max(0.0);
    let columns = width >= 590.0 && labels_fit(ui, row);
    let top = room.top() + if columns { (room.height() - 345.0).max(0.0) * 0.5 } else { 0.0 };
    let bounds = Rect::from_min_max(pos2(room.center().x - width * 0.5, top), pos2(room.center().x + width * 0.5, room.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(bounds));
        let container = Container::new(ui.ctx(), Surface::Panel);
        let frame = container.edge_frame(t.dialog_body).corner_radius(t.radius_lg).stroke(Stroke::new(1.0, t.dialog_border)).inner_margin(t.space_24);
        container.show_frame(ui, frame, bounds, |ui| {
            egui::ScrollArea::vertical().id_salt("drawing_first_sheet").min_scrolled_height(0.0).show(ui, |ui| {
                ui.set_width(row);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new(tr!("ui.drawing_first.title")).size(t.font_page_heading).semibold().color(t.form_ink));
                    let subtitle = tr!("ui.drawing_first.subtitle", name = &app.session.doc.name);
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
                let picker = app.services.pick_open.is_some();
                let cards = Choice::ALL.map(|choice| (choice, can_create(app, choice), why_off(app, choice)));
                let whys = cards.map(|(_, _, why)| why);
                let chosen = if columns {
                    ui.columns(3, |uis| {
                        cards
                            .into_iter()
                            .zip(uis)
                            .fold(None, |chosen, ((option, enabled, why), ui)| card(ui, option, enabled, picker, why, &whys).or(chosen))
                    })
                } else {
                    cards.into_iter().fold(None, |chosen, (option, enabled, why)| card(ui, option, enabled, picker, why, &whys).or(chosen))
                };
                let blank = BlankSheet::new(app);
                if can_create(app, Choice::Blank)
                    && let Some(Sheet { size: SheetSize::Standard(size), .. }) = blank.paper.selected()
                {
                    ui.add_space(t.space_12);
                    let paper = super::panels::size_caption(size);
                    let defaults = tr!("ui.drawing_first.defaults", paper = &paper);
                    ui.vertical_centered(|ui| ui.label(RichText::new(defaults).size(t.font_caption).color(t.form_dim)));
                }
                match chosen {
                    Some(Choice::Standard) => {
                        create(app, json!({"standard_views": true}));
                    }
                    Some(Choice::Blank) => app.drawing_workspace.first_sheet = Some(blank),
                    Some(Choice::Template) => choose_template(app),
                    None => {}
                }
            });
        });
    });
}

/// Whether every card's button label fits its card with the three cards side by side in `row`.
/// A form button grows to its label rather than wrap, so a longer label would widen its card past
/// its column.
fn labels_fit(ui: &egui::Ui, row: f32) -> bool {
    let t = Tokens::get();
    let column = (row - ui.spacing().item_spacing.x * 2.0) / 3.0;
    // The card's frame insets its button, and `wide_form_button` its label by space_12.
    let room = column - card_frame(ui.ctx()).1.total_margin().sum().x - t.space_12 * 2.0;
    Choice::ALL.into_iter().all(|choice| {
        // The primary face, the widest a label is drawn in.
        let label = egui::WidgetText::from(RichText::new(tr(choice.text().2)).size(t.font_button).semibold());
        label.into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button).size().x <= room
    })
}

/// The height of the tallest of `texts` at this width. Each card gives its title and its
/// description the tallest of the three, so the cards match and their buttons share one line
/// (the start page's sample grid does the same for its rows).
pub(super) fn tallest(ui: &egui::Ui, texts: impl IntoIterator<Item = RichText>) -> f32 {
    let width = ui.available_width();
    texts
        .into_iter()
        .map(|text| egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Wrap), width, egui::TextStyle::Body).size().y)
        .fold(0.0, f32::max)
}

/// `text` in a block `height` tall, whatever its own height.
fn text_block(ui: &mut egui::Ui, text: RichText, height: f32) {
    ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
        ui.set_min_height(height);
        ui.label(text);
    });
}

/// A choice card's container and its frame.
fn card_frame(ctx: &egui::Context) -> (Container, egui::Frame) {
    let t = Tokens::get();
    let container = Container::new(ctx, Surface::Panel);
    let frame = container.edge_frame(t.panel).corner_radius(t.radius_md).stroke(Stroke::new(1.0, t.border)).inner_margin(t.space_12);
    (container, frame)
}

/// A choice's card. `why` says why it is off, under its button; every card keeps room for the
/// tallest of `whys`, so the cards stay one size.
fn card(ui: &mut egui::Ui, choice: Choice, enabled: bool, picker: bool, why: Option<&str>, whys: &[Option<&str>; 3]) -> Option<Choice> {
    let t = Tokens::get();
    let (title, description, action, target) = choice.text();
    let enabled = enabled && (picker || !matches!(choice, Choice::Template));
    let title_text = |key: &str| RichText::new(tr(key)).size(t.font_subtitle).medium().color(t.form_ink);
    let description_text = |key: &str| RichText::new(tr(key)).size(t.font_label).color(t.form_dim);
    let (container, frame) = card_frame(ui.ctx());
    let bounds = ui.available_rect_before_wrap();
    let shown = container.show_frame(ui, frame, bounds, |ui| {
        thumbnail(ui, &choice);
        ui.add_space(t.space_8);
        let height = tallest(ui, Choice::ALL.map(|other| title_text(other.text().0)));
        text_block(ui, title_text(title), height);
        let height = tallest(ui, Choice::ALL.map(|other| description_text(other.text().1)));
        text_block(ui, description_text(description), height);
        ui.add_space(t.space_8);
        let id = format!("drawing:first:{target}");
        let button = ui_kit::wide_form_button(ui, tr(action), matches!(choice, Choice::Standard), enabled);
        crate::scenario::publish_target(&id, button.rect);
        if whys.iter().any(Option::is_some) {
            let note_text = |text: &str| RichText::new(text).size(t.font_caption).color(t.form_dim);
            ui.add_space(t.space_8);
            let height = tallest(ui, whys.iter().flatten().copied().map(&note_text));
            text_block(ui, note_text(why.unwrap_or_default()), height);
        }
        button.backing_on_disabled_hover_text(why.unwrap_or(tr!("ui.drawing_first.unavailable"))).clicked().then_some(choice)
    });
    crate::scenario::publish_rect(&format!("drawing:first:card:{target}"), shown.response.rect);
    shown.inner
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
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_drawing_first_sheet"), "new", tr!("ui.drawing_first.choose_sheet"))
        .cards(2.5)
        .fields()
        .actions(tr!("cmd.drawing_create"), tr!("ui.cancel"), None)
        .show(ctx, can_create(app, Choice::Blank) && panels::valid_sheet_name(&form.name) && form.paper.selected().is_some(), |ui| {
            panels::sheet_columns(ui, &mut form.paper, |fields, paper| {
                panels::paper_preview(fields, paper, true, form.title_block == 0);
                ui_kit::text_row(fields, tr!("ui.drawing_panel.name"), &mut form.name, "Sheet 1");
                panels::paper_border(fields, paper, Some(&DrawingBorderProfile::iso()));
                ui_kit::choice_row(
                    fields,
                    tr!("ui.drawing_panel.title_block"),
                    "drawing_first_title_block",
                    &mut form.title_block,
                    &[tr!("ui.drawing_panel.built_in"), tr!("ui.drawing_panel.none")],
                );
            });
        });
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if action == ui_kit::Action::Ok
        && can_create(app, Choice::Blank)
        && panels::valid_sheet_name(&form.name)
        && let Some(paper) = form.paper.selected()
    {
        let mut params = json!({
            "first_sheet_paper": paper,
            "omit_first_sheet_title_block": form.title_block != 0,
        });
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
    match app.run("drawing.create", params) {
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
            app.set_status(error, true);
            false
        }
    }
}

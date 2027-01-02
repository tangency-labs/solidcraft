//! The Drawing Settings window (#19048): the open drawing's projection, line group, font, language
//! and updates. Each row runs `drawing.set` with its one key as soon as it is picked, so each change
//! is one drawing undo step. The window reads the drawing every frame, so an undo or redo shows at
//! once. File › Drawing Settings…, the Browser's drawing row and `ui.start` of `drawing.set` open it;
//! `engine.execute` of `drawing.set` never does.

use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::{Drawing, Updates};
use solidcraft_engine::geom::paper::line::{Layer, LineGroup, LineWeights, Pen, Pens, Weight};
use solidcraft_engine::geom::{cell::Projection, date::DateFormat};
use solidcraft_engine::io::paper::MarkInk;

use crate::SolveApp;
use crate::drawing_sheet_page::{SheetInks, sheet_colours};
use crate::ui_kit;

/// The command every row runs, and the id the menus and `ui.start` open the window by.
pub(crate) const COMMAND: &str = "drawing.set";

/// The built-in font's entry in the font list, for automation.
const FONT_BUILT_IN: &str = "drawing:drawing_settings:font:built_in";

/// The window while it is open; the settings themselves live in the drawing.
pub(crate) struct Settings {
    /// The design tab and the drawing it was opened on: it closes when either is no longer open.
    pub(super) owner: (u64, u64),
    /// What is typed in the font list's search field.
    font_filter: String,
    /// The text typed in each line weight's field, in [`Pen::ALL`]'s order, and the weights it was
    /// filled from: filled again when the drawing's weights change (a change here, an undo, a redo).
    weights: ([String; 9], Option<LineWeights>),
    /// The colour being picked for a layer, not yet saved: a drag in the picker is one undo step, run
    /// when the button is let go.
    colour: Option<(Layer, [u8; 3])>,
    /// The engine's note on why the drawing's text is set in the built-in font, with the font it
    /// was made for: made again only when the drawing's font changes (a pick, an undo, a redo).
    font_note: Option<(String, Note)>,
}

/// A font's note, or the lookup still making it. The lookup reads the font folders: cold, a few
/// hundred milliseconds for a font that isn't installed, so it runs on a worker, not in a frame.
enum Note {
    Ready(Option<String>),
    #[cfg(not(target_arch = "wasm32"))]
    Looking(crate::starting::Worker<Option<String>>),
}

impl Note {
    /// Start the lookup for `font`; made at once where no thread can run it (and on the web, which
    /// has no threads or font folders).
    fn look_up(ctx: &egui::Context, font: &str) -> Self {
        let make = |font: &str| solidcraft_engine::sketch::paper_font_note(&solidcraft_engine::sketch::font_dirs(), font);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let owned = font.to_owned();
            if let Ok(worker) = crate::starting::Worker::spawn("font note", ctx.clone(), move || make(&owned)) {
                return Note::Looking(worker);
            }
        }
        let _ = ctx;
        Note::Ready(make(font))
    }

    /// The note once it is made; none while the lookup runs. Never waits.
    fn poll(&mut self) -> Option<String> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Note::Looking(worker) = self {
            *self = match worker.poll() {
                crate::starting::Poll::Running => return None,
                crate::starting::Poll::Done(note) => Note::Ready(note),
                crate::starting::Poll::Failed => Note::Ready(None),
            };
        }
        match self {
            Note::Ready(note) => note.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            Note::Looking(_) => None,
        }
    }

    fn looking(&self) -> bool {
        match self {
            Note::Ready(_) => false,
            #[cfg(not(target_arch = "wasm32"))]
            Note::Looking(_) => true,
        }
    }
}

impl Settings {
    /// The note on `font`, looked up once per font.
    fn note(&mut self, ctx: &egui::Context, font: &str) -> Option<String> {
        if self.font_note.as_ref().is_none_or(|(made_for, _)| made_for != font) {
            self.font_note = Some((font.to_string(), Note::look_up(ctx, font)));
        }
        self.font_note.as_mut().and_then(|(_, note)| note.poll())
    }
}

/// Whether the open window is still looking up its font's note: background work that
/// `Harness::settle` waits for, as it waits for a file loading.
pub(crate) fn looking(app: &SolveApp) -> bool {
    app.drawing_workspace.drawing_settings.as_ref().and_then(|settings| settings.font_note.as_ref()).is_some_and(|(_, note)| note.looking())
}

/// Whether the window can open: in Drawing, with a drawing open.
pub(crate) fn available(app: &SolveApp) -> bool {
    super::active(app) && app.session.drawing(COMMAND).is_ok()
}

/// The window for the drawing open now; none without one.
pub(super) fn open(app: &SolveApp) -> Option<Settings> {
    let drawing = app.session.drawing(COMMAND).ok().filter(|_| super::active(app))?;
    Some(Settings { owner: (app.session.uid, drawing.id), font_filter: String::new(), weights: Default::default(), colour: None, font_note: None })
}

/// Draw the window when it is open, and run the changes its rows asked for. Called once per frame.
pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut settings) = app.drawing_workspace.drawing_settings.take() else { return };
    let Ok(drawing) = app.session.drawing(COMMAND).cloned() else { return };
    if !super::active(app) || settings.owner != (app.session.uid, drawing.id) {
        return;
    }
    let note = settings.note(ctx, &drawing.font);
    let inks = sheet_colours(app).2;
    // One frame can ask for two: a click on another control also sets the weight it leaves.
    let mut changes = Vec::new();
    let closed = ui_kit::Window::new(egui::Id::unique("sc_drawing_settings"), "settings", tr!("cmd.drawing_set")).cards(2.0).show_body(ctx, |ui| {
        rows(ui, &drawing, &mut settings.font_filter, note.as_deref(), &mut changes);
        layer_rows(ui, &drawing, &inks, &mut settings, &mut changes);
    });
    for (key, value) in changes {
        apply(app, &mut settings, key, value);
    }
    if !closed {
        app.drawing_workspace.drawing_settings = Some(settings);
    }
}

/// Run `drawing.set` with one key: one undo step. Its reply carries the font's note, so a font pick
/// needs no second look at the font folders. A refusal goes to the status line, as a sheet's does.
fn apply(app: &mut SolveApp, settings: &mut Settings, key: &str, value: Value) {
    let mut params = json!({});
    params[key] = value;
    match app.run(COMMAND, params) {
        Ok(reply) => {
            if let Some(font) = reply["font"].as_str() {
                settings.font_note = Some((font.to_string(), Note::Ready(reply["font_note"].as_str().map(str::to_string))));
            }
        }
        Err(error) => super::say_refused(app, COMMAND, &error),
    }
}

/// The changes the window's rows ask for in a frame: the key and value `drawing.set` takes for each.
type Changes = Vec<(&'static str, Value)>;

/// The window's rows, and onto `changes` what they ask for.
fn rows(ui: &mut egui::Ui, drawing: &Drawing, font_filter: &mut String, note: Option<&str>, changes: &mut Changes) {
    let projections = [(Projection::First, "ui.first_angle", "first"), (Projection::Third, "ui.third_angle", "third")];
    if let Some(projection) = segments(ui, tr!("ui.drawing_settings.projection"), "projection", drawing.projection, &projections) {
        changes.push(("projection", json!(projection)));
    }

    if let Some(font) = font_row(ui, drawing, font_filter, note) {
        changes.push(("font", json!(font)));
    }

    let label = tr!("ui.drawing_settings.language");
    let tag = drawing.language.as_str();
    let locales = crate::i18n::LOCALES;
    let selected = locales.iter().position(|locale| locale.id == tag);
    // A language outside the catalogs shows its own tag: `Locale::for_language` would say English.
    let current = selected.and_then(|index| locales.get(index)).map_or_else(|| tag.to_string(), |locale| locale.display_name().into_owned());
    let options = || locales.iter().map(|locale| (locale.id.to_string(), locale.display_name().into_owned())).collect::<Vec<_>>();
    if let Some(index) = pick(ui, label, "drawing_settings_language", &current, options, selected)
        && let Some(locale) = locales.get(index)
    {
        changes.push(("language", json!(locale.id)));
    }
    help(ui, label, "ui.drawing_settings.language_help");

    let label = tr!("ui.drawing_settings.dates");
    // The computer's own order, as every drawing had before formats, comes last.
    let older = drawing.dates == DateFormat::Computer;
    let formats: Vec<DateFormat> = DateFormat::ALL.into_iter().chain([DateFormat::Computer]).collect();
    let name = |format: DateFormat| format.pattern().unwrap_or(tr!("ui.drawing_settings.dates_computer"));
    let selected = formats.iter().position(|format| *format == drawing.dates);
    let options = || {
        let key = |format: &DateFormat| serde_json::to_value(format).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        formats.iter().map(|format| (key(format), name(*format).to_string())).collect::<Vec<_>>()
    };
    if let Some(index) = pick(ui, label, "drawing_settings_dates", name(drawing.dates), options, selected)
        && let Some(format) = formats.get(index)
    {
        changes.push(("dates", json!(format)));
    }
    help(ui, label, if older { "ui.drawing_settings.dates_computer_help" } else { "ui.drawing_settings.dates_help" });

    let label = tr!("ui.drawing_settings.updates");
    let updates = [(Updates::Automatic, "ui.drawing_panel.auto", "automatic"), (Updates::Deferred, "ui.drawing_settings.deferred", "deferred")];
    if let Some(updates) = segments(ui, label, "updates", drawing.updates, &updates) {
        changes.push(("updates", json!(updates)));
    }
    if drawing.updates == Updates::Deferred {
        help(ui, label, "ui.drawing_settings.deferred_help");
    }

    ui.separator();
    ui_kit::text(ui, tr!("ui.drawing_settings.drawing_immediate"), ui_kit::Text::Note("drawing_settings_immediate"));
}

/// The lines' section: the line group, then a table of the layers, each with the weight that goes
/// over the group's (#25625) and its colour (#33220). A layer with no weight of its own yet says it
/// is automatic. What is changed goes onto `changes`.
fn layer_rows(ui: &mut egui::Ui, drawing: &Drawing, inks: &SheetInks, settings: &mut Settings, changes: &mut Changes) {
    let Settings { weights: (texts, filled), colour: picking, .. } = settings;
    // Only a field whose saved weight changed is refilled, so text typed in another and not yet
    // entered stays. A saved weight fills its field in full (`0.3556 mm`, not rounded), so entering
    // it unchanged saves the same width.
    if *filled != Some(drawing.line_weights) {
        for (text, pen) in texts.iter_mut().zip(Pen::ALL) {
            let saved = drawing.line_weights.get(pen);
            if filled.is_none_or(|was| was.get(pen) != saved) {
                *text = saved_weight(saved);
            }
        }
        *filled = Some(drawing.line_weights);
    }
    ui.separator();
    ui_kit::text(ui, tr!("ui.drawing_settings.layers"), ui_kit::Text::Note("drawing_settings_layers"));
    changes.extend(line_group_row(ui, drawing));
    let group = Pens::from(drawing.line_group);
    ui_kit::text(ui, tr!("ui.drawing_settings.layer_overrides"), ui_kit::Text::Note("drawing_settings_layer_overrides"));
    let t = solidcraft_theme::Tokens::get();
    // The swatch, the gap and the reset button, so the column is never narrower than they are.
    let colour = 2.0 * ui_kit::row_height() + t.space_6 + ui.spacing().item_spacing.x;
    let columns = [
        ui_kit::Column::new(tr!("ui.drawing_settings.column_layer"), 1.0).flex(),
        ui_kit::Column::new(tr!("ui.drawing_settings.column_weight"), 1.0).flex(),
        ui_kit::Column::new(tr!("ui.drawing_settings.column_colour"), 0.0).min_content_width(colour),
    ];
    ui_kit::table_fitted(ui, "drawing_layers", &columns, "", |ui, table| {
        table.headers(ui, |_, _| false);
        for &layer in Layer::ALL {
            let label = solidcraft_ui_text::tr_by_id(layer_label(layer));
            table.row(ui, layer.name(), false, |row| {
                row.cell(|ui| ui_kit::text(ui, label, ui_kit::Text::Cell));
                // The controls keep their layer's name, not their column's, for a screen reader.
                let weight = row.cell(|ui| {
                    ui_kit::named_control(ui, label, |ui| match layer {
                        Layer::Pen(pen) => {
                            let at = Pen::ALL.iter().position(|of| *of == pen)?;
                            let weight = layer_weight(ui, texts.get_mut(at)?, group.width_mm(pen), drawing.line_weights.get(pen))?;
                            Some(json!({ pen.name(): weight }))
                        }
                        // No weight of its own yet: it draws at the width its kind of thing has.
                        _ => {
                            ui_kit::text(ui, tr!("ui.drawing_panel.auto"), ui_kit::Text::Cell);
                            None
                        }
                    })
                });
                if let Some(weight) = weight {
                    changes.push(("line_weights", weight));
                }
                if let Some(colour) = row.cell(|ui| ui_kit::named_control(ui, label, |ui| layer_colour(ui, drawing, inks, layer, picking))) {
                    changes.push(("line_colours", json!({ layer.name(): colour })));
                }
            });
        }
    });
    help(ui, tr!("ui.drawing_settings.layers"), "ui.drawing_settings.line_weights_help");
    help(ui, tr!("ui.drawing_settings.layers"), "ui.drawing_settings.line_colours_help");
}

/// The line group's row: the widths every layer without a weight of its own draws at. The group picked,
/// when it isn't the drawing's already.
fn line_group_row(ui: &mut egui::Ui, drawing: &Drawing) -> Option<(&'static str, Value)> {
    let label = tr!("ui.drawing_settings.line_group");
    let saved = serde_json::to_value(drawing.line_group).ok();
    let selected = LineGroup::NAMES.iter().position(|name| saved.as_ref().and_then(Value::as_str) == Some(*name));
    let current = selected.and_then(|index| LineGroup::NAMES.get(index)).map(|name| format!("{name} mm")).unwrap_or_default();
    let options = || LineGroup::NAMES.iter().map(|name| (name.to_string(), format!("{name} mm"))).collect::<Vec<_>>();
    let picked = pick(ui, label, "drawing_settings_line_group", &current, options, selected);
    help(ui, label, "ui.drawing_settings.line_group_help");
    picked.and_then(|index| LineGroup::NAMES.get(index)).map(|name| ("line_group", json!(name)))
}

/// A layer's weight in millimetres, or empty for the line group's `width`, which its hint shows. Enter,
/// Tab or a click elsewhere sets it, as in Sheet Settings: the value `drawing.set` takes, `null` for an
/// emptied field. Esc puts the `saved` one back. A field that can't be read is sent as typed, so the
/// engine's refusal says why on the status line. One that reads as what is saved sends nothing, so
/// passing through a field is no undo step.
fn layer_weight(ui: &mut egui::Ui, text: &mut String, width: f64, saved: Option<Weight>) -> Option<Value> {
    let width = format!("{} mm", trimmed(width));
    let hint = tr!("ui.drawing_settings.line_weight_hint", width = width.as_str());
    let (enter, response) = ui_kit::checked_field(ui, text, &hint, false);
    if !enter && !response.lost_focus() {
        return None;
    }
    let typed = text.trim();
    let same = if typed.is_empty() { saved.is_none() } else { saved.is_some() && Weight::parse(typed).ok() == saved };
    if same || (!enter && ui.input(|input| input.key_pressed(egui::Key::Escape))) {
        *text = saved_weight(saved);
        return None;
    }
    Some(if typed.is_empty() { Value::Null } else { json!(typed) })
}

/// The text a weight's field is filled with: the saved width in full, or empty for none.
fn saved_weight(saved: Option<Weight>) -> String {
    saved.map(|weight| format!("{} mm", weight.get())).unwrap_or_default()
}

/// A layer's colour, the one it has now when the drawing sets none, and a button that goes back to
/// that. What was picked, once the pointer is up: `null` for the button. Their handles are
/// `dialog:color:{label}` and `drawing:drawing_settings:colour:{layer}:reset`.
fn layer_colour(
    ui: &mut egui::Ui,
    drawing: &Drawing,
    inks: &SheetInks,
    layer: Layer,
    picking: &mut Option<(Layer, [u8; 3])>,
) -> Option<Option<[u8; 3]>> {
    let saved = drawing.line_colours.get(layer);
    let picked = picking.filter(|(of, _)| *of == layer).map(|(_, rgb)| rgb);
    let now = inks.of(MarkInk::from(layer));
    let mut rgb = picked.or(saved).unwrap_or([now.r(), now.g(), now.b()]);
    if ui_kit::color_field(ui, &mut rgb).changed() {
        *picking = Some((layer, rgb));
    }
    let (_, rect) = ui.allocate_space(egui::Vec2::splat(ui_kit::row_height()));
    let reset = ui.add_enabled_ui(saved.is_some(), |ui| ui_kit::icon_button_at(ui, rect, "undo", tr!("ui.drawing_settings.colour_reset"))).inner;
    crate::scenario::publish_target(&format!("drawing:drawing_settings:colour:{}:reset", layer.name()), reset.rect);
    if reset.clicked() {
        *picking = None;
        return Some(None);
    }
    if ui.input(|input| input.pointer.any_down()) {
        return None;
    }
    let (_, rgb) = picking.take_if(|(of, _)| *of == layer)?;
    (saved != Some(rgb)).then_some(Some(rgb))
}

/// A width in millimetres as short as it reads, for a hint: `0.5`, `0.35`, `0.13`.
fn trimmed(mm: f64) -> String {
    let text = format!("{mm:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The message id of a layer's label in the window.
fn layer_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Pen(Pen::Visible) => "ui.drawing_settings.layer_visible",
        Layer::Pen(Pen::Hidden) => "ui.drawing_settings.layer_hidden",
        Layer::Pen(Pen::Tangent) => "ui.drawing_settings.layer_tangent",
        Layer::Pen(Pen::Centre) => "ui.drawing_settings.layer_centre",
        Layer::Pen(Pen::Dimension) => "ui.drawing_settings.layer_dimensions",
        Layer::Pen(Pen::SectionLine) => "ui.drawing_settings.layer_section_line",
        Layer::Pen(Pen::Hatching) => "ui.drawing_settings.layer_hatching",
        Layer::Pen(Pen::SectionOutline) => "ui.drawing_settings.layer_section_outline",
        Layer::Pen(Pen::Sketch) => "ui.drawing_settings.layer_sketch",
        Layer::Text => "ui.drawing_settings.layer_text",
        Layer::Thread => "ui.drawing_settings.layer_thread",
        Layer::Reference => "ui.drawing_settings.layer_reference",
        Layer::Notes => "ui.drawing_settings.layer_notes",
        Layer::Symbol => "ui.drawing_settings.layer_symbol",
        Layer::SketchFill => "ui.drawing_settings.layer_sketch_fill",
        Layer::TitleBlock => "ui.drawing_settings.layer_title_block",
        Layer::Table => "ui.drawing_settings.layer_table",
    }
}

/// A row of segments over `choices` (value, message id, handle suffix): the value picked, when it
/// isn't the drawing's already. Each segment's handle is `drawing:drawing_settings:{key}:{suffix}`.
fn segments<T: Copy + PartialEq>(ui: &mut egui::Ui, label: &str, key: &str, current: T, choices: &[(T, &str, &str)]) -> Option<T> {
    let mut selected = choices.iter().position(|(value, _, _)| *value == current).unwrap_or(choices.len());
    let labels: Vec<&str> = choices.iter().map(|(_, id, _)| solidcraft_ui_text::tr_by_id(id)).collect();
    let targets: Vec<String> = choices.iter().map(|(_, _, suffix)| format!("drawing:drawing_settings:{key}:{suffix}")).collect();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    let clicked = ui_kit::row(ui, label, |ui| {
        ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { workspace_accent: true, targets: &targets, ..Default::default() })
    });
    choices.get(selected).map(|(value, _, _)| *value).filter(|value| clicked && *value != current)
}

/// A dropdown row showing `current`; its list, `(key, text)` per entry, is built only while it is
/// open. The index picked, when it isn't `selected` already. Each entry's handle is
/// `dialog:list:{id}:{key}`.
fn pick(
    ui: &mut egui::Ui,
    label: &str,
    id: &str,
    current: &str,
    options: impl FnOnce() -> Vec<(String, String)>,
    selected: Option<usize>,
) -> Option<usize> {
    let mut picked = None;
    ui_kit::row(ui, label, |ui| {
        ui_kit::dropdown_menu(ui, id, current, |ui| {
            for (index, (key, text)) in options().iter().enumerate() {
                if ui_kit::list_picker(ui, &format!("{id}:{key}"), text, selected == Some(index)).clicked() {
                    picked = Some(index);
                    ui.close();
                }
            }
        });
    });
    picked.filter(|index| Some(*index) != selected)
}

/// The font row: the built-in font first, then the installed families (listed once in the
/// background, none on the web), never a font file, since drawings name fonts by family. Under it,
/// why the drawing's text is set in the built-in font, when it is. The family picked, when it
/// isn't the drawing's already.
fn font_row(ui: &mut egui::Ui, drawing: &Drawing, filter: &mut String, note: Option<&str>) -> Option<String> {
    let label = tr!("ui.drawing_settings.font");
    let builtin = tr!("sketch_text.builtin_font", family = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY);
    let current = if drawing.font.trim().is_empty() { builtin.as_str() } else { crate::sketch_text::shown_family(&drawing.font) };
    let families = crate::sketch_text::families(ui.ctx());
    let mut options = vec![ui_kit::SearchOption { value: "", label: &builtin, handle: Some(FONT_BUILT_IN) }];
    if let Some(list) = &families {
        options.extend(list.iter().map(|family| ui_kit::SearchOption {
            value: family,
            label: crate::sketch_text::shown_family(family),
            handle: None,
        }));
    }
    let loading = families.is_none().then(|| tr!("sketch_text.loading_fonts"));
    let chosen = ui_kit::row(ui, label, |ui| {
        let mut preview = crate::font_preview::FontDropdownPreview::new(ui.ctx(), crate::font_preview::BuiltinFont::Sketch, drawing.font.trim());
        ui_kit::searchable_dropdown_with_painter(ui, "drawing_settings_font", current, filter, &options, None, loading, &mut preview)
    });
    if let Some(note) = note {
        let note = crate::i18n::tr_diagnostic(note);
        ui_kit::below_row_control(ui, label, ui.available_width(), |ui| {
            ui_kit::text(ui, &note, ui_kit::Text::Note("drawing_settings_font_note"));
        });
    }
    let chosen = chosen.filter(|font| *font != drawing.font)?;
    filter.clear();
    Some(chosen)
}

/// A dim help line under the row labelled `label`.
fn help(ui: &mut egui::Ui, label: &str, id: &'static str) {
    ui_kit::below_row_control(ui, label, ui.available_width(), |ui| {
        ui_kit::text(ui, solidcraft_ui_text::tr_by_id(id), ui_kit::Text::Note(id));
    });
}

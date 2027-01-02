//! In-View Annotation (`view.annotate`, Annotate tab): the view as it stands becomes a still picture
//! to draw on. While it is open the Browser shows the drawing tools in place of the tree and the
//! pointer draws in the view; then the picture goes to the clipboard, or on the Assistant's next
//! message, and the Browser is as it was. The marks and their drawing are `agent_chat::markup`'s.
//!
//! The picture is the window's own frame cut to the free part of the view, so it has all the view
//! shows (dimensions, section, styles), and an agent changing the design meanwhile changes nothing
//! under the marks. Where the window gives no frame, the marks go over the view itself and the
//! picture is drawn when it is sent.
//!
//! Split views are one picture. An open tool or dialog stays where it is, in `app.dialog` and
//! `app.tool`, and waits: its preview is in the picture, its card is not, and it goes on once the
//! drawing is over. The drawing stands in its place ([`front`]) only while the window's keys, the
//! covered view and the card are run.

use std::sync::Arc;

use egui::{ColorImage, Rect, vec2};
use serde_json::{Value, json};
use solidcraft_engine::panels::{InstanceId, LayoutAction, Mutation};
use solidcraft_engine::schema::view_navigation::{AnnotateResult, annotate_params};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::agent_chat::markup::{self, Markup, Style};
use crate::dialogs::{Dialog, Kind};
use crate::panel_runtime::PanelPresentation;
use crate::ui_kit;

pub(crate) const COMMAND: &str = "view.annotate";

/// How long the window has to give its frame, and how long the view first gets to settle: longer
/// when the Browser had to open, which moves the view's free part.
const FRAME_WAIT_MS: f64 = 3_000.0;
const SETTLE_MS: f64 = 150.0;
const SETTLE_OPENED_MS: f64 = 400.0;

/// Where the picture goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum To {
    #[default]
    Clipboard,
    Assistant,
}

impl To {
    pub(crate) fn other(self) -> Self {
        if self == Self::Clipboard { Self::Assistant } else { Self::Clipboard }
    }

    /// The locale key of its button.
    pub(crate) fn label(self) -> &'static str {
        if self == Self::Clipboard { "ui.annotate.copy" } else { "ui.annotate.to_assistant" }
    }

    fn tip(self) -> &'static str {
        if self == Self::Clipboard { "ui.annotate.copy_tip" } else { "ui.annotate.to_assistant_tip" }
    }

    fn target(self) -> &'static str {
        if self == Self::Clipboard { "annotate:copy" } else { "annotate:assistant" }
    }
}

/// What is drawn on.
#[derive(Clone, Default)]
pub(crate) enum Frame {
    /// The view itself.
    #[default]
    Live,
    /// The window's next frame, not asked for yet.
    Wanted,
    /// Asked for with this token, given up at `until` (ms). `part` is the free part of the view, which
    /// is all of the frame that is kept.
    Asked { token: u64, until: f64, part: Rect },
    /// The still picture, `scale` pixels to a point.
    Taken { image: Arc<ColorImage>, scale: f32, texture: Option<egui::TextureHandle> },
}

impl Frame {
    pub(crate) fn ready(&self) -> bool {
        matches!(self, Self::Live | Self::Taken { .. })
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Live => f.write_str("Live"),
            Self::Wanted => f.write_str("Wanted"),
            Self::Asked { token, .. } => write!(f, "Asked({token})"),
            Self::Taken { image, .. } => write!(f, "Taken({:?})", image.resolution()),
        }
    }
}

/// How the Browser stood before the tools took its place.
struct Before {
    open: bool,
    collapsed: bool,
    /// The tab in front of its section.
    active: InstanceId,
}

/// The tool the drawing stands in for: the design it is in, its dialog and its sketch tool.
type Held = (u64, Option<Dialog>, Option<crate::tools::Tool>);

/// What the window keeps for the tool; never saved in the design.
#[derive(Default)]
pub(crate) struct State {
    /// The open drawing, while it doesn't stand in the place of the tool under it.
    drawing: Option<Dialog>,
    held: Option<Held>,
    /// The dialog that was open when the drawing started.
    over: Option<u64>,
    style: Style,
    before: Option<Before>,
    /// The frame the Browser last drew the tools in.
    hosted: u64,
    /// A picture for the clipboard, which the next frame gives the window.
    clipboard: Option<ColorImage>,
}

/// Start drawing on the view. An open tool waits under it; one that is computing doesn't, and a view
/// that shows no model stays: the status line says why nothing starts.
pub(crate) fn start(app: &mut SolveApp, to: To) {
    if markup::drawing(app) {
        return;
    }
    let why = if to == To::Assistant && markup::assistant(app).is_none() {
        tr!("ui.markup.off")
    } else if !markup::view_shown(app) {
        tr!("ui.markup.needs_view")
    } else if app.view_windows.is_child() || app.view_windows.child_tool_owner(app.docs.current_tab()).is_some() {
        tr!("ui.markup.main_window")
    } else if busy(app) {
        tr!("ui.markup.dialog_open")
    } else {
        // A view still turning would leave the first marks behind.
        app.cancel_view_animation();
        app.annotate.over = app.dialog.as_ref().map(|d| d.opened);
        app.annotate.drawing = Some(markup::dialog(to, app.annotate.style));
        show_browser(app);
        return;
    };
    app.set_status(why, true);
}

/// The open tool can't wait: it is computing its OK or holds it for a weld's bead, or an edit is still
/// opening.
pub(crate) fn busy(app: &SolveApp) -> bool {
    app.applying.is_some() || app.pending_feature_edit.is_some() || app.dialog.as_ref().is_some_and(crate::weld_wait::ok_held)
}

/// The open drawing's window.
pub(crate) fn window(app: &SolveApp) -> Option<&Dialog> {
    app.annotate.drawing.as_ref().or(app.dialog.as_ref()).filter(|d| matches!(d.kind, Kind::Markup(_)))
}

pub(crate) fn window_mut(app: &mut SolveApp) -> Option<&mut Dialog> {
    app.annotate.drawing.as_mut().or(app.dialog.as_mut()).filter(|d| matches!(d.kind, Kind::Markup(_)))
}

/// Put the drawing in the place of the tool under it, so that keys, the view and the card are the
/// drawing's, until [`back`].
pub(crate) fn front(app: &mut SolveApp) {
    // A tool in a window of its own has its card and its keys there.
    if app.view_windows.child_tool_owner(app.docs.current_tab()).is_some() {
        return;
    }
    if let Some(drawing) = app.annotate.drawing.take() {
        app.annotate.held = Some((app.session.uid, app.dialog.replace(drawing), app.tool.take()));
    }
}

/// Give the tool under the drawing its place back. Where another tool opened meanwhile, both end for
/// it, as an open tool does.
pub(crate) fn back(app: &mut SolveApp) {
    let Some((design, dialog, tool)) = app.annotate.held.take() else { return };
    if design != app.session.uid {
        return;
    }
    let (new, new_tool) = (std::mem::replace(&mut app.dialog, dialog), std::mem::replace(&mut app.tool, tool));
    if new.as_ref().is_some_and(|d| matches!(d.kind, Kind::Markup(_))) {
        app.annotate.drawing = new;
    } else if new.is_some() || new_tool.is_some() {
        crate::dialogs::cancel(app);
        (app.dialog, app.tool) = (new, new_tool);
    }
}

/// End the drawing without a picture. The tool under it goes on.
pub(crate) fn close(app: &mut SolveApp) {
    back(app);
    app.annotate.drawing = None;
}

/// Command `id` starts: it finds the tool under the drawing as if nothing had been drawn. One that
/// opens a tool of its own ends the drawing.
pub(crate) fn before_start(app: &mut SolveApp, id: &str) {
    back(app);
    if markup::drawing(app) && !matches!(id, COMMAND | markup::COMMAND) && app.interactive(id) {
        close(app);
    }
}

/// Dialog OK and Dialog Apply (`id`) while drawing: OK is the first button of the drawing, which has no
/// Apply. Neither is the tool's that waits. False for another command, or when nothing is being drawn.
pub(crate) fn accept(app: &mut SolveApp, id: &str) -> bool {
    let Some(markup) = markup::open_mut(app).filter(|_| matches!(id, "ui.dialog_ok" | "ui.dialog_apply")) else { return false };
    if id == "ui.dialog_apply" {
        app.set_status(tr!("ui.dialog_apply_none"), false);
    } else if markup.offers(markup.to) == Some(true) {
        markup.send = Some(markup.to);
    }
    true
}

/// The drawing goes with its design to the design's tab ([`unpark`]).
pub(crate) fn park(app: &mut SolveApp) -> Option<Dialog> {
    back(app);
    app.annotate.drawing.take()
}

pub(crate) fn unpark(app: &mut SolveApp, drawing: Dialog) {
    app.annotate.over = app.dialog.as_ref().map(|d| d.opened);
    app.annotate.drawing = Some(drawing);
}

/// `view.annotate` called by a program: the picture with the marks as they are given goes to the
/// clipboard, and no tool opens.
pub(crate) fn run(app: &mut SolveApp, params: &Value) -> Result<Value, String> {
    // The engine's own check of the parameters, so both say the same.
    let given = annotate_params(params).map_err(|e| format!("{COMMAND}: {e}"))?;
    let (width, height, rgba) = markup::picture(app, &given.marks)?;
    app.annotate.clipboard = Some(ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba));
    Ok(json!(AnnotateResult { marks: given.marks.len(), width, height }))
}

/// Open the Browser and bring it to the front, and remember how it stood. In a window too small for
/// it the tools are in a card over the view.
fn show_browser(app: &mut SolveApp) {
    if app.annotate.before.is_none() && !app.shell.small_window.hides("browser") {
        let layout = app.panel_runtime().map(|runtime| runtime.layout().layout());
        let panel = layout.and_then(|layout| layout.instances.iter().find(|panel| panel.id.0 == "browser"));
        app.annotate.before = panel.map(|panel| {
            let section = layout.and_then(|layout| layout.containing(&panel.id).ok()).filter(|_| panel.requested_open);
            Before {
                open: panel.requested_open,
                collapsed: section.is_some_and(|section| section.collapsed),
                active: section.map_or_else(|| panel.id.clone(), |section| section.active.clone()),
            }
        });
        crate::browser::reveal_shared_panel(app, "browser");
    }
}

/// Put the Browser back as it stood.
fn restore_browser(app: &mut SolveApp, before: &Before) {
    if !before.open {
        return crate::browser::close_shared_panel(app, "browser");
    }
    let Some(layout) = app.panel_runtime().map(|runtime| runtime.layout().layout()) else { return };
    let Ok(section) = layout.containing(&InstanceId("browser".into())) else { return };
    let mut mutations = Vec::new();
    if section.active != before.active && layout.containing(&before.active).is_ok_and(|other| other.id == section.id) {
        mutations.push(Mutation::Activate { instance: before.active.clone() });
    }
    if before.collapsed && !section.collapsed {
        mutations.push(Mutation::Collapse { section: section.id.clone(), collapsed: true });
    }
    if !mutations.is_empty() {
        let _ = app.dispatch_panel_layout(LayoutAction::Apply { expected_revision: None, mutations });
    }
}

/// Once a frame, whatever the window shows: hand over a copied picture, and give the Browser its
/// tree back once the tool is closed, however it closed.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    if let Some(image) = app.annotate.clipboard.take() {
        ctx.copy_image(image);
    }
    // Something else opened over the tool that waits: the timeline's edit, a row's menu.
    let opened = app.dialog.as_ref().map(|d| d.opened).filter(|opened| Some(*opened) != app.annotate.over);
    if app.annotate.drawing.is_some() && (opened.is_some() || busy(app)) {
        close(app);
    }
    // Esc before the picture is there: not for a value box of the tool that waits.
    if waiting(app) && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        close(app);
    }
    if !markup::drawing(app)
        && let Some(before) = app.annotate.before.take()
    {
        restore_browser(app, &before);
    }
}

/// The part of `view` (the shown view, or all of the split ones) no panel or window covers.
fn free_part(app: &SolveApp, view: Rect) -> Option<Rect> {
    use crate::panel_runtime::egui_rect;
    let content = crate::shell::workspace_content(app, crate::shell::content_rect(app, view)).intersect(view);
    let part = crate::shell::host_usable_in(app, Some(content)).map_or(content, |usable| {
        let covers: Vec<Rect> = usable.obstacles.iter().copied().map(egui_rect).collect();
        crate::viewport_layout::free_rect(content, &covers)
    });
    (part.is_finite() && part.is_positive()).then_some(part)
}

/// Where a picture of `size` points stands in `part`: at its corner while the view is as large as
/// when it was taken, else as large as fits, in the middle.
fn place(part: Rect, size: egui::Vec2, scale: f32) -> Rect {
    if (part.size() - size).abs().max_elem() < 2.0 {
        // On whole pixels, so the still picture is as sharp as the view was.
        return Rect::from_min_size((part.min * scale).round() / scale, size);
    }
    let fits = (part.width() / size.x).min(part.height() / size.y);
    Rect::from_center_size(part.center(), size * fits)
}

/// The window has a frame of its own waiting.
pub(crate) fn pending(app: &SolveApp) -> bool {
    markup::open(app).is_some_and(|markup| matches!(markup.frame, Frame::Asked { .. }))
}

/// The still picture is not there yet. What floats over the view stays out of it: the open tool's
/// card and value boxes, and notices.
pub(crate) fn waiting(app: &SolveApp) -> bool {
    markup::open(app).is_some_and(|markup| !markup.ready())
}

/// The view's own controls give way: all of them once the still picture stands in for the view, and
/// those that only move the camera already while its frame is awaited.
pub(crate) fn hides_controls(app: &SolveApp) -> [bool; 2] {
    markup::open(app).map_or([false; 2], |markup| [true, markup.frame.ready()])
}

/// A frame came: the one asked for, cut to the free part of the view, is what is drawn on.
pub(crate) fn receive(app: &mut SolveApp, token: u64, image: &Arc<ColorImage>) {
    let scale = app.viewport.pixels_per_point();
    if let Some(markup) = markup::open_mut(app)
        && let Frame::Asked { token: asked, part, .. } = markup.frame
        && asked == token
    {
        let image = crate::issue_report::ticket::crop(image, Some(part), scale);
        markup.frame = Frame::Taken { image, scale, texture: None };
    }
}

/// Draw the tool over the view, or over all of the split ones. Called after they have drawn.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    if !markup::drawing(app) || app.view_windows.is_child() {
        return;
    }
    let ctx = ui.ctx().clone();
    let now = crate::now_ms();
    // Nothing under the drawing takes the pointer: no header, no splitter, no empty cell.
    ui.interact(ui.max_rect(), ui.scope_id().with("view_annotate"), egui::Sense::click_and_drag());
    if let Some(markup) = markup::open_mut(app)
        && matches!(markup.frame, Frame::Asked { until, .. } if now > until)
    {
        markup.frame = Frame::Live;
    }
    // Without a frame there is only a picture of the focused view.
    let live = markup::open(app).is_some_and(|markup| matches!(markup.frame, Frame::Live));
    let area = app.viewport.rect.filter(|_| live).unwrap_or(ui.max_rect());
    let Some(part) = free_part(app, area) else { return };
    if markup::open(app).is_some_and(|markup| matches!(markup.frame, Frame::Wanted)) {
        let opened = app.annotate.before.as_ref().is_some_and(|before| !before.open || before.collapsed);
        let settle = if opened { SETTLE_OPENED_MS } else { SETTLE_MS };
        let token = app.shots.token.saturating_add(1);
        app.shots.token = token;
        app.shots.queued.push((token, now + settle, 0));
        if let Some(markup) = markup::open_mut(app) {
            markup.frame = Frame::Asked { token, until: now + FRAME_WAIT_MS, part };
        }
    }
    let assistant = markup::assistant(app);
    let Some(markup) = markup::open_mut(app) else { return };
    markup.assistant = assistant;
    let view = match &mut markup.frame {
        Frame::Asked { part: kept, .. } => {
            *kept = part;
            ctx.request_repaint();
            return;
        }
        Frame::Taken { image, scale, texture } => {
            let texture = texture.get_or_insert_with(|| ctx.load_texture("view_annotate", image.clone(), egui::TextureOptions::LINEAR));
            let view = place(part, vec2(image.width() as f32, image.height() as f32) / *scale, *scale);
            let painter = ui.painter_at(part);
            // A view that has changed its shape since shows beside the picture.
            if !view.expand(1.0).contains_rect(part) {
                painter.rect_filled(part, 0.0, Tokens::view().viewport_bottom);
            }
            let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            painter.image(texture.id(), view, whole, egui::Color32::WHITE);
            view
        }
        Frame::Live | Frame::Wanted => part,
    };
    app.annotate.style = markup.style;
    crate::scenario::publish_rect("viewport:annotate", view);
    markup::show(app, ui, view);
    if let Some(to) = markup::open_mut(app).and_then(|markup| markup.send.take()) {
        match send(app, &ctx, to) {
            Ok(()) => close(app),
            // The still picture covers the view's notices: the tools say it.
            Err(why) => {
                if let Some(d) = window_mut(app) {
                    d.error = Some(why);
                }
            }
        }
        ctx.request_repaint();
    }
}

/// OK in the card over the view: its first button.
pub(crate) fn done(app: &mut SolveApp, ctx: &egui::Context, markup: &mut Markup) -> Result<(), String> {
    markup.finish_text();
    let to = markup.to;
    deliver(app, ctx, markup, to)
}

fn send(app: &mut SolveApp, ctx: &egui::Context, to: To) -> Result<(), String> {
    let Some(markup) = markup::open_mut(app) else { return Ok(()) };
    markup.finish_text();
    let markup = markup.clone();
    deliver(app, ctx, &markup, to)
}

/// Draw the marks into the picture and give it to the clipboard or the Assistant.
fn deliver(app: &mut SolveApp, ctx: &egui::Context, markup: &Markup, to: To) -> Result<(), String> {
    let (image, scale) = match &markup.frame {
        Frame::Taken { image, scale, .. } => (image.clone(), *scale),
        _ => live(app)?,
    };
    let [width, height] = image.resolution();
    let mut rgba: Vec<u8> = image.pixels().iter().flat_map(|pixel| [pixel.r(), pixel.g(), pixel.b(), 255]).collect();
    markup::paint(&mut rgba, width as u32, height as u32, scale, markup.marks(), ctx);
    match to {
        To::Clipboard => {
            app.annotate.clipboard = Some(ColorImage::from_rgba_unmultiplied([width, height], &rgba));
            app.set_status(tr!("ui.annotate.copied"), false);
        }
        To::Assistant => markup::attach_to_message(app, width, height, &rgba)?,
    }
    Ok(())
}

/// The free part of the view as the app draws it now.
fn live(app: &SolveApp) -> Result<(Arc<ColorImage>, f32), String> {
    let none = || tr!("ui.markup.needs_view").to_string();
    let (view, part) = app.viewport.rect.and_then(|view| Some((view, free_part(app, view)?))).ok_or_else(none)?;
    let (width, height, scale) = markup::picture_size(view, app.viewport.pixels_per_point());
    let rgba = crate::control::view_rgba_from(app, &crate::viewport::drawn_camera(app), width, height)?;
    let image = Arc::new(ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &rgba));
    Ok((crate::issue_report::ticket::crop(&image, Some(part.translate(-view.min.to_vec2())), scale), scale))
}

/// The Browser has the tools (or will, once the still picture is there): no card over the view.
pub(crate) fn in_browser(app: &SolveApp, ctx: &egui::Context, markup: &Markup) -> bool {
    !markup.ready() || ctx.cumulative_frame_nr().saturating_sub(app.annotate.hosted) <= 2
}

/// The Browser panel's header while it has the tools.
pub(crate) fn presentation(app: &SolveApp) -> Option<PanelPresentation> {
    let command = window(app)?.command()?;
    let spec = solidcraft_engine::find_command(command)?;
    Some(PanelPresentation {
        title: app.tr_label(spec.label).into(),
        icon: spec.icon.into(),
        status: None,
        attention: false,
        actions: Vec::new(),
        menu_heading: None,
    })
}

/// The tools in the Browser's place.
pub(crate) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    use crate::dialogs::tool_body::desktop_fields;
    use crate::tool_form::adapter;
    use crate::tool_form::host::{ToolActions, ToolHeader};
    use ui_kit::BackingTooltipExt as _;
    let ctx = ui.ctx().clone();
    app.annotate.hosted = ctx.cumulative_frame_nr();
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Some(header) = presentation(app) else { return };
    let Some(d) = window_mut(app) else { return };
    let (opened, error) = (d.opened, d.error.clone());
    let Kind::Markup(markup) = &mut d.kind else { return };
    let (first, second) = (markup.to, markup.to.other());
    let tr = solidcraft_ui_text::tr_by_id;
    let actions = ToolActions { accept: Some(tr(first.label())), cancel: tr!("ui.cancel"), secondary: None, valid: markup.ready(), applying: false };
    let mut cancel = false;
    let t = Tokens::get();
    let top = ui.cursor().top();
    let output = egui::ScrollArea::vertical().id_salt("view_annotate").auto_shrink([false, true]).show(ui, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_8 as i8, t.space_4 as i8)).show(ui, |ui| {
            adapter::show(&ctx, "tool", Some(opened), ToolHeader { icon: &header.icon, title: &header.title }, actions, || {
                ui_kit::scope(ui, |ui| {
                    desktop_fields(ui, |body| markup.fields(body, false));
                    if let Some(error) = &error {
                        ui_kit::text(ui, error, ui_kit::Text::Report("annotate_error", true));
                    }
                    for (to, primary) in [(first, true), (second, false)] {
                        let Some(enabled) = markup.offers(to) else { continue };
                        let button = ui_kit::wide_form_button(ui, tr(to.label()), primary, enabled);
                        crate::panel_runtime::register_content_focus(ui.ctx(), &button);
                        crate::scenario::publish_target(to.target(), button.rect);
                        let why = markup.assistant.filter(|_| to == To::Assistant).and_then(Result::err).unwrap_or(to.tip());
                        if button.backing_on_hover_text(tr(to.tip())).backing_on_disabled_hover_text(tr(why)).clicked() {
                            markup.send = Some(to);
                            ui.ctx().request_repaint();
                        }
                    }
                    let button = ui_kit::wide_form_button(ui, tr!("ui.cancel"), false, true);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &button);
                    crate::scenario::publish_target("annotate:cancel", button.rect);
                    cancel = button.clicked();
                });
            });
        });
    });
    crate::panel_runtime::report_content_extent(ui, top, output.content_size.y, true);
    if cancel {
        close(app);
    }
}

#[cfg(test)]
#[path = "view_annotate_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

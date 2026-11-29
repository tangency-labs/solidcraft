//! The Assistant button's overview: what its mark says when several designs have an Assistant at
//! work ([`entry_state`]), and the compact card under the button that lists them ([`show`]).
//!
//! The card opens while the pointer rests on the button (or on the card, or on the gap between
//! them) when there is something to look at, and on a right click, which keeps it until a click
//! elsewhere, Escape or a pick. A row names a design and opens the Assistant there.

use super::tab_status::{AssistantOverview, TabStatus, assistant_overview, busy_text, tab_status_text};
use super::{AssistantMark, assistant_mark, assistant_state_text, reveal, shown};
use crate::SolveApp;
use crate::ui_kit::{AssistantEntryState, Container, Surface};
use egui::{Align2, FontId, Rect, Sense, pos2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr;

/// The card's width.
const WIDTH: f32 = 260.0;
/// The space between the button and the card.
const GAP: f32 = 4.0;

/// The button's mark for these facts, most pressing first: requests waiting for an answer, then
/// several Assistants (or one in another design) working, then the shown design alone working (the
/// spinner), then a finished turn nobody has looked at, a failure in any design, a sign-in any
/// design needs, and last the shown design's own mark.
pub(crate) fn state_for(
    mark: AssistantMark,
    waiting_total: usize,
    busy_tabs: usize,
    background_busy: bool,
    unread_done_tabs: usize,
    any_error: bool,
    any_needs_auth: bool,
) -> AssistantEntryState {
    if waiting_total > 0 {
        return AssistantEntryState::Waiting(waiting_total);
    }
    if busy_tabs >= 2 || (busy_tabs >= 1 && background_busy) {
        return AssistantEntryState::BusyCount(busy_tabs);
    }
    if busy_tabs == 1 && mark == AssistantMark::Busy {
        return AssistantEntryState::Busy;
    }
    if unread_done_tabs > 0 {
        return AssistantEntryState::UnreadDone;
    }
    if any_error {
        return AssistantEntryState::Stopped;
    }
    if any_needs_auth {
        return AssistantEntryState::NeedsAuth;
    }
    match mark {
        AssistantMark::Quiet => AssistantEntryState::Quiet,
        AssistantMark::Ready => AssistantEntryState::Ready,
        AssistantMark::Busy => AssistantEntryState::Busy,
        AssistantMark::NeedsAuth | AssistantMark::NoDesign => AssistantEntryState::NeedsAuth,
        AssistantMark::Stopped => AssistantEntryState::Stopped,
        AssistantMark::Waiting(count) => AssistantEntryState::Waiting(count),
    }
}

/// The button's mark: the shown design's own, or what the other designs add to it.
pub(crate) fn entry_state(app: &SolveApp) -> AssistantEntryState {
    entry_state_of(app, &assistant_overview(app))
}

/// [`entry_state`] for an overview already built this frame.
pub(crate) fn entry_state_of(app: &SolveApp, overview: &AssistantOverview) -> AssistantEntryState {
    let background_busy = overview.entries.iter().any(|entry| !entry.active && entry.status == Some(TabStatus::Working));
    state_for(
        assistant_mark(app),
        overview.waiting_total,
        overview.busy_tabs,
        background_busy,
        overview.unread_done_tabs,
        overview.error_tabs > 0,
        overview.needs_auth_tabs > 0,
    )
}

/// Resting on the button is worth a card when two designs have something to say, or another
/// design than the shown one does.
fn worth_a_look(overview: &AssistantOverview) -> bool {
    overview.background_active || overview.entries.iter().filter(|entry| entry.status.is_some()).count() >= 2
}

/// What the card remembers between frames.
#[derive(Clone, Copy, Default)]
struct Card {
    /// A right click opened it: it stays until a click elsewhere, Escape or a pick.
    pinned: bool,
    /// A pick or a click elsewhere closed it: it stays shut until the pointer leaves.
    dismissed: bool,
    /// Where it was drawn last frame.
    rect: Option<Rect>,
}

/// The card's state key: one per window, as the card is drawn in the window whose bar holds the button.
fn card_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("sc_assistant_overview", ctx.viewport_id()))
}

/// The dot a status has in the card, as in the tab strip.
fn dot_colour(t: &Tokens, status: TabStatus) -> egui::Color32 {
    match status {
        TabStatus::Working => t.agent_busy,
        TabStatus::Waiting(_) | TabStatus::NeedsAuth => t.warning,
        TabStatus::Done => t.agent_ok,
        TabStatus::Error => t.error,
    }
}

/// Draws the card under `button` when it is due, and acts on a pick. Returns whether it is shown
/// (the button then leaves its own tooltip out). `response` is the button's; `overview` is this
/// frame's, as the bar built it for the button's mark.
pub(crate) fn show(
    app: &mut SolveApp,
    ctx: &egui::Context,
    button: Rect,
    response: &egui::Response,
    customizing: bool,
    overview: &AssistantOverview,
) -> bool {
    let id = card_id(ctx);
    let mut card = ctx.data(|data| data.get_temp::<Card>(id)).unwrap_or_default();
    if customizing || !shown(app) {
        ctx.data_mut(|data| data.remove::<Card>(id));
        return false;
    }
    if response.secondary_clicked() {
        card.pinned = true;
        card.dismissed = false;
        // The card answers this right click: the bar's item menu stays shut (it opens while customizing).
        crate::app_bar::claim_tab_context_click(ctx);
    } else if response.clicked() {
        // A left click toggles the panel; the card has done its job.
        card.pinned = false;
        card.dismissed = true;
    }
    // The pointer is on the button, on the card, or between them.
    let near = ctx.pointer_hover_pos().is_some_and(|at| {
        response.hovered()
            || card.rect.is_some_and(|rect| {
                let gap = Rect::from_x_y_ranges(button.x_range(), button.bottom()..=rect.top().max(button.bottom())).expand(1.0);
                rect.contains(at) || gap.contains(at)
            })
    });
    if !near {
        card.dismissed = false;
    }
    if !(card.pinned || (near && !card.dismissed && worth_a_look(overview))) {
        card.rect = None;
        ctx.data_mut(|data| data.insert_temp(id, card));
        return false;
    }
    let idle = assistant_state_text(assistant_mark(app));
    let mut pick = None;
    let frame = Container::menu_frame();
    // The card is WIDTH wide with the frame's margins and stroke.
    let inner = WIDTH - frame.total_margin().sum().x;
    let area = Container::new(ctx, Surface::Popup)
        .area(egui::Id::unique("sc_assistant_overview_card"))
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(pos2(button.right(), button.bottom() + GAP))
        .constrain(true)
        .fade_in(false)
        .show(ctx, |ui| {
            Container::show_backing(ui, frame, |ui| {
                ui.set_width(inner);
                rows(ui, overview, &idle, id, &mut pick);
            });
        });
    let rect = area.response.rect;
    solidcraft_ui_registry::publish_target("assistant:popover", rect);
    card.rect = Some(rect);
    let pressed_elsewhere = ctx.input(|input| input.pointer.any_pressed())
        && ctx.input(|input| input.pointer.interact_pos()).is_some_and(|at| !rect.contains(at) && !button.contains(at));
    // Escape that closes the card is the card's: no other handler gets it too.
    let escape = card.pinned && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    // A file loading into the window keeps the tabs as they are: the pick waits.
    let pick = pick.filter(|_| !app.file_load_holds());
    let closing = pick.is_some() || pressed_elsewhere || escape;
    if closing {
        card.pinned = false;
        card.dismissed = true;
        card.rect = None;
    }
    ctx.data_mut(|data| data.insert_temp(id, card));
    if let Some(index) = pick {
        // Also for the shown design: it leaves the start page, as a click on its tab does.
        crate::documents::switch(app, index);
        // `switch` does nothing while a file dialog or a save is open.
        if app.docs.active == index {
            reveal(app);
            // Looking at the design's Assistant is seeing what it finished.
            app.agent_chat.unread_done = false;
        }
    }
    !closing
}

/// The card's header and one row per design.
fn rows(ui: &mut egui::Ui, overview: &AssistantOverview, idle: &str, card: egui::Id, pick: &mut Option<usize>) {
    let t = Tokens::get();
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height), Sense::hover());
    ui.painter().text(
        pos2(head.left() + t.space_8, head.center().y),
        Align2::LEFT_CENTER,
        tr("ui.assistant_overview_title"),
        crate::ui_kit::type_face::semibold(t.font_small),
        t.form_dim,
    );
    if overview.busy_tabs >= 2 {
        ui.painter().text(
            pos2(head.right() - t.space_8, head.center().y),
            Align2::RIGHT_CENTER,
            busy_text(overview.busy_tabs),
            FontId::proportional(t.font_small),
            t.form_dim,
        );
    }
    for entry in &overview.entries {
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), t.control_height));
        // Keyed by the design, so the row keeps its identity when the list reorders.
        let response = ui.interact(rect, card.with(("row", entry.index)), Sense::click());
        let hot = response.hovered() || response.has_focus();
        let painter = ui.painter();
        if hot {
            painter.rect_filled(rect, t.control_radius, t.accent_soft);
        }
        let status = match (entry.status, entry.stage.as_deref()) {
            (Some(TabStatus::Working), Some(stage)) if !stage.is_empty() => stage.to_string(),
            (Some(status), _) => tab_status_text(status),
            (None, _) => idle.to_string(),
        };
        let line = |text: String, font: FontId, colour: egui::Color32, width: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(text, font, colour);
            job.wrap.max_width = width.max(0.0);
            job.wrap.max_rows = 1;
            painter.layout_job(job)
        };
        let ink = if hot { t.form_primary } else { t.form_ink };
        let left = rect.left() + t.space_8 + 6.0 + t.space_8;
        let right = rect.right() - t.space_8;
        let note = line(status.clone(), FontId::proportional(t.font_small), t.form_dim, rect.width() * 0.5);
        let title_font = if entry.active { crate::ui_kit::type_face::semibold(t.font_label) } else { FontId::proportional(t.font_label) };
        let title = line(entry.title.clone(), title_font, ink, right - note.size().x - t.space_8 - left);
        if let Some(status) = entry.status {
            painter.circle_filled(pos2(rect.left() + t.space_8 + 3.0, rect.center().y), 3.0, dot_colour(&t, status));
        }
        painter.galley(pos2(left, rect.center().y - title.size().y / 2.0), title, ink);
        painter.galley(pos2(right - note.size().x, rect.center().y - note.size().y / 2.0), note, t.form_dim);
        solidcraft_ui_registry::publish_target(&format!("assistant:popover:tab:{}", entry.index), rect);
        let label = format!("{}: {status}", entry.title);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            *pick = Some(entry.index);
        }
    }
}

//! Desktop clock, placement handles and contextual actions for window notices.
use crate::{SolveApp, ui_intent::NodeId, ui_kit::present::notices};
use egui::Context;

pub(crate) use notices::{RETURNED_SECONDS, STATUS_MS};

#[derive(Default)]
pub(crate) struct NoticeFrame {
    pub(crate) driving: Option<crate::dim_view::DrivingOffer>,
    pub(crate) status_revision: u64,
    /// Whose history the status message is about ([`SolveApp::offers_undo`]).
    pub(crate) status_history: (u64, Option<u64>),
    pub(crate) mouse_revision: u64,
    pub(crate) mouse_offer: Option<crate::space_mouse_offer::Offer>,
    pub(crate) pen: bool,
    pub(crate) wheel: bool,
    pub(crate) now_ms: f64,
    pub(crate) dismissed_placement: Option<NodeId>,
    pub(crate) dismissed_meshing: Option<NodeId>,
    pub(crate) dismissed_computing: Option<NodeId>,
    pub(crate) ctx: Option<Context>,
    status_left: Option<f32>,
}

pub(crate) fn prepare(app: &mut SolveApp, ctx: &Context) {
    // Update offers in their original order. In particular a status still suppresses
    // a device offer on the frame in which that status times out.
    crate::stand_up::note_due(app, ctx);
    let offer = crate::space_mouse_offer::due(app, ctx);
    if app.notice_frame.mouse_offer != offer {
        app.notice_frame.mouse_revision = app.notice_frame.mouse_revision.wrapping_add(1);
    }
    app.notice_frame.mouse_offer = offer;
    app.notice_frame.pen = crate::pen_offer::due(app, ctx);
    app.notice_frame.wheel = crate::wheel_hint::due(app, ctx).is_some();
    app.notice_frame.now_ms = crate::now_ms();
    if let Some((_, at, error)) = &app.status
        && (*error || !app.status_is_tool_hint || (app.preferences.sketch_tool_hints && crate::workspace::tool_receives_input(app)))
        && app.status_sticky_at != Some(*at)
    {
        app.notice_frame.status_left = notices::status_remaining(ctx, app.status_now_ms() - at);
        if app.notice_frame.status_left.is_none() {
            app.status = None;
        }
    }
}

pub(crate) fn remaining(app: &SolveApp, ctx: &Context, name: &str) -> Option<f32> {
    match name {
        "stand_up" => Some(crate::stand_up::note_left(app, ctx)),
        "space_mouse_offer" => Some(crate::space_mouse_offer::left(app, ctx)),
        "pen_offer" => Some(crate::pen_offer::left(app, ctx)),
        "wheel_hint" => Some(crate::wheel_hint::left(app, ctx)),
        "status" => app.notice_frame.status_left,
        _ => None,
    }
}

pub(crate) fn record(app: &mut SolveApp, ctx: &Context, card: notices::Painted<'_>) {
    use crate::scenario::{publish_handle, publish_rect, publish_target};
    let name = notices::source(card.id);
    let toast = card.toast;
    let r = toast.rect;
    if name != "status" {
        publish_rect(&format!("toast:{name}"), r);
    }
    match name {
        "safe_graphics" => {
            if let Some(b) = toast.buttons.first() {
                publish_target("toast:safe_graphics:button", *b);
            }
        }
        "stand_up" => {
            for (handle, b) in crate::stand_up::NOTE_HANDLES.iter().zip(&toast.buttons) {
                publish_handle(handle, b.center());
            }
            if let Some(b) = toast.close {
                publish_handle(crate::stand_up::NOTE_CLOSE_HANDLES[1], b.center());
            }
            crate::stand_up::note_keep(app, ctx, r);
        }
        "space_mouse_offer" | "pen_offer" | "usage_stats" => {
            for (i, b) in toast.buttons.iter().enumerate() {
                publish_rect(&format!("toast:{name}:button:{i}"), *b);
            }
            if name == "space_mouse_offer" {
                crate::space_mouse_offer::keep(app, ctx, r);
            }
            if name == "pen_offer" {
                crate::pen_offer::keep(app, ctx, r);
            }
        }
        "wheel_hint" => {
            for (handle, b) in crate::wheel_hint::HANDLES.iter().skip(1).zip(&toast.buttons) {
                publish_rect(handle, *b);
            }
            crate::wheel_hint::keep(app, ctx, r);
        }
        "status" => {
            publish_rect("toast", r);
            publish_handle("status:chip", r.center());
            if let Some(button) = toast.buttons.first()
                && let Some((text, _, true)) = &app.status
            {
                if solidcraft_engine::io::limits::import_limit_detail(text).is_some() {
                    publish_target("toast:import_settings", *button);
                } else if app.offers_convert_mesh().is_some() {
                    publish_target("toast:convert_mesh", *button);
                }
            }
        }
        "computing" => {
            if let Some(b) = toast.buttons.first() {
                publish_handle("toast:computing:cancel", b.center());
            }
            if app.status.is_none() {
                publish_rect("toast", r);
            }
        }
        _ => {}
    }
}

pub(crate) fn mouse_action(app: &mut SolveApp, act: crate::space_mouse_offer::Action) {
    if let (Some(ctx), Some(offer)) = (app.notice_frame.ctx.clone(), app.notice_frame.mouse_offer.clone()) {
        crate::space_mouse_offer::act(app, &ctx, &offer, act);
    }
}

pub(crate) fn pen_action(app: &mut SolveApp, act: crate::pen_offer::Action) {
    if let Some(ctx) = app.notice_frame.ctx.clone() {
        crate::pen_offer::act(app, &ctx, act);
    }
}

pub(crate) fn report_status(app: &mut SolveApp) {
    if let Some(ctx) = app.notice_frame.ctx.clone() {
        let text = app.status.take().map(|(text, _, _)| text);
        let dialog = app.dialog.clone();
        crate::issue_report::begin(app, &ctx, dialog.as_ref(), text.as_deref());
    }
}

/// Place the described notices in the free rectangle supplied by the owning surface.
pub(crate) fn paint(app: &mut SolveApp, ui: &egui::Ui, free: egui::Rect, fallback: Option<egui::Rect>, only: Option<&str>) -> Vec<egui::Rect> {
    let mut shown = Vec::new();
    // No notice is in the picture of the view In-View Annotation takes.
    if crate::view_annotate::pending(app) {
        return shown;
    }
    if let Some(module) = app.ui_runtime.placement(app, "notices", None) {
        let place = match crate::viewport::ToastPlace::current(ui.ctx()) {
            crate::viewport::ToastPlace::Corner => crate::ui_kit::toast::Place::Corner,
            crate::viewport::ToastPlace::Centre => crate::ui_kit::toast::Place::Centre,
        };
        let (cards, clicked) =
            notices::stack(ui, free, fallback, place, &module, &app.ui_runtime.post(), only, |name| remaining(app, ui.ctx(), name));
        for card in cards {
            shown.push(card.toast.rect);
            record(app, ui.ctx(), card);
        }
        if clicked {
            app.apply_module_intents(ui.ctx());
        }
    }
    shown
}

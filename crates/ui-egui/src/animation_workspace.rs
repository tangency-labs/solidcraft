//! Experimental animation workspace entry for native motion tools.
//! The existing Motion Study dialog owns transport, editing, pose preview, and
//! timeline semantics. This module owns only selection and workspace navigation.

use crate::SolveApp;
use crate::ui_kit::{Button, button};
use serde_json::{Value, json};
use solidcraft_views::ViewKind;
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub(crate) fn enabled() -> bool {
    std::env::var_os("SOLIDCRAFT_EXPERIMENTAL_ANIMATION").as_deref() == Some(std::ffi::OsStr::new("1"))
}

pub(crate) fn available(app: &SolveApp) -> bool {
    enabled() && app.preferences.workspace_follows_view
}

pub(crate) fn active(app: &SolveApp) -> bool {
    available(app) && app.docs.views.active().kind == ViewKind::Animation
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Study(u64),
    Exploded(u64),
}

impl Clip {
    fn selector(self, back: bool) -> Value {
        match self {
            Self::Study(id) => json!({"study":id}),
            Self::Exploded(id) => json!({"view":id,"back":back}),
        }
    }
}

fn choose(clips: &[(Clip, String)], prior: Option<Clip>) -> Option<Clip> {
    prior.filter(|id| clips.iter().any(|(clip, _)| clip == id)).or_else(|| clips.first().map(|(clip, _)| *clip))
}

fn open_timeline(app: &mut SolveApp, selected: Option<Clip>, at: f64) {
    app.start("motion.study");
    if let Some(Clip::Study(id)) = selected
        && let Some(crate::dialogs::Kind::Motion(dialog)) = app.dialog.as_mut().map(|d| &mut d.kind)
    {
        match crate::dialogs_motion::preset(&app.session, dialog, &json!({"study":id})) {
            Ok(()) => {
                if let crate::dialogs_motion::Mo::MotionStudy { step, .. } = dialog {
                    *step = at;
                }
            }
            Err(error) => app.set_status(error, true),
        }
    }
}

const FPS: f64 = 24.0;
// Limit solver replay for interactive previews. The time ruler retains the
// native study duration; export is still the native command, not this cache.
const INTERACTIVE_LAST: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq)]
struct PoseKey {
    owner: (u64, u64),
    revision: u64,
    clip: Clip,
    back: bool,
    index: usize,
    last: usize,
}

pub(crate) struct Pose {
    pub(crate) doc: Arc<solidcraft_engine::doc::Document>,
    pub(crate) world: Arc<solidcraft_engine::doc::ModelState>,
}

#[derive(Default)]
pub(crate) struct State {
    owner: Option<(u64, u64)>,
    selected: Option<Clip>,
    back: bool,
    cursor: f64,
    playing: bool,
    looping: bool,
    pending: Option<(PoseKey, mpsc::Receiver<Result<Pose, String>>)>,
    shown: Option<(PoseKey, Pose)>,
    failed: Option<PoseKey>,
}

fn frame_at(cursor: f64, duration_steps: u32) -> (usize, usize) {
    let source_last = duration_steps.max(1) as usize;
    let last = source_last.min(INTERACTIVE_LAST);
    let at = (cursor / source_last as f64).clamp(0.0, 1.0);
    ((last as f64 * at).round() as usize, last)
}

fn queue_pose(app: &SolveApp, key: PoseKey, window: egui::Context) -> mpsc::Receiver<Result<Pose, String>> {
    let (send, receive) = mpsc::sync_channel(1);
    let session = app.session.scratch();
    std::thread::spawn(move || {
        let mut frame = None;
        let result = session
            .visit_animation_poses(
                &key.clip.selector(key.back),
                key.last + 1,
                key.index..key.index + 1,
                || false,
                |_, pose| {
                    frame = Some(Pose { doc: pose.doc.clone(), world: pose.world_state()? });
                    Ok(())
                },
            )
            .map_err(|error| error.to_string())
            .and_then(|_| frame.ok_or_else(|| "No native pose was evaluated.".to_owned()));
        let _ = send.send(result);
        window.request_repaint();
    });
    receive
}

/// A compact key lane. Diamonds come from the already-authored native study;
/// dragging the lane moves time, never edits or invents a key.
fn key_lane(ui: &mut egui::Ui, last: f64, cursor: f64, keys: &[f64]) -> Option<f64> {
    let (r, hit) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(40.0), 22.0), egui::Sense::click_and_drag());
    let left = r.left() + 8.0;
    let right = (r.right() - 8.0).max(left + 1.0);
    crate::scenario::publish_handle("animation:lane:start", egui::pos2(left, r.center().y));
    crate::scenario::publish_handle("animation:lane:end", egui::pos2(right, r.center().y));
    let at = |step: f64| egui::lerp(left..=right, (step / last).clamp(0.0, 1.0) as f32);
    let y = r.center().y;
    let ink = ui.visuals().widgets.inactive.fg_stroke;
    let accent = solidcraft_theme::Tokens::get().accent;
    ui.painter().line_segment([egui::pos2(left, y), egui::pos2(right, y)], ink);
    for step in keys.iter().copied().filter(|v| v.is_finite() && (0.0..=last).contains(v)) {
        let x = at(step);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![egui::pos2(x, y - 4.0), egui::pos2(x + 4.0, y), egui::pos2(x, y + 4.0), egui::pos2(x - 4.0, y)],
            accent,
            egui::Stroke::NONE,
        ));
    }
    let x = at(cursor);
    ui.painter().line_segment([egui::pos2(x, r.top() + 1.0), egui::pos2(x, r.bottom() - 1.0)], egui::Stroke::new(1.5, accent));
    if (hit.clicked() || hit.dragged() || hit.drag_started())
        && let Some(p) = hit.interact_pointer_pos()
    {
        return Some((f64::from(((p.x - left) / (right - left)).clamp(0.0, 1.0)) * last).round());
    }
    None
}

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    // The full-domain viewport is painted below the app bar before the
    // ribbon. Start the timeline beneath the measured ribbon, not under it.
    let domain = ui.available_rect_before_wrap();
    let top = app
        .shell
        .cards
        .iter()
        .filter(|card| {
            card.left() < domain.right() && card.right() > domain.left() && card.top() <= domain.top() + 16.0 && card.bottom() > domain.top()
        })
        .map(|card| card.bottom())
        .fold(domain.top(), f32::max);
    if top > domain.top() {
        ui.add_space((top - domain.top() + 8.0).min(domain.height() / 2.0));
    }
    let sources = &app.session.doc.assembly;
    let clips: Vec<_> = sources
        .studies
        .iter()
        .map(|s| (Clip::Study(s.id), s.name.clone()))
        .chain(sources.exploded.iter().map(|v| (Clip::Exploded(v.id), v.name.clone())))
        .collect();
    let owner = (app.session.uid, app.docs.views.active().id);
    let id = ui.scope_id().with(("native_animation", owner));
    let mut state = std::mem::take(&mut app.animation_workspace_state);
    if state.owner != Some(owner) {
        // Keep only an in-flight reply to drain the worker. Never show its pose in a different view.
        state = State { owner: Some(owner), pending: state.pending.take(), ..State::default() };
    }
    let prior = state.selected;
    let was_back = state.back;
    state.selected = choose(&clips, prior);
    let idle = crate::workspace::switcher_available(app) && app.dialog.is_none() && app.tool.is_none();
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr!(app, "tab_strip.workspace_animation"));
        let selected_text =
            state.selected.and_then(|id| clips.iter().find(|(clip, _)| *clip == id)).map_or("No saved clip", |(_, name)| name.as_str());
        ui.add_enabled_ui(idle && !clips.is_empty(), |ui| {
            let menu = egui::ComboBox::from_id_salt(id).selected_text(selected_text).show_ui(ui, |ui| {
                for (clip, name) in &clips {
                    let group = match clip {
                        Clip::Study(_) => "Study",
                        Clip::Exploded(_) => "Exploded view",
                    };
                    let item = ui.selectable_value(&mut state.selected, Some(*clip), format!("{group} · {name}"));
                    crate::scenario::publish_handle(&format!("animation:clip:{name}"), item.rect.center());
                }
            });
            crate::scenario::publish_handle("animation:clips", menu.response.rect.center());
        });
        if crate::ui_kit::compact_icon_label_button(ui, "Edit joint keys", "motion_link", idle).clicked() {
            open_timeline(app, state.selected, if state.selected == prior { state.cursor.round() } else { 0.0 });
        }
        if crate::ui_kit::compact_icon_label_button(ui, "Exploded view", "explode", idle).clicked() {
            app.start("explode.create");
        }
        if matches!(state.selected, Some(Clip::Exploded(_))) {
            crate::ui_kit::checkbox(ui, "Come back together", &mut state.back);
        }
        if button(ui, "Export viewport animation…", Button::Enabled(idle && state.selected.is_some())).clicked()
            && let Some((clip, name)) = state.selected.and_then(|id| clips.iter().find(|(clip, _)| *clip == id))
        {
            crate::dialogs_motion::export_saved_animation(app, clip.selector(state.back), name);
        }
    });
    if prior != state.selected || was_back != state.back {
        state.cursor = 0.0;
        state.playing = false;
        state.shown = None;
        state.failed = None;
    }
    let steps = match state.selected {
        Some(Clip::Study(id)) => app.session.doc.assembly.studies.iter().find(|s| s.id == id).map_or(1, |s| s.steps).max(1),
        Some(Clip::Exploded(_)) if state.back => 80,
        Some(Clip::Exploded(_)) => 40,
        None => 1,
    };
    let last = f64::from(steps);
    state.cursor = state.cursor.min(last);
    ui.horizontal_wrapped(|ui| {
        let interactive = idle && state.selected.is_some();
        if button(ui, "Start", Button::Enabled(interactive)).clicked() {
            state.cursor = 0.0;
            state.playing = false;
        }
        if button(ui, "Previous", Button::Enabled(interactive)).clicked() {
            state.cursor = (state.cursor.round() - 1.0).max(0.0);
            state.playing = false;
        }
        let icon = if state.playing { "timeline_stop" } else { "timeline_play" };
        let label = if state.playing { "Pause" } else { "Play" };
        if crate::ui_kit::compact_icon_label_button(ui, label, icon, interactive).clicked() {
            if !state.playing && state.cursor >= last {
                state.cursor = 0.0;
            }
            state.playing = !state.playing;
        }
        if button(ui, "Next", Button::Enabled(interactive)).clicked() {
            state.cursor = (state.cursor.round() + 1.0).min(last);
            state.playing = false;
        }
        if button(ui, "End", Button::Enabled(interactive)).clicked() {
            state.cursor = last;
            state.playing = false;
        }
        ui.add_enabled_ui(interactive, |ui| {
            crate::ui_kit::checkbox(ui, "Loop", &mut state.looping);
            let mut cursor = state.cursor.round();
            if ui.add(egui::Slider::new(&mut cursor, 0.0..=last).integer().show_value(false).text("Timeline")).changed() {
                state.cursor = cursor;
                state.playing = false;
            }
        });
        ui.label(format!("{:.2} / {:.2} s", state.cursor / FPS, last / FPS));
    });
    let keys: Vec<f64> = match state.selected {
        Some(Clip::Study(id)) => app
            .session
            .doc
            .assembly
            .studies
            .iter()
            .find(|s| s.id == id)
            .into_iter()
            .flat_map(|s| &s.keys)
            .flat_map(|track| track.points.iter().map(|(step, _)| *step))
            .take(4096)
            .collect(),
        Some(Clip::Exploded(_)) if state.back => vec![0.0, 40.0, 80.0],
        Some(Clip::Exploded(_)) => vec![0.0, 40.0],
        None => Vec::new(),
    };
    if state.selected.is_some() {
        let scrub = ui.add_enabled_ui(idle, |ui| key_lane(ui, last, state.cursor, &keys)).inner;
        if let Some(at) = scrub {
            state.cursor = at;
            state.playing = false;
        }
    }
    let target = state.selected.filter(|_| idle && app.dialog.is_none()).map(|clip| {
        let (index, last) = frame_at(state.cursor, steps);
        PoseKey { owner, revision: app.session.revision, clip, back: state.back, index, last }
    });
    if let Some((key, receiver)) = state.pending.take() {
        match receiver.try_recv() {
            Ok(Ok(pose)) if Some(key) == target => state.shown = Some((key, pose)),
            Ok(Err(error)) if Some(key) == target => {
                state.failed = Some(key);
                state.playing = false;
                app.set_status(error, true);
            }
            Err(mpsc::TryRecvError::Empty) => state.pending = Some((key, receiver)),
            Err(mpsc::TryRecvError::Disconnected) if Some(key) == target => {
                state.failed = Some(key);
                state.playing = false;
                app.set_status("The native animation preview stopped.", true);
            }
            _ => {}
        }
    }
    if let Some(key) = target
        && state.pending.is_none()
        && state.shown.as_ref().map(|(shown, _)| *shown) != Some(key)
        && state.failed != Some(key)
    {
        state.pending = Some((key, queue_pose(app, key, ui.ctx().clone())));
    }
    if state.playing && state.pending.is_none() && target.is_some() {
        let elapsed = ui.input(|input| f64::from(input.stable_dt)).clamp(0.0, 0.1);
        (state.cursor, state.playing) = crate::dialogs_motion::advance(state.cursor, elapsed * FPS, steps, state.looping);
        ui.ctx().request_repaint_after(Duration::from_millis(16));
    }
    if state.pending.is_some() {
        ui.small("Evaluating native pose…");
        ui.ctx().request_repaint_after(Duration::from_millis(32));
    } else {
        ui.small("Viewport GIF / APNG only. Penumbra frame export and camera / light tracks are not wired here yet.");
    }
    // A read-only scratch pose is visible only while drawing this animation canvas.
    // Leaving the view or entering a native tool exposes the real CAD session again.
    app.animation_preview = state.shown.as_ref().and_then(|(key, pose)| {
        let t = target?;
        (key.owner == t.owner && key.revision == t.revision && key.clip == t.clip && key.back == t.back)
            .then(|| Pose { doc: pose.doc.clone(), world: pose.world.clone() })
    });
    let rect = ui.available_rect_before_wrap();
    let mut viewport = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    crate::viewport::show(app, &mut viewport);
    app.animation_preview = None;
    app.animation_workspace_state = state;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_stable_across_reorder_and_revalidates_deleted_clip() {
        let study = Clip::Study(31);
        let exploded = Clip::Exploded(31);
        let clips = [(exploded, "same name".into()), (study, "same name".into())];
        assert_eq!(choose(&clips, Some(study)), Some(study));
        assert_eq!(choose(&clips[..1], Some(study)), Some(exploded));
        assert_eq!(choose(&[], Some(study)), None);
    }
    #[test]
    fn bounded_interactive_frames_preserve_time_endpoints() {
        assert_eq!(frame_at(0.0, 1440), (0, 120));
        assert_eq!(frame_at(720.0, 1440), (60, 120));
        assert_eq!(frame_at(1440.0, 1440), (120, 120));
        assert_eq!(frame_at(40.0, 80), (40, 80));
    }

    #[test]
    fn saved_motion_selectors_do_not_confuse_studies_with_explosion() {
        assert_eq!(Clip::Study(3).selector(true), json!({"study":3}));
        assert_eq!(Clip::Exploded(3).selector(true), json!({"view":3,"back":true}));
    }
}

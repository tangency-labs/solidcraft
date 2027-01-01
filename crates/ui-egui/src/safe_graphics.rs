//! Safe graphics mode (`SolveApp::safe_graphics`): the desktop host starts on the plain path after a
//! launch that failed to come up or lost its graphics device, or when Preferences › Graphics ›
//! Start in safe graphics mode asked for it (the host's `startup::SafeGraphics` keeps the record in
//! `graphics.json`'s `safe_graphics`). Here: the optional drawing it keeps off whatever the saved
//! settings say (they are kept for full graphics), the one line over the view that says so with a
//! Try full graphics button, and the Preferences row.

use serde_json::json;

use crate::SolveApp;

/// The record's key in `graphics.json`, shared with the desktop host.
const KEY: &str = "safe_graphics";

/// The desktop host's kept result of its graphics start-up test, beside `graphics.json`
/// (`gpu_probe` in the app). Try again removes it, so the next start tests again.
pub const PROBE_RECORD: &str = "gpu-probe.json";

/// Ambient occlusion is drawn: on in the settings and not in safe graphics mode.
pub(crate) fn ambient_occlusion(app: &SolveApp) -> bool {
    app.preferences.ambient_occlusion && !app.safe_graphics
}

/// Dark parts shading (the sky fill) is drawn: on in the settings and not in safe graphics mode.
pub(crate) fn dark_parts_shading(app: &SolveApp) -> bool {
    app.preferences.dark_parts_shading && !app.safe_graphics
}

/// The studio material finish is drawn: on in the settings and not in safe graphics mode.
pub(crate) fn material_finish(app: &SolveApp) -> bool {
    app.preferences.viewport_material_finish && !app.safe_graphics
}

/// Blur behind panels gets the device ([`SolveApp::adopt_wgpu`]): not in safe graphics mode.
pub(crate) fn blur(app: &SolveApp) -> bool {
    !app.safe_graphics
}

/// The GPU path tracer's setup is offered to Render ([`SolveApp::adopt_wgpu`]): not in safe
/// graphics mode, where Render draws with its other image methods.
pub(crate) fn path_tracer(app: &SolveApp) -> bool {
    !app.safe_graphics
}

/// How long the text cursor keeps blinking on the software renderer after the last input, in
/// seconds ([`steady_cursor`]).
pub(crate) const CURSOR_BLINK_SECONDS: f64 = 10.0;

/// On the software renderer the text cursor blinks while there is input, and stays lit once
/// nothing has come in for [`CURSOR_BLINK_SECONDS`] (#27502). A blinking cursor in a focused field
/// asks for a frame every half second, and on WARP one frame of the window costs seconds of CPU on
/// every core, so an idle window kept the machine busy for as long as it was left. On a GPU the
/// cursor blinks as before. Checked each frame, as a lost device can move the session onto the
/// software renderer, and a theme change sets the style afresh.
pub(crate) fn steady_cursor(app: &SolveApp, ctx: &egui::Context) {
    let id = egui::Id::unique("safe_graphics::last_input");
    let (now, input) = ctx.input(|i| (i.time, !i.events.is_empty()));
    let last = if input {
        ctx.data_mut(|d| d.insert_temp(id, now));
        now
    } else {
        ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(id, || now))
    };
    let blink = !app.graphics.software || now - last < CURSOR_BLINK_SECONDS;
    if ctx.global_style().visuals.text_cursor.blink != blink {
        ctx.global_style_mut(|style| style.visuals.text_cursor.blink = blink);
    }
}

/// What the line over the view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// The graphics driver failed the start-up test, so this launch draws on the software
    /// renderer, with Try again.
    ProbeFailed,
    /// "Started in safe graphics mode" with Try full graphics.
    Started,
    /// Try full graphics was clicked: the next start uses full graphics; Restart now.
    FullNext,
}

/// The line due this frame, if any.
pub(crate) fn line(app: &SolveApp) -> Option<Line> {
    if app.graphics_probe_failed && !app.safe_graphics_dismissed {
        return Some(Line::ProbeFailed);
    }
    if !app.safe_graphics || app.safe_graphics_dismissed {
        return None;
    }
    Some(if app.safe_graphics_full_next { Line::FullNext } else { Line::Started })
}

/// The line's text and its one button (none when the host cannot restart).
pub(crate) fn line_keys(app: &SolveApp, line: Line) -> (&'static str, Option<&'static str>) {
    match line {
        Line::ProbeFailed => ("graphics.probe_failed", app.services.graphics_restart.is_some().then_some("graphics.probe_try_again")),
        Line::Started => ("graphics.safe_mode_started", Some("graphics.safe_mode_try_full")),
        Line::FullNext => ("graphics.safe_mode_full_next", app.services.graphics_restart.is_some().then_some("graphics.safe_mode_restart")),
    }
}

#[cfg(test)]
pub(crate) fn line_text(app: &SolveApp, line: Line) -> (&'static str, Option<&'static str>) {
    let (text, button) = line_keys(app, line);
    (solidcraft_ui_text::tr_by_id(text), button.map(solidcraft_ui_text::tr_by_id))
}

/// The line's button was clicked.
pub(crate) fn act(app: &mut SolveApp, line: Line) {
    match line {
        Line::ProbeFailed => {
            if let Err(error) = test_graphics_again(app).and_then(|()| crate::prefs::request_graphics_restart(app)) {
                app.set_status(error, true);
            }
        }
        Line::Started => match try_full_graphics(app) {
            Ok(()) => app.safe_graphics_full_next = true,
            Err(error) => app.set_status(error, true),
        },
        Line::FullNext => {
            if let Err(error) = crate::prefs::request_graphics_restart(app) {
                app.set_status(error, true);
            }
        }
    }
}

/// Try full graphics: the next start uses full graphics, whatever kept this one safe. The
/// failures before stay counted until a full launch proves itself, so one more failed full
/// launch makes safe graphics stick again.
pub fn try_full_graphics(app: &mut SolveApp) -> Result<(), String> {
    edit(app, |record| {
        record.insert("sticky".into(), json!(false));
        record.insert("next".into(), json!(false));
    })?;
    app.safe_graphics_next = false;
    Ok(())
}

/// Try again after a failed start-up test: forget its kept result, so the next start tests the
/// graphics driver again.
pub fn test_graphics_again(app: &SolveApp) -> Result<(), String> {
    let path = app.services.graphics_path.as_deref().ok_or_else(|| tr!(app, "prefs.graphics_api_unavailable").to_string())?;
    match std::fs::remove_file(std::path::Path::new(path).with_file_name(PROBE_RECORD)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

/// Preferences › Graphics › Start in safe graphics mode: the next launch only.
pub fn set_next_launch(app: &mut SolveApp, on: bool) -> Result<(), String> {
    edit(app, |record| {
        record.insert("next".into(), json!(on));
    })?;
    app.safe_graphics_next = on;
    Ok(())
}

/// Change the record in `graphics.json`, keeping every other setting and field as they were.
fn edit(app: &SolveApp, change: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) -> Result<(), String> {
    let path = app.services.graphics_path.as_deref().ok_or_else(|| tr!(app, "prefs.graphics_api_unavailable").to_string())?;
    let path = std::path::Path::new(path);
    let mut graphics = crate::prefs::read_graphics_settings(path)?;
    let Some(object) = graphics.as_object_mut() else { return Err("graphics settings must be a JSON object".into()) };
    let mut record = object.get(KEY).and_then(serde_json::Value::as_object).cloned().unwrap_or_default();
    change(&mut record);
    object.insert(KEY.into(), serde_json::Value::Object(record));
    solidcraft_engine::io::safe_write::write_atomic(path, graphics.to_string().as_bytes(), false).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// An idle window with a text field in focus (#27502): the open command search, left alone.
    /// On a GPU its cursor blinks, a frame every half second, for as long as it is left. On the
    /// software renderer, where a frame of the window cost seconds of CPU on every core, it blinks
    /// for `CURSOR_BLINK_SECONDS` after the last input, then stays lit and the window rests; a key
    /// starts the blinking again.
    #[test]
    fn an_idle_text_field_stops_blinking_on_the_software_renderer() {
        let mut drawn = Vec::new();
        for software in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.graphics.software = software;
            h.call("ui.palette", json!({}));
            h.frames(2);
            assert!(h.app.ui.palette_open, "the search is open");
            let blinking = h.frames_at_rest(super::CURSOR_BLINK_SECONDS - 2.0, 0.0);
            h.frames_at_rest(5.0, 0.0);
            let rest = h.frames_at_rest(10.0, 0.0);
            assert_eq!(h.ctx.global_style().visuals.text_cursor.blink, !software);
            h.step(&json!({"text": "a"})).unwrap();
            assert!(h.ctx.global_style().visuals.text_cursor.blink, "a key starts the blinking again");
            let again = h.frames_at_rest(5.0, 0.0);
            drawn.push((blinking, rest, again));
        }
        assert_eq!(drawn.len(), 2);
        let ((gpu_blink, gpu_rest, _), (sw_blink, sw_rest, sw_again)) = (drawn[0], drawn[1]);
        assert!(gpu_blink >= 14 && gpu_rest >= 18, "the cursor blinks on a GPU: {drawn:?}");
        assert!(sw_blink >= 14, "it blinks on the software renderer while there is input: {drawn:?}");
        assert!(sw_rest <= 4, "then the window rests: {drawn:?} frames");
        assert!(sw_again >= 8, "a key starts it again: {drawn:?}");
    }
}

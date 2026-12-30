//! SolidCraft in the browser.
//!
//! Runs the same [`solidcraft_ui_egui::SolveApp`] as the desktop app through eframe's web runner
//! (wgpu: WebGPU where available, WebGL2 otherwise). Build with `trunk build --release` from this
//! directory (output in `dist/web`). URL flags: `?webgl` forces WebGL2 (remembered until
//! `?webgpu`), `?sample` opens the sample part, `?embed=editor` runs it as an editing embed in a
//! host page (no application bar or start page; nothing kept in the browser; #8517).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod ahead_worker;
#[cfg(target_arch = "wasm32")]
mod api;
#[cfg(any(target_arch = "wasm32", test))]
mod channel;
#[cfg(target_arch = "wasm32")]
mod compute_worker;
#[cfg(any(target_arch = "wasm32", test))]
mod disk;
#[cfg(target_arch = "wasm32")]
mod easyprint;
#[cfg(target_arch = "wasm32")]
mod files;
#[cfg(target_arch = "wasm32")]
mod form_check_worker;
#[cfg(target_arch = "wasm32")]
mod install;
#[cfg(any(target_arch = "wasm32", test))]
mod keep;
#[cfg(target_arch = "wasm32")]
mod linked;
#[cfg(target_arch = "wasm32")]
mod mesh_loader;
#[cfg(any(target_arch = "wasm32", test))]
mod mouse_buttons;
#[cfg(any(target_arch = "wasm32", test))]
mod pen_detection;
#[cfg(any(target_arch = "wasm32", test))]
mod pointer_stream;
#[cfg(any(target_arch = "wasm32", test))]
mod server;
#[cfg(any(target_arch = "wasm32", test))]
mod space_mouse;
#[cfg(target_arch = "wasm32")]
mod tickets;
#[cfg(any(target_arch = "wasm32", test))]
mod unnamed_keys;
#[cfg(all(target_arch = "wasm32", feature = "usage-stats"))]
mod usage;
#[cfg(target_arch = "wasm32")]
mod wheel_samples;

/// The folder the page serves its fonts from: index.html copies each there, and a drawing's text
/// fetches its fonts from it (#4890).
#[cfg(any(target_arch = "wasm32", test))]
const FONTS: &str = "fonts";

/// The browser switches tabs with Ctrl+Tab and Ctrl+Shift+Tab, so the page leaves those keys to
/// it (#5227); plain Tab and Shift+Tab still move between the app's fields. (Ctrl+PageUp and
/// Ctrl+PageDown already reach the browser.)
#[cfg(any(target_arch = "wasm32", test))]
fn browser_switches_tabs(key: &str, ctrl: bool) -> bool {
    ctrl && key == "Tab"
}

/// The keys the browser owns in its own window: its tab-switching keys
/// ([browser_switches_tabs]) and F11, which toggles the browser's fullscreen. The page leaves
/// them to the browser. Taken as well, one F11 press both went fullscreen and entered Clean
/// Window, and the next press only left fullscreen, so the app stayed in Clean Window in a normal
/// window (#26128). The desktop app keeps F11 for Clean Window; in the browser that is the View
/// layout menu's item, and Escape still leaves it.
#[cfg(any(target_arch = "wasm32", test))]
fn browser_owns_key(key: &str, ctrl: bool) -> bool {
    browser_switches_tabs(key, ctrl) || key == "F11"
}

/// An input event that only moves the pointer: it changes no setting (`store_prefs`).
#[cfg(any(target_arch = "wasm32", test))]
fn pointer_motion_only(event: &egui::Event) -> bool {
    matches!(event, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_) | egui::Event::PointerGone)
}

#[cfg(any(target_arch = "wasm32", test))]
fn query_flag(query: &str, name: &str) -> bool {
    url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes()).any(|(key, _)| key == name)
}

/// Launch options use exact query keys; URL values are decoded only once.
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Default, Debug)]
struct Launch {
    open: Option<String>,
    embed: bool,
    /// `?embed=editor` (#8517): an editing embed in a host page that keeps the files itself.
    editor: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
impl Launch {
    fn parse(query: &str) -> Self {
        let mut launch = Self::default();
        let mut embed = false;
        for (key, value) in url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes()) {
            match key.as_ref() {
                "open" if launch.open.is_none() => launch.open = Some(value.into_owned()),
                "embed" if value == "editor" => launch.editor = true,
                "embed" => embed = true,
                _ => {}
            }
        }
        launch.embed = embed && launch.open.is_some() && !launch.editor;
        launch
    }

    /// The browser's own storage (designs, autosave, recovery, preferences) is used: not when
    /// embedded, where the host keeps what is kept.
    fn persists(&self) -> bool {
        !self.embed && !self.editor
    }

    fn full_app_url(&self, mut url: url::Url) -> String {
        url.set_query(None);
        url.set_fragment(None);
        if let Some(open) = &self.open {
            url.query_pairs_mut().append_pair("open", open);
        }
        url.to_string()
    }
}

#[cfg(any(target_arch = "wasm32", test))]
fn linked_open_error(reply: &serde_json::Value, path: &str) -> Option<String> {
    let error = reply["error"].as_str().unwrap_or("the file could not be opened");
    if reply["ok"].as_bool() == Some(true) || error.contains("cancelled") {
        return None;
    }
    let message = if solidcraft_engine::io::is_design_ext(path.rsplit('.').next().unwrap_or_default()) {
        "the downloaded file is not a valid SolidCraft design"
    } else {
        error
    };
    Some(format!("Could not open design link: {message}"))
}

/// Choose the display name and loader extension from the URL path, never its query. The extension
/// is the one Open goes by, so `part.step.gz` keeps both its endings.
#[cfg(any(target_arch = "wasm32", test))]
fn linked_file(url: &url::Url) -> (String, String) {
    let filename = url.path_segments().and_then(|mut segments| segments.next_back()).filter(|name| !name.is_empty()).unwrap_or("Design");
    let decoded = percent_encoding::percent_decode_str(filename).decode_utf8_lossy();
    let known = solidcraft_engine::io::cad_extension(&decoded)
        .filter(|ext| solidcraft_engine::io::is_design_ext(ext) || solidcraft_engine::io::formats::open_extensions(true).contains(&ext.as_str()));
    // A name that goes on after its extension (`part.prt.3`) is not split.
    let split = known.and_then(|ext| {
        let (stem, ending) = decoded.split_at_checked(decoded.len().checked_sub(ext.len() + 1)?)?;
        (!stem.is_empty() && ending.strip_prefix('.')?.eq_ignore_ascii_case(&ext)).then_some((stem, ext))
    });
    let (stem, extension) = split.unwrap_or_else(|| (decoded.as_ref(), solidcraft_engine::io::DESIGN_EXT.to_owned()));
    (stem.chars().take(255).collect(), extension)
}

#[cfg(any(target_arch = "wasm32", test))]
fn design_url(value: &str, page_origin: &str) -> Result<url::Url, String> {
    if value.len() > 16_384 {
        return Err("Design URL is too long".into());
    }
    let decoded = percent_encoding::percent_decode_str(value).decode_utf8().map_err(|_| "Invalid design URL encoding")?;
    if decoded.chars().any(|ch| ch.is_control() || ch == '\\') {
        return Err("Design links must not contain backslashes or control characters".into());
    }
    // Check before URL parsing normalizes away dot segments. Decode escaped slashes too.
    let path = value.split(['?', '#']).next().unwrap_or_default();
    let path = percent_encoding::percent_decode_str(path).collect::<Vec<_>>();
    if path.split(|byte| *byte == b'/').any(|segment| segment == b"..") {
        return Err("Design links must not contain parent path segments".into());
    }
    let page = url::Url::parse(page_origin).map_err(|_| "Invalid page origin")?;
    let url = if value.starts_with('/') && !value.starts_with("//") {
        page.join(value).map_err(|_| "Invalid design path")?
    } else {
        url::Url::parse(value).map_err(|_| "Invalid design URL")?
    };
    if (url.scheme() != "https" && url.origin() != page.origin())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("Design links must use HTTPS or the page's own origin without credentials".into());
    }
    Ok(url)
}

#[cfg(any(target_arch = "wasm32", test))]
fn check_download_size(current: usize, incoming: u64) -> Result<(), String> {
    let cap = solidcraft_engine::io::MAX_DESIGN_BYTES as u64;
    if current as u64 > cap || incoming > cap.saturating_sub(current as u64) {
        return Err(format!("Design exceeds the {} MB size limit", cap / (1024 * 1024)));
    }
    Ok(())
}

/// Ctrl+W (⌘W, without Shift or Alt) while a design is shown closes it in the app, so the
/// browser must not close the tab (#5366). On the start page the browser closes the tab.
#[cfg(any(target_arch = "wasm32", test))]
fn closes_design(key: &str, command: bool, shift: bool, alt: bool, design_shown: bool) -> bool {
    design_shown && command && !shift && !alt && key.eq_ignore_ascii_case("w")
}

/// The Leave journal keeps the most recent intents in a fixed number of slots.
#[cfg(any(target_arch = "wasm32", test))]
const RECOVERY_LEAVE_SLOTS: usize = 64;

/// Page ids come from `keep::page_id`; browser storage is untrusted.
#[cfg(any(target_arch = "wasm32", test))]
fn valid_recovery_owner(owner: &str) -> bool {
    !owner.is_empty() && owner.len() <= 64 && owner.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(any(target_arch = "wasm32", test))]
fn recovery_owner(meta: &serde_json::Value) -> Option<&str> {
    meta.get("recovery_owner").and_then(serde_json::Value::as_str).filter(|owner| valid_recovery_owner(owner))
}

/// Exact payload identity keeps a new payload with older metadata recoverable after a partial
/// write. This is browser metadata, not a change to the design container.
#[cfg(any(target_arch = "wasm32", test))]
fn recovery_digest(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}

/// Whether this browser explicitly opted out of offering the single autosave after departure.
#[cfg(any(target_arch = "wasm32", test))]
fn suppress_recovery_after_leave(prefs: &solidcraft_ui_egui::prefs::Prefs) -> bool {
    !prefs.recover_after_browser_leave && !prefs.keep_unsaved_in_browser
}

/// Seconds until the autosave may be written (`remove` false) or taken away, `now` in seconds.
/// Writes keep their interval, whatever was taken away meanwhile. A saved design's leftover goes
/// at once: a page closed soon after Save must not offer to recover it. Only a removal that failed
/// waits, from when it was tried.
#[cfg(any(target_arch = "wasm32", test))]
fn autosave_wait(every: f64, now: f64, written_at: f64, removal_failed_at: Option<f64>, remove: bool) -> f64 {
    let last = if remove { removal_failed_at } else { Some(written_at) };
    last.map_or(0.0, |at| every - (now - at))
}

/// Whether the autosave this `meta` describes was written by a page other than `page`: tabs share
/// the one archive, and a design saved in one tab leaves another tab's unsaved work there.
/// Metadata that names no page is nobody else's.
#[cfg(any(target_arch = "wasm32", test))]
fn autosave_of_another_page(meta: &[u8], page: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(meta).is_ok_and(|meta| recovery_owner(&meta).is_some_and(|owner| owner != page))
}

/// Suppress only coherent recovery from the page that left. No files are deleted: another tab
/// may write the shared recovery while this page is starting. Reload exempts only its own prior
/// page, identified by this tab's session storage, rather than every abandoned recovery.
#[cfg(any(target_arch = "wasm32", test))]
fn autosave_given_up(meta: &serde_json::Value, bytes: &[u8], left: Option<&str>, reload_owner: Option<&str>, suppress: bool) -> bool {
    let Some(owner) = recovery_owner(meta) else { return false };
    suppress
        && left == Some(owner)
        && reload_owner != Some(owner)
        && meta.get("recovery_sha256").and_then(serde_json::Value::as_str) == Some(recovery_digest(bytes).as_str())
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
struct LeaveMarker {
    owner: String,
    order: u64,
}

#[cfg(any(target_arch = "wasm32", test))]
impl LeaveMarker {
    fn parse(text: &str) -> Option<Self> {
        if text.len() > 256 {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let owner = value.get("owner")?.as_str().filter(|owner| valid_recovery_owner(owner))?;
        Some(Self { owner: owner.to_string(), order: value.get("order")?.as_u64()? })
    }
}

/// Reuse this page's record, an empty slot, or the oldest observed record. Losing an old intent
/// can cause an extra prompt, but must never hide recovery belonging to a different page.
#[cfg(any(target_arch = "wasm32", test))]
fn next_leave_marker(markers: &[Option<LeaveMarker>], owner: &str) -> Option<(usize, LeaveMarker)> {
    if !valid_recovery_owner(owner) {
        return None;
    }
    let slots = markers.iter().take(RECOVERY_LEAVE_SLOTS);
    let slot = slots.clone().position(|m| m.as_ref().is_some_and(|m| m.owner == owner)).or_else(|| slots.clone().position(Option::is_none)).or_else(
        || slots.clone().enumerate().filter_map(|(i, m)| m.as_ref().map(|m| (i, m.order))).min_by_key(|(_, order)| *order).map(|(i, _)| i),
    )?;
    let order = slots.flatten().map(|m| m.order).max().unwrap_or(0).saturating_add(1);
    Some((slot, LeaveMarker { owner: owner.to_string(), order }))
}

/// The settings a tab last wrote to the browser's storage, or loaded from another tab (#8644).
/// Every open tab of the app shares that storage, and eframe saves each tab's whole copy every
/// 30 s and when the page loses focus, so a tab still holding old settings put them back over a
/// change made in another. A change is now written in the frame it is made, and the other tabs
/// load it ([`settings_written`]).
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Default, Debug)]
struct PrefsWriter {
    written: Option<String>,
    /// The next frame saves too, whatever its input: the frame after one with input, or after a
    /// save that changed the settings. Some settings are recorded a frame after the input that
    /// changed them (recent colours are shared at the start of the next frame), and that frame
    /// may have only pointer motion.
    trailing: bool,
    /// A previous write failed: retry even if `written` already equals the desired JSON, without
    /// discarding the confirmed merge baseline in `written` (#33554).
    force_retry: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
impl PrefsWriter {
    /// Whether `prefs` differs from the last confirmed stored settings or a retry is owed.
    fn should_write(&self, prefs: &str) -> bool {
        self.force_retry || self.written.as_deref() != Some(prefs)
    }

    /// `prefs` if they are not the settings written or loaded last (they count as written from
    /// now on).
    #[cfg(test)]
    fn take(&mut self, prefs: String) -> Option<String> {
        if !self.should_write(&prefs) {
            return None;
        }
        self.written = Some(prefs.clone());
        self.trailing = true;
        self.force_retry = false;
        Some(prefs)
    }

    /// Whether this frame compares the settings with those written (`store_prefs`): a frame with
    /// input does, and so does the one after it or after a changed save ([`Self::trailing`]). A
    /// frame with nothing but pointer motion otherwise doesn't: writing the settings out to
    /// compare them took about a tenth of every frame while the pointer moved over the window.
    fn due(&mut self, motion_only: bool) -> bool {
        let trailing = std::mem::take(&mut self.trailing);
        if motion_only {
            return trailing;
        }
        self.trailing = true;
        true
    }

    /// The settings changed without input: the next frame saves.
    fn changed(&mut self) {
        self.trailing = true;
    }

    /// The browser's storage refused the settings: write them again at the next chance while
    /// preserving the last confirmed merge baseline in `written` (#33554).
    fn refused(&mut self) {
        self.trailing = true;
        self.force_retry = true;
    }

    /// The settings confirmed in storage after a write or load from another tab.
    fn loaded(&mut self, prefs: String) {
        self.written = Some(prefs);
        self.trailing = true;
        self.force_retry = false;
    }

    /// Update the baseline after a merge save. When the merged settings were not reloaded (for
    /// example because Preferences is open), keep `ours` as the baseline so the next frame does
    /// not treat entries from another tab as deleted here (#33554).
    fn record_after_merge(&mut self, ours: String, merged: String, wrote: bool, reloaded: bool) {
        self.written = Some(if reloaded { merged } else { ours });
        self.trailing = wrote;
        self.force_retry = false;
    }
}

/// The settings another tab wrote, from a `storage` event (the browser sends one to every other
/// tab of the page when one tab writes). Other keys, and settings taken away (clearing the site's
/// data), leave this tab's settings as they are.
#[cfg(any(target_arch = "wasm32", test))]
fn settings_written(own_key: &str, key: Option<&str>, value: Option<String>) -> Option<String> {
    // Tabs of another channel write to the same storage, under their own key.
    value.filter(|_| key == Some(own_key))
}

/// The settings key of `channel` (see [`channel`]).
#[cfg(target_arch = "wasm32")]
fn prefs_key() -> String {
    channel::key(solidcraft_ui_egui::prefs::STORAGE_KEY)
}

/// Where the browser keeps each design's views for "Reopen a design's views next time it opens"
/// (#23271): the desktop app keeps them in a file in the user's data folder, which a browser has
/// not.
#[cfg(target_arch = "wasm32")]
const VIEW_MEMORY_KEY: &str = "solidcraft.view-memory";

/// The remembered views' key of `channel` (see [`channel`]).
#[cfg(target_arch = "wasm32")]
fn view_memory_key() -> String {
    channel::key(VIEW_MEMORY_KEY)
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::rc::Rc;

    use solidcraft_engine::Session;
    use solidcraft_engine::io::vfs;
    use solidcraft_ui_egui::ui_kit::BackingTooltipExt as _;
    use solidcraft_ui_egui::{Services, SolveApp, ui_kit};
    use wasm_bindgen::JsCast as _;

    use crate::api::Api;
    use crate::disk::{self, SaveTarget};
    use crate::files::{self, Files, Intent};
    use crate::keep;
    use crate::space_mouse::SpaceMouse;

    const CANVAS_ID: &str = "solidcraft_canvas";
    const LOADING_ID: &str = "solidcraft_loading";
    /// The viewport scene's depth buffer, a 32-bit float one (no stencil): WebGPU and WebGL2 both
    /// have it, and the viewport draws it with reversed depth, whose precision follows the
    /// distance from the eye (#1434). egui's own pass has none: the scene is drawn offscreen.
    const DEPTH_BITS: u8 = 32;

    /// The tone (`dark` or `light`) the loading screen in index.html opens with: the app's last.
    const LOADING_TONE_KEY: &str = "solidcraft.loading-tone";
    /// The fade from the loading screen into the app.
    const LOADING_FADE_MS: i32 = 300;

    /// The latest the loading screen goes after the app has started, when no animation frame comes
    /// first: a tab in the background gets none until it is shown, and its timers still run.
    const LOADING_HIDDEN_MS: i32 = 250;

    /// Take the loading screen (index.html: the logo and the download's numbers) away on the next
    /// animation frame, after the app's first frame has painted under it, or after
    /// `LOADING_HIDDEN_MS` in a tab that draws no frames: fade it, then remove it.
    fn dismiss_loading(el: web_sys::Element) {
        let Some(window) = web_sys::window() else {
            el.remove();
            return;
        };
        let on_frame = {
            let el = el.clone();
            wasm_bindgen::closure::Closure::once_into_js(move || fade_out_loading(el))
        };
        let on_timer = wasm_bindgen::closure::Closure::once_into_js(move || fade_out_loading(el));
        let _ = window.request_animation_frame(on_frame.unchecked_ref());
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(on_timer.unchecked_ref(), LOADING_HIDDEN_MS);
    }

    /// Fade the loading screen and remove it; the second of [`dismiss_loading`]'s two calls does nothing.
    fn fade_out_loading(el: web_sys::Element) {
        if el.get_attribute("class").as_deref() == Some("done") {
            return;
        }
        let _ = el.set_attribute("class", "done");
        let gone = wasm_bindgen::closure::Closure::once_into_js(move || el.remove());
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(gone.unchecked_ref(), LOADING_FADE_MS);
        }
    }

    /// Seconds between autosaves of unsaved work.
    const AUTOSAVE_S: f64 = 30.0;

    thread_local! {
        /// An open design has unsaved changes: leaving the page asks first.
        static UNSAVED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// A design is shown (not the start page): Ctrl+W closes it, not the browser tab.
        static DESIGN_SHOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// Ctrl+W (⌘W) closes the design shown, as on the desktop; on the start page it is left to
    /// the browser, which closes the tab (#5366). Browsers that keep Ctrl+W to themselves still
    /// close the tab, after asking when a design is unsaved ([`ask_before_unload`]).
    fn keep_ctrl_w_for_the_design(window: &web_sys::Window) {
        let on_key = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(|e: web_sys::KeyboardEvent| {
            let command = e.ctrl_key() || e.meta_key();
            if crate::closes_design(&e.key(), command, e.shift_key(), e.alt_key(), DESIGN_SHOWN.with(std::cell::Cell::get)) {
                e.prevent_default();
            }
        });
        let _ = window.add_event_listener_with_callback_and_bool("keydown", on_key.as_ref().unchecked_ref(), true);
        // The listener lives as long as the page.
        on_key.forget();
    }

    /// The browser's "leave site? changes you made may not be saved" prompt while a design has
    /// unsaved changes (the page can't show its own dialog when it is being closed). With "keep
    /// unsaved work in this browser" on and "still ask" off, there is nothing to ask once every
    /// unsaved design's copy is current (`keep::asks_before_unload`, #10220).
    fn ask_before_unload(window: &web_sys::Window) {
        let on_unload = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::BeforeUnloadEvent)>::new(|e: web_sys::BeforeUnloadEvent| {
            if UNSAVED.with(std::cell::Cell::get) {
                e.prevent_default();
                e.set_return_value("unsaved");
            }
        });
        let _ = window.add_event_listener_with_callback("beforeunload", on_unload.as_ref().unchecked_ref());
        // The listener lives as long as the page.
        on_unload.forget();
    }

    /// Record non-cached departures only when recovery was disabled by the user. Browsers do
    /// not reveal whether their Leave prompt was shown, so this also applies when it was skipped.
    fn give_up_autosave_on_leave(window: &web_sys::Window, files: Rc<Files>) {
        let on_hide = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
            let kept = js_sys::Reflect::get(&e, &"persisted".into()).ok().and_then(|p| p.as_bool()).unwrap_or(false);
            if !kept {
                files::leaving(&files);
            }
        });
        let _ = window.add_event_listener_with_callback("pagehide", on_hide.as_ref().unchecked_ref());
        // The listener lives as long as the page.
        on_hide.forget();
    }

    /// With "keep unsaved work in this browser" on, the page brings every unsaved design's copy up
    /// to date when it is hidden or goes (`pagehide`, `visibilitychange`): the browser may not
    /// wait for that write, so the copies are written shortly after each change as well
    /// (`Shell::keep_tick`, #10220). With "Reopen a design's views next time it opens" on, the
    /// open designs' views are remembered then too: a page closed or reloaded never quits the app,
    /// which is where the desktop app remembers them (#23271).
    fn keep_when_hidden(window: &web_sys::Window, runner: &eframe::WebRunner) {
        let keep_now = {
            let runner = runner.clone();
            move || {
                if let Some(mut shell) = runner.app_mut::<Shell>() {
                    shell.keep_tick(None, true);
                    solidcraft_ui_egui::documents::remember_all_views(&mut shell.app);
                    shell.store_view_memory();
                }
            }
        };
        let on_hide = {
            let keep_now = keep_now.clone();
            wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| keep_now())
        };
        let on_visibility = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
            let hidden = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| js_sys::Reflect::get(&d, &"visibilityState".into()).ok())
                .and_then(|v| v.as_string())
                .is_some_and(|v| v == "hidden");
            if hidden {
                keep_now();
            }
        });
        let _ = window.add_event_listener_with_callback("pagehide", on_hide.as_ref().unchecked_ref());
        if let Some(document) = window.document() {
            let _ = document.add_event_listener_with_callback("visibilitychange", on_visibility.as_ref().unchecked_ref());
        }
        // The listeners live as long as the page.
        on_hide.forget();
        on_visibility.forget();
    }

    /// One open design followed for its kept copy: its revision, when that last changed, and since
    /// when its copy has lacked a change (`None`: current, or being written).
    struct Track {
        revision: files::KeptRevision,
        last_change: f64,
        first_unwritten: Option<f64>,
    }

    type AutosaveRevision = (u64, files::KeptRevision, Option<String>);

    fn autosave_revision(session: &Session) -> AutosaveRevision {
        (session.uid, (session.revision, solidcraft_engine::recovery::form_revision(session)), session.path.clone())
    }

    struct PendingAutosave {
        revision: Option<AutosaveRevision>,
        /// When it was started (seconds).
        started: f64,
        done: std::sync::mpsc::Receiver<bool>,
    }

    /// eframe cancels the browser's action for every Tab it gets, so the browser couldn't switch
    /// tabs while the app has the keyboard. The keys the browser owns ([crate::browser_owns_key])
    /// stop here, on the way down to the canvas, before eframe sees them; the browser then acts on
    /// them as usual.
    fn leave_browser_keys_to_the_browser(window: &web_sys::Window) {
        let on_key = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(|e: web_sys::KeyboardEvent| {
            if crate::browser_owns_key(&e.key(), e.ctrl_key()) {
                e.stop_propagation();
            }
        });
        let _ = window.add_event_listener_with_callback_and_bool("keydown", on_key.as_ref().unchecked_ref(), true);
        // The listener lives as long as the page.
        on_key.forget();
    }

    /// Settings another tab wrote, waiting for this tab's next frame (#8644).
    type PrefsInbox = Rc<std::cell::Cell<Option<String>>>;

    /// Settings another tab of the app writes go to `inbox`, and this tab draws a frame, which
    /// loads them.
    fn hear_settings_from_other_tabs(window: &web_sys::Window, ctx: &egui::Context, inbox: PrefsInbox) {
        let ctx = ctx.clone();
        let on_storage = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::StorageEvent)>::new(move |e: web_sys::StorageEvent| {
            if let Some(prefs) = crate::settings_written(&crate::prefs_key(), e.key().as_deref(), e.new_value()) {
                inbox.set(Some(prefs));
                ctx.request_repaint();
            }
        });
        let _ = window.add_event_listener_with_callback("storage", on_storage.as_ref().unchecked_ref());
        // The listener lives as long as the page.
        on_storage.forget();
    }

    const JAPANESE_FONT_PATH: &str = "./fonts/BIZUDPGothic-Regular.ttf";
    const CHINESE_SC_FONT_PATH: &str = "./fonts/CraftUI-SC.otf";
    const CHINESE_TC_FONT_PATH: &str = "./fonts/CraftUI-TC.otf";
    const KOREAN_FONT_PATH: &str = "./fonts/CraftUI-KR.otf";
    const PERSIAN_FONT_PATH: &str = "./fonts/noto-sans-arabic/NotoSansArabic-Regular.ttf";

    type FontLoadResult = Rc<std::cell::RefCell<Vec<(&'static str, Result<(String, Vec<u8>), String>)>>>;
    /// The fetches of drawing fonts that have finished, for the next frame to hand on.
    type DrawingFontsDone = Rc<std::cell::RefCell<Vec<(solidcraft_engine::sketch::fallback::WebFont, Result<Vec<u8>, String>)>>>;

    enum FormRestoreAfter {
        Kept { id: String, drop: bool },
        Recovery,
    }
    struct FormRestoring {
        opening: Box<files::FormOpening>,
        after: FormRestoreAfter,
    }
    struct Shell {
        app: SolveApp,
        launch: crate::Launch,
        linked: crate::linked::Download,
        meshes: crate::mesh_loader::Loader,
        full_url: Option<String>,
        api: Api,
        form_check_worker: Rc<crate::form_check_worker::FormCheckWorker>,
        ahead_worker: Rc<crate::ahead_worker::AheadWorker>,
        files: Rc<Files>,
        /// When the autosave was last written, or tried (seconds).
        autosaved_at: f64,
        /// When taking the autosave away was tried, if the last try failed (seconds).
        autosave_removal_failed_at: Option<f64>,
        autosaved: Option<AutosaveRevision>,
        /// The write or deletion in flight, which must succeed before tracking changes.
        autosave_pending: Option<PendingAutosave>,
        /// An archive may exist after a partial write, or until an explicit discard completes.
        autosave_exists: bool,
        autosave_discard: bool,
        /// A stored design being renamed: (its name, the new name).
        renaming: Option<(String, String)>,
        /// Renames whose copy is being stored: (old name, new name, the store's reply).
        rename_pending: Vec<(String, String, std::sync::mpsc::Receiver<files::SaveOutcome>)>,
        /// The rename field takes the keyboard when it appears.
        rename_focus: bool,
        /// The start page's recent designs were filled from the stored ones.
        recents_synced: bool,
        /// The recent designs last checked for one file on the computer listed twice.
        recents_checked: Vec<String>,
        /// On-demand interface fonts, including the Arabic-script face for Persian.
        font: solidcraft_ui_egui::ui_kit::type_face::CjkFontLoader,
        font_result: FontLoadResult,
        /// The fetched Japanese font's bytes: kept so a language change can re-order the fallbacks.
        cjk_bytes: Option<Vec<u8>>,
        /// The fetched Chinese font's bytes (Simplified or Traditional for this session).
        chinese_bytes: Option<Vec<u8>>,
        /// Which Chinese face `chinese_bytes` is: `"zh"` or `"zh-TW"`.
        chinese_kind: Option<&'static str>,
        /// The fetched Korean font's bytes: kept so a language change can re-order the fallbacks.
        korean_bytes: Option<Vec<u8>>,
        /// The existing Arabic-script face, fetched when Persian is selected.
        persian_bytes: Option<Vec<u8>>,
        /// The language the fonts were last set up for (a CJK UI leads with the CJK face).
        font_language: String,
        /// The fonts a drawing's text asked for, other than Japanese, each fetched once a session.
        drawing_fonts_asked: std::collections::HashSet<solidcraft_engine::sketch::fallback::WebFont>,
        drawing_fonts_done: DrawingFontsDone,
        space_mouse: SpaceMouse,
        wheel_gestures: solidcraft_ui_egui::WebWheelGestures,
        /// What the browser said about each wheel event since the last frame (`wheel_samples`).
        wheel_samples: Rc<std::cell::RefCell<Vec<solidcraft_ui_egui::wheel_hint::WheelSample>>>,
        /// The mouse buttons the browser holds, which egui's are kept to (`mouse_buttons`).
        mouse_buttons: Rc<std::cell::RefCell<crate::mouse_buttons::Tracker>>,
        /// The canvas's pointer events since the last frame, source and all (`pointer_stream`).
        pointer_stream: Rc<std::cell::RefCell<solidcraft_ui_egui::input_sources::PointerFrame>>,
        /// The settings this tab wrote or loaded last, and those another tab wrote since (#8644).
        prefs_writer: crate::PrefsWriter,
        /// The recent designs as `store_prefs` last saw them.
        recent_seen: Vec<String>,
        prefs_warning: Option<String>,
        other_tab_prefs: PrefsInbox,
        /// The open designs followed for their kept copy, by `Session::uid` (#10220).
        keep_track: std::collections::HashMap<u64, Track>,
        /// Every unsaved design's kept copy is current (and the preference is on).
        all_kept: bool,
        /// A kept copy or recovered work being opened, in stages with progress and Cancel
        /// (#10198): the answer to come and what follows it ([`Shell::restored`]).
        restoring: Option<(std::sync::mpsc::Receiver<serde_json::Value>, keep::AfterOpen)>,
        form_restoring: Option<FormRestoring>,
        /// The tone last kept for the loading screen ([`Shell::store_loading_tone`]).
        loading_tone: Option<bool>,
        /// The browser is still making the pipelines the app asked for as it started: no frame is
        /// drawn yet ([`pipelines_made`]).
        pipelines_pending: Rc<std::cell::Cell<bool>>,
    }

    impl Shell {
        /// The settings as they are kept between visits: with the user's own language, not a
        /// session-only English fallback.
        fn persisted_prefs(&mut self, previous: impl FnOnce() -> Result<Option<String>, String>) -> Option<String> {
            let saved = self.font.persisted_language(&self.app.preferences.language).to_owned();
            let live = std::mem::replace(&mut self.app.preferences.language, saved);
            let (prefs, warning) = match self.app.try_prefs() {
                Ok(prefs) => (Some(prefs), None),
                Err(reason) => match previous().and_then(|previous| self.app.prefs_with_stored_panel_layout(previous.as_deref())) {
                    Ok(prefs) => (Some(prefs), Some(format!("Panel layout changes were not saved: {reason}"))),
                    Err(error) => (None, Some(format!("Settings were not written: {error}; panel layout: {reason}"))),
                },
            };
            if self.prefs_warning != warning {
                if let Some(warning) = &warning {
                    log::warn!("{warning}");
                }
                self.prefs_warning = warning;
            }
            self.app.preferences.language = live;
            prefs
        }

        fn stored_prefs() -> Result<Option<String>, String> {
            let storage = web_sys::window()
                .and_then(|window| window.local_storage().ok().flatten())
                .ok_or_else(|| "browser settings storage is unavailable".to_owned())?;
            storage.get_item(&crate::prefs_key()).map_err(|_| "browser settings could not be read".to_owned())
        }

        /// Load `prefs` into `self.app`, preserving an active session-only language fallback and
        /// leaving an open Preferences dialog's unapplied draft untouched (#33554). Returns
        /// `false` when the reload was skipped because Preferences is open.
        fn reload_merged_prefs(&mut self, prefs: &str) -> bool {
            if solidcraft_ui_egui::prefs::dialog_open(&self.app) {
                return false;
            }
            let live = self.font.has_language_fallback().then(|| self.app.preferences.language.clone());
            self.app.load_prefs(prefs);
            if let Some(live) = live {
                self.app.preferences.language = live;
            }
            true
        }

        fn warn_dropped_libraries(&mut self, dropped: usize) {
            if dropped > 0 {
                let max = solidcraft_ui_egui::prefs::MAX_MERGED_LIBRARY_ENTRIES;
                log::warn!("settings: merged personal libraries reached the {max}-entry limit; {dropped} entries were not kept");
                self.app.set_status(
                    solidcraft_ui_egui::tr!(self.app, "prefs.library_merge_dropped", max = &max.to_string(), count = &dropped.to_string()),
                    true,
                );
            }
        }

        /// A settings change goes to the browser's storage in the frame it is made, and from
        /// there to the other open tabs (#8644). Input is what changes settings, so a frame with
        /// none, or with only pointer motion, is skipped unless it follows one with input or a
        /// changed save ([`crate::PrefsWriter::due`]): a setting recorded a frame late is saved in
        /// that frame. eframe's own save still catches anything else.
        fn store_prefs(&mut self, ctx: &egui::Context) {
            // A save ends some frames after the click that started it: its Recent entry is stored
            // then, not with the next input, which may never come before the page closes.
            if self.recent_seen != self.app.home.recent {
                self.recent_seen.clone_from(&self.app.home.recent);
                self.prefs_writer.changed();
            }
            let motion_only = ctx.input(|i| i.events.iter().all(crate::pointer_motion_only));
            if !self.launch.persists() || !self.prefs_writer.due(motion_only) {
                return;
            }
            let Some(prefs) = self.persisted_prefs(Self::stored_prefs) else { return };
            let stored_now = Self::stored_prefs().ok().flatten();
            let (merged, dropped) =
                solidcraft_ui_egui::prefs::merge_concurrent_prefs_counted(self.prefs_writer.written.as_deref(), &prefs, stored_now.as_deref());
            let changed_by_other = merged != prefs;
            if !self.prefs_writer.should_write(&merged) {
                return;
            }
            let need_write = stored_now.as_deref() != Some(merged.as_str());
            if need_write {
                let stored = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).map(|s| s.set_item(&crate::prefs_key(), &merged));
                if !matches!(stored, Some(Ok(()))) {
                    log::warn!("settings: the browser's storage did not take them; they are saved again later");
                    self.prefs_writer.refused();
                    return;
                }
                self.warn_dropped_libraries(dropped);
            }
            let reloaded = !changed_by_other || self.reload_merged_prefs(&merged);
            self.prefs_writer.record_after_merge(prefs, merged, need_write, reloaded);
        }

        /// Settings another tab wrote replace this tab's, so this tab's own saves keep them
        /// instead of putting its older copy back (#8644).
        fn load_other_tabs_prefs(&mut self) {
            let Some(prefs) = self.other_tab_prefs.take() else { return };
            self.app.load_prefs(&prefs);
            if let Some(held) = self.persisted_prefs(Self::stored_prefs) {
                self.prefs_writer.loaded(held);
            }
        }

        /// The designs' remembered views go to the browser's storage once they change: a design
        /// closed, or the page going away ([`keep_when_hidden`], #23271). Other pages of the app
        /// keep theirs in the same entry, so what is stored now is read first and this page's
        /// changes go on top. Changes the storage refuses (full) stay, and go with the next one.
        /// Keep the theme's tone for the next start's loading screen (index.html reads
        /// `LOADING_TONE_KEY` before anything else draws), so it opens light or dark as the app will.
        fn store_loading_tone(&mut self, ctx: &egui::Context) {
            let dark = ctx.global_style().visuals.dark_mode;
            if !self.launch.persists() || self.loading_tone == Some(dark) {
                return;
            }
            self.loading_tone = Some(dark);
            if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                let _ = storage.set_item(LOADING_TONE_KEY, if dark { "dark" } else { "light" });
            }
        }

        fn store_view_memory(&mut self) {
            use solidcraft_ui_egui::documents::{view_memory_changed, view_memory_saved, view_memory_to_save};
            if !view_memory_changed(&self.app) {
                return;
            }
            let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
                view_memory_saved(&mut self.app, false);
                return;
            };
            let key = crate::view_memory_key();
            let saved = storage.get_item(&key).ok().flatten();
            let Some(text) = view_memory_to_save(&mut self.app, saved.as_deref()) else { return };
            let taken = storage.set_item(&key, &text).is_ok();
            view_memory_saved(&mut self.app, taken);
            if !taken {
                log::warn!("the browser's storage did not take the designs' remembered views; they are saved again with the next change");
            }
        }

        /// Files from the computer, writes to store, messages and the autosave.
        fn files_tick(&mut self, ctx: &egui::Context) {
            if !self.launch.persists() {
                return;
            }
            if self.files.ctx.borrow().is_none() {
                *self.files.ctx.borrow_mut() = Some(ctx.clone());
            }
            // A ready picker answer is consumed in app.logic later in this frame. Keep
            // incoming files queued until then so they cannot replace its target design.
            if self.app.file_picker_busy() {
                ctx.request_repaint();
                return;
            }
            files::flush(&self.files);
            // A write to the computer's disk that failed: the design is not saved after all.
            for path in self.files.unsaved.borrow_mut().drain(..) {
                if self.app.session.path.as_deref() == Some(path.as_str()) {
                    self.app.session.mark_unsaved();
                }
            }
            // Designs opened from the computer's disk (the files window): open them.
            let opened: Vec<_> = self.files.opened.borrow_mut().drain(..).collect();
            for path in opened {
                // A few features a frame, with progress and Cancel (#10198).
                self.app.open_path_async(&path);
                self.files.panel.set(false);
            }
            // Recent designs whose file is gone are dropped from the list.
            for path in self.files.gone.borrow_mut().drain(..) {
                self.app.home.recent.retain(|r| *r != path);
                self.app.home.opened_at.remove(&path);
            }
            // The same file picked again is listed once, under its newest entry (#23033). The list
            // may have changed while the browser compared the files: drop only an entry still
            // listed after the one that stays.
            for (kept, repeat) in self.files.same_file.borrow_mut().drain(..) {
                let recent = &mut self.app.home.recent;
                if let (Some(k), Some(r)) = (recent.iter().position(|p| *p == kept), recent.iter().position(|p| *p == repeat))
                    && k < r
                {
                    recent.remove(r);
                    self.app.home.opened_at.remove(&repeat);
                }
            }
            // Each change of the recent designs is checked for one file listed twice.
            if self.recents_synced && self.app.home.recent != self.recents_checked {
                self.recents_checked = self.app.home.recent.clone();
                disk::find_same_files(&self.files, self.recents_checked.clone());
            }
            for (text, error) in self.files.messages.borrow_mut().drain(..) {
                self.app.set_status(text, error);
            }
            let mut incoming: Vec<_> = self.files.incoming.borrow_mut().drain(..).collect();
            // A glTF file's buffers picked with it are kept next to it, not opened.
            incoming.retain_mut(|(name, bytes, _)| {
                let companion =
                    std::path::Path::new(name.as_str()).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("bin"));
                if companion {
                    vfs::insert(&format!("{}{name}", files::UPLOAD), std::mem::take(bytes));
                }
                !companion
            });
            for (name, bytes, intent) in incoming {
                if intent == Intent::Theme {
                    solidcraft_ui_egui::prefs::import_theme_bytes(&mut self.app, bytes);
                    continue;
                }
                let design = solidcraft_engine::io::is_design_path(&name);
                let path = if design && intent == Intent::Open {
                    // A design from the computer is kept in the browser (a copy), so Save works.
                    // It comes round again once the storage has given it an unused path.
                    files::keep_arrival(&self.files, name, bytes);
                    continue;
                } else if intent == Intent::Kept {
                    if let Err(e) = vfs::write(&name, &bytes) {
                        self.app.set_status(e.to_string(), true);
                    }
                    files::flush(&self.files);
                    name
                } else {
                    let path = format!("{}{name}", files::UPLOAD);
                    vfs::insert(&path, bytes);
                    path
                };
                match intent {
                    Intent::Open | Intent::Kept => self.app.open_path_async(&path),
                    Intent::Insert | Intent::Theme => self.app.drop_path(&path),
                }
                self.files.panel.set(false);
            }
            if self.files.ready.get() && !self.recents_synced {
                self.recents_synced = true;
                self.sync_recents();
                // The start page may have drawn before the storage loaded, and kept "missing".
                self.app.home.recheck_recent();
            }
            if !self.files.ready.get() || !self.files.incoming.borrow().is_empty() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            if self.files.incoming.borrow().is_empty() && !self.app.imports_waiting() {
                files::let_go_of_passing(&self.files);
            }
            self.all_kept = self.keep_tick(Some(ctx), false);
            self.autosave_tick(ctx);
            self.rename_tick();
        }

        /// A rename whose copy is stored moves the design's references to the new name; one whose
        /// copy failed leaves them, and the design, under the old name.
        fn rename_tick(&mut self) {
            let mut i = 0;
            while let Some((_, _, done)) = self.rename_pending.get(i) {
                let result = match done.try_recv() {
                    Ok(result) => result,
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        i += 1;
                        continue;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("the browser stopped storing the copy".into()),
                };
                let (from, name, _) = self.rename_pending.remove(i);
                if let Err(e) = result {
                    self.app.set_status(format!("{e}: the design keeps its name {from}"), true);
                    files::rename_settled(&self.files, &from);
                    continue;
                }
                // Recent designs follow the new name.
                let (old, new) = (format!("{}{from}", files::OPFS), format!("{}{name}", files::OPFS));
                for r in &mut self.app.home.recent {
                    if *r == old {
                        *r = new.clone();
                    }
                }
                if let Some(at) = self.app.home.opened_at.remove(&old) {
                    self.app.home.opened_at.insert(new.clone(), at);
                }
                // A forgotten design follows its new name.
                if self.app.home.forgotten.remove(&old) {
                    self.app.home.forgotten.insert(new.clone());
                }
                // An open tab of that file keeps its path and, when the name came from the file,
                // the title that matches the file list (#11375).
                solidcraft_ui_egui::documents::follow_file_rename(&mut self.app, &old, &new);
                // Only now, with the tabs on the new name, may the two names be saved again.
                files::rename_settled(&self.files, &from);
            }
        }

        fn autosave_tick(&mut self, ctx: &egui::Context) {
            if !self.files.ready.get() {
                return;
            }
            let now = ctx.input(|i| i.time);
            if let Some(pending) = &mut self.autosave_pending {
                let result = match pending.done.try_recv() {
                    Ok(result) => result,
                    Err(std::sync::mpsc::TryRecvError::Empty) => return,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
                };
                if pending.revision.is_none() {
                    self.autosave_removal_failed_at = (!result).then_some(pending.started);
                }
                if result {
                    self.autosave_exists = pending.revision.is_some();
                    self.autosaved = pending.revision.take();
                    self.autosave_discard = false;
                } else {
                    self.autosaved = None;
                }
                self.autosave_pending = None;
            }
            if self.files.recovery.borrow().is_some() {
                return;
            }
            // A clean active tab leaves the previous owner's dirty design recoverable.
            let owner =
                self.autosaved.as_ref().filter(|_| !self.app.session.is_dirty()).and_then(|(uid, _, _)| {
                    solidcraft_ui_egui::documents::open_sessions(&self.app).into_iter().find(|s| s.uid == *uid && s.is_dirty())
                });
            let session = owner.unwrap_or(&self.app.session);
            let per_design = self.app.preferences.keep_unsaved_in_browser;
            let desired = (!per_design && !self.autosave_discard && session.is_dirty()).then(|| autosave_revision(session));
            // Wait until the per-design copy is current before giving up the single archive.
            let remove = self.autosave_discard || (self.autosave_exists && desired.is_none() && (!per_design || self.all_kept));
            if !remove && (desired.is_none() || self.autosaved == desired) {
                return;
            }
            let wait = crate::autosave_wait(AUTOSAVE_S, now, self.autosaved_at, self.autosave_removal_failed_at, remove);
            if wait > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            } else {
                let (finished, done) = std::sync::mpsc::channel();
                files::autosave(&self.files, desired.as_ref().map(|_| session), finished);
                // If the archive succeeds and its metadata fails, it still needs removal later.
                if desired.is_some() {
                    self.autosave_exists = true;
                    self.autosaved_at = now;
                }
                self.autosave_pending = Some(PendingAutosave { revision: desired, started: now, done });
                ctx.request_repaint();
            }
        }

        /// Keep each open design's unsaved changes in the browser, when the preference asks for
        /// it: a design's copy is written once it has been still a moment (`keep::due`), or at
        /// once with `now` (the page is being hidden); a copy whose design is saved or closed, or
        /// with the preference off, goes. Answers whether every unsaved design's copy is current.
        fn keep_tick(&mut self, ctx: Option<&egui::Context>, now: bool) -> bool {
            if !self.launch.persists() || !self.files.ready.get() {
                return false;
            }
            let Shell { app, files, keep_track, .. } = self;
            let on = app.preferences.keep_unsaved_in_browser;
            let time = js_sys::Date::now();
            let page = files.keep_page.borrow().clone();
            let mut wanted = std::collections::HashSet::new();
            let mut all_kept = true;
            let mut wake: Option<f64> = None;
            let mut error = None;
            let mut soon = |ms: f64| wake = Some(wake.map_or(ms, |w: f64| w.min(ms)));
            if on {
                for s in solidcraft_ui_egui::documents::open_sessions(app).into_iter().filter(|s| s.is_dirty()) {
                    let id = keep::entry_id(&page, s.uid);
                    wanted.insert(s.uid);
                    let revision = (s.revision, solidcraft_engine::recovery::form_revision(s));
                    let t = keep_track.entry(s.uid).or_insert(Track { revision, last_change: time, first_unwritten: None });
                    if t.revision != revision {
                        t.revision = revision;
                        t.last_change = time;
                    }
                    if files.kept.borrow().get(&id).copied().flatten() == Some(revision) {
                        t.first_unwritten = None;
                        continue;
                    }
                    all_kept = false;
                    if files.keeping.borrow().contains(&id) {
                        soon(100.0);
                        continue;
                    }
                    let first = *t.first_unwritten.get_or_insert(time);
                    let failed = files.kept_failed.borrow().get(&id).copied();
                    if !keep::may_write(time, failed) {
                        // The last write failed: try again after a while.
                        soon(keep::RETRY_MS);
                        continue;
                    }
                    if now || keep::due(time, first, t.last_change) {
                        match solidcraft_engine::recovery::capture_bytes(s) {
                            Ok(bytes) => {
                                let entry = keep::Entry {
                                    id,
                                    name: s.doc.name.clone(),
                                    path: s.path.clone(),
                                    changed_at: t.last_change,
                                    preserve_from_save: solidcraft_ui_egui::save_job::protects_host_recovery(app, s),
                                };
                                files::write_kept(files, &entry, bytes, revision);
                                t.first_unwritten = None;
                            }
                            Err(e) => {
                                files.kept_failed.borrow_mut().insert(id, time);
                                error = Some(format!("keeping unsaved work in this browser: {e}"));
                            }
                        }
                        soon(100.0);
                    } else {
                        soon((keep::QUIET_MS - (time - t.last_change)).min(keep::MAX_WAIT_MS - (time - first)).max(16.0));
                    }
                }
            }
            // This page's copies no design needs any more: saved, closed, or the preference off.
            let stale: Vec<String> = files
                .kept
                .borrow()
                .keys()
                .filter(|id| keep::page_of(id) == Some(page.as_str()))
                .filter(|id| !wanted.iter().any(|uid| keep::entry_id(&page, *uid) == **id))
                .cloned()
                .collect();
            for id in stale {
                files::remove_kept(files, &id);
                soon(100.0);
            }
            keep_track.retain(|uid, _| wanted.contains(uid));
            if let Some(e) = error {
                app.set_status(e, true);
            }
            if let (Some(ctx), Some(ms)) = (ctx, wake) {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(ms / 1000.0));
            }
            on && all_kept
        }

        /// Offer the copies an earlier visit kept (#10220): "Restore unsaved design: <name>,
        /// changed <time>?", one window for all of them, each with Restore, Open saved version
        /// (when it has a file) and Discard.
        fn keep_prompt(&mut self, ctx: &egui::Context) {
            let offered = self.files.keep_offered.borrow().clone();
            if offered.is_empty() || !self.files.ready.get() || self.restoring.is_some() || self.form_restoring.is_some() {
                return;
            }
            let now = (js_sys::Date::now() / 1000.0) as u64;
            let rows: Vec<_> = offered
                .iter()
                .map(|e| solidcraft_ui_egui::recovery_ui::BrowserCopy {
                    name: &e.name,
                    when: solidcraft_ui_egui::recovery_ui::ago_between(now, (e.changed_at / 1000.0) as u64),
                    open_saved: keep::answers(e, self.saved_exists(e)).contains(&keep::Answer::OpenSaved),
                })
                .collect();
            let act = solidcraft_ui_egui::recovery_ui::browser_copies_window(ctx, &self.app.preferences.language, &rows);
            let Some((index, answer)) = act else { return };
            let Some(entry) = offered.get(index) else { return };
            let answer = match answer {
                solidcraft_ui_egui::recovery_ui::CopyAnswer::Restore => keep::Answer::Restore,
                solidcraft_ui_egui::recovery_ui::CopyAnswer::OpenSaved => keep::Answer::OpenSaved,
                solidcraft_ui_egui::recovery_ui::CopyAnswer::Discard => keep::Answer::Discard,
            };
            self.keep_answer(entry, answer);
        }

        /// Whether a kept copy's design file can still be opened: in the browser's storage, or a
        /// file on the computer this browser remembers.
        fn saved_exists(&self, e: &keep::Entry) -> bool {
            e.path.as_deref().is_some_and(|p| vfs::exists(p) || disk::parse(p).is_some_and(|(id, _)| self.files.disk_known.borrow().contains(id)))
        }

        /// Act on an answer in the "Restore unsaved design?" window (`keep::plan`).
        fn keep_answer(&mut self, entry: &keep::Entry, answer: keep::Answer) {
            let Some(plan) = keep::plan(answer, entry, self.saved_exists(entry)) else { return };
            if plan.open_copy {
                if self.app.file_picker_busy() {
                    return;
                }
                if !solidcraft_ui_egui::documents::active_is_blank(&self.app) && self.app.docs.count() >= solidcraft_ui_egui::documents::MAX_OPEN {
                    self.app.set_status("close a design before recovering another", true);
                    return;
                }
                match files::recovered_kept(&entry.id, entry.path.as_deref()) {
                    Ok(files::RecoveredCopy::Design(copy)) => {
                        let after = keep::AfterOpen::KeptCopy {
                            opened: copy.clone(),
                            id: entry.id.clone(),
                            path: entry.path.clone(),
                            name: entry.name.clone(),
                            drop: plan.drop_copy,
                        };
                        self.restore(&copy, after);
                        return;
                    }
                    Ok(files::RecoveredCopy::Form(opening)) => {
                        self.form_restoring =
                            Some(FormRestoring { opening, after: FormRestoreAfter::Kept { id: entry.id.clone(), drop: plan.drop_copy } });
                        return;
                    }
                    Err(error) => {
                        self.app.set_status(error, true);
                        return;
                    }
                }
            }
            if let Some(path) = &plan.open_saved {
                if vfs::exists(path) {
                    self.restore(path, keep::AfterOpen::KeptSaved { opened: path.clone(), id: entry.id.clone(), drop: plan.drop_copy });
                    return;
                } else {
                    // A file on the computer: the browser asks for access again, in this click.
                    // The copy goes once the file has opened, not before: if access is refused,
                    // the picker is dismissed or the file is gone, it stays offered.
                    let (files, id) = (self.files.clone(), entry.id.clone());
                    disk::restore(
                        &self.files,
                        path,
                        Some(Box::new(move || {
                            files.keep_offered.borrow_mut().retain(|e| e.id != id);
                            files::remove_kept(&files, &id);
                        })),
                    );
                    return;
                }
            }
            if plan.drop_copy {
                self.drop_kept(&entry.id);
            }
        }

        fn drop_kept(&self, id: &str) {
            self.files.keep_offered.borrow_mut().retain(|e| e.id != id);
            files::remove_kept(&self.files, id);
        }

        /// Open a kept copy, its saved design or recovered work as any design opens, a few
        /// features a frame with progress and Cancel (#10198), so a large design doesn't freeze the
        /// page; `after` follows once it is in ([`Self::restored`]).
        fn restore(&mut self, path: &str, after: keep::AfterOpen) {
            self.restoring = Some((self.app.open_path_answered(path), after));
            self.restored();
        }

        /// What follows a restore that is in: the design gets back its file and name, and the
        /// copy or the recovered work it came from goes. One that didn't open (refused or
        /// cancelled; the status says why) stays offered.
        fn restored(&mut self) {
            let Some((rx, _)) = &self.restoring else { return };
            let reply = match rx.try_recv() {
                Ok(reply) => reply,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => serde_json::json!({"ok": false}),
            };
            let Some((_, after)) = self.restoring.take() else { return };
            if !keep::opened(&reply, self.app.session.path.as_deref(), after.opened()) {
                return;
            }
            match after {
                keep::AfterOpen::KeptCopy { id, path, name, drop, .. } => {
                    // It is its own design again (saving goes to its file), with its changes unsaved.
                    self.app.session.path = path;
                    self.app.session.doc_mut().name = name;
                    self.app.session.mark_unsaved();
                    self.app.home.open = false;
                    if drop {
                        self.drop_kept(&id);
                    }
                }
                keep::AfterOpen::KeptSaved { id, drop, .. } => {
                    if drop {
                        self.drop_kept(&id);
                    }
                }
                keep::AfterOpen::Recovery { path, name, .. } => {
                    // It belongs to its own file again (saving goes there); it is unsaved.
                    self.app.session.path = path;
                    self.app.session.doc_mut().name = name;
                    self.app.session.mark_unsaved();
                    self.app.home.recent.retain(|p| p.strip_prefix(files::OPFS) != Some(disk::RECOVERY));
                    // Opening the backup may have pushed the design's own entry off a full list.
                    if let Some(own) = self.app.session.path.as_deref()
                        && (vfs::exists(own) || disk::parse(own).is_some())
                    {
                        self.app.home.add_recent(own);
                    }
                    self.app.home.open = false;
                    *self.files.recovery.borrow_mut() = None;
                    self.autosave_exists = true;
                }
            }
        }

        /// The start page's recent designs are the stored ones: the remembered order first (those
        /// still stored), then the others, newest first.
        fn sync_recents(&mut self) {
            let mut entries = self.files.entries.borrow().clone();
            entries.sort_by(|a, b| b.modified.total_cmp(&a.modified));
            let forgotten = self.app.home.forgotten.clone();
            let recent = &mut self.app.home.recent;
            let known = self.files.disk_known.borrow().clone();
            // A design on the computer's disk stays listed while its file is remembered.
            recent.retain(|p| vfs::exists(p) || disk::parse(p).is_some_and(|(id, _)| known.contains(id)));
            for e in entries.iter().filter(|e| solidcraft_engine::io::is_design_path(&e.name)) {
                let p = format!("{}{}", files::OPFS, e.name);
                // A design the user removed from the list is not added back while it is stored.
                if !recent.contains(&p) && !forgotten.contains(&p) {
                    recent.push(p);
                }
            }
            recent.truncate(solidcraft_ui_egui::home::MAX_RECENT);
            // Remembered files that no recent design or autosave names are forgotten in time.
            let recovered = self.files.recovery.borrow().as_ref().and_then(|(_, p)| p.clone());
            let keep = recent.iter().chain(recovered.as_ref()).filter_map(|p| disk::parse(p)).map(|(id, _)| id.to_string()).collect();
            disk::prune(keep);
            // Drop forgotten entries whose stored design is gone, so the set does not grow without bound.
            let stored: std::collections::BTreeSet<String> =
                entries.iter().filter(|e| solidcraft_engine::io::is_design_path(&e.name)).map(|e| format!("{}{}", files::OPFS, e.name)).collect();
            self.app.home.forgotten.retain(|p| stored.contains(p));
        }

        /// The stored designs: open, insert, rename, delete, download; open from the computer.
        fn file_panel(&mut self, ctx: &egui::Context) {
            if !self.files.panel.get() {
                return;
            }
            let mut act: Option<(&'static str, String)> = None;
            let closed = solidcraft_ui_egui::ui_kit::Window::new(egui::Id::unique("sc_browser_files"), "folder", "Files in this browser")
                // Room for long names; the kit still caps the window at the browser's width.
                .cards(4.0)
                .show_body(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui_kit::button(ui, "Open from computer…", ui_kit::Button::Normal).clicked() {
                            files::pick_from_disk(&self.files, Intent::Open);
                        }
                        if ui_kit::button(ui, "Insert from computer…", ui_kit::Button::Normal)
                            .backing_on_hover_text(solidcraft_ui_egui::tr!("web.files.insert_drawings_hint"))
                            .clicked()
                        {
                            files::pick_from_disk(&self.files, Intent::Insert);
                        }
                        if ui_kit::button(ui, "Download open design", ui_kit::Button::Normal).clicked() {
                            act = Some(("download_open", String::new()));
                        }
                        if self.files.server.available() && ui_kit::button(ui, "Files on this server…", ui_kit::Button::Normal).clicked() {
                            act = Some(("server", String::new()));
                        }
                    });
                    if !disk::supported() {
                        ui.weak("This browser can't save to a folder: designs stay in this browser. Download design saves a file.");
                    }
                    ui.separator();
                    if !self.files.ready.get() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Reading the browser's storage…");
                        });
                        return;
                    }
                    let entries = self.files.entries.borrow().clone();
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        // The name takes the width the size and the actions leave (#8097).
                        let empty = "Designs you save appear here. They stay in this browser.";
                        ui_kit::name_list(ui, "opfs_files", &["Name", "Size", "Actions"], empty, |list| {
                            for e in &entries {
                                list.row(&e.name, |row| {
                                    match &mut self.renaming {
                                        Some((from, to)) if *from == e.name => row.cell(|ui| {
                                            let r =
                                                ui_kit::cell_editor(ui, ui.make_persistent_id(("stored_file_name", from.as_str())), to, "", false);
                                            if std::mem::take(&mut self.rename_focus) {
                                                r.request_focus();
                                            }
                                            if r.lost_focus() {
                                                act = Some(if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                                    ("rename", to.clone())
                                                } else {
                                                    ("rename_cancel", String::new())
                                                });
                                            }
                                        }),
                                        _ => {
                                            row.name(&e.name);
                                        }
                                    }
                                    row.cell(|ui| ui.label(format!("{:.1} KB", e.size as f64 / 1024.0)));
                                    row.cell(|ui| {
                                        if ui_kit::button(ui, "Open", ui_kit::Button::Small).clicked() {
                                            act = Some(("open", e.name.clone()));
                                        }
                                        let design = solidcraft_engine::io::is_design_path(&e.name);
                                        if !design
                                            && ui_kit::button(ui, "Insert", ui_kit::Button::Small)
                                                .backing_on_hover_text(solidcraft_ui_egui::tr!("web.files.insert_stored_drawings_hint"))
                                                .clicked()
                                        {
                                            act = Some(("insert", e.name.clone()));
                                        }
                                        if ui_kit::button(ui, "Rename", ui_kit::Button::Small).clicked() {
                                            self.renaming = Some((e.name.clone(), e.name.clone()));
                                            self.rename_focus = true;
                                        }
                                        if ui_kit::button(ui, "Save to computer…", ui_kit::Button::Small)
                                            .backing_on_hover_text("A copy in a file you choose; the stored design stays here")
                                            .clicked()
                                        {
                                            act = Some(("save_copy", e.name.clone()));
                                        }
                                        if ui_kit::button(ui, "Download", ui_kit::Button::Small).clicked() {
                                            act = Some(("download", e.name.clone()));
                                        }
                                        if ui_kit::button(ui, "Delete", ui_kit::Button::Small).clicked() {
                                            act = Some(("delete", e.name.clone()));
                                        }
                                    });
                                });
                            }
                        });
                    });
                });
            if closed {
                self.files.panel.set(false);
                self.renaming = None;
            }
            let Some((what, name)) = act else { return };
            let path = format!("{}{name}", files::OPFS);
            if matches!(what, "delete" | "rename")
                && (solidcraft_ui_egui::save_job::host_path_pending(&self.app, &path)
                    || self
                        .renaming
                        .as_ref()
                        .is_some_and(|(from, _)| solidcraft_ui_egui::save_job::host_path_pending(&self.app, &format!("{}{from}", files::OPFS))))
            {
                self.app.set_status("a save to this file is in progress", true);
                return;
            }
            match what {
                "open" => {
                    self.app.open_path_async(&path);
                    self.files.panel.set(false);
                }
                "insert" => {
                    // The staged loader, as Open uses: a large STEP insert keeps the page drawing
                    // (it asks an STL's or OBJ's units first, as the synchronous insert did).
                    self.app.insert_path_async(&path);
                    self.files.panel.set(false);
                }
                "download" => match vfs::read(&path, solidcraft_engine::io::MAX_DESIGN_BYTES) {
                    Ok(b) => {
                        if let Err(e) = files::download(&name, &b) {
                            self.app.set_status(e, true);
                        }
                    }
                    Err(e) => self.app.set_status(e.to_string(), true),
                },
                "save_copy" => match vfs::read(&path, solidcraft_engine::io::MAX_DESIGN_BYTES) {
                    Ok(b) => disk::save_copy(&self.files, &name, b),
                    Err(e) => self.app.set_status(e.to_string(), true),
                },
                "download_open" => {
                    if self.app.session.forms_prototype.is_some() {
                        self.app.set_status(solidcraft_ui_egui::tr!(self.app, "forms.prototype.finish_before_save").to_owned(), true);
                        return;
                    }
                    let d = &self.app.session.doc;
                    let result = self
                        .app
                        .session
                        .design_container(solidcraft_engine::io::DesignCompression::Fast, false, false)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| files::download(&format!("{}.{}", d.name, solidcraft_engine::io::DESIGN_EXT), &bytes));
                    if let Err(e) = result {
                        self.app.set_status(e, true);
                    }
                }
                "delete" => {
                    files::delete(&self.files, &name);
                    self.app.home.recent.retain(|r| *r != path);
                    // The file is gone, so there is nothing left to keep forgotten.
                    self.app.home.forgotten.remove(&path);
                }
                "server" => {
                    self.files.panel.set(false);
                    self.files.server.panel.set(true);
                    crate::server::refresh(&self.files);
                }
                "rename_cancel" => self.renaming = None,
                "rename" => {
                    if let Some((from, _)) = self.renaming.take() {
                        match files::rename(&self.files, &from, &name) {
                            // The design takes its new name once the copy is stored (`rename_tick`).
                            Ok(done) => self.rename_pending.push((from, name.trim().to_string(), done)),
                            Err(e) => self.app.set_status(e, true),
                        }
                    }
                }
                _ => {}
            }
        }

        /// The server's folder (`solidcraft-cli serve`), one folder at a time: go into a folder,
        /// open a design, make a folder, and choose where a Save As goes; the token is asked here
        /// the first time.
        fn server_panel(&mut self, ctx: &egui::Context) {
            let server = &self.files.server;
            if !server.panel.get() || !server.available() {
                return;
            }
            let mut act: Option<(&'static str, String)> = None;
            let title = if server.save_as.borrow().is_some() { "Save on this server" } else { "Files on this server" };
            let closed =
                solidcraft_ui_egui::ui_kit::Window::new(egui::Id::unique("sc_server_files"), "folder", title).cards(4.0).show_body(ctx, |ui| {
                    if !crate::server::secure_enough() {
                        ui.label("This server is reached over plain HTTP, so the page won't send it the token. Open it over HTTPS.");
                        return;
                    }
                    if server.needs_token.get() {
                        ui.label("Enter the token the server was started with. It is kept in this browser.");
                        let mut token = server.token_input.borrow_mut();
                        ui.horizontal(|ui| {
                            let field = ui.add(egui::TextEdit::singleline(&mut *token).password(true).hint_text("Server token"));
                            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui_kit::button(ui, "Connect", ui_kit::Button::Normal).clicked() || enter) && !token.trim().is_empty() {
                                act = Some(("token", std::mem::take(&mut *token)));
                            }
                        });
                        return;
                    }
                    let dir = server.dir.borrow().clone();
                    // The path bar: the top, then each folder down to this one.
                    ui.horizontal_wrapped(|ui| {
                        if ui_kit::button(ui, "Server", ui_kit::Button::Small).clicked() {
                            act = Some(("go", String::new()));
                        }
                        for (name, path) in crate::server::crumbs(&dir) {
                            ui.weak("›");
                            if ui_kit::button(ui, &name, ui_kit::Button::Small).clicked() {
                                act = Some(("go", path));
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if !dir.is_empty() && ui_kit::button(ui, "Up", ui_kit::Button::Normal).clicked() {
                            act = Some(("go", crate::server::parent(&dir)));
                        }
                        if ui_kit::button(ui, "New folder", ui_kit::Button::Normal).clicked() {
                            *server.new_folder.borrow_mut() = Some(String::new());
                        }
                        if ui_kit::button(ui, "Refresh", ui_kit::Button::Normal).clicked() {
                            act = Some(("refresh", String::new()));
                        }
                        if server.save_as.borrow().is_none() {
                            if ui_kit::button(ui, "Files in this browser…", ui_kit::Button::Normal).clicked() {
                                act = Some(("browser", String::new()));
                            }
                            if ui_kit::button(ui, "Forget token", ui_kit::Button::Normal).clicked() {
                                act = Some(("forget", String::new()));
                            }
                        }
                    });
                    if let Some(name) = server.new_folder.borrow_mut().as_mut() {
                        ui.horizontal(|ui| {
                            let field = ui.add(egui::TextEdit::singleline(name).hint_text("Folder name"));
                            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (ui_kit::button(ui, "Make folder", ui_kit::Button::Normal).clicked() || enter) && !name.trim().is_empty() {
                                act = Some(("mkdir", name.clone()));
                            }
                        });
                    }
                    ui.separator();
                    let folders = server.folders.borrow().clone();
                    let entries = server.entries.borrow().clone();
                    let saving = server.save_as.borrow().is_some();
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        let empty = if server.listing.get() { "Reading the folder…" } else { "No folders or designs here yet." };
                        ui_kit::name_list(ui, "server_files", &["Name", "Size", "Actions"], empty, |list| {
                            for (name, path) in &folders {
                                list.row(path, |row| {
                                    row.name(&format!("{name}/"));
                                    row.cell(|ui| ui.weak("Folder"));
                                    row.cell(|ui| {
                                        if ui_kit::button(ui, "Open", ui_kit::Button::Small).clicked() {
                                            act = Some(("go", path.clone()));
                                        }
                                    });
                                });
                            }
                            for e in &entries {
                                list.row(&e.path, |row| {
                                    row.name(&e.name);
                                    row.cell(|ui| ui.label(format!("{:.1} KB", e.size as f64 / 1024.0)));
                                    row.cell(|ui| {
                                        // Saving: a click takes the file's name (to replace it).
                                        let (label, what) = if saving { ("Use name", "pick_name") } else { ("Open", "open") };
                                        if ui_kit::button(ui, label, ui_kit::Button::Small).clicked() {
                                            act = Some((what, if saving { e.name.clone() } else { e.path.clone() }));
                                        }
                                    });
                                });
                            }
                        });
                    });
                    if let Some(save) = server.save_as.borrow_mut().as_mut() {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label("Save as");
                            if ui.add(egui::TextEdit::singleline(&mut save.name).hint_text("Name")).changed() {
                                save.confirm = false;
                            }
                            let name = crate::server::design_name(&save.name);
                            let taken = entries.iter().any(|e| e.name.eq_ignore_ascii_case(&name));
                            // A question asked in another folder, or for another name, is not this one.
                            save.confirm &= taken;
                            let label = if save.confirm { "Replace" } else { "Save here" };
                            if ui_kit::button(ui, label, ui_kit::Button::Normal).clicked() {
                                if taken && !save.confirm {
                                    save.confirm = true;
                                } else {
                                    act = Some(("save_here", name.clone()));
                                }
                            }
                            if save.confirm {
                                ui.label(format!("{name} is already here. Replace it?"));
                            }
                        });
                    }
                });
            let files = self.files.clone();
            if closed {
                files.server.panel.set(false);
                crate::server::finish_save(&files, None);
            }
            let Some((what, value)) = act else { return };
            match what {
                "token" => {
                    crate::server::set_token(Some(&value));
                    files.server.needs_token.set(false);
                    crate::server::refresh(&files);
                }
                "forget" => {
                    crate::server::set_token(None);
                    files.server.needs_token.set(true);
                    files.server.entries.borrow_mut().clear();
                    files.server.folders.borrow_mut().clear();
                }
                "refresh" => crate::server::refresh(&files),
                "go" => crate::server::go(&files, &value),
                "mkdir" => {
                    *files.server.new_folder.borrow_mut() = None;
                    crate::server::make_folder(&files, &value);
                }
                "browser" => {
                    files.server.panel.set(false);
                    files.panel.set(true);
                }
                "open" => crate::server::open(&files, &value),
                "pick_name" => {
                    if let Some(save) = files.server.save_as.borrow_mut().as_mut() {
                        save.name = value;
                        save.confirm = false;
                    }
                }
                "save_here" => {
                    let rel = crate::server::join(&files.server.dir.borrow(), &value);
                    // Replacing a file chosen here: saved over the version listed, so a change
                    // someone made since is still refused.
                    let listed = files.server.entries.borrow().iter().find(|e| e.path == rel).map(|e| e.etag.clone());
                    match listed {
                        Some(tag) => files.server.etags.borrow_mut().insert(rel.clone(), tag),
                        None => files.server.etags.borrow_mut().remove(&rel),
                    };
                    crate::server::finish_save(&files, Some(&rel));
                }
                _ => {}
            }
        }

        /// Offer the autosave an earlier session left.
        fn recovery_prompt(&mut self, ctx: &egui::Context) {
            if self.restoring.is_some() || self.form_restoring.is_some() {
                return;
            }
            let Some((name, path)) = self.files.recovery.borrow().clone() else { return };
            let mut answer = None;
            let _ = ui_kit::Window::new(egui::Id::unique("sc_browser_recovery"), "restore", self.app.tr_label("Recover unsaved design?"))
                .required()
                .show_body(ctx, |ui| {
                    ui.label(self.app.tr_label("SolidCraft closed before these designs were saved. Their last autosave can be opened."));
                    ui.label(&name);
                    ui.horizontal(|ui| {
                        let restore = ui_kit::button(ui, self.app.tr_label("Recover"), ui_kit::Button::Normal);
                        let discard = ui_kit::button(ui, self.app.tr_label("Discard"), ui_kit::Button::Normal);
                        solidcraft_ui_egui::scenario::publish_handle("browser_recovery:recover", restore.rect.center());
                        solidcraft_ui_egui::scenario::publish_handle("browser_recovery:discard", discard.rect.center());
                        if restore.clicked() {
                            answer = Some(true);
                        }
                        if discard.clicked() {
                            answer = Some(false);
                        }
                    });
                });
            let Some(recover) = answer else { return };
            if recover {
                if self.app.file_picker_busy() {
                    return;
                }
                if !solidcraft_ui_egui::documents::active_is_blank(&self.app) && self.app.docs.count() >= solidcraft_ui_egui::documents::MAX_OPEN {
                    self.app.set_status("close a design before recovering another", true);
                    return;
                }
                match files::recovered_session(path.as_deref()) {
                    Ok(files::RecoveredCopy::Design(recovery)) => {
                        let after = keep::AfterOpen::Recovery { opened: recovery.clone(), path, name };
                        self.restore(&recovery, after);
                        return;
                    }
                    Ok(files::RecoveredCopy::Form(opening)) => {
                        self.form_restoring = Some(FormRestoring { opening, after: FormRestoreAfter::Recovery });
                        return;
                    }
                    Err(error) => {
                        self.app.set_status(error, true);
                        return;
                    }
                }
            } else {
                self.autosave_discard = true;
            }
            *self.files.recovery.borrow_mut() = None;
            ctx.request_repaint();
        }

        fn restore_form(&mut self, ctx: &egui::Context) {
            let Some(pending) = self.form_restoring.as_ref() else { return };
            let (done, total) = pending.opening.progress();
            let mut cancel = false;
            let _ =
                ui_kit::Window::new(egui::Id::unique("sc_browser_form_recovery"), "restore", solidcraft_ui_egui::tr!(self.app, "file_load.opening"))
                    .required()
                    .show_body(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(format!("{done} / {total}"));
                        });
                        cancel = ui_kit::button(ui, solidcraft_ui_egui::tr!(self.app, "ui.cancel"), ui_kit::Button::Normal).clicked();
                    });
            let Some(mut pending) = self.form_restoring.take() else { return };
            if cancel {
                return;
            }
            match pending.opening.step() {
                Ok(None) => self.form_restoring = Some(pending),
                Ok(Some(session)) => {
                    // Neither the recovery copy nor the open design is changed until
                    // both the timeline and its draft have restored successfully.
                    if solidcraft_ui_egui::documents::adopt(&mut self.app, *session) {
                        self.app.home.open = false;
                        match pending.after {
                            FormRestoreAfter::Kept { id, drop: true } => self.drop_kept(&id),
                            FormRestoreAfter::Kept { .. } => {}
                            FormRestoreAfter::Recovery => {
                                self.autosaved = Some(autosave_revision(&self.app.session));
                                self.autosave_exists = true;
                                *self.files.recovery.borrow_mut() = None;
                            }
                        }
                    }
                }
                Err(error) => self.app.set_status(error, true),
            }
            ctx.request_repaint();
        }

        /// Whether leaving the page asks through the browser's own box (`keep::asks_before_unload`).
        fn asks_before_unload(&self) -> bool {
            let any = solidcraft_ui_egui::documents::any_dirty(&self.app);
            let prefs = &self.app.preferences;
            keep::asks_before_unload(self.launch.persists(), prefs.keep_unsaved_in_browser, prefs.keep_unsaved_also_asks, any, self.all_kept)
        }

        /// Whether the shell already has the on-demand face the live language needs.
        fn script_font_ready(&self) -> bool {
            match solidcraft_ui_egui::fonts::web_script_font_kind(solidcraft_ui_text::effective_language(&self.app.preferences.language)) {
                Some("zh") => self.chinese_bytes.is_some() && self.chinese_kind == Some("zh"),
                Some("zh-TW") => self.chinese_bytes.is_some() && self.chinese_kind == Some("zh-TW"),
                Some("ja") => self.cjk_bytes.is_some(),
                Some("ko") => self.korean_bytes.is_some(),
                Some("fa") => self.persian_bytes.is_some(),
                _ => true,
            }
        }

        /// Fetch and install a script font when a language needs one. If that fails, this
        /// session falls back to English (no tofu); the saved language preference is kept.
        fn tick_font(&mut self, ctx: &egui::Context) {
            let done = std::mem::take(&mut *self.font_result.borrow_mut());
            for (kind, res) in done {
                let installed = match res {
                    Ok((path, bytes)) => {
                        let installed = match kind {
                            "zh" | "zh-TW" => {
                                self.chinese_bytes = Some(bytes);
                                self.chinese_kind = Some(kind);
                                true
                            }
                            "ko" => {
                                self.korean_bytes = Some(bytes);
                                true
                            }
                            "fa" => {
                                let language = solidcraft_ui_text::effective_language(&self.app.preferences.language);
                                if solidcraft_ui_egui::fonts::install_web_arabic_font(ctx, bytes.clone(), language) {
                                    self.persian_bytes = Some(bytes);
                                    true
                                } else {
                                    log::warn!("Persian interface font does not cover Persian letters: {path}");
                                    false
                                }
                            }
                            "ja" => {
                                solidcraft_engine::sketch::fallback::provide_web_font(
                                    solidcraft_engine::sketch::fallback::WebFont::Japanese,
                                    bytes.clone(),
                                );
                                self.cjk_bytes = Some(bytes);
                                true
                            }
                            _ => {
                                log::warn!("unrecognized script font kind: {kind}");
                                false
                            }
                        };
                        if installed {
                            log::info!("loaded web script font from {path}");
                        }
                        installed
                    }
                    Err(err) => {
                        log::warn!("failed to fetch script font {kind}: {err}");
                        if kind == "ja" {
                            solidcraft_engine::sketch::fallback::web_font_failed(solidcraft_engine::sketch::fallback::WebFont::Japanese);
                        }
                        false
                    }
                };
                let effective = solidcraft_ui_text::effective_language(&self.app.preferences.language);
                if !installed && effective == kind {
                    log::warn!("script font unavailable; showing English for this session");
                }
                self.font.finished_for(kind, installed, &mut self.app.preferences.language);
                self.apply_fonts(ctx);
                ctx.request_repaint();
            }
            let ready = self.script_font_ready();
            let effective = solidcraft_ui_text::effective_language(&self.app.preferences.language);
            if self.font.tick(&mut self.app.preferences.language, ready) {
                self.fetch_font(ctx, solidcraft_ui_egui::fonts::web_script_font_kind(effective).unwrap_or("ja"));
            }
            // The CJK face leads only a CJK UI: its Cyrillic glyphs are full-width, so switching
            // to Ukrainian (or English) must put the Latin face back in front.
            if solidcraft_ui_text::effective_language(&self.app.preferences.language) != self.font_language {
                self.apply_fonts(ctx);
            }
        }

        /// Set up the UI fonts for the live language, keeping fetched script fonts as fallbacks
        /// (Chinese leads a Chinese UI, Korean a Korean one; see
        /// [`solidcraft_ui_egui::fonts::install_web_script_fonts`]).
        fn apply_fonts(&mut self, ctx: &egui::Context) {
            let effective = solidcraft_ui_text::effective_language(&self.app.preferences.language);
            if self.cjk_bytes.is_none() && self.chinese_bytes.is_none() && self.korean_bytes.is_none() {
                solidcraft_ui_egui::fonts::setup_fonts(ctx);
            } else {
                solidcraft_ui_egui::fonts::install_web_script_fonts(
                    ctx,
                    self.cjk_bytes.clone(),
                    self.chinese_bytes.clone(),
                    self.korean_bytes.clone(),
                    effective,
                );
            }
            if let Some(bytes) = self.persian_bytes.clone() {
                solidcraft_ui_egui::fonts::install_web_arabic_font(ctx, bytes, effective);
            }
            self.font_language = effective.to_owned();
        }

        /// CJK text on screen with no Japanese font yet (an English UI showing a Japanese name), or a
        /// drawing's text waiting for one: fetch the Japanese font, so the text does not stay tofu (#720).
        fn watch_text_for_font(&mut self, ctx: &egui::Context) {
            let japanese = solidcraft_engine::sketch::fallback::web_fonts_wanted().contains(&solidcraft_engine::sketch::fallback::WebFont::Japanese);
            let wanted = solidcraft_ui_egui::ui_kit::type_face::painted_cjk(ctx) || japanese;
            if self.font.watching_text() && wanted && self.font.text_needs_font() {
                self.fetch_font(ctx, "ja");
            }
        }

        fn fetch_font(&mut self, ctx: &egui::Context, kind: &'static str) {
            let path = match kind {
                "zh" => CHINESE_SC_FONT_PATH,
                "zh-TW" => CHINESE_TC_FONT_PATH,
                "ko" => KOREAN_FONT_PATH,
                "fa" => PERSIAN_FONT_PATH,
                _ => JAPANESE_FONT_PATH,
            };
            let slot = self.font_result.clone();
            let ctx = ctx.clone();
            let path = path.to_owned();
            wasm_bindgen_futures::spawn_local(async move {
                let res = fetch_font_bytes(&path).await.map(|bytes| (path, bytes));
                slot.borrow_mut().push((kind, res));
                ctx.request_repaint();
            });
        }

        /// The other fonts a drawing's text waits for (Arabic, Chinese, Korean): each fetched once,
        /// and handed to the text when it comes. Japanese comes with the interface's CJK font.
        fn fetch_drawing_fonts(&mut self, ctx: &egui::Context) {
            use solidcraft_engine::sketch::fallback::{self, WebFont};
            for (font, res) in self.drawing_fonts_done.borrow_mut().drain(..) {
                match res {
                    Ok(bytes) => fallback::provide_web_font(font, bytes),
                    Err(err) => {
                        log::warn!("failed to fetch the drawing font {}/{}: {err}", crate::FONTS, font.file());
                        fallback::web_font_failed(font);
                    }
                }
                ctx.request_repaint();
            }
            for font in fallback::web_fonts_wanted() {
                if font == WebFont::Japanese || !self.drawing_fonts_asked.insert(font) {
                    continue;
                }
                let (done, ctx) = (self.drawing_fonts_done.clone(), ctx.clone());
                wasm_bindgen_futures::spawn_local(async move {
                    let res = fetch_font_bytes(&format!("./{}/{}", crate::FONTS, font.file())).await;
                    done.borrow_mut().push((font, res));
                    ctx.request_repaint();
                });
            }
        }
    }

    impl eframe::App for Shell {
        fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            if self.pipelines_pending.get() {
                return;
            }
            // First: what the browser did with the last right-click (#20011, #21229). A browser may
            // take a right-click for itself and open its own menu; the app then closes or skips
            // its own menu once.
            self.app.menu.browser_menu = self.mouse_buttons.borrow_mut().take_menu();
            // First: a language another tab chose fetches its font this frame.
            self.load_other_tabs_prefs();
            self.tick_font(ctx);
            self.fetch_drawing_fonts(ctx);
            self.app.logic(ctx);
            self.form_check_worker.poll(ctx);
            self.ahead_worker.poll();
            self.api.poll();
            self.space_mouse.logic(&mut self.app, ctx);
            self.files_tick(ctx);
            self.store_view_memory();
            self.store_loading_tone(ctx);
            self.files.suppress_recovery_after_leave.set(crate::suppress_recovery_after_leave(&self.app.preferences));
            UNSAVED.with(|u| u.set(self.asks_before_unload()));
            DESIGN_SHOWN.with(|d| d.set(solidcraft_ui_egui::toolbar::design_shown(&self.app)));
        }
        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            // Draw nothing until the pipelines are made (`pipelines_made`): egui treats the page as
            // a hidden tab, which paints nothing and keeps the input for the first frame.
            if self.pipelines_pending.get() {
                raw.viewports.entry(egui::ViewportId::ROOT).or_default().occluded = Some(true);
                return;
            }
            // First, so everything after sees the buttons the browser holds.
            crate::mouse_buttons::reconcile(&self.mouse_buttons, ctx, raw);
            // Match named and unnamed pen mirrors before duplicate-press recovery runs.
            let input = std::mem::take(&mut *self.pointer_stream.borrow_mut());
            let pen_touches = self.app.pointers.pen_touch_ids(&input, &raw.events);
            // The browser's buttons are already right: a focus move inside the page lets go of none.
            solidcraft_ui_egui::window_chrome::release_stale_input_with_tracked_buttons_and_pen_touches(ctx, raw, &pen_touches);
            let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
            if let Some(delay) = self.wheel_gestures.update(raw, now, self.app.preferences.browser_scroll_wheel) {
                ctx.request_repaint_after(delay);
            }
            let samples = std::mem::take(&mut *self.wheel_samples.borrow_mut());
            solidcraft_ui_egui::wheel_hint::feed(&mut self.app, ctx, &samples);
            if self.launch.persists() {
                let theme = solidcraft_ui_egui::prefs::theme_drop_target(&self.app, ctx);
                files::take_drops(&self.files, raw, theme);
            } else {
                raw.dropped_files.clear();
            }
            // Before the app's own hook, which adds the control channel's events.
            self.space_mouse.raw_input_hook(ctx, self.app.preferences.space_mouse_enabled, raw);
            self.app.raw_input_hook_with_input(ctx, raw, input);
        }
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            self.linked.tick(&mut self.app, ui.ctx());
            self.meshes.tick(&mut self.app, ui.ctx(), self.launch.persists());
            self.restored();
            UNSAVED.with(|u| u.set(self.asks_before_unload()));
            if self.launch.embed {
                ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Chrome).edge("embed_header", ui_kit::Edge::Top).show(ui, |ui| {
                    if ui_kit::button(ui, solidcraft_ui_egui::tr!("web.open_full"), ui_kit::Button::Normal).clicked()
                        && let (Some(window), Some(url)) = (web_sys::window(), &self.full_url)
                    {
                        let _ = window.open_with_url_and_target_and_features(url, "_blank", "noopener");
                    }
                });
            }
            self.app.ui(ui);
            self.app.retain_view_pictures(frame.wgpu_render_state());
            self.files.suppress_recovery_after_leave.set(crate::suppress_recovery_after_leave(&self.app.preferences));
            let ctx = ui.ctx().clone();
            self.restore_form(&ctx);
            if self.launch.persists() {
                self.file_panel(&ctx);
                self.server_panel(&ctx);
                self.recovery_prompt(&ctx);
                self.keep_prompt(&ctx);
            }
            self.watch_text_for_font(&ctx);
            self.store_prefs(&ctx);
        }
        #[cfg(target_arch = "wasm32")]
        fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
            Some(&mut *self)
        }
        fn persist_egui_memory(&self) -> bool {
            // eframe keeps this under one fixed key: only stable uses it, so a pre-release never rewrites it.
            self.launch.persists() && crate::channel::current().is_empty()
        }
        fn save(&mut self, storage: &mut dyn eframe::Storage) {
            if !self.launch.persists() {
                return;
            }
            let stored_now = storage.get_string(&crate::prefs_key());
            let Some(prefs) = self.persisted_prefs(|| Ok(stored_now.clone())) else { return };
            let (merged, dropped) =
                solidcraft_ui_egui::prefs::merge_concurrent_prefs_counted(self.prefs_writer.written.as_deref(), &prefs, stored_now.as_deref());
            let need_write = stored_now.as_deref() != Some(merged.as_str());
            if need_write {
                let stored = web_sys::window().and_then(|w| w.local_storage().ok().flatten()).map(|s| s.set_item(&crate::prefs_key(), &merged));
                if !matches!(stored, Some(Ok(()))) {
                    log::warn!("settings: the browser's storage did not take them; they are saved again later");
                    self.prefs_writer.refused();
                    return;
                }
                self.warn_dropped_libraries(dropped);
            }
            let reloaded = merged == prefs || self.reload_merged_prefs(&merged);
            self.prefs_writer.record_after_merge(prefs, merged, need_write, reloaded);
            #[cfg(feature = "usage-stats")]
            storage.set_string(&crate::channel::key(solidcraft_ui_egui::usage_stats::STORAGE_KEY), self.app.usage_stats_for_storage());
        }
    }

    fn query() -> String {
        web_sys::window().and_then(|w| w.location().search().ok()).unwrap_or_default()
    }

    /// Where `?webgl` is remembered. The installed app starts from its manifest's start URL, which
    /// has no query, so the choice has to outlive the page it was made on.
    const WEBGL_KEY: &str = "solidcraft.webgl"; // stored under crate::channel::key

    /// Render with WebGL2: asked for now (`?webgl`, remembered) or before (until `?webgpu`).
    fn webgl() -> bool {
        let storage = crate::Launch::parse(&query()).persists().then(|| web_sys::window().and_then(|w| w.local_storage().ok().flatten())).flatten();
        let q = query();
        if crate::query_flag(&q, "webgl") {
            if let Some(s) = &storage {
                let _ = s.set_item(&crate::channel::key(WEBGL_KEY), "1");
            }
            return true;
        }
        if crate::query_flag(&q, "webgpu") {
            if let Some(s) = &storage {
                let _ = s.remove_item(&crate::channel::key(WEBGL_KEY));
            }
            return false;
        }
        storage.and_then(|s| s.get_item(&crate::channel::key(WEBGL_KEY)).ok().flatten()).is_some()
    }

    /// Install the GPU viewport the desktop's way: the scene is drawn offscreen with its own depth
    /// buffer and the saved anti-aliasing, then copied into egui's pass, which has neither. Drawn
    /// straight into egui's pass, the view was 1x whatever Graphics said (#11622).
    ///
    /// The sample count follows the desktop's rule (`gpu::scene_samples`): the saved choice where
    /// the browser's device draws it, else the supported default. WebGL draws 1x, as desktop
    /// OpenGL does. eframe's web painter has no stencil buffer.
    fn install_viewport(app: &mut SolveApp, rs: &eframe::egui_wgpu::RenderState) {
        // The window device's lost flag, for the panels and pictures drawn on it; eframe's web
        // painter draws egui 1x.
        solidcraft_ui_egui::gpu::watch_window(rs, 1);
        let backend = rs.adapter.get_info().backend;
        let depth = eframe::egui_wgpu::depth_format_from_bits(DEPTH_BITS, 0);
        let supported = solidcraft_ui_egui::gpu::supported_msaa_samples(&rs.adapter, &rs.device, rs.target_format, depth);
        let requested = solidcraft_ui_egui::gpu::scene_samples(backend, app.preferences.msaa, &supported);
        let drawn = app.set_wgpu_split(rs, DEPTH_BITS, 0, requested);
        // The scene's counts (with its depth buffer), less those WebGL would draw at 1x.
        app.msaa_supported = solidcraft_ui_egui::gpu::scene_sample_choices(backend, supported);
        app.msaa_at_setup = Some(app.preferences.msaa);
        log::info!("SolidCraft graphics: {backend:?}, MSAA {drawn}x (saved {}x)", app.preferences.msaa);
    }

    /// Ready when the browser has made the pipelines asked for so far; it never blocks the page.
    ///
    /// Safari compiles them in order in its GPU process, and a call that waits for that process,
    /// as setting up the canvas for the first frame does, gives up after 15 s with nothing.
    /// Popping an error scope takes its turn in the same order. On WebGL it is ready at once.
    fn pipelines_made(device: &eframe::wgpu::Device) -> impl std::future::Future<Output = ()> + use<> {
        let made = device.push_error_scope(eframe::wgpu::ErrorFilter::Validation).pop();
        async move {
            made.await;
        }
    }

    /// Fetch font bytes asynchronously through the browser.
    async fn fetch_font_bytes(url: &str) -> Result<Vec<u8>, String> {
        let window = web_sys::window().ok_or("no window")?;
        let resp_val = wasm_bindgen_futures::JsFuture::from(window.fetch_with_str(url)).await.map_err(|e| format!("{e:?}"))?;
        let resp: web_sys::Response = resp_val.dyn_into().map_err(|_| "response cast failed")?;
        if !resp.ok() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let ab_val = wasm_bindgen_futures::JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?).await.map_err(|e| format!("{e:?}"))?;
        let uint8_arr = js_sys::Uint8Array::new(&ab_val);
        Ok(uint8_arr.to_vec())
    }

    pub fn start() {
        eframe::WebLogger::init(log::LevelFilter::Info).ok();
        solidcraft_ui_egui::i18n::install();
        solidcraft_look::install_tables();
        solidcraft_ui_egui::workspace::install_tabs();
        solidcraft_ui_egui::navigation_slots::install();
        wasm_bindgen_futures::spawn_local(async {
            let Some(window) = web_sys::window() else { return };
            let launch = crate::Launch::parse(&query());
            if launch.persists() {
                ask_before_unload(&window);
            }
            leave_browser_keys_to_the_browser(&window);
            keep_ctrl_w_for_the_design(&window);
            let Some(document) = window.document() else { return };
            let Some(canvas) = document.get_element_by_id(CANVAS_ID).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok()) else {
                log::error!("missing <canvas id=\"{CANVAS_ID}\">");
                return;
            };
            // The window's pass (egui's) has no depth buffer: the scene has its own
            // (`install_viewport`).
            let mut options = eframe::WebOptions { depth_buffer: 0, ..Default::default() };
            if let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
                if webgl() {
                    create.instance_descriptor.backends = eframe::wgpu::Backends::GL;
                }
                // Indirect draws that start at an instance, where the browser has them: instanced
                // meshes are drawn a call per pipeline (`solidcraft_viewport_gpu::INDIRECT_DRAWS`).
                let base = create.device_descriptor.clone();
                create.device_descriptor = std::sync::Arc::new(move |adapter| {
                    let mut d = solidcraft_viewport_gpu::window_device_request(adapter, base(adapter));
                    d.required_features |= adapter.features() & eframe::wgpu::Features::INDIRECT_FIRST_INSTANCE;
                    d
                });
            }
            let mouse_canvas = canvas.clone();
            // The app's pipelines are asked for as it is created, below; the first frame waits for them.
            let pipelines_pending = Rc::new(std::cell::Cell::new(false));
            let pending = pipelines_pending.clone();
            let made = Rc::new(std::cell::RefCell::new(None));
            let making = made.clone();
            let runner = eframe::WebRunner::new();
            let result = runner
                .start(
                    canvas,
                    options,
                    Box::new(move |cc| {
                        solidcraft_ui_egui::install_logic_input_guard(&cc.egui_ctx);
                        solidcraft_ui_egui::revision_dialog::set_local_offset_source(crate::browser_zone_offset);
                        solidcraft_ui_egui::fonts::setup_fonts(&cc.egui_ctx);
                        let files = Rc::new(Files::default());
                        let (panel, opener, saver, shown) = (files.clone(), files.clone(), files.clone(), files.clone());
                        let (many_panel, many_opener) = (files.clone(), files.clone());
                        let (restorable, restorer, writer) = (files.clone(), files.clone(), files.clone());
                        // The saving design's own files, which the browser's storage may replace.
                        let own = std::rc::Rc::<std::cell::RefCell<Vec<String>>>::default();
                        let mut services = if !launch.persists() { Services::default() } else { Services {
                            save_dialog_own: own.clone(),
                            // Open shows the browser's open dialog for a design where it has one
                            // (the file keeps its handle, so Save writes back to it), else the
                            // browser's files window. A command that reads another kind of file
                            // (Insert DXF or SVG, an image, a mesh, settings) gets a file dialog
                            // offering that kind, and runs on the picked file.
                            pick_open: Some(Box::new(move |filters: &[solidcraft_ui_egui::OpenFilter]| {
                                // The browser offers the files of every group the command names: its
                                // dialog has one list of types, not a filter per kind of file.
                                let offered = solidcraft_ui_egui::OpenFilter::every(filters);
                                let exts: Vec<&str> = offered.iter().map(String::as_str).collect();
                                // On a SolidCraft server, a design opens from the server's files
                                // window, which also leads to the computer and the browser's files.
                                if opener.server.available() && disk::opens_design(&exts) {
                                    opener.server.panel.set(true);
                                    crate::server::refresh(&opener);
                                    return Box::pin(std::future::ready(None));
                                }
                                match disk::open_route(disk::supported(), &exts) {
                                    disk::OpenRoute::Disk => Box::pin(disk::pick_open(&opener)),
                                    disk::OpenRoute::Upload => Box::pin(files::pick_upload(&opener, &exts)),
                                    disk::OpenRoute::Panel => {
                                        panel.panel.set(true);
                                        Box::pin(std::future::ready(None))
                                    }
                                }
                            })),
                            // Insert Mesh: the same kinds of file, and the dialog allows several.
                            pick_open_many: Some(Box::new(move |filters: &[solidcraft_ui_egui::OpenFilter]| {
                                let offered = solidcraft_ui_egui::OpenFilter::every(filters);
                                let exts: Vec<&str> = offered.iter().map(String::as_str).collect();
                                match disk::open_route(disk::supported(), &exts) {
                                    disk::OpenRoute::Disk => {
                                        let opener = many_opener.clone();
                                        Box::pin(async move { disk::pick_open(&opener).await.into_iter().collect() })
                                    }
                                    disk::OpenRoute::Upload => Box::pin(files::pick_uploads(&many_opener, &exts)),
                                    disk::OpenRoute::Panel => {
                                        many_panel.panel.set(true);
                                        Box::pin(std::future::ready(Vec::new()))
                                    }
                                }
                            })),
                            // A design is saved to a file the user picks, or kept in the browser
                            // where the browser can't pick one; everything else is downloaded.
                            pick_save: Some(Box::new(move |name: &str, exts: &[&str]| {
                                let design = exts.contains(&solidcraft_engine::io::DESIGN_EXT) || exts.contains(&solidcraft_engine::io::DRAWING_EXT);
                                // On a SolidCraft server, a design is saved there, by its name.
                                if exts.contains(&solidcraft_engine::io::DESIGN_EXT) && saver.server.available() {
                                    return Box::pin(crate::server::pick_save(&saver, name));
                                }
                                match disk::save_target(disk::supported(), design) {
                                    SaveTarget::Disk => Box::pin(disk::pick_save(&saver, name)),
                                    SaveTarget::Browser => {
                                        saver.say("This browser saves designs in browser storage. File > Download design makes a copy on your computer.", false);
                                        let (files, name, own) = (saver.clone(), name.to_string(), own.borrow().clone());
                                        Box::pin(async move {
                                            let path = files::unused_save_path(&files, &name, &own).await;
                                            path.map_err(|e| files.say(format!("save: {e}"), true)).ok()
                                        })
                                    }
                                    SaveTarget::Download => Box::pin(std::future::ready(Some(format!("{}{name}", files::DOWNLOADS)))),
                                }
                            })),
                            persist_design: Some(Box::new(move |path, bytes| files::persist_design(&writer, path, bytes))),
                            // A recent design on the disk, from an earlier session, opens by asking
                            // the browser for its remembered file.
                            can_restore: Some(Box::new(move |path: &str| {
                                disk::parse(path).is_some_and(|(id, _)| restorable.disk_known.borrow().contains(id))
                            })),
                            restore_file: Some(Box::new(move |path: &str| disk::restore(&restorer, path, None))),
                            download_design: Some(Box::new(files::download)),
                            open_bytes: Some(Box::new(files::open_in_tab)),
                            easyprint_upload: Some(std::sync::Arc::new(crate::easyprint::upload)),
                            tickets_http: Some(std::sync::Arc::new(crate::tickets::http)),
                            ticket_secrets: Some(std::sync::Arc::new(crate::tickets::BrowserSecrets)),
                            browser_files: Some(Box::new(move || shown.panel.set(true))),
                            install_app: Some(crate::install::service(&cc.egui_ctx)),
                            #[cfg(feature = "usage-stats")]
                            usage_http: Some(std::sync::Arc::new(crate::usage::post)),
                            ..Default::default()
                        }};
                        services.browser_safari = crate::install::safari();
                        // Thumbnails of saves and start-page cards.
                        solidcraft_ui_egui::gpu::install_cpu_picture_renderer();
                        let (sender, receiver) = std::sync::mpsc::channel();
                        let form_check_worker = Rc::new(crate::form_check_worker::FormCheckWorker::default());
                        let ahead_worker = Rc::new(crate::ahead_worker::AheadWorker::new(&cc.egui_ctx));
                        let mut app = SolveApp::new(Session::default(), services)
                            .with_control(receiver)
                            .with_browser_form_check(form_check_worker.clone())
                            .with_browser_ahead(ahead_worker.clone());
                        app.embedded = launch.embed;
                        app.embed_editor = launch.editor;
                        // Listening before reading: settings another tab writes from now on are
                        // newer than those read here.
                        let other_tab_prefs = PrefsInbox::default();
                        if launch.persists() {
                            hear_settings_from_other_tabs(&window, &cc.egui_ctx, other_tab_prefs.clone());
                        }
                        if launch.persists() && let Some(p) = cc.storage.and_then(|s| solidcraft_ui_egui::prefs::stored(|k| s.get_string(&crate::channel::key(k)))) {
                            app.load_prefs(&p);
                        }
                        // Before any design opens: it may get its remembered views back (#23271).
                        if launch.persists() {
                            let saved = window.local_storage().ok().flatten().and_then(|s| s.get_item(&crate::view_memory_key()).ok().flatten());
                            solidcraft_ui_egui::documents::use_host_view_memory(&mut app, saved.as_deref());
                        }
                        if launch.persists() {
                            files::start(&files, crate::suppress_recovery_after_leave(&app.preferences));
                            // Served by `solidcraft-cli serve`: its data folder too.
                            crate::server::detect(&files);
                            give_up_autosave_on_leave(&window, files.clone());
                        }
                        #[cfg(feature = "usage-stats")]
                        if launch.persists() {
                            let key = crate::channel::key(solidcraft_ui_egui::usage_stats::STORAGE_KEY);
                            app.load_usage_stats(cc.storage.and_then(|s| s.get_string(&key)).as_deref());
                        }
                        if let Some(rs) = &cc.wgpu_render_state {
                            install_viewport(&mut app, rs);
                            pending.set(true);
                            *making.borrow_mut() = Some((pipelines_made(&rs.device), cc.egui_ctx.clone()));
                        }
                        if launch.open.is_none() && crate::query_flag(&query(), "sample") {
                            if let Err(e) = app.session.run_script(&solidcraft_engine::sample::script()) {
                                app.set_status(format!("sample: {e}"), true);
                            }
                            app.session.doc_mut().name = "Sample Plate".into();
                            app.session.mark_saved();
                        }
                        if launch.open.is_none() && !crate::query_flag(&query(), "sample") {
                            // The empty design takes Units of new designs (#1205). The sample
                            // part is built in millimetres and is left that way.
                            solidcraft_ui_egui::prefs::apply_new_design(&mut app);
                            if app.preferences.home_on_launch(false, false, false) {
                                let rev = app.session.revision;
                                app.home.show(rev);
                            }
                        }
                        let mouse_buttons = crate::mouse_buttons::install(&window, &mouse_canvas, &cc.egui_ctx);
                        let pointer_stream = crate::pointer_stream::install(&window, &mouse_canvas, &cc.egui_ctx);
                        crate::pen_detection::install(&mut app, &window, &cc.egui_ctx);
                        let wheel_samples = crate::wheel_samples::install(&window);
                        crate::unnamed_keys::install(&window);
                        let api = Api::install(sender, cc.egui_ctx.clone()).map_err(|e| format!("SolidCraft browser API: {e:?}"))?;
                        let font_language = app.preferences.language.clone();
                        let linked = crate::linked::Download::start(launch.open.as_deref(), &cc.egui_ctx);
                        let full_url = window.location().href().ok().and_then(|value| url::Url::parse(&value).ok()).map(|url| launch.full_app_url(url));
                        Ok(Box::new(Shell {
                            app,
                            launch,
                            linked,
                            meshes: Default::default(),
                            full_url,
                            api,
                            form_check_worker,
                            ahead_worker,
                            files,
                            autosaved_at: f64::NEG_INFINITY,
                            autosave_removal_failed_at: None,
                            autosaved: None,
                            autosave_pending: None,
                            autosave_exists: false,
                            autosave_discard: false,
                            renaming: None,
                            rename_pending: Vec::new(),
                            rename_focus: false,
                            recents_synced: false,
                            recents_checked: Vec::new(),
                            font: Default::default(),
                            font_result: Default::default(),
                            cjk_bytes: None,
                            chinese_bytes: None,
                            chinese_kind: None,
                            korean_bytes: None,
                            persian_bytes: None,
                            font_language,
                            drawing_fonts_asked: Default::default(),
                            drawing_fonts_done: Default::default(),
                            space_mouse: SpaceMouse::default(),
                            wheel_gestures: solidcraft_ui_egui::WebWheelGestures::default(),
                            wheel_samples,
                            mouse_buttons,
                            pointer_stream,
                            prefs_writer: crate::PrefsWriter::default(),
                            recent_seen: Vec::new(),
                            prefs_warning: None,
                            other_tab_prefs,
                            keep_track: Default::default(),
                            all_kept: false,
                            restoring: None,
                            form_restoring: None,
                            loading_tone: None,
                            pipelines_pending: pending,
                        }))
                    }),
                )
                .await;
            if result.is_ok()
                && crate::Launch::parse(&query()).persists()
                && let Some(window) = web_sys::window()
            {
                keep_when_hidden(&window, &runner);
            }
            let making = made.borrow_mut().take();
            if result.is_ok()
                && let Some((made, ctx)) = making
            {
                made.await;
                pipelines_pending.set(false);
                ctx.request_repaint();
            }
            if let Some(el) = document.get_element_by_id(LOADING_ID) {
                match result {
                    Ok(()) => dismiss_loading(el),
                    Err(e) => {
                        el.set_inner_html(&format!("<p>SolidCraft failed to start: {e:?}</p><p>A browser with WebGPU or WebGL2 is required.</p>"))
                    }
                }
            }
        });
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    // The command families that live in crates of their own, before the first command lookup.
    solidcraft_engine_app::install();
    // The commit, build date and evaluation source, stamped by this crate's build script, not the
    // library crates'.
    solidcraft_engine::io::set_source_commit(env!("SOLIDCRAFT_COMMIT"));
    solidcraft_engine::io::set_evaluation_source(env!("SOLIDCRAFT_EVALUATION_SOURCE"));
    solidcraft_ui_egui::help::set_build(env!("SOLIDCRAFT_SHORT_COMMIT"), env!("SOLIDCRAFT_BUILD_DATE"));
    // The kernel's fix set, named to solidcore-ops before any call runs on it.
    solidcraft_engine::kernel::start();
    // Each design's work runs with its own "Certify geometry" (tests and the rig, which never
    // ask, always certify).
    solidcraft_engine::kernel::rigor::follow_designs();
    // The same wasm runs the Forms compute worker (`compute-worker.js` starts it in a worker): there
    // it answers the page's checks, previews and transforms, with no window, UI or GPU.
    if compute_worker::start() {
        return;
    }
    // The page shows an import once its parts are read, as the desktop does, and the window runs
    // SMLib's check of them and their heal between frames (the desktop runs them on a thread).
    // Not in a worker: it has no frames to run them in.
    solidcraft_engine::kernel::ImportChecks::defer_on_this_thread(true);
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    solidcraft_engine::note!("solidcraft-web only runs in the browser: build it with `trunk build --release` in apps/solidcraft-web");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_files_choose_the_name_and_loader_from_the_url_path() {
        for (url, name, extension) in [
            ("https://x/y/bracket.STEP?raw=1", "bracket", "step"),
            ("https://x/arm.sc", "arm", "sc"),
            ("https://x/arm.solidcraft", "arm", "solidcraft"),
            ("https://x/part.igs#frag", "part", "igs"),
            ("https://x/part", "part", "sc"),
            ("https://x/part.unknown?name=part.step", "part.unknown", "sc"),
            ("https://x/part.stpZ", "part", "stpz"),
            ("https://x/part.step.gz", "part", "step.gz"),
            ("https://x/y/Part.v2.STP.GZ?raw=1", "Part.v2", "stp.gz"),
            ("https://x/archiv.gz", "archiv.gz", "sc"),
            ("https://x/.step.gz", ".step.gz", "sc"),
            ("https://x/part.prt.3", "part.prt.3", "sc"),
        ] {
            assert_eq!(linked_file(&url::Url::parse(url).unwrap()), (name.into(), extension.into()));
        }
    }

    #[test]
    fn linked_import_errors_reach_the_status() {
        for path in ["/linked/part.igs", "/linked/part.stl"] {
            let reply = serde_json::json!({"ok": false, "error": "invalid imported data"});
            assert_eq!(linked_open_error(&reply, path).as_deref(), Some("Could not open design link: invalid imported data"));
            assert!(linked_open_error(&serde_json::json!({"ok": false, "error": "cancelled"}), path).is_none());
            assert!(linked_open_error(&serde_json::json!({"ok": true}), path).is_none());
        }
        assert_eq!(
            linked_open_error(&serde_json::Value::Null, "/linked/part.igs").as_deref(),
            Some("Could not open design link: the file could not be opened")
        );
        assert_eq!(
            linked_open_error(&serde_json::Value::Null, "/linked/part.sc").as_deref(),
            Some("Could not open design link: the downloaded file is not a valid SolidCraft design")
        );
    }

    #[test]
    fn linked_synchronous_imports_are_clean_named_copies() {
        let dir = std::env::temp_dir().join(format!("sc-linked-clean-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path_buf = dir.join("a_b.stl");
        let path = path_buf.to_str().unwrap();
        let bytes =
            b"solid triangle\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid triangle\n";
        solidcraft_engine::io::vfs::write(path, bytes).unwrap();
        let mut app = solidcraft_ui_egui::SolveApp::new(solidcraft_engine_app::session(), Default::default());
        app.open_linked_path_with(path, &Default::default(), "a/b".into()).unwrap();
        assert_eq!(app.session.doc.name, "a/b");
        assert!(app.session.path.is_none());
        assert!(!app.session.is_dirty());
        app.session.doc_mut().name = "edited".into();
        assert!(app.session.is_dirty());
        let _ = solidcraft_engine::io::vfs::remove(path);
    }

    #[test]
    fn linked_synchronous_reuse_keeps_unsaved_edits() {
        let dir = std::env::temp_dir().join(format!("sc-linked-reuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path_buf = dir.join("reused.sc");
        let path = path_buf.to_str().unwrap();
        solidcraft_engine::io::vfs::write(path, &[]).unwrap();
        let mut app = solidcraft_ui_egui::SolveApp::new(solidcraft_engine_app::session(), Default::default());
        app.session.path = Some(path.into());
        app.session.doc_mut().name = "unsaved edits".into();
        assert!(app.session.is_dirty());
        app.open_linked_path_with(path, &Default::default(), "replacement".into()).unwrap();
        assert_eq!(app.session.doc.name, "unsaved edits");
        assert!(app.session.is_dirty());
        assert_eq!(app.session.path.as_deref(), Some(path));
        let _ = solidcraft_engine::io::vfs::remove(path);
    }

    /// The frames that compare the settings: those with input, the frame after each, and every
    /// frame after a save that changed them; not a run of pointer motion. A setting recorded a
    /// frame after the click that made it (as recent colours are) is still saved in that frame,
    /// with only pointer motion in it.
    #[test]
    fn a_setting_recorded_a_frame_late_is_saved_on_the_next_motion_frame() {
        let mut writer = PrefsWriter::default();
        let mut stored = Vec::new();
        // Each frame: whether it had only pointer motion, and the settings as the app holds them.
        let frames = [(true, "a"), (false, "a"), (true, "b"), (true, "b"), (true, "b"), (true, "c"), (false, "c"), (true, "c")];
        let mut compared = Vec::new();
        for (motion_only, prefs) in frames {
            let due = writer.due(motion_only);
            compared.push(due);
            if due && let Some(written) = writer.take(prefs.to_string()) {
                stored.push(written);
            }
        }
        // The first frame is motion only and nothing went before it; the click (frame 2) writes
        // "a"; frame 3 follows it and writes the late "b"; frame 4 follows that changed save and
        // finds nothing new; frame 5 is skipped. "c", changed with nothing but motion and no
        // input since, waits for the next frame with input (frame 7), as eframe's save would.
        assert_eq!(compared, [false, true, true, true, false, false, true, true]);
        assert_eq!(stored, ["a", "b", "c"]);
        // A refused write is tried again in the next frame, motion or not.
        writer.refused();
        assert!(writer.due(true));
        assert_eq!(writer.take("c".to_string()).as_deref(), Some("c"));
    }

    /// Only a frame with nothing but pointer motion (or the pointer leaving) counts as one; a
    /// button, a key or a zoom doesn't, also among motion in the same frame.
    #[test]
    fn only_pointer_motion_skips_the_settings_save() {
        use egui::{Event, Modifiers, PointerButton, Pos2, Vec2};
        let motion = [Event::PointerMoved(Pos2::new(1.0, 2.0)), Event::MouseMoved(Vec2::new(3.0, 4.0)), Event::PointerGone];
        assert!(motion.iter().all(pointer_motion_only));
        let press = Event::PointerButton { pos: Pos2::ZERO, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE };
        assert!(!pointer_motion_only(&press), "a drag's release saves");
        assert!(!pointer_motion_only(&Event::Text("a".into())));
        assert!(!pointer_motion_only(&Event::Zoom(1.1)));
        let frame = [Event::PointerMoved(Pos2::ZERO), press];
        assert!(!frame.iter().all(pointer_motion_only), "motion with a release in the same frame saves");
    }

    #[test]
    fn link_query_decodes_once_and_embed_disables_persistence() {
        assert!(!query_flag("?open=https://example.org/webgl?sample", "webgl"));
        assert!(!query_flag("?open=https://example.org/webgl?sample", "sample"));
        assert!(query_flag("?embed&webgl", "webgl"));
        let launch = Launch::parse("?embed&open=https%3A%2F%2Fexample.org%2Farm.solidcraft%3Fx%3Da%2520b%26y%3D1");
        assert_eq!(launch.open.as_deref(), Some("https://example.org/arm.solidcraft?x=a%20b&y=1"));
        assert!(launch.embed);
        assert!(!launch.persists());
        assert!(!Launch::parse("?embed").embed);
        assert!(!Launch::parse("?other=embed&reopen=https://example.org").embed);
        assert!(Launch::parse("?open=https://example.org/a").persists());
        assert_eq!(Launch::parse("?open=first&open=second").open.as_deref(), Some("first"));
        let launch = Launch::parse("?embed&open=/dutchman/jobs/abc/part.solidcraft%3Fx%3Da%2520b");
        assert!(launch.embed);
        assert!(!launch.persists());
        let page = url::Url::parse("http://solidcraft.io/?embed#view").expect("synthetic page");
        let full = url::Url::parse(&launch.full_app_url(page)).expect("full app URL");
        let reopened = Launch::parse(full.query().unwrap_or_default());
        assert_eq!(reopened.open, launch.open);
        assert_eq!(reopened.open.as_deref(), Some("/dutchman/jobs/abc/part.solidcraft?x=a%20b"));
        assert!(!reopened.embed);
        assert!(reopened.persists());
        assert!(full.fragment().is_none());
    }

    #[test]
    fn embed_editor_needs_no_design_link_and_keeps_nothing_in_the_browser() {
        let editor = Launch::parse("?embed=editor");
        assert!(editor.editor && !editor.embed && !editor.persists());
        let linked = Launch::parse("?embed=editor&open=https://example.org/a.sc");
        assert!(linked.editor && !linked.embed, "an editing embed may open a linked design, still editable");
        let viewer = Launch::parse("?embed=viewer&open=https://example.org/a.sc");
        assert!(viewer.embed && !viewer.editor, "any other value is the viewer embed, as before");
        assert!(!Launch::parse("?other=editor").editor);
    }

    #[test]
    fn design_links_refuse_hostile_schemes_credentials_and_sizes() {
        assert!(design_url("https://example.org/arm.solidcraft?download=1", "http://solidcraft.io").is_ok());
        for value in [
            "http://example.org/a",
            "data:application/json,{}",
            "blob:https://example.org/a",
            "javascript:alert(1)",
            "https://user:secret@example.org/a",
            "//evil.example/x",
            "/../x",
            "/%2e%2e/x",
            "/a/%2E./x",
            "/a%2f..%2fx",
            "/a\\x",
            "/a%5cx",
            "/a\nx",
            "/a%00x",
            "/a%7fx",
            "/a%C2%85x",
            "/a%3f/../x",
            "/a/..#view",
            "/a/..?download=1",
            "https://solidcraft.io/a/../x",
            "http://user:secret@solidcraft.io/x",
            "http://solidcraft.io.evil.example/x",
            "http://solidcraft.io:8080/x",
            "relative.solidcraft",
            "",
        ] {
            assert!(design_url(value, "http://solidcraft.io").is_err(), "{value}");
        }
        assert!(design_url(&format!("https://example.org/{}", "x".repeat(16_384)), "http://solidcraft.io").is_err());
        assert!(design_url("http://redirect.example.org/a", "http://solidcraft.io").is_err());

        let cap = solidcraft_engine::io::MAX_DESIGN_BYTES;
        assert!(check_download_size(0, cap as u64).is_ok());
        assert!(check_download_size(0, cap as u64 + 1).is_err());
        assert!(check_download_size(cap - 2, 2).is_ok());
        assert!(check_download_size(cap - 2, 3).is_err());
        assert!(check_download_size(0, u64::MAX).is_err());
        assert!(check_download_size(cap, 1).is_err());
        assert!(check_download_size(usize::MAX, 0).is_err());
    }

    #[test]
    fn design_links_allow_same_origin_paths_and_redirects() {
        for origin in ["http://solidcraft.io", "https://solidcraft.io", "http://solidcraft.io:8080"] {
            assert_eq!(design_url("/a/b.solidcraft", origin).map(|url| url.to_string()), Ok(format!("{origin}/a/b.solidcraft")));
            assert!(design_url(&format!("{origin}/x"), origin).is_ok());
            // Final response URLs follow the same origin and scheme rules as the request.
            assert!(design_url("https://docs.solidcraft.io/x", origin).is_ok());
            assert!(design_url("http://other/x", origin).is_err());
        }
        assert!(design_url("http://solidcraft.io/x", "https://solidcraft.io").is_err());
        assert!(design_url("http://SOLIDCRAFT.io:80/x", "http://solidcraft.io").is_ok());
    }

    #[test]
    fn only_ctrl_tab_is_left_to_the_browser() {
        // Ctrl+Tab and Ctrl+Shift+Tab (the event's key is "Tab" either way) switch browser tabs.
        assert!(browser_switches_tabs("Tab", true));
        // Tab and Shift+Tab move between the app's fields; Ctrl with other keys stays the app's.
        assert!(!browser_switches_tabs("Tab", false));
        assert!(!browser_switches_tabs("s", true));
    }

    #[test]
    fn f11_is_left_to_the_browser_and_the_app_keeps_its_own_keys() {
        // F11 is the browser's fullscreen key, so the page leaves it to the browser: taking it
        // as well made one press both go fullscreen and enter Clean Window, and the next press
        // only left fullscreen (#26128).
        assert!(browser_owns_key("F11", false));
        // Ctrl+Tab and Ctrl+Shift+Tab (the event's key is "Tab" either way) switch browser tabs.
        assert!(browser_owns_key("Tab", true));
        // Tab and Shift+Tab move between the app's fields; Ctrl with other keys stays the app's.
        assert!(!browser_owns_key("Tab", false));
        assert!(!browser_owns_key("s", true));
    }

    #[test]
    fn ctrl_w_closes_the_design_not_the_tab() {
        // Ctrl+W and ⌘W (either case of the key) close the design shown.
        assert!(closes_design("w", true, false, false, true));
        assert!(closes_design("W", true, false, false, true));
        // On the start page the browser closes the tab.
        assert!(!closes_design("w", true, false, false, false));
        // Ctrl+Shift+W (close the window), plain W and other keys stay the browser's or the app's.
        assert!(!closes_design("W", true, true, false, true));
        assert!(!closes_design("w", true, false, true, true));
        assert!(!closes_design("w", false, false, false, true));
        assert!(!closes_design("s", true, false, false, true));
    }

    #[test]
    fn browser_leave_recovery_requires_an_explicit_opt_in_even_for_old_markers() {
        let mut prefs = solidcraft_ui_egui::prefs::Prefs::default();
        let meta = serde_json::json!({"recovery_owner": "a1", "recovery_sha256": recovery_digest(b"abc")});
        assert!(!suppress_recovery_after_leave(&prefs));
        assert!(!autosave_given_up(&meta, b"abc", Some("a1"), None, suppress_recovery_after_leave(&prefs)));
        prefs.recover_after_browser_leave = false;
        assert!(suppress_recovery_after_leave(&prefs));
        assert!(autosave_given_up(&meta, b"abc", Some("a1"), None, suppress_recovery_after_leave(&prefs)));
        assert!(!autosave_given_up(&meta, b"abcd", Some("a1"), None, suppress_recovery_after_leave(&prefs)));
        assert!(!autosave_given_up(&meta, b"abc", Some("b2"), None, suppress_recovery_after_leave(&prefs)));
        assert!(!autosave_given_up(&meta, b"abc", Some("a1"), Some("a1"), suppress_recovery_after_leave(&prefs)));
        prefs.keep_unsaved_in_browser = true;
        assert!(!suppress_recovery_after_leave(&prefs), "per-design kept copies have a separate recovery policy");
        assert!(!autosave_given_up(&meta, b"abc", Some("a1"), None, suppress_recovery_after_leave(&prefs)));
        prefs.keep_unsaved_in_browser = false;
        prefs.recover_after_browser_leave = true;
        assert!(
            !autosave_given_up(&meta, b"abc", Some("a1"), None, suppress_recovery_after_leave(&prefs)),
            "turning recovery back on ignores a prior departure"
        );
    }

    #[test]
    fn a_change_without_input_is_saved_on_the_next_frame() {
        let mut writer = PrefsWriter::default();
        assert!(!writer.due(true), "nothing changed");
        writer.changed();
        assert!(writer.due(true));
        assert!(!writer.due(true), "once is enough");
    }

    #[test]
    fn a_saved_designs_autosave_is_removed_without_waiting() {
        let (written, failed) = (100.0, Some(110.0));
        assert_eq!(autosave_wait(30.0, 104.0, written, None, true), 0.0, "soon after a write");
        assert_eq!(autosave_wait(30.0, 114.0, written, failed, true), 26.0, "a removal that failed");
        assert!(autosave_wait(30.0, 141.0, written, failed, true) <= 0.0);
        // The next write is due by the last one, also when the archive went meanwhile.
        assert_eq!(autosave_wait(30.0, 129.5, written, None, false), 0.5);
        assert_eq!(autosave_wait(30.0, 129.5, written, failed, false), 0.5);
        assert!(autosave_wait(30.0, 0.0, f64::NEG_INFINITY, None, false) <= 0.0, "nothing written yet");
    }

    #[test]
    fn a_save_leaves_the_autosave_another_tab_wrote() {
        let by = |owner: &str| serde_json::json!({"name": "Part", "recovery_owner": owner}).to_string();
        assert!(autosave_of_another_page(by("b2").as_bytes(), "a1"));
        assert!(!autosave_of_another_page(by("a1").as_bytes(), "a1"));
        for meta in ["", "null", "{}", r#"{"recovery_owner":"../b2"}"#] {
            assert!(!autosave_of_another_page(meta.as_bytes(), "a1"), "{meta}");
        }
    }

    /// With recovery explicitly disabled, a non-cached departure suppresses its own autosave offer.
    #[test]
    fn leaving_without_saving_gives_up_the_autosave() {
        // SHA-256("abc"), independently specified by the standard test vector.
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(recovery_digest(b"abc"), digest);
        let meta = serde_json::json!({"saved_at": 1, "recovery_owner": "a1", "recovery_sha256": digest});
        assert!(autosave_given_up(&meta, b"abc", Some("a1"), None, true));
        // A later attempted write can fail: the earlier committed payload has the same owner.
        let mut earlier = meta.clone();
        earlier["saved_at"] = serde_json::json!(0);
        assert!(autosave_given_up(&earlier, b"abc", Some("a1"), None, true));
        assert!(!autosave_given_up(&meta, b"abc", None, None, true), "Cancel or a crash leaves no intent");
        assert!(!autosave_given_up(&meta, b"abc", Some("b2"), None, true), "another page's Leave cannot hide this one");
        assert!(!autosave_given_up(&meta, b"abc", Some("a1"), Some("a1"), true), "reload keeps its own prior page's recovery");
        assert!(autosave_given_up(&meta, b"abc", Some("a1"), Some("b2"), true), "reloading a different tab grants no exemption");
        // A new payload and old metadata may remain after an interrupted two-file write.
        assert!(!autosave_given_up(&meta, b"abcd", Some("a1"), None, true));
        // A newer coherent payload from another page is still offered.
        let newer = serde_json::json!({"recovery_owner": "b2", "recovery_sha256": digest});
        assert!(!autosave_given_up(&newer, b"abc", Some("a1"), None, true));
        for legacy in [serde_json::json!({"saved_at": 1}), serde_json::json!(null), serde_json::json!({})] {
            assert!(!autosave_given_up(&legacy, b"abc", Some("a1"), None, true));
        }
        let long_owner = "a".repeat(65);
        for owner in ["", "../a1", "NaN", "a1\n", &long_owner] {
            let hostile = serde_json::json!({"recovery_owner": owner, "recovery_sha256": digest});
            assert!(!autosave_given_up(&hostile, b"abc", Some(owner), None, true));
        }
        for invalid in [serde_json::json!(null), serde_json::json!(2), serde_json::json!("bad"), serde_json::json!(digest.to_uppercase())] {
            let mut hostile = meta.clone();
            hostile["recovery_sha256"] = invalid;
            assert!(!autosave_given_up(&hostile, b"abc", Some("a1"), None, true));
        }
    }

    #[test]
    fn leave_intents_have_a_bounded_owner_journal() {
        let mut markers = vec![None; RECOVERY_LEAVE_SLOTS];
        let (slot, first) = next_leave_marker(&markers, "a1").unwrap();
        assert_eq!(slot, 0);
        assert_eq!(first.order, 1);
        markers[slot] = Some(first);
        assert_eq!(next_leave_marker(&markers, "a1").unwrap().0, 0);
        assert_eq!(next_leave_marker(&markers, "b2").unwrap().0, 1);
        // More than one lifetime of slots still records new Leave intents, evicting oldest.
        for n in 0..RECOVERY_LEAVE_SLOTS * 3 {
            let owner = format!("c{n:x}");
            let (slot, marker) = next_leave_marker(&markers, &owner).unwrap();
            assert!(slot < RECOVERY_LEAVE_SLOTS);
            assert_eq!(marker.owner, owner);
            markers[slot] = Some(marker);
        }
        assert_eq!(markers.iter().flatten().count(), RECOVERY_LEAVE_SLOTS);
        assert!(!markers.iter().flatten().any(|m| m.owner == "a1"));
        assert!(markers.iter().flatten().any(|m| m.owner == format!("c{:x}", RECOVERY_LEAVE_SLOTS * 3 - 1)));
        // A hostile maximum order must not overflow or grow the journal.
        markers[0] = Some(LeaveMarker { owner: "a1".into(), order: u64::MAX });
        assert_eq!(next_leave_marker(&markers, "d1").unwrap().1.order, u64::MAX);
        markers.push(None);
        assert!(next_leave_marker(&markers, "d1").unwrap().0 < RECOVERY_LEAVE_SLOTS);
        assert_eq!(next_leave_marker(&markers, "invalid"), None);
        assert_eq!(LeaveMarker::parse(r#"{"owner":"a1","order":2}"#), Some(LeaveMarker { owner: "a1".into(), order: 2 }));
        for text in ["null", "{}", r#"{"owner":"a1","order":-1}"#, r#"{"owner":"../a1","order":1}"#] {
            assert_eq!(LeaveMarker::parse(text), None);
        }
    }

    /// A tab writes its settings when they change, and not again while they stay the same; the
    /// settings it loaded from another tab aren't written back (#8644).
    #[test]
    fn changed_settings_are_written_once_and_loaded_ones_not_at_all() {
        let mut writer = PrefsWriter::default();
        assert_eq!(writer.take(r#"{"a":1}"#.into()).as_deref(), Some(r#"{"a":1}"#), "the first settings are written");
        assert_eq!(writer.take(r#"{"a":1}"#.into()), None, "the same settings are not written again");
        assert_eq!(writer.take(r#"{"a":2}"#.into()).as_deref(), Some(r#"{"a":2}"#), "a change is written at once");
        writer.loaded(r#"{"a":3}"#.into());
        assert_eq!(writer.take(r#"{"a":3}"#.into()), None, "settings from another tab are not written back");
        assert_eq!(writer.take(r#"{"a":4}"#.into()).as_deref(), Some(r#"{"a":4}"#), "this tab's next change is written");
    }

    /// Only the settings another tab wrote are loaded: not other keys, and not settings taken
    /// away by clearing the site's data (#8644).
    #[test]
    fn only_settings_another_tab_wrote_are_loaded() {
        let key = solidcraft_ui_egui::prefs::STORAGE_KEY;
        assert_eq!(settings_written(key, Some(key), Some("{}".into())).as_deref(), Some("{}"));
        assert_eq!(settings_written(key, Some("solidcraft.webgl"), Some("1".into())), None);
        assert_eq!(settings_written(key, Some(key), None), None, "removed settings leave this tab's");
        assert_eq!(settings_written(key, None, None), None, "clearing all storage leaves this tab's settings");
        assert_eq!(settings_written(key, Some("rc:solidcraft.prefs"), Some("{}".into())), None, "another channel's settings are not loaded");
    }

    /// With Preferences open in tab B, another tab's new preset `A` must stay in storage on
    /// subsequent frames instead of looking like a deletion from tab B (#33554).
    #[test]
    fn open_preferences_does_not_delete_another_tabs_preset_across_frames() {
        let without_a = serde_json::json!({"preferences": {"hole_presets": []}}).to_string();
        let with_a = serde_json::json!({"preferences": {"hole_presets": [{"name": "A"}]}}).to_string();
        let mut writer = PrefsWriter::default();
        writer.loaded(without_a.clone());
        let mut stored = with_a.clone();
        // Two frames while Preferences is open (`reloaded = false`).
        for _ in 0..2 {
            let (merged, dropped) = solidcraft_ui_egui::prefs::merge_concurrent_prefs_counted(writer.written.as_deref(), &without_a, Some(&stored));
            assert_eq!(dropped, 0);
            let need_write = stored != merged;
            if need_write {
                stored = merged.clone();
            }
            let reloaded = merged == without_a;
            writer.record_after_merge(without_a.clone(), merged, need_write, reloaded);
            assert_eq!(stored, with_a, "preset A stays in storage while Preferences is open");
            assert_eq!(writer.written.as_deref(), Some(without_a.as_str()));
        }
        // Once Preferences closes, the merge reloads `A` and advances the baseline to match.
        let (merged, _) = solidcraft_ui_egui::prefs::merge_concurrent_prefs_counted(writer.written.as_deref(), &without_a, Some(&stored));
        assert_eq!(merged, with_a);
        writer.record_after_merge(without_a, merged.clone(), stored != merged, true);
        assert_eq!(writer.written.as_deref(), Some(with_a.as_str()));
    }

    /// Each font a drawing's text can ask for on the web is one index.html copies, from an asset
    /// in the repository, into the folder the app fetches it from.
    #[test]
    fn each_drawing_font_is_copied_where_it_is_fetched() {
        let page = include_str!("../index.html");
        let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for font in solidcraft_engine::sketch::fallback::WebFont::ALL {
            let served = format!("{FONTS}/{}", font.file());
            let (folder, file) = served.rsplit_once('/').unwrap_or_default();
            let copy = page.lines().find(|l| l.contains("rel=\"copy-file\"") && l.contains(&format!("/{file}\""))).unwrap_or_default();
            assert!(copy.contains(&format!("data-target-path=\"{folder}\"")), "index.html doesn't copy {served}: {copy}");
            let from = copy.split("href=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_default();
            assert!(here.join(from).is_file(), "{served}: no {from}");
        }
    }
}

/// Seconds east of UTC now, from the browser's clock (`Date.getTimezoneOffset` gives minutes west):
/// the date a new drawing revision gets is the user's own date.
#[cfg(target_arch = "wasm32")]
fn browser_zone_offset(_now: i64) -> Option<i64> {
    let minutes_west = js_sys::Date::new_0().get_timezone_offset();
    // A real zone is within a day of UTC; anything else is not an offset (the range makes the cast exact).
    (minutes_west.is_finite() && minutes_west.abs() <= 1440.0).then(|| -(minutes_west.round() as i64) * 60)
}

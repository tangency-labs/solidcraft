//! Open a design from a web address: a `solidcraft://open?url=…` link from any page, or an
//! address pasted into File › Open from Link… (docs/workshop-links.md).
//!
//! Nobody has checked such a file, so the app **always asks** first, with the file's name and the
//! site it comes from, and asks nothing of the site before the user says yes. Then it downloads
//! that one file into a new private folder, within the size limit of an opened design, and opens
//! it read-only, so Save asks where to keep it. A redirect within the site is followed; one to
//! another site is asked about like the first. Designs only: plugins and parts libraries stay
//! with the Workshop and its signed index.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use super::web_link::{self, Address, WebDesign};
use crate::{SolveApp, ui_kit};

/// How many redirects one design may take.
pub(crate) const MAX_REDIRECTS: u8 = 5;

/// What one request brought.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetched {
    /// The file is written.
    Done,
    /// The site answered with a redirect to this address; nothing is written.
    Redirect(String),
}

/// The host's HTTPS download of one address to a file: a single request without cookies or a
/// sign-in, redirects handed back instead of followed. It calls `progress(done, total)` as it
/// goes, first before anything is written, and stops when that returns false.
pub type Fetch = Arc<dyn Fn(&str, &Path, &dyn Fn(u64, Option<u64>) -> bool) -> Result<Fetched, String> + Send + Sync>;

/// A design waiting for the user's yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub design: WebDesign,
    /// The site that sent the download on to this one.
    pub sent_from: Option<String>,
    redirects: u8,
}

/// The form, the question and the download; one design at a time.
#[derive(Default)]
pub(crate) struct State {
    /// The address being typed in File › Open from Link….
    typed: Option<String>,
    /// The form's field still wants the keyboard.
    typed_focus: bool,
    pub(crate) ask: Option<Ask>,
    /// When the question first drew (`egui::InputState::time`), for [`super::KEY_DELAY`].
    pub(crate) asked_at: Option<f64>,
    job: Option<(String, Receiver<Result<Outcome, Trouble>>)>,
}

impl State {
    /// Whether the form or the question is up.
    pub(crate) fn asking(&self) -> bool {
        self.typed.is_some() || self.ask.is_some()
    }
}

/// What a download came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The design's file, ready to open.
    File(PathBuf),
    /// Another site has it: ask about that one.
    Elsewhere(Ask),
}

/// Why a download gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    /// Larger than a design may be (the limit, in bytes).
    TooLarge(u64),
    /// Sent on to an address SolidCraft doesn't ask for, or too often.
    Redirect,
    Failed(String),
}

/// Whether this build opens designs from the web: the desktop app, with its network services.
pub fn available(app: &SolveApp) -> bool {
    !cfg!(target_arch = "wasm32") && app.services.web_fetch.is_some()
}

/// Whether a design from the web is being asked about or downloaded.
pub(crate) fn busy(app: &SolveApp) -> bool {
    app.web_open.ask.is_some() || app.web_open.job.is_some()
}

/// File › Open from Link…: the form for an address.
pub fn start(app: &mut SolveApp) {
    if available(app) {
        app.web_open.typed = Some(String::new());
        app.web_open.typed_focus = true;
    }
}

/// A `solidcraft://open` link from a web page: refused at once when it isn't exactly one, else
/// asked about. Nothing is fetched here.
pub(crate) fn open_link(app: &mut SolveApp, link: &str) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Some(design) = web_link::parse(link) else {
        log::warn!("web link refused: not an https address of a design");
        app.set_status(tr!("web_open.bad_link").to_string(), true);
        return;
    };
    ask(app, design);
}

fn ask(app: &mut SolveApp, design: WebDesign) {
    if !available(app) {
        return;
    }
    if busy(app) || app.workshop.job.is_some() || app.workshop.ask.is_some() {
        app.set_status(tr!("web_open.busy").to_string(), true);
        return;
    }
    app.web_open.ask = Some(Ask { design, sent_from: None, redirects: 0 });
}

/// Download `ask`'s design into `dir`, a folder made for it. Redirects are followed within the
/// site the user agreed to; another site comes back as [`Outcome::Elsewhere`]. Nothing is kept
/// on failure.
pub(crate) fn download(fetch: &Fetch, ask: &Ask, dir: &Path, limit: u64) -> Result<Outcome, Trouble> {
    let path = dir.join(&ask.design.name);
    let too_large = std::cell::Cell::new(false);
    let within = |done: u64, total: Option<u64>| {
        too_large.set(done > limit || total.is_some_and(|t| t > limit));
        !too_large.get()
    };
    let mut address: Address = ask.design.address.clone();
    let mut redirects = ask.redirects;
    loop {
        match fetch(&address.url, &path, &within) {
            Ok(Fetched::Done) => {
                // Read-only for its owner too, as a Workshop model is (unix; on Windows a
                // read-only file couldn't be removed after).
                #[cfg(unix)]
                let _ = std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o400));
                return Ok(Outcome::File(path));
            }
            Ok(Fetched::Redirect(to)) => {
                let to = web_link::redirected(&address, &to).filter(|_| redirects < MAX_REDIRECTS).ok_or(Trouble::Redirect)?;
                redirects += 1;
                if to.site != address.site {
                    let design = WebDesign { address: to, name: ask.design.name.clone() };
                    return Ok(Outcome::Elsewhere(Ask { design, sent_from: Some(address.site), redirects }));
                }
                address = to;
            }
            Err(error) => {
                let _ = std::fs::remove_file(&path);
                return Err(if too_large.get() { Trouble::TooLarge(limit) } else { Trouble::Failed(error) });
            }
        }
    }
}

/// Yes: download on a worker thread.
fn start_download(app: &mut SolveApp, ctx: &egui::Context, ask: Ask) {
    let Some(fetch) = app.services.web_fetch.clone() else { return };
    let limit = solidcraft_engine::io::limits::Kind::Design.limit();
    let (send, done) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let name = ask.design.name.clone();
    let spawned = std::thread::Builder::new().name("web-design-download".into()).spawn(move || {
        let result = super::fresh_dir(&std::env::temp_dir(), "solidcraft-web-").map_err(|e| Trouble::Failed(e.to_string())).and_then(|dir| {
            let result = download(&fetch, &ask, &dir, limit);
            if !matches!(result, Ok(Outcome::File(_))) {
                let _ = std::fs::remove_dir(&dir);
            }
            result
        });
        let _ = send.send(result);
        ctx.request_repaint();
    });
    if spawned.is_ok() {
        app.set_status(tr!("workshop.downloading", name = &name), false);
        app.web_open.job = Some((name, done));
    }
}

/// What a failed download says about the file `name`.
pub(crate) fn trouble_text(name: &str, trouble: &Trouble) -> String {
    match trouble {
        Trouble::TooLarge(limit) => tr!("web_open.too_large", name = name, size = &super::size_text(*limit)),
        Trouble::Redirect => tr!("web_open.bad_redirect", name = name),
        Trouble::Failed(error) => tr!("web_open.failed", name = name, error = error),
    }
}

/// Per frame: collect a finished download.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some((name, done)) = app.web_open.job.take() else { return };
    let result = match done.try_recv() {
        Err(TryRecvError::Empty) => {
            app.web_open.job = Some((name, done));
            return;
        }
        Err(TryRecvError::Disconnected) => Err(Trouble::Failed("the download stopped".into())),
        Ok(result) => result,
    };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    match result {
        Ok(Outcome::File(path)) => {
            app.set_status(String::new(), false);
            app.open_chosen_file_read_only(&path.to_string_lossy());
        }
        Ok(Outcome::Elsewhere(ask)) => {
            app.set_status(String::new(), false);
            app.web_open.ask = Some(ask);
            ctx.request_repaint();
        }
        Err(trouble) => {
            let text = trouble_text(&name, &trouble);
            log::warn!("design from the web not opened: {text}");
            app.set_status(text, true);
        }
    }
}

/// The form or the question, whichever is up.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_form(app, ctx);
    show_question(app, ctx);
}

fn show_form(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut typed) = app.web_open.typed.take() else { return };
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let design = web_link::pasted(&typed);
    let mut focus = app.web_open.typed_focus;
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_web_open_form"), "open", tr!("web_open.form_title"))
        .actions(tr!("web_open.continue"), tr!("workshop.cancel"), None)
        .show(ctx, design.is_some(), |ui| {
            ui_kit::text(ui, tr!("web_open.form_label"), ui_kit::Text::Report("web_open_label", false));
            let (_, field) = ui_kit::text_field_reserving(ui, &mut typed, tr!("web_open.form_hint"), 0.0);
            // Asked until the field has the keyboard, then never again, so Tab reaches the
            // buttons (as Install from URL does).
            if focus {
                if ui.memory(|m| m.has_focus(field.id)) {
                    focus = false;
                } else {
                    field.request_focus();
                    ui.ctx().request_repaint();
                }
            }
            crate::scenario::publish_target("web_open:address", field.rect);
            if design.is_none() && !typed.trim().is_empty() {
                ui_kit::status_line(ui, tr!("web_open.bad_address"), ui_kit::StatusTone::Warning);
            }
        });
    app.web_open.typed_focus = focus;
    if !closed && action == ui_kit::Action::None {
        ui_kit::settings_search::note_key_sink(ctx);
    }
    match (action, design) {
        (ui_kit::Action::Ok, Some(design)) => ask(app, design),
        (ui_kit::Action::Cancel, _) => {}
        _ if closed => {}
        _ => app.web_open.typed = Some(typed),
    }
}

fn show_question(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(ask) = app.web_open.ask.take() else {
        app.web_open.asked_at = None;
        return;
    };
    // A report being written hides the question, which then hasn't drawn yet.
    if ui_kit::input_blocked() {
        app.web_open.ask = Some(ask);
        return;
    }
    let now = ctx.input(|i| i.time);
    let asked_at = *app.web_open.asked_at.get_or_insert(now);
    super::hold_keys(ctx, now - asked_at);
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_web_open"), "import", tr!("web_open.title"))
        .tone(ui_kit::Tone::Warning)
        .actions(tr!("workshop.open"), tr!("workshop.cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &ask.design.name, ui_kit::Text::Heading("web_open_name"));
            // Wrapped, never cut off: the end of a long name says whose site it is.
            ui_kit::text(ui, tr!("web_open.site"), ui_kit::Text::Hint("web_open_site_label"));
            ui_kit::text(ui, &ask.design.address.site, ui_kit::Text::Report("web_open_site", false));
            if let Some(from) = &ask.sent_from {
                ui_kit::text(ui, &tr!("web_open.sent_on", from = from), ui_kit::Text::Report("web_open_sent_on", false));
            }
            ui_kit::status_line(ui, tr!("web_open.unchecked"), ui_kit::StatusTone::Warning);
            ui_kit::text(ui, tr!("workshop.next_model"), ui_kit::Text::Hint("web_open_next"));
        });
    match action {
        ui_kit::Action::Ok => start_download(app, ctx, ask),
        ui_kit::Action::Cancel => {}
        _ if closed => {}
        _ => app.web_open.ask = Some(ask),
    }
    if app.web_open.ask.is_none() {
        app.web_open.asked_at = None;
    }
}

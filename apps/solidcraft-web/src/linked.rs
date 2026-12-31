//! Bounded HTTPS or same-origin downloads, handed to the normal file-open command as clean copies.
use std::{cell::RefCell, rc::Rc};

use js_sys::{Reflect, Uint8Array};
use solidcraft_engine::io::vfs;
use solidcraft_ui_egui::home::HeldLink;
use solidcraft_ui_egui::{SolveApp, ui_kit};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::reopen::{self, Notes};
use crate::{check_download_size, design_url};

type Reply = Result<(String, String, Vec<u8>), String>;

#[derive(Default)]
pub struct Download {
    reply: Rc<RefCell<Option<Reply>>>,
    pending: Option<(String, String, Vec<u8>)>,
    progress: Rc<RefCell<Option<(String, usize)>>>,
    /// The downloaded design being opened (a few features a frame, #10198): the answer to come,
    /// and the temporary file to release when it arrives.
    opening: Option<(std::sync::mpsc::Receiver<serde_json::Value>, String)>,
    /// The link of this page, until its design has stayed shown or could not be opened: while it is
    /// being opened, the tab's storage has a note of it (`reopen`).
    link: Option<String>,
    /// The link's design is open.
    shown: bool,
    /// Since when all its parts are drawn (seconds): `None` while they are still being meshed.
    drawn_since: Option<f64>,
}

/// This tab's own storage, which outlives a reload. `None` when the browser blocks it: links then
/// open without a note.
fn tab_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}

fn notes_key() -> String {
    crate::channel::key("solidcraft.opening-links")
}

fn notes(storage: &web_sys::Storage) -> Notes {
    Notes::parse(storage.get_item(&notes_key()).ok().flatten().as_deref())
}

fn change_notes<T>(change: impl FnOnce(&mut Notes) -> T) -> Option<T> {
    let storage = tab_storage()?;
    let mut notes = notes(&storage);
    let answer = change(&mut notes);
    // A full or blocked storage keeps no note: the link opens as it would without one.
    let _ = match notes.text() {
        Some(text) => storage.set_item(&notes_key(), &text),
        None => storage.remove_item(&notes_key()),
    };
    Some(answer)
}

/// The page before this one, in this tab, ended while it opened `link`.
pub fn unfinished(link: &str) -> bool {
    tab_storage().is_some_and(|storage| notes(&storage).unfinished(link))
}

impl Download {
    /// `held`: the link waits for Try again (`HomeState::held_link`) instead of opening by itself.
    pub fn start(url: Option<&str>, held: bool, ctx: &egui::Context) -> Self {
        let download = Self { link: url.map(str::to_owned), ..Self::default() };
        if !held {
            download.fetch_link(ctx);
        }
        download
    }

    fn fetch_link(&self, ctx: &egui::Context) {
        let Some(url) = self.link.clone() else { return };
        // Noted first: a page that ends from here on leaves the note behind.
        if let Some(attempt) = change_notes(|notes| notes.begin(&url)) {
            log::info!("opening the design link, attempt {attempt}");
        }
        let slot = self.reply.clone();
        let ctx = ctx.clone();
        let progress = self.progress.clone();
        spawn_local(async move {
            *slot.borrow_mut() = Some(fetch(&url, &progress, &ctx).await);
            *progress.borrow_mut() = None;
            ctx.request_repaint();
        });
    }

    /// The link is dealt with: a reload may open it by itself again.
    fn finish_link(&mut self) {
        if let Some(link) = self.link.take() {
            change_notes(|notes| notes.end(&link));
        }
        self.shown = false;
    }

    /// Take the note back once the design has stayed shown with all its parts: a large one is shown
    /// early and needs more and more memory while its parts are meshed.
    fn watch_shown(&mut self, app: &SolveApp, ctx: &egui::Context) {
        if !self.shown {
            return;
        }
        let now = ctx.input(|i| i.time);
        if solidcraft_ui_egui::design_still_meshing(app) {
            self.drawn_since = None;
        } else if reopen::stayed(*self.drawn_since.get_or_insert(now), now) {
            self.finish_link();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    /// A link that ended the page before: open it when asked, and in an embed, which has no Start
    /// page to say it on, say so over the empty view.
    fn held_link(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        if app.home.held_link == HeldLink::Held && !solidcraft_ui_egui::documents::active_is_blank(app) {
            // Something else is open by now. The note stays, so a reload asks again.
            app.home.held_link = HeldLink::None;
        }
        if app.home.held_link == HeldLink::Held && (app.embedded || app.embed_editor) {
            let width = (ctx.content_rect().width() - 48.0).clamp(120.0, 420.0);
            ui_kit::Container::new(ctx, ui_kit::Surface::Toast)
                .area(egui::Id::unique("held_link"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, [0., 90.])
                .show(ctx, |ui| {
                    let frame = ui_kit::Container::popup_frame(ui.style());
                    ui_kit::Container::show_backing(ui, frame, |ui| {
                        ui.set_max_width(width);
                        ui.label(solidcraft_ui_egui::tr!("web.link_ended_page"));
                        if ui_kit::button(ui, solidcraft_ui_egui::tr!("web.link_try_again"), ui_kit::Button::Normal).clicked() {
                            app.home.held_link = HeldLink::TryAgain;
                        }
                    });
                });
        }
        if app.home.held_link == HeldLink::TryAgain {
            app.home.held_link = HeldLink::None;
            self.fetch_link(ctx);
        }
    }

    pub fn tick(&mut self, app: &mut SolveApp, ctx: &egui::Context) {
        self.held_link(app, ctx);
        self.watch_shown(app, ctx);
        if let Some((name, count)) = self.progress.borrow().as_ref() {
            let mb = format!("{:.1}", *count as f64 / 1_000_000.);
            let label = solidcraft_ui_egui::tr!("web.mesh_download", name = name, mb = &mb);
            ui_kit::Container::new(ctx, ui_kit::Surface::Toast)
                .area(egui::Id::unique("linked_download"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, [0., 90.])
                .interactable(false)
                .show(ctx, |ui| {
                    let frame = ui_kit::Container::popup_frame(ui.style());
                    ui_kit::Container::show_backing(ui, frame, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(label);
                        });
                    });
                });
        }
        self.opened(app);
        let reply = self.reply.borrow_mut().take();
        match reply {
            Some(Ok(file)) => self.pending = Some(file),
            Some(Err(error)) => {
                self.finish_link();
                app.set_status(format!("Could not open design link: {error}"), true);
            }
            None => {}
        }
        if self.pending.is_none() || self.opening.is_some() || app.file_picker_busy() {
            return;
        }
        if solidcraft_ui_egui::documents::any_dirty(app) {
            let mut answer = None;
            let closed = ui_kit::Window::new(egui::Id::unique("open_link"), "status_warning", solidcraft_ui_egui::tr!("web.open_link"))
                .required()
                .show_body(ctx, |ui| {
                    ui.label(solidcraft_ui_egui::tr!("web.open_link_confirm"));
                    ui.horizontal(|ui| {
                        if ui_kit::button(ui, solidcraft_ui_egui::tr!("ui.open"), ui_kit::Button::Normal).clicked() {
                            answer = Some(true);
                        }
                        if ui_kit::button(ui, solidcraft_ui_egui::tr!("ui.cancel"), ui_kit::Button::Normal).clicked() {
                            answer = Some(false);
                        }
                    });
                });
            match answer {
                Some(true) => {}
                Some(false) => {
                    self.pending = None;
                    self.finish_link();
                    return;
                }
                None if closed => {
                    self.pending = None;
                    self.finish_link();
                    return;
                }
                None => return,
            }
        }
        let Some((name, extension, bytes)) = self.pending.take() else { return };
        // Preserve recognised extensions so the shared Open loader selects the importer.
        let file: String = name.chars().map(|c| if matches!(c, '/' | '\\') { '_' } else { c }).collect();
        let path = format!("/linked/{}.{}", if file.is_empty() { "design" } else { &file }, extension);
        vfs::insert(&path, bytes);
        // Opened as any design is, with its progress and Cancel; finished in `opened`.
        self.opening = Some((app.open_linked_design(&path, name), path));
        self.opened(app);
    }

    /// Release the downloaded file once the loader has finished with it.
    fn opened(&mut self, app: &mut SolveApp) {
        let Some((rx, _)) = &self.opening else { return };
        let reply = match rx.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => serde_json::Value::Null,
        };
        let Some((_, path)) = self.opening.take() else { return };
        if reply["ok"].as_bool() == Some(true) {
            self.shown = true;
        } else {
            self.finish_link();
        }
        if let Some(message) = crate::linked_open_error(&reply, &path) {
            app.set_status(message, true);
        }
        let _ = vfs::remove(&path);
    }
}

async fn fetch(value: &str, progress: &RefCell<Option<(String, usize)>>, ctx: &egui::Context) -> Reply {
    let window = web_sys::window().ok_or("No browser window")?;
    let page_origin = window.location().origin().map_err(|_| "Cannot read page origin")?;
    let url = design_url(value, &page_origin)?;
    let (name, extension) = crate::linked_file(&url);
    *progress.borrow_mut() = Some((name.clone(), 0));
    ctx.request_repaint();
    let response = JsFuture::from(window.fetch_with_str(url.as_str())).await.map_err(|_| "Network request failed or the host refused CORS access")?;
    let response: web_sys::Response = response.dyn_into().map_err(|_| "Invalid download response")?;
    design_url(&response.url(), &page_origin).map_err(|_| "Design redirected to a URL that does not use HTTPS or the page's own origin")?;
    if !response.ok() {
        return Err(format!("HTTP {} {}", response.status(), response.status_text()));
    }
    let length = response
        .headers()
        .get("Content-Length")
        .map_err(|_| "Cannot read download size")?
        .map(|value| value.parse::<u64>().map_err(|_| "Invalid Content-Length"))
        .transpose()?;
    if let Some(length) = length {
        check_download_size(0, length)?;
    }
    let stream = response.body().ok_or("Download has no body")?;
    let reader: web_sys::ReadableStreamDefaultReader = stream.get_reader().dyn_into().map_err(|_| "Cannot read download stream")?;
    let result = read(&reader, |bytes| {
        if let Some((_, count)) = progress.borrow_mut().as_mut() {
            *count = bytes;
        }
        ctx.request_repaint();
    })
    .await;
    if result.is_err() {
        let _ = JsFuture::from(reader.cancel()).await;
    }
    // Fetch rejects interrupted HTTP bodies and decodes Content-Encoding. Content-Length
    // can describe compressed bytes, so the streamed limit also checks the decoded size.
    let bytes = result?;
    Ok((name, extension, bytes))
}

async fn read(reader: &web_sys::ReadableStreamDefaultReader, report: impl Fn(usize)) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    // Bound even a stream which keeps returning empty chunks.
    for _ in 0..1_000_000 {
        let chunk = JsFuture::from(reader.read()).await.map_err(|_| "Download interrupted")?;
        if Reflect::get(&chunk, &JsValue::from_str("done")).map_err(|_| "Invalid download stream")?.as_bool() == Some(true) {
            return Ok(bytes);
        }
        let value = Reflect::get(&chunk, &JsValue::from_str("value")).map_err(|_| "Invalid download chunk")?;
        let chunk: Uint8Array = value.dyn_into().map_err(|_| "Invalid download bytes")?;
        check_download_size(bytes.len(), u64::from(chunk.length()))?;
        bytes.extend_from_slice(&chunk.to_vec());
        report(bytes.len());
    }
    Err("Download returned too many chunks".into())
}

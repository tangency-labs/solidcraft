//! A logo in a cell, in the Title Block window (#19010): the picture file chosen for the cell, the buttons
//! that choose, replace and remove it, and the pixels of the logos in the window's picture.
//!
//! - **A choice is the window's until OK or Apply**, which put it in the cell with `drawing.title_block.logo`,
//!   in one undo step with what else was edited; Cancel leaves the cell as it was. The text typed over a cell
//!   stays under its logo, and shows again without it.
//! - **A file is read when it is chosen**, by the drawing's own reader, so one the drawing can't take says
//!   why at once and changes nothing.
//! - **Pixels** are the ones the sheet's page has made. A logo it hasn't drawn, one just chosen among them,
//!   is decoded beside the window, once for as long as the window shows it, and its frame shows until then.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use solidcraft_engine::doc::drawing::image::{ImageFile, MAX_IMAGE_BYTES};
use solidcraft_engine::drawing_scene::{BlockLogo, LogoPixels, SheetPicture};

use crate::drawing_sheet_page::PictureTextures;
use crate::{SolveApp, ui_kit};

/// A picture file chosen for a cell and not saved yet.
struct Chosen {
    path: String,
    file: ImageFile,
}

/// What a cell shows in place of its text.
pub(super) struct Logo {
    /// The drawing has a logo in the cell.
    saved: bool,
    /// What the window makes of it: a file, or none for the cell's text. Nothing while it is as saved.
    change: Option<Option<Chosen>>,
}

impl Logo {
    /// As the drawing has it.
    pub fn read(saved: bool) -> Logo {
        Logo { saved, change: None }
    }

    /// Whether the cell shows a logo now.
    pub fn shows(&self) -> bool {
        self.change.as_ref().map_or(self.saved, Option::is_some)
    }

    /// The cell's text again.
    pub fn remove(&mut self) {
        self.change = self.saved.then_some(None);
    }

    /// The change the window made to `edited`, made to this one, read since.
    pub fn follow(&mut self, edited: Logo) {
        match edited.change {
            Some(Some(chosen)) => self.change = Some(Some(chosen)),
            Some(None) => self.remove(),
            None => {}
        }
    }

    /// The path `drawing.title_block.logo` gets, when there is a change to save: none for the text.
    pub fn step(&self) -> Option<Option<&str>> {
        self.change.as_ref().map(|to| to.as_ref().map(|chosen| chosen.path.as_str()))
    }

    /// The file it shows once saved, when there is a change to save: none for the text.
    pub fn file(&self) -> Option<Option<&ImageFile>> {
        self.change.as_ref().map(|to| to.as_ref().map(|chosen| &chosen.file))
    }
}

/// What a click asked of the picked cell's logo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    /// Choose a file for it, in place of its text or of the logo it has.
    Choose,
    /// Its text again.
    Remove,
}

/// Whether this host can ask for a file at all.
pub(super) fn can_choose(app: &SolveApp) -> bool {
    app.services.pick_file.is_some() || app.services.pick_open.is_some()
}

/// In place of the text of a cell that shows a logo: a line that says so, and the buttons that replace and
/// remove it.
pub(super) fn show(ui: &mut egui::Ui, can_choose: bool) -> Option<Ask> {
    ui_kit::text(ui, tr!("ui.drawing_title_block.logo_shown"), ui_kit::Text::Note("drawing_title_block_logo"));
    let mut ask = None;
    ui.horizontal_wrapped(|ui| {
        let mut buttons = vec![(tr!("ui.drawing_title_cell.remove_logo"), "drawing:title_block:logo:remove", Ask::Remove)];
        if can_choose {
            buttons.insert(0, (tr!("ui.drawing_title_block.logo_replace"), "drawing:title_block:logo", Ask::Choose));
        }
        for (label, target, asks) in buttons {
            let button = ui_kit::button(ui, label, ui_kit::Button::Small);
            crate::scenario::publish_target(target, button.rect);
            if button.clicked() {
                ask = Some(asks);
            }
        }
    });
    ask
}

/// Asks for a picture for the open window's picked cell. One the drawing can't take leaves the cell as it is
/// and the window says why. An answer that comes once the window is on something else is dropped.
pub(super) fn choose(app: &mut SolveApp) {
    let Some(draft) = app.drawing_workspace.title_block.as_ref() else { return };
    let Some(name) = draft.cells.get(draft.picked).map(|cell| cell.name.clone()) else { return };
    let of = (draft.document, draft.drawing, draft.sheet);
    app.pick_file(tr!("ui.drawing_image_tool.files"), &["png", "jpg", "jpeg"], move |app, path| {
        let Some(path) = path else { return };
        let open = app.drawing_workspace.title_block.as_mut().filter(|draft| (draft.document, draft.drawing, draft.sheet) == of);
        let Some(draft) = open else { return };
        let Some(cell) = draft.cells.iter_mut().find(|cell| cell.name == name) else { return };
        match read(path) {
            Ok(chosen) => {
                cell.logo.change = Some(Some(chosen));
                draft.logo_changed();
            }
            Err(why) => draft.error = Some(why),
        }
    });
}

/// The picture file at `path`, as the drawing reads it: its caps and its kind are the drawing's.
fn read(path: String) -> Result<Chosen, String> {
    let refused = |why: String| format!("{path}: {}", crate::i18n::tr_diagnostic(&why));
    let bytes = solidcraft_engine::io::vfs::read(&path, MAX_IMAGE_BYTES).map_err(|error| refused(error.to_string()))?;
    let file = ImageFile::from_file(0, &bytes).map_err(|error| refused(error.to_string()))?;
    Ok(Chosen { path, file })
}

/// A logo's pixels, or why it has none.
type Made = Result<Arc<[u8]>, String>;

/// The pixels of the logos in the window's picture (the module's notes).
#[derive(Default)]
pub(super) struct Pixels {
    logos: Vec<BlockLogo>,
    /// The pixels made here, each with what they were made from.
    made: Vec<(LogoPixels, Made)>,
    making: Option<(LogoPixels, Receiver<Made>)>,
    textures: PictureTextures,
}

impl Pixels {
    /// The picture shows `logos` from now on: the pixels of the others are let go.
    pub fn show(&mut self, logos: Vec<BlockLogo>) {
        self.made.retain(|(from, _)| logos.iter().filter_map(|logo| logo.missing.as_ref()).any(|missing| missing.same(from)));
        self.logos = logos;
    }

    fn made(&self, of: &LogoPixels) -> Option<&Made> {
        self.made.iter().find(|(from, _)| from.same(of)).map(|(_, made)| made)
    }

    /// Takes up the pixels made beside the window, asks for the next ones missing, and has every logo's
    /// textures ready to paint.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some((from, done)) = self.making.take() {
            match done.try_recv() {
                Err(TryRecvError::Empty) => self.making = Some((from, done)),
                Ok(made) => self.made.push((from, made)),
                // The worker stopped without an answer: made here.
                Err(TryRecvError::Disconnected) => {
                    let made = from.make();
                    self.made.push((from, made));
                }
            }
        }
        let next = if self.making.is_some() {
            None
        } else {
            self.logos.iter().filter_map(|logo| logo.missing.as_ref()).find(|missing| self.made(missing).is_none()).cloned()
        };
        if let Some(next) = next {
            match beside(&next) {
                Some(done) => self.making = Some((next, done)),
                None => {
                    let made = next.make();
                    self.made.push((next, made));
                }
            }
            ctx.request_repaint();
        }
        if self.making.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
        let pictures: Vec<SheetPicture> = self
            .logos
            .iter()
            .map(|logo| {
                let mut picture = logo.picture.clone();
                match logo.missing.as_ref().and_then(|missing| self.made(missing)) {
                    Some(Ok(rows)) => picture.rows = Some(rows.clone()),
                    Some(Err(why)) => picture.why = Some(why.clone()),
                    None => {}
                }
                picture
            })
            .collect();
        let max_side = ctx.input(|input| input.max_texture_side);
        self.textures.sync(ctx, &pictures, max_side);
    }

    pub fn textures(&self) -> &PictureTextures {
        &self.textures
    }

    /// Whether every logo in the picture shows its own pixels.
    #[cfg(test)]
    pub fn all_shown(&self) -> bool {
        self.logos.iter().all(|logo| self.textures.shows(logo.picture.source))
    }
}

/// `pixels` being made on a thread of their own; none where no thread can start.
#[cfg(not(target_arch = "wasm32"))]
fn beside(pixels: &LogoPixels) -> Option<Receiver<Made>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let pixels = pixels.clone();
    let worker = std::thread::Builder::new().name("title block logo".into()).spawn(move || {
        let _ = tx.send(pixels.make());
    });
    worker.is_ok().then_some(rx)
}

/// The browser has no threads here.
#[cfg(target_arch = "wasm32")]
fn beside(_: &LogoPixels) -> Option<Receiver<Made>> {
    None
}

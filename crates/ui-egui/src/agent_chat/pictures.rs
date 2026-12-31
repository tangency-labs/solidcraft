//! The conversation's pictures (docs/agent-chat.md, "The agent's pictures"): attached ones, those
//! the agent sent or its tools returned, and the files its answers name.
//!
//! A picture's size is read from its header, so its place in the conversation is known before it is
//! decoded and stays when its texture goes. Files are read, decoded and reduced on one small pool.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Cursor, Seek};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use solidcraft_engine::io::vfs;
use solidcraft_engine::render::image_orientation;

use super::{Gallery, MAX_AGENT_PICTURES, MAX_PICTURE_BYTES, attach, markdown};

/// Most pictures that keep a texture (up to 16 MB each); past it, only those on screen do.
const MAX_AGENT_TEXTURES: usize = 16;
/// Threads that read, decode and reduce pictures. Each may hold one whole decoded picture.
const WORKERS: usize = 3;
/// First bytes of a picture of the window kept to know it by. The window's top rows compress alike
/// from one picture to the next, so a few are not enough.
const SHOT_HEAD: usize = 512 << 10;
/// Codex leaves the middle out of a tool's result over 1 MiB, the JSON around the picture included.
const MAX_WHOLE_PICTURE: usize = (1 << 20) - 4096;

type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    jobs: VecDeque<Job>,
    workers: usize,
}

static POOL: Mutex<Pool> = Mutex::new(Pool { jobs: VecDeque::new(), workers: 0 });

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `work`'s answer; none when it panics, as a decoder may on a hostile file.
fn guarded<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok().flatten()
}

/// Run `job` on the pool: false when the operating system gives it no thread.
fn run(job: impl FnOnce() + Send + 'static) -> bool {
    let mut pool = lock(&POOL);
    pool.jobs.push_back(Box::new(job));
    if pool.workers < WORKERS && crate::worker::spawn("agent-chat-picture", work).is_ok() {
        pool.workers += 1;
    }
    if pool.workers == 0 {
        pool.jobs.pop_back();
    }
    pool.workers > 0
}

fn work() {
    loop {
        let next = {
            let mut pool = lock(&POOL);
            let next = pool.jobs.pop_front();
            if next.is_none() {
                pool.workers -= 1;
            }
            next
        };
        let Some(job) = next else { return };
        guarded(|| {
            job();
            Some(())
        });
    }
}

/// A picture in the conversation: what the agent got (a picture of the view, or a file the user
/// attached), or one it sent, its tools returned or its answer names, and a note shown with it (the
/// file's name). The thumbnail and the viewer share one texture.
#[derive(Clone)]
pub struct Picture {
    source: Source,
    pub(super) note: String,
    /// The picture of the view that Attach view sends, not a file.
    pub(super) view: bool,
    state: Arc<Mutex<State>>,
}

#[derive(Clone)]
enum Source {
    /// The encoded picture as it came (PNG, JPEG, GIF, WebP…): `None` once it could not be had.
    /// `path`: the file a tool's result links, which it is read from.
    Kept { bytes: Arc<OnceLock<Option<Arc<Vec<u8>>>>>, path: Option<Arc<str>> },
    /// A file an answer names as `written`, read again each time it is decoded.
    File { real: Arc<Path>, written: Arc<str> },
}

#[derive(Default)]
struct State {
    look: Look,
    texture: Texture,
    drawn: Drawn,
    /// Its bytes are being read or made.
    started: bool,
}

/// What is known of a picture without decoding it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Look {
    /// Still being read: a repaint comes when it is in.
    #[default]
    Coming,
    /// Its width and height in pixels, upright.
    Sized([u32; 2]),
    Unreadable,
}

#[derive(Default)]
enum Texture {
    #[default]
    None,
    Decoding,
    Ready(egui::TextureHandle),
}

/// When a picture was last drawn: its place among all the draws, and the pass of its window.
#[derive(Clone, Copy, Default)]
struct Drawn {
    order: u64,
    viewport: egui::ViewportId,
    pass: u64,
}

impl Drawn {
    fn now(ctx: &egui::Context) -> Self {
        static ORDER: AtomicU64 = AtomicU64::new(1);
        Self { order: ORDER.fetch_add(1, Ordering::Relaxed), viewport: ctx.viewport_id(), pass: ctx.cumulative_pass_nr() }
    }

    /// Drawn in its window's current pass or the one before: this pass may not have come to it yet.
    fn on_screen(self, ctx: &egui::Context) -> bool {
        ctx.cumulative_pass_nr_for(self.viewport).checked_sub(self.pass).is_some_and(|ago| ago <= 1)
    }
}

impl Picture {
    pub fn new(bytes: Vec<u8>, note: impl Into<String>) -> Self {
        Self::shared(Arc::new(bytes), note, false)
    }

    pub(super) fn shared(bytes: Arc<Vec<u8>>, note: impl Into<String>, view: bool) -> Self {
        let look = sized(guarded(|| upright_size(Cursor::new(bytes.as_slice()))));
        Self::of(Source::Kept { bytes: Arc::new(OnceLock::from(Some(bytes))), path: None }, note, view, look)
    }

    /// The picture file a tool's result links. [`Self::read`] keeps its bytes, so a later version of
    /// the file never takes its place.
    pub(super) fn linked(path: &str) -> Self {
        Self::of(Source::Kept { bytes: Arc::default(), path: Some(path.into()) }, "", false, Look::Coming)
    }

    /// A new reading of a linked file that was read already, or is being read.
    pub(super) fn again(&self) -> Option<Self> {
        match &self.source {
            Source::Kept { path: Some(path), .. } if lock(&self.state).started => Some(Self::linked(path)),
            _ => None,
        }
    }

    /// The file an answer names as `written`, at its resolved path.
    fn named(real: &Path, written: &str, note: &str) -> Self {
        let size = guarded(|| upright_size(BufReader::new(attach::open_picture_file(real)?)));
        Self::of(Source::File { real: real.into(), written: written.into() }, note, false, sized(size))
    }

    /// A file an answer names that is not there.
    fn missing(written: &str, note: &str) -> Self {
        Self::of(Source::File { real: Path::new(written).into(), written: written.into() }, note, false, Look::Unreadable)
    }

    fn of(source: Source, note: impl Into<String>, view: bool, look: Look) -> Self {
        let state = State { look, ..State::default() };
        Self { source, note: note.into(), view, state: Arc::new(Mutex::new(state)) }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        match &self.source {
            Source::Kept { bytes, .. } => bytes.get().and_then(Option::as_deref).map_or(&[], Vec::as_slice),
            Source::File { .. } => &[],
        }
    }

    /// Its bytes are still to come.
    pub(super) fn coming(&self) -> bool {
        matches!(&self.source, Source::Kept { bytes, .. } if bytes.get().is_none())
    }

    pub(super) fn look(&self) -> Look {
        lock(&self.state).look
    }

    /// What stands in for it when it can't be read.
    pub(super) fn unreadable(&self) -> String {
        match (&self.source, self.note.as_str()) {
            (Source::File { written: path, .. } | Source::Kept { path: Some(path), .. }, _) => {
                tr!("ui.agent_chat_file_unreadable_picture", name = path).to_string()
            }
            (Source::Kept { .. }, "") if self.view => tr!("ui.agent_chat_view_attached").to_string(),
            (Source::Kept { .. }, "") => tr!("ui.agent_chat_file_unreadable_picture", name = "[image]").to_string(),
            (Source::Kept { .. }, note) => note.to_string(),
        }
    }

    /// Read the file of a [`Self::linked`] picture, once. `folders`: where the agent may read without
    /// asking.
    pub(super) fn read(&self, ctx: &egui::Context, folders: &[PathBuf]) {
        if let Source::Kept { path: Some(path), .. } = &self.source {
            let (path, folders) = (Arc::clone(path), folders.to_vec());
            self.fill(ctx, move || read_linked(&path, &folders));
        }
    }

    /// Have the pool `make` its bytes, the first time this is asked.
    fn fill(&self, ctx: &egui::Context, make: impl FnOnce() -> Option<Vec<u8>> + Send + 'static) {
        if std::mem::replace(&mut lock(&self.state).started, true) {
            return;
        }
        let (picture, ctx) = (self.clone(), ctx.clone());
        let started = run(move || {
            picture.filled(guarded(make));
            ctx.request_repaint();
        });
        if !started {
            self.filled(None);
        }
    }

    fn filled(&self, made: Option<Vec<u8>>) {
        let look = sized(made.as_deref().and_then(|made| guarded(|| upright_size(Cursor::new(made)))));
        lock(&self.state).look = look;
        if let Source::Kept { bytes, .. } = &self.source {
            let _ = bytes.set(made.map(Arc::new));
        }
    }

    /// The texture of a picture that is on screen: decoded on the pool the first time, and again
    /// once others took its room.
    pub(super) fn texture(&self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if self.coming() {
            return None;
        }
        {
            let mut state = lock(&self.state);
            state.drawn = Drawn::now(ctx);
            match &state.texture {
                Texture::Ready(texture) => return Some(texture.clone()),
                Texture::Decoding => return None,
                Texture::None => state.texture = Texture::Decoding,
            }
        }
        make_room(ctx, &self.state);
        let (picture, to) = (self.clone(), ctx.clone());
        if !run(move || picture.decode(&to)) {
            self.decoded(None);
        }
        None
    }

    fn decode(&self, ctx: &egui::Context) {
        // Its texture was given up while it waited.
        if !matches!(lock(&self.state).texture, Texture::Decoding) {
            return;
        }
        let read = || {
            let bytes = match &self.source {
                Source::Kept { bytes, .. } => Arc::clone(bytes.get()?.as_ref()?),
                Source::File { real, .. } => Arc::new(read_resolved(real)?),
            };
            Some((upright_size(Cursor::new(bytes.as_slice()))?, decode_picture(&bytes)?))
        };
        let load = |image| ctx.load_texture("sc_agent_chat_picture", image, egui::TextureOptions::LINEAR);
        self.decoded(guarded(read).map(|(size, image)| (size, load(image))));
        ctx.request_repaint();
    }

    fn decoded(&self, made: Option<([u32; 2], egui::TextureHandle)>) {
        let mut state = lock(&self.state);
        let wanted = matches!(state.texture, Texture::Decoding);
        state.look = sized(made.as_ref().map(|(size, _)| *size));
        state.texture = match made {
            Some((_, texture)) if wanted => Texture::Ready(texture),
            _ => Texture::None,
        };
    }

    #[cfg(test)]
    pub(super) fn drawn_texture(&self) -> Option<egui::TextureHandle> {
        if let Texture::Ready(texture) = &lock(&self.state).texture { Some(texture.clone()) } else { None }
    }

    /// It is this very picture, not an equal one.
    pub(super) fn shares_texture(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}

impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.source, &other.source) {
            (Source::Kept { path: None, .. }, Source::Kept { path: None, .. }) => self.bytes() == other.bytes(),
            (Source::Kept { path: a, .. }, Source::Kept { path: b, .. }) => a == b,
            (Source::File { real: a, .. }, Source::File { real: b, .. }) => a == b,
            _ => false,
        };
        same && (&self.note, self.view) == (&other.note, other.view)
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.source {
            Source::File { written: path, .. } | Source::Kept { path: Some(path), .. } => write!(f, "Picture({path}, {:?})", self.note),
            Source::Kept { .. } => write!(f, "Picture({} bytes, {:?})", self.bytes().len(), self.note),
        }
    }
}

fn sized(size: Option<[u32; 2]>) -> Look {
    size.map_or(Look::Unreadable, Look::Sized)
}

/// A reader of a picture in any format the app reads, within limits: an agent's own picture is
/// hostile input.
fn reader<R: BufRead + Seek>(source: R) -> Option<image::ImageReader<R>> {
    let mut reader = image::ImageReader::new(source).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(1 << 28);
    reader.limits(limits);
    Some(reader)
}

/// The width and height a picture shows at, from its header.
fn upright_size(source: impl BufRead + Seek) -> Option<[u32; 2]> {
    use image::ImageDecoder as _;
    let mut decoder = reader(source)?.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?.to_exif();
    let (width, height) = decoder.dimensions();
    (width > 0 && height > 0).then(|| image_orientation::shown([width, height], orientation))
}

/// Decode a picture, scaled down to the size attached pictures have at most.
pub(super) fn decode_picture(bytes: &[u8]) -> Option<egui::ColorImage> {
    let upright = image_orientation::decode_upright(reader(Cursor::new(bytes))?).ok()?.0;
    let fits = upright.width().max(upright.height()) <= attach::MAX_SIDE;
    let rgba = if fits { upright.to_rgba8() } else { upright.thumbnail(attach::MAX_SIDE, attach::MAX_SIDE).to_rgba8() };
    let size = [usize::try_from(rgba.width()).ok()?, usize::try_from(rgba.height()).ok()?];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

/// The bytes of a picture file a tool's result links, reduced when they are too big to keep. One
/// that turns out to be on a network share is read only in `folders`.
fn read_linked(path: &str, folders: &[PathBuf]) -> Option<Vec<u8>> {
    let held = OnceLock::new();
    let scope = || held.get_or_init(|| scope_of(folders));
    let bytes = markdown::readings(path).find_map(|path| {
        let real = resolved(&path, scope)?;
        if in_named_share(&real, scope) == Some(false) { None } else { attach::read_picture_file(&real) }
    })?;
    if bytes.len() <= MAX_PICTURE_BYTES { Some(bytes) } else { attach::reduced(&decode_picture(&bytes)?) }
}

/// The bytes of the file at the resolved path `real`; none once a link there leads elsewhere.
fn read_resolved(real: &Path) -> Option<Vec<u8>> {
    let path = real.to_string_lossy();
    if vfs::remote(&path).is_none() && vfs::network_host(&path).is_some() {
        return None;
    }
    if std::fs::canonicalize(real).ok()? == real { attach::read_picture_file(real) } else { None }
}

/// Let other textures go for the one of `new`, past [`MAX_AGENT_TEXTURES`].
fn make_room(ctx: &egui::Context, new: &Arc<Mutex<State>>) {
    let id = egui::Id::unique("sc_agent_chat_textures");
    let held: Vec<Weak<Mutex<State>>> = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let holds = |state: &Arc<Mutex<State>>| !Arc::ptr_eq(state, new) && !matches!(lock(state).texture, Texture::None);
    let mut held: Vec<_> = held.iter().filter_map(Weak::upgrade).filter(holds).collect();
    held.push(Arc::clone(new));
    let drawn: Vec<(u64, bool)> = held.iter().map(|state| lock(state).drawn).map(|drawn| (drawn.order, drawn.on_screen(ctx))).collect();
    for at in given_up(&drawn, MAX_AGENT_TEXTURES) {
        if let Some(state) = held.get(at) {
            lock(state).texture = Texture::None;
        }
    }
    let held: Vec<_> = held.iter().map(Arc::downgrade).collect();
    ctx.data_mut(|d| d.insert_temp(id, held));
}

/// The places of the pictures that give up their textures, of those with one: when each was last
/// drawn, and whether it is on screen. Past `limit` the ones drawn longest ago go, never one on
/// screen.
fn given_up(drawn: &[(u64, bool)], limit: usize) -> Vec<usize> {
    let mut hidden: Vec<(u64, usize)> =
        drawn.iter().enumerate().filter(|(_, (_, on_screen))| !on_screen).map(|(at, (order, _))| (*order, at)).collect();
    hidden.sort_unstable();
    hidden.into_iter().take(drawn.len().saturating_sub(limit)).map(|(_, at)| at).collect()
}

/// A picture of the window an agent asked for: the first bytes of the file it was sent, and the
/// picture reduced for the conversation. Codex passes on a big one with its middle left out
/// ([`super::backend::Event::CutPicture`]).
pub(crate) struct Shot {
    head: Vec<u8>,
    pub(super) picture: Picture,
}

impl Shot {
    /// `None` for a picture whose `file` is small enough to arrive whole.
    pub(crate) fn of(ctx: &egui::Context, image: &Arc<egui::ColorImage>, file: &[u8]) -> Option<Self> {
        if file.len().div_ceil(3) * 4 <= MAX_WHOLE_PICTURE {
            return None;
        }
        let head = file.get(..SHOT_HEAD.min(file.len()))?.to_vec();
        let picture = Picture::of(Source::Kept { bytes: Arc::default(), path: None }, "", false, Look::Coming);
        let image = Arc::clone(image);
        picture.fill(ctx, move || attach::reduced(&image));
        Some(Self { head, picture })
    }

    /// Whether the file started with `head`, as far as both reach.
    pub(super) fn starts_with(&self, head: &[u8]) -> bool {
        self.head.iter().zip(head).all(|(a, b)| a == b)
    }
}

/// The picture files the answers name, by the answer's slot.
#[derive(Clone, Debug, Default)]
pub(super) struct AnswerPictures {
    answers: BTreeMap<u64, Answer>,
    /// The files the user asked for with Show picture, resolved.
    asked: HashSet<PathBuf>,
    /// Where the agent could read without asking when files were last looked for.
    folders: Vec<PathBuf>,
    /// A file is still to be looked for ([`Self::find`]).
    waiting: bool,
}

/// An answer's files in the order they were first drawn, at most [`MAX_AGENT_PICTURES`].
#[derive(Clone, Debug, Default)]
struct Answer {
    files: Vec<Named>,
    places: HashMap<Arc<str>, usize>,
}

#[derive(Clone, Debug)]
struct Named {
    path: Arc<str>,
    note: String,
    /// `None` until it is looked for, empty until that is done.
    found: Option<Arc<OnceLock<Found>>>,
    /// What it stood for before it was looked for again: it stays that meanwhile.
    before: Option<Found>,
    retried: bool,
}

/// What the path in an answer stands for.
#[derive(Clone, Debug)]
pub(super) enum Found {
    Picture(Picture),
    /// The agent may not read there without asking: the resolved path, for Show picture.
    Asks(PathBuf),
}

/// The resolved path `real` as it is shown: Windows resolves `C:\a` to `\\?\C:\a`.
pub(super) fn shown(real: &Path) -> String {
    let path = real.to_string_lossy();
    path.strip_prefix(r"\\?\").filter(|path| !path.starts_with(r"UNC\")).unwrap_or(&path).to_owned()
}

impl Named {
    fn found(&self) -> Option<&Found> {
        self.found.as_ref().and_then(|found| found.get()).or(self.before.as_ref())
    }

    /// Have it looked for once more.
    fn again(&mut self) {
        self.before = self.found().cloned();
        self.found = None;
    }

    /// The last look for it ended with a picture.
    fn settled(&self) -> bool {
        matches!(self.found.as_ref().and_then(|found| found.get()), Some(Found::Picture(_)))
    }

    fn picture(&self) -> Option<&Picture> {
        if let Some(Found::Picture(picture)) = self.found() { Some(picture) } else { None }
    }
}

impl AnswerPictures {
    /// Forget the pictures of the answers outside `slots`.
    pub(super) fn keep(&mut self, slots: Range<u64>) {
        self.answers.retain(|slot, _| slots.contains(slot));
    }

    /// The file at `path` in the answer at `slot`: its place among that answer's, and what it
    /// stands for once that is known. `None` past [`MAX_AGENT_PICTURES`].
    pub(super) fn file(&mut self, slot: u64, path: &str, note: &str) -> Option<(usize, Option<Found>)> {
        let answer = self.answers.entry(slot).or_default();
        let at = answer.places.get(path).copied().unwrap_or(answer.files.len());
        if at == answer.files.len() {
            if at >= MAX_AGENT_PICTURES {
                return None;
            }
            let path: Arc<str> = path.into();
            answer.places.insert(Arc::clone(&path), at);
            answer.files.push(Named { path, note: note.into(), found: None, before: None, retried: false });
            self.waiting = true;
        }
        Some((at, answer.files.get(at)?.found().cloned()))
    }

    /// The file at `path` in the answer at `slot` is drawn as something to click: the picture, or
    /// Show picture.
    pub(super) fn clickable(&self, slot: u64, path: &str) -> bool {
        let file = self.answers.get(&slot).and_then(|answer| answer.files.get(*answer.places.get(path)?));
        file.and_then(Named::found).is_some_and(|found| match found {
            Found::Asks(_) => true,
            Found::Picture(picture) => matches!(picture.look(), Look::Sized(_)),
        })
    }

    /// A file is looked for in the next frame.
    pub(super) fn waiting(&self) -> bool {
        self.waiting
    }

    /// [`Self::find`] has something to do, or would have if the agent could read elsewhere.
    pub(super) fn open(&self) -> bool {
        self.answers.values().flat_map(|answer| &answer.files).any(|file| !file.settled())
    }

    /// Look for the files not looked for yet, on the pool. The agent may read in `folders` without
    /// asking: when those changed, each file that is no picture yet is looked for again.
    pub(super) fn find(&mut self, ctx: &egui::Context, folders: Vec<PathBuf>) {
        if folders != self.folders {
            self.answers.values_mut().flat_map(|answer| &mut answer.files).filter(|file| !file.settled()).for_each(Named::again);
            self.folders.clone_from(&folders);
        }
        self.waiting = false;
        let unasked = Arc::new(Unasked { folders, scope: OnceLock::new(), asked: self.asked.clone() });
        for file in self.answers.values_mut().flat_map(|answer| &mut answer.files).filter(|file| file.found.is_none()) {
            let (found, missing) = (Arc::new(OnceLock::new()), Found::Picture(Picture::missing(&file.path, &file.note)));
            file.found = Some(Arc::clone(&found));
            let started = run({
                let (found, missing) = (Arc::clone(&found), missing.clone());
                let (path, note, unasked, ctx) = (Arc::clone(&file.path), file.note.clone(), Arc::clone(&unasked), ctx.clone());
                move || {
                    let _ = found.set(guarded(|| unasked.look_for(&path, &note)).unwrap_or(missing));
                    ctx.request_repaint();
                }
            });
            if !started {
                let _ = found.set(missing);
            }
        }
    }

    /// Draw the file at the resolved path `real` wherever this chat's answers name it.
    pub(super) fn show(&mut self, real: PathBuf) {
        for file in self.answers.values_mut().flat_map(|answer| &mut answer.files) {
            if matches!(file.found(), Some(Found::Asks(asks)) if *asks == real) {
                file.again();
                self.waiting = true;
            }
        }
        self.asked.insert(real);
    }

    /// Look once more for each file that could not be read, or is being looked for: that look may
    /// have come too early.
    pub(super) fn retry(&mut self) {
        for file in self.answers.values_mut().flat_map(|answer| &mut answer.files) {
            let pending = file.found.as_ref().is_some_and(|found| found.get().is_none());
            if !file.retried && (pending || file.picture().is_some_and(|picture| picture.look() == Look::Unreadable)) {
                file.again();
                file.retried = true;
                self.waiting = true;
            }
        }
    }

    /// What the height of the pictures of the answer at `slot` depends on.
    pub(super) fn hash(&self, slot: u64, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash as _;
        for file in self.answers.get(&slot).iter().flat_map(|answer| &answer.files) {
            (file.found().is_some(), file.picture().map(Picture::look)).hash(h);
        }
    }

    /// The viewer on the pictures of the answer at `slot`, at the one in place `at`.
    pub(super) fn gallery(&self, slot: u64, at: usize) -> Option<Gallery> {
        let files = &self.answers.get(&slot)?.files;
        let pictures = |of: &[Named]| of.iter().filter_map(Named::picture).cloned().collect::<Vec<_>>();
        Some(Gallery { at: pictures(files.get(..at)?).len(), pictures: pictures(files) })
    }
}

/// `folders` as the agent's commands have them (docs/mcp.md): only one the user named opens the
/// network share it is on, and one that leads to a share it does not name is left out.
fn scope_of(folders: &[PathBuf]) -> vfs::PathScope {
    let temp = std::env::temp_dir();
    let (temp, given): (Vec<_>, Vec<_>) = folders.iter().cloned().partition(|folder| *folder == temp);
    let (own, named) = solidcraft_engine::recovery::own_and_named(given);
    vfs::PathScope::of_agent(own.into_iter().chain(temp), named)
}

/// `path` with its links resolved, where [`follows`] lets them be.
fn resolved<'a>(path: &str, scope: impl FnOnce() -> &'a vfs::PathScope) -> Option<PathBuf> {
    if follows(path, scope) { std::fs::canonicalize(path).ok() } else { None }
}

/// Whether the links on the way to `path` may be followed: not to a network share outside the
/// folders of `scope`, since Windows signs in there to resolve one.
fn follows<'a>(path: &str, scope: impl FnOnce() -> &'a vfs::PathScope) -> bool {
    vfs::network_host(path).is_none() || scope().check(path).is_ok()
}

/// Whether the resolved path `real` lies in a folder of `scope`, when it is on a network share;
/// `None` for a file on this computer.
fn in_named_share<'a>(real: &Path, scope: impl FnOnce() -> &'a vfs::PathScope) -> Option<bool> {
    let real = real.to_string_lossy();
    vfs::network_host(&real).map(|_| scope().check(&real).is_ok())
}

/// Where a picture file an answer names is drawn without asking.
struct Unasked {
    folders: Vec<PathBuf>,
    scope: OnceLock<vfs::PathScope>,
    asked: HashSet<PathBuf>,
}

impl Unasked {
    fn look_for(&self, path: &str, note: &str) -> Option<Found> {
        let scope = self.scope.get_or_init(|| scope_of(&self.folders));
        let real = markdown::readings(path).find_map(|path| resolved(&path, || scope))?;
        let unasked = drawn_unasked(&real, scope.roots(), &self.asked) || in_named_share(&real, || scope) == Some(true);
        Some(if unasked { Found::Picture(Picture::named(&real, path, note)) } else { Found::Asks(real) })
    }
}

/// Whether the file at `real` is drawn by itself: it lies in one of `folders`, or the user asked for
/// it. All of them resolved through links.
fn drawn_unasked(real: &Path, folders: &[PathBuf], asked: &HashSet<PathBuf>) -> bool {
    asked.contains(real) || folders.iter().any(|folder| real.starts_with(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_drawn_longest_ago_give_up_their_textures() {
        assert!(given_up(&[(1, false), (2, false)], 2).is_empty(), "within the limit");
        assert_eq!(given_up(&[(5, false), (1, false), (9, true), (3, false)], 2), [1, 3], "the oldest first");
        assert_eq!(given_up(&[(1, true), (2, true), (3, true), (4, false)], 2), [3], "never one on screen");
    }

    #[test]
    fn a_file_is_drawn_by_itself_only_in_the_agents_folders_or_on_the_users_word() {
        let folders = [PathBuf::from("/work"), PathBuf::from("/sent/photo.png")];
        let asked = HashSet::from([PathBuf::from("/home/asked.png")]);
        let drawn = |path: &str| drawn_unasked(Path::new(path), &folders, &asked);
        assert!(drawn("/work/a.png") && drawn("/work/deep/a.png"), "in a folder");
        assert!(drawn("/sent/photo.png") && !drawn("/sent/other.png"), "a file sent by path, not its folder");
        assert!(drawn("/home/asked.png") && !drawn("/home/other.png") && !drawn("/home/asked.png/in.png"), "the one path asked for");
        assert!(!drawn("/workshop/a.png"), "a folder's name is not a prefix");
    }

    /// A path on this computer may still lead to a network share: there only a folder the user named
    /// counts, as for the agent's commands.
    #[test]
    fn a_file_on_a_network_share_is_read_only_in_a_named_folder() {
        let folder = std::env::temp_dir().join(format!("sc-share-rule-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let scope = scope_of(std::slice::from_ref(&folder));
        for shared in [r"\\?\UNC\nas\private\a.png", r"\\nas\private\a.png", "/??/UNC/nas/private/a.png"] {
            assert_eq!(in_named_share(Path::new(shared), || &scope), Some(false), "{shared}");
            assert!(!follows(shared, || &scope), "{shared}");
        }
        let local = std::fs::canonicalize(&folder).unwrap().join("a.png");
        assert_eq!(in_named_share(&local, || panic!("a file on this computer needs no folder")), None);
        assert!(follows(&local.to_string_lossy(), || panic!("a file on this computer needs no folder")));
        assert!(drawn_unasked(&local, scope.roots(), &HashSet::new()));
        std::fs::remove_dir(&folder).unwrap();
    }

    /// A link says where it leads: one to a share nobody named is refused before that server is asked.
    #[cfg(windows)]
    #[test]
    fn a_link_to_a_network_share_is_not_followed() {
        let folder = std::env::temp_dir().join(format!("sc-share-link-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let link = folder.join("far");
        if std::os::windows::fs::symlink_dir(r"\\localhost\solidcraft-test-no-such-share", &link).is_err() {
            eprintln!("skipped: this account may not make symbolic links");
            return;
        }
        let scope = scope_of(std::slice::from_ref(&folder));
        assert!(!follows(&link.join("a.png").to_string_lossy(), || &scope));
        assert!(follows(&folder.join("a.png").to_string_lossy(), || &scope));
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir(&folder).unwrap();
    }

    #[test]
    fn a_resolved_path_shows_as_the_user_knows_it() {
        for (real, path) in [("/work/a b.png", "/work/a b.png"), (r"\\?\C:\a.png", r"C:\a.png"), (r"\\?\UNC\host\a.png", r"\\?\UNC\host\a.png")] {
            assert_eq!(shown(Path::new(real)), path);
        }
    }

    /// Scrolled to and fro, as many pictures keep a texture as there is room for: one that gave its
    /// own up and is drawn again counts once.
    #[test]
    fn no_picture_counts_twice_among_those_with_a_texture() {
        let mut file = Vec::new();
        image::DynamicImage::new_rgb8(12, 5).write_to(&mut Cursor::new(&mut file), image::ImageFormat::Png).unwrap();
        let pictures: Vec<_> = (0..MAX_AGENT_TEXTURES + 4).map(|_| Picture::new(file.clone(), "")).collect();
        let drawn = |pictures: &[Picture]| pictures.iter().filter(|picture| picture.drawn_texture().is_some()).count();
        let ctx = egui::Context::default();
        for round in 0..6 {
            let mut views: Vec<_> = pictures.windows(3).collect();
            if round % 2 == 1 {
                views.reverse();
            }
            for view in views {
                let began = std::time::Instant::now();
                while drawn(view) < view.len() && began.elapsed() < std::time::Duration::from_secs(20) {
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| view.iter().for_each(|picture| drop(picture.texture(ui.ctx()))));
                    out.textures_delta.clear();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
            assert_eq!(drawn(&pictures), MAX_AGENT_TEXTURES, "round {round}");
        }
    }

    #[test]
    fn an_answer_draws_a_bounded_number_of_files() {
        let mut pictures = AnswerPictures::default();
        for n in 0..MAX_AGENT_PICTURES {
            assert_eq!(pictures.file(3, &format!("/{n}.png"), "").map(|(at, _)| at), Some(n));
        }
        assert!(pictures.file(3, "/more.png", "").is_none(), "the rest are paths");
        assert_eq!(pictures.file(3, "/1.png", "").map(|(at, _)| at), Some(1), "one named again is the same");
        assert!(pictures.file(4, "/more.png", "").is_some(), "another answer has its own");
        pictures.keep(4..9);
        assert!(pictures.gallery(3, 0).is_none() && pictures.gallery(4, 0).is_some());
    }

    /// A look that ends as unreadable after the retry was asked for is not the last one.
    #[test]
    fn a_file_still_looked_for_is_looked_for_again() {
        let path = std::env::temp_dir().join(format!("sc-retried-{}.png", std::process::id()));
        let mut pictures = AnswerPictures::default();
        let file = |pictures: &mut AnswerPictures| pictures.file(0, &path.to_string_lossy(), "").and_then(|(_, found)| found);
        assert!(file(&mut pictures).is_none());
        let early = Arc::new(OnceLock::new());
        pictures.answers.get_mut(&0).unwrap().files[0].found = Some(Arc::clone(&early));
        pictures.waiting = false;
        pictures.retry();
        assert!(early.set(Found::Picture(Picture::missing("", ""))).is_ok());
        assert!(pictures.waiting() && pictures.open() && file(&mut pictures).is_none(), "the early look does not count");

        image::DynamicImage::new_rgb8(12, 5).save(&path).unwrap();
        pictures.find(&egui::Context::default(), vec![std::env::temp_dir()]);
        let began = std::time::Instant::now();
        while file(&mut pictures).is_none() && began.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(matches!(file(&mut pictures), Some(Found::Picture(picture)) if picture.look() == Look::Sized([12, 5])));
        std::fs::remove_file(&path).unwrap();
    }

    /// At most [`WORKERS`] pictures are in work at once, and one that breaks its decoder stops none
    /// of the others.
    #[test]
    fn the_pool_is_small_and_outlives_a_panic() {
        let (now, most) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (tx, rx) = std::sync::mpsc::channel();
        for n in 0..24 {
            let (now, most, tx) = (Arc::clone(&now), Arc::clone(&most), tx.clone());
            assert!(run(move || {
                most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(5));
                now.fetch_sub(1, Ordering::SeqCst);
                let _ = tx.send(n);
                assert!(n % 5 != 0, "a decoder that breaks");
            }));
        }
        let done: HashSet<i32> = (0..24).map_while(|_| rx.recv_timeout(std::time::Duration::from_secs(30)).ok()).collect();
        assert_eq!(done.len(), 24, "every picture had its turn");
        assert!(most.load(Ordering::SeqCst) <= WORKERS as u64, "{most:?} at once");
    }

    /// A linked file too big to keep is reduced; one past the size of any picture file is not read.
    #[test]
    fn a_big_linked_file_is_kept_reduced() {
        let file = std::env::temp_dir().join(format!("sc-big-linked-{}.bmp", std::process::id()));
        image::DynamicImage::new_rgb8(2200, 1100).save(&file).unwrap();
        assert!(std::fs::metadata(&file).unwrap().len() > MAX_PICTURE_BYTES as u64);
        let kept = read_linked(&file.to_string_lossy(), &[]).unwrap();
        assert!(kept.len() <= MAX_PICTURE_BYTES);
        assert_eq!(upright_size(Cursor::new(kept.as_slice())), Some([2048, 1024]));
        std::fs::remove_file(&file).unwrap();
    }

    /// The size read from the header is the size the picture is drawn at, in every format, turned as
    /// its tag says.
    #[test]
    fn the_size_comes_from_the_header() {
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg, image::ImageFormat::Gif, image::ImageFormat::WebP, image::ImageFormat::Bmp]
        {
            let mut file = Vec::new();
            image::DynamicImage::new_rgb8(12, 5).write_to(&mut Cursor::new(&mut file), format).unwrap();
            assert_eq!(upright_size(Cursor::new(&file)), Some([12, 5]), "{format:?}");
            assert_eq!(decode_picture(&file).map(|image| image.resolution()), Some([12, 5]), "{format:?}");
        }
        for hostile in [&b""[..], b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff\xe0", b"GIF89a", b"not a picture"] {
            assert_eq!(Picture::new(hostile.to_vec(), "").look(), Look::Unreadable, "{hostile:?}");
        }
    }
}

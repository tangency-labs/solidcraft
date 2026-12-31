//! The start page: New Design, Open, the recent designs and the built-in samples, each with a
//! picture of the design rendered from it. Shown on launch without a file and from the house
//! button or the first document tab; selecting a design returns to its view.

use std::collections::HashMap;

use solidcraft_engine::Session;
use solidcraft_engine::io::vfs::same_path_text;
use solidcraft_engine::thumbnail::DrawFailed;

use crate::SolveApp;
use crate::start_page;
use crate::ui_kit::{PreviewImage, PreviewShadow, PreviewTextures};

/// Recent designs kept.
pub const MAX_RECENT: usize = 12;
/// Pinned designs kept, on top of [`MAX_RECENT`].
pub const MAX_PINNED: usize = 20;
const THUMB: [usize; 2] = solidcraft_engine::io::THUMBNAIL_SIZE;

/// A design whose placed world holds more bodies than this gets no picture on Home (its card
/// shows without one). Each placed body is a copy of its part where it stands, made to draw the
/// picture: a large assembly placed a hundred times took tens of gigabytes for it, enough to
/// stall the machine while the design opened. One large assembly placed once is about 600.
const PICTURE_MAX_BODIES: usize = 5_000;

/// How many bodies the design's placed world holds, counted from the design: each component's
/// own bodies at each of its placements, as the world is placed, without placing anything.
fn placed_bodies(s: &Session) -> usize {
    let st = s.model.state();
    let mut per_component: HashMap<u64, usize> = HashMap::new();
    for c in s.doc.model_body_components(&st) {
        *per_component.entry(c).or_default() += 1;
    }
    if s.doc.occurrences.is_empty() {
        return st.bodies.len();
    }
    let placements = s.doc.placements();
    let root = if placements.iter().any(|(c, _, _)| *c == 0) { 0 } else { per_component.get(&0).copied().unwrap_or(0) };
    root + placements.iter().map(|(c, _, _)| per_component.get(c).copied().unwrap_or(0)).sum::<usize>()
}
const SAMPLE_PICTURES: [&[u8]; 6] = [
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/0.png")),
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/1.png")),
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/2.png")),
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/3.png")),
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/4.png")),
    include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/5.png")),
];

/// What a background job makes: a key ("sample:N" or a path), the picture, and for samples the
/// built design (opened at once when picked).
type Made = (String, Option<PreviewImage>, Option<Session>);

#[derive(Default)]
pub struct HomeState {
    section: Section,
    pub open: bool,
    /// Recent design paths (kept in the preferences): the pinned ones first, in the order they were
    /// pinned, then the others, newest first.
    pub recent: Vec<String>,
    /// The designs in `recent` that the user pinned (#35520): they stay on top, whatever else is
    /// opened, and Clear Recent keeps them.
    pub pinned: std::collections::BTreeSet<String>,
    pub opened_at: std::collections::BTreeMap<String, u64>,
    /// Designs the user removed from the list. Kept in the preferences so a host that rebuilds
    /// the recent list from its stored designs (the web build, see `sync_recents`) does not add
    /// them back. Opening or saving a design clears it from here.
    pub forgotten: std::collections::BTreeSet<String>,
    /// The Start page's recovery banner was closed (×): hidden until the next launch, while
    /// Recover still lists the designs.
    pub recovery_banner_hidden: bool,
    thumbs: HashMap<String, Option<PreviewTextures>>,
    /// Keys whose picture could not be made (an empty or unreadable design). Terminal: the card
    /// shows a placeholder instead of spinning forever. Cleared when the design is opened or saved
    /// (see `add_recent`), which asks for the picture again.
    failed: std::collections::HashSet<String>,
    samples: HashMap<usize, Session>,
    /// Keys asked for and not made yet.
    queued: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    rx: Option<std::sync::mpsc::Receiver<Made>>,
    /// Building a selected sample must not wait for a cold recent file.
    #[cfg(not(target_arch = "wasm32"))]
    sample_rx: Option<std::sync::mpsc::Receiver<Made>>,
    #[cfg(not(target_arch = "wasm32"))]
    /// The pictures of opened and saved designs being drawn, by key: one each, since a design
    /// can be opened before the picture of the one before it is taken up.
    remembering: Vec<(String, std::sync::mpsc::Receiver<Made>)>,
    /// Watches the designs the picture threads open and build, and stops them when the app
    /// closes ([`finish_pictures`]): closing must not wait for every cold recent file (#8398).
    #[cfg(not(target_arch = "wasm32"))]
    stop: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// What building recent designs for their cards may still take this launch, and the one being built.
    #[cfg(not(target_arch = "wasm32"))]
    cold: std::sync::Arc<ColdPictures>,
    /// The same for the selected sample's design. Apart from `stop`, which also ends when the recent
    /// files have had their time ([`COLD_PICTURES`]): a sample still opens after that.
    #[cfg(not(target_arch = "wasm32"))]
    sample_stop: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// A sample picked before its design was ready.
    wanted: Option<usize>,
    /// Whether each recent file is there, found off the window thread (a stat of a slow or
    /// disconnected drive must not hold up the page); unknown counts as there.
    present: HashMap<String, bool>,
    #[cfg(not(target_arch = "wasm32"))]
    present_asked: std::collections::HashSet<String>,
    #[cfg(not(target_arch = "wasm32"))]
    present_rx: Vec<std::sync::mpsc::Receiver<(String, u64, bool, Option<solidcraft_engine::io::ProvenanceSummary>)>>,
    /// What each recent design's provenance says (read without verifying): absent means not read
    /// yet, `Some(None)` unsigned, `Some(Some(summary))` signed.
    signed: HashMap<String, Option<solidcraft_engine::io::ProvenanceSummary>>,
    /// Bumped when a path's recent entry changes: an answer from an older presence/provenance
    /// request for the same path must not overwrite the newer one after a save.
    generation: HashMap<String, u64>,
}

impl HomeState {
    /// Wait for the background check of the recent files to answer (tests only).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn wait_for_existence_checks(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        // A path asked about again keeps its old `present` answer: `signed` says the new one is in.
        let waiting = |h: &Self, p: &String| !h.present.contains_key(p) || (h.present_asked.contains(p) && !h.signed.contains_key(p));
        while self.recent.iter().any(|p| waiting(self, p)) && std::time::Instant::now() < deadline {
            let answers: Vec<_> = self.present_rx.iter().flat_map(|rx| rx.try_iter()).collect();
            for (p, generation, there, summary) in answers {
                if self.generation.get(&p).copied().unwrap_or(0) == generation {
                    self.answered(p, there, summary);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Keep the background check's answer for a recent design.
    fn answered(&mut self, path: String, there: bool, summary: Option<solidcraft_engine::io::ProvenanceSummary>) {
        // Back again: a picture that could not be made while it was away is made now. Cleared
        // here, not when asked, so that a late failure of an earlier try cannot stay.
        if self.present.insert(path.clone(), there) == Some(false) && there {
            self.thumbs.remove(&path);
            self.failed.remove(&path);
        }
        self.signed.insert(path, summary);
    }
    pub fn ready_recents(&self) -> usize {
        self.recent.iter().filter(|p| self.thumbs.get(*p).is_some_and(Option::is_some)).count()
    }

    /// Whether a design's picture could not be made, so its card shows a placeholder rather than
    /// a spinner that would otherwise turn forever.
    fn thumb_failed(&self, key: &str) -> bool {
        self.failed.contains(key)
    }

    pub fn ready_samples(&self) -> usize {
        (0..solidcraft_engine::sample::samples().len()).filter(|i| self.thumbs.get(&format!("sample:{i}")).is_some_and(Option::is_some)).count()
    }

    pub fn show(&mut self, _rev: u64) {
        self.open = true;
        self.section = Section::Start;
        // Returning from another document cancels an earlier, unfinished sample selection.
        self.wanted = None;
        self.recheck_missing();
    }

    /// Ask again about the recent designs found missing: a drive may be plugged in since, or a
    /// file moved back. The mark stays until the new answer arrives.
    fn recheck_missing(&mut self) {
        for path in &self.recent {
            // Only an answered "not there" (its `signed` entry says it was answered), so a check
            // still under way is not started twice.
            if self.present.get(path) == Some(&false) && self.signed.remove(path).is_some() {
                #[cfg(not(target_arch = "wasm32"))]
                self.present_asked.remove(path);
            }
        }
    }

    /// How many designs at the top of `recent` are pinned.
    pub fn pinned_count(&self) -> usize {
        self.recent.iter().take_while(|p| self.pinned.contains(*p)).count()
    }

    /// Bring `recent` into its order, pinned designs first, and cut both parts to their sizes. For
    /// whoever changes the list: a design no longer in it is no longer pinned.
    pub fn arrange_recent(&mut self) {
        let (pinned, mut others): (Vec<String>, Vec<String>) = std::mem::take(&mut self.recent).into_iter().partition(|p| self.pinned.contains(p));
        self.recent = pinned;
        self.recent.truncate(MAX_PINNED);
        others.truncate(MAX_RECENT);
        self.pinned = self.recent.iter().cloned().collect();
        self.recent.extend(others);
    }

    /// Lists saved before pins can hold the same time for designs opened within one second: give
    /// each a time after the one opened before it, which an unpinned design goes back by. Times
    /// more than an hour out of order are from a clock that was wrong and stay.
    pub fn part_opening_times(&mut self) {
        let mut before: Option<u64> = None;
        for path in self.recent.iter().skip(self.pinned_count()).rev() {
            let Some(time) = self.opened_at.get_mut(path) else { continue };
            if let Some(before) = before
                && *time <= before
                && before - *time < 60 * 60
            {
                *time = before.saturating_add(1);
            }
            before = Some(*time);
        }
    }

    /// Pin a design of the list, under the ones pinned before it, or let it go back to its place
    /// among the others by when it was opened. Nothing happens past [`MAX_PINNED`].
    pub fn set_pinned(&mut self, path: &str, pin: bool) {
        let Some(at) = self.recent.iter().position(|p| p == path) else { return };
        let count = self.pinned_count();
        if (at < count) == pin || (pin && count >= MAX_PINNED) {
            return;
        }
        let design = self.recent.remove(at);
        if pin {
            self.recent.insert(count, design.clone());
            self.pinned.insert(design);
        } else {
            let opened = |p: &String| self.opened_at.get(p).copied().unwrap_or(0);
            let others = self.recent.iter().skip(count.saturating_sub(1));
            let newer = others.take_while(|p| opened(p) > opened(&design)).count();
            self.pinned.remove(&design);
            self.recent.insert(count.saturating_sub(1) + newer, design);
            self.arrange_recent();
        }
    }

    /// Put a design at the top of the recent list, or leave it in its place among the pinned ones.
    pub fn add_recent(&mut self, path: &str) {
        // Opened or saved just now, so reachable: the Mac App Store build keeps a bookmark to
        // reopen it after a relaunch (#26091). A no-op in every other build.
        solidcraft_bookmarks::remember(std::path::Path::new(path));
        // The same file spelt another way (`D:/a.sc` and `D:\a.sc` on Windows) is one entry (#27583).
        // Text only: the list is kept on the window thread, and a recent design may be on a slow share.
        if let Some(at) = self.recent.iter().take(self.pinned_count()).position(|p| same_path_text(p, path)) {
            if let Some(known) = self.recent.get_mut(at) {
                self.pinned.remove(known);
                self.pinned.insert(path.to_string());
                *known = path.to_string();
            }
        } else {
            self.recent.retain(|p| !same_path_text(p, path));
            self.recent.insert(0, path.to_string());
            self.arrange_recent();
        }
        self.opened_at.remove(path);
        self.opened_at.retain(|p, _| self.recent.contains(p));
        // Designs opened within one second still have times in their order, which an unpinned one
        // goes back by: a time just ahead of the clock is one of theirs. One further ahead is from
        // a clock that was wrong.
        let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let ahead = now..now.saturating_add(60 * 60);
        let now = self.opened_at.values().filter(|taken| ahead.contains(taken)).max().map_or(now, |last| last.saturating_add(1));
        self.opened_at.insert(path.to_string(), now);
        self.thumbs.remove(path);
        // A save can change what it says and whether it is there: ask again.
        self.signed.remove(path);
        *self.generation.entry(path.to_string()).or_default() += 1;
        #[cfg(not(target_arch = "wasm32"))]
        self.present_asked.remove(path);
        // Opening or saving a design undoes an earlier removal from the list.
        self.forgotten.retain(|p| !same_path_text(p, path));
        // A fresh open or save earns another attempt at the picture.
        self.failed.remove(path);
    }

    /// Ask again whether each recent design's file is there. A host whose files arrive after the
    /// page first draws (the web build reads its browser storage, which takes a moment after
    /// each reload) calls this once they are in: until then the answers were "missing", and
    /// they were kept, so a design stored in the browser stayed marked missing and got no picture.
    pub fn recheck_recent(&mut self) {
        for path in &self.recent {
            self.present.remove(path);
            self.signed.remove(path);
            self.thumbs.remove(path);
            self.failed.remove(path);
            *self.generation.entry(path.clone()).or_default() += 1;
            #[cfg(not(target_arch = "wasm32"))]
            self.present_asked.remove(path);
        }
    }

    /// Drop a design from the recent list and remember that the user did so, so a host that
    /// rebuilds the list from its stored designs (the web build) does not add it back.
    pub fn forget(&mut self, path: &str) {
        solidcraft_bookmarks::forget(std::path::Path::new(path));
        self.recent.retain(|p| !same_path_text(p, path));
        self.pinned.retain(|p| !same_path_text(p, path));
        self.opened_at.retain(|p, _| !same_path_text(p, path));
        self.thumbs.remove(path);
        self.signed.remove(path);
        *self.generation.entry(path.to_string()).or_default() += 1;
        self.forgotten.insert(path.to_string());
    }
}

/// A picture of a design, drawn as every file preview is ([`solidcraft_engine::thumbnail`]).
pub fn thumbnail(s: &Session) -> Option<PreviewImage> {
    render(s).ok().flatten().map(|picture| preview_image(&picture))
}

fn render(s: &Session) -> Result<Option<solidcraft_engine::thumbnail::Picture>, DrawFailed> {
    // Decided before anything is placed: placing the world is what costs.
    if placed_bodies(s) > PICTURE_MAX_BODIES {
        return Ok(None);
    }
    solidcraft_engine::thumbnail::try_render(s)
}

pub(crate) fn preview_image(picture: &solidcraft_engine::thumbnail::Picture) -> PreviewImage {
    PreviewImage { picture: egui::ColorImage::from_rgba_unmultiplied(THUMB, &picture.rgba), shadow: picture.shadow.clone().map(footprint) }
}

/// The engine's footprint mask, placed as the preview takes it: in parts of the picture.
fn footprint(mask: Vec<u8>) -> PreviewShadow {
    let [left, top, width, height] = solidcraft_engine::thumbnail::SHADOW_AREA.map(|v| v as f32);
    let [across, down] = THUMB.map(|v| v as f32);
    PreviewShadow {
        mask,
        size: solidcraft_engine::thumbnail::SHADOW_SIZE,
        area: egui::Rect::from_min_size(egui::pos2(left / across, top / down), egui::vec2(width / across, height / down)),
    }
}

/// File identity, not just its path: saving or replacing a design invalidates its picture.
#[cfg(not(target_arch = "wasm32"))]
fn cache_path(key: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(key).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    meta.len().hash(&mut h);
    // A file may carry a time before 1970 (an archive that kept none, a clock that was wrong): it is known by that as well,
    // or its design would be built at every launch.
    match meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => since.hash(&mut h),
        Err(before) => ("before 1970", before.duration()).hash(&mut h),
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()).hash(&mut h);
    }
    Some(pictures_dir()?.join(format!("{:016x}.png", h.finish())))
}

/// How long a picture no recent design has asked for is kept.
#[cfg(not(target_arch = "wasm32"))]
const KEEP_PICTURES: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// How long one launch builds recent designs for their cards alone, all of them together. Opening
/// or saving a design draws its picture anyway ([`remember_source`]), so a design without one is
/// rare, and a card's placeholder costs nothing: an idle Start page must not keep every core busy
/// for minutes (#24402, #28021). The design being built when it ends is asked to stop, and does at the next step of its
/// build: a file being read is read to its end first. No other design is started after it.
#[cfg(not(target_arch = "wasm32"))]
const COLD_PICTURES: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(test)]
thread_local! {
    /// A test that ages pictures on purpose keeps them in its own folder, so the once-a-run sweep
    /// another test starts cannot delete them between the aging and the read.
    static TEST_PICTURES: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Where Home keeps its pictures: the per-user cache folder, which is still there after a restart,
/// so a design that has not changed is not rebuilt for its picture at every launch.
#[cfg(not(target_arch = "wasm32"))]
fn pictures_dir() -> Option<std::path::PathBuf> {
    // Tests never touch the user's real folder.
    #[cfg(test)]
    let own = TEST_PICTURES.with(|d| d.borrow().clone()).unwrap_or_else(|| std::env::temp_dir().join("SolidCraft").join("thumbnails"));
    #[cfg(test)]
    let dir = Some(own);
    #[cfg(not(test))]
    let dir = Some(solidcraft_engine::recovery::cache_dir()?.join("thumbnails"));
    dir
}

/// Building the recent designs that have no picture: the time the launch has left for it, whatever number of lists
/// they are asked for in, and the mark of the design being built ([`no_picture_mark`]). The picture thread
/// and the closing app share it, so a mark is never written, or left behind, once the app is closing.
#[cfg(not(target_arch = "wasm32"))]
struct ColdPictures {
    /// When the app began to close. Apart from the rest, which is locked while a mark is written or deleted: the closing
    /// window must not wait for a slow drive.
    closing: std::sync::OnceLock<std::time::Instant>,
    cold: std::sync::Mutex<Cold>,
    /// How many times another window was found building the design: a test waits for the first.
    #[cfg(test)]
    elsewhere: std::sync::atomic::AtomicUsize,
}

#[cfg(not(target_arch = "wasm32"))]
struct Cold {
    left: std::time::Duration,
    /// When `left` ends for the list being built. Asked before each design, as the thread that stops the build
    /// ([`ColdPictures::time_up`]) can come late.
    until: Option<std::time::Instant>,
    /// A design was read for its card in this launch, or another window's was waited for: the ones after it have only the
    /// rest of the time.
    shared: bool,
    mark: Option<Mark>,
}

/// How many builds of a recent design may end with nothing known, not even that it has no picture: the app was ended
/// by the design, or went before it could take the mark back. The last of them is the answer, so a design that ends
/// the app is not built at every launch, and one that was only interrupted is tried again.
#[cfg(not(target_arch = "wasm32"))]
const TRIES: u64 = 2;

/// How long a design that another window is building is left before it is looked at again.
#[cfg(not(target_arch = "wasm32"))]
const ELSEWHERE: std::time::Duration = std::time::Duration::from_millis(100);

/// The mark of the design this app is building, locked until that is done: while it is, another window, or the next
/// start of the app, does not take it for an answer ([`gave_no_picture`]). The system lets go of it with the process.
/// Its length counts the builds started and not finished, and is [`TRIES`] once one has found that there is no picture.
#[cfg(not(target_arch = "wasm32"))]
struct Mark {
    path: std::path::PathBuf,
    held: std::fs::File,
    /// The builds it counted before this one.
    before: u64,
    /// Reading the design has begun: only then can the mark answer for it.
    begun: bool,
    /// The design has the launch's whole time, as none was read before it: when that is not enough, the mark answers.
    whole: bool,
    /// What this build ended with, where it says nothing final about the design.
    open: Option<Open>,
    /// It says that the design has no picture, so it stays.
    answers: bool,
}

/// Why a build that has ended leaves it open whether the design has a picture ([`Mark`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
enum Open {
    /// Designs before it had used a part of the time, and the rest was not enough: it does not count. The next launch, where
    /// those have their pictures, begins with this one.
    ShortOfTime,
    /// The renderer failed on its picture, or its file can't be read just now: it counts as a build that did not finish
    /// ([`TRIES`]).
    NotDrawn,
}

/// Why a recent design is not built ([`ColdPictures::start`]).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
enum NotBuilt {
    /// Another window is building it, and may soon have its picture.
    Elsewhere,
    /// The time is up, the app is closing, or its mark answers by now.
    Done,
}

#[cfg(not(target_arch = "wasm32"))]
impl Mark {
    /// Counts a build that starts, unless another window holds the mark or it has its [`TRIES`]: that is asked with the
    /// mark locked, as another window may have used the last one since it was read. `None` where no mark can be
    /// written: the design is built without one then.
    fn write(path: std::path::PathBuf) -> Result<Option<Self>, NotBuilt> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(held) = Self::open(&path) else { return Ok(None) };
        Self::hold(held, path).map(Some)
    }

    fn open(path: &std::path::Path) -> std::io::Result<std::fs::File> {
        std::fs::File::options().read(true).write(true).create(true).truncate(false).open(path)
    }

    /// Locks the mark opened as `held` and counts the build. The window that had it may have deleted it since it was
    /// opened, and a lock on a deleted file keeps nobody out and counts nothing. So the locked file must be the one at
    /// `path`: only its holder deletes a mark, so it then stays there. If it is not, the file there now is taken, a few
    /// times at most; when that is not enough, other windows are at the design, and it is asked for again later.
    fn hold(mut held: std::fs::File, path: std::path::PathBuf) -> Result<Self, NotBuilt> {
        for _ in 0..3 {
            // A drive that has no locks still keeps the mark.
            if matches!(held.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
                return Err(NotBuilt::Elsewhere);
            }
            if solidcraft_engine::io::vfs::is_at(&held, &path) {
                let started = held.metadata().map_or(0, |m| m.len());
                if started >= TRIES {
                    return Err(NotBuilt::Done);
                }
                let _ = held.set_len(started + 1);
                return Ok(Self { path, held, before: started, begun: false, whole: false, open: None, answers: false });
            }
            held = Self::open(&path).map_err(|_| NotBuilt::Elsewhere)?;
        }
        Err(NotBuilt::Elsewhere)
    }

    /// The design has no picture: from now on the mark is the answer.
    fn no_picture(&mut self) {
        let _ = self.held.set_len(TRIES);
        self.answers = true;
    }

    /// This build says nothing about the design (it was never read, or the closing app cut it off): the mark counts what
    /// it did before, as an earlier build may have ended the app.
    fn take_back(self) {
        if self.before == 0 {
            self.delete();
        } else {
            let _ = self.held.set_len(self.before);
        }
    }

    /// The design needs no mark: it has a picture, or no build of it counts. Emptied first: one that can't be deleted then
    /// counts no build.
    fn delete(self) {
        let _ = self.held.set_len(0);
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for ColdPictures {
    fn default() -> Self {
        Self::lasting(COLD_PICTURES)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Cold {
    fn time_is_up(&self) -> bool {
        self.left.is_zero() || self.until.is_some_and(|until| std::time::Instant::now() >= until)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ColdPictures {
    fn lasting(left: std::time::Duration) -> Self {
        Self {
            closing: std::sync::OnceLock::new(),
            cold: std::sync::Mutex::new(Cold { left, until: None, shared: false, mark: None }),
            #[cfg(test)]
            elsewhere: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cold> {
        self.cold.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn closing(&self) -> bool {
        self.closing.get().is_some()
    }

    /// Whether the app began to close before the time was up: that cut the design being built off, and says nothing of it.
    /// Told by when each happened, as the thread that stops the build ([`Self::time_up`]) can come after the close, and
    /// the one that deals with the mark then ([`Self::close`]) after the time.
    fn cut_off(&self, cold: &Cold) -> bool {
        self.closing.get().is_some_and(|closed| cold.until.is_none_or(|until| *closed < until))
    }

    /// A list of designs begins now, and has what is left of the time: until when.
    fn begin_list(&self) -> Option<std::time::Instant> {
        let mut cold = self.lock();
        cold.until = std::time::Instant::now().checked_add(cold.left);
        cold.until
    }

    #[cfg(test)]
    fn left(&self) -> std::time::Duration {
        self.lock().left
    }

    /// Marks a design before it is built, so one that ends the app is not built at every launch.
    ///
    /// # Errors
    ///
    /// Why it must not be built, now or in this launch.
    fn start(&self, mark: Option<std::path::PathBuf>) -> Result<(), NotBuilt> {
        let mut cold = self.lock();
        if self.closing() || cold.time_is_up() {
            return Err(NotBuilt::Done);
        }
        let mark = mark.map(Mark::write).transpose();
        // The wait for the other window is not this design's time to be built (#36829 review).
        cold.shared |= matches!(mark, Err(NotBuilt::Elsewhere));
        cold.mark = mark?.flatten();
        Ok(())
    }

    /// Reading the design started last begins now, unless its time is up or the app is closing. From here on its mark
    /// can answer for it: a design never read (no memory for it by now, or the time ran out just before) keeps its chance.
    fn begin(&self) -> bool {
        let mut cold = self.lock();
        let begins = !self.closing() && !cold.time_is_up();
        let whole = !cold.shared;
        cold.shared |= begins;
        if let Some(mark) = &mut cold.mark {
            (mark.begun, mark.whole) = (begins, whole);
        }
        begins
    }

    /// The renderer failed on the picture of the design started last, or its file can't be read just now. After the time it
    /// is the time that says what is known of the design, as when nothing had failed ([`Self::built`]).
    fn not_drawn(&self) {
        let mut cold = self.lock();
        if !cold.time_is_up()
            && let Some(mark) = &mut cold.mark
        {
            mark.open.get_or_insert(Open::NotDrawn);
        }
    }

    /// The design started last is done: with a `picture` it needs no mark, and one never read, that had only the rest of the
    /// time, or that the closing app cut off, leaves the mark as it was ([`Mark::take_back`]). Done under the lock, so [`Self::close`] is not done before it is.
    fn built(&self, picture: bool) {
        let mut cold = self.lock();
        let (time_is_up, cut_off) = (cold.time_is_up(), self.cut_off(&cold));
        let Some(mut mark) = cold.mark.take() else { return };
        // The build can end before the thread that stops it has said that its time is up ([`Self::time_up`]).
        if time_is_up && !mark.whole {
            mark.open.get_or_insert(Open::ShortOfTime);
        }
        if picture {
            mark.delete();
        } else if !mark.begun || cut_off && !mark.answers {
            mark.take_back();
        } else {
            match mark.open.filter(|_| !mark.answers) {
                Some(Open::ShortOfTime) => mark.take_back(),
                // The mark has counted this build, and says so once it is let go of.
                Some(Open::NotDrawn) => {}
                None => mark.no_picture(),
            }
        }
    }

    /// Another file is at the design's path than when it was started, and may be what was read: the build says nothing
    /// about the design of the mark.
    fn replaced(&self) {
        if let Some(mark) = self.lock().mark.take() {
            mark.take_back();
        }
    }

    /// The time is up: the design being built stops. If it had all of the time its mark is the answer; one that had the rest
    /// that others left is tried again ([`Open::ShortOfTime`]). A failure before that stays what is known of it
    /// ([`Open::NotDrawn`]). Neither when the app began to close before that
    /// ([`Self::cut_off`]), however long the mark waits to be deleted.
    fn time_up(&self, stop: &solidcraft_engine::doc::progress::Progress) {
        let mut cold = self.lock();
        cold.left = std::time::Duration::ZERO;
        stop.cancel();
        if !self.cut_off(&cold)
            && let Some(mark) = cold.mark.as_mut().filter(|m| m.begun)
        {
            if mark.whole && mark.open.is_none() {
                mark.no_picture();
            } else {
                mark.open.get_or_insert(Open::ShortOfTime);
            }
        }
    }

    /// Waits for the designs of one list to be done (`end` closes), and no longer than `until`: the time it took to
    /// start the thread that waits is a part of theirs.
    fn watch_time(&self, until: Option<std::time::Instant>, end: &std::sync::mpsc::Receiver<()>, stop: &solidcraft_engine::doc::progress::Progress) {
        let left = until.map_or(std::time::Duration::MAX, |until| until.saturating_duration_since(std::time::Instant::now()));
        if end.recv_timeout(left) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            self.time_up(stop);
        }
    }

    /// `spent` of the time went on a list of designs.
    fn spend(&self, spent: std::time::Duration) {
        let mut cold = self.lock();
        cold.left = cold.left.saturating_sub(spent);
        cold.until = None;
    }

    /// The app is closing. That says nothing about a design cut off before its time was up, so its mark is taken back now: the
    /// build may outlast the process (a file being read does not notice that it is stopped). On a thread of its own,
    /// which the closing window waits for as long as it can spare: the channel closes once that is done. A mark the
    /// app leaves behind because its drive took longer than that counts as one build not finished ([`TRIES`]). A design
    /// whose time was up before the close keeps what that says of it ([`Self::time_up`]), whichever thread comes first.
    fn close(self: &std::sync::Arc<Self>) -> std::sync::mpsc::Receiver<()> {
        self.closing.get_or_init(std::time::Instant::now);
        let (done, gone) = std::sync::mpsc::channel();
        let this = self.clone();
        let _ = std::thread::Builder::new().name("thumbnails mark".into()).spawn(move || {
            let mut cold = this.lock();
            let cut_off = this.cut_off(&cold);
            if let Some(mark) = cold.mark.as_mut().filter(|m| !cut_off && m.begun && m.whole && m.open.is_none()) {
                mark.no_picture();
            }
            // One that failed before the time was up is counted, as when its build comes first ([`Self::built`]).
            if let Some(mark) = cold.mark.take_if(|m| !m.answers)
                && (cut_off || !mark.begun || !matches!(mark.open, Some(Open::NotDrawn)))
            {
                mark.take_back();
            }
            drop(cold);
            drop(done);
        });
        gone
    }
}

/// The mark kept in place of a design's picture once building it for its card gave none (it is too
/// large to draw, took too long, or ended the app [`TRIES`] times). It goes by the file's identity like the
/// picture, so a changed file is tried again, and [`clean_old_pictures`] deletes it as it does a picture.
#[cfg(not(target_arch = "wasm32"))]
fn no_picture_mark(key: &str) -> Option<std::path::PathBuf> {
    let path = cache_path(key)?;
    // Windows' own number of the file, which its path, size and times do not hold: another file put
    // there with all of them kept is tried. The pictures' names stay as they were, or every one kept
    // would be drawn again.
    #[cfg(windows)]
    if let Ok(file) = same_file::Handle::from_path(key) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        file.hash(&mut h);
        let name = path.file_stem()?.to_str()?;
        return Some(path.with_file_name(format!("{name}-{:016x}.none", h.finish())));
    }
    Some(path.with_extension("none"))
}

/// Whether building the design before gave no picture: its mark says so, or counts [`TRIES`] builds that did not finish,
/// and no window that is still building it holds it ([`Mark`]). A mark asked for is in use, so it is kept as a picture
/// is ([`cached`]); one that can't be read or touched still stands.
#[cfg(not(target_arch = "wasm32"))]
fn gave_no_picture(key: &str) -> bool {
    let Some(mark) = no_picture_mark(key) else { return false };
    let held = match std::fs::File::options().read(true).write(true).open(&mark) {
        // None, or gone since the picture was looked for: another window may just have made it.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(_) => std::fs::File::open(&mark),
        held => held,
    };
    let Ok(held) = held else { return true };
    // Locked until it is marked as in use: another window's sweep of old ones ([`clean_old_pictures`]) leaves a locked mark
    // alone, and finds it new after.
    if matches!(held.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock)) || held.metadata().is_ok_and(|m| m.is_file() && m.len() < TRIES) {
        return false;
    }
    let _ = held.set_modified(std::time::SystemTime::now());
    true
}

/// Delete the pictures not read for [`KEEP_PICTURES`], once a run, off the window thread: saving a
/// design leaves its earlier picture behind (the file's identity changed), and nothing else removes it.
#[cfg(not(target_arch = "wasm32"))]
fn clean_old_pictures() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Some(dir) = pictures_dir() {
            solidcraft_engine::slicer_files::sweep(&dir, std::time::SystemTime::now(), KEEP_PICTURES);
        }
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn cached(key: &str) -> Option<PreviewImage> {
    let path = cache_path(key)?;
    if std::fs::metadata(&path).ok()?.len() > MAX_PICTURE_BYTES as u64 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let img = decode_thumbnail(bytes)?;
    // A picture still in use is not old: [`clean_old_pictures`] goes by this time.
    let _ = std::fs::File::options().write(true).open(&path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Some(img)
}

const MAX_PICTURE_BYTES: usize = 512 * 1024;

fn decode_thumbnail(bytes: Vec<u8>) -> Option<PreviewImage> {
    checked_thumbnail(bytes).ok()
}

/// Decode a picture with the bounds every card uses, or say why it can't be shown.
fn checked_thumbnail(bytes: Vec<u8>) -> Result<PreviewImage, String> {
    if bytes.len() > MAX_PICTURE_BYTES {
        return Err(format!("{} KiB, over the {} KiB limit", bytes.len().div_ceil(1024), MAX_PICTURE_BYTES / 1024));
    }
    let png = || image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png);
    let (width, height) = png().into_dimensions().map_err(|_| "not a readable PNG".to_string())?;
    if [width as usize, height as usize] != THUMB {
        return Err(format!("{width} x {height} pixels, not {} x {}", THUMB[0], THUMB[1]));
    }
    let mut reader = png();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(THUMB[0] as u32);
    limits.max_image_height = Some(THUMB[1] as u32);
    limits.max_alloc = Some((THUMB[0] * THUMB[1] * 8) as u64);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| "not a readable PNG".to_string())?.to_rgba8();
    // A capture with no visible pixels is unusable: try the portable picture or rebuild it.
    if !image.as_raw().iter().skip(3).step_by(4).any(|alpha| *alpha != 0) {
        return Err("every pixel is transparent".into());
    }
    Ok(PreviewImage {
        picture: egui::ColorImage::from_rgba_unmultiplied(THUMB, image.as_raw()),
        shadow: solidcraft_engine::thumbnail::shadow(&bytes).map(footprint),
    })
}

/// Imported STEP/mesh files open as unsaved designs, with no session path. Cache their
/// pictures under the source file identity too, so Home need not reimport them on each launch.
#[cfg(any(test, target_arch = "wasm32"))]
pub(crate) fn remember_file(s: &Session, key: &str) -> Option<PreviewImage> {
    #[cfg(not(target_arch = "wasm32"))]
    let identity = cache_path(key);
    remember_at(
        s,
        key,
        #[cfg(not(target_arch = "wasm32"))]
        identity,
    )
}

fn remember_at(s: &Session, key: &str, #[cfg(not(target_arch = "wasm32"))] identity: Option<std::path::PathBuf>) -> Option<PreviewImage> {
    // Off the window's thread: the app may still be setting up the renderer that draws it (#1210).
    #[cfg(not(target_arch = "wasm32"))]
    solidcraft_engine::capture::wait_for_renderer(std::time::Duration::from_secs(60));
    draw_at(
        s,
        key,
        #[cfg(not(target_arch = "wasm32"))]
        identity,
    )
    .ok()
    .flatten()
}

/// [`remember_at`] with the renderer there is now, waiting for none.
fn draw_at(
    s: &Session,
    key: &str,
    #[cfg(not(target_arch = "wasm32"))] identity: Option<std::path::PathBuf>,
) -> Result<Option<PreviewImage>, DrawFailed> {
    #[cfg(target_arch = "wasm32")]
    let _ = key;
    let Some(drawn) = render(s)? else { return Ok(None) };
    #[cfg(not(target_arch = "wasm32"))]
    store_picture(key, identity, &drawn);
    Ok(Some(preview_image(&drawn)))
}

#[cfg(not(target_arch = "wasm32"))]
fn store_picture(key: &str, identity: Option<std::path::PathBuf>, drawn: &solidcraft_engine::thumbnail::Picture) {
    if let Some(path) = identity.filter(|p| cache_path(key).as_ref() == Some(p))
        && let Some(bytes) = solidcraft_engine::thumbnail::encode(drawn)
        && let Some(dir) = path.parent()
        && std::fs::create_dir_all(dir).is_ok()
    {
        let _ = solidcraft_engine::io::write_atomic(&path, &bytes, false);
    }
}

/// Tells the threads drawing Home pictures to stop, without waiting for them, and has the mark of a recent design cut
/// off by it taken back: the channel closes once it is gone ([`ColdPictures::close`]).
#[cfg(not(target_arch = "wasm32"))]
fn stop_pictures(h: &HomeState) -> std::sync::mpsc::Receiver<()> {
    // First: a design that stops must find that the app is closing, or it would keep its mark.
    let mark = h.cold.close();
    h.stop.cancel();
    h.sample_stop.cancel();
    mark
}

/// [`stop_pictures`], waiting up to `within` for the mark alone: this process may end right after, and the mark
/// would then answer for a design that never had its time.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn stop_pictures_within(h: &HomeState, within: std::time::Duration) {
    let _ = stop_pictures(h).recv_timeout(within);
}

/// Waits up to `within` for the threads drawing Home pictures, and drops what they made: the
/// window is going, and a picture still on the GPU as the process exits can crash the driver.
/// They are told to stop first: the design being built stops at its next feature and the cold
/// recent files after it are left alone, so closing waits for one picture at most, not for every
/// recent design to be imported and rebuilt (#8398).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn finish_pictures(h: &mut HomeState, within: std::time::Duration) {
    let end = std::time::Instant::now() + within;
    let mark = stop_pictures(h);
    let remembering = std::mem::take(&mut h.remembering).into_iter().map(|(_, rx)| rx);
    for rx in [h.rx.take(), h.sample_rx.take()].into_iter().flatten().chain(remembering) {
        // Each thread sends what it made and ends; its channel closes when it has.
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            if let Err(std::sync::mpsc::RecvTimeoutError::Disconnected) = rx.recv_timeout(left) {
                break;
            }
        }
    }
    // Last: a drive that does not answer must not take the time of a picture still on the GPU.
    let _ = mark.recv_timeout(end.saturating_duration_since(std::time::Instant::now()));
}

/// A Home picture is being drawn off the UI thread.
#[cfg(test)]
pub(crate) fn remembering(h: &HomeState) -> bool {
    !h.remembering.is_empty()
}

pub(crate) fn remember_session(h: &mut HomeState, s: &Session) {
    if let Some(path) = s.path.as_deref() {
        remember_source(h, s, path);
    }
}

/// Draw an opened file's picture after adoption, including imports with no save path.
pub(crate) fn remember_source(h: &mut HomeState, s: &Session, key: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let identity = cache_path(key);
        let snapshot = s.scratch();
        let source = key.to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new()
            .name("saved-thumbnail".into())
            .spawn(move || {
                let img = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| remember_at(&snapshot, &source, identity))).ok().flatten();
                let _ = tx.send((source, img, None));
            })
            .is_ok()
        {
            // A newer picture of the same design replaces the one still being drawn.
            h.remembering.retain(|(k, _)| k != key);
            h.remembering.push((key.to_owned(), rx));
            h.queued.retain(|k| k != key);
            h.thumbs.insert(key.to_owned(), None);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (h, s, key);
    }
}

pub(crate) fn install(h: &mut HomeState, ctx: &egui::Context, key: &str, img: Option<PreviewImage>) {
    match img {
        Some(i) => {
            let tex = PreviewTextures::load(ctx, &format!("thumb:{key}"), i);
            h.thumbs.insert(key.to_string(), Some(tex));
            h.failed.remove(key);
        }
        // The job finished with no picture: an empty design, or one that could not be read. Mark
        // it so the card stops spinning and shows a placeholder (#4655).
        None => {
            h.thumbs.insert(key.to_string(), None);
            h.failed.insert(key.to_string());
        }
    }
}

/// A thumbnail only needs the final visible state. Read it view-only, without
/// replaying the timeline or starting a background rebuild for a saved design.
#[cfg(not(target_arch = "wasm32"))]
fn picture_session(key: &str) -> Option<Session> {
    if solidcraft_engine::io::is_design_container_path(std::path::Path::new(key))
        && !past_the_size_limit(key)
        && let Ok(file) = solidcraft_engine::io::read_design_file_once(key, None::<fn(_)>, false)
        && let Some(saved) = file.model.as_ref().or(file.stale.as_ref())
        && let Some(view) = Session::provisional_showing(file.doc, saved)
    {
        return Some(view);
    }
    // Imports and designs with no usable saved state still need an ordinary open.
    let mut s = Session::default();
    s.set_answers_import_checks(false);
    s.execute("doc.open", &serde_json::json!({ "path": key })).ok()?;
    Some(s)
}

/// A file's picture for the parts library (on a worker thread): the one it already has, or,
/// for a file without one, drawn by opening it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn part_picture(key: &str) -> Option<PreviewImage> {
    let identity = cache_path(key);
    if let Some(img) = picture(key) {
        return Some(img);
    }
    let s = picture_session(key)?;
    solidcraft_engine::capture::wait_for_renderer(std::time::Duration::from_secs(60));
    let drawn = solidcraft_engine::thumbnail::library_picture(&s, placed_bodies(&s), crate::file_load::preview_work_fits)?;
    store_picture(key, identity, &drawn);
    Some(preview_image(&drawn))
}

/// Upload a picture into a texture map (the parts library's).
pub(crate) fn install_texture(map: &mut HashMap<String, Option<PreviewTextures>>, ctx: &egui::Context, key: &str, img: Option<PreviewImage>) {
    let tex = img.map(|i| PreviewTextures::load(ctx, &format!("library:{key}"), i));
    map.insert(key.to_string(), tex);
}

/// Read a disposable picture without evaluating, importing or meshing a model.
fn picture(key: &str) -> Option<PreviewImage> {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(img) = cached(key) {
        return Some(img);
    }
    solidcraft_engine::io::read_design_thumbnail_file(key).and_then(decode_thumbnail)
}

/// A sample's shipped picture. Its model is built only when the sample is selected. A picture
/// the card can't use is logged with the reason: the card shows its placeholder instead.
fn sample_picture(i: usize) -> Option<PreviewImage> {
    checked_thumbnail(SAMPLE_PICTURES.get(i)?.to_vec())
        .map_err(|why| {
            let name = solidcraft_engine::sample::samples().get(i).map_or("?", |s| s.name);
            log::warn!("Start page: the picture of sample {i} ({name}) is not shown: {why}. See assets/samples/README.md.");
        })
        .ok()
}

/// Build what a key stands for (on the web, which has no threads; elsewhere [`make_watched`]).
#[cfg(any(test, target_arch = "wasm32"))]
fn make(key: &str) -> Made {
    make_unless(key, &|| false, &|| true, &|| {})
}

/// [`make`] on a picture thread watched by `stop` ([`HomeState::stop`]): once stopped, the
/// design is built no further and no picture is drawn or cached.
#[cfg(not(target_arch = "wasm32"))]
fn make_watched(key: &str, stop: &std::sync::Arc<solidcraft_engine::doc::progress::Progress>) -> Made {
    make_begun(key, stop, &|| true, &|| {})
}

/// [`make_watched`], which reads a design only if `begin` lets it ([`ColdPictures::begin`]), and says when its picture was
/// `not_drawn` ([`ColdPictures::not_drawn`]).
#[cfg(not(target_arch = "wasm32"))]
fn make_begun(key: &str, stop: &std::sync::Arc<solidcraft_engine::doc::progress::Progress>, begin: &dyn Fn() -> bool, not_drawn: &dyn Fn()) -> Made {
    if stop.is_cancelled() {
        return (key.to_string(), None, None);
    }
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        solidcraft_engine::doc::progress::watch(stop.clone(), || make_unless(key, &|| stop.is_cancelled(), begin, not_drawn))
    }));
    made.unwrap_or_else(|_| (key.to_string(), None, None))
}

/// What a card's design is built in. A sample's is the design a person gets when they open it
/// ([`open_sample`]); a file's is only for its picture.
fn empty_for(sample: Option<usize>) -> Session {
    if sample.is_some() { Session::new_design("Sample") } else { Session::default() }
}

/// [`make`], with no picture once `stopped` says so: a build stopped part way is not the design,
/// and its picture must not be cached as the design's. `begin` is asked right before a design is read, and `not_drawn` told
/// that the renderer failed on its picture, or that its file can't be read just now.
#[cfg_attr(target_arch = "wasm32", expect(unused_variables, reason = "the web keeps no mark of a design"))]
fn make_unless(key: &str, stopped: &dyn Fn() -> bool, begin: &dyn Fn() -> bool, not_drawn: &dyn Fn()) -> Made {
    let sample = key.strip_prefix("sample:").and_then(|i| i.parse::<usize>().ok());
    if sample.is_none()
        && let Some(img) = picture(key)
    {
        return (key.to_string(), Some(img), None);
    }
    let mut s = empty_for(sample);
    // The file as it is before it is read: one saved over meanwhile does not take this picture as its own.
    #[cfg(not(target_arch = "wasm32"))]
    let identity = sample.is_none().then(|| cache_path(key)).flatten();
    // A picture shows the parts as read: it does not wait for the check of them.
    s.set_answers_import_checks(false);
    let built = match sample {
        Some(i) => solidcraft_engine::sample::samples().get(i).is_some_and(|smp| {
            let ok = s.run_script(&(smp.script)()).is_ok();
            s.doc_mut().name = smp.name.to_string();
            s.undo.clear();
            s.mark_saved();
            ok
        }),
        // A recent STEP file that may need more memory than the machine can spare is not imported
        // for its picture: Home's card shows its placeholder, and opening it stays the person's choice (#28021).
        // Nor is a file over the largest size to open, before its reading has begun: that size can be raised, so the
        // refusal says nothing of the design.
        None if too_big_for_a_picture(key) || past_the_size_limit(key) => false,
        None => {
            let open = || begin() && s.execute("doc.open", &serde_json::json!({ "path": key })).is_ok();
            let (read, unread) = solidcraft_engine::io::vfs::noting_unread(open);
            #[cfg(target_arch = "wasm32")]
            let _ = unread;
            // A file that could not be read just then (its drive is away, another program has it) says nothing of the design.
            #[cfg(not(target_arch = "wasm32"))]
            if !read && (unread || std::fs::File::open(key).is_err()) {
                not_drawn();
            }
            read
        }
    };
    if !built || stopped() {
        return (key.to_string(), None, None);
    }
    if sample.is_some() {
        // Keep the first viewport frame warm even though the preview needs no new render.
        crate::open_meshing::session_world(&s).warm_meshes(|| true);
    }
    let img = match sample {
        Some(i) => sample_picture(i),
        // The picture thread has waited for the renderer before the first design ([`build_cold`]), and the time a
        // design has must not go on waiting for it again.
        #[cfg(not(target_arch = "wasm32"))]
        None => draw_at(&s, key, identity).unwrap_or_else(|DrawFailed| {
            not_drawn();
            None
        }),
        #[cfg(target_arch = "wasm32")]
        None => remember_file(&s, key),
    };
    (key.to_string(), img, sample.map(|_| s))
}

/// A file Home must not import just to draw its card: a STEP file the machine may not have the
/// memory to read ([`solidcraft_engine::io::limits::memory_short`]). The same file still opens when asked for.
fn too_big_for_a_picture(key: &str) -> bool {
    solidcraft_engine::io::vfs::len(key).ok().and_then(|size| solidcraft_engine::io::limits::memory_short(key, size)).is_some()
}

/// Whether opening the file is refused for its size: past the largest size set in Preferences for its kind,
/// told by its name as `doc.open` tells it.
fn past_the_size_limit(key: &str) -> bool {
    use solidcraft_engine::io::{self, limits::Kind};
    // A board has a limit of its own, and a KiCad project is opened as the board beside it. That one's size is not a part
    // of the project's mark, so a mark would answer for the project after its board was made smaller.
    if io::is_kicad_path(key)
        && let Ok(board) = io::kicad_board_path(std::path::Path::new(key))
        && io::vfs::len(&board.to_string_lossy()).is_ok_and(|size| size > io::MAX_KICAD_BYTES as u64)
    {
        return true;
    }
    let kind = if io::is_design_path(key) || io::is_drawing_path(key) {
        Kind::Design
    } else if io::is_point_cloud_path(key) {
        Kind::PointCloud
    } else if io::formats::target_of(key).is_some() {
        Kind::Step
    } else {
        // A name that says nothing (`part.sc.bak`) is read as a design.
        Kind::Design
    };
    io::vfs::len(key).is_ok_and(|size| size > kind.limit())
}

/// Send every readable picture before starting any cold model work. A portable picture in a
/// later file must not wait for an earlier STEP import or legacy design rebuild. A design that gave no
/// picture before is answered here too ([`gave_no_picture`]).
#[cfg(not(target_arch = "wasm32"))]
fn read_pictures(keys: Vec<String>, tx: &std::sync::mpsc::Sender<Made>) -> Option<Vec<String>> {
    let mut cold = Vec::new();
    for key in keys {
        if let Some(i) = key.strip_prefix("samplepic:").and_then(|i| i.parse::<usize>().ok()) {
            tx.send((format!("sample:{i}"), sample_picture(i), None)).ok()?;
            continue;
        }
        match std::panic::catch_unwind(|| picture(&key)).ok().flatten() {
            Some(img) => tx.send((key, Some(img), None)).ok()?,
            None if gave_no_picture(&key) => tx.send((key, None, None)).ok()?,
            None => cold.push(key),
        }
    }
    Some(cold)
}

/// Send the pictures already there, then `sweep` the old ones ([`clean_old_pictures`]): reading a
/// picture marks it as in use, so the recent designs' pictures are kept even after a month without
/// a launch, and only those of designs that went cold are rebuilt. Returns those designs.
#[cfg(not(target_arch = "wasm32"))]
fn read_then_sweep(mut keys: Vec<String>, tx: &std::sync::mpsc::Sender<Made>, sweep: impl FnOnce()) -> Option<Vec<String>> {
    // Prefer local PNGs; even the metadata checks belong off the window thread.
    keys.sort_by_key(|k| !cache_path(k).is_some_and(|p| p.exists()));
    let cold = read_pictures(keys, tx);
    sweep();
    cold
}

#[cfg(not(target_arch = "wasm32"))]
fn start_jobs(h: &mut HomeState) {
    if h.rx.is_some() || h.queued.is_empty() {
        return;
    }
    let keys = std::mem::take(&mut h.queued);
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, budget) = (h.stop.clone(), h.cold.clone());
    let spawned = std::thread::Builder::new().name("thumbnails".into()).spawn(move || {
        let Some(cold) = read_then_sweep(keys, &tx, clean_old_pictures) else { return };
        build_cold(cold, &tx, &stop, &budget);
    });
    if spawned.is_ok() {
        h.rx = Some(rx);
    }
}

/// Whether a design just drawn will not be built again. One stopped while its picture was being kept has none for the next
/// launch, though this one shows it: its mark stays, or it would use up the time of every launch. A file in the picture's
/// place that is not one, from before, is none either ([`cached`]).
#[cfg(not(target_arch = "wasm32"))]
fn needs_no_mark(key: &str, stop: &solidcraft_engine::doc::progress::Progress) -> bool {
    !stop.is_cancelled() || cached(key).is_some()
}

/// The answer for a recent design that is not built: the picture it has by now, as another window may have made or
/// saved it since the list was read, or none. A closing app reads no more.
#[cfg(not(target_arch = "wasm32"))]
fn unbuilt(key: String, budget: &ColdPictures) -> Made {
    let img = if budget.closing() { None } else { std::panic::catch_unwind(|| picture(&key)).ok().flatten() };
    (key, img, None)
}

/// Build the recent designs that have no picture, one after another, for as long as the launch has
/// left for them (`budget`), and send what each gave. The one being built when the time is up stops
/// there, and the rest keep their placeholder, unless they have a picture by now ([`unbuilt`]). A design that
/// gave no picture is not built again until its file changes ([`no_picture_mark`]); one there is not the memory for now is tried again. One that
/// another window is building comes after the rest, once that window is done with it: its picture is shown then.
#[cfg(not(target_arch = "wasm32"))]
fn build_cold(
    cold: Vec<String>,
    tx: &std::sync::mpsc::Sender<Made>,
    stop: &std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    budget: &std::sync::Arc<ColdPictures>,
) {
    if cold.is_empty() {
        return;
    }
    // The time is for the designs: a slow graphics start must not use it up.
    solidcraft_engine::capture::wait_for_renderer_unless(std::time::Duration::from_secs(60), &|| stop.is_cancelled());
    let started = std::time::Instant::now();
    let until = budget.begin_list();
    let (ended, end) = std::sync::mpsc::channel::<()>();
    let limit = {
        let (budget, stop) = (budget.clone(), stop.clone());
        std::thread::Builder::new().name("thumbnails limit".into()).spawn(move || budget.watch_time(until, &end, &stop))
    };
    let mut left: std::collections::VecDeque<_> = cold.into();
    while let Some(key) = left.pop_front() {
        // The time is up (an earlier list may have used it), or the app is closing: every card left
        // still gets its answer, so none waits for a picture for ever.
        let made = if limit.is_err() || stop.is_cancelled() || too_big_for_a_picture(&key) {
            unbuilt(key, budget)
        } else {
            let mark = no_picture_mark(&key);
            match budget.start(mark.clone()) {
                Err(NotBuilt::Elsewhere) => {
                    #[cfg(test)]
                    budget.elsewhere.fetch_add(1, std::sync::atomic::Ordering::Release);
                    left.push_back(key);
                    std::thread::sleep(ELSEWHERE);
                    continue;
                }
                Err(NotBuilt::Done) => unbuilt(key, budget),
                Ok(()) => {
                    // A picture another window has made meanwhile is read, not made again ([`make_unless`]).
                    let made = make_begun(&key, stop, &|| budget.begin(), &|| budget.not_drawn());
                    if no_picture_mark(&key) == mark {
                        budget.built(made.1.is_some() && needs_no_mark(&key, stop));
                    } else {
                        budget.replaced();
                    }
                    made
                }
            }
        };
        if tx.send(made).is_err() {
            break;
        }
    }
    drop(ended);
    budget.spend(started.elapsed());
}

#[cfg(not(target_arch = "wasm32"))]
fn start_sample(h: &mut HomeState) {
    let Some(i) = h.wanted.filter(|i| !h.samples.contains_key(i)) else { return };
    if h.sample_rx.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = h.sample_stop.clone();
    if std::thread::Builder::new()
        .name("selected-sample".into())
        .spawn(move || {
            let made = make_watched(&format!("sample:{i}"), &stop);
            let _ = tx.send(made);
        })
        .is_ok()
    {
        h.sample_rx = Some(rx);
    }
}

/// Take finished pictures and designs (one job per frame on the web, where there are no
/// threads).
fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let mut done: Vec<Made> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let mut remembered: Vec<Made> = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    {
        start_sample(&mut app.home);
        if let Some(rx) = &app.home.sample_rx {
            match rx.try_recv() {
                Ok(m) => {
                    done.push(m);
                    app.home.sample_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => app.home.sample_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(16)),
            }
        }
        app.home.remembering.retain(|(_, rx)| match rx.try_recv() {
            Ok(m) => {
                remembered.push(m);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
        });
        if !app.home.remembering.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        start_jobs(&mut app.home);
        if let Some(rx) = &app.home.rx {
            loop {
                match rx.try_recv() {
                    Ok(m) => {
                        // A cold job started before a save/open cannot overwrite its fresh picture.
                        if m.0.starts_with("sample:") || !app.home.thumbs.get(&m.0).is_some_and(Option::is_some) {
                            done.push(m);
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        app.home.rx = None;
                        break;
                    }
                }
            }
        }
        done.append(&mut remembered);
        if app.home.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    #[cfg(target_arch = "wasm32")]
    if let Some(i) = app.home.wanted {
        done.push(make(&format!("sample:{i}")));
        ctx.request_repaint();
    } else if !app.home.queued.is_empty() {
        let key = app.home.queued.remove(0);
        done.push(make(&key));
        ctx.request_repaint();
    }
    for (key, img, session) in done {
        // A picture sent ahead of the build has no session either; only a build with nothing failed.
        if session.is_none() && img.is_none() && key.starts_with("sample:") && app.home.wanted.is_some_and(|w| key == format!("sample:{w}")) {
            app.home.wanted = None;
            app.set_localized_status(tr!(app, "home.sample_failed", key = &key), true);
        }
        // A failed sample build keeps its shipped preview, so never overwrite a sample that
        // already has a picture with an empty result. A recent with no picture, though, must
        // settle into a terminal "failed" state so its card stops spinning (#4655); `install`
        // records that.
        let is_sample = key.starts_with("sample:");
        let already_ready = app.home.thumbs.get(&key).is_some_and(Option::is_some);
        if img.is_some() || (!is_sample && !already_ready) || !app.home.thumbs.contains_key(&key) {
            install(&mut app.home, ctx, &key, img);
        }
        if let (Some(s), Some(i)) = (session, key.strip_prefix("sample:").and_then(|i| i.parse::<usize>().ok())) {
            app.home.samples.insert(i, s);
        }
    }
    if let Some(i) = app.home.wanted
        && app.home.samples.contains_key(&i)
    {
        app.home.wanted = None;
        open_sample(app, i);
    } else if app.home.wanted.is_some() {
        // A selection can change while another sample finishes; schedule the next build.
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }
}

/// Ask for a key's picture (once: an empty entry marks it as asked for).
fn want(h: &mut HomeState, key: &str) {
    if !h.thumbs.contains_key(key) {
        h.queued.push(key.to_string());
        h.thumbs.insert(key.to_string(), None);
    }
}

/// Open a built-in sample: a design of its own, from the one made for its picture.
pub fn open_sample(app: &mut SolveApp, i: usize) {
    match app.home.samples.get(&i) {
        Some(s) => {
            let mut copy = s.opened_copy();
            copy.mark_saved();
            crate::documents::adopt(app, copy);
            app.home.open = false;
        }
        None if i < solidcraft_engine::sample::samples().len() => {
            app.home.open = true;
            app.home.wanted = Some(i);
        }
        None => {}
    }
}

/// Is this recent design there to open: in memory, or something the host can bring back?
pub fn available(app: &SolveApp, path: &str) -> bool {
    app.home.present.get(path).copied().unwrap_or(true) || app.services.can_restore.as_ref().is_some_and(|can| can(path))
}

pub fn open_recent(app: &mut SolveApp, path: &str) {
    if !solidcraft_engine::io::vfs::exists(path) {
        if let Some(restore) = app.services.restore_file.as_ref().filter(|_| available(app, path)) {
            restore(path);
            return;
        }
        app.set_localized_status(tr!(app, "home.recent_gone", path = &crate::display_user_path(path)), true);
        return;
    }
    app.open_chosen_file(path);
}

/// Find out whether the recent files are there: on a thread, so the page never waits on a drive.
fn ask_present(h: &mut HomeState, ctx: &egui::Context, recent: &[String]) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let new: Vec<(String, u64)> =
            recent.iter().filter(|p| h.present_asked.insert((*p).clone())).map(|p| (p.clone(), h.generation.get(p).copied().unwrap_or(0))).collect();
        if !new.is_empty() {
            let (tx, rx) = std::sync::mpsc::channel();
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new().name("recent-files".into()).spawn(move || {
                for (p, generation) in new {
                    let there = solidcraft_engine::io::vfs::exists(&p);
                    // The entry only, not the payloads: enough for "signed by …" before opening.
                    let summary = there.then(|| solidcraft_engine::io::read_design_provenance_summary_file(&p)).flatten();
                    if tx.send((p, generation, there, summary)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            });
            if spawned.is_ok() {
                h.present_rx.push(rx);
            }
        }
        let answers: Vec<_> = h.present_rx.iter().flat_map(|rx| rx.try_iter()).collect();
        for (p, generation, there, summary) in answers {
            if h.generation.get(&p).copied().unwrap_or(0) == generation {
                h.answered(p, there, summary);
            }
        }
    }
    // The browser's files are in memory, so they are looked up here; no thread wakes the page.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        for p in recent {
            if h.signed.contains_key(p) {
                continue;
            }
            let there = solidcraft_engine::io::vfs::exists(p);
            let summary = there.then(|| solidcraft_engine::io::read_design_provenance_summary_file(p)).flatten();
            h.answered(p.clone(), there, summary);
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Section {
    #[default]
    Start,
    Recovery,
    Export,
}

enum FileAction {
    Back,
    Section(Section),
    New(&'static str),
    /// A Linked design's part, assembly or drawing file (`new_linked`), after MisterMakerNL's #26746.
    NewPart,
    NewAssembly,
    NewDrawingFile,
    Open,
    Import,
    Save,
    SaveAs,
    Export(&'static str),
    DrawingExport,
    Mesh,
    ViewDxf,
    Properties,
    Settings,
    ImportSettings,
    Shortcuts,
    Crashes,
    About,
    /// Open this link of [`crate::links::LINKS`] in the browser.
    Link(&'static str),
    /// Recover (true) or discard the recoverable design at this index.
    Recovery(usize, bool),
    /// Ask, then discard every recoverable design (the banner's Discard all).
    DiscardAllRecovery,
    /// Close the recovery banner until the next launch; the designs stay recoverable.
    HideRecoveryBanner,
    /// The recent design at this index in `HomeState::recent`.
    OpenRecent(usize),
    ForgetRecent(usize),
    /// Pin (true) or unpin the recent design at this index.
    PinRecent(usize, bool),
    ShowInFolder(usize),
    Sample(usize),
}

/// File view replaces the workspace while keeping the open design and its history intact.
pub fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    // Coming back to the window: the file may have been put back meanwhile.
    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))) {
        app.home.recheck_missing();
    }
    poll(app, ui.ctx());
    let file_menu_open = ui.ctx().data(|data| data.get_temp::<bool>(egui::Id::unique("sc_file_menu"))).unwrap_or(false);
    let interactive = !app.file_picker_busy() && !app.file_load_holds() && !file_menu_open;
    // Help windows draw before Home; remember their prior visibility so one Escape closes only the window.
    let had_help_window = ui.ctx().memory(|memory| {
        ["sc_about", "sc_crash_reports"]
            .iter()
            .any(|id| memory.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, egui::Id::unique(id))))
    });

    if interactive
        && !had_help_window
        && !app.prefs_window.shell.open
        && !app.help.about
        && !app.crashes.open
        && !app.help.menu
        && !(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx()))
        && app.issue_report.draft.is_none()
        // A file waiting for its unit is asked on this page too (#15598): its Escape gives the
        // question up, and does not close the page behind it.
        && app.mesh_units.is_none()
        && app.import_options.is_none()
        // The recovery banner's Discard all asks on this page too: Escape cancels that question.
        && !app.recovery_discard_all
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        app.home.open = false;
        return;
    }
    if interactive
        && !had_help_window
        && !app.prefs_window.shell.open
        && !app.help.about
        && !app.crashes.open
        && !(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx()))
        && app.issue_report.draft.is_none()
        && !crate::documents::active_is_blank(app)
    {
        let save_as = egui::Modifiers { command: true, shift: true, ..Default::default() };
        let action = if ui.input_mut(|input| input.consume_key(save_as, egui::Key::S)) {
            Some(FileAction::SaveAs)
        } else if ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            Some(FileAction::Save)
        } else {
            None
        };
        if let Some(action) = action {
            dispatch(app, ui.ctx(), action);
            return;
        }
    }
    let samples = solidcraft_engine::sample::samples();
    for i in 0..samples.len() {
        let key = format!("sample:{i}");
        if !app.home.thumbs.contains_key(&key) {
            // Decoded on the thumbnail thread where there is one; the card shows its placeholder
            // until the picture arrives.
            #[cfg(not(target_arch = "wasm32"))]
            {
                app.home.queued.push(format!("samplepic:{i}"));
                app.home.thumbs.insert(key, None);
            }
            #[cfg(target_arch = "wasm32")]
            install(&mut app.home, ui.ctx(), &key, sample_picture(i));
        }
    }
    let recent = app.home.recent.clone();
    ask_present(&mut app.home, ui.ctx(), &recent);
    for path in &recent {
        if app.home.present.get(path).copied().unwrap_or(true) {
            want(&mut app.home, path);
        }
    }
    let page = start_page::Page {
        id: "home",
        name: tr!(app, "ui.start_page").into(),
        interactive,
        back: Some(start_page::Back {
            template: template!(app, "home.back").into(),
            document: crate::i18n::tr_design_name(&crate::documents::tab_name(app, &app.session)).into(),
            shortcut: "Esc".into(),
            chosen: FileAction::Back,
            // The File view handles Escape above, after its own windows and questions.
            escape: false,
        }),
        rail: rail(app),
        title: match app.home.section {
            Section::Start => app.tr_label("Start").into(),
            Section::Recovery => app.tr_label("Recover").into(),
            Section::Export => tr!(app, "home.export").into(),
        },
        hint: app
            .tr_by_id(match app.home.section {
                Section::Start => "home.start_hint",
                Section::Recovery => "home.recovery_hint",
                Section::Export => "home.export_hint",
            })
            .into(),
        error: app.status.as_ref().filter(|(_, _, error)| *error).map(|(message, _, _)| {
            if let Some(text) = crate::prefs::import_limit_notice(app) {
                start_page::PageError {
                    message: text.into(),
                    action: Some((tr!(app, "prefs.open_import_settings").into(), FileAction::ImportSettings)),
                }
            } else {
                start_page::PageError { message: message.as_str().into(), action: None }
            }
        }),
        body: match app.home.section {
            Section::Start => start_page::Body::Start(Box::new(start_body(app))),
            Section::Recovery => start_page::Body::Reviews(recovery_body(app)),
            Section::Export => start_page::Body::Tiles(export_tiles(app)),
        },
    };
    if let Some(action) = start_page::show(ui, page) {
        dispatch(app, ui.ctx(), action);
    }
    // The first start usually opens on Home: the usage statistics notice shows here as in the view.
    #[cfg(feature = "usage-stats")]
    {
        let t = solidcraft_theme::Tokens::get();
        let _ = crate::usage_stats::notice_toast(app, ui, ui.max_rect().shrink(t.space_16));
    }
}

/// SolidCraft's rail: Start, New, Open, Recover; the design's own entries; the app's.
fn rail(app: &SolveApp) -> Vec<start_page::RailItem<'_, FileAction>> {
    let busy = app.file_picker_busy();
    let design = !crate::documents::active_is_blank(app);
    let primary = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
    let shift = if cfg!(target_os = "macos") { "⇧" } else { "Shift+" };
    let recovery_ready = crate::recovery_ui::offer_ready(app);
    let entries = crate::recovery_ui::offered(app);
    let recover: start_page::Label<'_> =
        if entries.is_empty() { app.tr_label("Recover").into() } else { format!("{} ({})", app.tr_label("Recover"), entries.len()).into() };
    let export = design || (crate::drawing_workspace::active(app) && app.session.open_drawing.is_some());
    let nav: [(&str, start_page::Label<'_>, String, Option<Section>, bool, FileAction); 12] = [
        ("home:start", app.tr_label("Start").into(), String::new(), Some(Section::Start), true, FileAction::Section(Section::Start)),
        ("home:new", app.tr_label("New").into(), format!("{primary}N"), None, true, FileAction::New("preferred")),
        ("home:open", tr!(app, "ui.open").into(), format!("{primary}O"), None, true, FileAction::Open),
        ("home:recover", recover, String::new(), Some(Section::Recovery), recovery_ready, FileAction::Section(Section::Recovery)),
        ("home:save", tr!(app, "ui.save").into(), format!("{primary}S"), None, design, FileAction::Save),
        ("home:save_as", tr!(app, "ui.save_as").into(), format!("{primary}{shift}S"), None, design, FileAction::SaveAs),
        ("home:export", tr!(app, "home.export").into(), String::new(), Some(Section::Export), export, FileAction::Section(Section::Export)),
        ("home:properties", tr!(app, "home.properties").into(), String::new(), None, design, FileAction::Properties),
        ("home:settings", tr!(app, "home.settings").into(), format!("{primary},"), None, true, FileAction::Settings),
        ("home:shortcuts", tr!(app, "home.shortcuts").into(), String::new(), None, true, FileAction::Shortcuts),
        ("home:crashes", tr!(app, "home.crashes").into(), String::new(), None, true, FileAction::Crashes),
        ("home:about", app.tr_label("About SolidCraft").into(), String::new(), None, true, FileAction::About),
    ];
    let mut rail = Vec::with_capacity(nav.len() + 2 + crate::links::LINKS.len() + 1);
    for (index, (id, label, shortcut, section, enabled, chosen)) in nav.into_iter().enumerate() {
        if index == 4 || index == 8 {
            rail.push(start_page::RailItem::Separator);
        }
        rail.push(start_page::RailItem::Entry(start_page::RailEntry {
            id: id.into(),
            label,
            shortcut: shortcut.into(),
            selected: section == Some(app.home.section),
            enabled: enabled && !busy,
            chosen,
        }));
    }
    // Support and community links, always listed; the status bar's buttons are optional.
    rail.push(start_page::RailItem::Separator);
    for link in crate::links::LINKS {
        rail.push(start_page::RailItem::Entry(start_page::RailEntry {
            id: format!("home:{}", link.id).into(),
            label: solidcraft_ui_text::tr_by_id(link.label).into(),
            shortcut: String::new().into(),
            selected: false,
            enabled: true,
            chosen: FileAction::Link(link.id),
        }));
    }
    rail
}

fn start_body(app: &SolveApp) -> start_page::Start<'_, FileAction> {
    let entries = crate::recovery_ui::offered(app);
    let banner = entries.first().filter(|_| !app.home.recovery_banner_hidden).map(|entry| {
        let filename = entry
            .path
            .as_deref()
            .and_then(|path| std::path::Path::new(path).file_name())
            .map(|name| name.to_string_lossy())
            .unwrap_or_else(|| entry.name.as_str().into());
        let single = entries.len() == 1;
        start_page::Banner {
            title: tr!("home.recovery_count", count = &entries.len().to_string()).into(),
            before_filename: " · ".into(),
            filename,
            after_filename: format!(" · {}", crate::recovery_ui::ago(entry.saved_at)).into(),
            recover: (app.tr_label("Recover").into(), if single { FileAction::Recovery(0, true) } else { FileAction::Section(Section::Recovery) }),
            // One design is discarded at once; several ask first (#9299).
            discard: Some(if single {
                (app.tr_label("Discard").into(), FileAction::Recovery(0, false))
            } else {
                (tr!(app, "recovery.discard_all").into(), FileAction::DiscardAllRecovery)
            }),
            close: Some((tr!(app, "home.recovery_hide").into(), FileAction::HideRecoveryBanner)),
        }
    });
    let shortcut = if cfg!(target_os = "macos") { "⌘O" } else { "Ctrl+O" };
    let open_hint = tr!("home.open_hint", shortcut = shortcut);
    let tiles = [
        // A Unified design: everything in one .sc, as ever, first.
        ("home:new_mm", "new", tr!(app, "home.new_mm"), start_page::Label::from(tr!(app, "home.new_unified_hint")), true, FileAction::New("mm")),
        ("home:new_inches", "new", tr!(app, "home.new_inches"), tr!(app, "home.new_unified_inches_hint").into(), false, FileAction::New("in")),
        // A Linked design: parts, assemblies and drawings in files of their own that link.
        ("home:new_part", "box", tr!(app, "home.new_part"), tr!(app, "home.new_part_hint").into(), false, FileAction::NewPart),
        ("home:new_assembly", "component", tr!(app, "home.new_assembly"), tr!(app, "home.new_assembly_hint").into(), false, FileAction::NewAssembly),
        (
            "home:new_drawing_file",
            "drawing_base_view",
            tr!(app, "home.new_drawing_file"),
            tr!(app, "home.new_drawing_file_hint").into(),
            false,
            FileAction::NewDrawingFile,
        ),
        ("home:open_tile", "open", tr!(app, "home.open"), open_hint.into(), false, FileAction::Open),
        ("home:import", "import", tr!(app, "home.import"), tr!(app, "home.import_hint").into(), false, FileAction::Import),
    ]
    .into_iter()
    .map(|(id, icon, title, hint, primary, chosen)| start_page::Tile {
        id: id.into(),
        icon: start_page::Icon::Kit(icon),
        title: title.into(),
        hint,
        primary,
        chosen,
    })
    .collect();
    let recent = app.home.recent.iter().enumerate().map(|(index, path)| recent_entry(app, index, path)).collect();
    let samples = solidcraft_engine::sample::samples()
        .iter()
        .enumerate()
        .map(|(index, sample)| start_page::Sample {
            title: app.tr_label(sample.name).into(),
            description: (if app.home.wanted == Some(index) { tr!(app, "home.opening") } else { app.tr_label(sample.about) }).into(),
            icon: start_page::Icon::Kit("box"),
            thumbnail: texture(app.home.thumbs.get(&format!("sample:{index}")).and_then(Option::as_ref)),
            chosen: FileAction::Sample(index),
        })
        .collect();
    start_page::Start {
        banner,
        actions_title: app.tr_label("New").into(),
        actions: start_page::Tiles { grid: "home_new", tiles },
        recent_title: tr!(app, "home.recent").into(),
        recent_empty: tr!(app, "home.recent_empty").into(),
        recent,
        samples_title: tr!(app, "home.samples").into(),
        samples,
    }
}

fn recent_entry<'a>(app: &'a SolveApp, index: usize, path: &'a str) -> start_page::Recent<'a, FileAction> {
    // Keep the extension so plate.step and plate.stl are not both "plate" (#9081).
    let title = std::path::Path::new(path).file_name().map_or_else(|| path.into(), |name| name.to_string_lossy());
    let missing = !available(app, path);
    let when = if app.session.path.as_deref() == Some(path) { tr!(app, "home.open_now").to_string() } else { recent_time(app, path) };
    let shown_path: start_page::Label<'a> = if missing {
        format!("{} · {}", tr!(app, "home.missing"), friendly_path(path)).into()
    } else if path.starts_with("/disk/") {
        app.tr_label("On your computer").into()
    } else if path.starts_with("/opfs/") {
        tr!(app, "home.in_this_browser").into()
    } else {
        friendly_path(path).into()
    };
    let pinned = index < app.home.pinned_count();
    let mut menu = vec![(pin_item(app, "pin", pinned), FileAction::PinRecent(index, !pinned))];
    menu.push((crate::ui_kit::Item::action("forget", app.tr_label("Remove from list"), "delete"), FileAction::ForgetRecent(index)));
    if !cfg!(target_arch = "wasm32") {
        menu.push((crate::ui_kit::Item::action("folder", app.tr_label("Show in folder"), "folder"), FileAction::ShowInFolder(index)));
    }
    let mut kind = recent_kind(app, path);
    if pinned {
        kind = format!("{kind} · {}", tr!(app, "home.pinned"));
    }
    let mut security = None;
    if let Some(Some(summary)) = app.home.signed.get(path) {
        kind = format!("{kind} · {}", tr!(app, "home.signed"));
        let trusted = summary
            .fingerprint
            .as_deref()
            .is_some_and(|fingerprint| crate::documents::trusted_fingerprint(&app.preferences.trusted_signing_keys, fingerprint));
        security = Some(match (trusted, &summary.signer, &summary.fingerprint) {
            (true, Some(signer), _) => tr!(app, "home.signed_by", key = signer),
            (_, _, Some(fingerprint)) => tr!(app, "home.signed_by", key = fingerprint),
            _ => tr!(app, "home.signed_unchecked").to_string(),
        });
    }
    start_page::Recent {
        title,
        path: shown_path,
        when: when.into(),
        kind: kind.into(),
        security: security.map(Into::into),
        thumbnail: texture(app.home.thumbs.get(path).and_then(Option::as_ref)),
        // A design whose picture could not be made shows a dimmed placeholder, distinct from the
        // one shown while a picture is still loading (#4655).
        thumbnail_failed: app.home.thumb_failed(path),
        chosen: FileAction::OpenRecent(index),
        menu,
    }
}

/// The menu item `id` that pins a recent design, or unpins one that is `pinned`; off once
/// [`MAX_PINNED`] are.
pub(crate) fn pin_item(app: &SolveApp, id: &str, pinned: bool) -> crate::ui_kit::Item {
    let label = if pinned { tr!(app, "home.unpin") } else { tr!(app, "home.pin") };
    crate::ui_kit::Item::action(id, label, "status_pin").on_if(pinned || app.home.pinned_count() < MAX_PINNED)
}

fn texture(textures: Option<&PreviewTextures>) -> Option<crate::ui_kit::PreviewArt> {
    textures.map(PreviewTextures::art)
}

/// Abbreviate only an actual home-directory ancestor; the source path is kept for actions.
pub(crate) fn friendly_path(path: &str) -> String {
    let shown = crate::display_user_path(path);
    abbreviated_path(shown, home_folder().as_deref())
}

/// The user's home folder, as the environment names it.
pub(crate) fn home_folder() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(std::path::PathBuf::from)
}

fn abbreviated_path(path: &str, home: Option<&std::path::Path>) -> String {
    if let Some(relative) = home.filter(|home| !home.as_os_str().is_empty()).and_then(|home| std::path::Path::new(path).strip_prefix(home).ok()) {
        if relative.as_os_str().is_empty() { "~".into() } else { format!("~/{}", relative.to_string_lossy()) }
    } else {
        path.to_owned()
    }
}

/// Kind column for a recent file: Design for `.sc`/legacy, else STEP, STL, … (#9081).
fn recent_kind(app: &SolveApp, path: &str) -> String {
    // A Creo version number (`plate.prt.3`) is not the extension.
    let ext = solidcraft_engine::io::cad_extension(path).unwrap_or_default();
    let ext = ext.as_str();
    // The Linked design file types say which they are; each is a design all the same.
    if ext.eq_ignore_ascii_case(solidcraft_engine::io::PART_EXT) {
        return tr!(app, "home.kind_part").to_string();
    }
    if ext.eq_ignore_ascii_case(solidcraft_engine::io::ASSEMBLY_EXT) {
        return tr!(app, "home.kind_assembly").to_string();
    }
    if ext.eq_ignore_ascii_case(solidcraft_engine::io::DRAWING_EXT) {
        return tr!(app, "home.kind_drawing").to_string();
    }
    if solidcraft_engine::io::is_design_ext(ext) || ext.eq_ignore_ascii_case("json") {
        return tr!(app, "home.design_workspace").to_string();
    }
    // A CAD or mesh format by its name; any other file by its extension.
    match solidcraft_engine::io::formats::import_for_path(path) {
        Some(format) if solidcraft_engine::io::is_step_path(path) || solidcraft_engine::io::is_mesh_path(path) => format.label.to_string(),
        _ if !ext.is_empty() => ext.to_ascii_uppercase(),
        _ => tr!(app, "home.design_workspace").to_string(),
    }
}

fn recent_time(app: &SolveApp, path: &str) -> String {
    let Some(time) = app.home.opened_at.get(path) else { return String::new() };
    let now = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(*time);
    recent_time_at(app, *time, now)
}

pub(crate) fn recent_time_at(app: &SolveApp, time: u64, now: u64) -> String {
    let seconds = now.saturating_sub(time);
    if seconds < 60 {
        return tr!(app, "home.opened_just_now").to_string();
    }
    let (key, count) = if seconds < 3600 {
        ("home.opened_minutes_ago", seconds / 60)
    } else if seconds < 86400 {
        ("home.opened_hours_ago", seconds / 3600)
    } else if seconds < 172800 {
        return tr!(app, "home.yesterday").to_string();
    } else {
        let date = solidcraft_engine::crash::utc(time);
        let date = date.split_once('T').map_or(date.as_str(), |(date, _)| date);
        let mut parts = date.rsplitn(3, '-');
        let day = parts.next().unwrap_or("").trim_start_matches('0');
        let month = parts.next().unwrap_or("");
        return tr!("home.short_date", day = day, month = app.tr_by_id(&format!("home.month_{month}")));
    };
    solidcraft_ui_text::format(key, &[("count", &count.to_string())])
}

fn recovery_body(app: &SolveApp) -> start_page::Reviews<'_, FileAction> {
    let items = crate::recovery_ui::offered(app)
        .iter()
        .take(20)
        .enumerate()
        .map(|(index, entry)| start_page::Review {
            title: entry.name.as_str().into(),
            detail: tr!(
                "recovery.detail",
                file = entry.path.as_deref().unwrap_or(tr!(app, "recovery.never_saved")),
                features = &entry.features.to_string(),
                when = &crate::recovery_ui::ago(entry.saved_at)
            )
            .into(),
            recover: (app.tr_label("Recover").into(), FileAction::Recovery(index, true)),
            discard: (app.tr_label("Discard").into(), FileAction::Recovery(index, false)),
        })
        .collect();
    start_page::Reviews { empty: tr!(app, "home.recovery_empty").into(), items }
}

fn export_tiles(app: &SolveApp) -> start_page::Tiles<'_, FileAction> {
    let formats = [
        ("step", "STEP", Some("home.export_step_hint"), FileAction::Export("step")),
        ("igs", "IGES", None, FileAction::Export("igs")),
        ("mesh", "Mesh", Some("home.export_mesh_hint"), FileAction::Mesh),
        ("view_dxf", "DXF", None, FileAction::ViewDxf),
        ("obj", "OBJ", None, FileAction::Export("obj")),
        ("glb", "GLB", None, FileAction::Export("glb")),
        ("usd", "OpenUSD", None, FileAction::Export("usd")),
        ("3dm", "Rhino", None, FileAction::Export("3dm")),
        ("urdf", "URDF", None, FileAction::Export("urdf")),
        ("mjcf", "MJCF", None, FileAction::Export("mjcf")),
        ("sdf", "SDF", None, FileAction::Export("sdf")),
        ("scad", "OpenSCAD", None, FileAction::Export("scad")),
        ("json", "JSON", Some("home.export_json_hint"), FileAction::Export("json")),
    ];
    let mut tiles: Vec<_> = formats
        .into_iter()
        // cadmpeg's Rhino writer needs a temporary file, which the browser has not.
        .filter(|(id, ..)| *id != "3dm" || !cfg!(target_arch = "wasm32"))
        .map(|(id, format, hint, chosen)| start_page::Tile {
            id: format!("home:export:{id}").into(),
            icon: start_page::Icon::Kit("export"),
            title: if id == "view_dxf" {
                app.tr_label("Export Current View as DXF…").into()
            } else {
                format!("{} {}…", tr!(app, "home.export"), app.tr_label(format)).into()
            },
            hint: hint.map_or(format, |key| app.tr_by_id(key)).into(),
            primary: false,
            chosen,
        })
        .collect();
    if crate::drawing_workspace::active(app) && app.session.open_drawing.is_some() {
        tiles.insert(
            0,
            start_page::Tile {
                id: "home:export:drawing".into(),
                icon: start_page::Icon::Kit("export"),
                title: format!("{}…", tr!(app, "ui.drawing_export.title")).into(),
                hint: "PDF, SVG, PNG, DXF".into(),
                primary: false,
                chosen: FileAction::DrawingExport,
            },
        );
    }
    start_page::Tiles { grid: "home_exports", tiles }
}

fn dispatch(app: &mut SolveApp, ctx: &egui::Context, action: FileAction) {
    match action {
        FileAction::Back => app.home.open = false,
        FileAction::Section(section) => {
            app.home.section = section;
            if section == Section::Recovery && app.recoverable.is_empty() {
                let dir = app.autosave.as_ref().map(|autosave| autosave.dir.clone()).or_else(solidcraft_engine::recovery::default_dir);
                if let Some(dir) = dir {
                    app.recoverable = solidcraft_engine::recovery::orphans(&dir);
                }
            }
        }
        FileAction::New(units) => {
            crate::documents::new_design(app);
            if units != "preferred" && !app.home.open && crate::documents::active_is_blank(app) {
                crate::prefs::apply_new_design_units(app, units);
            }
        }
        FileAction::NewPart => crate::new_linked::new_part(app),
        FileAction::NewAssembly => crate::new_linked::new_assembly(app),
        FileAction::NewDrawingFile => crate::new_linked::new_drawing_file(app),
        FileAction::Open => app.pick_open(|app, path| {
            if let Some(path) = path {
                app.open_chosen_file(&path);
            }
        }),
        // Every foreign file Import takes, from the format registry (#7328).
        FileAction::Import => app.pick_open_for(&solidcraft_engine::io::formats::import_extensions(true), |app, path| {
            if let Some(path) = path {
                app.open_path_async(&path);
            }
        }),
        FileAction::Save => {
            app.home.open = false;
            crate::toolbar::save(app);
        }
        FileAction::SaveAs => {
            app.home.open = false;
            crate::toolbar::save_as(app);
        }
        FileAction::Export(ext) => {
            app.home.open = false;
            crate::toolbar::export(app, ext);
        }
        FileAction::DrawingExport => {
            app.home.open = false;
            app.start("drawing.export");
        }
        FileAction::Mesh => {
            app.home.open = false;
            app.start("file.save_mesh");
        }
        FileAction::ViewDxf => {
            app.home.open = false;
            app.start("file.export_view_dxf");
        }
        FileAction::Properties => {
            app.home.open = false;
            app.start("document.metadata");
        }
        FileAction::Settings => crate::prefs::open_at(app, 0),
        FileAction::ImportSettings => crate::prefs::open_import_limit(app),
        FileAction::Shortcuts => {
            app.keymap.open = true;
        }
        FileAction::Crashes => crate::help::run(app, ctx, "crashes"),
        FileAction::About => crate::help::run(app, ctx, "about"),
        FileAction::Link(id) => crate::help::run(app, ctx, id),
        FileAction::Recovery(index, recover) => {
            if let Some(entry) = crate::recovery_ui::offered(app).get(index).cloned() {
                crate::recovery_ui::apply(app, entry, recover);
            }
        }
        FileAction::DiscardAllRecovery => app.recovery_discard_all = true,
        FileAction::HideRecoveryBanner => app.home.recovery_banner_hidden = true,
        FileAction::OpenRecent(index) => {
            if let Some(path) = app.home.recent.get(index).cloned() {
                open_recent(app, &path);
            }
        }
        FileAction::ForgetRecent(index) => {
            if let Some(path) = app.home.recent.get(index).cloned() {
                app.home.forget(&path);
            }
        }
        FileAction::PinRecent(index, pin) => {
            if let Some(path) = app.home.recent.get(index).cloned() {
                app.home.set_pinned(&path, pin);
            }
        }
        FileAction::ShowInFolder(index) => {
            if let (Some(show), Some(path)) = (&app.services.show_in_folder, app.home.recent.get(index)) {
                show(path);
            }
        }
        FileAction::Sample(index) => open_sample(app, index),
    }
}

#[cfg(test)]
mod tests {
    /// The count that decides whether a design gets a picture is the number of bodies its placed
    /// world holds, counted without placing it: a part's bodies at each of its placements, and
    /// the design's own. Past [`PICTURE_MAX_BODIES`] no picture is made.
    #[test]
    fn a_designs_picture_is_left_out_past_a_count_of_its_placed_bodies() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length": 5, "width": 5, "height": 5, "body_name": "Own"})).unwrap();
        let c = s.execute("component.create", &serde_json::json!({"name": "Part", "grounded": false})).unwrap();
        for k in 0..10 {
            s.execute(
                "solid.box",
                &serde_json::json!({"corner": [10 * k, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": format!("B{k}")}),
            )
            .unwrap();
        }
        s.execute("component.activate", &serde_json::json!({"component": 0})).unwrap();
        for k in 1..5 {
            s.execute("occurrence.copy", &serde_json::json!({"component": c["component"], "translate": [0, 20 * k, 0]})).unwrap();
        }
        let world = s.world_state().unwrap().bodies.len();
        assert_eq!(world, 1 + 10 * 5, "the design's own body and the part's ten at five placements");
        assert_eq!(placed_bodies(&s), world, "counted as the world places them");
        // Placed past the limit: no picture, decided without placing the world.
        // Ten bodies at 600 more placements (a 30 by 20 pattern): 6,000 bodies and more.
        let pattern = serde_json::json!({"components": ["Part"], "dir1": [1, 0, 0], "count1": 30, "spacing1": 40, "dir2": [0, 1, 0], "count2": 20, "spacing2": 40});
        s.execute("solid.pattern.rectangular", &pattern).unwrap();
        assert!(placed_bodies(&s) > PICTURE_MAX_BODIES);
        assert!(thumbnail(&s).is_none());
        // The parts library can still draw a bounded sample of this same pattern.
        let picture = solidcraft_engine::thumbnail::library_picture(&s, placed_bodies(&s), |scene, _| {
            assert!((2..=96).contains(&scene.meshes.len()));
            true
        })
        .unwrap();
        assert!(picture.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    }

    use super::*;

    #[cfg(unix)]
    #[test]
    fn library_cache_identity_tracks_replacements_with_preserved_mtime() {
        use std::os::unix::fs::MetadataExt;

        let h = crate::scenario::Harness::new();
        let path = h.dir.join("replaced.sc");
        let replacement = h.dir.join("replacement.sc");
        std::fs::write(&path, b"old").unwrap();
        let original = std::fs::metadata(&path).unwrap();
        let before = cache_path(path.to_str().unwrap()).unwrap();
        // Keep both files alive until rename, so their inodes cannot be reused.
        std::fs::write(&replacement, b"new").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(original.modified().unwrap()))
            .unwrap();
        std::fs::rename(&replacement, &path).unwrap();
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(original.len(), after.len());
        assert_eq!(original.modified().unwrap(), after.modified().unwrap());
        assert_ne!((original.dev(), original.ino()), (after.dev(), after.ino()));
        assert_ne!(before, cache_path(path.to_str().unwrap()).unwrap());
    }

    #[test]
    fn recent_paths_only_abbreviate_complete_home_ancestors() {
        let home = Some(std::path::Path::new("/Users/sample"));
        assert_eq!(abbreviated_path("/Users/sample/Designs/plate.solidcraft", home), "~/Designs/plate.solidcraft");
        assert_eq!(abbreviated_path("/Users/sample", home), "~");
        assert_eq!(abbreviated_path("/Users/sample-other/plate.solidcraft", home), "/Users/sample-other/plate.solidcraft");
        assert_eq!(abbreviated_path("/disk/design.solidcraft", None), "/disk/design.solidcraft");
    }

    #[test]
    fn a_recent_design_says_who_signed_it_without_opening_it() {
        let mut app = crate::test_support::sample_app();
        let index = app.home.recent.len();
        app.home.recent.push("/disk/Plate.sc".into());
        app.home.signed.insert(
            "/disk/Plate.sc".into(),
            Some(solidcraft_engine::io::ProvenanceSummary {
                records: 1,
                signer: Some("Ada Lovelace".into()),
                fingerprint: Some("0123456789ABCDEF".into()),
            }),
        );
        app.preferences.trusted_signing_keys = "0123456789ABCDEF".into();
        let entry = recent_entry(&app, index, "/disk/Plate.sc");
        assert!(entry.kind.contains("signed"), "{}", entry.kind);
        assert!(entry.security.as_deref().is_some_and(|security| security.contains("Ada Lovelace")), "{:?}", entry.security);
    }

    #[test]
    fn recent_kind_names_imports_by_extension() {
        let app = crate::test_support::sample_app();
        assert_eq!(recent_kind(&app, "/tmp/plate.sc"), "Design");
        assert_eq!(recent_kind(&app, "/tmp/plate.solidcraft"), "Design");
        assert_eq!(recent_kind(&app, "/tmp/plate.step"), "STEP");
        assert_eq!(recent_kind(&app, "/tmp/plate.STL"), "STL");
        assert_eq!(recent_kind(&app, "/tmp/plate.3mf"), "3MF");
        assert_eq!(recent_kind(&app, "/tmp/plate.obj"), "OBJ");
        assert_eq!(recent_kind(&app, "/tmp/plate.prt"), "Creo");
        assert_eq!(recent_kind(&app, "/tmp/plate.prt.3"), "Creo");
    }

    #[test]
    fn middle_ellipsis_keeps_both_ends_of_a_path() {
        let ctx = crate::fonts::test_context();
        let mut shown = String::new();
        crate::test_support::frame(&ctx, egui::RawInput::default(), |ui| {
            let font = egui::FontId::monospace(12.0);
            let full = "~/Projects/exports/out/plate.step";
            shown = crate::ui_kit::ellipsize_middle(ui, full, font, 80.0);
        });
        assert!(shown.contains('…'), "{shown}");
        assert!(shown.ends_with("plate.step") || shown.ends_with(".step"), "{shown}");
        assert!(shown.starts_with('~') || shown.starts_with("~/P"), "{shown}");
    }

    #[test]
    fn recent_times_use_compact_labels_and_calendar_dates() {
        let app = crate::test_support::sample_app();
        let now = 1_792_569_600; // 2026-10-21T08:00:00Z.
        assert_eq!(recent_time_at(&app, now + 60, now), "Just now");
        assert_eq!(recent_time_at(&app, now - 120, now), "2 min ago");
        assert_eq!(recent_time_at(&app, now - 7200, now), "2 h ago");
        assert_eq!(recent_time_at(&app, now - 86400, now), "Yesterday");
        assert_eq!(recent_time_at(&app, now - 172800, now), "19 Oct");
    }

    #[test]
    fn shipped_sample_pictures_are_bounded_and_match_the_current_scripts() {
        use sha2::{Digest, Sha256};
        let hashes: Vec<String> =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/samples/exports/scripts.json"))).unwrap();
        let samples = solidcraft_engine::sample::samples();
        assert_eq!(samples.len(), SAMPLE_PICTURES.len());
        assert_eq!(hashes.len(), samples.len());
        for (i, sample) in samples.iter().enumerate() {
            let script = serde_json::to_vec(&(sample.script)()).unwrap();
            assert_eq!(hashes.get(i).unwrap(), &format!("{:x}", Sha256::digest(script)), "regenerate the preview for {}", sample.name);
            let picture = SAMPLE_PICTURES.get(i).unwrap().to_vec();
            if let Err(why) = checked_thumbnail(picture) {
                panic!("the picture of sample {i} ({}) can't be shown: {why}; see assets/samples/README.md", sample.name);
            }
        }
        assert!(sample_picture(samples.len()).is_none());
    }

    /// A recent design the host can bring back (the browser build's remembered files) is not
    /// "missing": choosing it asks the host to restore it, and one the host doesn't know still is.
    #[test]
    fn a_recent_design_the_host_can_restore_is_asked_for_not_reported_missing() {
        let mut h = crate::scenario::Harness::new();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let sink = asked.clone();
        h.app.services.can_restore = Some(Box::new(|p| p.starts_with("/disk/known/")));
        h.app.services.restore_file = Some(Box::new(move |p| sink.borrow_mut().push(p.to_string())));
        assert!(available(&h.app, "/disk/known/Bracket.solidcraft"));
        // A file is taken to be there until the background check says it is not.
        assert!(available(&h.app, "/disk/other/Bracket.solidcraft"));
        h.app.home.present.insert("/disk/other/Bracket.solidcraft".into(), false);
        assert!(!available(&h.app, "/disk/other/Bracket.solidcraft"));
        h.app.home.add_recent("/disk/known/Bracket.solidcraft");
        h.app.home.show(h.app.session.revision);
        click_file(&mut h, "home:recent:0");
        assert_eq!(*asked.borrow(), ["/disk/known/Bracket.solidcraft"]);
        open_recent(&mut h.app, "/disk/other/Bracket.solidcraft");
        assert_eq!(asked.borrow().len(), 1, "a file the host doesn't remember is not asked for");
        assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("no longer there")));
    }

    /// The web build draws the start page before its browser storage has loaded, so a stored
    /// design is first answered "missing"; once the files are in, asking again says it is there.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_design_marked_missing_before_its_files_loaded_is_found_by_asking_again() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-recheck-{}-{nonce}.solidcraft", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        let mut h = crate::scenario::Harness::new();
        let ctx = egui::Context::default();
        h.app.home.recent = vec![key.clone()];
        let recent = h.app.home.recent.clone();
        ask_present(&mut h.app.home, &ctx, &recent);
        h.app.home.wait_for_existence_checks();
        assert!(!available(&h.app, &key), "the file is not there yet");
        std::fs::write(&path, b"not a design").unwrap();
        // Nothing asks again by itself: the answer was kept.
        ask_present(&mut h.app.home, &ctx, &recent);
        h.app.home.wait_for_existence_checks();
        assert!(!available(&h.app, &key));
        h.app.home.recheck_recent();
        ask_present(&mut h.app.home, &ctx, &recent);
        h.app.home.wait_for_existence_checks();
        assert!(available(&h.app, &key), "asked again, the file is found");
        std::fs::remove_file(path).unwrap();
    }

    /// A design that was away (a drive not plugged in, a moved file) is looked for again when the
    /// user comes back: to the Start page, or to the window.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_design_that_is_back_is_no_longer_marked_missing() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-back-{}-{nonce}.solidcraft", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        for by_window in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.recent = vec![key.clone()];
            h.app.home.open = true;
            h.frames(2);
            h.app.home.wait_for_existence_checks();
            h.frames(2);
            assert!(!available(&h.app, &key), "the file is not there yet");
            std::fs::write(&path, b"not a design").unwrap();
            if by_window {
                h.frame_with(vec![egui::Event::WindowFocused(true)]);
            } else {
                h.app.home.show(h.app.session.revision);
                h.frames(1);
            }
            h.app.home.wait_for_existence_checks();
            h.frames(2);
            assert!(available(&h.app, &key), "the file is back (by window: {by_window})");
            std::fs::remove_file(&path).unwrap();
        }
    }

    /// A picture job started while the file was away may fail after the user has come back: the
    /// failure does not stay once the file is found.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_picture_that_failed_while_a_recent_design_was_away_is_tried_again() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-late-{}-{nonce}.solidcraft", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        std::fs::write(&path, b"not a design").unwrap();
        let mut h = crate::scenario::Harness::new();
        let ctx = egui::Context::default();
        h.app.home.recent = vec![key.clone()];
        let recent = h.app.home.recent.clone();
        h.app.home.present.insert(key.clone(), false);
        install(&mut h.app.home, &ctx, &key, None);
        ask_present(&mut h.app.home, &ctx, &recent);
        h.app.home.wait_for_existence_checks();
        assert!(available(&h.app, &key));
        assert!(!h.app.home.thumb_failed(&key), "the old failure is forgotten");
        assert!(!h.app.home.thumbs.contains_key(&key), "and the picture is asked for again");
        std::fs::remove_file(path).unwrap();
    }

    /// Rebuild the shipped pictures from the authoritative sample command scripts.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "asset authoring: writes assets/samples/exports"]
    fn regenerate_sample_thumbnails() {
        use sha2::{Digest, Sha256};
        assert!(crate::gpu::test_picture_renderer());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/exports");
        std::fs::create_dir_all(&dir).unwrap();
        let embedded = std::path::Path::new(env!("OUT_DIR")).join("package-inputs/assets/samples/exports");
        std::fs::create_dir_all(&embedded).unwrap();
        let mut hashes = Vec::new();
        for (i, sample) in solidcraft_engine::sample::samples().into_iter().enumerate() {
            let began = std::time::Instant::now();
            let script = (sample.script)();
            let mut session = solidcraft_engine_app::session();
            session.run_script(&script).unwrap();
            let png = solidcraft_engine::thumbnail::encode(&render(&session).unwrap().unwrap()).unwrap();
            std::fs::write(dir.join(format!("{i}.png")), &png).unwrap();
            std::fs::write(embedded.join(format!("{i}.png")), &png).unwrap();
            hashes.push(format!("{:x}", Sha256::digest(serde_json::to_vec(&script).unwrap())));
            eprintln!("{}: {:.3} s", sample.name, began.elapsed().as_secs_f64());
        }
        let hashes = serde_json::to_vec_pretty(&hashes).unwrap();
        std::fs::write(dir.join("scripts.json"), &hashes).unwrap();
        std::fs::write(embedded.join("scripts.json"), &hashes).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cached_recent_uses_a_separate_png_without_reading_or_changing_design_json() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-thumb-{}-{nonce}.solidcraft", std::process::id()));
        // Deliberately invalid design: a cached recent must not parse/evaluate it.
        let bytes = b"{\"thumbnail_test\":true}";
        std::fs::write(&path, bytes).unwrap();
        let key = path.to_string_lossy().to_string();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":10,"width":10,"height":10})).unwrap();
        s.path = Some(key.clone());
        let image = remember_file(&s, &key).unwrap();
        let png = cache_path(&key).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let (_, cached_image, session) = make(&key);
        assert!(session.is_none());
        assert_eq!(cached_image.unwrap(), image);
        assert_eq!(part_picture(&key).unwrap(), image);
        std::fs::write(&path, b"changed file identity").unwrap();
        assert!(cached(&key).is_none());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(png).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn portable_thumbnail_loads_without_a_local_picture_or_model_rebuild() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        for body in &session.world_state().unwrap().bodies {
            body.mesh();
        }
        let bytes = session.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).unwrap();
        let png = solidcraft_engine::io::read_design_thumbnail(&bytes).unwrap();
        let image = decode_thumbnail(png).unwrap();
        assert_eq!(image.picture.resolution(), THUMB);
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-portable-thumb-{}-{nonce}.solidcraft", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let key = path.to_string_lossy().to_string();
        assert!(cached(&key).is_none());
        let (_, picture, rebuilt) = make(&key);
        assert!(rebuilt.is_none());
        assert_eq!(picture.unwrap(), image);
        assert!(!cache_path(&key).unwrap().exists(), "fallback rebuilding would create a local picture");
        std::fs::remove_file(path).unwrap();
        assert!(decode_thumbnail(vec![0; 600_000]).is_none());
        // A picture the card can't use says why, with the size it found.
        let mut wide = Vec::new();
        image::RgbaImage::from_pixel(640, 400, image::Rgba([90, 90, 90, 255]))
            .write_to(&mut std::io::Cursor::new(&mut wide), image::ImageFormat::Png)
            .unwrap();
        assert_eq!(checked_thumbnail(wide).err().unwrap(), "640 x 400 pixels, not 512 x 384");
        assert_eq!(checked_thumbnail(vec![0; 600_000]).err().unwrap(), "586 KiB, over the 512 KiB limit");
        assert_eq!(checked_thumbnail(vec![0; 24]).err().unwrap(), "not a readable PNG");
        let mut clear = Vec::new();
        image::RgbaImage::new(512, 384).write_to(&mut std::io::Cursor::new(&mut clear), image::ImageFormat::Png).unwrap();
        assert_eq!(checked_thumbnail(clear).err().unwrap(), "every pixel is transparent");
        assert!(decode_thumbnail(vec![0; 24]).is_none());
    }

    #[test]
    fn fully_transparent_thumbnails_are_rejected_but_partial_transparency_is_kept() {
        for pixel in [[0, 0, 0, 0], [64, 128, 192, 0]] {
            let rgba = pixel.repeat(THUMB[0] * THUMB[1]);
            let png = solidcraft_viewport::png(THUMB[0], THUMB[1], rgba).unwrap();
            assert!(decode_thumbnail(png).is_none(), "a picture with no visible pixels must be regenerated");
        }
        let mut rgba = vec![0; THUMB[0] * THUMB[1] * 4];
        rgba[..4].copy_from_slice(&[64, 128, 192, 128]);
        let png = solidcraft_viewport::png(THUMB[0], THUMB[1], rgba.clone()).unwrap();
        let image = decode_thumbnail(png).unwrap();
        assert_eq!(image.picture, egui::ColorImage::from_rgba_unmultiplied(THUMB, &rgba));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn transparent_recent_pictures_use_a_visible_portable_picture_or_regenerate_the_cache() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let own = std::env::temp_dir().join(format!("solidcraft-transparent-pictures-{}-{nonce}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.join("pictures")));
        std::fs::create_dir_all(&own).unwrap();
        let blank = solidcraft_viewport::png(THUMB[0], THUMB[1], vec![0; THUMB[0] * THUMB[1] * 4]).unwrap();
        let visible = solidcraft_viewport::png(THUMB[0], THUMB[1], vec![128; THUMB[0] * THUMB[1] * 4]).unwrap();
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        for (name, embedded) in [("visible", &visible), ("blank", &blank)] {
            let bytes = solidcraft_engine::io::write_design_container_with_thumbnail(
                &session.doc,
                solidcraft_engine::io::DesignCompression::Fast,
                None,
                None,
                Some(embedded),
            )
            .unwrap();
            let path = own.join(format!("{name}.sc"));
            std::fs::write(&path, &bytes).unwrap();
            let key = path.to_string_lossy().into_owned();
            let cache = cache_path(&key).unwrap();
            std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
            std::fs::write(&cache, &blank).unwrap();
            let (_, image, _) = make(&key);
            let image = image.unwrap();
            assert!(image.picture.pixels().iter().any(|pixel| pixel.a() != 0), "{name}: Home must show visible pixels");
            assert_eq!(std::fs::read(&path).unwrap(), bytes, "recovering a picture must not change the design");
            if name == "visible" {
                assert_eq!(image, decode_thumbnail(visible.clone()).unwrap());
                assert_eq!(std::fs::read(&cache).unwrap(), blank, "a valid portable picture avoids rendering");
            } else {
                assert_eq!(cached(&key).unwrap(), image, "regeneration replaces the unusable cache entry");
                assert_ne!(std::fs::read(&cache).unwrap(), blank);
            }
        }
        std::fs::remove_dir_all(own).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A picture Home still reads is kept by the sweep of old pictures; one no design reads any
    /// more (the design was saved again, so its identity changed) goes once it is old.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reading_a_picture_keeps_it_from_the_sweep_of_old_ones() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let own = std::env::temp_dir().join(format!("solidcraft-kept-pictures-{}-{nonce}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let design = std::env::temp_dir().join(format!("solidcraft-kept-thumb-{}-{nonce}.sc", std::process::id()));
        std::fs::write(&design, b"design").unwrap();
        let key = design.to_string_lossy().into_owned();
        let png = cache_path(&key).unwrap();
        assert!(png.starts_with(pictures_dir().unwrap()));
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        let rgba = vec![128u8; THUMB[0] * THUMB[1] * 4];
        std::fs::write(&png, solidcraft_viewport::png(THUMB[0], THUMB[1], rgba).unwrap()).unwrap();
        let age = |png: &std::path::Path| std::fs::metadata(png).unwrap().modified().unwrap().elapsed().unwrap_or_default();
        let make_old = |png: &std::path::Path| {
            let then = std::time::SystemTime::now() - 2 * KEEP_PICTURES;
            std::fs::File::options().write(true).open(png).unwrap().set_modified(then).unwrap();
        };
        let sweep = || solidcraft_engine::slicer_files::sweep(png.parent().unwrap(), std::time::SystemTime::now(), KEEP_PICTURES);
        make_old(&png);
        assert!(cached(&key).is_some());
        assert!(age(&png) < KEEP_PICTURES, "reading the picture marks it as in use");
        sweep();
        assert!(png.exists(), "a picture in use is kept");
        make_old(&png);
        sweep();
        assert!(!png.exists(), "a picture nothing read for a month goes");
        std::fs::remove_file(design).unwrap();
        std::fs::remove_dir_all(own).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// Home reads the recent designs' pictures before it sweeps the old ones: after a month without
    /// a launch, the pictures it is about to show are still there, not rebuilt from the designs.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_first_pass_reads_the_pictures_before_sweeping_old_ones() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let own = std::env::temp_dir().join(format!("solidcraft-swept-pictures-{}-{nonce}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let design = std::env::temp_dir().join(format!("solidcraft-swept-thumb-{}-{nonce}.sc", std::process::id()));
        std::fs::write(&design, b"design").unwrap();
        let key = design.to_string_lossy().into_owned();
        let png = cache_path(&key).unwrap();
        std::fs::create_dir_all(png.parent().unwrap()).unwrap();
        let rgba = vec![128u8; THUMB[0] * THUMB[1] * 4];
        std::fs::write(&png, solidcraft_viewport::png(THUMB[0], THUMB[1], rgba).unwrap()).unwrap();
        let then = std::time::SystemTime::now() - 2 * KEEP_PICTURES;
        std::fs::File::options().write(true).open(&png).unwrap().set_modified(then).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let sweep = || {
            solidcraft_engine::slicer_files::sweep(png.parent().unwrap(), std::time::SystemTime::now(), KEEP_PICTURES);
        };
        let cold = read_then_sweep(vec![key.clone()], &tx, sweep).unwrap();
        assert!(cold.is_empty(), "the picture was there: nothing to rebuild");
        assert!(rx.try_iter().any(|(k, img, _)| k == key && img.is_some()));
        assert!(png.exists(), "the sweep keeps the picture just read");
        std::fs::remove_file(design).unwrap();
        std::fs::remove_dir_all(own).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// Designs opened one after another, before Start is shown again, each keep their picture.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn pictures_of_designs_opened_one_after_another_are_all_kept() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let mut session = solidcraft_engine_app::session();
        session.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        let keys: Vec<String> = (0..3)
            .map(|i| {
                let path = std::env::temp_dir().join(format!("solidcraft-each-thumb-{}-{nonce}-{i}.sc", std::process::id()));
                std::fs::write(&path, b"identity only").unwrap();
                path.to_string_lossy().into_owned()
            })
            .collect();
        let mut app = crate::test_support::sample_app();
        for key in &keys {
            remember_source(&mut app.home, &session, key);
        }
        let ctx = crate::fonts::test_context();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !app.home.remembering.is_empty() && std::time::Instant::now() < deadline {
            poll(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for key in &keys {
            assert!(app.home.thumbs.get(key).is_some_and(Option::is_some), "{key}");
            if let Some(png) = cache_path(key) {
                let _ = std::fs::remove_file(png);
            }
            std::fs::remove_file(key).unwrap();
        }
    }

    /// STEP opens deliberately have no save path, but their source still gets a cache entry.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn imported_step_picture_is_cached_under_its_source_without_a_save_path() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-import-thumb-{}-{nonce}.step", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        part.execute("file.export", &serde_json::json!({"path":key})).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut opened = solidcraft_engine_app::session();
        opened.execute("doc.open", &serde_json::json!({"path":key})).unwrap();
        assert!(opened.path.is_none(), "an imported file is an unsaved design");
        let mut home = HomeState::default();
        remember_source(&mut home, &opened, &key);
        let (made_key, image, rebuilt) = home.remembering.pop().unwrap().1.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert_eq!(made_key, key);
        assert!(rebuilt.is_none());
        let image = image.unwrap();
        assert!(opened.path.is_none(), "caching must not turn Save into an overwrite of the STEP source");
        let png = cache_path(&key).unwrap();
        assert_eq!(cached(&key).unwrap(), image);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let (_, picture, rebuilt) = make(&key);
        assert!(rebuilt.is_none());
        assert_eq!(picture.unwrap(), image);
        std::fs::write(&path, b"file replaced").unwrap();
        assert!(cached(&key).is_none());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(png).unwrap();
    }

    /// #28021: a recent STEP file that may need more memory than there is for it is not imported
    /// at startup to draw its card; its card settles on the placeholder.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_step_file_too_big_for_the_memory_is_not_imported_for_its_picture() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-too-big-{}-{nonce}.step", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        let mut part = Session::default();
        part.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        part.execute("file.export", &serde_json::json!({"path":key})).unwrap();
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        // As if the machine could spare 1 MB: the file is over it.
        let (made, _, rebuilt) = solidcraft_kernel::step_with_memory_to_spare(1, || make_watched(&key, &stop));
        assert_eq!(made, key);
        assert!(rebuilt.is_none());
        assert_eq!(stop.features().1, 0, "the file was imported for its picture");
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn portable_pictures_are_sent_before_any_cold_recent_is_built() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("solidcraft-fast-thumb-{}-{nonce}.solidcraft", std::process::id()));
        let key = path.to_string_lossy().into_owned();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        for b in &s.world_state().unwrap().bodies {
            b.mesh();
        }
        let bytes = s.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let cold = format!("missing-cold-file-{nonce}.step");
        let (tx, rx) = std::sync::mpsc::channel();
        let misses = read_pictures(vec![cold.clone(), key.clone()], &tx).unwrap();
        assert_eq!(misses, vec![cold]);
        let (ready, picture, rebuilt) = rx.try_recv().unwrap();
        assert_eq!(ready, key);
        assert!(picture.is_some() && rebuilt.is_none());
        assert!(cached(&key).is_none(), "the portable picture did not rebuild the design");
        std::fs::remove_file(path).unwrap();
    }

    /// Closing the app with cold recent files still being imported for their pictures stops
    /// them: it does not wait for each to be built, and nothing built part way is cached (#8398).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_stops_the_cold_recent_pictures_instead_of_waiting_for_them() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        let keys: Vec<String> = (0..4)
            .map(|n| {
                let path = std::env::temp_dir().join(format!("solidcraft-closing-cold-{}-{nonce}-{n}.step", std::process::id()));
                let key = path.to_string_lossy().into_owned();
                part.execute("file.export", &serde_json::json!({"path":key})).unwrap();
                key
            })
            .collect();
        let mut h = HomeState::default();
        // The first cold design waits before its first feature until stopped: still being
        // built whatever the machine's speed when the app closes.
        h.stop.hold_at(0);
        h.queued = keys.clone();
        start_jobs(&mut h);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.stop.features().1 == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.stop.features().1 > 0, "the first cold recent is being built");
        let rx = h.rx.take().unwrap();
        assert!(matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)), "it is still being built");
        h.rx = Some(rx);
        let began = std::time::Instant::now();
        finish_pictures(&mut h, std::time::Duration::from_secs(60));
        assert!(began.elapsed() < std::time::Duration::from_secs(30), "closing waited {:?}", began.elapsed());
        assert!(h.rx.is_none());
        for key in keys {
            assert!(!cache_path(&key).unwrap().exists(), "no picture of a stopped build is cached");
            std::fs::remove_file(key).unwrap();
        }
    }

    /// Waits for the answer to each of `keys`, as the Start page does.
    #[cfg(not(target_arch = "wasm32"))]
    fn answers(h: &mut HomeState, keys: &[String]) -> Vec<Made> {
        let rx = h.rx.take().unwrap();
        keys.iter().map(|_| rx.recv_timeout(std::time::Duration::from_secs(60)).expect("every card gets an answer")).collect()
    }

    /// Waits until the picture thread has started on a design.
    #[cfg(not(target_arch = "wasm32"))]
    fn being_built(h: &HomeState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.stop.features().1 == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// STEP files of a small block, each to be built for its card: a STEP file holds no picture.
    #[cfg(not(target_arch = "wasm32"))]
    fn cold_recents(tag: &str, count: usize) -> Vec<String> {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30})).unwrap();
        (0..count)
            .map(|n| {
                let key =
                    std::env::temp_dir().join(format!("solidcraft-{tag}-{}-{nonce}-{n}.step", std::process::id())).to_string_lossy().into_owned();
                part.execute("file.export", &serde_json::json!({"path":key})).unwrap();
                key
            })
            .collect()
    }

    /// #24402, #28021: a recent design that gives no picture (here nothing in it is shown) is built
    /// for its card once, not at every launch, and again only after its file changes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_design_that_gives_no_picture_is_built_once_until_its_file_changes() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let key = std::env::temp_dir().join(format!("solidcraft-no-picture-{}-{nonce}.sc", std::process::id())).to_string_lossy().into_owned();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &serde_json::json!({"length":10,"width":20,"height":30,"body_name":"Block"})).unwrap();
        s.execute("browser.visibility", &serde_json::json!({"items":["Block"],"visible":false})).unwrap();
        std::fs::write(&key, s.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).unwrap()).unwrap();
        // A launch: how many features it built for the card.
        let launch = || {
            let mut h = HomeState { queued: vec![key.clone()], ..HomeState::default() };
            start_jobs(&mut h);
            let made = answers(&mut h, std::slice::from_ref(&key));
            assert!(made[0].0 == key && made[0].1.is_none(), "nothing is shown, so there is no picture");
            h.stop.features().1
        };
        assert!(launch() > 0, "the first launch builds the design to find out");
        assert_eq!(launch(), 0, "the next launch built it again");
        let first = no_picture_mark(&key).unwrap();
        s.execute("solid.box", &serde_json::json!({"length":5,"width":5,"height":5,"body_name":"Second"})).unwrap();
        s.execute("browser.visibility", &serde_json::json!({"items":["Second"],"visible":false})).unwrap();
        std::fs::write(&key, s.design_container(solidcraft_engine::io::DesignCompression::Fast, false, true).unwrap()).unwrap();
        assert!(launch() > 0, "a changed file is tried again");
        for mark in [first, no_picture_mark(&key).unwrap()] {
            std::fs::remove_file(mark).unwrap();
        }
        std::fs::remove_file(key).unwrap();
    }

    /// #24402: the recent designs built for their cards have one time limit together. The one being
    /// built then stops and is not started again at the next launch; the ones after it are answered
    /// without being built, and are still tried later. A list asked for after that is answered too.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn building_recent_designs_for_their_cards_stops_when_the_time_is_up() {
        let keys = cold_recents("time-is-up", 3);
        let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
        let mut h = HomeState { queued: keys[..2].to_vec(), cold, ..HomeState::default() };
        // The first design waits before its first feature until stopped: only the limit can end it. It is called here
        // once the design is being built, and not timed ([`ColdPictures::watch_time`] calls the same).
        h.stop.hold_at(0);
        start_jobs(&mut h);
        being_built(&h);
        h.cold.time_up(&h.stop);
        for ((key, picture, session), asked) in answers(&mut h, &keys[..2]).into_iter().zip(&keys) {
            assert!(key == *asked && picture.is_none() && session.is_none(), "{key}");
        }
        assert!(h.stop.features().1 > 0, "the first design was being built");
        assert!(!h.sample_stop.is_cancelled(), "a sample still opens after that");
        let marked = |key: &String| no_picture_mark(key).unwrap().exists();
        assert!(marked(&keys[0]), "the design that used the time up is not started again");
        assert!(!marked(&keys[1]), "one that was never built keeps its chance");
        h.queued = keys[2..].to_vec();
        start_jobs(&mut h);
        assert!(answers(&mut h, &keys[2..])[0].1.is_none());
        assert!(!marked(&keys[2]));
        // One cut off after another had used a part of the time never had all of it: it is tried again (#36829 review). The
        // design before it was read, and is done.
        let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
        assert!(cold.start(None).is_ok() && cold.begin());
        cold.built(true);
        let mut h = HomeState { queued: keys[1..2].to_vec(), cold, ..HomeState::default() };
        h.stop.hold_at(0);
        start_jobs(&mut h);
        being_built(&h);
        assert!(marked(&keys[1]));
        h.cold.time_up(&h.stop);
        assert!(answers(&mut h, &keys[1..2])[0].1.is_none() && h.stop.features().1 > 0);
        assert!(!marked(&keys[1]), "it had only the rest of the time");
        std::fs::remove_file(no_picture_mark(&keys[0]).unwrap()).unwrap();
        for key in keys {
            std::fs::remove_file(key).unwrap();
        }
    }

    /// The time is for the launch, not for each list of recent designs: a design saved later asks for its picture in
    /// a list of its own, and that one starts with what the first left (#36829 review). Two lists of one design each take
    /// it down twice, by less than a second's design would, and a list asked for once it is all gone builds nothing.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_later_list_of_recent_designs_has_only_the_time_the_first_left() {
        let keys = cold_recents("one-budget", 3);
        let whole = std::time::Duration::from_secs(600);
        let mut h = HomeState { cold: std::sync::Arc::new(ColdPictures::lasting(whole)), ..HomeState::default() };
        let mut left = whole;
        for key in &keys[..2] {
            h.queued = vec![key.clone()];
            start_jobs(&mut h);
            let rx = h.rx.take().unwrap();
            let asked = std::time::Instant::now();
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the card gets an answer").0, *key);
            // the thread has accounted for the list once its channel is closed
            assert!(rx.recv_timeout(std::time::Duration::from_secs(60)).is_err());
            let now = h.cold.left();
            assert!(now < left, "{key}: {now:?} left of {left:?}");
            assert!(left - now <= asked.elapsed() + std::time::Duration::from_secs(5), "{key}: {:?} counted", left - now);
            left = now;
        }
        // with a graphics adapter a design built for its card has its picture, without one its mark
        let kept = |key: &String| [cache_path(key).unwrap(), no_picture_mark(key).unwrap()];
        let built = |key: &String| kept(key).iter().any(|p| p.exists());
        assert!(keys[..2].iter().all(built), "both lists were built");
        h.cold.spend(left);
        h.queued = keys[2..].to_vec();
        start_jobs(&mut h);
        assert!(answers(&mut h, &keys[2..])[0].1.is_none());
        assert!(!built(&keys[2]), "nothing is built once the time is gone, so this one keeps its chance");
        for key in &keys {
            for path in kept(key) {
                let _ = std::fs::remove_file(path);
            }
            std::fs::remove_file(key).unwrap();
        }
    }

    /// A build may outlast the app's close: reading a file does not notice that it is stopped. So closing takes back the
    /// mark of the design being built by itself, and none is written afterwards, while a design that had used the
    /// time up keeps its own (#36829 review).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_takes_back_the_mark_of_the_design_being_built_without_waiting_for_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-cold-marks-{}", std::process::id()));
        let [cut_off, late] = ["cut-off.none", "late.none"].map(|n| dir.join(n));
        let whole = std::time::Duration::from_secs(600);
        let cold = std::sync::Arc::new(ColdPictures::lasting(whole));
        let closed = |cold: &std::sync::Arc<ColdPictures>| {
            let gone = cold.close().recv_timeout(std::time::Duration::from_secs(60));
            assert_eq!(gone, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "closing is told once the mark is dealt with");
        };
        assert!(cold.start(Some(cut_off.clone())).is_ok() && cut_off.exists());
        closed(&cold);
        assert!(!cut_off.exists(), "gone though the design is still being built");
        cold.built(false);
        assert!(cold.start(Some(cut_off.clone())).is_err() && !cut_off.exists(), "none is written while closing");
        let cold = std::sync::Arc::new(ColdPictures::lasting(whole));
        assert!(cold.start(Some(late.clone())).is_ok() && cold.begin());
        cold.time_up(&solidcraft_engine::doc::progress::Progress::default());
        closed(&cold);
        cold.built(false);
        assert!(late.exists(), "it had its time");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The time can run out while a closing app still waits to delete the mark of the design it cut off (#36829 review).
    /// The close came first, so the design never had its time and its mark goes; before, the mark was kept and answered
    /// for it at the next launch. Both ways to the mark are taken: the closing app's own, and the build's end.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn time_that_runs_out_after_the_close_leaves_no_mark() {
        let dir = std::env::temp_dir().join(format!("solidcraft-close-then-late-{}", std::process::id()));
        for (name, build_ends_first) in [("deleted-by-the-close.none", false), ("deleted-by-the-build.none", true)] {
            let mark = dir.join(name);
            let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin() && mark.exists());
            // as `close` does before its thread gets to the mark
            cold.closing.set(std::time::Instant::now()).unwrap();
            let stop = solidcraft_engine::doc::progress::Progress::default();
            cold.time_up(&stop);
            assert!(stop.is_cancelled() && cold.left().is_zero(), "the time is up all the same");
            if build_ends_first {
                cold.built(false);
            } else {
                let gone = cold.close().recv_timeout(std::time::Duration::from_secs(60));
                assert_eq!(gone, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
            }
            assert!(!mark.exists(), "{name}: the mark answers for a design that was cut off");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The other way round: the time was up, and the app closed before the thread that stops the build had said so (#36829
    /// review). A design that had the whole time has its answer, as when that thread comes first, whether the closing
    /// app or the build's end gets to the mark; one that had the rest of it is tried again. Before, both were.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_close_after_the_time_keeps_what_the_time_says() {
        let dir = std::env::temp_dir().join(format!("solidcraft-late-then-close-{}", std::process::id()));
        for (shared, build_ends_first) in [(false, false), (false, true), (true, false), (true, true)] {
            let mark = dir.join(format!("{shared}-{build_ends_first}.none"));
            let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
            cold.lock().shared = shared;
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
            cold.lock().until = Some(std::time::Instant::now());
            if build_ends_first {
                cold.closing.set(std::time::Instant::now()).unwrap();
                cold.built(false);
            } else {
                let gone = cold.close().recv_timeout(std::time::Duration::from_secs(60));
                assert_eq!(gone, Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
            }
            cold.time_up(&solidcraft_engine::doc::progress::Progress::default());
            cold.built(false);
            let counted = std::fs::metadata(&mark).map(|m| m.len()).ok();
            assert_eq!(counted, (!shared).then_some(TRIES), "shared {shared}, the build ended first {build_ends_first}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A renderer that fails after the time, on a design with only the rest of it, is no failed build (#36829 review): the
    /// time says that the design is tried again, though the thread that stops it has not come yet. Before, that build
    /// was counted, and with one before it the design was never tried again. A failure within the time counts as one build,
    /// whether the end of the build, the thread that stops it or the closing app gets to the mark first (#42890 review).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_picture_that_fails_after_the_time_is_judged_by_the_time() {
        let dir = std::env::temp_dir().join(format!("solidcraft-late-failure-{}", std::process::id()));
        let cases = [true, false].into_iter().flat_map(|late| [true, false].map(|shared| (late, shared)));
        for ((late, shared), first) in cases.flat_map(|c| ["build", "time", "close"].map(|first| (c, first))) {
            let name = format!("late {late}, shared {shared}, {first} first");
            let mark = dir.join(format!("{late}-{shared}-{first}.none"));
            let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
            cold.lock().shared = shared;
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
            let over = || cold.lock().until = Some(std::time::Instant::now());
            if late {
                over();
            }
            cold.not_drawn();
            over();
            match first {
                "time" => cold.time_up(&solidcraft_engine::doc::progress::Progress::default()),
                "close" => {
                    let gone = cold.close().recv_timeout(std::time::Duration::from_secs(60));
                    assert_eq!(gone, Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "{name}");
                }
                _ => {}
            }
            cold.built(false);
            let counted = if late { (!shared).then_some(TRIES) } else { Some(1) };
            assert_eq!(std::fs::metadata(&mark).map(|m| m.len()).ok(), counted, "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The time is asked for before each design, not only by the thread that stops the build (#36829 review): that one
    /// can come late, and the next design was then started and read after the time was over.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_design_begins_after_the_time_though_nothing_has_stopped_it_yet() {
        let dir = std::env::temp_dir().join(format!("solidcraft-late-stop-{}", std::process::id()));
        let mark = dir.join("late.none");
        let cold = ColdPictures::lasting(std::time::Duration::from_secs(600));
        let over = |cold: &ColdPictures| cold.lock().until = Some(std::time::Instant::now());
        cold.begin_list();
        assert_eq!(cold.start(Some(mark.clone())), Ok(()));
        over(&cold);
        assert!(!cold.begin(), "started in time, but not read any more");
        cold.built(false);
        assert!(!mark.exists(), "so nothing is said of it");
        assert_eq!(cold.start(Some(mark.clone())), Err(NotBuilt::Done));
        assert!(!mark.exists());
        // The next list has what the first one left.
        cold.spend(std::time::Duration::from_secs(1));
        cold.begin_list();
        assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
        // Another file came to the path meanwhile: the mark goes, also once the time has made it the answer.
        cold.time_up(&solidcraft_engine::doc::progress::Progress::default());
        cold.replaced();
        assert!(!mark.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A design built after a wait for another window has not had the launch's whole time (#36829 review), so running out
    /// of it says nothing of the design. Before, the wait was not counted, and the design was never tried again.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_wait_for_another_window_is_not_the_designs_own_time() {
        let dir = std::env::temp_dir().join(format!("solidcraft-waited-{}", std::process::id()));
        let mark = dir.join("waited.none");
        let [other, cold] = [ColdPictures::default(), ColdPictures::default()].map(std::sync::Arc::new);
        assert!(other.start(Some(mark.clone())).is_ok() && other.begin());
        assert_eq!(cold.start(Some(mark.clone())), Err(NotBuilt::Elsewhere));
        assert!(other.close().recv_timeout(std::time::Duration::from_secs(60)).is_err(), "the other window closes");
        assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
        cold.time_up(&solidcraft_engine::doc::progress::Progress::default());
        cold.built(false);
        assert!(!mark.exists(), "it is tried at the next launch");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A build with the rest of the time that ends after it, but before the thread that stops it has said so, is cut off
    /// all the same (#36829 review). Before, its mark became the answer. A design that had all of the time answers.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_build_that_ends_before_the_late_stop_is_judged_by_the_time() {
        let dir = std::env::temp_dir().join(format!("solidcraft-late-stop-end-{}", std::process::id()));
        for (name, shared) in [("rest.none", true), ("whole.none", false)] {
            let mark = dir.join(name);
            let cold = ColdPictures::default();
            cold.lock().shared = shared;
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
            cold.lock().until = Some(std::time::Instant::now());
            cold.built(false);
            assert_eq!(std::fs::metadata(&mark).map(|m| m.len()).ok(), (!shared).then_some(TRIES), "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file that can't be read when its card is drawn says nothing of the design (#36829 review), while one that is read and
    /// is no design does. So does a board: KiCad's settings and its project, which it opens without, are not it (#42890 review).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_that_cant_be_read_just_now_is_no_answer() {
        let dir = std::env::temp_dir().join(format!("solidcraft-unreadable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [away, broken, board] = ["away.sc", "broken.sc", "broken.kicad_pcb"].map(|n| dir.join(n));
        for path in [&broken, &board] {
            std::fs::write(path, b"no design").unwrap();
        }
        for (path, told) in [(away, true), (broken, false), (board, false)] {
            let said = std::cell::Cell::new(false);
            let made = make_unless(path.to_str().unwrap(), &|| false, &|| true, &|| said.set(true));
            assert!(made.1.is_none());
            assert_eq!(said.get(), told, "{}", path.display());
        }
        // Another program holds the file, which opens and can't be read: opened again, it says nothing of that failure. (Only
        // Windows keeps a reader out of a locked file.)
        #[cfg(windows)]
        for name in ["held.sc", "held.step", "held.kicad_pcb"] {
            let path = dir.join(name);
            std::fs::write(&path, b"no design").unwrap();
            let other = std::fs::File::options().write(true).open(&path).unwrap();
            other.lock().unwrap();
            assert!(std::fs::File::open(&path).is_ok(), "{name}");
            let said = std::cell::Cell::new(false);
            let made = make_unless(path.to_str().unwrap(), &|| false, &|| true, &|| said.set(true));
            assert!(made.1.is_none() && said.get(), "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A picture the renderer failed on says nothing about its design (#36829 review): that is tried once more, as after a
    /// build that did not finish, and a second failure is the answer. Before, the first one was.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_whose_picture_was_not_drawn_is_tried_once_more() {
        let dir = std::env::temp_dir().join(format!("solidcraft-not-drawn-{}", std::process::id()));
        let mark = dir.join("not-drawn.none");
        for failed in 1..=TRIES {
            let cold = ColdPictures::default();
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin(), "failure {failed}");
            cold.not_drawn();
            cold.built(false);
            assert_eq!(std::fs::metadata(&mark).unwrap().len(), failed);
        }
        assert_eq!(ColdPictures::default().start(Some(mark)), Err(NotBuilt::Done));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A design stopped after it was drawn and before its picture was kept is shown now, and is not built at every launch
    /// (#36829 review): its mark goes only for a picture the next launch finds. Before, it went for the one shown.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_picture_the_stop_kept_from_the_cache_leaves_the_mark() {
        let own = std::env::temp_dir().join(format!("solidcraft-not-kept-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("not-kept", 1);
        let stop = solidcraft_engine::doc::progress::Progress::default();
        assert!(needs_no_mark(&keys[0], &stop), "not stopped: a cache that can't be written says nothing of the design");
        stop.cancel();
        assert!(!needs_no_mark(&keys[0], &stop));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(cache_path(&keys[0]).unwrap(), b"no picture").unwrap();
        assert!(!needs_no_mark(&keys[0], &stop), "the next launch can't read what is there");
        std::fs::write(cache_path(&keys[0]).unwrap(), SAMPLE_PICTURES[0]).unwrap();
        assert!(needs_no_mark(&keys[0], &stop));
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// The app can end before its mark is taken back: the design ended it, or its drive did not answer in the time a
    /// closing app waits (#36829 review). One such end is no answer, so the next launch builds the design again; before,
    /// it never got a picture. A second one is the answer, so a design that ends the app does so twice at most. A
    /// build that finishes answers at once, and one cut off by a close that could delete the mark counts for nothing.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_whose_build_did_not_finish_is_tried_once_more() {
        let own = std::env::temp_dir().join(format!("solidcraft-not-finished-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("not-finished", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        let (to_build, answered) = ((keys.clone(), 0), (Vec::new(), 1));
        // A launch that starts to build the design, and what it says of the design at its end.
        let start = || {
            let cold = std::sync::Arc::new(ColdPictures::default());
            assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin() && mark.exists());
            cold
        };
        // The process ends: the system lets go of the mark, and nothing else happens to it.
        drop(start());
        assert!(mark.exists());
        assert_eq!(left_to_build(&keys, &own), to_build, "one build that did not finish is no answer");
        assert_eq!(start().close().recv_timeout(std::time::Duration::from_secs(60)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
        assert_eq!(std::fs::metadata(&mark).unwrap().len(), 1, "a close says nothing of the design, and nothing of the build before it");
        assert_eq!(left_to_build(&keys, &own), to_build);
        drop(start());
        assert_eq!(left_to_build(&keys, &own), answered, "the second one is");
        std::fs::remove_file(&mark).unwrap();
        start().built(false);
        assert_eq!(left_to_build(&keys, &own), answered, "a finished build answers at once");
        std::fs::remove_file(&mark).unwrap();
        start().time_up(&solidcraft_engine::doc::progress::Progress::default());
        assert_eq!(left_to_build(&keys, &own), answered, "one that used the time up answers though the app ended then");
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A design whose turn came too late to be read leaves its mark as it found it (#36829 review): the build before it did
    /// not finish, and still counts. Before, the mark went, so a design that ends the app was built at more launches than
    /// [`TRIES`] whenever one between them had no time left for it. One with no build before leaves no mark.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_never_read_keeps_the_builds_counted_before() {
        let own = std::env::temp_dir().join(format!("solidcraft-never-read-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("never-read", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        let late = || {
            let cold = ColdPictures::default();
            assert_eq!(cold.start(Some(mark.clone())), Ok(()));
            cold.spend(COLD_PICTURES);
            assert!(!cold.begin(), "no time is left to read it");
            cold.built(false);
        };
        late();
        assert!(!mark.exists(), "no build counts");
        drop(Mark::write(mark.clone()).unwrap()); // a build that ended the app
        late();
        assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "one build may still be tried");
        drop(Mark::write(mark.clone()).unwrap());
        assert_eq!(left_to_build(&keys, &own), (Vec::new(), 1), "the second that did not finish is the answer");
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A design file dated before 1970 has a mark too, and another one once its date changes (#36829 review). Before, it had
    /// none, so one that gives no picture was built at every launch.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_dated_before_1970_that_gives_no_picture_is_not_built_again() {
        let own = std::env::temp_dir().join(format!("solidcraft-before-1970-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("before-1970", 1);
        let date = |days: u64| {
            let file = std::fs::File::options().write(true).open(&keys[0]).unwrap();
            file.set_modified(std::time::UNIX_EPOCH - std::time::Duration::from_secs(days * 24 * 3600)).unwrap();
        };
        date(400);
        let cold = ColdPictures::default();
        assert!(cold.start(no_picture_mark(&keys[0])).is_ok() && cold.begin());
        cold.built(false);
        assert_eq!(left_to_build(&keys, &own), (Vec::new(), 1), "it gave no picture before");
        date(399);
        assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "a file with another date is tried");
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A mark that can't be deleted when the app closes, as another program has it open, counts no build (#36829
    /// review): the design cut off is tried at the next launch, however often that happens. Before, the first one that
    /// stayed behind answered for it. Windows alone refuses to delete a file that is open.
    #[cfg(windows)]
    #[test]
    fn a_mark_that_cannot_be_deleted_counts_no_build() {
        use std::os::windows::fs::OpenOptionsExt;
        let own = std::env::temp_dir().join(format!("solidcraft-mark-stays-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("mark-stays", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        for launch in 1..=3 {
            let cold = std::sync::Arc::new(ColdPictures::default());
            assert!(cold.start(Some(mark.clone())).is_ok());
            // It may be read and written by others meanwhile, not deleted.
            let other = std::fs::File::options().read(true).share_mode(0x1 | 0x2).open(&mark).unwrap();
            assert_eq!(cold.close().recv_timeout(std::time::Duration::from_secs(60)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
            assert!(mark.exists(), "the test needs the mark to stay");
            assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "launch {launch}: it was only cut off");
            drop(other);
        }
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// The window that is closing waits neither for a mark being written or deleted on a slow drive nor for the
    /// deleting of its own (#36829 review): here another thread holds the marks until closing has returned.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_returns_while_a_mark_is_being_written() {
        let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
        let (writing, written) = std::sync::mpsc::channel();
        let (returned, wait) = std::sync::mpsc::channel::<()>();
        let slow = cold.clone();
        let drive = std::thread::spawn(move || {
            let _marks = slow.lock();
            writing.send(()).unwrap();
            wait.recv_timeout(std::time::Duration::from_secs(10)).is_ok()
        });
        written.recv().unwrap();
        let gone = cold.close();
        let _ = returned.send(());
        assert!(drive.join().unwrap(), "closing waited for the marks");
        assert_eq!(gone.recv_timeout(std::time::Duration::from_secs(60)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
    }

    /// The time for the recent designs ends the build only when it runs out, not when the list is done before.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_time_for_recent_designs_stops_them_only_when_it_runs_out() {
        let run = |left: std::time::Duration, done_first: bool| {
            let cold = ColdPictures::lasting(left);
            let stop = solidcraft_engine::doc::progress::Progress::default();
            let (ended, end) = std::sync::mpsc::channel();
            let list = (!done_first).then_some(ended);
            cold.watch_time(cold.begin_list(), &end, &stop);
            drop(list);
            (stop.is_cancelled(), cold.left())
        };
        assert_eq!(run(std::time::Duration::ZERO, false), (true, std::time::Duration::ZERO));
        let whole = std::time::Duration::from_secs(600);
        assert_eq!(run(whole, true), (false, whole));
    }

    /// What a launch leaves to be built of these recent designs, and how many cards it answers at once. The pictures
    /// not used for a month are deleted on the way, in `own` alone.
    #[cfg(not(target_arch = "wasm32"))]
    fn left_to_build(keys: &[String], own: &std::path::Path) -> (Vec<String>, usize) {
        let (tx, rx) = std::sync::mpsc::channel();
        let sweep = || {
            solidcraft_engine::slicer_files::sweep(own, std::time::SystemTime::now(), KEEP_PICTURES);
        };
        (read_then_sweep(keys.to_vec(), &tx, sweep).unwrap(), rx.try_iter().count())
    }

    /// Two windows can want the picture of one recent design (#36829 review). While the first builds it, its mark says
    /// nothing yet: the second does not take it for an answer, and leaves the design and the mark to the first. Once no
    /// window holds it, the mark is the answer.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_mark_held_by_a_window_still_building_the_design_is_no_answer() {
        let own = std::env::temp_dir().join(format!("solidcraft-two-windows-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("two-windows", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        let [first, second] = [ColdPictures::default(), ColdPictures::default()];
        assert!(first.start(Some(mark.clone())).is_ok() && first.begin() && mark.exists());
        assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "the first window has not finished");
        assert_eq!(second.start(Some(mark.clone())), Err(NotBuilt::Elsewhere), "the second leaves it to the first");
        second.built(true);
        assert!(mark.exists(), "the mark is the first window's");
        first.built(false);
        assert_eq!(left_to_build(&keys, &own), (Vec::new(), 1), "the first window got no picture");
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// While another window builds a recent design, this one waits for it and does not build it as well (#36829 review):
    /// its card then has the picture the other made, or none. Before, it was built here too, uncounted, so a design that
    /// had ended the app once was started twice more. The other window finds no picture, makes one, or ends in its second
    /// build.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_another_window_is_building_is_waited_for_and_not_built_again() {
        let own = std::env::temp_dir().join(format!("solidcraft-other-window-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("other-window", 1);
        let (mark, card) = (no_picture_mark(&keys[0]).unwrap(), cache_path(&keys[0]).unwrap());
        for (end, pictured) in [("none", false), ("picture", true), ("ended", false)] {
            if end == "ended" {
                drop(Mark::write(mark.clone()).unwrap()); // its first build did not finish
            }
            let other = ColdPictures::default();
            assert_eq!(other.start(Some(mark.clone())), Ok(()));
            assert!(other.begin());
            let (tx, rx) = std::sync::mpsc::channel();
            let made = card.clone();
            let own_time = std::sync::Arc::new(ColdPictures::default());
            let waiting = own_time.clone();
            let window = std::thread::spawn(move || {
                // The other window goes on once this one has met its mark; the minute only ends a test that never does.
                let since = std::time::Instant::now();
                let met = || waiting.elsewhere.load(std::sync::atomic::Ordering::Acquire) > 0;
                while !met() && since.elapsed() < std::time::Duration::from_secs(60) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let early = !met() || rx.try_recv().is_ok();
                match end {
                    "none" => other.built(false),
                    "picture" => {
                        std::fs::write(made, SAMPLE_PICTURES[0]).unwrap();
                        other.built(true);
                    }
                    _ => drop(other),
                }
                (early, rx)
            });
            let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
            build_cold(keys.clone(), &tx, &stop, &own_time);
            let (early, rx) = window.join().unwrap();
            assert!(!early, "{end}: the card was answered while the other window was at it, or its mark was never met");
            assert_eq!(stop.features().1, 0, "{end}: the design was built here too");
            let (key, picture, _) = rx.recv().unwrap();
            assert!(key == keys[0] && picture.is_some() == pictured, "{end}: what the other window found is not shown");
            assert_eq!(mark.exists(), !pictured, "{end}");
            // Neither the mark nor the picture is left to the next case.
            let _ = std::fs::remove_file(&mark);
            let _ = std::fs::remove_file(&card);
        }
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A window can delete its mark after another has opened it and before that one locks it (#36829 review). The lock
    /// then has to be on the file that is there now: one on the deleted file counted nothing, and kept no other window
    /// from building the design as well.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_mark_deleted_before_it_is_locked_is_made_again() {
        let dir = std::env::temp_dir().join(format!("solidcraft-mark-deleted-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("design.none");
        let first = Mark::write(path.clone()).unwrap().unwrap();
        let opened = Mark::open(&path).unwrap();
        first.delete();
        let second = Mark::hold(opened, path.clone()).unwrap();
        assert_eq!(std::fs::metadata(&path).map(|m| m.len()).ok(), Some(1), "the build is counted where others look");
        assert!(matches!(Mark::write(path.clone()), Err(NotBuilt::Elsewhere)), "a third window is kept out");
        second.delete();
        // A third window that has made a new mark meanwhile, and holds it, is building the design.
        let first = Mark::write(path.clone()).unwrap().unwrap();
        let opened = Mark::open(&path).unwrap();
        first.delete();
        let third = Mark::write(path.clone()).unwrap().unwrap();
        assert!(matches!(Mark::hold(opened, path.clone()), Err(NotBuilt::Elsewhere)), "the design is left to the third window");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 1, "only its build is counted");
        third.delete();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A lock on a mark that is deleted or replaced by the time it is held is never counted (#36829 review): the file at
    /// the path is the mark, and only the handle that is on it says so. Before, the last look at the path could lock a
    /// file another window was deleting, and the build was counted where no launch looks.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn only_the_file_at_the_path_is_the_mark() {
        use solidcraft_engine::io::vfs::is_at;
        let dir = std::env::temp_dir().join(format!("solidcraft-mark-at-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("design.none");
        let held = Mark::open(&path).unwrap();
        assert!(is_at(&held, &path));
        std::fs::remove_file(&path).unwrap();
        assert!(!is_at(&held, &path), "deleted");
        let new = Mark::open(&path).unwrap();
        assert!(!is_at(&held, &path) && is_at(&new, &path), "replaced by a file as long as it");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The mark answers only for a design whose reading had begun (#36829 review). When there is no memory for it by
    /// then, or its time ran out before, nothing is known of it, and a later launch tries it. Before, both were kept as
    /// "no picture" until the file changed.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_design_that_was_never_read_is_not_answered_for() {
        let keys = cold_recents("never-read", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        // The memory ran short after the design was started: the machine can spare 1 MB, and the file is over it.
        let cold = ColdPictures::default();
        assert!(cold.start(Some(mark.clone())).is_ok() && mark.exists());
        let made = solidcraft_kernel::step_with_memory_to_spare(1, || make_begun(&keys[0], &stop, &|| cold.begin(), &|| {}));
        assert!(made.1.is_none() && stop.features().1 == 0, "it was read");
        cold.built(false);
        assert!(!mark.exists(), "no memory for it just now");
        // The time ran out between the two.
        let cold = ColdPictures::default();
        assert!(cold.start(Some(mark.clone())).is_ok() && mark.exists());
        cold.time_up(&solidcraft_engine::doc::progress::Progress::default());
        assert!(!cold.begin(), "it is not read any more");
        cold.built(false);
        assert!(!mark.exists(), "the time ran out before it was read");
        std::fs::remove_file(&keys[0]).unwrap();
    }

    /// A picture made elsewhere after the list was read is shown, though there is no time left to build anything
    /// (#36829 review): it needs none.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_picture_that_came_meanwhile_is_shown_with_no_time_left() {
        let own = std::env::temp_dir().join(format!("solidcraft-came-meanwhile-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("came-meanwhile", 2);
        assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "neither has a picture yet");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(cache_path(&keys[1]).unwrap(), SAMPLE_PICTURES[0]).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        build_cold(keys.clone(), &tx, &stop, &std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::ZERO)));
        let shown: Vec<_> = rx.try_iter().map(|(key, picture, _)| (key, picture.is_some())).collect();
        assert_eq!(shown, [(keys[0].clone(), false), (keys[1].clone(), true)]);
        assert_eq!(stop.features().1, 0, "nothing was built");
        std::fs::remove_dir_all(&own).unwrap();
        for key in &keys {
            std::fs::remove_file(key).unwrap();
        }
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A design answered from its mark at each launch keeps the mark, as a picture in use is kept (#36829 review): the
    /// sweep of what was not used for a month took it away, and the design was built again. A mark that can't be
    /// touched (here a folder of its name) still answers.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_mark_in_use_outlives_the_sweep_of_old_pictures() {
        let own = std::env::temp_dir().join(format!("solidcraft-mark-in-use-{}", std::process::id()));
        TEST_PICTURES.with(|d| *d.borrow_mut() = Some(own.clone()));
        let keys = cold_recents("mark-in-use", 1);
        let mark = no_picture_mark(&keys[0]).unwrap();
        let cold = ColdPictures::default();
        assert!(cold.start(Some(mark.clone())).is_ok() && cold.begin());
        cold.built(false);
        let long_ago = std::time::SystemTime::now() - 2 * KEEP_PICTURES;
        std::fs::File::options().write(true).open(&mark).unwrap().set_modified(long_ago).unwrap();
        assert_eq!(left_to_build(&keys, &own), (Vec::new(), 1), "answered from the mark");
        assert!(mark.exists(), "the mark just used was taken for an old one");
        std::fs::remove_file(&mark).unwrap();
        assert_eq!(left_to_build(&keys, &own), (keys.clone(), 0), "with no mark it is to be built");
        std::fs::create_dir(&mark).unwrap();
        assert_eq!(left_to_build(&keys, &own), (Vec::new(), 1), "a mark that can't be touched still stands");
        std::fs::remove_dir_all(&own).unwrap();
        std::fs::remove_file(&keys[0]).unwrap();
        TEST_PICTURES.with(|d| *d.borrow_mut() = None);
    }

    /// A file over the largest size to open is not begun, and so not marked (#36829 review): the size can be raised in
    /// Preferences, and the design then gets its chance. One of the largest size is read. Each kind of file has the limit
    /// it is opened under: a part, an assembly and a drawing that of a design.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_design_over_the_size_limit_is_not_begun() {
        use solidcraft_engine::io::limits::Kind;
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        assert!(Kind::Design.limit() < Kind::Step.limit() && Kind::Step.limit() < Kind::PointCloud.limit(), "three limits to tell apart");
        let designs = ["sc", "scprt", "scasm", "solidcraft", "json", "scdwg", "SCPRT"].map(|ext| (ext, Kind::Design));
        for (ext, kind) in designs.into_iter().chain([("stl", Kind::Step), ("ply", Kind::PointCloud), ("sc.bak", Kind::Design)]) {
            let path = std::env::temp_dir().join(format!("solidcraft-over-the-limit-{}.{ext}", std::process::id()));
            let key = path.to_string_lossy().into_owned();
            for (size, begun) in [(kind.limit() + 1, false), (kind.limit(), true)] {
                std::fs::File::create(&path).unwrap().set_len(size).unwrap();
                let asked = std::cell::Cell::new(false);
                // Asked, it answers no: nothing of the file is read here.
                let begin = || {
                    asked.set(true);
                    false
                };
                let made = make_begun(&key, &stop, &begin, &|| {});
                assert!(made.1.is_none());
                assert_eq!(asked.get(), begun, ".{ext}, {size} bytes");
            }
            std::fs::remove_file(path).unwrap();
        }
    }

    /// A board is read under a limit of its own, below that of other imports, and a KiCad project is opened as the board
    /// beside it (#36829 review): over that limit neither is begun, so no mark answers for the project once its board is
    /// smaller. Before, both were begun, and the refusal was taken for the answer.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_board_over_its_own_limit_is_not_begun() {
        use solidcraft_engine::io::{MAX_KICAD_BYTES, limits::Kind};
        let dir = std::env::temp_dir().join(format!("solidcraft-large-board-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [project, board] = ["board.kicad_pro", "board.kicad_pcb"].map(|n| dir.join(n));
        std::fs::write(&project, b"{}").unwrap();
        let limit = MAX_KICAD_BYTES as u64;
        assert!(limit < Kind::Step.limit());
        for (size, over) in [(limit + 1, true), (limit, false)] {
            std::fs::File::create(&board).unwrap().set_len(size).unwrap();
            for key in [&project, &board] {
                assert_eq!(past_the_size_limit(key.to_str().unwrap()), over, "{}, {size} bytes", key.display());
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Too little memory just now says nothing about the design (#36829 review): it is not built, and not marked, so a
    /// later launch tries it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recent_design_there_is_no_memory_for_now_keeps_its_chance() {
        let keys = cold_recents("no-memory-now", 1);
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let cold = std::sync::Arc::new(ColdPictures::default());
        // As if the machine could spare 1 MB: the file is over it.
        solidcraft_kernel::step_with_memory_to_spare(1, || build_cold(keys.clone(), &tx, &stop, &cold));
        let (key, picture, _) = rx.recv().unwrap();
        assert!(key == keys[0] && picture.is_none(), "the card is answered");
        assert_eq!(stop.features().1, 0, "nothing was built");
        assert!(!no_picture_mark(&key).unwrap().exists(), "and nothing says that it can't be");
        std::fs::remove_file(key).unwrap();
    }

    /// Closing the app soon after its start says nothing about the design being built: it is not
    /// marked, so the next launch tries it again.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn closing_before_the_time_is_up_leaves_the_recent_design_to_the_next_launch() {
        let keys = cold_recents("closing-early", 1);
        let cold = std::sync::Arc::new(ColdPictures::lasting(std::time::Duration::from_secs(600)));
        let mut h = HomeState { queued: keys.clone(), cold, ..HomeState::default() };
        h.stop.hold_at(0);
        start_jobs(&mut h);
        being_built(&h);
        let mark = no_picture_mark(&keys[0]).unwrap();
        assert!(mark.exists(), "marked while it is built, in case it ends the app");
        finish_pictures(&mut h, std::time::Duration::from_secs(60));
        assert!(!mark.exists(), "the mark outlived a normal close");
        std::fs::remove_file(&keys[0]).unwrap();
    }

    #[test]
    fn first_home_frame_shows_placeholders_and_the_sample_pictures_arrive_without_building_any_model() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        h.frames(1);
        assert!(h.app.home.ready_samples() < solidcraft_engine::sample::samples().len(), "the first frame decodes nothing");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.home.ready_samples() < solidcraft_engine::sample::samples().len() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.frames(1);
        }
        assert_eq!(h.app.home.ready_samples(), solidcraft_engine::sample::samples().len());
        assert!(h.app.home.samples.is_empty(), "no sample model was built");
    }

    #[test]
    fn opening_a_sample_from_home_restores_the_assistant_contents() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.ai_features = true;
        h.app.start("ui.assistant");
        h.frames(3);
        assert!(h.app.agent_chat.panel_rect.is_some());
        h.app.disable_panel_runtime().unwrap();
        let saved = std::mem::take(&mut h.app.panel_layout_preferences);

        let mut h = crate::scenario::Harness::new();
        h.app.disable_panel_runtime().unwrap();
        h.app.panel_layout_preferences = saved;
        h.app.preferences.ai_features = true;
        h.app.home.open = true;
        h.frames(2);
        assert!(!h.app.agent_chat.open);

        // Deliver a ready sample during Home's paint, after the panel services' frame tick.
        h.app.home.samples.insert(0, solidcraft_engine_app::session());
        h.app.home.wanted = Some(0);
        h.frames(3);
        assert!(!h.app.home.open);
        assert!(h.app.agent_chat.panel_rect.is_some(), "the restored Assistant must draw its contents in the new document");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn selecting_a_sample_does_not_wait_for_a_running_cold_recent() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let (_blocked_worker, rx) = std::sync::mpsc::channel();
        app.home.rx = Some(rx);
        app.home.open = false;
        let ctx = egui::Context::default();
        open_sample(&mut app, 1);
        assert!(app.home.open, "a programmatic selection from a document must start the sample job too");
        let began = std::time::Instant::now();
        while app.home.open && began.elapsed() < std::time::Duration::from_secs(30) {
            poll(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!app.home.open, "the recent worker is still blocked, but the sample must open");
        assert!(app.home.rx.is_some());
        assert_eq!(app.session.doc.name, "Sheet Metal Bracket");
        assert!(!app.session.is_dirty());
    }

    /// The shipped picture of the sample being opened can arrive after it was asked for: that is
    /// not its build failing, and the sample still opens (#4349 fixed it; it had made the
    /// `s15_start_page_sample_save_reopen` scenario fail depending on timing).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_sample_picture_arriving_while_the_sample_builds_is_not_a_failed_build() {
        let mut app = SolveApp::new(Session::default(), Default::default());
        let (pictures, rx) = std::sync::mpsc::channel();
        app.home.rx = Some(rx);
        let ctx = egui::Context::default();
        open_sample(&mut app, 0);
        assert!(app.home.open && app.home.wanted == Some(0));
        pictures.send(("sample:0".into(), sample_picture(0), None)).unwrap();
        let began = std::time::Instant::now();
        while app.home.open && began.elapsed() < std::time::Duration::from_secs(30) {
            poll(&mut app, &ctx);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(app.status.as_ref().is_none_or(|(_, _, error)| !error), "{:?}", app.status);
        assert!(!app.home.open, "the sample opens once built");
        assert_eq!(app.session.doc.name, "Sample Plate");
    }

    #[test]
    fn recent_list_is_newest_first_and_bounded() {
        let mut h = HomeState::default();
        for i in 0..20 {
            h.add_recent(&format!("/d/{i}.solidcraft"));
        }
        h.add_recent("/d/5.solidcraft");
        assert_eq!(h.recent.len(), MAX_RECENT);
        assert_eq!(h.recent.first().map(String::as_str), Some("/d/5.solidcraft"));
        assert_eq!(h.recent.iter().filter(|p| p.as_str() == "/d/5.solidcraft").count(), 1);
    }

    /// #35520: pinned designs stay on top in the order they were pinned, outside the list's size;
    /// opening one leaves it there, and an unpinned one goes back to its place by time.
    #[test]
    fn pinned_designs_stay_on_top_of_the_recent_list_and_outside_its_size() {
        let mut h = HomeState::default();
        for (time, name) in ["a", "b", "c", "d"].into_iter().enumerate() {
            h.add_recent(&format!("/d/{name}.sc"));
            h.opened_at.insert(format!("/d/{name}.sc"), time as u64);
        }
        h.set_pinned("/d/b.sc", true);
        h.set_pinned("/d/a.sc", true);
        h.set_pinned("/d/a.sc", true);
        h.set_pinned("/d/none.sc", true);
        assert_eq!(h.recent, ["/d/b.sc", "/d/a.sc", "/d/d.sc", "/d/c.sc"]);
        h.add_recent("/d/./a.sc");
        h.add_recent("/d/c.sc");
        assert_eq!(h.recent, ["/d/b.sc", "/d/./a.sc", "/d/c.sc", "/d/d.sc"], "a pinned design keeps its place");
        assert_eq!(h.pinned_count(), 2);

        h.opened_at.insert("/d/c.sc".into(), 5);
        h.set_pinned("/d/b.sc", false);
        assert_eq!(h.recent, ["/d/./a.sc", "/d/c.sc", "/d/d.sc", "/d/b.sc"], "between those opened before and after it");

        for i in 0..40 {
            h.add_recent(&format!("/e/{i}.sc"));
        }
        for pin in [true, false] {
            h.set_pinned("/e/35.sc", pin);
        }
        assert_eq!(h.recent[1..6], ["/e/39.sc", "/e/38.sc", "/e/37.sc", "/e/36.sc", "/e/35.sc"], "opened within one second, back in place");
        assert_eq!((h.recent.len(), h.recent[0].as_str(), h.recent[1].as_str()), (1 + MAX_RECENT, "/d/./a.sc", "/e/39.sc"));
        for path in h.recent.clone() {
            h.set_pinned(&path, true);
        }
        for i in 0..40 {
            h.add_recent(&format!("/f/{i}.sc"));
            h.set_pinned(&format!("/f/{i}.sc"), true);
        }
        assert_eq!((h.pinned_count(), h.pinned.len()), (MAX_PINNED, MAX_PINNED), "no more than the most");
        assert_eq!(h.recent.len(), MAX_PINNED + MAX_RECENT);
        h.forget("/d/a.sc");
        assert_eq!((h.pinned_count(), h.pinned.len()), (MAX_PINNED - 1, MAX_PINNED - 1), "removed from the list, not pinned");
    }

    /// #35520: pins are saved with the recent designs. Damaged preferences pin nothing that isn't
    /// listed, and preferences from before pins open as they were.
    #[test]
    fn pinned_designs_are_saved_with_the_recent_ones() {
        let new = || crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let mut app = new();
        for i in 0..20 {
            app.home.add_recent(&format!("/d/{i}.sc"));
            app.home.set_pinned(&format!("/d/{i}.sc"), i < 3);
        }
        let mut other = new();
        other.load_prefs(&app.prefs());
        assert_eq!(other.home.recent, app.home.recent);
        assert_eq!((other.home.recent.len(), other.home.pinned_count()), (3 + MAX_RECENT, 3));

        other.load_prefs(&serde_json::json!({ "recent": ["/d/a.sc", "/d/b.sc"], "recent_pinned": ["/d/b.sc", "/d/gone.sc", 5] }).to_string());
        assert_eq!((other.home.recent.clone(), other.home.pinned.len()), (vec!["/d/b.sc".to_string(), "/d/a.sc".to_string()], 1));
        other.load_prefs(&serde_json::json!({ "recent": ["/d/a.sc", "/d/b.sc"] }).to_string());
        assert_eq!((other.home.recent.len(), other.home.pinned_count()), (2, 0));

        // Saved before pins, with designs opened within one second.
        let names = ["/d/a.sc", "/d/b.sc", "/d/c.sc", "/d/d.sc", "/d/e.sc"];
        let times = serde_json::json!({ "/d/a.sc": 50000, "/d/b.sc": 50000, "/d/c.sc": 50000, "/d/d.sc": 100, "/d/e.sc": 90000 });
        other.load_prefs(&serde_json::json!({ "recent": names, "recent_opened_at": times }).to_string());
        assert_eq!(names.map(|name| other.home.opened_at[name]), [50002, 50001, 50000, 100, 90000]);
        for name in ["/d/a.sc", "/d/b.sc", "/d/c.sc"] {
            other.home.set_pinned(name, true);
            other.home.set_pinned(name, false);
            assert_eq!(other.home.recent[..3], names[..3], "{name} is back in its place");
        }
    }

    /// Preferences that list a design twice (an older version, or two pages writing them) show it
    /// once (#23033), and still hold no more than the list's size.
    #[test]
    fn saved_preferences_that_list_a_design_twice_show_it_once() {
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
        let mut listed: Vec<String> = vec!["/d/a.sc".into(), "/d/b.sc".into(), "/d/a.sc".into()];
        listed.extend((0..20).map(|i| format!("/d/{i}.sc")));
        app.load_prefs(&serde_json::json!({ "recent": listed }).to_string());
        assert_eq!(app.home.recent[..3], ["/d/a.sc", "/d/b.sc", "/d/0.sc"]);
        assert_eq!(app.home.recent.len(), MAX_RECENT);
    }

    /// One file spelt two ways is one entry (#27583): saving it again moves its entry to the top,
    /// removing it removes both spellings, and saved preferences that hold both show it once.
    /// Redundant separators and `.` count on every desktop; `/` against `\` and the drive
    /// letter's case count on Windows only, where they name the same file.
    #[test]
    fn one_design_spelt_two_ways_is_listed_once() {
        let spellings: Vec<(&str, &str)> = if cfg!(windows) {
            vec![(r"D:\d\a.sc", "D:/d/a.sc"), (r"D:\d\a.sc", r"d:\d\a.sc"), (r"D:\d\a.sc", r"D:\d\.\a.sc")]
        } else {
            vec![("/d/a.sc", "/d/./a.sc"), ("/d/a.sc", "/d//a.sc")]
        };
        for (one, other) in spellings {
            let mut h = HomeState::default();
            h.add_recent(one);
            h.add_recent("/d/b.sc");
            h.add_recent(other);
            assert_eq!(h.recent, [other, "/d/b.sc"], "{one} and {other}");
            assert_eq!(h.opened_at.len(), 2, "{one} and {other}");
            h.forget(one);
            assert_eq!(h.recent, ["/d/b.sc"], "{one} and {other}");
            assert!(h.opened_at.keys().all(|p| p == "/d/b.sc"), "{one} and {other}");

            let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            app.load_prefs(&serde_json::json!({ "recent": [one, "/d/b.sc", other] }).to_string());
            assert_eq!(app.home.recent, [one, "/d/b.sc"], "{one} and {other}");
        }
        // Different files stay apart, and case beyond the drive letter is never folded.
        assert!(!same_path_text("/d/a.sc", "/d/b.sc"));
        assert!(!same_path_text("/d/A.sc", "/d/a.sc"));
        #[cfg(not(windows))]
        assert!(!same_path_text("/d/a\\b.sc", "/d/a/b.sc"), "a backslash is part of a Unix file name");
    }

    /// Samples build in the background and make a picture; picking one opens its design.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sample_card_makes_a_picture_and_opens() {
        solidcraft_engine_app::install();
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let (key, img, session) = make("sample:0");
        assert_eq!(key, "sample:0");
        let img = img.unwrap();
        assert_eq!(img.picture.resolution(), THUMB);
        let s = session.unwrap();
        assert_eq!(s.doc.name, "Sample Plate");
        assert!(!s.is_dirty() && s.undo.is_empty());
        let mut app = SolveApp::new(Session::default(), crate::Services::default());
        app.home.samples.insert(0, s);
        app.home.show(app.session.revision);
        open_sample(&mut app, 0);
        assert!(!app.home.open);
        assert_eq!(app.session.doc.name, "Sample Plate");
        assert!(!app.session.is_dirty());
    }

    /// A sample is a new design, on the kernel named for designs; a picture of a file is the program's work.
    #[test]
    fn a_sample_runs_on_the_designs_kernel() {
        let probe = std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel);
        solidcraft_engine::kernel::held_kernel::with_for_designs(probe, || {
            assert_eq!(empty_for(Some(0)).doc.runs_on.name(), Some("probe"));
            assert_eq!(empty_for(None).doc.runs_on.name(), None);
        });
        assert_eq!(empty_for(Some(0)).doc.runs_on.name(), None, "no kernel is named for designs");
    }

    /// The gear, Ctrl+, and Home's own links open Preferences over Home, not after leaving it.
    #[test]
    fn preferences_and_shortcuts_open_over_home() {
        let mut h = crate::scenario::Harness::new();
        let rev = h.app.session.revision;
        h.app.home.show(rev);
        h.frames(2);
        assert!(h.app.home.open);
        let gear = crate::scenario::handle_at("titlebar:preferences").unwrap();
        h.call("ui.click", serde_json::json!({"x": gear.x, "y": gear.y}));
        assert!(h.app.prefs_window.shell.open && h.app.home.open);
        let shown = |h: &crate::scenario::Harness| {
            h.ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, egui::Id::unique("sc_prefs"))))
        };
        assert!(shown(&h), "the Preferences window must be drawn on Home");
        h.call("ui.prefs", serde_json::json!({"button": "cancel"}));
        assert!(!shown(&h));

        // Home › Keyboard Shortcuts opens the same window at its page.
        h.app.keymap.open = true;
        h.frames(2);
        assert!(shown(&h) && h.app.prefs_window.shell.section == crate::prefs::PAGE_SHORTCUTS && h.app.home.open);
    }

    fn click_file(h: &mut crate::scenario::Harness, id: &str) {
        h.frames(3);
        h.step(&serde_json::json!({"click": {"handle": id}})).unwrap();
        h.frames(3);
    }

    #[test]
    fn file_view_new_tiles_choose_units_without_changing_preferences_or_other_tabs() {
        for (id, units) in [("home:new_mm", "mm"), ("home:new_inches", "in")] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
            let original = h.app.session.doc.to_json();
            h.app.preferences.default_units = "ft".into();
            h.app.home.show(0);
            click_file(&mut h, id);
            assert!(!h.app.home.open);
            assert_eq!(h.app.session.doc.units, units);
            assert_eq!(h.app.preferences.default_units, "ft");
            assert_eq!(h.app.docs.count(), 2);
            assert!(!h.app.session.is_dirty(), "a new empty design is initially clean");
            crate::documents::switch(&mut h.app, 0);
            assert_eq!(h.app.session.doc.to_json(), original, "the previously open design is untouched");
        }
    }

    #[test]
    fn file_view_open_and_import_cancel_preserve_the_current_design_and_history() {
        for id in ["home:open_tile", "home:import"] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
            let original = h.app.session.doc.to_json();
            let undo = h.app.session.undo.len();
            h.app.home.show(0);
            click_file(&mut h, id);
            assert!(h.app.home.open, "cancel keeps the File view open");
            assert_eq!(h.app.session.doc.to_json(), original);
            assert_eq!(h.app.session.undo.len(), undo);
            assert_eq!(h.app.docs.count(), 1);
        }
    }

    /// Start › Import asks the host's picker for every foreign file it takes, FreeCAD, Rhino and
    /// KiCad among them (#7328).
    #[test]
    fn start_import_offers_every_file_kind_import_takes() {
        let mut h = crate::scenario::Harness::new();
        let asked: std::rc::Rc<std::cell::RefCell<Vec<Vec<String>>>> = Default::default();
        let log = asked.clone();
        h.app.services.pick_open = Some(Box::new(move |filters: &[crate::OpenFilter]| {
            log.borrow_mut().push(filters.first().map(|filter| filter.extensions.clone()).unwrap_or_default());
            Box::pin(std::future::ready(None))
        }));
        h.app.home.show(0);
        click_file(&mut h, "home:import");
        let want: Vec<String> = solidcraft_engine::io::formats::import_extensions(true).iter().map(|e| e.to_string()).collect();
        assert_eq!(asked.borrow().last(), Some(&want));
        for e in ["fcstd", "3dm", "kicad_pcb", "step", "ply"] {
            assert!(want.iter().any(|x| x == e), "{e} missing from {want:?}");
        }
    }

    #[test]
    fn file_view_save_as_and_export_act_only_after_an_explicit_file_action() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        h.app.home.show(0);
        h.frames(3);
        assert!(h.app.session.path.is_none());
        click_file(&mut h, "home:save_as");
        h.settle();
        assert!(!h.app.home.open);
        assert!(h.app.session.path.as_ref().is_some_and(|path| std::path::Path::new(path).is_file()));
        assert!(!h.app.session.is_dirty());
        let original = h.app.session.doc.to_json();
        h.app.home.show(0);
        click_file(&mut h, "home:export");
        assert!(h.app.home.open && h.app.home.section == Section::Export);
        click_file(&mut h, "home:export:json");
        h.settle();
        assert!(!h.app.home.open);
        assert!(h.dir.join(format!("{}.json", h.app.session.doc.name)).is_file());
        assert_eq!(h.app.session.doc.to_json(), original, "export leaves the design unchanged");
        // The GLB tile (#1553) writes a binary glTF file of the bodies.
        h.app.home.show(0);
        click_file(&mut h, "home:export");
        click_file(&mut h, "home:export:glb");
        h.settle();
        let glb = std::fs::read(h.dir.join(format!("{}.glb", h.app.session.doc.name))).unwrap_or_default();
        assert!(glb.starts_with(b"glTF"), "{} bytes", glb.len());
        assert_eq!(h.app.session.doc.to_json(), original, "export leaves the design unchanged");
        // The IGES tile (#29685) writes an IGES file: column 73 of its first line is the Start
        // section's `S`.
        h.app.home.show(0);
        click_file(&mut h, "home:export");
        click_file(&mut h, "home:export:igs");
        h.settle();
        let iges = std::fs::read_to_string(h.dir.join(format!("{}.igs", h.app.session.doc.name))).unwrap_or_default();
        assert_eq!(iges.lines().next().and_then(|line| line.chars().nth(72)), Some('S'), "{iges}");
        assert_eq!(h.app.session.doc.to_json(), original, "export leaves the design unchanged");
    }

    /// #5296: the GLB tile writes an assembly's occurrences as named nodes; with the
    /// `glb_export_hierarchy` preference off it writes the flat file of SolidCraft 0.40.
    #[test]
    fn the_glb_tile_follows_the_hierarchy_preference() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", serde_json::json!({"name":"Bracket"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        h.app.run("component.activate", serde_json::json!({"component":"root"})).unwrap();
        h.app.run("occurrence.copy", serde_json::json!({"component":"Bracket","translate":[0,40,0]})).unwrap();
        let nodes = |h: &mut crate::scenario::Harness| -> Vec<serde_json::Value> {
            h.app.home.show(0);
            click_file(h, "home:export");
            click_file(h, "home:export:glb");
            h.settle();
            let glb = std::fs::read(h.dir.join(format!("{}.glb", h.app.session.doc.name))).unwrap_or_default();
            assert!(glb.starts_with(b"glTF"), "{} bytes", glb.len());
            let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
            let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
            json["nodes"].as_array().unwrap().clone()
        };
        assert!(h.app.preferences.glb_export_hierarchy, "on by default");
        let tree = nodes(&mut h);
        let names: Vec<&str> = tree.iter().filter_map(|n| n["name"].as_str()).collect();
        assert!(names.contains(&"Bracket:1") && names.contains(&"Bracket:2"), "{names:?}");
        h.app.preferences.glb_export_hierarchy = false;
        let flat = nodes(&mut h);
        assert_eq!(flat.len(), 3, "the root and the two placed bodies");
        assert!(flat.iter().all(|n| n.get("matrix").is_none() && n["name"] != "Bracket:1"), "{flat:?}");
    }

    /// #31153: the STEP tile keeps `:1`, `:2` occurrence suffixes by default; with
    /// `step_export_instance_suffix` off it writes clean base occurrence names.
    #[test]
    fn the_step_tile_follows_the_instance_suffix_preference() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", serde_json::json!({"name":"Bracket"})).unwrap();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        h.app.run("component.activate", serde_json::json!({"component":"root"})).unwrap();
        h.app.run("occurrence.copy", serde_json::json!({"component":"Bracket","translate":[0,40,0]})).unwrap();
        let export_step = |h: &mut crate::scenario::Harness| -> String {
            h.app.home.show(0);
            click_file(h, "home:export");
            click_file(h, "home:export:step");
            h.settle();
            std::fs::read_to_string(h.dir.join(format!("{}.step", h.app.session.doc.name))).unwrap()
        };
        assert!(h.app.preferences.step_export_instance_suffix, "on by default");
        let with_suffix = export_step(&mut h);
        assert!(with_suffix.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Bracket:1','Bracket:1',"), "{with_suffix}");
        assert!(with_suffix.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Bracket:2','Bracket:2',"), "{with_suffix}");
        h.app.preferences.step_export_instance_suffix = false;
        let clean = export_step(&mut h);
        assert_eq!(clean.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE('Bracket','Bracket',").count(), 2, "{clean}");
        assert!(!clean.contains("Bracket:1") && !clean.contains("Bracket:2"), "{clean}");
    }

    #[test]
    fn file_view_recovery_reuses_dirty_design_protection_and_keeps_the_entry() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        let original = h.app.session.doc.to_json();
        h.app.recoverable =
            vec![solidcraft_engine::recovery::Entry { id: "file-test".into(), name: "Bracket".into(), path: None, saved_at: 0, features: 3 }];
        h.app.home.show(0);
        h.frames(3);
        assert!(crate::scenario::handle_at("home:recovery:recover").is_some());
        click_file(&mut h, "home:recovery:recover");
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.recoverable.len(), 1);
        click_file(&mut h, "home:recover");
        click_file(&mut h, "home:recovery:0:recover");
        assert_eq!(h.app.session.doc.to_json(), original);
        assert_eq!(h.app.recoverable.len(), 1);
        assert!(h.app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains("save or discard")));
        assert!(crate::scenario::rect_of("dialog:report:home_status").is_some(), "the refusal is visible on File");
    }

    /// Several recovered designs: the banner offers Discard all (asking first) and a close (×)
    /// that hides it for this launch while Recover still lists the designs.
    #[test]
    fn file_view_recovery_banner_discards_all_after_asking_and_closes_without_discarding() {
        let entry =
            |id: &str, name: &str| solidcraft_engine::recovery::Entry { id: id.into(), name: name.into(), path: None, saved_at: 0, features: 3 };
        let mut h = crate::scenario::Harness::new();
        h.app.recoverable = vec![entry("a", "Bracket"), entry("b", "Housing")];
        h.app.home.show(0);
        h.frames(3);
        assert!(crate::scenario::handle_at("home:recovery:discard").is_some(), "several designs: Discard all");
        assert!(crate::scenario::handle_at("home:recovery:close").is_some(), "the banner can be closed");
        click_file(&mut h, "home:recovery:discard");
        assert!(h.app.recovery_discard_all, "Discard all asks first");
        assert!(h.widget("Discard 2 autosaves?").is_some(), "its confirmation opens over File view");
        assert_eq!(h.app.recoverable.len(), 2, "nothing is discarded before the answer");
        h.step(&serde_json::json!({"widget": "Cancel"})).unwrap();
        h.frames(3);
        assert!(!h.app.recovery_discard_all);
        assert_eq!(h.app.recoverable.len(), 2, "Cancel keeps every design");
        // Escape answers the question, and does not close File view behind it.
        click_file(&mut h, "home:recovery:discard");
        assert!(h.app.recovery_discard_all);
        h.step(&serde_json::json!({"key": "Escape"})).unwrap();
        h.frames(3);
        assert!(!h.app.recovery_discard_all, "Escape cancels Discard all");
        assert!(h.app.home.open, "Escape leaves File view open");
        assert_eq!(h.app.recoverable.len(), 2);
        click_file(&mut h, "home:recovery:close");
        assert!(h.app.home.recovery_banner_hidden);
        assert!(crate::scenario::handle_at("home:recovery:recover").is_none(), "the banner is gone");
        assert_eq!(h.app.recoverable.len(), 2, "closing discards nothing");
        click_file(&mut h, "home:recover");
        assert!(crate::scenario::handle_at("home:recovery:0:recover").is_some(), "Recover still lists them");
    }

    #[test]
    fn file_view_escape_returns_to_design_but_does_not_close_file_behind_preferences() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        click_file(&mut h, "home:settings");
        h.step(&serde_json::json!({"key":"Escape"})).unwrap();
        assert!(h.app.home.open);
        h.frames(2);
        click_file(&mut h, "home:about");
        h.step(&serde_json::json!({"key":"Escape"})).unwrap();
        assert!(h.app.home.open, "Escape must close About without closing File behind it");
        h.frames(3);
        h.step(&serde_json::json!({"key":"Escape"})).unwrap();
        assert!(!h.app.home.open);
    }

    /// The entry that opens Preferences (Cmd / Ctrl + `,`) carries the window's own name
    /// (#8318): beside the File menu's "Preferences…" it read "Settings" for the same window.
    #[test]
    fn the_entry_that_opens_preferences_carries_the_windows_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        assert_eq!(solidcraft_ui_text::tr_by_id("home.settings"), solidcraft_ui_text::tr_by_id("ui.preferences"), "one name for the window");
        click_file(&mut h, "home:settings");
        assert!(h.app.prefs_window.shell.open, "the entry opens Preferences");
    }

    #[test]
    fn file_view_narrow_navigation_and_content_stay_inside_the_window() {
        for dark in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.call("ui.resize", serde_json::json!({"width":420,"height":800}));
            h.app.ui.dark = dark;
            h.app.home.show(0);
            h.frames(4);
            let page = crate::scenario::rect_of("home:page").unwrap();
            let tile = crate::scenario::rect_of("home:new_mm").unwrap();
            assert!(page.contains_rect(tile), "{dark}: the new tile escapes the narrow page");
            // The movable Home button shares this label; use the File page's own navigation.
            let navigation = h
                .widgets("Start page")
                .into_iter()
                .find(|[x, y]| page.contains(egui::pos2(*x as f32, *y as f32)))
                .expect("the narrow page's navigation");
            h.step(&serde_json::json!({"click":navigation})).unwrap();
            h.frames(2);
            assert!(crate::scenario::handle_at("home:settings").is_some(), "all File actions remain available through the narrow menu");
        }
    }

    #[test]
    fn file_view_desktop_cards_align_in_rows_and_remain_visible() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width":1400,"height":900}));
        h.app.home.show(0);
        h.frames(5);
        let page = crate::scenario::rect_of("home:page").unwrap();
        // The New tiles (a Unified design's two, then a Linked design's part, assembly and
        // drawing), Open and Import, in reading order: rows of tiles that share their top.
        let tiles =
            ["home:new_mm", "home:new_inches", "home:new_part", "home:new_assembly", "home:new_drawing_file", "home:open_tile", "home:import"];
        let mut previous: Option<egui::Rect> = None;
        for id in tiles {
            let rect = crate::scenario::rect_of(id).unwrap();
            assert!(page.contains_rect(rect), "{id}: card is off screen");
            if let Some(before) = previous {
                let same_row = (rect.top() - before.top()).abs() < 0.5;
                assert!(if same_row { rect.left() > before.right() } else { rect.top() >= before.bottom() }, "{id}: action tiles must read in rows");
            }
            previous = Some(rect);
        }
        let first = crate::scenario::rect_of("home:sample:0").unwrap();
        for i in 0..6 {
            let rect = crate::scenario::rect_of(&format!("home:sample:{i}")).unwrap();
            assert!((rect.top() - first.top()).abs() < 0.5, "sample {i}: thumbnails must share a row");
            assert!(page.contains_rect(rect), "sample {i}: card is off screen");
        }
    }

    #[test]
    fn file_view_save_as_shortcut_uses_the_picker_without_overwriting_the_source() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        let source = h.dir.join("source.solidcraft");
        h.app.run("file.save_as", serde_json::json!({"path":source})).unwrap();
        let bytes = std::fs::read(&source).unwrap();
        h.app.session.doc = std::sync::Arc::new({
            let mut doc = (*h.app.session.doc).clone();
            doc.name = "Copy".into();
            doc
        });
        h.app.home.show(0);
        h.frames(3);
        h.step(&serde_json::json!({"key":"S","cmd":true,"shift":true})).unwrap();
        h.frames(3);
        h.settle();
        assert!(!h.app.home.open);
        assert_eq!(h.app.session.path.as_deref(), h.dir.join("Copy.sc").to_str());
        assert_eq!(std::fs::read(source).unwrap(), bytes);
    }

    #[test]
    fn document_plus_opens_file_before_creating_a_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", serde_json::json!({"length":10,"width":12,"height":14})).unwrap();
        let original = h.app.session.doc.to_json();
        click_file(&mut h, "tab:new");
        assert!(h.app.home.open);
        assert_eq!(h.app.docs.count(), 1);
        assert_eq!(h.app.session.doc.to_json(), original);
        click_file(&mut h, "home:new_inches");
        assert_eq!(h.app.docs.count(), 2);
        assert_eq!(h.app.session.doc.units, "in");
    }

    /// A recent design that is gone says so with its file name as it is in German: a name that
    /// reads like an engine sentence is not translated.
    #[test]
    fn german_recent_design_gone_status_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        let mut app = crate::SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "de".into();
        let path = std::env::temp_dir().join(format!("{sentence}-gone-{}.sc", std::process::id())).to_string_lossy().into_owned();
        super::open_recent(&mut app, &path);
        let status = app.status.clone().map(|s| s.0).unwrap_or_default();
        assert_eq!(status, format!("{} ist nicht mehr vorhanden", crate::display_user_path(&path)));
        assert!(!status.contains(&stitch), "{status}");
    }
}

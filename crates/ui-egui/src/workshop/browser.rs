//! The Workshop window (Plugins › Browse the Workshop…): what the Workshop's signed index lists,
//! with search, a kind filter and the tier badges, read in the background.
//!
//! The list comes from the same checked index as a Workshop link (`index`): fetched from
//! workshop.solidcraft.io and used only once its Ed25519 signature verifies with a key built in,
//! its sequence hasn't gone back and it hasn't expired. A failed read keeps the last good list and
//! says why. Choosing an item hands it to the link's question (`super::show`), so it opens or
//! installs only after the same ask; nothing downloads from the list itself.
//!
//! The session reads the same list through `workshop.list` and starts a read with
//! `workshop.refresh` ([`Host`]).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use solidcraft_engine::workshop::{self as catalog, Catalog, Filter, WorkshopHost};
use solidcraft_ui_text::format;

use super::HttpGet;
use super::index::{self, Refusal};
use super::link::{Kind, Link, Target};
use crate::{SolveApp, ui_kit};

/// The most items read from one index: more is not a list anyone scrolls.
pub(crate) const MAX_ITEMS: usize = 5000;
/// The most rows the window draws at once; the search narrows the rest.
const MAX_ROWS: usize = 200;
/// How old the list may be, in seconds, when an item is chosen from it: a revocation published
/// since then wouldn't show in it, so an older list is read again first.
const STALE_SECS: u64 = 300;
/// The longest name, summary, author and warning kept from the index, in characters: a hostile
/// index can't make the window lay out a megabyte of text.
const MAX_NAME: usize = 200;
const MAX_SUMMARY: usize = 2000;
const MAX_AUTHOR: usize = 200;
const MAX_WARNING: usize = 500;

/// The window's state, and the list the worker fills.
pub(crate) struct Browser {
    pub(crate) open: bool,
    artwork: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    pub(crate) query: String,
    /// 0: every kind; then plugins, models, parts libraries ([`catalog::Kind::ALL`]).
    pub(crate) shared: Arc<Mutex<Shared>>,
}

impl Default for Browser {
    fn default() -> Self {
        Browser { artwork: Default::default(), open: false, query: String::new(), shared: Arc::new(Mutex::new(Shared::default())) }
    }
}

/// The checked list, shared with the worker that reads it and with the session.
#[derive(Default)]
pub(crate) struct Shared {
    pub(crate) catalog: Catalog,
    pictures: std::collections::HashMap<String, Option<egui::ColorImage>>,
    picture_loading: bool,
    /// The index the list came from, for resolving the chosen item.
    pub(crate) index: Option<Arc<index::Index>>,
    loading: bool,
    /// When the list was last read, in Unix seconds.
    pub(crate) fetched_at: Option<i64>,
    /// Each item's lowercase search text, in the list's order ([`Filter::haystack`]).
    haystacks: Vec<String>,
    /// The last filtering, kept until the query, the kind or the list changes.
    kept: Option<Kept>,
    /// The window's context, to repaint it when a read finishes.
    ctx: Option<egui::Context>,
}

/// A filtering's answer and what it was for.
struct Kept {
    query: String,
    kind: usize,
    sequence: u64,
    len: usize,
    rows: Arc<Vec<usize>>,
}

impl Shared {
    /// The positions in the list that `query` and `kind` (0 is every kind) keep, in order. Worked
    /// out once per change of query, kind or list, not per frame.
    pub(crate) fn kept(&mut self, query: &str, kind: usize) -> Arc<Vec<usize>> {
        let (sequence, len) = (self.catalog.sequence, self.catalog.items.len());
        if let Some(k) = &self.kept
            && k.query == query
            && k.kind == kind
            && k.sequence == sequence
            && k.len == len
        {
            return k.rows.clone();
        }
        if self.haystacks.len() != len {
            self.haystacks = self.catalog.items.iter().map(Filter::haystack).collect();
        }
        let kind_filter = kind.checked_sub(1).and_then(|k| catalog::Kind::ALL.get(k).copied());
        let lowered = query.to_lowercase();
        let words: Vec<&str> = lowered.split_whitespace().take(32).collect();
        let rows: Arc<Vec<usize>> = Arc::new(
            self.catalog
                .items
                .iter()
                .zip(&self.haystacks)
                .enumerate()
                .filter(|(_, (item, haystack))| kind_filter.is_none_or(|k| k == item.kind) && words.iter().all(|w| haystack.contains(w)))
                .map(|(at, _)| at)
                .collect(),
        );
        self.kept = Some(Kept { query: query.to_string(), kind, sequence, len, rows: rows.clone() });
        rows
    }
}

pub(crate) fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The session's way to the list: `workshop.list` reads it, `workshop.refresh` starts a read.
struct Host {
    shared: Arc<Mutex<Shared>>,
    get: HttpGet,
    download: crate::update::install::HttpDownload,
}

impl WorkshopHost for Host {
    fn install_library(&self, id: &str) -> Result<String, String> {
        let link = Link { kind: Kind::Part, target: Target::Id(id.to_string()), version: None };
        let floor = lock(&self.shared).catalog.sequence;
        let result = (|| {
            let item = super::lookup(
                index::KEYS,
                &|url| (self.get)(url),
                &link,
                super::sequence_file().as_deref(),
                floor,
                super::unix_now(),
                &app_version(),
            )?;
            let root = super::library::root().ok_or_else(|| Refusal::Download("no data folder".into()))?;
            let dir = super::download_dir()?;
            let result = super::fetch(&self.download, &item, &dir).and_then(|(path, file)| {
                let result = super::library::install_file(file, &root, &item.id, &item.version.to_string());
                let _ = std::fs::remove_file(path);
                result
            });
            let _ = std::fs::remove_dir(dir);
            result.map(|path| path.to_string_lossy().into_owned())
        })();
        result.map_err(|error| super::refusal_text(&error))
    }
    fn snapshot(&self) -> Catalog {
        lock(&self.shared).catalog.clone()
    }

    fn refresh(&self) -> Result<(), String> {
        start(&self.shared, self.get.clone())
    }
}

/// Give the session the Workshop, where this build has one (call after the services are set).
pub fn install(app: &mut SolveApp) {
    if !offered(app) {
        app.session.workshop = None;
        return;
    }
    let Some(get) = app.services.workshop_get.clone() else { return };
    let Some(download) = app.services.http_download.clone() else { return };
    app.session.workshop = Some(Arc::new(Host { shared: app.workshop.browser.shared.clone(), get, download }));
}

/// Whether the Plugins menu offers the window.
pub(crate) fn offered(app: &SolveApp) -> bool {
    super::available(app) && crate::policy::check_updates(app)
}

/// Plugins › Browse the Workshop…: open the window, reading the list if it hasn't been read.
pub(crate) fn open(app: &mut SolveApp) {
    if !offered(app) {
        return;
    }
    app.workshop.browser.open = true;
    let unread = lock(&app.workshop.browser.shared).catalog.state == catalog::State::Empty;
    if unread {
        refresh(app);
    }
}

/// Read the list again in the background.
pub(crate) fn refresh(app: &mut SolveApp) {
    if !offered(app) {
        return;
    }
    let Some(get) = app.services.workshop_get.clone() else { return };
    if let Err(error) = start(&app.workshop.browser.shared, get) {
        app.set_status(format("workshop.unreachable", &[("error", &error)]), true);
    }
}

/// Start a read on a worker unless one is running.
fn start(shared: &Arc<Mutex<Shared>>, get: HttpGet) -> Result<(), String> {
    // The sequence the list in memory has: the read may not go below it, with or without the
    // file that remembers the highest one seen.
    let floor;
    {
        let mut s = lock(shared);
        if s.loading {
            return Ok(());
        }
        s.loading = true;
        s.catalog.state = catalog::State::Loading;
        // An old failure isn't this read's.
        s.catalog.error = None;
        floor = s.catalog.sequence;
    }
    let worker = Settling { shared: shared.clone(), done: false };
    let seen = super::sequence_file();
    let spawned = std::thread::Builder::new().name("workshop-index".into()).spawn(move || {
        let outcome = read(index::KEYS, &|url: &str| get(url), seen.as_deref(), floor, super::unix_now(), &app_version());
        worker.finish(outcome);
    });
    match spawned {
        Ok(_) => Ok(()),
        Err(error) => {
            settle(&mut lock(shared), Err(Refusal::Unreachable(error.to_string())));
            Err(error.to_string())
        }
    }
}

/// Settles the read its worker runs. A worker that ends without an outcome (a panic in the fetch
/// or the check) settles it as failed when this drops, so the window never waits on it forever.
struct Settling {
    shared: Arc<Mutex<Shared>>,
    done: bool,
}

impl Settling {
    fn finish(mut self, outcome: Result<(index::Index, Vec<catalog::Item>), Refusal>) {
        self.done = true;
        self.settle(outcome);
    }

    fn settle(&self, outcome: Result<(index::Index, Vec<catalog::Item>), Refusal>) {
        let mut s = lock(&self.shared);
        settle(&mut s, outcome);
        if let Some(ctx) = &s.ctx {
            ctx.request_repaint();
        }
    }
}

impl Drop for Settling {
    fn drop(&mut self) {
        if !self.done {
            self.settle(Err(Refusal::Unreachable("the read stopped unexpectedly".into())));
        }
    }
}

fn app_version() -> semver::Version {
    crate::update::parse_version(crate::help::VERSION).unwrap_or_else(|| semver::Version::new(0, 0, 0))
}

/// Fetch and check the index, then list it.
pub(crate) fn read(
    keys: &[(&str, &str)],
    get: &dyn Fn(&str) -> Result<super::Signed, String>,
    seen: Option<&std::path::Path>,
    floor: u64,
    now: i64,
    app_version: &semver::Version,
) -> Result<(index::Index, Vec<catalog::Item>), Refusal> {
    let index = super::fetch_index(keys, get, seen, floor, now)?;
    let items = items(&index, app_version);
    Ok((index, items))
}

/// Take a finished read: a good one replaces the list, a failed one keeps the last good list and
/// says why.
pub(crate) fn settle(s: &mut Shared, outcome: Result<(index::Index, Vec<catalog::Item>), Refusal>) {
    s.loading = false;
    match outcome {
        Ok((index, items)) => {
            s.catalog = Catalog {
                state: catalog::State::Ready,
                error: None,
                sequence: index.sequence,
                issued_at: index.issued_at.clone(),
                expires_at: index.expires_at.clone(),
                items,
            };
            s.index = Some(Arc::new(index));
            s.fetched_at = Some(super::unix_now());
            s.haystacks = s.catalog.items.iter().map(Filter::haystack).collect();
            s.kept = None;
        }
        Err(refusal) => {
            s.catalog.state = catalog::State::Failed;
            s.catalog.error = Some(super::refusal_text(&refusal));
        }
    }
}

fn link_kind(kind: catalog::Kind) -> Kind {
    match kind {
        catalog::Kind::Model => Kind::Model,
        catalog::Kind::Plugin => Kind::Plugin,
        catalog::Kind::Part => Kind::Part,
    }
}

fn catalog_tier(tier: index::Tier) -> catalog::Tier {
    match tier {
        index::Tier::Official => catalog::Tier::Official,
        index::Tier::Community => catalog::Tier::Community,
        index::Tier::Unverified => catalog::Tier::Unverified,
    }
}

/// The item's page on the Workshop, `https://workshop.solidcraft.io/<kind>/<owner>/<slug>`, when
/// its address is one the site writes.
fn page_url(kind: catalog::Kind, owner: &str, slug: &str) -> String {
    if super::link::segment(owner) && super::link::segment(slug) {
        std::format!("https://{}/{}/{owner}/{slug}", index::HOST, kind.id())
    } else {
        String::new()
    }
}

/// `text` cut to at most `max` characters (never inside one).
fn cap(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// What the index lists that this SolidCraft could open or install, in the index's order: the
/// newest version that runs here (the one a link without a version gets), or, when every
/// version needs a newer SolidCraft, no version and the one it needs. Delisted items, items
/// whose every version is blocked, unknown kinds and entries a link would refuse are left out.
pub(crate) fn items(index: &index::Index, app_version: &semver::Version) -> Vec<catalog::Item> {
    let mut out = Vec::new();
    for item in index.items.iter().take(MAX_ITEMS) {
        let kind = match item.kind.as_str() {
            "model" => continue,
            "plugin" => continue,
            "library" => catalog::Kind::Part,
            _ => continue,
        };
        let link = Link { kind: link_kind(kind), target: Target::Id(item.id.clone()), version: None };
        let mut listed = catalog::Item {
            artwork: item.artwork.clone(),
            id: item.id.clone(),
            kind,
            owner: item.owner.clone(),
            slug: item.slug.clone(),
            name: cap(&item.name, MAX_NAME),
            summary: cap(&item.summary, MAX_SUMMARY),
            tier: catalog_tier(index::Tier::from_index(&item.tier)),
            author: cap(&index::author_of(item), MAX_AUTHOR),
            licence: item.licence.clone(),
            version: None,
            needs_app: None,
            permissions: Vec::new(),
            size: 0,
            warning: None,
            page_url: page_url(kind, &item.owner, &item.slug),
        };
        match index::resolve(index, &link, app_version) {
            Ok(resolved) => {
                listed.version = Some(resolved.version.to_string());
                listed.permissions = resolved.permissions;
                listed.size = resolved.file.size;
                listed.warning = resolved.warning.map(|w| cap(&w, MAX_WARNING));
            }
            Err(Refusal::NeedsNewerApp(version)) => listed.needs_app = Some(version),
            Err(_) => continue,
        }
        out.push(listed);
    }
    out
}

/// Open or install the listed item `id`: resolve it again in the index it came from (still
/// fresh) and ask, as a link does.
pub(crate) fn choose(app: &mut SolveApp, kind: catalog::Kind, id: &str) {
    choose_after(app, kind, id, super::stored_sequence(super::sequence_file().as_deref()));
}

/// [`choose`] with the highest sequence a lookup has stored (`stored`): a list below it is one a
/// newer index may have delisted or revoked from, so it is read again instead.
pub(crate) fn choose_after(app: &mut SolveApp, kind: catalog::Kind, id: &str, stored: Option<u64>) {
    if !offered(app) || kind != catalog::Kind::Part {
        return;
    }
    if app.workshop.job.is_some() || app.workshop.ask.is_some() {
        app.set_status(tr!("workshop.busy").to_string(), true);
        return;
    }
    let (index, fetched_at) = {
        let s = lock(&app.workshop.browser.shared);
        (s.index.clone(), s.fetched_at)
    };
    let Some(index) = index else {
        super::refuse(app, &Refusal::NotListed(id.to_string()));
        return;
    };
    // A list read a while ago can't show what was blocked since: read it again, ask after.
    if fetched_at.is_none_or(|at| super::unix_now().abs_diff(at) > STALE_SECS) || stored.is_some_and(|s| index.sequence < s) {
        app.set_status(tr!("workshop.stale").to_string(), false);
        refresh(app);
        return;
    }
    let link = Link { kind: link_kind(kind), target: Target::Id(id.to_string()), version: None };
    match index::check_fresh(&index, None, super::unix_now()).and_then(|()| index::resolve(&index, &link, &app_version())) {
        Ok(item) => app.workshop.ask = Some(item),
        Err(refusal) => super::refuse(app, &refusal),
    }
}

/// Parts-only browsing within the existing library panel.
pub(crate) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
    if !offered(app) {
        app.workshop.browser.open = false;
        return false;
    }
    install(app);
    // One two-way switch between the folders on this computer and the Workshop's libraries; the
    // current view is the highlighted segment.
    let mut view = usize::from(app.workshop.browser.open);
    let options = [tr!("parts_library.local"), tr!("parts_library.find")];
    let targets = ["library:local", "library:find"];
    if ui_kit::segmented(ui, &mut view, &options, ui_kit::Segments { targets: &targets, ..Default::default() }) {
        if view == 1 {
            open(app);
        } else {
            app.workshop.browser.open = false;
        }
    }
    if !app.workshop.browser.open {
        return false;
    }
    ui_kit::search_field(ui, ui.scope_id().with("library_index_search"), &mut app.workshop.browser.query, tr!("parts_library.search"));
    if ui_kit::button(ui, tr!("parts_library.refresh_index"), ui_kit::Button::Normal).clicked() {
        refresh(app);
    }
    let shared = app.workshop.browser.shared.clone();
    let mut s = lock(&shared);
    for (hash, picture) in s.pictures.iter_mut() {
        if let Some(picture) = picture.take() {
            app.workshop.browser.artwork.insert(hash.clone(), Some(ui.ctx().load_texture(hash, picture, egui::TextureOptions::LINEAR)));
        }
    }
    s.ctx = Some(ui.ctx().clone());
    let kept = s.kept(&app.workshop.browser.query, 3);
    if let Some(error) = &s.catalog.error {
        ui_kit::status_line(ui, error, ui_kit::StatusTone::Error);
    }
    let mut chosen = None;
    let mut visible_artwork = Vec::new();
    let top = ui.cursor().top();
    let scroll = egui::ScrollArea::vertical().show(ui, |ui| {
        for item in kept.iter().filter_map(|at| s.catalog.items.get(*at)).take(MAX_ROWS) {
            let card_top = ui.cursor().top();
            if let Some(texture) =
                item.artwork.as_ref().and_then(|a| app.workshop.browser.artwork.get(&a.sha256.to_ascii_lowercase())).and_then(Option::as_ref)
            {
                // The image keeps its own aspect ratio; it is capped at the card's width and at a
                // thumbnail height, so the name and Install button stay in view in a short panel.
                ui.add(egui::Image::new(texture).max_width(ui.available_width()).max_height(ARTWORK_MAX_HEIGHT));
            }
            ui_kit::text(ui, &item.name, ui_kit::Text::Heading("library_name"));
            ui_kit::text(
                ui,
                &std::format!("{} · {}", item.author, item.version.as_deref().unwrap_or_default()),
                ui_kit::Text::Hint("library_publisher"),
            );
            ui_kit::text(ui, &item.summary, ui_kit::Text::Note("library_summary"));
            let button = ui_kit::button(ui, tr!("parts_library.install"), ui_kit::Button::Enabled(item.version.is_some()));
            crate::scenario::publish_handle(&std::format!("library:install:{}", item.id), button.rect.center());
            if button.clicked() {
                chosen = Some(item.id.clone());
            }
            ui.separator();
            let card = egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), card_top), egui::pos2(ui.max_rect().right(), ui.cursor().top()));
            if ui.clip_rect().intersects(card)
                && let Some(art) = &item.artwork
            {
                visible_artwork.push(art.clone());
            }
        }
    });
    crate::panel_runtime::report_content_extent(ui, top, scroll.content_size.y, false);
    drop(s);
    request_artwork(app, ui.ctx(), &visible_artwork);
    if let Some(id) = chosen {
        choose(app, catalog::Kind::Part, &id);
    }
    true
}

/// Tallest a library card's picture is drawn, in points (2:1 art is then 160 wide).
const ARTWORK_MAX_HEIGHT: f32 = 80.0;

/// Explicit screenshot fixture: no network, and no installable archive.
pub(crate) fn fixture(app: &mut SolveApp) -> Result<(), String> {
    app.services.workshop_get = Some(Arc::new(|_| Err("screenshot fixture has no network".into())));
    let (art, bytes) = fixture_artwork()?;
    let fixture_url = art.url.clone();
    app.services.http_download = Some(Arc::new(move |url, path, _| {
        if url != fixture_url {
            return Err(crate::update::FetchError::Failed("screenshot fixture".into()));
        }
        std::fs::write(path, &bytes).map_err(|e| crate::update::FetchError::Failed(e.to_string()))
    }));
    let index: index::Index = serde_json::from_str(r#"{"format":"solidcraft-workshop-index/1","issuer":"https://workshop.solidcraft.io","key_id":"fixture","sequence":1,"expires_at":"2099-01-01T00:00:00Z","items":[{"id":"fasteners","kind":"library","owner":"tangency-labs","name":"Fasteners","summary":"Metric nuts and bolts","versions":[{"version":"1.0.0","files":[{"name":"fasteners.zip","role":"library","size":100,"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","url":"https://workshop.solidcraft.io/fasteners.zip"}]}]}]}"#).map_err(|e| e.to_string())?;
    let mut index = index;
    if let Some(first) = index.items.first_mut() {
        first.artwork = Some(art);
    }
    if let Some(first) = index.items.first().cloned() {
        let mut second = first;
        second.id = "brackets".into();
        second.name = "Brackets".into();
        second.summary = "Mounting brackets".into();
        second.artwork = None;
        index.items.push(second);
    }
    let items = items(&index, &app_version());
    settle(&mut lock(&app.workshop.browser.shared), Ok((index, items)));
    lock(&app.workshop.browser.shared).index = None;
    app.workshop.browser.open = true;
    Ok(())
}

/// `ui.library` `index_fixture: {"items": [...]}`: shows these items, in the signed index's item shape,
/// in place of the fetched index, without an installable index. The real downloader stays, so a library's picture is fetched and
/// verified as usual. This lets a screenshot show a real library before the signed index lists it.
pub(crate) fn fixture_items(app: &mut SolveApp, items: &serde_json::Value) -> Result<(), String> {
    if !items.is_array() {
        return Err("`index_fixture.items` must be a list of index items".into());
    }
    app.services.workshop_get = Some(Arc::new(|_| Err("index fixture: no index fetch".into())));
    let index: index::Index = serde_json::from_value(serde_json::json!({
        "format": "solidcraft-workshop-index/1",
        "issuer": "https://workshop.solidcraft.io",
        "key_id": "fixture",
        "sequence": 1,
        "expires_at": "2099-01-01T00:00:00Z",
        "items": items,
    }))
    .map_err(|e| e.to_string())?;
    let items = self::items(&index, &app_version());
    settle(&mut lock(&app.workshop.browser.shared), Ok((index, items)));
    lock(&app.workshop.browser.shared).index = None;
    app.workshop.browser.open = true;
    Ok(())
}

fn artwork_url(url: &str) -> bool {
    let Some(path) = url.strip_prefix("https://github.com/") else { return false };
    let parts: Vec<_> = path.split('/').collect();
    parts.len() == 6
        && parts.get(2) == Some(&"releases")
        && parts.get(3) == Some(&"download")
        && parts.iter().all(|s| !s.is_empty() && *s != "." && *s != ".." && !s.contains(['?', '#', '%', '\\']))
}

pub(crate) fn decode_artwork(a: &catalog::Artwork, bytes: &[u8]) -> Option<egui::ColorImage> {
    use sha2::{Digest, Sha256};
    if !a.valid() || !artwork_url(&a.url) || bytes.len() as u64 != a.size {
        return None;
    }
    let hash = std::format!("{:x}", Sha256::digest(bytes));
    if !hash.eq_ignore_ascii_case(&a.sha256) {
        return None;
    }
    // Read dimensions before allocating pixels, even for a correctly hashed hostile PNG.
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    use image::ImageDecoder;
    if decoder.dimensions() != (a.width, a.height) {
        return None;
    }
    let rgba = image::DynamicImage::from_decoder(decoder).ok()?.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([a.width as usize, a.height as usize], rgba.as_raw()))
}

pub(crate) fn fetch_artwork(download: &crate::update::install::HttpDownload, a: &catalog::Artwork) -> Option<egui::ColorImage> {
    if !a.valid() || !artwork_url(&a.url) {
        return None;
    }
    let dir = super::download_dir().ok()?;
    let path = dir.join("artwork.png");
    let result = (|| {
        download(&a.url, &path, &|done, _| done <= a.size).ok()?;
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(&path).ok()?.take(262145).read_to_end(&mut bytes).ok()?;
        decode_artwork(a, &bytes)
    })();
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(dir);
    result
}

const ARTWORK_CACHE_LIMIT: usize = 16;

pub(crate) fn artwork_wanted(visible: &[catalog::Artwork]) -> std::collections::HashSet<String> {
    visible.iter().take(ARTWORK_CACHE_LIMIT).map(|a| a.sha256.to_ascii_lowercase()).collect()
}

fn request_artwork(app: &mut SolveApp, ctx: &egui::Context, visible: &[catalog::Artwork]) {
    if !offered(app) {
        return;
    }
    let Some(download) = app.services.http_download.clone() else { return };
    let shared = app.workshop.browser.shared.clone();
    let mut s = lock(&shared);
    let wanted = artwork_wanted(visible);
    s.pictures.retain(|hash, _| wanted.contains(hash));
    app.workshop.browser.artwork.retain(|hash, _| wanted.contains(hash));
    if s.picture_loading {
        return;
    }
    let next = visible.iter().take(ARTWORK_CACHE_LIMIT).find(|a| !s.pictures.contains_key(&a.sha256.to_ascii_lowercase())).cloned();
    let Some(a) = next else { return };
    s.picture_loading = true;
    s.pictures.insert(a.sha256.to_ascii_lowercase(), None);
    drop(s);
    let ctx = ctx.clone();
    let worker_shared = shared.clone();
    if std::thread::Builder::new()
        .name("library-artwork".into())
        .spawn(move || {
            let picture = fetch_artwork(&download, &a);
            let mut s = lock(&worker_shared);
            if let Some(slot) = s.pictures.get_mut(&a.sha256.to_ascii_lowercase()) {
                *slot = picture;
            }
            s.picture_loading = false;
            ctx.request_repaint();
        })
        .is_err()
    {
        lock(&shared).picture_loading = false;
    }
}

/// Original generated pixels for the injected screenshot host and verification tests.
pub(crate) fn fixture_artwork() -> Result<(catalog::Artwork, Vec<u8>), String> {
    use image::ImageEncoder;
    use sha2::{Digest, Sha256};
    let mut bytes = Vec::new();
    let pixels: Vec<u8> = (0..128 * 64)
        .flat_map(|i| {
            let shade = if (i % 128 / 16 + i / 128 / 16) % 2 == 0 { 96 } else { 160 };
            [shade, shade, shade, 255]
        })
        .collect();
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(&pixels, 128, 64, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
    Ok((
        catalog::Artwork {
            url: "https://github.com/solidcraft/fixture/releases/download/v1/art.png".into(),
            sha256: std::format!("{:x}", Sha256::digest(&bytes)),
            size: bytes.len() as u64,
            width: 128,
            height: 64,
        },
        bytes,
    ))
}

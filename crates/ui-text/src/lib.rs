//! Translated interface text: message catalogs, lookup by stable id, label resolution, `{name}`
//! substitution, the language choice and the per-thread language. Front-end neutral: it holds no
//! app types and draws nothing.
//!
//! The host installs its catalogs once at startup with [`install`], before the first message is
//! read. Every lookup searches the installed list; English is the installed catalog with the id
//! `en` and is the fallback for a message a translation lacks. With nothing installed (or no `en`
//! catalog among them) every id reads as itself, the language is `en` and no other language is
//! supported.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

pub mod bidi;
#[cfg(not(target_arch = "wasm32"))]
pub mod catalog_build;
pub mod numbered;

pub use numbered::{Filled, Msg};

/// A catalog's messages: stable id → text.
pub type Messages = BTreeMap<String, String>;

/// The id of the fallback catalog.
const ENGLISH_ID: &str = "en";

/// The English shared catalogue as JSON (`locales/en.json`): the messages the shared crates own.
/// A shared crate's tests read it to check that the ids the crate names are in it.
pub const SHARED_ENGLISH: &str = include_str!("../locales/en.json");

include!(concat!(env!("OUT_DIR"), "/shared_locales.rs"));

/// Inflate a zlib-compressed byte stream embedded at build time.
pub fn inflate_zlib_bytes(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}

/// Inflate a zlib-compressed UTF-8 text bundle embedded at build time.
pub fn inflate_zlib_str(bytes: &[u8]) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut text = String::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_string(&mut text)?;
    Ok(text)
}

fn inflated_shared_locales() -> &'static str {
    static INFLATED: OnceLock<String> = OnceLock::new();
    INFLATED.get_or_init(|| inflate_zlib_str(SHARED_PACKED_DATA).unwrap_or_default()).as_str()
}

/// The shared catalogue for `language` as JSON, or `None` when the shared crates have no messages
/// in that language.
pub fn shared_catalogue(language: &str) -> Option<&'static str> {
    if language == ENGLISH_ID {
        return Some(SHARED_ENGLISH);
    }
    let &(_, start, end) = SHARED_PACKED_INDEX.iter().find(|(id, _, _)| *id == language)?;
    inflated_shared_locales().get(start..end)
}

/// The shared messages for `language` merged into `messages`, which keeps its own text for an id
/// it already has. Returns the ids both had: a host's catalogue and the shared one should hold
/// each id once, so a host's test can check the list is empty. An invalid shared catalogue (which
/// this crate's tests rule out) adds nothing.
pub fn merge_shared(language: &str, messages: &mut Messages) -> Vec<String> {
    let shared: Messages = shared_catalogue(language).and_then(|json| serde_json::from_str(json).ok()).unwrap_or_default();
    let mut both = Vec::new();
    for (id, text) in shared {
        match messages.entry(id) {
            std::collections::btree_map::Entry::Occupied(kept) => both.push(kept.key().clone()),
            std::collections::btree_map::Entry::Vacant(free) => {
                free.insert(text);
            }
        }
    }
    both
}

/// Monotonic counter bumped whenever an on-demand catalog finishes loading, so caches keyed on
/// [`language`] rebuild once the fetched translations arrive.
static CATALOG_REVISION: AtomicU64 = AtomicU64::new(0);

/// Monotonic counter bumped whenever the user explicitly selects a language (even the one already
/// active), so an on-demand web host retries a previously failed catalog fetch immediately.
static LANGUAGE_CHOICE_REVISION: AtomicU64 = AtomicU64::new(0);

/// Shared empty map returned by an unloaded on-demand catalog without locking its [`OnceLock`].
static EMPTY_MESSAGES: OnceLock<Messages> = OnceLock::new();

/// Notify that the user explicitly chose a language (including re-selecting the active one).
pub fn notify_language_selected() {
    LANGUAGE_CHOICE_REVISION.fetch_add(1, Ordering::Relaxed);
}

/// Revision incremented whenever [`notify_language_selected`] is called.
pub fn language_choice_revision() -> u64 {
    LANGUAGE_CHOICE_REVISION.load(Ordering::Relaxed)
}

/// Revision incremented whenever an on-demand catalog is populated at run time.
pub fn catalog_revision() -> u64 {
    CATALOG_REVISION.load(Ordering::Relaxed)
}

/// One language's messages, parsed from JSON (`{"id": "text", …}`) the first time they are read.
pub struct Catalog {
    pub id: &'static str,
    pub name: &'static str,
    /// The catalog as JSON. May be empty for one with a table ([`Catalog::numbered`]) or a
    /// deflated JSON source ([`Catalog::numbered_packed`]).
    pub source: &'static str,
    /// The catalog's JSON deflated (zlib), or empty when uncompressed or omitted.
    packed_source: &'static [u8],
    /// The catalog's table of numbered texts ([`numbered`]) deflated (zlib), or empty when the
    /// host has none.
    packed_table: &'static [u8],
    /// Loaded lazily at run time (e.g. fetched over HTTP on `wasm32`) rather than embedded.
    on_demand: bool,
    /// Whether an on-demand catalog also needs a reading-order table (RTL catalogs).
    needs_reading_table: bool,
    /// [`Self::packed_table`] inflated, the first time it is read.
    table: OnceLock<Vec<u8>>,
    /// A second table, deflated, with the texts in reading order ([`Catalog::with_reading`]), or
    /// empty when [`Self::packed_table`] already holds them so.
    packed_reading: &'static [u8],
    /// [`Self::packed_reading`] inflated, the first time it is read.
    reading_table: OnceLock<Vec<u8>>,
    messages: OnceLock<Messages>,
    /// The messages in display order, for a catalog with right-to-left text (see [`bidi`]).
    shown: OnceLock<Option<Messages>>,
    /// English text → the ids with that text, for resolving a source label (see [`Locale::label`]).
    label_ids: OnceLock<BTreeMap<&'static str, Vec<&'static str>>>,
    /// The ids, sorted: a message's place among them is its number in a table ([`numbered`]).
    ids: OnceLock<Vec<&'static str>>,
    /// The message texts aligned with [`Self::ids`], for O(1) lookup by [`Msg`] when a catalog
    /// omits its embedded binary table (e.g. English on `wasm32`, where `en.json.z` is already
    /// embedded).
    id_values: OnceLock<Vec<&'static str>>,
    /// The [`numbered::fingerprint`] of [`Self::ids`].
    ids_fingerprint: OnceLock<u32>,
}

impl Catalog {
    pub const fn new(id: &'static str, name: &'static str, source: &'static str) -> Self {
        Self {
            id,
            name,
            source,
            packed_source: &[],
            packed_table: &[],
            on_demand: false,
            needs_reading_table: false,
            table: OnceLock::new(),
            packed_reading: &[],
            reading_table: OnceLock::new(),
            messages: OnceLock::new(),
            shown: OnceLock::new(),
            label_ids: OnceLock::new(),
            ids: OnceLock::new(),
            id_values: OnceLock::new(),
            ids_fingerprint: OnceLock::new(),
        }
    }

    /// [`Catalog::new`] with the catalog's table of numbered texts ([`numbered::encode`], made by
    /// a build script of the same messages), deflated (zlib). A catalog with a table is read from
    /// it, by id as by number, so only the English one needs its JSON too (for the ids, and for
    /// the labels that are found by their English text): the others may give an empty `source`.
    /// The table is inflated when the catalog is first read, so a program that embeds many
    /// languages carries each at a fraction of its size and unpacks only the ones it shows.
    pub const fn numbered(id: &'static str, name: &'static str, source: &'static str, packed_table: &'static [u8]) -> Self {
        Self::numbered_packed(id, name, source, &[], packed_table)
    }

    /// [`Catalog::numbered`] with the catalog's JSON source also deflated (zlib), inflated lazily
    /// on first read when `source` is empty.
    pub const fn numbered_packed(
        id: &'static str,
        name: &'static str,
        source: &'static str,
        packed_source: &'static [u8],
        packed_table: &'static [u8],
    ) -> Self {
        Self {
            id,
            name,
            source,
            packed_source,
            packed_table,
            on_demand: false,
            needs_reading_table: false,
            table: OnceLock::new(),
            packed_reading: &[],
            reading_table: OnceLock::new(),
            messages: OnceLock::new(),
            shown: OnceLock::new(),
            label_ids: OnceLock::new(),
            ids: OnceLock::new(),
            id_values: OnceLock::new(),
            ids_fingerprint: OnceLock::new(),
        }
    }

    /// A catalog whose numbered table is fetched at run time and populated via
    /// [`Self::load_packed_table`]. Until loaded, lookups fall back to English.
    pub const fn on_demand(id: &'static str, name: &'static str) -> Self {
        Self {
            id,
            name,
            source: "",
            packed_source: &[],
            packed_table: &[],
            on_demand: true,
            needs_reading_table: false,
            table: OnceLock::new(),
            packed_reading: &[],
            reading_table: OnceLock::new(),
            messages: OnceLock::new(),
            shown: OnceLock::new(),
            label_ids: OnceLock::new(),
            ids: OnceLock::new(),
            id_values: OnceLock::new(),
            ids_fingerprint: OnceLock::new(),
        }
    }

    /// An on-demand right-to-left catalog whose display-order and reading-order tables are
    /// populated at run time via [`Self::load_packed_table`] and [`Self::load_packed_reading`].
    pub const fn on_demand_rtl(id: &'static str, name: &'static str) -> Self {
        Self {
            id,
            name,
            source: "",
            packed_source: &[],
            packed_table: &[],
            on_demand: true,
            needs_reading_table: true,
            table: OnceLock::new(),
            packed_reading: &[],
            reading_table: OnceLock::new(),
            messages: OnceLock::new(),
            shown: OnceLock::new(),
            label_ids: OnceLock::new(),
            ids: OnceLock::new(),
            id_values: OnceLock::new(),
            ids_fingerprint: OnceLock::new(),
        }
    }

    /// The catalog with a table of its texts in reading order ([`numbered::encode`], deflated as
    /// the other is), for one whose table is in display order (right-to-left text) and which
    /// embeds no JSON: [`Locale::reading`] reads it.
    pub const fn with_reading(mut self, packed_reading: &'static [u8]) -> Self {
        self.packed_reading = packed_reading;
        self
    }

    /// Whether this catalog's data is already available (always `true` for embedded catalogs).
    pub fn is_loaded(&self) -> bool {
        if !self.on_demand {
            return true;
        }
        self.table.get().is_some() && (!self.needs_reading_table || self.reading_table.get().is_some())
    }

    /// Whether an on-demand host should also fetch this catalog's reading-order table.
    pub const fn needs_reading_table(&self) -> bool {
        self.needs_reading_table
    }

    /// Inflate and install a zlib-compressed numbered table fetched at run time.
    /// Rejects corrupt data or a table whose id fingerprint does not match the installed English
    /// catalog without locking the slot.
    pub fn load_packed_table(&self, packed: &[u8]) -> Result<(), String> {
        let mut table = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(packed), &mut table)
            .map_err(|error| format!("invalid packed {} message table: {error}", self.id))?;
        if !numbered::table_matches(&table, english().ids_fingerprint()) {
            return Err(format!("packed {} message table does not match the installed English catalog", self.id));
        }
        if self.table.set(table).is_ok() {
            CATALOG_REVISION.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Inflate and install a zlib-compressed reading-order numbered table fetched at run time.
    /// Rejects corrupt data or a table whose id fingerprint does not match the installed English
    /// catalog without locking the slot.
    pub fn load_packed_reading(&self, packed: &[u8]) -> Result<(), String> {
        let mut table = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(packed), &mut table)
            .map_err(|error| format!("invalid packed {} reading message table: {error}", self.id))?;
        if !numbered::table_matches(&table, english().ids_fingerprint()) {
            return Err(format!("packed {} reading message table does not match the installed English catalog", self.id));
        }
        if self.reading_table.set(table).is_ok() {
            CATALOG_REVISION.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// The messages in reading order, as the catalog holds them. An invalid catalog is logged and
    /// reads as empty.
    pub fn messages(&'static self) -> &'static Messages {
        if self.on_demand {
            return self.messages.get().unwrap_or_else(|| EMPTY_MESSAGES.get_or_init(Messages::new));
        }
        self.messages.get_or_init(|| {
            let parsed = if !self.source.is_empty() {
                serde_json::from_str(self.source)
            } else if !self.packed_source.is_empty() {
                let mut inflated = Vec::new();
                match std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(self.packed_source), &mut inflated) {
                    Ok(_) => serde_json::from_slice(&inflated),
                    Err(error) => {
                        log::error!("invalid packed {} message catalog: {error}", self.id);
                        return Messages::new();
                    }
                }
            } else {
                Ok(Messages::new())
            };
            match parsed {
                Ok(messages) => messages,
                Err(error) => {
                    log::error!("invalid embedded {} message catalog: {error}", self.id);
                    Messages::new()
                }
            }
        })
    }

    /// The messages as egui must be given them: right-to-left lines in display order, since egui
    /// has no bidirectional layout (see [`bidi`]). The same map as [`Self::messages`] for every
    /// other catalog.
    fn shown(&'static self) -> &'static Messages {
        let shown = self.shown.get_or_init(|| {
            let messages = self.messages();
            messages
                .values()
                .any(|text| bidi::has_rtl(text))
                .then(|| messages.iter().map(|(id, text)| (id.clone(), bidi::visual_template(text).into_owned())).collect())
        });
        match shown {
            Some(shown) => shown,
            None => self.messages(),
        }
    }

    /// Each message text without a placeholder → the ids that have it, in id order. Ids
    /// under [`READ_BY_ID_ONLY`] are left out.
    fn label_ids(&'static self) -> &'static BTreeMap<&'static str, Vec<&'static str>> {
        self.label_ids.get_or_init(|| {
            let mut ids: BTreeMap<_, Vec<_>> = BTreeMap::new();
            let labels = self.messages().iter().filter(|(id, text)| !text.contains('{') && !is_read_by_id_only(id));
            for (id, text) in labels {
                ids.entry(text.as_str()).or_default().push(id.as_str());
                // Legacy dialog labels are also stable control and scenario identifiers.
                match id.as_str() {
                    "ui.extent_type" => ids.entry("Extent Type").or_default().push(id.as_str()),
                    "ui.extrude_extent_type_2" => ids.entry("Extent Type 2").or_default().push(id.as_str()),
                    "ui.taper_angle" => ids.entry("Taper Angle").or_default().push(id.as_str()),
                    "ui.taper_angle_2" => ids.entry("Taper Angle 2").or_default().push(id.as_str()),
                    _ => {}
                }
            }
            ids
        })
    }

    /// The ids, sorted by their bytes.
    pub(crate) fn ids(&'static self) -> &'static [&'static str] {
        self.ids.get_or_init(|| self.messages().keys().map(String::as_str).collect())
    }

    /// The [`numbered::fingerprint`] of the ids.
    pub(crate) fn ids_fingerprint(&'static self) -> u32 {
        *self.ids_fingerprint.get_or_init(|| numbered::fingerprint(self.ids().iter().copied()))
    }

    /// The table of numbered texts, inflated the first time it is read; empty when the catalog has
    /// none. A table that does not inflate is logged and reads as empty, so its messages fall back
    /// to English.
    fn table(&'static self) -> &'static [u8] {
        if self.on_demand {
            return self.table.get().map_or(&[], Vec::as_slice);
        }
        self.table.get_or_init(|| self.inflate(self.packed_table))
    }

    /// The table that holds the texts in reading order: the second one where there is one.
    fn reading_table(&'static self) -> &'static [u8] {
        if self.on_demand {
            if self.needs_reading_table {
                return self.reading_table.get().map_or(&[], Vec::as_slice);
            }
            return self.table();
        }
        if self.packed_reading.is_empty() {
            return self.table();
        }
        self.reading_table.get_or_init(|| self.inflate(self.packed_reading))
    }

    fn inflate(&self, packed: &[u8]) -> Vec<u8> {
        if packed.is_empty() {
            return Vec::new();
        }
        let mut table = Vec::new();
        match std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(packed), &mut table) {
            Ok(_) => table,
            Err(error) => {
                log::error!("invalid packed {} message table: {error}", self.id);
                Vec::new()
            }
        }
    }

    /// The id of `msg`, when it was numbered among this catalog's ids.
    fn id_of(&'static self, msg: Msg) -> Option<&'static str> {
        self.ids().get(msg.place_in(self.ids_fingerprint())?).copied()
    }

    /// O(1) message text of `msg` from `self.messages()` (aligned with `self.ids()`).
    fn value_of(&'static self, msg: Msg) -> Option<&'static str> {
        let idx = msg.place_in(self.ids_fingerprint())?;
        self.id_values.get_or_init(|| self.messages().values().map(String::as_str).collect()).get(idx).copied()
    }

    /// The language's own name as the language list draws it.
    pub fn display_name(&self) -> Cow<'static, str> {
        bidi::visual(self.name)
    }
}

/// Id prefixes (ending in `.`) or exact ids of messages the interface reads only by id,
/// never by their English text.
///
/// Their words have a narrower meaning than the same English label elsewhere: the weld
/// panel's "Fillet" is a fillet weld, its "Arc" a welding arc (#24054), `ui.fit_close` is
/// a hole clearance fit rather than a Close button, `ui.cell_grid.web` is cell wall width
/// rather than the Web command, `ui.properties.frame` / `render.stage_frame` are coordinate
/// or stage frames rather than camera framing, `ui.tab_slot.layout` / `ui.drawing_panel.layout`
/// are sub-section layouts rather than the Layout tab, `update.button` is the app updater
/// rather than a document update action, `ui.sheet_jog.measure` (how a jog's offset is
/// measured) and `ui.model_gdt.measure` (what a model dimension measures) are rows of their
/// dialogs rather than the Measure command (#28027), and the joint plate's and its fabrication
/// rules' words are read by id only so its "Arc" (a plate outline) doesn't replace shared
/// labels (#21885). `drawing.paper.` are the words a drawing prints, read by id in the
/// drawing's own language: the assembly template's "Assembly" is a kind of drawing, not the
/// Assembly label beside it (#19884).
const READ_BY_ID_ONLY: &[&str] = &[
    "Reverse Direction", // Keep the prototype and construction labels independent.
    "ui.joint_plate_title",
    "ui.joint_plate.",
    "ui.joint_rules.",
    "ui.weld.",
    "ui.fit_close",
    "ui.fit_normal",
    "ui.cell_grid.web",
    "ui.properties.frame",
    "ui.sheet_jog.measure",
    "ui.model_gdt.measure",
    "render.stage_frame",
    "ui.tab_slot.layout",
    "ui.drawing_panel.layout",
    "update.button",
    "drawing.paper.",
];

fn is_read_by_id_only(id: &str) -> bool {
    READ_BY_ID_ONLY.iter().any(|entry| if entry.ends_with('.') { id.starts_with(entry) } else { id == *entry })
}

/// The installed catalogs, and the English one among them.
struct Installed {
    locales: &'static [&'static Catalog],
    english: &'static Catalog,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// English when none is installed: no messages, so every id reads as itself.
static NO_MESSAGES: Catalog = Catalog::new(ENGLISH_ID, "English", "{}");

/// Install the host's catalogs, once per process, before the first message is read. English (the
/// catalog with the id `en`) is the fallback; list it first. Installing the same list again does
/// nothing; a different list is ignored and logged.
pub fn install(locales: &'static [&'static Catalog]) {
    let english = match locales.iter().copied().find(|catalog| catalog.id == ENGLISH_ID) {
        Some(english) => english,
        None => {
            log::warn!("the installed message catalogs have no `{ENGLISH_ID}` catalog: untranslated ids read as themselves");
            &NO_MESSAGES
        }
    };
    if let Err(ignored) = INSTALLED.set(Installed { locales, english })
        && let Some(installed) = INSTALLED.get()
        && !same_catalogs(installed.locales, ignored.locales)
    {
        log::warn!("message catalogs are already installed: a second, different list is ignored");
    }
}

fn same_catalogs(a: &[&Catalog], b: &[&Catalog]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| std::ptr::eq(*a, *b))
}

/// The installed catalogs, in the host's order (none before [`install`]).
pub fn locales() -> &'static [&'static Catalog] {
    INSTALLED.get().map_or(&[], |installed| installed.locales)
}

/// Look up an installed catalog by id (case-insensitive, normalizing `_` and legacy `iw`).
pub fn catalog(id: &str) -> Option<&'static Catalog> {
    let id = normalize_legacy_id(id.trim()).replace('_', "-");
    locales().iter().copied().find(|catalog| catalog.id.eq_ignore_ascii_case(&id))
}

/// Whether `id` names an installed on-demand catalog that has not finished loading yet.
pub fn needs_loading(id: &str) -> bool {
    catalog(id).is_some_and(|catalog| !catalog.is_loaded())
}

fn english() -> &'static Catalog {
    INSTALLED.get().map_or(&NO_MESSAGES, |installed| installed.english)
}

pub fn is_supported(id: &str) -> bool {
    let id = normalize_legacy_id(id.trim()).replace('_', "-");
    locales().iter().any(|catalog| catalog.id.eq_ignore_ascii_case(&id))
}

/// Normalizes legacy ISO 639-1 Hebrew codes (`iw`, `iw-IL`, `iw_IL`) to modern `he` tags.
fn normalize_legacy_id(tag: &str) -> Cow<'_, str> {
    if tag.eq_ignore_ascii_case("iw") {
        Cow::Borrowed("he")
    } else if tag.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("iw"))
        && tag.as_bytes().get(2).is_some_and(|b| matches!(b, b'-' | b'_'))
        && let Some(rest) = tag.get(2..)
    {
        Cow::Owned(format!("he{rest}"))
    } else {
        Cow::Borrowed(tag)
    }
}

/// The `language` preference value that follows the system (#10138). Not a catalog id: it
/// resolves through [`system_language`] wherever a catalog is needed.
pub const SYSTEM: &str = "system";

/// Catalogs that are only used when chosen in the preferences, never from the system's language:
/// Serbian in Latin script, so a system set to `sr-Latn-RS` keeps the Cyrillic `sr` it always had.
const CHOSEN_BY_HAND: &[&str] = &["sr-Latn"];

/// Catalogs whose script has no bundled font in the web build yet: on `wasm32`, both system
/// matching and lookup fall back to English so the interface never draws empty boxes.
const NO_WEB_FONT: &[&str] = &["hi"];

/// Match the system's preferred locale tags against the catalogs: the exact tag first
/// (`zh-TW`, `pt-BR`, `en-GB`), then the tag's base language (`zh-CN` → `zh`, `de-AT` → `de`),
/// then English. Legacy `iw` tags resolve as Hebrew (`he`), and a Chinese tag goes by its script
/// or region instead ([`chinese_catalog`]). Tags come in the system's order of preference; the
/// first one that matches wins.
/// A catalog in [`CHOSEN_BY_HAND`] is never picked from the system's tags.
/// On the web (`wasm32`), a catalog in [`NO_WEB_FONT`] is skipped so browsers stay on English.
pub fn match_system_tags(tags: &[String]) -> &'static str {
    match_system_tags_for(tags, cfg!(target_arch = "wasm32"))
}

fn match_system_tags_for(tags: &[String], web: bool) -> &'static str {
    let allowed = |id: &str| !(web && NO_WEB_FONT.contains(&id));
    for tag in tags {
        let tag = normalize_legacy_id(tag.trim()).replace('_', "-");
        if let Some(catalog) = chinese_catalog(&tag) {
            return catalog;
        }
        if let Some(catalog) =
            locales().iter().find(|catalog| catalog.id.eq_ignore_ascii_case(&tag) && !CHOSEN_BY_HAND.contains(&catalog.id) && allowed(catalog.id))
        {
            return catalog.id;
        }
        let base = tag.split('-').next().unwrap_or(&tag);
        if let Some(catalog) = locales().iter().find(|catalog| catalog.id.eq_ignore_ascii_case(base) && allowed(catalog.id)) {
            return catalog.id;
        }
    }
    ENGLISH_ID
}

/// The catalog for a Chinese tag (#10306): by its script when it has one (`Hant` → `zh-TW`,
/// `Hans` → `zh`), else by its region (`TW`, `HK` and `MO` use Traditional characters, so
/// `zh-TW`; any other region, or none, `zh`). macOS lists its languages with a script
/// (`zh-Hant-TW`), which no catalog matches exactly, and the base `zh` is Simplified.
fn chinese_catalog(tag: &str) -> Option<&'static str> {
    let mut parts = tag.split('-');
    if !parts.next().is_some_and(|base| base.eq_ignore_ascii_case("zh")) {
        return None;
    }
    let rest: Vec<&str> = parts.collect();
    let traditional = match rest.iter().find(|part| part.len() == 4) {
        Some(script) => script.eq_ignore_ascii_case("Hant"),
        None => rest.iter().any(|part| ["TW", "HK", "MO"].iter().any(|region| part.eq_ignore_ascii_case(region))),
    };
    let id = if traditional { "zh-TW" } else { "zh" };
    locales().iter().find(|catalog| catalog.id == id).map(|catalog| catalog.id)
}

/// The catalog id the system asks for, read once per process after [`install`]: the OS locale on
/// desktop (Windows, macOS, Linux/BSD) and `navigator.languages` in the browser. English before
/// anything is installed.
pub fn system_language() -> &'static str {
    if INSTALLED.get().is_none() {
        return ENGLISH_ID;
    }
    SYSTEM_LANGUAGE.get_or_init(|| {
        // Tests read the same words on every PC, whatever its language.
        if cfg!(test) { ENGLISH_ID } else { match_system_tags(&sys_locale::get_locales().collect::<Vec<_>>()) }
    })
}

static SYSTEM_LANGUAGE: OnceLock<&'static str> = OnceLock::new();

/// The system's own locale tag, as the OS gives it (`en-AU`, `en_AU.UTF-8`; `navigator.language` in
/// the browser), for what follows the region rather than the language, such as how a date is
/// written. `None` when the system gives none.
pub fn system_locale() -> Option<String> {
    sys_locale::get_locale()
}

/// `cfg!(test)` for the tests outside this crate, which link it without that: their harness
/// calls this first, so the system language reads as English on every PC.
pub fn pin_system_language() {
    let _ = SYSTEM_LANGUAGE.set(ENGLISH_ID);
}

/// The catalog id a `language` preference resolves to: the saved choice, or the system's for
/// [`SYSTEM`]. For callers that need the id as text (font fallbacks), not a [`Locale`].
pub fn effective_language(preference: &str) -> &'static str {
    Locale::for_language(preference).0.id
}

/// Immutable locale reference. Catalogs parse once; lookups are logarithmic.
#[derive(Clone, Copy)]
pub struct Locale(&'static Catalog);

impl Locale {
    /// A locale reading `catalog`, with English as its fallback.
    pub const fn new(catalog: &'static Catalog) -> Self {
        Self(catalog)
    }

    pub fn for_language(id: &str) -> Self {
        let id = if id == SYSTEM { system_language().to_string() } else { normalize_legacy_id(id.trim()).replace('_', "-") };
        let catalog = locales().iter().copied().find(|catalog| catalog.id.eq_ignore_ascii_case(&id)).unwrap_or_else(english);
        if cfg!(target_arch = "wasm32") && NO_WEB_FONT.contains(&catalog.id) {
            return Self(english());
        }
        Self(catalog)
    }

    /// The catalog this locale reads.
    pub fn catalog(self) -> &'static Catalog {
        self.0
    }

    pub fn name(self) -> &'static str {
        self.0.name
    }

    /// The language's own name as the language list draws it.
    pub fn display_name(self) -> Cow<'static, str> {
        self.0.display_name()
    }

    /// This catalog's own text for `id`, as it is shown: from its table when it has one, else from
    /// its JSON. No fall back to English.
    fn own(self, id: &str) -> Option<&'static str> {
        if self.0.on_demand {
            return numbered::lookup(self.0.table(), Msg::of(id)?);
        }
        if self.0.packed_table.is_empty() {
            return self.0.shown().get(id).map(String::as_str);
        }
        numbered::lookup(self.0.table(), Msg::of(id)?)
    }

    /// The message with the id `id` in reading order, as the catalog holds it, in this language
    /// only: `None` when the language lacks it. What a design stores, where [`Self::text`] is what
    /// egui draws (right-to-left lines in display order). A catalog that embeds its JSON reads it;
    /// one that left it out (a release build) reads its table, which holds reading order for every
    /// language but a right-to-left one, so those need a second table ([`Catalog::with_reading`])
    /// or their JSON.
    pub fn reading(self, id: &str) -> Option<&'static str> {
        if !self.0.source.is_empty() || !self.0.packed_source.is_empty() {
            return self.0.messages().get(id).map(String::as_str);
        }
        numbered::lookup(self.0.reading_table(), Msg::of(id)?)
    }

    /// The message with the id `id`: in this language, then in English, then the id itself. For
    /// an id built at run time; one written in the code is `tr!("id")`, which checks it.
    pub fn text(self, id: &str) -> &str {
        self.own(id).or_else(|| english().messages().get(id).map(String::as_str)).unwrap_or(id)
    }

    /// Translate source labels from engine/UI tables, preserving unknown labels.
    /// Also accepts stable IDs while table helpers migrate away from source text.
    pub fn label(self, label: &str) -> &str {
        let english = english();
        // Stable IDs are authoritative. An untranslated legacy ID identical to its
        // English caption can still use another translated ID for that source label.
        if english.messages().get(label).is_some_and(|text| text != label || self.own(label).is_some()) {
            return self.text(label);
        }
        if let Some(candidates) = english.label_ids().get(label) {
            // Preserve the old last-ID preference among available translations. A new
            // English-only alias must not hide a translation that already exists here.
            if let Some(text) = candidates.iter().rev().find_map(|id| self.own(id)) {
                return text;
            }
            if let Some(id) = candidates.last() {
                return self.text(id);
            }
        }
        self.text(label)
    }

    /// A command's label in this language, from the command's own entry: `cmd.<id>`, or
    /// `cmd.<id with its dots as underscores>` as most entries are named. Several entries
    /// can share one English text ("Export" is the Export command, the start page's button
    /// and two of Preferences'), and [`Self::label`] cannot tell which is meant.
    ///
    /// `label` is the English text the caller has for the command. The own entry is taken
    /// only where its English text is that label: a label a command shows in place of its
    /// own, an id that is no command's and a language without the own entry are translated
    /// as any label is ([`Self::label`]).
    pub fn command<'a>(self, id: &str, label: &'a str) -> &'a str {
        let english = english().messages();
        for key in [format!("cmd.{id}"), format!("cmd.{}", id.replace('.', "_"))] {
            if english.get(&key).is_some_and(|text| text == label) {
                if let Some(text) = self.own(&key) {
                    return text;
                }
                break;
            }
        }
        self.label(label)
    }

    pub fn format(self, id: &str, args: &[(&str, &str)]) -> String {
        interpolate(self.text(id), args)
    }

    /// The message `msg` in this language: what `tr!(locale, "id")` calls.
    pub fn tr(self, msg: Msg) -> &'static str {
        self.message(msg)
    }

    /// A message with its placeholders' values (`msg!("id", name = value)`), in this language.
    pub fn fill<const N: usize>(self, filled: Filled<'_, N>) -> String {
        filled.fill_in(self)
    }

    /// The message `msg` in this language, then in English, then its id, as [`Self::text`] gives.
    ///
    /// A catalog with a table is read from it. One without (`Catalog::new`, another host's) is
    /// read by the id, which the English catalog's ids give back from the place; so is a message
    /// no table has, which reads as its id. A message numbered among other ids than the installed
    /// English catalog's, or read before any is installed, reads as the id the macro kept.
    pub fn message(self, msg: Msg) -> &'static str {
        if let Some(text) = numbered::lookup(self.0.table(), msg) {
            return text;
        }
        if !self.0.packed_table.is_empty() || self.0.on_demand {
            if let Some(text) = numbered::lookup(english().table(), msg).or_else(|| english().value_of(msg)) {
                return text;
            }
        } else if self.0.id == ENGLISH_ID
            && let Some(text) = self.0.value_of(msg)
        {
            return text;
        } else if let Some(text) = numbered::lookup(english().table(), msg) {
            return text;
        }
        match english().id_of(msg) {
            Some(id) => self.text(id),
            None => msg.unread(),
        }
    }
}

/// One-pass substitution: argument values are literal, even when they contain braces.
/// Missing arguments remain visible rather than crashing or silently removing text.
pub(crate) fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    let mut output = String::with_capacity(template.len());
    let mut remaining = template;
    while let Some((before, after)) = remaining.split_once('{') {
        output.push_str(before);
        let Some((name, rest)) = after.split_once('}') else {
            output.push('{');
            output.push_str(after);
            return output;
        };
        if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
            output.push_str(value);
        } else {
            output.push('{');
            output.push_str(name);
            output.push('}');
        }
        remaining = rest;
    }
    output.push_str(remaining);
    output
}

thread_local! {
    // Helpers without an app reference share a render scope. Nested renders restore
    // their caller's locale; no owned language strings or persistent global setting.
    // `None` is English.
    static CURRENT: Cell<Option<Locale>> = const { Cell::new(None) };
    /// Theme-authored language maps are already resolved and are not catalog source labels.
    static RESOLVED_LABELS: Cell<bool> = const { Cell::new(false) };
}

/// This thread's locale (English outside any [`scope`]).
pub fn locale() -> Locale {
    CURRENT.with(Cell::get).unwrap_or_else(|| Locale(english()))
}

#[must_use]
pub struct ResolvedLabels {
    previous: bool,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

/// Shared controls can render supplied translations verbatim while retaining catalog messages.
pub fn resolved_labels() -> ResolvedLabels {
    label_scope(true)
}

/// Whether this thread is in a [`resolved_labels`] scope, where [`tr_label`] and [`tr_command`]
/// give their labels back unchanged: a cache of translated labels keys on it with [`language`].
pub fn labels_resolved() -> bool {
    RESOLVED_LABELS.with(Cell::get)
}

/// Restore catalog lookup for content embedded in a surface with pretranslated labels.
pub fn catalog_labels() -> ResolvedLabels {
    label_scope(false)
}

fn label_scope(resolved: bool) -> ResolvedLabels {
    let previous = RESOLVED_LABELS.with(|labels| labels.replace(resolved));
    ResolvedLabels { previous, _thread: std::marker::PhantomData }
}

impl Drop for ResolvedLabels {
    fn drop(&mut self) {
        RESOLVED_LABELS.with(|labels| labels.set(self.previous));
    }
}

#[must_use]
pub struct LanguageScope {
    previous: Option<Locale>,
    // Drop on the thread where the scope was entered.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

pub fn scope(id: &str) -> LanguageScope {
    let previous = CURRENT.with(|current| current.replace(Some(Locale::for_language(id))));
    LanguageScope { previous, _thread: std::marker::PhantomData }
}

impl Drop for LanguageScope {
    fn drop(&mut self) {
        CURRENT.with(|current| current.set(self.previous));
    }
}

/// This thread's language, to carry into a worker thread with [`scope`].
pub fn language() -> &'static str {
    locale().0.id
}

/// The message `msg` (from `msg!`; `tr!("id")` says both) in this thread's language.
///
/// It also still takes an id as a string, `tr("ui.x")`, as it did before `tr!`, so a branch
/// written then keeps compiling once it takes in `main`; see [`Key`]. New code writes `tr!`
/// (`cargo xtask ui-text-ids` fails a pull request that adds a string-key call).
pub fn tr<'a>(msg: impl Key<'a>) -> &'a str {
    msg.read(locale())
}

/// What [`tr`] and the app's `tr` take: a checked [`Msg`], or, for code written before `tr!`, an
/// id as a string, read as [`tr_by_id`] reads it (this language, then English, then the id), so
/// both find the same text in every build, a release's table-only catalogs included.
///
/// Only for branches started before `tr!`: new code writes `tr!("id")`, or `tr_by_id` for an id
/// built at run time, and `cargo xtask ui-text-ids` fails a pull request that adds a string-key
/// call. Not `#[deprecated]`, since `clippy -D warnings` would make that the same build error.
#[doc(hidden)]
pub trait Key<'a> {
    fn read(self, locale: Locale) -> &'a str;
}

impl<'a> Key<'a> for Msg {
    fn read(self, locale: Locale) -> &'a str {
        locale.message(self)
    }
}

impl<'a> Key<'a> for &'a str {
    fn read(self, locale: Locale) -> &'a str {
        locale.text(self)
    }
}

impl<'a> Key<'a> for &'a String {
    fn read(self, locale: Locale) -> &'a str {
        locale.text(self)
    }
}

/// The message with the id `id` in this thread's language, for an id built at run time. An id
/// written in the code is `tr!("id")`, which checks it against the English catalog.
pub fn tr_by_id(id: &str) -> &str {
    locale().text(id)
}

pub fn tr_label(label: &str) -> &str {
    if RESOLVED_LABELS.with(Cell::get) { label } else { locale().label(label) }
}

/// The label of the command `id` in this thread's language ([`Locale::command`]).
pub fn tr_command<'a>(id: &str, label: &'a str) -> &'a str {
    if RESOLVED_LABELS.with(Cell::get) { label } else { locale().command(id, label) }
}

/// Every English catalog entry `(id, text)`, for Preferences search to match a translation
/// back to the words it was written in.
pub fn each_english_message(mut f: impl FnMut(&str, &str)) {
    for (id, text) in english().messages() {
        f(id, text);
    }
}

pub fn format(id: &str, args: &[(&str, &str)]) -> String {
    locale().format(id, args)
}

/// Format a shared message in the current language, with embedded English for headless hosts.
pub fn format_with_shared_english(id: &str, args: &[(&str, &str)]) -> String {
    static SHARED: Catalog = Catalog::new(ENGLISH_ID, "English", SHARED_ENGLISH);
    let text = tr_by_id(id);
    let template = if text == id { SHARED.messages().get(id).map_or(id, String::as_str) } else { text };
    interpolate(template, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENGLISH: Catalog = Catalog::new(
        "en",
        "English",
        r#"{"ui.cancel":"Cancel","ui.open":"Open","Pitch":"Pitch","coupling.pitch":"Pitch","ui.profile":"Profile",
            "dialog.selected_count":"↖ {count} selected","ui.only_english":"Only in English"}"#,
    );
    static GERMAN: Catalog =
        Catalog::new("de", "Deutsch", r#"{"ui.cancel":"Abbrechen","ui.profile":"Profil","dialog.selected_count":"{count} ausgewählt"}"#);
    static JAPANESE: Catalog = Catalog::new("ja", "日本語", r#"{"document.save_changes":"{name} への変更を保存しますか？"}"#);
    static HEBREW: Catalog = Catalog::new("he", "עברית", r#"{"ui.cancel":"ביטול חלון"}"#);
    static HINDI: Catalog = Catalog::new("hi", "हिन्दी", r#"{"ui.cancel":"रद्द करें"}"#);
    static CHINESE: Catalog = Catalog::new("zh", "中文", "{}");
    static CHINESE_TRADITIONAL: Catalog = Catalog::new("zh-TW", "繁體中文", "{}");
    static LOCALES: &[&Catalog] = &[&ENGLISH, &GERMAN, &JAPANESE, &HEBREW, &HINDI, &CHINESE, &CHINESE_TRADITIONAL];

    fn installed() {
        install(LOCALES);
    }

    fn deflated(bytes: &[u8]) -> &'static [u8] {
        let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        std::io::Write::write_all(&mut packer, bytes).unwrap();
        Box::leak(packer.finish().unwrap().into_boxed_slice())
    }

    /// A catalog with only a deflated table, as the app embeds all but English, reads its texts
    /// from it by id and by number, and English where the table lacks one.
    #[test]
    fn a_catalog_reads_its_deflated_table() {
        installed();
        let ja = |id: &str| match id {
            "ui.cancel" => Some("キャンセル"),
            "dialog.selected_count" => Some("{count} 件を選択"),
            _ => None,
        };
        let table = numbered::encode(ENGLISH.ids(), ja).unwrap();
        let catalog: &'static Catalog = Box::leak(Box::new(Catalog::numbered("ja", "日本語", "", deflated(&table))));
        let ja = Locale::new(catalog);
        assert_eq!(ja.text("ui.cancel"), "キャンセル");
        assert_eq!(ja.tr(Msg::of("ui.cancel").unwrap()), "キャンセル");
        assert_eq!(ja.fill(Filled::checked(Msg::of("dialog.selected_count").unwrap(), [("count", "2")])), "2 件を選択");
        assert_eq!(ja.text("ui.open"), "Open");
    }

    /// Bytes that are no zlib stream, or one cut short, read as no table: English, never a panic.
    #[test]
    fn a_broken_deflated_table_reads_as_english() {
        installed();
        let table = numbered::encode(ENGLISH.ids(), |id| (id == "ui.cancel").then_some("Abbrechen")).unwrap();
        let whole = deflated(&table);
        for broken in [&b"not a zlib stream"[..], &whole[..whole.len() / 2], &[0xff; 4]] {
            let catalog: &'static Catalog = Box::leak(Box::new(Catalog::numbered("de", "Deutsch", "", broken)));
            let de = Locale::new(catalog);
            assert_eq!(de.text("ui.cancel"), "Cancel");
            assert_eq!(de.tr(Msg::of("ui.cancel").unwrap()), "Cancel");
        }
    }

    #[test]
    fn installed_catalogs_are_looked_up_by_id() {
        installed();
        assert_eq!(locales().len(), LOCALES.len());
        assert!(is_supported("de"));
        assert!(!is_supported("fr"));
        assert!(!is_supported(SYSTEM));
        assert_eq!(Locale::for_language("de").name(), "Deutsch");
        assert_eq!(Locale::for_language("de").text("ui.cancel"), "Abbrechen");
        assert_eq!(Locale::for_language("ja").name(), "日本語");
        assert_eq!(effective_language("de"), "de");
        assert_eq!(effective_language(SYSTEM), "en", "tests take English as the system language");
        // Installing the same list again changes nothing.
        installed();
        assert_eq!(Locale::for_language("de").text("ui.cancel"), "Abbrechen");
    }

    #[test]
    fn catalog_validation_accepts_the_same_regional_ids_as_lookup() {
        installed();
        for id in ["zh-TW", "zh_TW", " ZH_tw "] {
            assert_eq!(Locale::for_language(id).catalog().id, "zh-TW", "{id}");
            assert!(is_supported(id), "{id}");
        }
        assert!(!is_supported("zh_XX"));
        assert!(!is_supported(SYSTEM));
    }

    #[test]
    fn a_missing_translation_falls_back_to_english_and_an_unknown_language_reads_english() {
        installed();
        assert_eq!(Locale::for_language("de").text("ui.open"), "Open");
        assert_eq!(Locale::for_language("fr").name(), "English");
        assert_eq!(Locale::for_language("fr").text("ui.cancel"), "Cancel");
    }

    #[test]
    fn a_missing_id_reads_as_itself() {
        installed();
        assert_eq!(Locale::for_language("de").text("ui.no_such_message"), "ui.no_such_message");
        assert_eq!(Locale::for_language("de").label("original unknown caption"), "original unknown caption");
        assert_eq!(tr_by_id("ui.no_such_message"), "ui.no_such_message");
    }

    /// Catalogs without tables (another host's, made with `Catalog::new`) answer a numbered
    /// message as they answer its id.
    #[test]
    fn a_numbered_message_reads_from_catalogs_without_tables() {
        installed();
        let de = Locale::for_language("de");
        let msg = |id| Msg::of(id).unwrap();
        assert_eq!(de.tr(msg("ui.cancel")), "Abbrechen");
        assert_eq!(de.tr(msg("ui.only_english")), "Only in English");
        assert_eq!(de.fill(Filled::checked(msg("dialog.selected_count"), [("count", "2")])), "2 ausgewählt");
        assert!(Msg::of("ui.no_such_message").is_none());
        // Numbered among other ids: nothing says which message it is but the id the build kept.
        assert_eq!(de.tr(Msg::checked(0, 1, "ui.kept")), "ui.kept");
        assert_eq!(de.tr(Msg::checked(0, 1, "")), "");
    }

    #[test]
    fn templates_allow_reordering_and_literal_braces_in_values() {
        installed();
        assert_eq!(interpolate("{second} then {first}", &[("first", "{second}"), ("second", "B")]), "B then {second}");
        assert_eq!(interpolate("{missing} / {", &[]), "{missing} / {");
        assert_eq!(Locale::for_language("ja").format("document.save_changes", &[("name", "My {design}")]), "My {design} への変更を保存しますか？");
        assert_eq!(Locale::for_language("en").format("dialog.selected_count", &[("count", "2")]), "↖ 2 selected");
    }

    #[test]
    fn labels_resolve_by_english_text_or_id() {
        installed();
        let de = Locale::for_language("de");
        assert_eq!(de.label("Profile"), "Profil", "by its English text");
        assert_eq!(de.label("ui.profile"), "Profil", "by its id");
        static LEGACY: Catalog = Catalog::new("test-legacy", "Test", r#"{"Pitch":"legacy pitch"}"#);
        static ALIAS: Catalog = Catalog::new("test-alias", "Test", r#"{"coupling.pitch":"mechanical pitch"}"#);
        let legacy = Locale::new(&LEGACY);
        assert_eq!(legacy.label("Pitch"), "legacy pitch");
        assert_eq!(legacy.label("coupling.pitch"), "Pitch");
        let alias = Locale::new(&ALIAS);
        assert_eq!(alias.label("Pitch"), "mechanical pitch");
        assert_eq!(alias.label("coupling.pitch"), "mechanical pitch");
    }

    #[test]
    fn scopes_restore_the_previous_language_and_resolved_labels_are_verbatim() {
        installed();
        assert_eq!(language(), "en");
        {
            let _de = scope("de");
            assert_eq!(language(), "de");
            assert_eq!(tr_by_id("ui.cancel"), "Abbrechen");
            assert_eq!(tr_label("Profile"), "Profil");
            {
                let _labels = resolved_labels();
                assert_eq!(tr_label("Profile"), "Profile");
                assert_eq!(tr_by_id("ui.cancel"), "Abbrechen", "stable catalog messages remain translated");
            }
            assert_eq!(tr_label("Profile"), "Profil");
            {
                let _ja = scope("ja");
                assert_eq!(language(), "ja");
            }
            assert_eq!(language(), "de");
            assert_eq!(format("dialog.selected_count", &[("count", "3")]), "3 ausgewählt");
        }
        assert_eq!(language(), "en");
        assert_eq!(tr_by_id("ui.cancel"), "Cancel");
    }

    #[test]
    fn right_to_left_messages_come_back_in_display_order() {
        installed();
        assert_eq!(Locale::for_language("he").text("ui.cancel"), bidi::visual_template("ביטול חלון"));
        assert_ne!(Locale::for_language("he").text("ui.cancel"), "ביטול חלון");
    }

    #[test]
    fn system_tags_match_the_installed_catalogs() {
        installed();
        let tags = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(match_system_tags(&tags(&["de-AT"])), "de");
        assert_eq!(match_system_tags(&tags(&["zh-Hant-TW"])), "zh-TW");
        assert_eq!(match_system_tags(&tags(&["zh-CN"])), "zh");
        assert_eq!(match_system_tags(&tags(&["xx-YY", "ja"])), "ja");
        assert_eq!(match_system_tags(&tags(&["iw"])), "he");
        assert_eq!(match_system_tags(&tags(&["iw-IL"])), "he");
        assert_eq!(match_system_tags(&tags(&["iw_IL"])), "he");
        assert_eq!(match_system_tags(&tags(&["fr-FR"])), "en", "no catalog: English");
        assert!(is_supported("he"));
        assert!(is_supported("iw"));
        assert_eq!(Locale::for_language("iw").catalog().id, "he");
        assert_eq!(Locale::for_language("iw_IL").catalog().id, "en");
        assert_eq!(match_system_tags_for(&tags(&["hi-IN"]), false), "hi");
        assert_eq!(match_system_tags_for(&tags(&["hi"]), false), "hi");
        assert_eq!(match_system_tags_for(&tags(&["hi-IN"]), true), "en", "web has no Devanagari font yet");
        assert_eq!(match_system_tags_for(&tags(&["hi"]), true), "en", "web has no Devanagari font yet");
        assert_eq!(match_system_tags_for(&tags(&["hi-IN", "de-DE"]), true), "de", "web falls through to the next supported tag");
    }

    #[test]
    fn english_messages_are_listed() {
        installed();
        let mut ids = Vec::new();
        each_english_message(|id, _| ids.push(id.to_string()));
        assert!(ids.iter().any(|id| id == "ui.cancel"));
        assert_eq!(ids.len(), ENGLISH.messages().len());
    }

    /// An on-demand catalog falls back to English before its packed bytes arrive (without locking
    /// its slot), rejects corrupt or mismatched tables, and serves translations once loaded.
    #[test]
    fn an_on_demand_catalog_loads_at_runtime_without_poisoning() {
        installed();
        let catalog: &'static Catalog = Box::leak(Box::new(Catalog::on_demand("fr", "Français")));
        let fr = Locale::new(catalog);
        assert!(!catalog.is_loaded());
        assert!(!catalog.needs_reading_table());
        // Reading before load falls back to English without permanently locking the OnceLock.
        assert_eq!(fr.text("ui.cancel"), "Cancel");
        assert_eq!(fr.tr(Msg::of("ui.cancel").unwrap()), "Cancel");
        assert_eq!(fr.reading("ui.cancel"), None);
        // Corrupt bytes and a table with the wrong id fingerprint are refused without locking.
        assert!(catalog.load_packed_table(b"not zlib").is_err());
        let stale = numbered::encode(&["other.id"], |_| Some("Autre")).unwrap();
        assert!(catalog.load_packed_table(deflated(&stale)).is_err());
        assert!(!catalog.is_loaded());
        // A valid packed table installs cleanly and bumps catalog_revision().
        let rev_before = catalog_revision();
        let table = numbered::encode(ENGLISH.ids(), |id| (id == "ui.cancel").then_some("Annuler")).unwrap();
        catalog.load_packed_table(deflated(&table)).unwrap();
        assert!(catalog.is_loaded());
        assert!(catalog_revision() > rev_before);
        assert_eq!(fr.text("ui.cancel"), "Annuler");
        assert_eq!(fr.tr(Msg::of("ui.cancel").unwrap()), "Annuler");
        assert_eq!(fr.reading("ui.cancel"), Some("Annuler"));
        assert_eq!(fr.text("ui.open"), "Open");

        // An RTL on-demand catalog needs both display-order and reading-order tables.
        let rtl: &'static Catalog = Box::leak(Box::new(Catalog::on_demand_rtl("he", "עברית")));
        assert!(rtl.needs_reading_table());
        assert!(!rtl.is_loaded());
        let rtl_table = numbered::encode(ENGLISH.ids(), |id| (id == "ui.cancel").then_some("ןולח לוטיב")).unwrap();
        rtl.load_packed_table(deflated(&rtl_table)).unwrap();
        assert!(!rtl.is_loaded(), "still waiting for reading-order table");
        assert_eq!(Locale::new(rtl).reading("ui.cancel"), None);
        let rtl_reading = numbered::encode(ENGLISH.ids(), |id| (id == "ui.cancel").then_some("ביטול חלון")).unwrap();
        rtl.load_packed_reading(deflated(&rtl_reading)).unwrap();
        assert!(rtl.is_loaded());
        assert_eq!(Locale::new(rtl).tr(Msg::of("ui.cancel").unwrap()), "ןולח לוטיב");
        assert_eq!(Locale::new(rtl).reading("ui.cancel"), Some("ביטול חלון"));
    }

    /// `SHARED_IDS` lists every file of `locales/` once, sorted, each a catalogue of texts, so a
    /// host merging it misses no language the shared crates have.
    #[test]
    fn shared_lists_every_shared_catalogue() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| entry.path().file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")).map(str::to_owned))
            .collect();
        files.sort();
        let listed: Vec<String> = SHARED_IDS.iter().map(|id| (*id).to_owned()).collect();
        let mut sorted = listed.clone();
        sorted.sort();
        assert_eq!(listed, sorted, "SHARED_IDS is sorted by language id");
        assert_eq!(listed, files, "SHARED_IDS lists every file of locales/ and only those");
        for &id in SHARED_IDS {
            let json = shared_catalogue(id).unwrap_or_else(|| panic!("missing shared catalogue {id}"));
            let messages: Messages = serde_json::from_str(json).unwrap_or_else(|e| panic!("locales/{id}.json: {e}"));
            assert!(!messages.is_empty(), "locales/{id}.json has messages");
            assert_eq!(std::fs::read_to_string(dir.join(format!("{id}.json"))).unwrap().replace("\r\n", "\n"), json.replace("\r\n", "\n"));
        }
        assert_eq!(shared_catalogue("en"), Some(SHARED_ENGLISH));
        assert_eq!(shared_catalogue("xx"), None);
    }

    /// Merging keeps the host's own text for an id both have, and names it.
    #[test]
    fn merge_shared_adds_the_shared_messages_and_names_the_repeats() {
        let english: Messages = serde_json::from_str(SHARED_ENGLISH).unwrap();
        let (repeated, _) = english.iter().next().unwrap();
        let mut host = Messages::from([(repeated.clone(), "the host's".to_owned()), ("host.own".to_owned(), "Own".to_owned())]);
        assert_eq!(merge_shared("en", &mut host), vec![repeated.clone()]);
        assert_eq!(host[repeated], "the host's");
        assert_eq!(host.len(), english.len() + 1);
        let mut none = Messages::new();
        assert!(merge_shared("xx", &mut none).is_empty() && none.is_empty());
    }
}

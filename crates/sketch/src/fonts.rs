//! Fonts for sketch text: the embedded default (Liberation Sans), a TrueType/OpenType file
//! named by its path, or an installed font named by its family or full name, looked up in the
//! system's and the user's font folders (plus `SOLIDCRAFT_FONT_DIRS`).

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use crate::model::{Result, SketchError};

pub mod fallback;
mod names;

static DEFAULT_FONT: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/liberation-sans/LiberationSans-Regular.ttf"));
/// The drawing symbols shared by paper text and the desktop and web interfaces.
pub static DRAWING_SYMBOL_FONT: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/fonts/drawing-symbols/SolidCraftDrawingSymbols.ttf"));

/// Family name of the built-in font (also what an empty or absent font name means).
pub const DEFAULT_FONT_FAMILY: &str = "Liberation Sans";

/// Raw TrueType bytes of the embedded built-in font (`Liberation Sans`).
pub fn default_font_bytes() -> &'static [u8] {
    DEFAULT_FONT
}
/// Largest font file read.
const MAX_FONT_BYTES: u64 = 64 << 20;
/// Most font files looked at when searching the font folders.
const MAX_FONT_FILES: usize = 20_000;
/// Deepest folder level searched below a font folder.
const MAX_DIR_DEPTH: usize = 6;
/// Font files kept in memory once read, and the most bytes they may add up to.
const MAX_CACHED_FONTS: usize = 16;
const MAX_CACHED_BYTES: usize = 128 << 20;
/// Longest font name accepted.
const MAX_FONT_NAME: usize = 1024;
/// Longest font file path accepted: a design's fonts are kept whole against its folder, which
/// can itself be long.
const MAX_FONT_PATH: usize = 4096;

/// Whether `name` is longer than a font name, or for a file, a font file path, may be.
fn too_long(name: &str) -> bool {
    name.len() > if is_path(name) { MAX_FONT_PATH } else { MAX_FONT_NAME }
}

/// Asked before any font candidate is probed or read. A design names such files, and an
/// agent's folders (`vfs::PathScope`) live above this crate; the first check set stays.
static FILE_CHECK: OnceLock<fn(&Path) -> std::result::Result<(), String>> = OnceLock::new();

/// Set the check run on font paths before probing or reading them.
pub fn set_font_file_check(check: fn(&Path) -> std::result::Result<(), String>) {
    let _ = FILE_CHECK.set(check);
}

/// Reads a font file (at most the byte cap it is given) where the disk is not where files are:
/// the browser keeps them in memory, in a layer above this crate (#35442). Unset, font files are
/// read from disk. The first reader set stays.
static FILE_READER: OnceLock<fn(&Path, u64) -> std::result::Result<Vec<u8>, String>> = OnceLock::new();

/// Set how font files are read instead of from disk.
pub fn set_font_file_reader(read: fn(&Path, u64) -> std::result::Result<Vec<u8>, String>) {
    let _ = FILE_READER.set(read);
}

/// The bytes of a font file and the face to use in it (collections hold several faces).
#[derive(Clone)]
pub struct FontData {
    bytes: FontBytes,
    pub index: u32,
    /// The weight a variable face is set to (its `wght` axis), when not its default.
    pub weight: Option<f32>,
    /// Whether the text is to be bold and the face is not: its letters are drawn heavier.
    pub heavier: bool,
}

#[derive(Clone)]
enum FontBytes {
    Builtin(&'static [u8]),
    /// The file read, and its bytes.
    File(PathBuf, Arc<Vec<u8>>),
}

impl FontData {
    pub fn bytes(&self) -> &[u8] {
        match &self.bytes {
            FontBytes::Builtin(bytes) => bytes,
            FontBytes::File(_, b) => b.as_slice(),
        }
    }

    /// The file the face was read from; None for the built-in font.
    pub fn path(&self) -> Option<&Path> {
        match &self.bytes {
            FontBytes::Builtin(_) => None,
            FontBytes::File(path, _) => Some(path),
        }
    }

    /// Makes a face that is not bold bold: by its weight axis, else by drawing its letters heavier.
    pub(crate) fn embolden(&mut self) {
        self.weight = variable_bold(self);
        self.heavier = self.weight.is_none();
    }
}

/// The bundled paper fallback for diameter, depth, counterbore and countersink symbols.
pub(crate) fn drawing_symbols() -> FontData {
    FontData { bytes: FontBytes::Builtin(DRAWING_SYMBOL_FONT), index: 0, weight: None, heavier: false }
}

/// The font a text names: `None`, an empty name or the built-in family give the built-in
/// font; a name with a path separator or a font file extension is a file (`~` and `%VAR%` are
/// expanded); anything else is the family (or full) name of an installed font.
pub fn font_data(name: Option<&str>) -> Result<FontData> {
    let name = name.map(str::trim).unwrap_or("");
    if name.is_empty() || normalize(name) == normalize(DEFAULT_FONT_FAMILY) {
        return Ok(FontData { bytes: FontBytes::Builtin(DEFAULT_FONT), index: 0, weight: None, heavier: false });
    }
    if too_long(name) {
        return Err(SketchError::Invalid("the font name is too long".into()));
    }
    if is_path(name) {
        let path = expand(name);
        // Before the cache too: a file read once for the user is not the agent's to read.
        if let Some(check) = FILE_CHECK.get() {
            check(&path).map_err(|e| SketchError::Invalid(format!("font file `{name}`: {e}")))?;
        }
        let bytes = read_font(&path).map_err(|e| SketchError::Invalid(format!("font file `{name}`: {e}")))?;
        let index = 0;
        ttf_parser::Face::parse(&bytes, index)
            .map_err(|e| SketchError::Invalid(format!("font file `{name}` is not a TrueType/OpenType font: {e}")))?;
        return Ok(FontData { bytes: FontBytes::File(path, bytes), index, weight: None, heavier: false });
    }
    find_family_in(&font_dirs(), name)?.ok_or_else(|| unknown_font(&font_dirs(), name))
}

/// Why no installed family is called `name`. macOS also lists fonts in its old suitcase format:
/// a file without an extension whose font is in the resource fork, so that it reads as empty
/// (#44163). One of those is installed, only not readable here, and the message says so.
fn unknown_font(dirs: &[PathBuf], name: &str) -> SketchError {
    unknown_font_checked(dirs, name, check_font_file)
}

/// [`unknown_font`] looking only where `check` lets the search for fonts look.
fn unknown_font_checked(dirs: &[PathBuf], name: &str, check: impl Fn(&Path) -> std::result::Result<(), String>) -> SketchError {
    let wanted = normalize(name);
    let mut folders: Vec<(PathBuf, u8)> = dirs.iter().map(|dir| (dir.clone(), 0)).collect();
    while let Some((folder, depth)) = folders.pop() {
        if check(&folder).is_err() {
            continue;
        }
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if check(&path).is_err() {
                continue;
            }
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() && depth < 2 {
                folders.push((path, depth + 1));
            } else if kind.is_file()
                && path.extension().is_none()
                && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| normalize(n) == wanted)
                && entry.metadata().is_ok_and(|m| m.len() == 0)
            {
                return SketchError::Invalid(format!(
                    "font `{name}` is installed as an old font suitcase ({}), which can't be read: choose a .ttf or .otf font",
                    path.display()
                ));
            }
        }
    }
    SketchError::Invalid(format!("unknown font `{name}`: not an installed font family, and not a .ttf/.otf file path"))
}

/// The file a font name means (`~` and `%VAR%` expanded), or `None` for a family name.
pub fn font_file_path(name: &str) -> Option<PathBuf> {
    let name = name.trim();
    (!too_long(name) && is_path(name)).then(|| expand(name))
}

/// The face of a font for a style: the bold and/or italic face of an installed family (or the
/// file or built-in font itself). True with it: the font has no italic face, so the text is to
/// be slanted instead. A variable face without a bold face of its own is set to Bold on its
/// weight axis; any other face without one is marked to be drawn heavier ([`FontData::heavier`]).
pub fn font_data_styled(name: Option<&str>, bold: bool, italic: bool) -> Result<(FontData, bool)> {
    font_data_styled_in(name, bold, italic, font_dirs)
}

/// Whether `face` is its family's Bold: by the bold flag, or by weight 700, which is all that
/// some of macOS's Bold faces (Avenir Next Bold Italic, Kohinoor Gujarati Bold) set.
pub(crate) fn marks_bold(face: &ttf_parser::Face) -> bool {
    face.is_bold() || face.weight().to_number() == 700
}

fn font_data_styled_in(name: Option<&str>, bold: bool, italic: bool, dirs: impl Fn() -> Vec<PathBuf>) -> Result<(FontData, bool)> {
    let trimmed = name.map(str::trim).unwrap_or("");
    // An explicit request for the built-in family's bold style can use the
    // installed family. Keep unstyled and unnamed text on the embedded font, so
    // a design builds the same on every machine.
    if bold
        && !trimmed.is_empty()
        && normalize(trimmed) == normalize(DEFAULT_FONT_FAMILY)
        && let Some((mut data, face_bold, face_italic)) = find_style_in(&dirs(), DEFAULT_FONT_FAMILY, bold, italic)?
    {
        if face_bold {
            return Ok((data, italic && !face_italic));
        }
        if let Some(weight) = variable_bold(&data) {
            data.weight = Some(weight);
            return Ok((data, italic && !face_italic));
        }
    }
    let installed = !(trimmed.is_empty() || normalize(trimmed) == normalize(DEFAULT_FONT_FAMILY) || is_path(trimmed));
    if !installed || !(bold || italic) {
        let mut data = font_data(name)?;
        let (face_bold, face_italic) = ttf_parser::Face::parse(data.bytes(), data.index)
            .map(|face| (marks_bold(&face), face.is_italic() || face.is_oblique()))
            .map_err(|e| SketchError::Invalid(format!("font: {e}")))?;
        if bold && !face_bold {
            data.embolden();
        }
        return Ok((data, italic && !face_italic));
    }
    if trimmed.len() > MAX_FONT_NAME {
        return Err(SketchError::Invalid("the font name is too long".into()));
    }
    let Some((mut data, face_bold, face_italic)) = find_style_in(&dirs(), trimmed, bold, italic)? else {
        return Err(unknown_font(&dirs(), trimmed));
    };
    if bold && !face_bold {
        data.embolden();
    }
    Ok((data, italic && !face_italic))
}

/// Why a saved text's requested face could not be loaded and what would replace it.
#[derive(Debug)]
pub struct SavedFontNote {
    pub(crate) reason: String,
    pub(crate) substitution: String,
}

impl SavedFontNote {
    /// The original lookup failure, independent of what happens to the outlines.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl std::fmt::Display for SavedFontNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.reason, self.substitution)
    }
}

/// The face a saved text is set in (#19230). A saved design is not a choice of font: when this
/// computer lacks the text's font, the text is not lost but set in the built-in font in the text's
/// style, and the note says so. The text keeps the font it names, so it is set in it again where that font is installed.
pub fn font_data_saved(name: Option<&str>, bold: bool, italic: bool) -> Result<((FontData, bool), Option<SavedFontNote>)> {
    let first = match font_data_styled(name, bold, italic) {
        Ok(found) => return Ok((found, None)),
        Err(e) => e,
    };
    let trimmed = name.map(str::trim).unwrap_or("");
    let builtin = trimmed.is_empty() || normalize(trimmed) == normalize(DEFAULT_FONT_FAMILY);
    let which = if builtin { "the built-in font".to_string() } else { format!("the font `{trimmed}`") };
    let fallback = font_data_styled(None, bold, italic)?;
    let note = SavedFontNote { reason: first.to_string(), substitution: format!("the text is set in the built-in font until {which} is installed") };
    Ok((fallback, Some(note)))
}

/// Bold on a variable face's weight axis: 700 (the weight fonts name Bold), within the axis, when
/// the axis reaches past semibold from a lighter default. None for a face with no such axis.
pub(crate) fn variable_bold(data: &FontData) -> Option<f32> {
    let face = ttf_parser::Face::parse(data.bytes(), data.index).ok()?;
    let axis = face.variation_axes().into_iter().find(|axis| axis.tag == ttf_parser::Tag::from_bytes(b"wght"))?;
    (axis.def_value < 600.0 && axis.max_value >= 600.0).then(|| 700_f32.clamp(axis.min_value, axis.max_value))
}

/// Regular on a variable face's weight axis: 400, within the axis, for a face whose default
/// instance is another weight (Windows' Noto Sans JP defaults to Thin). None for a face with no
/// such axis, and for one whose default is Regular already.
pub(crate) fn variable_regular(data: &FontData) -> Option<f32> {
    let face = ttf_parser::Face::parse(data.bytes(), data.index).ok()?;
    let axis = face.variation_axes().into_iter().find(|axis| axis.tag == ttf_parser::Tag::from_bytes(b"wght"))?;
    let regular = 400_f32.clamp(axis.min_value, axis.max_value);
    (regular != axis.def_value).then_some(regular)
}

/// An installed face whose family, full or PostScript name is `name`, searched in `dirs`.
pub fn find_family_in(dirs: &[PathBuf], name: &str) -> Result<Option<FontData>> {
    Ok(find_style_in(dirs, name, false, false)?.map(|(data, _, _)| data))
}

/// The installed face of `name` (a family, full or PostScript name) nearest to the style, in
/// `dirs`, with whether it is bold and italic.
pub fn find_style_in(dirs: &[PathBuf], name: &str, bold: bool, italic: bool) -> Result<Option<(FontData, bool, bool)>> {
    let want = normalize(name);
    if want.is_empty() {
        return Ok(None);
    }
    // No folders to walk (the browser has none): nothing can be found. The search and the answer it keeps read the clock,
    // and the browser's `std` has none: `Instant::now` panics there, so a named font stopped the page instead of being refused.
    if dirs.is_empty() {
        return Ok(None);
    }
    let key = lookup_key(dirs, &want, bold, italic);
    let open = |(path, index, face_bold, face_italic): FoundFace, stamp: Option<FileStamp>| {
        let bytes = read_font_stamped(&path, stamp).map_err(|e| SketchError::Invalid(format!("font file `{}`: {e}", path.display())))?;
        Ok::<_, SketchError>((FontData { bytes: FontBytes::File(path, bytes), index, weight: None, heavier: false }, face_bold, face_italic))
    };
    if let Some((kept, stamp)) = kept_lookup(&key) {
        let Some(face) = kept else { return Ok(None) };
        if let Ok(opened) = open(face, stamp) {
            return Ok(Some(opened));
        }
        // A kept file this thread may not read, or that went: searched again.
        if let Ok(mut l) = lookups().lock() {
            l.remove(&key);
        }
    }
    let search = search_style(dirs, &want, bold, italic);
    keep_lookup(key, &search);
    search.found.map(|face| open(face, None)).transpose()
}

/// A face found by a search: its file, its index in the file, whether it is bold, whether italic.
type FoundFace = (PathBuf, u32, bool, bool);

/// The folders (hashed), the name and the style a search was made for.
type LookupKey = (u64, String, bool, bool);

fn lookup_key(dirs: &[PathBuf], want: &str, bold: bool, italic: bool) -> LookupKey {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // The text of each path, not its components: there can be hundreds of registered files.
    dirs.len().hash(&mut hasher);
    for dir in dirs {
        dir.as_os_str().hash(&mut hasher);
    }
    (hasher.finish(), want.to_string(), bold, italic)
}

/// A search answer and what it was found from: the stamps, then, of every folder the search walked,
/// of the font file it chose and of each file it could not take names from.
struct KeptLookup {
    found: Option<FoundFace>,
    seen: Vec<(PathBuf, Option<FileStamp>)>,
    /// When `seen` was last compared with the disk.
    checked: std::time::Instant,
    /// An answer that found nothing is trusted only briefly: a font file replaced in place by
    /// another changes no folder's stamp.
    until: Option<std::time::Instant>,
}

/// Searches kept at most (a drawing names a few fonts); the table is emptied when it is full.
const MAX_KEPT_LOOKUPS: usize = 256;

/// How long after the stamps were last compared with the disk a kept answer is used without
/// comparing them again: the hundreds of texts of one rebuild ask within a few milliseconds.
#[cfg(not(test))]
const RECHECK_MS: u64 = 100;

#[cfg(test)]
thread_local! {
    /// [`RECHECK_MS`] in effect on this thread: none by default in tests (they change folders at
    /// once and expect to see it).
    static RECHECK_TEST_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Sets the window of this thread (tests only).
#[cfg(test)]
pub(crate) fn set_recheck_ms(ms: u64) {
    RECHECK_TEST_MS.with(|c| c.set(ms));
}

fn recheck_window() -> std::time::Duration {
    #[cfg(test)]
    return std::time::Duration::from_millis(RECHECK_TEST_MS.with(|c| c.get()));
    #[cfg(not(test))]
    std::time::Duration::from_millis(RECHECK_MS)
}

/// How long a search that found nothing is trusted.
const MISS_LIFETIME: std::time::Duration = std::time::Duration::from_secs(2);

/// A stamp is not trusted until its file has stayed as it is for this long: a file changed twice
/// within the clock's tick has the same stamp both times. (FAT, exFAT and some network shares
/// keep modification times to 2 s; a change within that of the earlier one can go unseen there.)
#[cfg(not(test))]
const SETTLED: std::time::Duration = std::time::Duration::from_secs(1);
#[cfg(test)]
const SETTLED: std::time::Duration = std::time::Duration::from_millis(100);

fn lookups() -> &'static Mutex<HashMap<LookupKey, KeptLookup>> {
    static LOOKUPS: OnceLock<Mutex<HashMap<LookupKey, KeptLookup>>> = OnceLock::new();
    LOOKUPS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The answer of an earlier search for `key` (`Some(None)`: it found nothing) while every folder it
/// walked and the font file it chose are as they were: a font installed or removed changes its
/// folder's stamp, one written again its own. Costs a stat per folder and per chosen file, not a
/// walk of every font. The file check is asked by the read of the chosen file.
fn kept_lookup(key: &LookupKey) -> Option<(Option<FoundFace>, Option<FileStamp>)> {
    let (found, seen, until, checked) = {
        let l = lookups().lock().ok()?;
        let k = l.get(key)?;
        (k.found.clone(), k.seen.clone(), k.until, k.checked)
    };
    let now = std::time::Instant::now();
    let stamp_of = |seen: &[(PathBuf, Option<FileStamp>)]| {
        let chosen = &found.as_ref()?.0;
        seen.iter().find(|(p, _)| p == chosen).and_then(|(_, stamp)| *stamp)
    };
    if until.is_none_or(|u| now <= u) && now.duration_since(checked) < recheck_window() {
        return Some((found.clone(), stamp_of(&seen)));
    }
    let now_seen: Vec<(PathBuf, Option<FileStamp>)> = seen.iter().map(|(path, _)| (path.clone(), file_stamp(path))).collect();
    if until.is_some_and(|u| now > u) || now_seen != seen {
        if let Ok(mut l) = lookups().lock() {
            l.remove(key);
        }
        return None;
    }
    if let Ok(mut l) = lookups().lock()
        && let Some(k) = l.get_mut(key)
    {
        k.checked = now;
    }
    Some((found.clone(), stamp_of(&now_seen)))
}

/// Keeps what `search` found, unless it can not be trusted later: the file check refused a file or a
/// font could not be read (the answer depends on who asks, or on a file still being copied), or a
/// stamp is too fresh to tell a later change from this one. The stamps are those taken before each
/// folder was listed and each font read, so a change made during a long walk is seen by the next lookup.
fn keep_lookup(key: LookupKey, search: &Search) {
    if search.uncertain {
        return;
    }
    let now = std::time::SystemTime::now();
    for (_, stamp) in &search.stamped {
        if let Some((_, modified)) = stamp
            && !modified.is_some_and(|m| now.duration_since(m).is_ok_and(|age| age >= SETTLED))
        {
            return;
        }
    }
    let until = search.found.is_none().then(|| std::time::Instant::now() + MISS_LIFETIME);
    if let Ok(mut l) = lookups().lock() {
        if l.len() >= MAX_KEPT_LOOKUPS && !l.contains_key(&key) {
            l.clear();
        }
        l.insert(key, KeptLookup { found: search.found.clone(), seen: search.stamped.clone(), checked: search.started, until });
    }
}

/// What a walk of the font folders found for a name.
struct Search {
    found: Option<FoundFace>,
    /// When the walk began: the stamps date from then, not from its end.
    started: std::time::Instant,
    /// What the answer depends on, with each stamp as it was before the folder was listed or the
    /// font read: the folders walked, the font chosen, and the files no name could be taken from
    /// (not fonts, or still being written).
    stamped: Vec<(PathBuf, Option<FileStamp>)>,
    /// The file check refused a file, or a font could not be read.
    uncertain: bool,
}

/// The installed face of `want` (a normalized name) nearest to the style, walking `dirs`.
fn search_style(dirs: &[PathBuf], want: &str, bold: bool, italic: bool) -> Search {
    let started = std::time::Instant::now();
    let (mut stamped, mut refused) = (Vec::new(), false);
    let files = font_files_scan(dirs, check_font_file, Path::is_file, &mut stamped, &mut refused);
    // Files whose name resembles the family come first (arial.ttf for Arial, times.ttf for
    // Times New Roman): most lookups end there without opening every installed font.
    let (likely, rest): (Vec<&PathBuf>, Vec<&PathBuf>) = files.iter().partition(|p| {
        let stem = p.file_stem().map(|s| normalize(&s.to_string_lossy())).unwrap_or_default();
        stem.len() >= 3 && (stem.contains(want) || want.contains(&stem))
    });
    // The score; between faces of one file that score alike, the weight nearer the style's (of
    // two bold faces, Bold before Black). Across files the first found stays, so that a font in
    // an earlier folder is not passed over.
    let target: u16 = if bold { 700 } else { 400 };
    let mut best: Option<((u32, Reverse<u16>), PathBuf, u32, bool, bool, Option<FileStamp>)> = None;
    for group in [likely, rest] {
        for path in group {
            let Names { faces: names, readable, stamp } = face_names_read(path);
            if !readable {
                refused = true;
            }
            if names.is_empty() {
                stamped.push((path.clone(), stamp));
            }
            for face in names.iter() {
                let score = face.score(want, bold, italic);
                let rank = (score, Reverse(face.weight.abs_diff(target)));
                if score > 0 && best.as_ref().is_none_or(|b| score > b.0.0 || (rank > b.0 && b.1 == *path)) {
                    best = Some((rank, path.clone(), face.index, face.bold, face.italic, stamp));
                }
            }
            if best.as_ref().is_some_and(|b| b.0.0 >= FULL_NAME_SCORE) {
                break;
            }
        }
        // Search other filenames until every requested style is satisfied.
        if best.as_ref().is_some_and(|b| (!bold || b.3) && (!italic || b.4)) {
            break;
        }
    }
    let found = best.map(|(_, path, index, b, i, stamp)| {
        stamped.push((path.clone(), stamp));
        (path, index, b, i)
    });
    Search { found, started, stamped, uncertain: refused }
}

/// An installed font family and its preferred upright regular face on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledFamily {
    pub name: String,
    pub path: PathBuf,
    pub index: u32,
    other_names: names::OtherNames,
}

impl InstalledFamily {
    /// What the font calls its family in the app's `language` (a tag such as `ja` or `zh-TW`).
    /// `name` when it has no name of its own there; that is also the one to save in a design.
    pub fn name_in(&self, language: &str) -> &str {
        self.other_names.in_language(language).unwrap_or(&self.name)
    }

    /// Does one of the font's names, in any language, hold `query`? Case makes no difference.
    pub fn is_called(&self, query: &str) -> bool {
        let query = query.to_lowercase();
        self.name.to_lowercase().contains(&query) || self.other_names.contain(&query)
    }
}

/// The family names of the installed fonts, for choosing one by name: sorted, without repeats
/// and without the built-in family. Only each file's name table is read.
pub fn installed_families() -> Vec<String> {
    families_in(&font_dirs())
}

/// The installed font families together with each family's preferred upright regular face on disk.
pub fn installed_family_faces() -> Vec<InstalledFamily> {
    family_faces_in(&font_dirs())
}

/// The family names of the fonts under `dirs` (see [`installed_families`]).
pub fn families_in(dirs: &[PathBuf]) -> Vec<String> {
    family_faces_in(dirs).into_iter().map(|family| family.name).collect()
}

/// The installed font families under `dirs` with each family's preferred upright regular face.
/// Reads only small metadata tables (`name`, `head`, `OS/2`, `post` header) from each font file.
pub fn family_faces_in(dirs: &[PathBuf]) -> Vec<InstalledFamily> {
    let builtin = normalize(DEFAULT_FONT_FAMILY);
    let mut best: HashMap<String, (RegularRank, InstalledFamily)> = HashMap::new();
    for path in font_files(dirs) {
        if fallback::placeholder(&path) {
            continue;
        }
        for candidate in file_family_faces(&path) {
            let key = normalize(&candidate.name);
            // Names starting with a dot are a system's private fonts.
            if key.is_empty() || key == builtin || candidate.name.starts_with('.') || check_family(&candidate.name).is_err() {
                continue;
            }
            let entry = InstalledFamily { name: candidate.name, path: path.clone(), index: candidate.index, other_names: candidate.other_names };
            match best.get_mut(&key) {
                Some((rank, current)) if candidate.rank < *rank => {
                    *rank = candidate.rank;
                    *current = entry;
                }
                None => {
                    best.insert(key, (candidate.rank, entry));
                }
                Some(_) => {}
            }
        }
    }
    let mut out: Vec<InstalledFamily> = best.into_values().map(|(_, family)| family).collect();
    out.sort_by_cached_key(|f| f.name.to_lowercase());
    out
}

/// Preference order for choosing a family's representative upright regular face:
/// upright before italic/oblique, non-bold before bold, nearest weight to 400, nearest width to 5 (Normal).
type RegularRank = (bool, bool, u16, u16);

struct FamilyFaceCandidate {
    name: String,
    index: u32,
    rank: RegularRank,
    other_names: names::OtherNames,
}

/// Largest name table read when listing families.
const MAX_NAME_TABLE: u32 = 1 << 20;
/// Largest `cmap` table read during preview pre-filtering.
const MAX_PREVIEW_CMAP: u32 = 8 << 20;

/// The family name and regular-upright rank of each outline face of a font file, from small metadata tables alone.
fn file_family_faces(path: &Path) -> Vec<FamilyFaceCandidate> {
    use std::io::{Read, Seek, SeekFrom};
    if check_font_file(path).is_err() {
        return Vec::new();
    }
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    let mut read_at = |offset: u64, len: usize| -> Option<Vec<u8>> {
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0; len];
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let be16 = |b: &[u8], at: usize| b.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let Some(head) = read_at(0, 12) else { return Vec::new() };
    let faces: Vec<u32> = if head.starts_with(b"ttcf") {
        let count = be32(&head, 8).unwrap_or(0).min(64) as usize;
        read_at(12, count * 4).map(|b| (0..count).filter_map(|i| be32(&b, i * 4)).collect()).unwrap_or_default()
    } else {
        vec![0]
    };
    let mut out = Vec::new();
    for (index, face_offset) in (0u32..).zip(faces) {
        let Some(dir) = read_at(u64::from(face_offset), 12) else { continue };
        let tables = usize::from(be16(&dir, 4).unwrap_or(0).min(512));
        let Some(records) = read_at(u64::from(face_offset) + 12, tables * 16) else { continue };
        let find_table = |want: &[u8; 4]| -> Option<(u32, u32)> {
            let record = (0..tables).map(|i| i * 16).find(|&r| records.get(r..r + 4) == Some(want))?;
            Some((be32(&records, record + 8)?, be32(&records, record + 12)?))
        };
        let outlines = find_table(b"glyf").or_else(|| find_table(b"CFF ")).or_else(|| find_table(b"CFF2")).is_some();
        if !outlines {
            continue;
        }
        let Some((name_off, name_len)) = find_table(b"name") else { continue };
        if name_len == 0 || name_len > MAX_NAME_TABLE {
            continue;
        }
        let Some(name_bytes) = read_at(u64::from(name_off), name_len as usize) else { continue };
        let Some(table) = ttf_parser::name::Table::parse(&name_bytes) else { continue };
        let Some(name) = family_name(&table) else { continue };
        let other_names = names::OtherNames::read(&table, &name);
        let head_bytes = find_table(b"head").and_then(|(off, len)| read_at(u64::from(off), len.min(54) as usize));
        let os2_bytes = find_table(b"OS/2").and_then(|(off, len)| read_at(u64::from(off), len.min(108) as usize));
        let post_bytes = find_table(b"post").and_then(|(off, len)| read_at(u64::from(off), len.min(16) as usize));
        let mac_style = head_bytes.as_deref().and_then(|b| be16(b, 44)).unwrap_or(0);
        let weight = os2_bytes.as_deref().and_then(|b| be16(b, 4)).filter(|&w| w > 0).unwrap_or(400);
        let width = os2_bytes.as_deref().and_then(|b| be16(b, 6)).filter(|&w| w > 0).unwrap_or(5);
        let fs_selection = os2_bytes.as_deref().and_then(|b| be16(b, 62)).unwrap_or(0);
        let italic_angle = post_bytes.as_deref().and_then(|b| be32(b, 4)).unwrap_or(0);
        // `fsSelection`: bit 0 = ITALIC, bit 5 = BOLD, bit 9 = OBLIQUE.
        // `macStyle`: bit 0 = Bold, bit 1 = Italic.
        let is_italic = (fs_selection & 0x0201 != 0) || (mac_style & 0x0002 != 0) || italic_angle != 0;
        let is_bold = (fs_selection & 0x0020 != 0) || (mac_style & 0x0001 != 0);
        let rank = (is_italic, is_bold, weight.abs_diff(400), width.abs_diff(5));
        out.push(FamilyFaceCandidate { name, index, rank, other_names });
    }
    out
}

/// Whether raw `OS/2` table bytes mark the face as pictorial or symbol-only.
fn os2_is_symbol_only(os2: &[u8]) -> bool {
    let be16 = |at: usize| os2.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
    let be32 = |at: usize| os2.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    // PANOSE bFamilyType == 5 (Pictorial).
    if os2.get(32) == Some(&5) {
        return true;
    }
    // sFamilyClass high byte == 12 (Symbolic).
    if be16(30).is_some_and(|class| (class >> 8) == 12) {
        return true;
    }
    // Version >= 1: ulCodePageRange1 == 0x8000_0000 (Symbol-only; Latin-1 and other codepages unset).
    if be16(0).is_some_and(|version| version >= 1) && be32(78) == Some(0x8000_0000) {
        return true;
    }
    false
}

/// Whether `cmap` has a Windows Symbol subtable (`(Windows, 0)`), covers every non-whitespace
/// character of `sample` through Unicode subtables, and does not collapse distinct characters
/// onto one glyph.
fn cmap_supports_preview(cmap: &ttf_parser::cmap::Table<'_>, sample: &str) -> bool {
    if cmap.subtables.into_iter().any(|s| s.platform_id == ttf_parser::PlatformId::Windows && s.encoding_id == 0) {
        return false;
    }
    let mut first_char: Option<char> = None;
    let mut first_gid: Option<u16> = None;
    let mut distinct_chars = false;
    let mut distinct_gids = false;
    for ch in sample.chars().filter(|c| !c.is_whitespace()) {
        let gid = cmap.subtables.into_iter().filter(|s| s.is_unicode()).find_map(|s| s.glyph_index(u32::from(ch)).filter(|g| g.0 != 0));
        let Some(gid) = gid else { return false };
        match (first_char, first_gid) {
            (None, _) => {
                first_char = Some(ch);
                first_gid = Some(gid.0);
            }
            (Some(fc), Some(fg)) => {
                if ch != fc {
                    distinct_chars = true;
                }
                if gid.0 != fg {
                    distinct_gids = true;
                }
            }
            _ => {}
        }
    }
    first_char.is_some() && (!distinct_chars || distinct_gids)
}

/// Whether `data` at `index` is a readable, non-symbol outline face whose Unicode character map
/// covers every non-whitespace character of `sample` with non-empty outlines.
pub fn face_suitable_for_preview(data: &[u8], index: u32, sample: &str) -> bool {
    let Ok(face) = ttf_parser::Face::parse(data, index) else { return false };
    let tables = face.tables();
    if tables.glyf.is_none() && tables.cff.is_none() && tables.cff2.is_none() {
        return false;
    }
    if face.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2")).is_some_and(os2_is_symbol_only) {
        return false;
    }
    let Some(cmap) = tables.cmap else { return false };
    if !cmap_supports_preview(&cmap, sample) {
        return false;
    }
    for ch in sample.chars().filter(|c| !c.is_whitespace()) {
        let Some(gid) = face.glyph_index(ch).filter(|g| g.0 != 0) else { return false };
        let Some(bbox) = face.glyph_bounding_box(gid) else { return false };
        if bbox.x_max <= bbox.x_min || bbox.y_max <= bbox.y_min {
            return false;
        }
    }
    true
}

/// Reads a font file for dropdown preview if it passes the file policy check, stays within
/// `max_bytes`, and passes a cheap table-level check (`OS/2` + `cmap`) before loading full outlines.
/// Returns `None` for symbol-only, non-covering, oversized, or unreadable fonts.
pub fn preview_font_bytes(path: &Path, index: u32, sample: &str, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    if fallback::placeholder(path) || check_font_file(path).is_err() {
        return None;
    }
    let limit = max_bytes.min(MAX_FONT_BYTES);
    let len = std::fs::metadata(path).ok()?.len();
    if len == 0 || len > limit {
        return None;
    }
    // Stage 1: inspect only the target face's table directory, `OS/2`, and `cmap` so symbol or
    // non-Latin fonts are rejected without reading megabytes of outlines.
    {
        let mut file = std::fs::File::open(path).ok()?;
        let mut read_at = |offset: u64, size: usize| -> Option<Vec<u8>> {
            file.seek(SeekFrom::Start(offset)).ok()?;
            let mut buf = vec![0; size];
            file.read_exact(&mut buf).ok()?;
            Some(buf)
        };
        let be16 = |b: &[u8], at: usize| b.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
        let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
        let head = read_at(0, 12)?;
        let face_offset = if head.starts_with(b"ttcf") {
            let count = be32(&head, 8)?.min(64);
            if index >= count {
                return None;
            }
            let offsets = read_at(12, count as usize * 4)?;
            be32(&offsets, index as usize * 4)?
        } else if index == 0 {
            0
        } else {
            return None;
        };
        let dir = read_at(u64::from(face_offset), 12)?;
        let tables = usize::from(be16(&dir, 4)?.min(512));
        let records = read_at(u64::from(face_offset) + 12, tables * 16)?;
        let find_table = |want: &[u8; 4]| -> Option<(u32, u32)> {
            let record = (0..tables).map(|i| i * 16).find(|&r| records.get(r..r + 4) == Some(want))?;
            Some((be32(&records, record + 8)?, be32(&records, record + 12)?))
        };
        find_table(b"glyf").or_else(|| find_table(b"CFF ")).or_else(|| find_table(b"CFF2"))?;
        if let Some((off, size)) = find_table(b"OS/2")
            && let Some(os2) = read_at(u64::from(off), size.min(108) as usize)
            && os2_is_symbol_only(&os2)
        {
            return None;
        }
        let (cmap_off, cmap_len) = find_table(b"cmap")?;
        if cmap_len == 0 || cmap_len > MAX_PREVIEW_CMAP {
            return None;
        }
        let cmap_bytes = read_at(u64::from(cmap_off), cmap_len as usize)?;
        let cmap = ttf_parser::cmap::Table::parse(&cmap_bytes)?;
        if !cmap_supports_preview(&cmap, sample) {
            return None;
        }
    }
    // Stage 2: bounded full read + full outline bounding-box verification.
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(len.min(limit) as usize);
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit || !face_suitable_for_preview(&bytes, index, sample) {
        return None;
    }
    Some(bytes)
}

/// One table of one face of a font file, and what its table directory says of the face.
struct FaceTable {
    index: u32,
    /// Whether it has outlines to fill: a bitmap or colour-only face has none.
    outlines: bool,
    /// The table: None when the face has none, or one over the size asked for.
    table: Option<Vec<u8>>,
}

/// One table of each face of a font file: the file's table directory says where they are, so a
/// large font costs a few small reads, not its whole size.
fn face_tables(path: &Path, tag: &[u8; 4], largest: u32) -> Vec<FaceTable> {
    use std::io::{Read, Seek, SeekFrom};
    if check_font_file(path).is_err() {
        return Vec::new();
    }
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    let mut read_at = |offset: u64, len: usize| -> Option<Vec<u8>> {
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0; len];
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let be16 = |b: &[u8], at: usize| b.get(at..at + 2).and_then(|s| s.try_into().ok()).map(u16::from_be_bytes);
    let be32 = |b: &[u8], at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_be_bytes);
    let Some(head) = read_at(0, 12) else { return Vec::new() };
    let faces: Vec<u32> = if head.starts_with(b"ttcf") {
        let count = be32(&head, 8).unwrap_or(0).min(64) as usize;
        read_at(12, count * 4).map(|b| (0..count).filter_map(|i| be32(&b, i * 4)).collect()).unwrap_or_default()
    } else {
        vec![0]
    };
    let mut out = Vec::new();
    for (index, face) in (0u32..).zip(faces) {
        let Some(dir) = read_at(u64::from(face), 12) else { continue };
        let tables = usize::from(be16(&dir, 4).unwrap_or(0).min(512));
        let Some(records) = read_at(u64::from(face) + 12, tables * 16) else { continue };
        let has = |want: &[u8; 4]| (0..tables).map(|i| i * 16).find(|&r| records.get(r..r + 4) == Some(want));
        let outlines = has(b"glyf").or_else(|| has(b"CFF ")).or_else(|| has(b"CFF2")).is_some();
        let table = has(tag).and_then(|record| {
            let (offset, len) = (be32(&records, record + 8)?, be32(&records, record + 12)?);
            if len == 0 || len > largest {
                return None;
            }
            read_at(u64::from(offset), len as usize)
        });
        out.push(FaceTable { index, outlines, table });
    }
    out
}

/// The face `index` of the font file at `path`, for a font found by searching.
pub(crate) fn face_at(path: &Path, index: u32) -> Option<FontData> {
    let bytes = fallback::web_font_at(path).map_or_else(|| read_font(path).ok(), Some)?;
    Some(FontData { bytes: FontBytes::File(path.to_path_buf(), bytes), index, weight: None, heavier: false })
}

/// The family name of a face.
pub(crate) fn face_family(data: &FontData) -> Option<String> {
    let face = ttf_parser::Face::parse(data.bytes(), data.index).ok()?;
    family_name(&face.tables().name?)
}

/// A face's family name as people know it: the English one when there is one.
fn family_name(table: &ttf_parser::name::Table) -> Option<String> {
    use ttf_parser::name_id;
    let mut best: Option<(u8, String)> = None;
    for name in table.names {
        let rank = match name.name_id {
            name_id::FAMILY => 2,
            name_id::TYPOGRAPHIC_FAMILY => 0,
            _ => continue,
        } + u8::from(name.language() == ttf_parser::Language::English_UnitedStates);
        let Some(text) = name.to_string() else { continue };
        let text = text.trim().to_string();
        if !text.is_empty() && best.as_ref().is_none_or(|(b, _)| rank > *b) {
            best = Some((rank, text));
        }
    }
    best.map(|(_, name)| name)
}

/// The names of one face of a font file (normalised), for matching.
struct FaceNames {
    index: u32,
    bold: bool,
    italic: bool,
    weight: u16,
    names: Vec<(u16, String)>,
}

/// A face named by its full or PostScript name: that face, whatever the style asked for.
const FULL_NAME_SCORE: u32 = 80;

impl FaceNames {
    /// How well the face answers to a (normalised) name in a style: its full or PostScript
    /// name in that style, else its family's face of that style, else (lower) another face of
    /// the family, bold matching first, else its full name in another style (a regular face's
    /// full name is often the family's: "Arial" is not the bold Arial); 0 no match. Of two faces
    /// in one style, the one whose own family it is comes first: Arial Narrow Bold gives "Arial"
    /// too, as the typographic family it is a width of (#36607).
    fn score(&self, want: &str, bold: bool, italic: bool) -> u32 {
        use ttf_parser::name_id;
        let style = if self.bold == bold && self.italic == italic {
            60
        } else {
            40 + 4 * u32::from(self.bold == bold) + 2 * u32::from(self.italic == italic)
        };
        self.names
            .iter()
            .filter(|(_, n)| n == want)
            .map(|(id, _)| match *id {
                name_id::FULL_NAME | name_id::POST_SCRIPT_NAME if self.bold == bold && self.italic == italic => FULL_NAME_SCORE,
                name_id::FULL_NAME | name_id::POST_SCRIPT_NAME => 10,
                name_id::FAMILY => style + 1,
                name_id::TYPOGRAPHIC_FAMILY => style,
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }
}

/// What a font file read once is kept against: its length and when it last changed. A file
/// written since (a copy that was still being written when it was read, a font replaced by
/// another) no longer matches and is read again, as the HDR file cache keys its files.
type FileStamp = (u64, Option<std::time::SystemTime>);

/// The [`FileStamp`] of the file at `path`; `None` when the disk cannot say (nothing is kept then).
fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// The faces' names of a font file, read once per process while the file stays the same (a
/// lookup that finds nothing reads every installed font once, not on every try).
fn face_names(path: &Path) -> Arc<Vec<FaceNames>> {
    face_names_read(path).faces
}

/// What [`face_names_read`] found out about a file.
struct Names {
    faces: Arc<Vec<FaceNames>>,
    /// The file could be asked about and read (not refused by the check, not unreadable).
    readable: bool,
    /// The file's stamp as it was before it was read.
    stamp: Option<FileStamp>,
}

/// [`face_names`], and whether the file could be asked about and read: when not, the names are
/// empty and nothing is kept.
fn face_names_read(path: &Path) -> Names {
    if check_font_file(path).is_err() {
        return Names { faces: Arc::new(Vec::new()), readable: false, stamp: None };
    }
    static NAMES: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, Arc<Vec<FaceNames>>)>>> = OnceLock::new();
    let cache = NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    let stamp = file_stamp(path);
    if let Some(stamp) = stamp
        && let Ok(c) = cache.lock()
        && let Some((kept, n)) = c.get(path)
        && *kept == stamp
    {
        return Names { faces: n.clone(), readable: true, stamp: Some(stamp) };
    }
    let mut faces = Vec::new();
    let read = read_file(path);
    // A file that can't be read now is not kept as nameless: its stamp may be the same when it
    // can be read again (permission given back), so the next lookup must try it.
    let readable = read.is_ok();
    if let Ok(bytes) = read {
        let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(64);
        for index in 0..count {
            let Ok(face) = ttf_parser::Face::parse(&bytes, index) else { continue };
            let names = face
                .names()
                .into_iter()
                .filter_map(|n| {
                    let text = match n.to_string() {
                        Some(t) => t,
                        // Macintosh Roman names: their ASCII part.
                        None if n.platform_id == ttf_parser::PlatformId::Macintosh => {
                            n.name.iter().filter(|b| b.is_ascii()).map(|b| *b as char).collect()
                        }
                        None => return None,
                    };
                    Some((n.name_id, normalize(&text)))
                })
                .collect();
            let (bold, italic, weight) = (marks_bold(&face), face.is_italic() || face.is_oblique(), face.weight().to_number());
            faces.push(FaceNames { index, bold, italic, weight, names });
        }
    }
    let faces = Arc::new(faces);
    if readable
        && let Some(stamp) = stamp
        && let Ok(mut c) = cache.lock()
        && (c.len() < MAX_FONT_FILES || c.contains_key(path))
    {
        c.insert(path.to_path_buf(), (stamp, faces.clone()));
    }
    Names { faces, readable, stamp }
}

/// Lower-case letters and digits only: "DejaVu_Sans", "Dejavu Sans" and "dejavu-sans" are one name.
pub(crate) fn normalize(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// `name` as a font family: empty (the built-in font) or a family's name, never a file. Drawings
/// name fonts by family, so they travel: the same name finds the font on another computer.
pub fn check_family(name: &str) -> Result<()> {
    if name.len() > MAX_FONT_NAME || name.chars().any(char::is_control) {
        return Err(SketchError::Invalid("a font family's name is at most 1024 bytes on one line".into()));
    }
    if is_path(name.trim()) {
        return Err(SketchError::Invalid(format!("`{name}` is a file: drawings name fonts by family, so they travel")));
    }
    Ok(())
}

fn is_path(name: &str) -> bool {
    name.contains('/') || name.contains('\\') || has_font_extension(name)
}

fn has_font_extension(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".ttf", ".otf", ".ttc", ".otc"].iter().any(|e| lower.ends_with(e))
}

/// `~` at the start and `%VAR%` replaced from the environment.
fn expand(name: &str) -> PathBuf {
    let mut s = name.to_string();
    if let Some(rest) = s.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\'))
        && let Some(home) = home()
    {
        s = format!("{}{rest}", home.display());
    }
    let mut out = String::new();
    let mut rest = s.as_str();
    while let Some((head, tail)) = rest.split_once('%') {
        out.push_str(head);
        match tail.split_once('%') {
            // A variable that is not set stays as written.
            Some((var, after)) if !var.is_empty() && !var.contains(['=', '\0']) => {
                match std::env::var(var) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(var);
                        out.push('%');
                    }
                }
                rest = after;
            }
            _ => {
                out.push('%');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    PathBuf::from(out)
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

/// The font folders named by `SOLIDCRAFT_FONT_DIRS` (a path list), or else by the single folder
/// in `CRAFT_FONTS_DIR` (the craft-fonts pack).
pub fn font_override_dirs() -> Vec<PathBuf> {
    override_dirs(std::env::var_os("SOLIDCRAFT_FONT_DIRS"), std::env::var_os("CRAFT_FONTS_DIR"))
}

fn override_dirs(dirs: Option<std::ffi::OsString>, pack: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    match (dirs, pack) {
        (Some(dirs), _) => std::env::split_paths(&dirs).collect(),
        (None, Some(pack)) => vec![PathBuf::from(pack)],
        (None, None) => Vec::new(),
    }
}

/// The folders and system-registered files searched for installed fonts, in order: none in the browser, which has only the
/// font the web app fetches ([`fallback::provide_web_font`]).
pub fn font_dirs() -> Vec<PathBuf> {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut dirs = font_folders();
    #[cfg(windows)]
    dirs.extend(registry_font_files().iter().cloned());
    dirs
}

/// The places of [`font_dirs`] without the single files the system registers: what an agent's
/// font reads may use, cheap to ask for on every read.
pub fn font_folders() -> Vec<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let mut dirs = font_override_dirs();
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    if cfg!(windows) {
        dirs.push(env("WINDIR").or_else(|| env("SystemRoot")).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("Fonts"));
        if let Some(local) = env("LOCALAPPDATA") {
            dirs.push(local.join("Microsoft").join("Windows").join("Fonts"));
        }
    } else if cfg!(target_os = "macos") {
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Some(h) = home() {
            dirs.push(h.join("Library").join("Fonts"));
        }
    } else {
        if let Some(d) = env("XDG_DATA_HOME") {
            dirs.push(d.join("fonts"));
        }
        if let Some(h) = home() {
            dirs.push(h.join(".local").join("share").join("fonts"));
            dirs.push(h.join(".fonts"));
        }
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        dirs.push(PathBuf::from("/usr/share/fonts"));
        #[cfg(target_os = "linux")]
        {
            dirs.push(PathBuf::from("/run/host/fonts"));
            dirs.push(PathBuf::from("/run/host/user-fonts"));
            dirs.push(fontconfig_source());
        }
    }
    dirs
}

/// Expand the system registration only when enumerating files. The search locations also
/// form the cache key for each missing character on a drawing.
#[cfg(target_os = "linux")]
fn fontconfig_source() -> PathBuf {
    std::env::var_os("FONTCONFIG_FILE").filter(|file| !file.is_empty()).map_or_else(|| PathBuf::from("/etc/fonts/fonts.conf"), PathBuf::from)
}

/// Fontconfig can register individual files outside the usual folders, including Nix store packages.
#[cfg(target_os = "linux")]
fn fontconfig_files() -> &'static [PathBuf] {
    use std::collections::BTreeSet;
    use std::io::{BufReader, Read};
    use std::os::unix::ffi::OsStringExt;
    use std::process::{Command, Stdio};

    static FILES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FILES.get_or_init(|| {
        let Ok(mut child) = Command::new("fc-list")
            .args(["--format", r#"%{file|cescape}""#, ":", "file"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Vec::new();
        };
        let mut files = BTreeSet::new();
        let mut truncated = false;
        if let Some(stdout) = child.stdout.take() {
            // Fontconfig escapes quotes and backslashes in each path. Only the unescaped
            // quote ends a record, so a Linux file name can contain a newline.
            let mut bytes = BufReader::new(stdout).bytes();
            let mut path = Vec::new();
            let mut records = 0;
            while let Some(Ok(byte)) = bytes.next() {
                match byte {
                    b'"' => {
                        let file = PathBuf::from(std::ffi::OsString::from_vec(std::mem::take(&mut path)));
                        if file.is_absolute() && has_font_extension(&file.to_string_lossy()) {
                            files.insert(file);
                        }
                        records += 1;
                    }
                    b'\\' => match bytes.next() {
                        Some(Ok(escaped)) => path.push(escaped),
                        _ => break,
                    },
                    _ => path.push(byte),
                }
                if records == MAX_FONT_FILES || path.len() > MAX_FONT_PATH {
                    truncated = true;
                    break;
                }
            }
        }
        if truncated {
            let _ = child.kill();
        }
        if !child.wait().is_ok_and(|status| status.success() || truncated) {
            return Vec::new();
        }
        files.into_iter().collect()
    })
}

/// Interpret Windows registry text without relying on the host platform's path syntax, so the
/// mapping is testable on every platform. Relative values are file names in Windows' Fonts
/// folder; rooted drive paths and UNC files keep their location. Never traverse a relative path.
#[cfg(any(windows, test))]
fn registry_font_path(value: &str, fonts: &Path) -> Option<PathBuf> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_FONT_NAME || value.chars().any(char::is_control) || !has_font_extension(value) {
        return None;
    }
    let drive = value.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && value.as_bytes().get(1) == Some(&b':')
        && value.as_bytes().get(2).is_some_and(|b| matches!(b, b'/' | b'\\'));
    if drive || value.starts_with(r"\\") || value.starts_with("//") {
        Some(PathBuf::from(value))
    } else if !value.contains(['/', '\\', ':']) {
        Some(fonts.join(value))
    } else {
        None
    }
}

#[cfg(windows)]
fn registry_font_files() -> &'static [PathBuf] {
    static FILES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    FILES.get_or_init(read_registry_font_files)
}

#[cfg(windows)]
fn read_registry_font_files() -> Vec<PathBuf> {
    use winreg::{
        RegKey,
        enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        types::FromRegValue,
    };
    let fonts = std::env::var_os("WINDIR")
        .or_else(|| std::env::var_os("SystemRoot"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts");
    let mut files = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Ok(key) = RegKey::predef(root).open_subkey(r"Software\Microsoft\Windows NT\CurrentVersion\Fonts") else { continue };
        for (_, value) in key.enum_values().take(MAX_FONT_FILES).flatten() {
            let Ok(value) = String::from_reg_value(&value) else { continue };
            if let Some(path) = registry_font_path(&value, &fonts) {
                files.push(path);
                if files.len() >= MAX_FONT_FILES {
                    break;
                }
            }
        }
        if files.len() >= MAX_FONT_FILES {
            break;
        }
    }
    files.sort();
    files.dedup();
    files
}

#[cfg(test)]
thread_local! {
    /// Folder walks this thread has made (tests: a repeated lookup walks none).
    static DIR_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static WALK_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `hook` once, right after the next folder this thread walks has been read to its end (tests: a change
/// made while a long walk goes on).
#[cfg(test)]
pub(crate) fn on_walk(hook: impl FnOnce() + 'static) {
    WALK_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
}

/// Folder walks this thread has made so far.
#[cfg(test)]
pub(crate) fn dir_walks() -> usize {
    DIR_WALKS.with(|c| c.get())
}

/// TrueType/OpenType files under `dirs`, including explicitly named registry files (bounded in depth and count): in `dirs`' order, and sorted
/// within each folder, so the result doesn't depend on how the system lists a folder.
fn font_files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    font_files_checked(dirs, check_font_file, Path::is_file)
}

fn font_files_checked(dirs: &[PathBuf], check: impl Fn(&Path) -> std::result::Result<(), String>, is_file: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    font_files_scan(dirs, check, is_file, &mut Vec::new(), &mut false)
}

/// [`font_files_checked`], also noting each folder walked in `visited` and whether
/// the check refused any (`refused`: the list then depends on who asked). Only folders are
/// noted: a single registered file is stamped when it is the one chosen.
fn font_files_scan(
    dirs: &[PathBuf],
    check: impl Fn(&Path) -> std::result::Result<(), String>,
    is_file: impl Fn(&Path) -> bool,
    visited: &mut Vec<(PathBuf, Option<FileStamp>)>,
    refused: &mut bool,
) -> Vec<PathBuf> {
    #[cfg(test)]
    DIR_WALKS.with(|c| c.set(c.get() + 1));
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<(PathBuf, usize)> = dirs.iter().rev().map(|d| (d.clone(), 0)).collect();
    #[cfg(target_os = "linux")]
    let config = fontconfig_source();
    while let Some((dir, depth)) = todo.pop() {
        #[cfg(target_os = "linux")]
        if depth == 0 && dir == config {
            let remaining = MAX_FONT_FILES - out.len();
            out.extend(
                fontconfig_files()
                    .iter()
                    .filter(|p| {
                        let allowed = check(p).is_ok();
                        *refused |= !allowed;
                        allowed && seen.insert((*p).clone())
                    })
                    .take(remaining)
                    .cloned(),
            );
            if out.len() == MAX_FONT_FILES {
                return out;
            }
            continue;
        }
        if check(&dir).is_err() {
            *refused = true;
            continue;
        }
        if is_file(&dir) {
            if has_font_extension(&dir.to_string_lossy()) && seen.insert(dir.clone()) {
                out.push(dir);
                if out.len() >= MAX_FONT_FILES {
                    return out;
                }
            }
            continue;
        }
        // Stamped before it is listed: a change made while the walk goes on shows at the next lookup.
        visited.push((dir.clone(), file_stamp(&dir)));
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let (mut files, mut sub) = (Vec::new(), Vec::new());
        for e in entries.flatten() {
            let path = e.path();
            if check(&path).is_err() {
                *refused = true;
                continue;
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if depth < MAX_DIR_DEPTH {
                    sub.push((path, depth + 1));
                }
            } else if has_font_extension(&path.to_string_lossy()) {
                files.push(path);
            }
        }
        #[cfg(test)]
        if let Some(hook) = WALK_HOOK.with(|h| h.borrow_mut().take()) {
            hook();
        }
        files.sort();
        for path in files {
            if !seen.insert(path.clone()) {
                continue;
            }
            out.push(path);
            if out.len() >= MAX_FONT_FILES {
                return out;
            }
        }
        sub.sort();
        todo.extend(sub.into_iter().rev());
    }
    out
}

fn check_font_file(path: &Path) -> std::result::Result<(), String> {
    FILE_CHECK.get().map_or(Ok(()), |check| check(path))
}

/// A font file's bytes (bounded in size).
fn read_file(path: &Path) -> std::result::Result<Vec<u8>, String> {
    check_font_file(path)?;
    if let Some(read) = FILE_READER.get() {
        return read(path, MAX_FONT_BYTES);
    }
    read_from_disk(path)
}

/// A font file's bytes from disk (bounded in size).
fn read_from_disk(path: &Path) -> std::result::Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a file".into());
    }
    if meta.len() > MAX_FONT_BYTES {
        return Err("the file is too large for a font".into());
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// A font file's bytes, from the cache when it was read before and has not changed since.
fn read_font(path: &Path) -> std::result::Result<Arc<Vec<u8>>, String> {
    read_font_stamped(path, None)
}

/// [`read_font`] for a file whose stamp the caller took a moment ago.
fn read_font_stamped(path: &Path, known: Option<FileStamp>) -> std::result::Result<Arc<Vec<u8>>, String> {
    check_font_file(path)?;
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, Arc<Vec<u8>>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let stamp = known.or_else(|| file_stamp(path));
    if let Some(stamp) = stamp
        && let Ok(c) = cache.lock()
        && let Some((kept, b)) = c.get(path)
        && *kept == stamp
    {
        return Ok(b.clone());
    }
    // Stamped again before the read when the caller's stamp is a moment old: the bytes are kept under
    // a stamp that is not newer than what was read.
    let stamp = if known.is_some() { file_stamp(path) } else { stamp };
    let bytes = Arc::new(read_file(path)?);
    if let Some(stamp) = stamp
        && let Ok(mut c) = cache.lock()
    {
        c.remove(path);
        if c.len() >= MAX_CACHED_FONTS || c.values().map(|(_, b)| b.len()).sum::<usize>() + bytes.len() > MAX_CACHED_BYTES {
            c.clear();
        }
        c.insert(path.to_path_buf(), (stamp, bytes.clone()));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_testkit::named_font;
    use ttf_parser::name_id;

    /// The browser has no font folders: a named font is not found, and nothing is searched or kept for it. The search reads the
    /// clock (`Instant::now`), which panics in the browser's `std`; here the kept answer it leaves is what shows it ran.
    #[test]
    fn a_font_searched_for_in_no_folders_is_not_found_without_a_search() {
        let name = "No Folders Test Sans";
        assert!(find_style_in(&[], name, false, false).unwrap().is_none());
        assert!(find_style_in(&[], name, true, true).unwrap().is_none());
        let kept = lookups().lock().unwrap();
        assert!(!kept.keys().any(|(_, kept_name, _, _)| *kept_name == normalize(name)), "a search ran for a font with no folders to look in");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn font_dirs_include_flatpak_host_fonts() {
        let dirs = font_dirs();
        for dir in ["/run/host/fonts", "/run/host/user-fonts"] {
            assert!(dirs.contains(&PathBuf::from(dir)), "missing {dir}");
        }
    }

    #[test]
    fn registry_font_values_map_to_absolute_files_or_the_fonts_folder() {
        let folder = Path::new("C:/Windows/Fonts");
        for (value, expected) in [
            ("celtic.ttf", "C:/Windows/Fonts/celtic.ttf"),
            ("D:/My Fonts/Celtic.otf", "D:/My Fonts/Celtic.otf"),
            (r"D:\My Fonts\Celtic.otf", r"D:\My Fonts\Celtic.otf"),
            (r"\\server\fonts\Celtic.ttc", r"\\server\fonts\Celtic.ttc"),
        ] {
            assert_eq!(registry_font_path(value, folder), Some(PathBuf::from(expected)), "{value}");
        }
        for value in ["", "not-a-font.txt", "../escape.ttf", r"relative\font.ttf", "C:relative.ttf", "bad\0.ttf"] {
            assert_eq!(registry_font_path(value, folder), None, "{value:?}");
        }
    }

    /// `SOLIDCRAFT_FONT_DIRS` wins and may list several folders; `CRAFT_FONTS_DIR` is the fallback.
    #[test]
    fn font_folders_from_the_environment() -> std::result::Result<(), std::env::JoinPathsError> {
        let list = std::env::join_paths(["/a", "/b"])?;
        assert_eq!(override_dirs(Some(list), Some("/pack".into())), vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(override_dirs(None, Some("/pack".into())), vec![PathBuf::from("/pack")]);
        assert!(override_dirs(None, None).is_empty());
        Ok(())
    }

    /// Files sort by their bytes within a folder, whatever order the system lists them in; a
    /// folder's files come before its subfolders', and `dirs`' order stands.
    /// A list's known files come row by row, each row's in its order: the order they are tried in.
    /// The Last Resort font maps every code point to a box naming its block, so the search for a
    /// font that has a character never takes it: on macOS it would "set" unassigned characters.
    #[test]
    fn the_last_resort_font_is_never_a_fallback() {
        for path in ["/System/Library/Fonts/LastResort.otf", "/usr/share/fonts/LastResort-Regular.ttf", "C:\\Fonts\\LastResortHE-Regular.ttf"] {
            assert!(fallback::placeholder(Path::new(path)), "{path}");
        }
        for path in ["/System/Library/Fonts/Supplemental/Arial Unicode.ttf", "/usr/share/fonts/NotoSans-Regular.ttf", "/fonts/Resort.ttf"] {
            assert!(!fallback::placeholder(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn candidate_files_keep_their_rows_and_their_order() {
        const ROWS: fallback::Candidates = &[("A", &["a1", "a2"]), ("B", &["b1"]), ("A", &["a3"])];
        assert_eq!(fallback::candidate_files(ROWS).collect::<Vec<_>>(), ["a1", "a2", "b1", "a3"]);
    }

    #[test]
    fn font_files_come_in_a_stable_order() {
        let root = std::env::temp_dir().join(format!("solidcraft-font-files-{}", std::process::id()));
        let (one, two) = (root.join("one"), root.join("two"));
        std::fs::create_dir_all(one.join("sub")).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let files = [one.join("B.ttf"), one.join("a.otf"), one.join("sub").join("A.ttf"), two.join("A.ttc")];
        for file in &files {
            std::fs::write(file, b"").unwrap();
        }
        std::fs::write(one.join("notes.txt"), b"").unwrap();
        let found = font_files(&[two.clone(), one.clone()]);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [files[3].clone(), files[0].clone(), files[1].clone(), files[2].clone()]);
    }

    /// A face of family "Arial" whose full name is `full`.
    fn face(full: &str, bold: bool, italic: bool) -> FaceNames {
        FaceNames {
            index: 0,
            bold,
            italic,
            weight: if bold { 700 } else { 400 },
            names: vec![(name_id::FAMILY, normalize("Arial")), (name_id::FULL_NAME, normalize(full))],
        }
    }

    /// A font file that could not be read once is read again: giving permission back changes
    /// neither its length nor its time, so an empty answer must not be kept under that stamp.
    #[cfg(unix)]
    #[test]
    fn names_of_a_font_file_that_could_not_be_read_are_not_kept() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("sc-font-unreadable-{}.ttf", std::process::id()));
        std::fs::write(&path, DEFAULT_FONT).unwrap();
        let mode = |m: u32| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        // Root reads it all the same: there is nothing to fail then.
        let unreadable = std::fs::read(&path).is_err();
        let before = face_names(&path).len();
        mode(0o644);
        let after = face_names(&path).len();
        let _ = std::fs::remove_file(&path);
        if unreadable {
            assert_eq!(before, 0);
        }
        assert_eq!(after, 1, "the file is read once it can be");
    }

    #[test]
    fn a_font_file_path_is_expanded_and_a_family_name_is_none() {
        assert_eq!(font_file_path(" /fonts/Foo-Bold.ttf "), Some(PathBuf::from("/fonts/Foo-Bold.ttf")));
        assert_eq!(font_file_path("Foo.otf"), Some(PathBuf::from("Foo.otf")));
        if let Some(home) = home() {
            assert_eq!(font_file_path("~/Foo.ttf"), Some(PathBuf::from(format!("{}/Foo.ttf", home.display()))));
        }
        assert_eq!(font_file_path("DejaVu Sans"), None);
        // A font file path may be longer than a font name, up to MAX_FONT_PATH.
        assert!(font_file_path(&format!("/{}.ttf", "a".repeat(MAX_FONT_NAME))).is_some());
        assert_eq!(font_file_path(&format!("/{}.ttf", "a".repeat(MAX_FONT_PATH))), None);
        assert_eq!(font_file_path(&"a".repeat(MAX_FONT_NAME + 1)), None);
    }

    /// #35442: in the browser a font file is in memory, not on disk; the reader the layer above
    /// sets reads it. Every other path still reads from disk, as the other tests expect.
    #[test]
    fn a_font_file_is_read_with_the_reader_set_for_it() {
        const KEPT: &str = "/upload/KeptInMemory.ttf";
        set_font_file_reader(|path, max| {
            if path != Path::new(KEPT) {
                return read_from_disk(path);
            }
            assert_eq!(max, MAX_FONT_BYTES, "the reader is given the font size cap");
            Ok(DEFAULT_FONT.to_vec())
        });
        assert!(!Path::new(KEPT).exists());
        let data = font_data(Some(KEPT)).unwrap();
        assert_eq!(data.path(), Some(Path::new(KEPT)));
        assert_eq!(data.bytes(), DEFAULT_FONT);
        let missing = font_data(Some("/upload/NotKept.ttf")).err().unwrap();
        assert!(missing.to_string().contains("font file `/upload/NotKept.ttf`"), "{missing}");
    }

    #[test]
    fn explicitly_named_liberation_sans_can_use_its_installed_bold_face() {
        // A temporary font fixture with the embedded family's names and a
        // bold style flag. Its outlines are immaterial to font selection.
        let root = std::env::temp_dir().join(format!("solidcraft-liberation-bold-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let regular_dir = root.join("regular");
        std::fs::create_dir_all(&regular_dir).unwrap();
        std::fs::write(regular_dir.join("LiberationSans-Regular.ttf"), DEFAULT_FONT).unwrap();
        let file = root.join("CustomBold.ttf");
        let mut bytes = DEFAULT_FONT.to_vec();
        let table_count = usize::from(u16::from_be_bytes(bytes[4..6].try_into().unwrap()));
        let os2 = (0..table_count).map(|i| 12 + 16 * i).find(|&i| bytes.get(i..i + 4) == Some(b"OS/2")).unwrap();
        let selection = u32::from_be_bytes(bytes[os2 + 8..os2 + 12].try_into().unwrap()) as usize + 62;
        let flags = (u16::from_be_bytes(bytes[selection..selection + 2].try_into().unwrap()) | (1 << 5)) & !(1 << 6);
        bytes[selection..selection + 2].copy_from_slice(&flags.to_be_bytes());
        assert!(ttf_parser::Face::parse(&bytes, 0).unwrap().is_bold());
        std::fs::write(&file, &bytes).unwrap();

        let dirs = || vec![regular_dir.clone(), root.clone()];
        let (data, slanted) = font_data_styled_in(Some("Liberation Sans"), true, false, dirs).unwrap();
        assert_eq!(data.path(), Some(file.as_path()));
        assert!(!slanted);
        assert!(ttf_parser::Face::parse(data.bytes(), data.index).unwrap().is_bold());
        assert!(font_data_styled_in(Some("Liberation Sans"), false, false, dirs).unwrap().0.path().is_none());
        for name in [None, Some(""), Some("  ")] {
            let (built_in, _) = font_data_styled_in(name, true, false, dirs).unwrap();
            assert!(built_in.path().is_none() && built_in.heavier);
        }
        assert!(!data.heavier);
        let (regular, _) = font_data_styled_in(Some("Liberation Sans"), true, false, || vec![regular_dir.clone()]).unwrap();
        assert!(regular.path().is_none() && regular.heavier);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn installed_bold_italic_searches_unrelated_filenames() {
        let root = std::env::temp_dir().join(format!("solidcraft-bold-italic-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut bytes = DEFAULT_FONT.to_vec();
        let table_count = usize::from(u16::from_be_bytes(bytes[4..6].try_into().unwrap()));
        let os2 = (0..table_count).map(|i| 12 + 16 * i).find(|&i| bytes.get(i..i + 4) == Some(b"OS/2")).unwrap();
        let selection = u32::from_be_bytes(bytes[os2 + 8..os2 + 12].try_into().unwrap()) as usize + 62;
        let flags = (u16::from_be_bytes(bytes[selection..selection + 2].try_into().unwrap()) | (1 << 5)) & !(1 << 6);
        bytes[selection..selection + 2].copy_from_slice(&flags.to_be_bytes());
        std::fs::write(root.join("LiberationSans-Bold.ttf"), &bytes).unwrap();
        bytes[selection..selection + 2].copy_from_slice(&(flags | 1).to_be_bytes());
        let italic_file = root.join("Unrelated.ttf");
        std::fs::write(&italic_file, &bytes).unwrap();
        {
            let (data, slanted) = font_data_styled_in(Some("Liberation Sans"), true, true, || vec![root.clone()]).unwrap();
            assert_eq!(data.path(), Some(italic_file.as_path()));
            assert!(!slanted);
            let face = ttf_parser::Face::parse(data.bytes(), data.index).unwrap();
            assert!(face.is_bold() && face.is_italic());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Arial Narrow's files give "Arial" as their typographic family, and the bold one comes
    /// before arialbd.ttf in the folder: bold Arial was set in Arial Narrow Bold (#36607).
    #[test]
    fn a_family_in_a_style_is_its_own_face_not_a_narrow_one_of_the_wider_family() {
        let root = std::env::temp_dir().join(format!("solidcraft-narrow-{}", std::process::id()));
        let (both, narrow_only) = (root.join("both"), root.join("narrow"));
        for dir in [&both, &narrow_only] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let styles = [("", false, false), ("Bold", true, false), ("Italic", false, true), ("Bold Italic", true, true)];
        let file = |family: &str, style: &str| format!("{family} {style}.ttf");
        for (style, bold, italic) in styles {
            let full = |family: &str| format!("{family} {style}").trim().to_string();
            let own = named_font(DEFAULT_FONT, &[(name_id::FAMILY, "Arial"), (name_id::FULL_NAME, &full("Arial"))], bold, italic).unwrap();
            let narrow_names =
                [(name_id::FAMILY, "Arial Narrow"), (name_id::FULL_NAME, &full("Arial Narrow")), (name_id::TYPOGRAPHIC_FAMILY, "Arial")];
            let narrow = named_font(DEFAULT_FONT, &narrow_names, bold, italic).unwrap();
            // Capitals sort before small letters, as ARIALNB.TTF does before arialbd.ttf.
            std::fs::write(both.join(file("arial", style)), own).unwrap();
            for dir in [&both, &narrow_only] {
                std::fs::write(dir.join(file("ARIALN", style)), &narrow).unwrap();
            }
        }
        let found = |dir: &PathBuf, family: &str, bold: bool, italic: bool| {
            let (data, face_bold, face_italic) = find_style_in(std::slice::from_ref(dir), family, bold, italic).unwrap().expect(family);
            assert_eq!((face_bold, face_italic), (bold, italic), "{family}");
            data.path().unwrap().file_name().unwrap().to_string_lossy().into_owned()
        };
        for (style, bold, italic) in styles {
            assert_eq!(found(&both, "Arial", bold, italic), file("arial", style));
            assert_eq!(found(&both, "Arial Narrow", bold, italic), file("ARIALN", style));
            // Without Arial itself, its narrow width still answers to the name.
            assert_eq!(found(&narrow_only, "Arial", bold, italic), file("ARIALN", style));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn installed_network_font_candidates_are_refused_before_probing() {
        let candidates = [PathBuf::from(r"\\server\fonts\Face.ttf"), PathBuf::from("//server/fonts/Face.ttf")];
        let checked = std::cell::RefCell::new(Vec::new());
        let files = font_files_checked(
            &candidates,
            |path| {
                checked.borrow_mut().push(path.to_path_buf());
                Err("network access refused".into())
            },
            |_| panic!("a refused candidate must never be probed"),
        );
        assert!(files.is_empty());
        assert_eq!(*checked.borrow(), candidates);
    }

    #[test]
    fn a_style_picks_its_face_even_when_the_regular_face_is_named_like_the_family() {
        // As installed: the regular face's full name is the family's own.
        let faces =
            [face("Arial", false, false), face("Arial Bold", true, false), face("Arial Italic", false, true), face("Arial Bold Italic", true, true)];
        let best = |bold: bool, italic: bool| {
            let scores: Vec<u32> = faces.iter().map(|f| f.score("arial", bold, italic)).collect();
            let top = scores.iter().copied().max().unwrap_or(0);
            faces.iter().zip(&scores).find(|(_, s)| **s == top).map(|(f, _)| (f.bold, f.italic))
        };
        for style in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(best(style.0, style.1), Some(style), "{style:?}");
        }
        // A full name still finds its face, whatever style is asked (it is the only one by that name).
        assert!(face("Arial Bold", true, false).score("arialbold", false, false) > 0);
        assert_eq!(face("Arial", false, false).score("times", false, false), 0);
    }

    #[test]
    fn a_suitcase_font_is_named_as_one_that_cant_be_read() {
        let root = std::env::temp_dir().join(format!("solidcraft-suitcase-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Microsoft")).unwrap();
        std::fs::write(root.join("Microsoft").join("Century Gothic"), b"").unwrap();
        std::fs::write(root.join("Other"), b"not empty").unwrap();
        let dirs = [root.clone()];
        let said = unknown_font(&dirs, "century gothic").to_string();
        assert!(said.contains("font suitcase") && said.contains("Century Gothic"), "{said}");
        for name in ["Other", "Garamond"] {
            let said = unknown_font(&dirs, name).to_string();
            assert!(said.contains("not an installed font family"), "{said}");
        }
        // A folder or a file the search for fonts may not look at stays unread here too.
        for refused in ["Microsoft", "Century Gothic"] {
            let check = |p: &Path| if p.ends_with(refused) { Err("no".to_string()) } else { Ok(()) };
            let said = unknown_font_checked(&dirs, "century gothic", check).to_string();
            assert!(said.contains("not an installed font family"), "{said}");
        }
        // Neither a folder nor a file that the search may not look at is looked at.
        for refused in [root.join("Microsoft"), root.join("Microsoft").join("Century Gothic")] {
            let check = |p: &Path| if p == refused { Err("refused".to_string()) } else { Ok(()) };
            let said = unknown_font_checked(&dirs, "century gothic", check).to_string();
            assert!(said.contains("not an installed font family"), "{said}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

//! The largest files SolidCraft reads (#4086). [`crate::MAX_STEP_BYTES`] and
//! [`crate::MAX_DESIGN_BYTES`] are the defaults; the desktop app may raise them (Preferences ›
//! General › File size limits, saved by the app) or for one run (`--max-file-size`), never
//! past [`CEILING`]. Every read site asks [`max_step_bytes`] / [`max_design_bytes`] for the limit
//! in force, so the size check still happens before a file is read. In the browser (wasm32) the
//! defaults always apply: the web app's address space can't hold more.
//!
//! A point cloud file ([`Kind::PointCloud`]) follows the limit for import files and is never read
//! under the 1 GiB it has always had: the preference raises that limit, never lowers it.
//!
//! A DXF or SVG drawing inserted into a sketch has a fixed limit, [`crate::MAX_DRAWING_BYTES`],
//! which neither the preference nor the flag raises: [`read_drawing`] refuses a larger file with
//! its size and that limit (#26631).

use std::sync::atomic::{AtomicU64, Ordering};

/// One megabyte as the limits count it (2^20 bytes, like the defaults).
pub const MB: u64 = 1 << 20;
/// One gigabyte (2^30 bytes).
pub const GB: u64 = 1 << 30;
/// The highest limit either kind may be raised to.
pub const CEILING: u64 = 16 * GB;
/// Whether this build lets the limits rise: not in the browser.
pub const ADJUSTABLE: bool = cfg!(not(target_arch = "wasm32"));

/// The kinds of file with a size limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// STEP, IGES and the other CAD files read as an Import feature.
    Step,
    /// Design files (`.sc`, older `.solidcraft`, JSON).
    Design,
    /// Point cloud files (`.ply`, `.pcd`, `.e57`, `.xyz`, `.pts`, `.asc`).
    PointCloud,
}

impl Kind {
    /// The limit in force for this kind, in bytes.
    pub fn limit(self) -> u64 {
        #[cfg(test)]
        if let (Kind::Design, Some(cap)) = (self, test_cap::get().filter(|_| !is_reading_back())) {
            return cap as u64;
        }
        let l = effective();
        match self {
            Kind::Step => l.step,
            Kind::Design => l.design,
            Kind::PointCloud => point_cloud_limit(l.step),
        }
    }

    fn what(self) -> &'static str {
        match self {
            Kind::Step => "STEP and import files",
            Kind::Design => "design files",
            Kind::PointCloud => "point cloud files",
        }
    }
}

/// The largest STEP/import file and the largest design file, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FileLimits {
    pub step: u64,
    pub design: u64,
}

/// The limit a point cloud file is read under: the limit for import files, and never under the
/// 1 GiB a point cloud file has always been read up to.
fn point_cloud_limit(step: u64) -> u64 {
    step.max(crate::MAX_POINT_CLOUD_BYTES as u64)
}

impl Default for FileLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl FileLimits {
    /// The limits SolidCraft has always had.
    pub const DEFAULT: Self = Self { step: crate::MAX_STEP_BYTES as u64, design: crate::MAX_DESIGN_BYTES as u64 };

    /// Limits from whole megabytes, as the preference keeps them.
    pub fn from_mb(step_mb: u64, design_mb: u64) -> Self {
        Self { step: step_mb.saturating_mul(MB), design: design_mb.saturating_mul(MB) }
    }

    /// One size for both kinds (`--max-file-size`). A kind whose default is larger keeps its
    /// default: the flag only ever raises a limit.
    pub fn both(bytes: u64) -> Self {
        Self { step: bytes.max(Self::DEFAULT.step), design: bytes.max(Self::DEFAULT.design) }
    }

    /// These limits, if each is between its default and [`ceiling`].
    pub fn validate(self) -> Result<Self, String> {
        for (kind, value, default) in [(Kind::Step, self.step, Self::DEFAULT.step), (Kind::Design, self.design, Self::DEFAULT.design)] {
            if value < default || value > ceiling() {
                return Err(format!(
                    "the limit for {} must be between {} and {}, not {}",
                    kind.what(),
                    describe(default),
                    describe(ceiling()),
                    describe(value)
                ));
            }
        }
        Ok(self)
    }

    /// These limits brought into range (a hand-edited settings file).
    pub fn clamped(self) -> Self {
        Self {
            step: self.step.clamp(Self::DEFAULT.step, ceiling().max(Self::DEFAULT.step)),
            design: self.design.clamp(Self::DEFAULT.design, ceiling().max(Self::DEFAULT.design)),
        }
    }
}

/// [`CEILING`], or less where the platform can't address that much.
pub fn ceiling() -> u64 {
    if !ADJUSTABLE {
        return FileLimits::DEFAULT.step.max(FileLimits::DEFAULT.design);
    }
    CEILING.min(u64::try_from(usize::MAX).unwrap_or(u64::MAX))
}

static PREFERRED_STEP: AtomicU64 = AtomicU64::new(FileLimits::DEFAULT.step);
static PREFERRED_DESIGN: AtomicU64 = AtomicU64::new(FileLimits::DEFAULT.design);
/// `--max-file-size` for this run, in bytes; 0 when not given.
static OVERRIDE: AtomicU64 = AtomicU64::new(0);

thread_local!(static READING_BACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Run `f` with no file size limits, on this thread only. A save reads back the file it has just
/// written to check that it opens again; the limits for opening a file don't apply to that, as a
/// save is never refused for its size (#18686): a design over them opens where the limit is
/// raised. Not the [`ceiling`] either: in the browser that is the default limit. The bytes are the
/// ones this save just wrote, so what they expand to is already bounded. So it is with a design that one
/// process of this program hands to another: a build's result is never refused for its size.
pub fn reading_back<T>(f: impl FnOnce() -> T) -> T {
    /// Puts the limits back, also where `f` panics and the thread goes on.
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            READING_BACK.with(|r| r.set(self.0));
        }
    }
    let _before = Before(READING_BACK.with(|r| r.replace(true)));
    f()
}

fn is_reading_back() -> bool {
    READING_BACK.with(std::cell::Cell::get)
}

/// Use these limits from now on (the saved preference). Refused, changing nothing, when out of
/// range, and in the browser for anything but the defaults.
pub fn set_preferred(limits: FileLimits) -> Result<(), String> {
    if !ADJUSTABLE && limits != FileLimits::DEFAULT {
        return Err(BROWSER_NOTE.into());
    }
    let limits = limits.validate()?;
    PREFERRED_STEP.store(limits.step, Ordering::Relaxed);
    PREFERRED_DESIGN.store(limits.design, Ordering::Relaxed);
    sync_parser();
    Ok(())
}

/// The saved preference's limits, whether or not `--max-file-size` overrides them.
pub fn preferred() -> FileLimits {
    FileLimits { step: PREFERRED_STEP.load(Ordering::Relaxed), design: PREFERRED_DESIGN.load(Ordering::Relaxed) }
}

/// `--max-file-size` for this run (`None` clears it). Refused above [`ceiling`], and in the browser.
pub fn set_override(bytes: Option<u64>) -> Result<(), String> {
    match bytes {
        None => OVERRIDE.store(0, Ordering::Relaxed),
        Some(_) if !ADJUSTABLE => return Err(BROWSER_NOTE.into()),
        Some(b) => {
            check_flag(b)?;
            OVERRIDE.store(b, Ordering::Relaxed);
        }
    }
    sync_parser();
    Ok(())
}

/// Tell the STEP and IGES parsers the limit now in force: the size check here lets a file through, and
/// the parsers have their own caps, which must not refuse it again (#13329, #20304).
fn sync_parser() {
    solidcraft_kernel::set_step_max_bytes(max_step_bytes());
    solidcraft_kernel::set_iges_max_bytes(max_step_bytes());
}

/// The `--max-file-size` this run started with, in bytes.
pub fn override_bytes() -> Option<u64> {
    Some(OVERRIDE.load(Ordering::Relaxed)).filter(|&b| b > 0 && ADJUSTABLE)
}

/// The limits in force: `--max-file-size` if given, else the preference; the defaults in the browser.
pub fn effective() -> FileLimits {
    if is_reading_back() {
        return FileLimits::both(u64::try_from(usize::MAX).unwrap_or(u64::MAX));
    }
    resolve(ADJUSTABLE, preferred(), OVERRIDE.load(Ordering::Relaxed))
}

/// The limits in force from the preference and the flag (0: none); always the defaults where the
/// build can't raise them (`adjustable` false: the browser).
fn resolve(adjustable: bool, preferred: FileLimits, flag: u64) -> FileLimits {
    if !adjustable {
        FileLimits::DEFAULT
    } else if flag > 0 {
        FileLimits::both(flag)
    } else {
        preferred
    }
}

/// The largest STEP or import file read now.
pub fn max_step_bytes() -> usize {
    #[cfg(test)]
    if let Some(cap) = test_cap::get().filter(|_| !is_reading_back()) {
        return cap;
    }
    usize::try_from(effective().step).unwrap_or(usize::MAX)
}

/// The largest design file read (and written) now.
pub fn max_design_bytes() -> usize {
    #[cfg(test)]
    if let Some(cap) = test_cap::get().filter(|_| !is_reading_back()) {
        return cap;
    }
    usize::try_from(effective().design).unwrap_or(usize::MAX)
}

/// A file limit for this test's thread only, so a test
/// can pass the limit with a small design.
#[cfg(test)]
pub(crate) mod test_cap {
    use std::cell::Cell;
    thread_local!(static CAP: Cell<Option<usize>> = const { Cell::new(None) });
    pub fn get() -> Option<usize> {
        CAP.with(Cell::get)
    }
    pub fn set(cap: Option<usize>) {
        CAP.with(|c| c.set(cap));
    }
}

const BROWSER_NOTE: &str = "the web app can't open larger files: a browser tab can't hold them";

/// How to raise a limit, for the messages that refuse a file.
pub fn how_to_raise() -> &'static str {
    if ADJUSTABLE {
        "Raise the limit in Preferences > General > File size limits, or start SolidCraft with --max-file-size (for example --max-file-size 2GB)."
    } else {
        "The web app can't open larger files; the desktop app can raise the limit."
    }
}

// The UI gets the engine error as text, often with a path or a command in front. Keep the
// actionable ending specific to imports. A design, a fixed cap or a filename is not a reason
// to point at the import field.
const IMPORT_HELP: &str = "Raise the limit in Preferences > General > File size limits > STEP and import, or start SolidCraft with --max-file-size.";
const MEMORY_LIMIT: &str = "SolidCraft reached the import memory limit.";

fn import_guidance(limit: u64, required: Option<u64>, flag: Option<u64>) -> &'static str {
    if !ADJUSTABLE {
        how_to_raise()
    } else if limit >= ceiling() || required.is_some_and(|size| size > ceiling()) {
        "This import exceeds the maximum supported limit."
    } else if flag.is_some() {
        "The --max-file-size option overrides Preferences. Restart SolidCraft with a higher --max-file-size value."
    } else {
        IMPORT_HELP
    }
}

fn file_guidance(kind: Kind, size: Option<u64>) -> &'static str {
    match kind {
        Kind::Step | Kind::PointCloud => import_guidance(kind.limit(), size, override_bytes()),
        Kind::Design => how_to_raise(),
    }
}

/// Keep the decoder's figures for diagnostics, with guidance for the budget the setting scales.
pub(crate) fn import_error(error: solidcraft_cadmpeg::ExchangeError) -> String {
    match error {
        solidcraft_cadmpeg::ExchangeError::ImportMemory { detail, required } => {
            let guidance = file_guidance(Kind::Step, Some(required));
            format!("{detail}. {MEMORY_LIMIT} {guidance}")
        }
        other => other.to_string(),
    }
}

/// What to show beside the link in place of the CLI instructions. The full message
/// remains available in the message log.
pub enum ImportLimit<'a> {
    File(&'a str),
    Memory,
}

/// Check the current limits again for a still-visible notice.
pub fn import_limit_detail(message: &str) -> Option<ImportLimit<'_>> {
    let detail = message.strip_suffix(IMPORT_HELP)?.trim_end();
    if file_guidance(Kind::Step, None) != IMPORT_HELP {
        return None;
    }
    Some(if detail.ends_with(MEMORY_LIMIT) { ImportLimit::Memory } else { ImportLimit::File(detail) })
}

/// The message refusing a `size`-byte file of this kind.
pub fn too_large(kind: Kind, size: u64) -> String {
    format!("file too large ({}; the limit for {} is {}). {}", describe(size), kind.what(), describe(kind.limit()), file_guidance(kind, Some(size)))
}

/// Refuse a `size`-byte file of this kind before it is read.
pub fn check(kind: Kind, size: u64) -> Result<(), String> {
    if size > kind.limit() { Err(too_large(kind, size)) } else { Ok(()) }
}

/// The memory reading a `size`-byte file at `path` may need and the memory there is for it, in
/// bytes, when that is more than the machine can spare (#15588). Only a STEP text (`.step`,
/// `.stp`) is measured this way; an IGES, FreeCAD or Rhino file is not.
pub fn memory_short(path: &str, size: u64) -> Option<(u64, u64)> {
    let step = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"));
    if step { step_memory_short(size) } else { None }
}

/// [`memory_short`] for a STEP text of `size` bytes.
fn step_memory_short(size: u64) -> Option<(u64, u64)> {
    match solidcraft_kernel::step_check_memory(usize::try_from(size).unwrap_or(usize::MAX)) {
        Err(solidcraft_kernel::api::record::step::p21::Error::NeedsMemory { needed, available }) => Some((needed as u64, available as u64)),
        _ => None,
    }
}

/// A warning, logged and returned, when a `size`-byte STEP file at `path` may need more memory
/// than the machine can spare, naming that memory (#15588). It is a warning only: a valid file is
/// always opened, from the app, scripts, the control channel and the CLI alike.
pub fn memory_warning(path: &str, size: u64) -> Option<String> {
    Some(warn_of_memory(path, memory_short(path, size)?))
}

/// [`memory_warning`] for the contents of a packed STEP file ([`crate::step_package`]), by the size
/// it says it unpacks to; `None` for a file that is not packed.
pub fn packed_memory_warning(path: &str, bytes: &[u8]) -> Option<String> {
    Some(warn_of_memory(path, step_memory_short(crate::step_package::stated_size(bytes)?)?))
}

fn warn_of_memory(path: &str, (needed, available): (u64, u64)) -> String {
    let message = format!(
        "{}; opening it anyway, but SolidCraft may slow down or run out of memory",
        solidcraft_kernel::api::record::step::p21::Error::NeedsMemory { needed: needed as usize, available: available as usize }
    );
    log::warn!("{path}: {message}");
    message
}

/// [`crate::vfs::read`] with this kind's limit; a file over it is refused, before reading, with
/// [`too_large`]'s message.
pub fn read(path: &str, kind: Kind) -> std::io::Result<Vec<u8>> {
    if let Ok(size) = crate::vfs::len(path) {
        check(kind, size).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    }
    crate::vfs::read(path, usize::try_from(kind.limit()).unwrap_or(usize::MAX)).map_err(|e| explain(kind, e))
}

/// A read error from [`crate::vfs`] at this kind's limit, with the refusal of a file over it
/// saying how to raise the limit.
pub fn explain(kind: Kind, error: std::io::Error) -> std::io::Error {
    if let Some(size) = error.get_ref().and_then(|e| e.downcast_ref::<crate::vfs::FileTooLarge>()) {
        std::io::Error::new(std::io::ErrorKind::InvalidData, too_large(kind, size.0))
    } else {
        error
    }
}

/// What a refusal of a DXF or SVG drawing adds after the limit: neither the preference nor
/// `--max-file-size` raises [`crate::MAX_DRAWING_BYTES`], so the message says so instead of how to
/// raise it (#26631).
fn drawing_limit_note() -> &'static str {
    if ADJUSTABLE { " File size limits and --max-file-size don't change it." } else { "" }
}

/// The message refusing a `size`-byte DXF or SVG drawing: over [`crate::MAX_DRAWING_BYTES`], a
/// fixed limit, as the DXF and SVG readers size their own budgets from it.
pub fn drawing_too_large(size: u64) -> String {
    format!(
        "file too large ({}; the limit for DXF and SVG drawings is {}).{}",
        describe(size),
        describe(crate::MAX_DRAWING_BYTES as u64),
        drawing_limit_note()
    )
}

/// [`crate::vfs::read`] of a DXF or SVG drawing. A file over [`crate::MAX_DRAWING_BYTES`] is
/// refused before it is read, with [`drawing_too_large`]'s message.
pub fn read_drawing(path: &str) -> std::io::Result<Vec<u8>> {
    let limit = crate::MAX_DRAWING_BYTES;
    if let Ok(size) = crate::vfs::len(path)
        && size > limit as u64
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, drawing_too_large(size)));
    }
    crate::vfs::read(path, limit).map_err(|error| {
        if error.kind() == std::io::ErrorKind::InvalidData && error.to_string() == "file too large" {
            let message = format!("file too large (over the {} limit for DXF and SVG drawings).{}", describe(limit as u64), drawing_limit_note());
            std::io::Error::new(std::io::ErrorKind::InvalidData, message)
        } else {
            error
        }
    })
}

/// A size as people write it: whole gigabytes as `2 GB`, anything else in megabytes.
pub fn describe(bytes: u64) -> String {
    if bytes >= GB && bytes.is_multiple_of(GB) {
        format!("{} GB", bytes / GB)
    } else if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else {
        format!("{} MB", bytes.div_ceil(MB))
    }
}

/// A size such as `2GB`, `1.5 GB`, `1500MB` or `1500M` (megabytes and gigabytes of 2^20 and 2^30
/// bytes, any case), in bytes. A number needs its unit.
pub fn parse_size(text: &str) -> Result<u64, String> {
    let t = text.trim();
    let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let (number, unit) = (t.get(..split).unwrap_or(""), t.get(split..).unwrap_or("").trim());
    let unit_bytes = match unit.to_ascii_uppercase().as_str() {
        "MB" | "M" | "MIB" => MB,
        "GB" | "G" | "GIB" => GB,
        "" => return Err(format!("`{t}` needs a unit: write it as, for example, 2GB or 1500MB")),
        _ => return Err(format!("`{t}`: the unit must be MB or GB")),
    };
    let value: f64 = number.parse().map_err(|_| format!("`{t}` is not a size such as 2GB or 1500MB"))?;
    if !value.is_finite() || value <= 0.0 || value > 1e9 {
        return Err(format!("`{t}` is not a size such as 2GB or 1500MB"));
    }
    let bytes = (value * unit_bytes as f64).round();
    // Below 2^63, so the conversion is exact enough and never saturates.
    if bytes >= 9.0e18 {
        return Err(format!("`{t}` is over the {} limit", describe(ceiling())));
    }
    Ok(bytes as u64)
}

/// A `--max-file-size` value must be at least 1 MB and at most [`ceiling`].
fn check_flag(bytes: u64) -> Result<u64, String> {
    if bytes < MB {
        return Err("--max-file-size must be at least 1MB".into());
    }
    if bytes > ceiling() {
        return Err(format!("--max-file-size can be at most {}, not {}", describe(ceiling()), describe(bytes)));
    }
    Ok(bytes)
}

/// Parse a `--max-file-size` value ([`parse_size`], then the range check).
pub fn parse_flag(text: &str) -> Result<u64, String> {
    if !ADJUSTABLE {
        return Err(BROWSER_NOTE.into());
    }
    check_flag(parse_size(text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_limits_there_always_were() {
        assert_eq!(FileLimits::default(), FileLimits { step: 512 * MB, design: 256 * MB });
        // Nothing in this test binary raises the limits: the read sites see the defaults.
        assert_eq!((max_step_bytes(), max_design_bytes()), (crate::MAX_STEP_BYTES, crate::MAX_DESIGN_BYTES));
        assert_eq!(FileLimits::from_mb(512, 256), FileLimits::DEFAULT);
        assert!(FileLimits::DEFAULT.validate().is_ok());
    }

    #[test]
    fn a_panic_while_reading_back_leaves_the_limits_on() {
        let panicked = std::panic::catch_unwind(|| reading_back(|| assert!(!is_reading_back(), "it reads back")));
        assert!(panicked.is_err());
        assert!(!is_reading_back());
    }

    /// A save reading back what it wrote has no size limit, not even the ceiling (in the browser
    /// the ceiling is the default limit), and only while it reads back.
    #[test]
    fn a_save_reading_back_its_file_has_no_size_limit() {
        test_cap::set(Some(MB as usize));
        let limits = || (Kind::Design.limit(), Kind::Step.limit(), max_design_bytes() as u64, max_step_bytes() as u64);
        let (design, step, design_bytes, step_bytes) = reading_back(limits);
        assert!([design, step, design_bytes, step_bytes].iter().all(|&l| l > ceiling()), "{:?}", (design, step, design_bytes, step_bytes));
        assert_eq!((max_design_bytes(), max_step_bytes()), (MB as usize, MB as usize), "the limits are back once it has read");
        test_cap::set(None);
    }

    #[test]
    fn sizes_parse_with_their_units_and_bad_ones_are_refused() {
        for (text, bytes) in
            [("2GB", 2 * GB), ("2 gb", 2 * GB), ("1.5GB", 3 * GB / 2), ("1500MB", 1500 * MB), ("1500m", 1500 * MB), ("16GiB", 16 * GB)]
        {
            assert_eq!(parse_size(text), Ok(bytes), "{text}");
        }
        for text in ["", "2", "GB", "2TB", "-1GB", "1e3MB", "0GB", "NaNGB", "1.2.3GB", "99999999999GB"] {
            assert!(parse_size(text).is_err(), "{text}");
        }
        if ADJUSTABLE {
            assert_eq!(parse_flag("16GB"), Ok(CEILING));
            let over = parse_flag("17GB").unwrap_err();
            assert!(over.contains("at most 16 GB"), "{over}");
            assert!(parse_flag("0.5MB").is_err());
        }
    }

    #[test]
    fn limits_are_refused_outside_the_default_to_the_ceiling() {
        assert!(FileLimits { step: 4 * GB, design: 2 * GB }.validate().is_ok() || !ADJUSTABLE);
        let over = FileLimits { step: CEILING + MB, ..FileLimits::DEFAULT }.validate().unwrap_err();
        assert!(over.contains("STEP and import files"), "{over}");
        assert!(FileLimits { design: 100 * MB, ..FileLimits::DEFAULT }.validate().is_err());
        let wild = FileLimits { step: u64::MAX, design: 0 }.clamped();
        assert_eq!(wild, FileLimits { step: ceiling().max(FileLimits::DEFAULT.step), design: FileLimits::DEFAULT.design });
        // The flag never lowers a limit below its default.
        assert_eq!(FileLimits::both(300 * MB), FileLimits { step: 512 * MB, design: 300 * MB });
        assert_eq!(FileLimits::both(2 * GB), FileLimits { step: 2 * GB, design: 2 * GB });
    }

    #[test]
    fn a_refused_file_says_how_to_raise_the_limit() {
        let message = too_large(Kind::Step, 600 * MB);
        assert!(message.contains("600 MB") && message.contains("512 MB"), "{message}");
        if ADJUSTABLE {
            assert!(message.contains("Preferences > General > File size limits") && message.contains("--max-file-size"), "{message}");
        }
        assert!(check(Kind::Design, 256 * MB).is_ok() && check(Kind::Design, 256 * MB + 1).is_err());
        assert_eq!(describe(2 * GB), "2 GB");
        assert_eq!(describe(1536 * MB), "1.5 GB");
    }

    #[test]
    fn decoder_memory_limit_keeps_the_technical_details_and_offers_the_same_setting() {
        let detail = "part.FCStd: resource limit on RetainedBytes: BudgetExceeded";
        let refuse = |required| import_error(solidcraft_cadmpeg::ExchangeError::ImportMemory { detail: detail.into(), required });
        let message = refuse(620_660_149);
        assert!(message.contains(detail) && message.contains("import memory limit"));
        assert_eq!(matches!(import_limit_detail(&message), Some(ImportLimit::Memory)), ADJUSTABLE);
        assert!(!refuse(u64::MAX).contains("Raise the limit"));
        let malformed = solidcraft_cadmpeg::ExchangeError::Unreadable(detail.into());
        assert_eq!(import_error(malformed), detail);
    }

    #[test]
    fn only_a_recoverable_import_refusal_offers_the_import_field() {
        let over = too_large(Kind::Step, 600 * MB);
        let wrapped = format!("part.step: {over}");
        assert_eq!(import_limit_detail(&wrapped).is_some(), ADJUSTABLE);
        assert!(import_limit_detail(&too_large(Kind::Design, 600 * MB)).is_none());
        assert!(import_limit_detail(&drawing_too_large(80 * MB)).is_none());
        assert!(import_limit_detail(&too_large(Kind::Step, CEILING + 1)).is_none());
        assert!(!too_large(Kind::Step, CEILING + 1).contains("Raise the limit"));
        assert!(import_limit_detail(&format!("{over}: bad contents")).is_none());
        assert!(import_limit_detail("RetainedBytes: AllocationFailed").is_none());
        assert!(!import_guidance(CEILING, None, None).contains("Preferences"));
        let overridden = import_guidance(GB, None, Some(GB));
        assert!(import_limit_detail(overridden).is_none());
        assert!(overridden.contains("--max-file-size") || !ADJUSTABLE);
    }

    #[test]
    fn point_cloud_reload_only_offers_settings_within_the_supported_size() {
        let refusal = |size| {
            let error = std::io::Error::new(std::io::ErrorKind::InvalidData, crate::vfs::FileTooLarge(size));
            explain(Kind::PointCloud, error).to_string()
        };
        assert_eq!(import_limit_detail(&refusal(ceiling())).is_some(), ADJUSTABLE);
        let beyond = refusal(ceiling() + 1);
        assert!(import_limit_detail(&beyond).is_none());
        assert!(!ADJUSTABLE || beyond.contains("maximum supported limit"));
    }

    #[test]
    fn a_point_cloud_file_follows_the_import_limit_and_keeps_the_1_gib_it_has_always_had() {
        assert_eq!(point_cloud_limit(512 * MB), crate::MAX_POINT_CLOUD_BYTES as u64, "never under the 1 GiB it has always had");
        assert_eq!(point_cloud_limit(2 * GB), 2 * GB, "the preference raises it");
        let message = too_large(Kind::PointCloud, 2 * GB);
        assert!(message.contains("point cloud files") && message.contains("1 GB"), "{message}");
        if ADJUSTABLE {
            assert!(message.contains("Preferences > General > File size limits") && message.contains("--max-file-size"), "{message}");
        }
    }

    #[test]
    fn the_flag_overrides_the_preference_and_the_browser_keeps_the_defaults() {
        let preferred = FileLimits { step: 4 * GB, design: GB };
        assert_eq!(resolve(true, preferred, 0), preferred);
        assert_eq!(resolve(true, preferred, 2 * GB), FileLimits { step: 2 * GB, design: 2 * GB });
        // The browser (wasm32) build: neither the preference nor a flag raises anything.
        assert_eq!(resolve(false, preferred, 2 * GB), FileLimits::DEFAULT);
        if !ADJUSTABLE {
            assert!(set_preferred(preferred).is_err() && set_override(Some(2 * GB)).is_err());
            assert_eq!(effective(), FileLimits::DEFAULT);
        }
    }
    /// #15588: a STEP file that may need more memory than the machine can spare is named, with
    /// that memory, before it is read, and warned about, never refused; other files aren't
    /// measured this way.
    #[test]
    fn a_step_file_that_may_need_more_memory_than_there_is_is_warned_about() {
        let peak = solidcraft_kernel::api::record::step::p21::PEAK_PER_BYTE as u64;
        // As if the machine could spare 64 MB: a 2 MB file is over it.
        solidcraft_kernel::step_with_memory_to_spare(64 << 20, || {
            assert_eq!(memory_short("small.step", MB), None);
            let size = 2 * MB + 1;
            assert_eq!(memory_short("big.step", size), Some((size * peak, 64 << 20)));
            assert_eq!(memory_short("big.STP", size), Some((size * peak, 64 << 20)));
            assert_eq!(memory_short("big.igs", size), None);
            assert_eq!(memory_short("big.FCStd", size), None);
            let message = memory_warning("big.step", size).unwrap();
            assert!(
                message.starts_with("STEP file needs about 64 MB of memory to read, more than the 64 MB available for it; opening it anyway"),
                "{message}"
            );
            assert_eq!(memory_warning("small.step", MB), None);
            assert_eq!(memory_warning("big.igs", size), None);
        });
    }
}

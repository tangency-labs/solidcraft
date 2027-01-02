//! Links from a design to other design files (Insert Design's linked components, a drawing's
//! sources, and the kinds of link to come): where a link keeps its file and how it finds it again.
//! In memory every link path is whole ([`located`], on each open), so Save As, undo, redo,
//! checkpoints and recovery never change what it names; the file keeps it relative to the linking
//! design's folder ([`filed`], on each save), so a folder of designs can move together. Before the
//! design has a file the path is kept whole.
//!
//! Reading a linked design ([`read_linked_file`]) gives its bytes or its [`LinkState`] with the
//! reason, in one set of state words every kind of link reports.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Component as PathPart, Path, PathBuf};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::Serialize;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::{DesignLink, Document, FeatureKind};
use solidcraft_sketch::LinkSource;

/// The folder relative link paths are kept against: the design's own, once it has a file.
fn base_dir(path: Option<&str>) -> Option<PathBuf> {
    path.and_then(|p| parent_dir(Path::new(p)))
}

/// Resolve directory aliases before comparing folders or working out `..`. Keep the final
/// filename: a missing source or a file symlink must keep the name the user linked.
fn parent_dir(path: &Path) -> Option<PathBuf> {
    #[cfg(unix)]
    if let Some(shown) = path.to_str()
        && !shown.contains("://")
        && solidcraft_io::vfs::remote(shown).is_none()
        && solidcraft_io::vfs::check_new_read(shown).is_ok()
        && let Ok(full) = std::path::absolute(path)
    {
        let mut parent = full.parent();
        let mut missing = PathBuf::new();
        while let Some(dir) = parent {
            match dir.canonicalize() {
                Ok(dir) => return Some(dir.join(missing)),
                // A missing source folder still moves with the project. Stop at a dangling
                // symlink or an inaccessible folder rather than guessing its destination.
                Err(e) if e.kind() == ErrorKind::NotFound && dir.symlink_metadata().is_err_and(|e| e.kind() == ErrorKind::NotFound) => {}
                _ => break,
            }
            let Some(name) = dir.file_name() else { break };
            missing = Path::new(name).join(missing);
            parent = dir.parent();
        }
    }
    // Browser keys, Windows paths and unavailable folders retain their lexical spelling.
    absolute(path).parent().map(Path::to_path_buf)
}

/// A path as given, made absolute when the platform can, with `.` and `..` worked out.
pub(super) fn absolute(p: &Path) -> PathBuf {
    let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in full.components() {
        match c {
            PathPart::CurDir => {}
            PathPart::ParentDir if matches!(out.components().next_back(), Some(PathPart::Normal(_))) => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// `target` relative to the folder `base` (both absolute), when they share a root. On Windows,
/// where [`parent_dir`] keeps paths as typed, a folder spelled two ways (in other letter case, or
/// by its short name) is one folder when the disk says so ([`solidcraft_io::vfs::same_file`]).
fn relative(base: &Path, target: &Path) -> Option<PathBuf> {
    let (b, t): (Vec<_>, Vec<_>) = (base.components().collect(), target.components().collect());
    let root = |c: &[PathPart]| c.iter().take_while(|x| matches!(x, PathPart::Prefix(_) | PathPart::RootDir)).count();
    if root(&b) == 0 || b.get(..root(&b)) != t.get(..root(&b)) {
        return None;
    }
    // Asked of the disk only for names that may be one folder: equal but for case, or a short name.
    let same_folder = |n: usize, x: &PathPart, y: &PathPart| {
        let (x, y) = (x.as_os_str().to_string_lossy(), y.as_os_str().to_string_lossy());
        let spelled = |c: &[PathPart]| c.iter().take(n).collect::<PathBuf>().to_string_lossy().into_owned();
        (x.to_lowercase() == y.to_lowercase() || x.contains('~') || y.contains('~')) && solidcraft_io::vfs::same_file(&spelled(&b), &spelled(&t))
    };
    let common = b.iter().zip(&t).enumerate().take_while(|(i, (x, y))| x == y || (cfg!(windows) && same_folder(i + 1, x, y))).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    for c in t.iter().skip(common) {
        out.push(c.as_os_str());
    }
    Some(out)
}

/// How a link stores `file` for a design saved at `design` (`None`: not saved yet).
pub(super) fn stored(design: Option<&str>, file: &Path) -> String {
    let whole = absolute(file);
    let Some(base) = base_dir(design) else {
        return whole.to_string_lossy().into_owned();
    };
    match relative(&base, &link_target(file)) {
        // Relative paths are written with `/`, so a design moves between systems with its parts.
        Some(rel) => rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"),
        None => whole.to_string_lossy().into_owned(),
    }
}

/// A link's absolute target, resolving directory aliases while keeping file symlinks distinct.
pub(super) fn link_target(file: &Path) -> PathBuf {
    parent_dir(file).zip(file.file_name()).map(|(dir, name)| dir.join(name)).unwrap_or_else(|| absolute(file))
}

/// Whether two [`link_target`]s are one link target: the same path, or names that differ only as a
/// disk that ignores case and Unicode form takes them to differ (macOS, Windows), in one folder, that
/// the disk says are one file. Neither may be a symlink: a link target keeps those distinct. Only
/// such a pair is asked of the disk, so a folder of unlike names costs no reads, and only when the
/// design saved at `design` may reach both paths: others are compared by their text.
pub(super) fn same_link_target(design: Option<&str>, a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let (Some(x), Some(y)) = (a.file_name().and_then(|n| n.to_str()), b.file_name().and_then(|n| n.to_str())) else { return false };
    if a.parent() != b.parent() || solidcraft_io::vfs::name_key(x) != solidcraft_io::vfs::name_key(y) {
        return false;
    }
    let real = |p: &Path| {
        let shown = p.to_str()?;
        if !solidcraft_io::vfs::may_compare_design_path(shown, design) {
            return None;
        }
        // A symlink is told from its own entry, before anything follows it.
        std::fs::symlink_metadata(p).ok().filter(|m| !m.file_type().is_symlink())?;
        #[cfg(not(target_arch = "wasm32"))]
        {
            solidcraft_io::vfs::canonicalize(shown).ok()
        }
        #[cfg(target_arch = "wasm32")]
        {
            None::<PathBuf>
        }
    };
    matches!((real(a), real(b)), (Some(p), Some(q)) if p == q)
}

/// Whether the disk may be asked about `file` under the folder limit of the caller, if there is one:
/// not where that leads to a network share the limit doesn't include.
pub(super) fn may_be_asked(file: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        !solidcraft_io::vfs::leaves_the_scope_by_a_share(file)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = file;
        true
    }
}

/// The place `file` really is, every link in its path followed (`None`: it cannot be resolved, as
/// for a missing file, or on the web, which has no such links; nor is it asked where [`may_be_asked`]
/// says no).
pub(super) fn real_file(file: &Path) -> Option<PathBuf> {
    if !may_be_asked(file) {
        return None;
    }
    let real = std::fs::canonicalize(file).ok()?;
    // Windows answers in the verbatim form, which never compares equal to the design's folder or
    // a typed path (#25574). Paths on other systems never start with its prefix.
    Some(real.to_str().and_then(ordinary_windows_path).map_or(real, PathBuf::from))
}

/// A Windows verbatim path (`\\?\C:\...`, `\\?\UNC\server\share\...`) in its ordinary form (`C:\...`,
/// `\\server\share\...`). `None`: not a verbatim drive or share path, or it holds a name only the
/// verbatim form can spell (a trailing dot or space, a device name such as `CON`), which the ordinary
/// form would read as another file.
fn ordinary_windows_path(path: &str) -> Option<String> {
    let (lead, rest) = match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => (r"\\", share),
        None => ("", path.strip_prefix(r"\\?\")?),
    };
    let mut names = rest.split('\\');
    let root_ok = if lead.is_empty() {
        names.next().is_some_and(|drive| matches!(drive.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())) && rest.len() > 2
    } else {
        names.next().zip(names.next()).is_some_and(|(server, share)| [server, share].into_iter().all(|n| !n.is_empty() && win32_name(n)))
    };
    (root_ok && names.filter(|name| !name.is_empty()).all(win32_name)).then(|| format!("{lead}{rest}"))
}

/// Whether a file or folder name means the same in an ordinary Windows path as in a verbatim one:
/// no character the ordinary form reads as a separator or wildcard, no trailing dot or space, no
/// device name.
fn win32_name(name: &str) -> bool {
    if name.contains(['/', ':', '*', '?', '"', '<', '>', '|']) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ');
    let numbered = |kind: &str| {
        stem.get(..3).is_some_and(|p| p.eq_ignore_ascii_case(kind))
            && stem.get(3..).is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']) || matches!(n, "¹" | "²" | "³"))
    };
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].iter().any(|d| stem.eq_ignore_ascii_case(d)) || numbered("COM") || numbered("LPT");
    !name.ends_with(['.', ' ']) && !device
}

/// The file a stored link path names, for a design saved at `design`.
pub fn resolve(design: Option<&str>, link: &str) -> PathBuf {
    let p = Path::new(link);
    match p.is_relative().then(|| base_dir(design)).flatten() {
        // Browser storage keys do not let the OS resolve `..` for us.
        Some(d) => absolute(&d.join(p)),
        _ => p.to_path_buf(),
    }
}

/// Whether `file` is in the folder of the design saved at `design`, or below it, with directory
/// aliases resolved as a link's path is kept ([`link_target`]). An unsaved design has no folder.
/// The folder is taken as written and as it really is ([`real_file`]): on Windows only the second
/// matches a real path when the design was opened by a short name (`RUNNER~1`), in other letter
/// case or through a mapped drive.
pub(super) fn inside_design_folder(design: Option<&str>, file: &Path) -> bool {
    let target = link_target(file);
    let below = |base: &Path| {
        relative(base, &target).is_some_and(|rel| !rel.as_os_str().is_empty() && rel.components().all(|c| matches!(c, PathPart::Normal(_))))
    };
    base_dir(design).is_some_and(|base| below(&base) || real_file(&base).is_some_and(|real| real != base && below(&real)))
}

/// How many folders of a missing file's path [`beside`] looks for below the design's folder.
const MAX_BESIDE_FOLDERS: usize = 8;

/// The files that may be the missing `file` of a design saved at `design` whose folder moved or
/// was taken apart: the end of its path below the design's own folder, with the most folders
/// first (`build/section/part.sc`), down to its name alone. Nothing outside that folder is named.
pub(super) fn beside(design: Option<&str>, file: &Path) -> Vec<PathBuf> {
    let Some(base) = base_dir(design) else { return Vec::new() };
    let shown = file.to_string_lossy();
    // A path written on Windows, met on another system, keeps its `\`.
    let names: Vec<&str> = shown.split(['/', '\\']).filter(|name| !name.is_empty()).collect();
    let longest = names.iter().rev().take_while(|name| win32_name(name)).take(MAX_BESIDE_FOLDERS + 1).count();
    let missing = absolute(file);
    (1..=longest)
        .rev()
        .filter_map(|n| names.get(names.len().saturating_sub(n)..))
        .map(|end| end.iter().fold(base.clone(), |path, name| path.join(name)))
        .filter(|path| *path != missing)
        .collect()
}

/// The first file [`beside`] names that is there, may be read and is not the design itself, and
/// that `wanted` takes. Only for a `file` known to be missing: one that is there is used, and one
/// that is refused is not looked for elsewhere.
pub(super) fn found_beside(design: Option<&str>, file: &Path, wanted: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    beside(design, file).into_iter().find(|path| {
        matches!(link_stat(path, design), (Some(true), None, _)) && !design.is_some_and(|own| same_file(path, Path::new(own))) && wanted(path)
    })
}

/// One link's path, kept for a design saved at `from`, as a design saved at `to` keeps it: the
/// one Save As rule every kind of link follows.
pub(super) fn rebase(link: &str, from: Option<&str>, to: &str) -> String {
    stored(Some(to), &resolve(from, link))
}

/// Every link path of `doc`, a design saved at `from`, made whole ([`map_paths`]).
pub(super) fn located(doc: &mut Document, from: Option<&str>) {
    let whole = mapped(doc, &|path: &str| {
        let whole = absolute(&resolve(from, path));
        // The Mac App Store build starts access through a bookmark of the file or a folder
        // holding it (#26091); a no-op in every other build.
        solidcraft_bookmarks::restore(&whole);
        whole.to_string_lossy().into_owned()
    });
    put(doc, whole);
    // The file a point cloud is read from again is one against the design's folder too (#44829).
    for cloud in &mut doc.point_clouds {
        if let Some(whole) = whole_cloud(from, &cloud.source) {
            solidcraft_bookmarks::restore(Path::new(&whole));
            cloud.source = whole;
        }
    }
    // A sketch text's font file is read against the design's folder too (#20502).
    let fonts = {
        let mut seen = Cow::Borrowed(&*doc);
        font_paths_through(&mut seen, |font| whole_font(from, font));
        match seen {
            Cow::Owned(changed) => Some(changed),
            Cow::Borrowed(_) => None,
        }
    };
    if let Some(changed) = fonts {
        *doc = changed;
    }
    // So is the drawing or design a Frame Member's section was picked from.
    let sections = {
        let mut seen = Cow::Borrowed(&*doc);
        section_paths_through(&mut seen, |path| absolute(&resolve(from, path)).to_string_lossy().into_owned());
        match seen {
            Cow::Owned(changed) => Some(changed),
            Cow::Borrowed(_) => None,
        }
    };
    if let Some(changed) = sections {
        *doc = changed;
    }
}

/// Whether the path of a point cloud's file stays as it is spelled: none, or one that is whole on a
/// system other than this one (a drive's path off Windows, one from the root on it), which names no
/// file here. In a browser they all do: it can't read a desktop design's files, and its own names
/// say nothing about anyone's folders.
fn cloud_path_stays(path: &str) -> bool {
    let drive = matches!(path.as_bytes(), [letter, b':', b'/' | b'\\', ..] if letter.is_ascii_alphabetic());
    let elsewhere = !Path::new(path).is_absolute() && (drive || path.starts_with(['/', '\\']));
    cfg!(target_arch = "wasm32") || path.is_empty() || elsewhere
}

/// The file of a point cloud as the design keeps it in memory: a path relative to the design's
/// folder is made whole against it. `None`: it stays as it is.
fn whole_cloud(design: Option<&str>, source: &str) -> Option<String> {
    if cloud_path_stays(source) || !Path::new(source).is_relative() {
        return None;
    }
    base_dir(design)?;
    Some(resolve(design, source).to_string_lossy().into_owned())
}

/// The file of a point cloud of a design saved at `from` as its file at `to` keeps it: relative to
/// its folder, as a link's path, where the two share a root. `None`: it stays as it is.
fn kept_cloud(source: &str, from: Option<&str>, to: &str) -> Option<String> {
    if cloud_path_stays(source) {
        return None;
    }
    Some(rebase(source, from, to)).filter(|kept| kept != source)
}

/// `design`'s link paths as its file at `to` keeps them, its paths taken against `from`
/// ([`map_paths`]).
pub(super) fn filed(design: &mut Cow<'_, Document>, from: Option<&str>, to: &str) {
    map_paths(design, |path| rebase(path, from, to));
    let kept: Vec<Option<String>> = design.point_clouds.iter().map(|cloud| kept_cloud(&cloud.source, from, to)).collect();
    if kept.iter().any(Option::is_some) {
        for (cloud, kept) in design.to_mut().point_clouds.iter_mut().zip(kept) {
            if let Some(kept) = kept {
                cloud.source = kept;
            }
        }
    }
    let base = base_dir(Some(to));
    font_paths_through(design, |font| kept_font(base.as_deref(), font));
    section_paths_through(design, |path| rebase(path, from, to));
}

/// The source file path of every Frame Member section picked from a file put through `map`: kept
/// as a link's path is, relative to the design's folder in the file, so it moves with the design
/// and names no more of this computer than it has to. The design is copied only when one changes.
fn section_paths_through(design: &mut Cow<'_, Document>, map: impl Fn(&str) -> String) {
    use solidcraft_doc::frame::MemberProfile;
    let changes = design.features.iter().any(|f| match &f.kind {
        FeatureKind::FrameMember { profile: MemberProfile::Custom { origin: Some(origin), .. }, .. } => {
            origin.file_path.as_deref().is_some_and(|path| map(path) != path)
        }
        _ => false,
    });
    if !changes {
        return;
    }
    for feature in &mut design.to_mut().features {
        if let FeatureKind::FrameMember { profile: MemberProfile::Custom { origin: Some(origin), .. }, .. } = &mut feature.kind
            && let Some(path) = &mut origin.file_path
        {
            *path = map(path);
        }
    }
}

/// A font file path of a sketch text as the design keeps it in memory: relative to the design's
/// folder, a path is made whole against it. `None`: a family name, a path that is already whole
/// or spelled with `~` or `%VAR%`, or a design with no folder yet (the path then stays as typed).
pub(super) fn whole_font(design: Option<&str>, font: &str) -> Option<String> {
    let name = font.trim();
    // A `~` or `%VAR%` spelling stays as typed, even where it does not expand (an unset variable).
    if name.starts_with('~') || name.contains('%') {
        return None;
    }
    let file = solidcraft_sketch::font_file_path(name)?;
    if file != Path::new(name) || !file.is_relative() {
        return None;
    }
    Some(absolute(&base_dir(design)?.join(&file)).to_string_lossy().into_owned())
}

/// A whole font file path as the design's file keeps it: relative to the design's folder `base`
/// when the font lies inside it, so the folder with its fonts moves as one. A font elsewhere
/// stays as written.
fn kept_font(base: Option<&Path>, font: &str) -> Option<String> {
    let file = Path::new(font.trim());
    if !file.is_absolute() {
        return None;
    }
    let base = base?;
    // The path as typed, else where it leads through folder aliases, as `base` is resolved
    // ([`link_target`]): a font typed through a linked folder is still inside the design's.
    let target = link_target(file);
    let inside = match file.strip_prefix(base).or_else(|_| target.strip_prefix(base)) {
        Ok(inside) => inside.to_path_buf(),
        // Spelled another way than the folder (Windows: other letter case), yet inside it.
        Err(_) => relative(base, &target).filter(|rel| rel.components().all(|c| matches!(c, PathPart::Normal(_))))?,
    };
    Some(inside.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

/// Every sketch text's font put through `map` (`None`: kept as it is). The design is copied only
/// when a font changes.
fn font_paths_through(design: &mut Cow<'_, Document>, map: impl Fn(&str) -> Option<String>) {
    let changes = design.features.iter().any(|f| match &f.kind {
        FeatureKind::Sketch { sketch, .. } => {
            sketch.links.iter().any(|l| matches!(&l.source, LinkSource::Text { font: Some(font), .. } if map(font).is_some()))
        }
        _ => false,
    });
    if !changes {
        return;
    }
    for feature in &mut design.to_mut().features {
        let FeatureKind::Sketch { sketch, .. } = &mut feature.kind else { continue };
        for link in &mut sketch.links {
            if let LinkSource::Text { font: Some(font), .. } = &mut link.source
                && let Some(new) = map(font)
            {
                *font = new;
            }
        }
    }
}

/// Every link path of `design` put through `map`, whatever its kind: its component links and its
/// drawings' sources. The design is copied only when a path changes, and each drawing only when one
/// of its own does. Opening ([`located`]) and saving ([`filed`]) a design take its paths through
/// here, and so does anything else that rewrites them (a pack's entry names).
pub(crate) fn map_paths(design: &mut Cow<'_, Document>, map: impl Fn(&str) -> String) {
    let changed = mapped(design, &map);
    if changed.0.is_some() || changed.1.is_some() {
        put(design.to_mut(), changed);
    }
}

/// Each whole file a link path of `doc`, a design saved at `from`, names, once, in the order first
/// named: its component links', then its drawings' sources'. The read-only side of [`map_paths`].
#[cfg_attr(not(test), expect(dead_code, reason = "a design pack (#9857) lists the files it packs here"))]
pub(crate) fn linked_files(doc: &Document, from: Option<&str>) -> Vec<PathBuf> {
    // A link to a design that came from the session names no file: it is not a file to pack.
    let links = doc.links.values().map(|link| link.path.as_str()).filter(|path| !path.is_empty());
    let sources = doc.drawings.iter().flat_map(|d| d.sources.iter().filter_map(|source| source.path.as_deref()));
    let mut seen = BTreeSet::new();
    links.chain(sources).map(|path| absolute(&resolve(from, path))).filter(|file| seen.insert(file.clone())).collect()
}

/// A design's component links and drawings after a map of its link paths, each `None` when none of
/// its paths changed.
type Mapped = (Option<BTreeMap<u64, DesignLink>>, Option<Vec<Arc<Drawing>>>);

/// What `map` makes of `doc`'s link paths ([`map_paths`]): the one list of the kinds of link path.
fn mapped(doc: &Document, map: &impl Fn(&str) -> String) -> Mapped {
    // A link to a design that came from the session names no file: it stays as it is.
    let links: BTreeMap<u64, DesignLink> =
        doc.links.iter().map(|(c, l)| (*c, DesignLink { path: if l.path.is_empty() { String::new() } else { map(&l.path) }, ..l.clone() })).collect();
    let mut drawings = doc.drawings.clone();
    let sources = sources_through(&mut drawings, map);
    ((links != doc.links).then_some(links), sources.then_some(drawings))
}

/// The links and drawings a map changed, put into `doc`.
fn put(doc: &mut Document, (links, drawings): Mapped) {
    if let Some(links) = links {
        doc.links = links;
    }
    if let Some(drawings) = drawings {
        doc.drawings = drawings;
    }
}

/// Each drawing source's path put through `map`, copying a drawing only when one of its paths
/// changes; whether any did.
fn sources_through(drawings: &mut [Arc<Drawing>], map: impl Fn(&str) -> String) -> bool {
    let mut changed = false;
    for drawing in drawings {
        let paths: Vec<Option<String>> = drawing.sources.iter().map(|s| s.path.as_deref().map(&map)).collect();
        if drawing.sources.iter().zip(&paths).any(|(s, path)| s.path != *path) {
            for (source, path) in Arc::make_mut(drawing).sources.iter_mut().zip(paths) {
                source.path = path;
            }
            changed = true;
        }
    }
    changed
}

/// Whether two paths name one file: the same path, or (on native hosts) the same file through a
/// symlink or a path with different case. A design can't link itself under either. Paths come from
/// design and drawing files, so a path the design-path rules refuse for the other (a network
/// location not allowed, a device) is compared by its text only and never resolved, as
/// [`solidcraft_io::vfs::same_file`] does: on Windows resolving it connects to the host.
pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    if absolute(a) == absolute(b) {
        return true;
    }
    match (a.to_str(), b.to_str()) {
        (Some(a), Some(b)) => solidcraft_io::vfs::same_file(a, b),
        // A name that is not Unicode: judged on its lossy text, which keeps a network or device
        // prefix, before the disk is asked ([`real_file`]).
        _ => {
            let (x, y) = (a.to_string_lossy(), b.to_string_lossy());
            let reachable = |p: &str, other: &str| solidcraft_io::vfs::design_path_refusal(p, Some(other)).is_none();
            reachable(&x, &y) && reachable(&y, &x) && matches!((real_file(a), real_file(b)), (Some(x), Some(y)) if x == y)
        }
    }
}

/// A component dependency cycle, with the repeated path closing the chain.
pub(super) fn component_cycle_error(paths: impl IntoIterator<Item = PathBuf>) -> crate::EngineError {
    crate::EngineError::LinkCycle { paths: paths.into_iter().map(|path| path.to_string_lossy().into_owned()).collect() }
}

const MAX_LINK_EDGES: usize = 65_536;
const MAX_LINK_PATH_BYTES: usize = 64 << 20;
// A backstop on disk and decompression work, separate from how much link data we keep.
const MAX_LINK_SCAN_BYTES: u64 = 2 << 30;

#[derive(Clone, Copy)]
struct WalkLimits {
    max_edges: usize,
    max_path_bytes: usize,
    max_scan_bytes: u64,
}

const DEFAULT_WALK_LIMITS: WalkLimits =
    WalkLimits { max_edges: MAX_LINK_EDGES, max_path_bytes: MAX_LINK_PATH_BYTES, max_scan_bytes: MAX_LINK_SCAN_BYTES };

/// A component link resolves relative paths from its file's folder. Two aliases of one
/// file can therefore have different children if they are in different folders.
type LinkLocation = (PathBuf, Option<PathBuf>);

/// A frame holds only paths, not a model or an archive buffer.
struct LinkFrame {
    file: PathBuf,
    location: LinkLocation,
    children: Arc<Vec<String>>,
    next: usize,
}

enum CachedLinkRead {
    Paths(Arc<Vec<String>>),
    BudgetExceeded,
    Unreadable,
}

enum CachedPathEntry {
    Paths { children: Arc<Vec<String>>, charged: u64 },
    Unreadable { charged: u64 },
}

type CachedPathsMap = std::collections::HashMap<PathBuf, CachedPathEntry>;

/// Shared memoization cache across multiple [`check_component_cycles_cached`] calls for the same
/// root design (e.g. Phase 2A of `update_links`).
///
/// Scoped to a single operation and dropped immediately afterwards so edits between commands never
/// see stale state. Caches canonicalized `LinkLocation`s and parsed child link paths (along with
/// exact scan-budget charges for both readable and unreadable files) while keeping graph traversal
/// and limit accounting strictly per-walk so results are independent of worker order.
#[derive(Default)]
pub(super) struct CycleWalkCache {
    locations: std::sync::Mutex<std::collections::HashMap<PathBuf, LinkLocation>>,
    paths: std::sync::Mutex<CachedPathsMap>,
    #[cfg(test)]
    disk_reads: std::sync::atomic::AtomicUsize,
}

impl CycleWalkCache {
    fn link_location(&self, file: &Path, root: Option<&str>) -> LinkLocation {
        if let Ok(locations) = self.locations.lock()
            && let Some(cached) = locations.get(file)
        {
            return cached.clone();
        }
        let computed = link_location(file, root);
        if let Ok(mut locations) = self.locations.lock() {
            locations.insert(file.to_path_buf(), computed.clone());
        }
        computed
    }

    fn read_link_paths(&self, identity: &Path, shown: &str, root: Option<&str>, scan_left: &mut u64) -> CachedLinkRead {
        if let Ok(paths) = self.paths.lock()
            && let Some(cached) = paths.get(identity)
        {
            return match cached {
                CachedPathEntry::Paths { children, charged } => match scan_left.checked_sub(*charged) {
                    Some(left) => {
                        *scan_left = left;
                        CachedLinkRead::Paths(Arc::clone(children))
                    }
                    None => CachedLinkRead::BudgetExceeded,
                },
                CachedPathEntry::Unreadable { charged } => match scan_left.checked_sub(*charged) {
                    Some(left) => {
                        *scan_left = left;
                        CachedLinkRead::Unreadable
                    }
                    None => CachedLinkRead::BudgetExceeded,
                },
            };
        }
        #[cfg(test)]
        self.disk_reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let before = *scan_left;
        match solidcraft_io::read_design_link_paths_file(shown, root, scan_left) {
            Ok(Some(children)) => {
                let charged = before.saturating_sub(*scan_left);
                let children = Arc::new(children);
                if let Ok(mut paths) = self.paths.lock() {
                    paths.insert(identity.to_path_buf(), CachedPathEntry::Paths { children: Arc::clone(&children), charged });
                }
                CachedLinkRead::Paths(children)
            }
            Ok(None) => CachedLinkRead::BudgetExceeded,
            Err(_) => {
                let charged = before.saturating_sub(*scan_left);
                if let Ok(mut paths) = self.paths.lock() {
                    paths.insert(identity.to_path_buf(), CachedPathEntry::Unreadable { charged });
                }
                CachedLinkRead::Unreadable
            }
        }
    }

    #[cfg(test)]
    pub(super) fn disk_reads(&self) -> usize {
        self.disk_reads.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn canonicalize_with_missing_parents(path: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(path).ok()?;
    let mut missing = Vec::new();
    let mut cur = abs.as_path();
    while let Some(name) = cur.file_name() {
        if let Ok(real) = cur.canonicalize() {
            return Some(missing.into_iter().rev().fold(real, |p, seg| p.join(seg)));
        }
        missing.push(name.to_os_string());
        cur = cur.parent()?;
    }
    cur.canonicalize().ok().map(|real| missing.into_iter().rev().fold(real, |p, seg| p.join(seg)))
}

fn link_location(file: &Path, root: Option<&str>) -> LinkLocation {
    let identity = file.canonicalize().unwrap_or_else(|_| {
        // A missing destination already has a name in its real directory. A dangling
        // alias can start pointing to it as soon as Save As creates the file.
        let target = solidcraft_io::safe_write::atomic_write_path(file)
            .ok()
            .filter(|target| target != file && solidcraft_io::vfs::check_design_path(&target.to_string_lossy(), root).is_ok())
            .unwrap_or_else(|| file.to_path_buf());
        canonicalize_with_missing_parents(&target).unwrap_or_else(|| absolute(&target))
    });
    (identity, parent_dir(file))
}

fn path_bytes(paths: &[String]) -> usize {
    paths.iter().fold(0usize, |bytes, path| bytes.saturating_add(path.len()))
}

/// Check a new link from the design saved at `root` to `source`: only a loop through `root` is
/// refused. A loop below `source` that `root` is not part of is not this link's doing.
/// `Ok(false)`: the check stopped at a limit.
///
/// A session with no file (`root` is `None`) cannot be on a loop either: nothing can link back to
/// a design that has no file, so a loop below `source` is not closed by this link.
pub(super) fn check_component_cycles(root: Option<&str>, source: &Path, paths: Vec<String>) -> crate::Result<bool> {
    walk_component_cycles(root, source, paths, None, false, None)
}

/// [`check_component_cycles`] sharing memoized file reads and canonicalized locations across
/// sibling links in one operation (such as Phase 2A of `update_links`).
pub(super) fn check_component_cycles_cached(root: Option<&str>, source: &Path, paths: Vec<String>, cache: &CycleWalkCache) -> crate::Result<bool> {
    walk_component_cycles(root, source, paths, None, false, Some(cache))
}

/// Check the component paths as they will be stored at `path`. A move will also
/// take `removed` off disk, so the new design cannot reach it through its old name.
pub(super) fn check_written_component_cycles(path: &str, paths: Vec<String>, removed: Option<&str>) -> crate::Result<bool> {
    if paths.is_empty() {
        return Ok(true);
    }
    let removed = removed.map(|old| link_location(Path::new(old), Some(path)).0);
    walk_component_cycles(Some(path), Path::new(path), paths, removed.as_deref(), false, None)
}

/// Walk only the component dependency graph. A missing or unavailable descendant cannot be read,
/// and the component can still carry its saved bodies. Every visited edge goes through the same
/// network and folder policy as a regular component link, before resolving any file alias.
///
/// `any_loop`: report a loop anywhere below `source` (the open warning); otherwise only one that
/// leads back to the destination, the design being written or linked into.
fn walk_component_cycles(
    root: Option<&str>,
    source: &Path,
    paths: Vec<String>,
    removed: Option<&Path>,
    any_loop: bool,
    cache: Option<&CycleWalkCache>,
) -> crate::Result<bool> {
    walk_component_cycles_with_limits(root, source, paths, removed, any_loop, cache, DEFAULT_WALK_LIMITS)
}

fn walk_component_cycles_with_limits(
    root: Option<&str>,
    source: &Path,
    paths: Vec<String>,
    removed: Option<&Path>,
    any_loop: bool,
    cache: Option<&CycleWalkCache>,
    limits: WalkLimits,
) -> crate::Result<bool> {
    let mut active = BTreeMap::new();
    let mut finished = BTreeSet::new();
    let mut stack = Vec::new();
    let file = link_target(source);
    let resolve_location = |p: &Path| match cache {
        Some(cache) => cache.link_location(p, root),
        None => link_location(p, root),
    };
    let location = resolve_location(source);
    let mut destination = None;
    if let Some(root) = root {
        let base = link_target(Path::new(root));
        if file == base {
            destination = Some(location.0.clone());
        } else if solidcraft_io::vfs::check_design_path(root, Some(root)).is_ok() {
            let base_location = resolve_location(Path::new(root));
            if base_location.0 == location.0 {
                return Err(component_cycle_error([base, file]));
            }
            destination = Some(base_location.0.clone());
            active.insert(base_location.clone(), 0);
            stack.push(LinkFrame { file: base, location: base_location, children: Arc::new(Vec::new()), next: 0 });
        }
    }
    // When opening a design, source is the root itself. When inserting a link it is the child.
    let mut retained = path_bytes(&paths);
    active.insert(location.clone(), stack.len());
    stack.push(LinkFrame { file, location, children: Arc::new(paths), next: 0 });

    let mut edges = 0;
    let mut scan_left = limits.max_scan_bytes;
    let mut complete = true;
    while !stack.is_empty() {
        if solidcraft_doc::progress::cancelled() {
            return Err(crate::EngineError::Cancelled("check component links".to_owned()));
        }
        let file = {
            let Some(frame) = stack.last_mut() else {
                break;
            };
            if frame.next >= frame.children.len() {
                if let Some(done) = stack.pop() {
                    active.remove(&done.location);
                }
                continue;
            }
            let next = frame.next;
            frame.next += 1;
            let Some(path) = frame.children.get(next) else {
                continue;
            };
            edges += 1;
            if edges > limits.max_edges || retained > limits.max_path_bytes {
                complete = false;
                break;
            }
            if solidcraft_io::vfs::design_path_refusal(path, root).is_some() {
                continue;
            }
            let from = frame.file.to_string_lossy();
            absolute(&resolve(Some(&from), path))
        };
        let shown = file.to_string_lossy();
        if let Err(err) = solidcraft_io::vfs::check_design_path(&shown, root) {
            if err.kind() == std::io::ErrorKind::NotFound && destination.is_some() && solidcraft_io::vfs::design_path_refusal(&shown, root).is_none()
            {
                let location = resolve_location(&file);
                if destination.as_ref() == Some(&location.0) {
                    return Err(component_cycle_error(stack.iter().map(|frame| frame.file.clone()).chain([file])));
                }
            }
            continue;
        }
        let location = resolve_location(&file);
        // An alias of the destination refers to the design being edited, regardless of the
        // alias's folder. Elsewhere the folder still determines a file's outgoing links.
        let start = if destination.as_ref() == Some(&location.0) { Some(0) } else { active.get(&location).copied() };
        if let Some(start) = start {
            if destination.as_ref() == Some(&location.0) || any_loop {
                return Err(component_cycle_error(stack.iter().skip(start).map(|frame| frame.file.clone()).chain([file])));
            }
            // A loop that does not pass through the destination: not closed by this write.
            continue;
        }
        if removed == Some(location.0.as_path()) || !solidcraft_io::is_design_path(&shown) || !finished.insert(location.clone()) {
            continue;
        }
        let read = match cache {
            Some(cache) => cache.read_link_paths(&location.0, &shown, root, &mut scan_left),
            None => match solidcraft_io::read_design_link_paths_file(&shown, root, &mut scan_left) {
                Ok(Some(children)) => CachedLinkRead::Paths(Arc::new(children)),
                Ok(None) => CachedLinkRead::BudgetExceeded,
                Err(_) => CachedLinkRead::Unreadable,
            },
        };
        match read {
            CachedLinkRead::Paths(children) if !children.is_empty() => {
                retained = retained.saturating_add(path_bytes(&children));
                active.insert(location.clone(), stack.len());
                stack.push(LinkFrame { file, location, children, next: 0 });
            }
            CachedLinkRead::BudgetExceeded => complete = false,
            _ => {}
        }
    }
    if !complete {
        log::info!("{}: could not finish checking component links within the link graph limits", source.display());
    }
    Ok(complete)
}

/// Opening preserves embedded bodies even when a dependency check finds a cycle.
pub fn component_link_open_warning(doc: &Document, path: &str) -> Option<String> {
    if doc.links.is_empty() {
        return None;
    }
    let paths = doc.links.values().map(|link| link.path.clone()).collect();
    match walk_component_cycles(Some(path), Path::new(path), paths, None, true, None) {
        Err(error @ crate::EngineError::LinkCycle { .. }) => Some(format!("The design opened with its saved linked bodies. {error}")),
        Ok(false) => {
            let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
            Some(solidcraft_ui_text::format_with_shared_english("document.link_check_incomplete", &[("name", name)]))
        }
        _ => None,
    }
}

/// Where a link stands against its file: the one set of state words every kind of link reports.
/// Reading tells [`LinkState::Missing`], [`LinkState::Unreadable`] and [`LinkState::NotAllowed`]
/// apart; whether a design that was read is [`LinkState::UpToDate`] or [`LinkState::OutOfDate`]
/// is the link's own comparison. A design a newer SolidCraft saved is not a state of its own: it
/// opens, and its `newer_file` says what this build couldn't read (#12166).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// The file holds what the link last took from it.
    UpToDate,
    /// The file changed since the link last took from it.
    OutOfDate,
    /// There is no file at the link's path.
    Missing,
    /// The file is there but isn't a design this build can read, or the path names a device.
    Unreadable,
    /// The file is on a network location that is not allowed, or outside the folders this agent
    /// may use.
    NotAllowed,
}

impl LinkState {
    /// The state word (`up_to_date`, `missing`…) that link listings report.
    pub fn word(self) -> &'static str {
        match self {
            LinkState::UpToDate => "up_to_date",
            LinkState::OutOfDate => "out_of_date",
            LinkState::Missing => "missing",
            LinkState::Unreadable => "unreadable",
            LinkState::NotAllowed => "not_allowed",
        }
    }
}

/// Why a linked design can't be read: its state, and the reason to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkProblem {
    pub state: LinkState,
    pub reason: String,
}

impl std::fmt::Display for LinkProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

fn problem(state: LinkState, reason: String) -> LinkProblem {
    LinkProblem { state, reason }
}

/// The state of an I/O error reading `shown`, with the reason naming the file once.
fn io_problem(shown: &str, e: &std::io::Error) -> LinkProblem {
    let named = |e: String| if e.starts_with(shown) { e } else { format!("{shown}: {e}") };
    match e.kind() {
        // The folder scope's refusal says which folders the agent may use.
        ErrorKind::PermissionDenied => problem(LinkState::NotAllowed, e.to_string()),
        ErrorKind::NotFound => problem(LinkState::Missing, format!("{shown}: not found")),
        _ => problem(LinkState::Unreadable, named(e.to_string())),
    }
}

/// Why the path a design names may not be reached at all, judged from its text before anything
/// asks the disk or the network (#7372): a network location whose server isn't allowed
/// ([`LinkState::NotAllowed`]), or a device ([`LinkState::Unreadable`]). `design` is the linking
/// design's file, whose own server is allowed.
fn refusal(shown: &str, design: Option<&str>) -> Option<LinkProblem> {
    let remote = solidcraft_io::vfs::design_path_refusal(shown, design)?;
    let reason = solidcraft_io::vfs::check_design_path(shown, design).err().map(|e| e.to_string()).unwrap_or_else(|| shown.to_string());
    Some(match remote {
        solidcraft_io::vfs::Remote::Network(_) => problem(LinkState::NotAllowed, reason),
        solidcraft_io::vfs::Remote::Device => problem(LinkState::Unreadable, reason),
    })
}

/// Where the linked design at `file` stands without reading it: `None` when it can be read.
/// Cheap, for a design being opened, which must not read every file it links. A refused network
/// or device path is judged from its text alone, with nothing asked of the disk or the network.
pub(super) fn link_presence(file: &Path, design: Option<&str>) -> Option<LinkProblem> {
    let shown = file.display().to_string();
    refusal(&shown, design).or_else(|| solidcraft_io::vfs::len(&shown).err().map(|e| io_problem(&shown, &e)))
}

/// Coalesced presence, regular-file, and stamp probe for `component.links`: performs at most one
/// VFS/filesystem metadata call, and zero calls when [`design_path_refusal`] refuses the path.
pub(super) fn link_stat(file: &Path, design: Option<&str>) -> (Option<bool>, Option<LinkProblem>, Option<(std::time::SystemTime, u64)>) {
    let shown = file.display().to_string();
    match solidcraft_io::vfs::design_path_stat(&shown, design) {
        None => (None, refusal(&shown, design), None),
        Some(Ok(stat)) => (Some(stat.is_file), None, stat.stamp),
        Some(Err(e)) => (Some(false), Some(io_problem(&shown, &e)), None),
    }
}

/// The bytes of the linked design at `file`, linked from the design saved at `design`, read
/// through the folders the caller may use, or why they can't be: a network location not allowed
/// or a device (judged from the path's text before anything is read), not a design or STEP file
/// name, missing, larger than the design (or STEP) size limit, or outside an agent's folders. Each with the
/// reason to show. Every kind of link reads its file here.
/// `any`: the file is one an importer plugin reads, whatever its name, under the STEP size limit.
pub(super) fn read_linked_file(file: &Path, design: Option<&str>, any: bool) -> Result<Vec<u8>, LinkProblem> {
    let shown = file.display().to_string();
    if let Some(why) = refusal(&shown, design) {
        return Err(why);
    }
    // A linked STEP file is read under the STEP size limit; every other link is a design.
    let step = any || super::component_link::is_step_source(&shown);
    if !step && !solidcraft_io::is_design_path(&shown) {
        return Err(problem(LinkState::Unreadable, format!("{shown}: not a .{} design", solidcraft_io::DESIGN_EXT)));
    }
    let (kind, limit) = if step {
        (solidcraft_io::limits::Kind::Step, solidcraft_io::limits::max_step_bytes())
    } else {
        (solidcraft_io::limits::Kind::Design, solidcraft_io::limits::max_design_bytes())
    };
    solidcraft_io::vfs::read_design_path(&shown, design, limit).map_err(|e| io_problem(&shown, &solidcraft_io::limits::explain(kind, e)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    /// Every place looked at for a missing file lies in the design's folder, the longest end of its
    /// path first; a Windows path is taken apart on every system, and a drive letter is no folder.
    #[test]
    fn a_missing_file_is_looked_for_below_the_designs_folder_only() {
        let root = absolute(Path::new("beside-places"));
        let design = root.join("case.sc").to_string_lossy().into_owned();
        let places = |file: &str| {
            let base = base_dir(Some(&design)).unwrap();
            let found = beside(Some(&design), Path::new(file));
            assert!(found.iter().all(|path| inside_design_folder(Some(&design), path)), "{found:?}");
            found.iter().map(|path| path.strip_prefix(&base).unwrap().to_string_lossy().replace('\\', "/")).collect::<Vec<_>>()
        };
        assert_eq!(places("C:\\work\\build\\part.sc"), ["work/build/part.sc", "build/part.sc", "part.sc"]);
        assert_eq!(places("../build/part.sc"), ["build/part.sc", "part.sc"], "nothing above the folder");
        assert_eq!(places("/1/2/3/4/5/6/7/8/9/10/part.sc").len(), MAX_BESIDE_FOLDERS + 1);
        assert!(beside(None, Path::new("/work/part.sc")).is_empty(), "a design not saved yet has no folder");
    }

    #[test]
    fn link_paths_are_kept_relative_to_the_design_and_follow_save_as() {
        let root = absolute(Path::new("projects"));
        let part = root.join("parts").join("plate.solidcraft");
        let design = root.join("assembly").join("case.solidcraft");
        let design = design.to_string_lossy().into_owned();
        assert_eq!(stored(Some(&design), &part), "../parts/plate.solidcraft");
        assert_eq!(resolve(Some(&design), "../parts/plate.solidcraft"), part);
        // A design path given relative to the working folder works the same.
        assert_eq!(stored(Some("case.solidcraft"), &absolute(Path::new("parts/plate.solidcraft"))), "parts/plate.solidcraft");
        // Before the design has a file the path is kept whole; saving it makes it relative.
        let unsaved = stored(None, &part);
        assert!(Path::new(&unsaved).is_absolute(), "{unsaved}");
        let mut doc = Document::default();
        doc.links.insert(7, DesignLink { path: unsaved, feature: 3, ..Default::default() });
        let moved = links_filed(&doc, None, &design);
        assert_eq!(moved.get(&7).map(|l| l.path.as_str()), Some("../parts/plate.solidcraft"));
        let beside = root.join("parts").join("asm.solidcraft").to_string_lossy().into_owned();
        assert_eq!(
            links_filed(&Document { links: moved, ..Document::default() }, Some(&design), &beside).get(&7).map(|l| l.path.as_str()),
            Some("plate.solidcraft")
        );
    }

    /// The component links of `doc`, a design saved at `from`, as its file at `to` keeps them.
    fn links_filed(doc: &Document, from: Option<&str>, to: &str) -> std::collections::BTreeMap<u64, DesignLink> {
        let mut file = Cow::Borrowed(doc);
        filed(&mut file, from, to);
        file.links.clone()
    }

    /// Every link path a design holds goes through one walk, whatever its kind: its component links
    /// and its drawings' sources are made whole on open, kept relative to the folder of a save, and
    /// listed as the files they name, each file once. A design whose paths don't change is not
    /// copied.
    #[test]
    fn one_walk_takes_every_kind_of_link_path() {
        use solidcraft_doc::drawing::Source;
        use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
        let root = absolute(Path::new("projects"));
        let design = root.join("asm").join("case.sc").to_string_lossy().into_owned();
        let mut doc = Document::default();
        doc.links.insert(7, DesignLink { path: "../parts/plate.sc".into(), feature: 3, ..Default::default() });
        let mut ids = solidcraft_doc::ids::IdSource::seeded(3890);
        let a4 = Sheet::standard(PaperSize::A4, Orientation::Landscape);
        let mut drawing = Drawing::new("Case", "en", "Sheet 1", a4, None, &Default::default(), &mut ids).unwrap();
        for path in [None, Some("../parts/plate.sc"), Some("../parts/block.sc")] {
            let id = drawing.allocate_id(&mut ids).unwrap();
            drawing.sources.push(Source { id, path: path.map(Into::into) });
        }
        drawing.sources.sort_by_key(|s| s.id);
        doc.drawings.push(drawing.into());
        let (plate, block) = (root.join("parts").join("plate.sc"), root.join("parts").join("block.sc"));
        assert_eq!(linked_files(&doc, Some(&design)), [plate.clone(), block.clone()], "as the file keeps them");
        located(&mut doc, Some(&design));
        assert_eq!(doc.links[&7].path, plate.to_string_lossy());
        assert_eq!(linked_files(&doc, None), [plate.clone(), block.clone()], "whole in memory, each file once");
        let to = root.join("asm").join("v2").join("case.sc").to_string_lossy().into_owned();
        let mut file = Cow::Borrowed(&doc);
        filed(&mut file, Some(&design), &to);
        assert_eq!(file.links[&7].path, "../../parts/plate.sc");
        let mut kept: Vec<Option<&str>> = file.drawings[0].sources.iter().map(|s| s.path.as_deref()).collect();
        kept.sort();
        assert_eq!(kept, [None, Some("../../parts/block.sc"), Some("../../parts/plate.sc")]);
        assert_eq!(linked_files(&file, Some(&to)), [plate, block], "the file names what memory does");
        let mut same = Cow::Borrowed(&doc);
        map_paths(&mut same, str::to_string);
        assert!(matches!(same, Cow::Borrowed(_)), "no path changed: nothing copied");
    }

    #[test]
    fn one_rule_rebases_every_link_for_save_as() {
        let root = absolute(Path::new("projects"));
        let from = root.join("asm").join("case.solidcraft").to_string_lossy().into_owned();
        let to = root.join("asm").join("v2").join("case.solidcraft").to_string_lossy().into_owned();
        assert_eq!(rebase("../parts/plate.solidcraft", Some(&from), &to), "../../parts/plate.solidcraft");
        // A link kept whole (the design had no file yet) becomes relative too.
        let whole = root.join("parts").join("plate.solidcraft").to_string_lossy().into_owned();
        assert_eq!(rebase(&whole, None, &to), "../../parts/plate.solidcraft");
    }

    /// A design deep in folders makes a drawing source's whole path longer than any parameter
    /// takes (4,096 bytes): the record has no cap on it, so the drawing keeps its rules, and Save As
    /// keeps the file it names, relative in the file, while the design in memory is never rewritten.
    #[test]
    fn a_deep_folder_resolves_to_a_long_absolute_path() {
        use solidcraft_doc::drawing::{Drawing, Source};
        use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
        let deep = (0..25).fold(absolute(Path::new("projects")), |dir, i| dir.join(format!("{i:02}{}", "f".repeat(198))));
        let design = deep.join("asm").join("case.sc").to_string_lossy().into_owned();
        let mut ids = solidcraft_doc::ids::IdSource::seeded(3890);
        let a4 = Sheet::standard(PaperSize::A4, Orientation::Landscape);
        let mut drawing = Drawing::new("Case", "en", "Sheet 1", a4, None, &Default::default(), &mut ids).unwrap();
        let id = drawing.allocate_id(&mut ids).unwrap();
        drawing.sources.push(Source { id, path: Some("../parts/plate.sc".into()) });
        let mut doc = Document { drawings: vec![drawing.into()], ..Document::default() };
        located(&mut doc, Some(&design));
        let part = deep.join("parts").join("plate.sc");
        let whole = doc.drawings[0].sources[0].path.clone().unwrap();
        assert!(whole.len() > 4096, "{} bytes", whole.len());
        assert_eq!(Path::new(&whole), part);
        doc.drawings[0].validate().unwrap();
        let to = deep.join("asm").join("sub").join("case.sc").to_string_lossy().into_owned();
        let mut file = std::borrow::Cow::Borrowed(&doc);
        filed(&mut file, Some(&design), &to);
        let kept = file.drawings[0].sources[0].path.clone().unwrap();
        assert_eq!(kept, "../../parts/plate.sc");
        assert_eq!(resolve(Some(&to), &kept), part);
        assert_eq!(doc.drawings[0].sources[0].path.as_deref(), Some(whole.as_str()), "the design in memory is never rewritten");
    }

    #[cfg(unix)]
    #[test]
    fn directory_aliases_keep_relative_links_for_existing_and_missing_sources() {
        let dir = folder("directory-aliases").canonicalize().unwrap();
        let project = dir.join("projects/example");
        std::fs::create_dir_all(project.join("out")).unwrap();
        let output_alias = dir.join("output");
        let source_alias = dir.join("source");
        std::os::unix::fs::symlink(project.join("out"), &output_alias).unwrap();
        std::os::unix::fs::symlink(&project, &source_alias).unwrap();
        std::fs::write(project.join("part.sc"), b"{}").unwrap();
        for name in ["part.sc", "missing.sc", "missing-dir/part.sc"] {
            let expected = format!("../{name}");
            for design in [project.join("out/assembly.sc"), output_alias.join("assembly.sc"), output_alias.join("../out/assembly.sc")] {
                for source in [project.join(name), source_alias.join(name)] {
                    let design = design.to_str().unwrap();
                    assert_eq!(stored(Some(design), &source), expected);
                    assert_eq!(resolve(Some(design), &expected), project.join(name));
                }
            }
        }
        assert!(!project.join("missing.sc").exists());
        assert!(!project.join("missing-dir").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn source_file_symlinks_keep_their_names_through_directory_aliases() {
        let dir = folder("source-alias").canonicalize().unwrap();
        let project = dir.join("projects/example");
        std::fs::create_dir_all(project.join("out")).unwrap();
        let alias = dir.join("source");
        std::os::unix::fs::symlink(&project, &alias).unwrap();
        std::fs::write(project.join("first.sc"), b"first").unwrap();
        std::fs::write(project.join("second.sc"), b"second").unwrap();
        let current = project.join("current.sc");
        std::os::unix::fs::symlink("first.sc", &current).unwrap();
        let design = project.join("out/assembly.sc").to_string_lossy().into_owned();
        let link = stored(Some(&design), &alias.join("current.sc"));
        assert_eq!(link, "../current.sc");
        std::fs::remove_file(&current).unwrap();
        std::os::unix::fs::symlink("second.sc", &current).unwrap();
        assert_eq!(std::fs::read(resolve(Some(&design), &link)).unwrap(), b"second");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On Windows a folder is the same whatever the letter case its name is typed in. A link to a
    /// file in the design's own folder, typed in other case, is kept relative to that folder, not
    /// as a climb to the drive's root that breaks when the folder moves; and it counts as inside
    /// the design's folder.
    #[cfg(windows)]
    #[test]
    fn a_link_typed_in_other_letter_case_stays_relative_to_the_design_folder() {
        let dir = folder("Letter-Case");
        std::fs::create_dir_all(dir.join("Parts")).unwrap();
        std::fs::write(dir.join("Parts").join("plate.sc"), b"{}").unwrap();
        let design = dir.join("assembly.sc").to_string_lossy().into_owned();
        for typed in [dir.to_string_lossy().to_ascii_lowercase(), dir.to_string_lossy().to_ascii_uppercase()] {
            let part = Path::new(&typed).join("parts").join("plate.sc");
            assert_eq!(stored(Some(&design), &part), "parts/plate.sc", "{}", part.display());
            assert!(inside_design_folder(Some(&design), &part), "{}", part.display());
            let font = Path::new(&typed).join("Parts").join("Sans.ttf").to_string_lossy().into_owned();
            assert_eq!(kept_font(Some(&dir), &font).as_deref(), Some("Parts/Sans.ttf"), "{font}");
        }
        // A folder that really is another one still climbs to it.
        std::fs::create_dir_all(dir.join("Other")).unwrap();
        assert_eq!(stored(Some(&dir.join("Other").join("a.sc").to_string_lossy()), &dir.join("Parts").join("plate.sc")), "../Parts/plate.sc");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// One folder per test, with the files it needs.
    fn folder(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-design-link-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reading_a_linked_design_reports_its_state_and_reason() {
        let dir = folder("read");
        let good = dir.join("plate.sc");
        std::fs::write(&good, solidcraft_io::write_design(&Document::new("plate")).unwrap()).unwrap();
        let read = read_linked_file(&good, None, false).map(|bytes| solidcraft_io::read_design(&bytes).map(|d| d.name).ok());
        assert_eq!(read, Ok(Some("plate".to_string())));
        assert_eq!(link_presence(&good, None), None);
        let state = |file: &Path| read_linked_file(file, None, false).err().map(|e| (e.state, e.reason));
        // Missing: no file there (and the same without reading it).
        let missing = dir.join("gone.sc");
        assert!(matches!(state(&missing), Some((LinkState::Missing, r)) if r.contains("gone.sc")));
        assert_eq!(link_presence(&missing, None).map(|p| p.state), Some(LinkState::Missing));
        // Unreadable: neither a design nor a STEP file name, or a folder.
        std::fs::write(dir.join("part.txt"), b"ISO-10303-21;").unwrap();
        assert!(matches!(state(&dir.join("part.txt")), Some((LinkState::Unreadable, r)) if r.contains("not a .sc design")));
        // A STEP file is a link source too (Insert STEP keeps its link), read under the STEP limit.
        std::fs::write(dir.join("part.step"), b"ISO-10303-21;").unwrap();
        assert_eq!(read_linked_file(&dir.join("part.step"), None, false), Ok(b"ISO-10303-21;".to_vec()));
        std::fs::create_dir_all(dir.join("folder.sc")).unwrap();
        assert!(matches!(state(&dir.join("folder.sc")), Some((LinkState::Unreadable, _))));
        // A design a newer SolidCraft saved is read like any other, and opens saying so (#12166).
        let mut newer: serde_json::Value = serde_json::from_slice(&solidcraft_io::write_design(&Document::new("next")).unwrap()).unwrap();
        newer["format"] = serde_json::json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT + 1));
        std::fs::write(dir.join("next.sc"), newer.to_string()).unwrap();
        let opened =
            read_linked_file(&dir.join("next.sc"), None, false).map(|bytes| solidcraft_io::read_design(&bytes).map(|d| d.newer_file.is_some()).ok());
        assert_eq!(opened, Ok(Some(true)));
        // Not allowed: outside the folders an agent may use, without saying whether it exists.
        let inside = dir.join("inside");
        std::fs::create_dir_all(&inside).unwrap();
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([inside])), || {
            assert_eq!(state(&good).map(|s| s.0), Some(LinkState::NotAllowed));
            assert_eq!(link_presence(&missing, None).map(|p| p.state), Some(LinkState::NotAllowed));
        });
        let words: Vec<&str> = [LinkState::UpToDate, LinkState::OutOfDate, LinkState::Missing, LinkState::Unreadable, LinkState::NotAllowed]
            .iter()
            .map(|s| s.word())
            .collect();
        assert_eq!(words, ["up_to_date", "out_of_date", "missing", "unreadable", "not_allowed"]);
        assert_eq!(serde_json::json!(LinkState::NotAllowed), serde_json::json!("not_allowed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A network location not allowed, or a device, is refused from the path's text alone:
    /// reading it asks nothing of the disk or the network (#7372).
    #[test]
    fn network_and_device_paths_are_refused_before_anything_is_read() {
        let calls = solidcraft_io::vfs::file_calls();
        let network = Path::new(r"\\fileserver\share\standard.sc");
        let refused = read_linked_file(network, None, false).err();
        assert!(matches!(&refused, Some(p) if p.state == LinkState::NotAllowed && p.reason.contains("fileserver")), "{refused:?}");
        assert_eq!(link_presence(network, None).map(|p| p.state), Some(LinkState::NotAllowed));
        let device = Path::new(r"\\.\pipe\standard.sc");
        assert_eq!(read_linked_file(device, None, false).err().map(|p| p.state), Some(LinkState::Unreadable));
        assert_eq!(solidcraft_io::vfs::file_calls(), calls, "a refused path asked the file system");
    }

    #[test]
    fn a_path_and_its_alias_are_the_same_file() {
        let dir = folder("same");
        let file = dir.join("a.sc");
        std::fs::write(&file, b"{}").unwrap();
        assert!(same_file(&file, &dir.join(".").join("a.sc")));
        assert!(!same_file(&file, &dir.join("b.sc")));
        #[cfg(unix)]
        {
            let alias = dir.join("alias.sc");
            std::os::unix::fs::symlink(&file, &alias).unwrap();
            assert!(same_file(&file, &alias));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A path stored in a design or drawing file that names a network location not allowed, or a
    /// device, is never resolved to compare it with another file: on Windows that connects to the
    /// host before any question. Its text is still compared, and an allowed path still resolves.
    #[test]
    fn a_refused_path_is_never_resolved_to_compare_it() {
        let dir = folder("same-refused");
        let file = dir.join("a.sc");
        std::fs::write(&file, b"{}").unwrap();
        let calls = solidcraft_io::vfs::file_calls();
        for refused in [r"\\server\share\a.sc", "//server/share/a.sc", r"\\?\UNC\server\share\a.sc", r"\\.\pipe\a.sc"] {
            assert!(!same_file(Path::new(refused), &file), "{refused}");
            assert!(!same_file(&file, Path::new(refused)), "{refused}");
            assert!(same_file(Path::new(refused), Path::new(refused)), "{refused}: equal text is the same file");
        }
        assert_eq!(solidcraft_io::vfs::file_calls(), calls, "a refused path asked the file system");
        #[cfg(unix)]
        {
            let alias = dir.join("alias.sc");
            std::os::unix::fs::symlink(&file, &alias).unwrap();
            let calls = solidcraft_io::vfs::file_calls();
            assert!(same_file(&file, &alias));
            assert!(solidcraft_io::vfs::file_calls() > calls, "an allowed path is resolved");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A name that is not Unicode is compared like other names.
    #[cfg(windows)]
    #[test]
    fn a_name_that_is_not_unicode_is_compared_like_other_names() {
        use std::os::windows::{ffi::OsStringExt as _, fs::symlink_dir};
        let temp = tempfile::tempdir_in(solidcraft_io::vfs::temp_dir()).unwrap();
        // Half of a surrogate pair: a name Windows takes and Unicode has no text for.
        let dir = temp.path().join(std::ffi::OsString::from_wide(&[0x61, 0xD800]));
        assert!(dir.to_str().is_none());
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        let file = dir.join("parts").join("a.sc");
        std::fs::write(&file, b"{}").unwrap();
        // Links need rights this account may lack (Windows without Developer Mode).
        if symlink_dir(dir.join("parts"), dir.join("near")).is_err() {
            eprintln!("skipped: this account may not make symbolic links");
            return;
        }
        symlink_dir(r"\\files.invalid\cad", dir.join("far")).unwrap();
        let (near, far) = (dir.join("near").join("a.sc"), dir.join("far").join("a.sc"));
        assert!(may_be_asked(&far), "no limit");
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([temp.path().to_path_buf()])), || {
            assert!(may_be_asked(&near) && same_file(&file, &near), "a link that stays on this computer");
            assert!(!may_be_asked(&far) && real_file(&far).is_none() && !same_file(&file, &far), "a link to a share");
        });
    }

    /// Two links whose names differ only in case are asked of the disk when the design may reach
    /// them, and compared by their text when it may not.
    #[test]
    fn link_targets_a_design_may_not_reach_are_compared_by_their_text() {
        let dir = folder("same-target");
        let (file, other) = (dir.join("a.sc"), dir.join("A.sc"));
        std::fs::write(&file, b"{}").unwrap();
        let calls = solidcraft_io::vfs::file_calls();
        for folder in [r"\\server\share\", "//server/share/", r"\\?\UNC\server\share\", r"\\.\pipe\"] {
            // One folder and two names on every system: elsewhere `\` is part of a name.
            let (a, b) = (Path::new(folder).join("a.sc"), Path::new(folder).join("A.sc"));
            assert!(!same_link_target(None, &a, &b), "{folder}");
            assert!(!same_link_target(file.to_str(), &a, &b), "{folder}");
            assert!(same_link_target(None, &a, &a), "{folder}: equal text is the same target");
        }
        assert_eq!(solidcraft_io::vfs::file_calls(), calls, "a refused path asked the file system");
        // Written as on a server, `//tmp/...` is there to be found on these systems.
        #[cfg(unix)]
        {
            let twin = folder("same-target-there");
            std::fs::write(twin.join("a.sc"), b"{}").unwrap();
            std::fs::write(twin.join("A.sc"), b"{}").unwrap();
            let there = PathBuf::from(format!("/{}", twin.display()));
            let (a, b) = (there.join("a.sc"), there.join("A.sc"));
            assert!(a.exists() && b.exists());
            assert!(!same_link_target(None, &a, &b));
            assert_eq!(solidcraft_io::vfs::file_calls(), calls, "a refused path that is there asked the file system");
            same_link_target(there.join("own.sc").to_str(), &a, &b);
            assert!(solidcraft_io::vfs::file_calls() > calls, "a design on the same server may reach them");
            let _ = std::fs::remove_dir_all(&twin);
        }
        let calls = solidcraft_io::vfs::file_calls();
        let one_file = std::fs::canonicalize(&other).is_ok();
        assert_eq!(same_link_target(None, &file, &other), one_file, "the disk says whether the two names are one file");
        assert!(solidcraft_io::vfs::file_calls() > calls, "an allowed path is resolved");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows' verbatim paths compare in their ordinary form, unless a name in them means another
    /// file there (#25574).
    #[test]
    fn a_verbatim_windows_path_compares_in_its_ordinary_form() {
        assert_eq!(ordinary_windows_path(r"\\?\C:\Users\a\board.kicad_pcb").as_deref(), Some(r"C:\Users\a\board.kicad_pcb"));
        assert_eq!(ordinary_windows_path(r"\\?\d:\").as_deref(), Some(r"d:\"));
        assert_eq!(ordinary_windows_path(r"\\?\UNC\server\share\x.sc").as_deref(), Some(r"\\server\share\x.sc"));
        assert_eq!(ordinary_windows_path(r"\\?\UNC\server\share").as_deref(), Some(r"\\server\share"));
        for kept in [
            r"C:\Users\a.sc",
            "/home/a/board.kicad_pcb",
            r"\\server\share\x.sc",
            r"\\?\C:",
            r"\\?\Volume{0b1c}\a.sc",
            r"\\?\UNC\server",
            r"\\?\C:\dir.\a.sc",
            r"\\?\C:\dir \a.sc",
            r"\\?\C:\con\a.sc",
            r"\\?\C:\dir\nul.txt",
            r"\\?\C:\dir\COM1",
            r"\\?\C:\dir\lpt²",
            r"\\?\UNC\server\share\aux .sc",
            r"\\?\C:\a\..\b.sc",
            r"\\?\C:\a\.\b.sc",
            r"\\?\C:\a\b.sc.",
            r"\\?\C:\a\b.sc ",
            r"\\?\C:\a/b.sc",
            r"\\?\UNC\.\pipe\x",
            r"\\?\UNC\?\C:\x",
        ] {
            assert_eq!(ordinary_windows_path(kept), None, "{kept}");
        }
        assert_eq!(ordinary_windows_path(r"\\?\C:\dir\console.sc").as_deref(), Some(r"C:\dir\console.sc"));
        assert_eq!(ordinary_windows_path(r"\\?\C:\dir\COM10").as_deref(), Some(r"C:\dir\COM10"));
    }

    fn write_links_design(path: &Path, links: &[&str]) {
        let mut doc = Document::new("Node");
        for (idx, link) in links.iter().enumerate() {
            doc.links.insert(idx as u64 + 1, DesignLink { path: (*link).to_string(), ..Default::default() });
        }
        std::fs::write(path, solidcraft_io::write_design_container(&doc).unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn non_design_alias_does_not_skip_cycle_check_on_real_design() {
        let dir = folder("non-design-alias-cycle").canonicalize().unwrap();
        let root = dir.join("asm.sc");
        let part = dir.join("part.sc");
        let alias = dir.join("part.step");
        let sub_a = dir.join("sub_a.sc");
        let sub_b = dir.join("sub_b.sc");
        let sub_both = dir.join("sub_both.sc");

        write_links_design(&root, &["sub_a.sc", "sub_b.sc"]);
        write_links_design(&part, &["asm.sc"]);
        std::os::unix::fs::symlink(&part, &alias).unwrap();
        write_links_design(&sub_a, &["part.step"]);
        write_links_design(&sub_b, &["part.sc"]);
        write_links_design(&sub_both, &["part.step", "part.sc"]);

        let root_str = root.to_string_lossy().into_owned();
        // Same-walk: visiting non-design alias `part.step` before `part.sc` must not suppress the cycle.
        assert!(matches!(
            check_component_cycles(Some(&root_str), &sub_both, vec!["part.step".into(), "part.sc".into()]),
            Err(crate::EngineError::LinkCycle { .. })
        ));
        let single_cache = CycleWalkCache::default();
        assert!(matches!(
            check_component_cycles_cached(Some(&root_str), &sub_both, vec!["part.step".into(), "part.sc".into()], &single_cache),
            Err(crate::EngineError::LinkCycle { .. })
        ));

        // Cross-walk: a sibling walk touching only `part.step` must not poison `part.sc` for `sub_b`.
        let shared = CycleWalkCache::default();
        assert!(check_component_cycles_cached(Some(&root_str), &sub_a, vec!["part.step".into()], &shared).unwrap());
        let expected = check_component_cycles(Some(&root_str), &sub_b, vec!["part.sc".into()]).unwrap_err();
        let actual = check_component_cycles_cached(Some(&root_str), &sub_b, vec!["part.sc".into()], &shared).unwrap_err();
        assert_eq!(actual.to_string(), expected.to_string());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycle_walk_cache_limits_are_independent_of_walk_order() {
        let dir = folder("cycle-cache-order");
        let root = dir.join("root.sc");
        let extra = dir.join("extra.sc");
        let mid = dir.join("mid.sc");
        let leaf0 = dir.join("leaf_0.sc");
        let leaf1 = dir.join("leaf_1.sc");
        let leaf2 = dir.join("leaf_2.sc");
        let sub_a = dir.join("sub_a.sc");
        let sub_b = dir.join("sub_b.sc");

        write_links_design(&extra, &[]);
        write_links_design(&leaf0, &[]);
        write_links_design(&leaf1, &[]);
        write_links_design(&leaf2, &[]);
        write_links_design(&mid, &["leaf_0.sc", "leaf_1.sc", "leaf_2.sc"]);
        write_links_design(&sub_a, &["mid.sc"]);
        write_links_design(&sub_b, &["extra.sc", "mid.sc"]);
        write_links_design(&root, &["sub_a.sc", "sub_b.sc"]);

        let root_str = root.to_string_lossy().into_owned();
        // `sub_a -> mid -> (3 leaves)` visits 4 edges (within limit), whereas
        // `sub_b -> (extra, mid -> 3 leaves)` visits 5 edges (exceeds limit).
        let limits = WalkLimits { max_edges: 4, max_path_bytes: MAX_LINK_PATH_BYTES, max_scan_bytes: MAX_LINK_SCAN_BYTES };
        let expected_a = walk_component_cycles_with_limits(Some(&root_str), &sub_a, vec!["mid.sc".into()], None, false, None, limits).unwrap();
        let expected_b =
            walk_component_cycles_with_limits(Some(&root_str), &sub_b, vec!["extra.sc".into(), "mid.sc".into()], None, false, None, limits).unwrap();
        assert!(expected_a);
        assert!(!expected_b);

        // Order 1: `sub_a` first, then `sub_b`.
        let cache_ab = CycleWalkCache::default();
        let a1 = walk_component_cycles_with_limits(Some(&root_str), &sub_a, vec!["mid.sc".into()], None, false, Some(&cache_ab), limits).unwrap();
        let b1 = walk_component_cycles_with_limits(
            Some(&root_str),
            &sub_b,
            vec!["extra.sc".into(), "mid.sc".into()],
            None,
            false,
            Some(&cache_ab),
            limits,
        )
        .unwrap();
        assert_eq!((a1, b1), (expected_a, expected_b));
        assert!(cache_ab.disk_reads() <= 5, "shared files should be read once, got {}", cache_ab.disk_reads());

        // Order 2: `sub_b` first, then `sub_a`.
        let cache_ba = CycleWalkCache::default();
        let b2 = walk_component_cycles_with_limits(
            Some(&root_str),
            &sub_b,
            vec!["extra.sc".into(), "mid.sc".into()],
            None,
            false,
            Some(&cache_ba),
            limits,
        )
        .unwrap();
        let a2 = walk_component_cycles_with_limits(Some(&root_str), &sub_a, vec!["mid.sc".into()], None, false, Some(&cache_ba), limits).unwrap();
        assert_eq!((a2, b2), (expected_a, expected_b));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cycle_walk_cache_charges_unreadable_file_scan_bytes_on_cache_hit() {
        let dir = folder("cycle-cache-unreadable-budget");
        let root = dir.join("root.sc");
        let bad = dir.join("bad.sc");
        let good = dir.join("good.sc");
        let sub_a = dir.join("sub_a.sc");
        let sub_b = dir.join("sub_b.sc");
        let sub_c = dir.join("sub_c.sc");

        // Plain-text corrupt `.sc` file of 256 bytes: `read_design_link_paths_file` charges all
        // 256 bytes to `scan_left` before JSON parsing fails.
        let mut corrupt = b"{not valid json".to_vec();
        corrupt.resize(256, b' ');
        std::fs::write(&bad, &corrupt).unwrap();
        std::fs::write(&good, br#"{"links":{}}"#).unwrap();
        write_links_design(&sub_a, &["bad.sc"]);
        write_links_design(&sub_b, &["bad.sc"]);
        write_links_design(&sub_c, &["bad.sc", "good.sc"]);
        write_links_design(&root, &["sub_a.sc", "sub_b.sc", "sub_c.sc"]);

        let root_str = root.to_string_lossy().into_owned();
        let cache = CycleWalkCache::default();

        // Warm `bad.sc` as cached `Unreadable { charged: 256 }`.
        let ample = WalkLimits { max_edges: MAX_LINK_EDGES, max_path_bytes: MAX_LINK_PATH_BYTES, max_scan_bytes: 300 };
        let expected_a = walk_component_cycles_with_limits(Some(&root_str), &sub_a, vec!["bad.sc".into()], None, false, None, ample).unwrap();
        let cached_a = walk_component_cycles_with_limits(Some(&root_str), &sub_a, vec!["bad.sc".into()], None, false, Some(&cache), ample).unwrap();
        assert!(expected_a);
        assert_eq!(cached_a, expected_a);
        assert_eq!(cache.disk_reads(), 1);

        // Cache hit with budget smaller than 256 must report `BudgetExceeded` (`Ok(false)`).
        let tight = WalkLimits { max_edges: MAX_LINK_EDGES, max_path_bytes: MAX_LINK_PATH_BYTES, max_scan_bytes: 100 };
        let expected_b = walk_component_cycles_with_limits(Some(&root_str), &sub_b, vec!["bad.sc".into()], None, false, None, tight).unwrap();
        let cached_b = walk_component_cycles_with_limits(Some(&root_str), &sub_b, vec!["bad.sc".into()], None, false, Some(&cache), tight).unwrap();
        assert!(!expected_b);
        assert_eq!(cached_b, expected_b);
        assert_eq!(cache.disk_reads(), 1, "cached unreadable file should not re-read disk");

        // Cache hit must subtract 256 bytes so a subsequent readable file exceeds the remaining 5 bytes.
        let just_short = WalkLimits { max_edges: MAX_LINK_EDGES, max_path_bytes: MAX_LINK_PATH_BYTES, max_scan_bytes: 256 + 5 };
        let expected_c =
            walk_component_cycles_with_limits(Some(&root_str), &sub_c, vec!["bad.sc".into(), "good.sc".into()], None, false, None, just_short)
                .unwrap();
        let cached_c = walk_component_cycles_with_limits(
            Some(&root_str),
            &sub_c,
            vec!["bad.sc".into(), "good.sc".into()],
            None,
            false,
            Some(&cache),
            just_short,
        )
        .unwrap();
        assert!(!expected_c);
        assert_eq!(cached_c, expected_c);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn written_cycle_check_catches_self_link_with_missing_parent_folders() {
        let dir = tempfile::tempdir().unwrap();
        let allowed = dir.path().join("allowed");
        let existing_sub = allowed.join("sub.sc");
        let missing_dest = allowed.join("New").join("Sub").join("part.sc");
        std::fs::create_dir_all(&allowed).unwrap();
        write_links_design(&existing_sub, &[missing_dest.to_string_lossy().as_ref()]);

        let dest_str = missing_dest.to_string_lossy().into_owned();
        let scope = solidcraft_io::vfs::PathScope::new([allowed.clone()]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            let direct = check_written_component_cycles(&dest_str, vec![dest_str.clone()], None).unwrap_err();
            assert!(matches!(direct, crate::EngineError::LinkCycle { .. }), "{direct}");

            let indirect = check_written_component_cycles(&dest_str, vec![existing_sub.to_string_lossy().into_owned()], None).unwrap_err();
            assert!(matches!(indirect, crate::EngineError::LinkCycle { .. }), "{indirect}");
        });
    }
}

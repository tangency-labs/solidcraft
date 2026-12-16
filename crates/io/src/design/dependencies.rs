//! The files a design links to: its component links and its drawings' sources (a drawing file's
//! sources too), found without evaluating anything, and rewritten when the files move.
//!
//! A link is stored as the design keeps it, `/`-separated, relative to the design's own folder
//! (or whole when the two share no root). Other file names a design keeps (a point cloud's, a
//! form's) name the original of an import or a label, not a file the design needs to open, so
//! they are not dependencies.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use solidcraft_doc::Document;
use solidcraft_doc::drawing::Drawing;

use super::{FileKind, file_kind, write_design_container_reusing};
use crate::{DesignCompression, IoError, Result};

/// One file a design links to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    /// The path as the design stores it (`/`-separated).
    pub link: String,
    /// The file it names, whole: the link taken against the design's folder, `.` and `..` worked out.
    pub path: PathBuf,
    /// The linked file is itself a design (else a STEP or mesh file).
    pub design: bool,
}

fn invalid(why: impl Into<String>) -> IoError {
    IoError::Invalid(why.into())
}

/// A file read as what it is: a design, or a drawing file.
enum Read {
    Design(Box<Document>),
    Drawing(Box<Drawing>),
}

fn read(path: &Path) -> Result<(Read, Vec<u8>)> {
    let text = path.to_str().ok_or_else(|| invalid("the path is not text"))?;
    let bytes = crate::vfs::read(text, crate::limits::max_design_bytes()).map_err(|e| invalid(e.to_string()))?;
    let read = if file_kind(&bytes)? == FileKind::Drawing || crate::is_drawing_path(text) {
        Read::Drawing(Box::new(crate::read_drawing(&bytes)?))
    } else {
        Read::Design(Box::new(crate::read_design(&bytes)?))
    };
    Ok((read, bytes))
}

/// `base` joined with `link`, with `.` and `..` worked out without asking the disk.
fn whole(base: &Path, link: &str) -> PathBuf {
    let link = Path::new(link);
    let joined = if link.is_absolute() { link.to_path_buf() } else { base.join(link) };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            part => out.push(part.as_os_str()),
        }
    }
    out
}

/// The file `link` names, as a design saved at `design` resolves it: against the design's folder,
/// `.` and `..` worked out without asking the disk.
pub fn resolve_link(design: &Path, link: &str) -> PathBuf {
    whole(design.parent().unwrap_or_else(|| Path::new("")), link)
}

fn dependencies_of<'a>(texts: impl Iterator<Item = &'a str>, file: &Path) -> Vec<Dependency> {
    let design_text = file.to_str();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for link in texts.filter(|p| !p.trim().is_empty()) {
        let path = resolve_link(file, link);
        let Some(text) = path.to_str() else { continue };
        if crate::vfs::design_path_refusal(text, design_text).is_some() || !seen.insert(path.clone()) {
            continue;
        }
        let design = crate::is_design_path(text);
        out.push(Dependency { link: link.to_string(), path, design });
    }
    out
}

/// The files the component links of `doc`, saved at `design`, name, each once.
pub fn component_dependencies(doc: &Document, design: &Path) -> Vec<Dependency> {
    dependencies_of(doc.links.values().map(|l| l.path.as_str()), design)
}

/// `path` with `.` and `..` worked out, without asking the disk.
pub fn lexical(path: &Path) -> PathBuf {
    whole(Path::new(""), &path.to_string_lossy())
}

/// The files the design `doc`, saved at `design`, links to: its component links, then its drawings'
/// sources, each file once.
pub fn document_dependencies(doc: &Document, design: &Path) -> Vec<Dependency> {
    let links = doc.links.values().map(|l| l.path.as_str());
    let sources = doc.drawings.iter().flat_map(|d| d.sources.iter().filter_map(|s| s.path.as_deref()));
    dependencies_of(links.chain(sources), design)
}

/// The designs `drawing`, kept in the drawing file `file`, draws.
pub fn drawing_dependencies(drawing: &Drawing, file: &Path) -> Vec<Dependency> {
    dependencies_of(drawing.sources.iter().filter_map(|s| s.path.as_deref()), file)
}

/// The files the design (or drawing file) at `path` links to directly: its component links and its
/// drawings' sources, each file once, in the order first named. Links the design may not follow
/// (a device, a network host not allowed) are left out. Nothing is evaluated.
pub fn design_links(path: &Path) -> Result<Vec<Dependency>> {
    Ok(match self::read(path)?.0 {
        Read::Design(doc) => document_dependencies(&doc, path),
        Read::Drawing(drawing) => drawing_dependencies(&drawing, path),
    })
}

/// Every file the design at `path` needs, through the designs it links to and the ones they link
/// to, each once, without the design itself. A link back to a design already met ends there; so
/// does `limit` files. A linked design that cannot be read is listed, its own links unknown.
pub fn design_dependencies(path: &Path, limit: usize) -> Result<Vec<Dependency>> {
    let key = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let mut seen = BTreeSet::from([key(path)]);
    let mut out = Vec::new();
    let mut queue = VecDeque::from([design_links(path)?]);
    while let Some(links) = queue.pop_front() {
        for dependency in links {
            if out.len() >= limit {
                return Ok(out);
            }
            if !seen.insert(key(&dependency.path)) {
                continue;
            }
            if dependency.design
                && let Ok(next) = design_links(&dependency.path)
            {
                queue.push_back(next);
            }
            out.push(dependency);
        }
    }
    Ok(out)
}

fn renamed(path: &str, map: &BTreeMap<String, String>, changed: &mut usize) -> Option<String> {
    let to = map.get(path)?;
    if to == path {
        return None;
    }
    *changed += 1;
    Some(to.clone())
}

fn rewrite_sources(drawing: &mut Arc<Drawing>, map: &BTreeMap<String, String>, changed: &mut usize) {
    let hit = drawing.sources.iter().any(|s| s.path.as_deref().is_some_and(|p| map.get(p).is_some_and(|to| to != p)));
    if hit {
        for source in &mut Arc::make_mut(drawing).sources {
            if let Some(to) = source.path.as_deref().and_then(|p| renamed(p, map, changed)) {
                source.path = Some(to);
            }
        }
    }
}

/// Rewrite the links of the design (or drawing file) at `path`: each stored link equal to a key of
/// `map` becomes its value, in component links and drawing sources alike; give how many changed.
///
/// The file is read with the design reader and written back with the design writer (the document
/// round trip every save makes), reusing the stored blobs of the old file. What the file kept only
/// as a cache (a preview, a picture, the model) is not carried over: the next open rebuilds it. A
/// file with nothing to change is left untouched. A signed design is refused, as writing it would
/// break its signature.
pub fn rewrite_design_links(path: &Path, map: &BTreeMap<String, String>) -> Result<usize> {
    let (read, old) = self::read(path)?;
    let text = path.to_str().ok_or_else(|| invalid("the path is not text"))?;
    let mut changed = 0;
    let bytes = match read {
        Read::Design(mut doc) => {
            for link in doc.links.values_mut() {
                if let Some(to) = renamed(&link.path, map, &mut changed) {
                    link.path = to;
                }
            }
            for drawing in &mut doc.drawings {
                rewrite_sources(drawing, map, &mut changed);
            }
            if changed == 0 {
                return Ok(0);
            }
            if super::has_design_provenance(text) {
                return Err(invalid("this design is signed: rewriting its links would break the signature"));
            }
            if super::is_design_container(&old) {
                write_design_container_reusing(&doc, DesignCompression::Fast, None, None, None, &old)?
            } else {
                crate::write_design(&doc)?
            }
        }
        Read::Drawing(mut drawing) => {
            for source in &mut drawing.sources {
                if let Some(to) = source.path.as_deref().and_then(|p| renamed(p, map, &mut changed)) {
                    source.path = Some(to);
                }
            }
            if changed == 0 {
                return Ok(0);
            }
            if super::is_design_container(&old) {
                super::write_drawing_container(&drawing)?
            } else {
                drawing.to_json().map_err(|e| invalid(e.to_string()))?.into_bytes()
            }
        }
    };
    crate::safe_write::write_atomic(path, &bytes, false).map_err(|e| invalid(e.to_string()))?;
    Ok(changed)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use solidcraft_doc::DesignLink;
    use solidcraft_doc::drawing::Source;
    use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};

    fn folder(case: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-deps-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn drawing(name: &str, sources: &[Option<&str>]) -> Drawing {
        let mut ids = solidcraft_doc::ids::IdSource::seeded(3890);
        let sheet = Sheet::standard(PaperSize::A4, Orientation::Landscape);
        let mut d = Drawing::new(name, "en", "Sheet 1", sheet, None, &BTreeSet::new(), &mut ids).unwrap();
        for path in sources {
            let id = d.allocate_id(&mut ids).unwrap();
            d.sources.push(Source { id, path: path.map(Into::into) });
        }
        d.sources.sort_by_key(|s| s.id);
        d
    }

    /// A design saved at `path` linking to `links`, drawing `drawn` in one drawing.
    fn save(path: &Path, links: &[&str], drawn: &[Option<&str>]) -> Document {
        let mut doc = Document::default();
        for (i, link) in links.iter().enumerate() {
            doc.links.insert(i as u64 + 1, DesignLink { path: (*link).into(), feature: 1, ..Default::default() });
        }
        if !drawn.is_empty() {
            doc.drawings.push(Arc::new(drawing("Sheet", drawn)));
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, crate::write_design_container(&doc).unwrap()).unwrap();
        doc
    }

    fn links(path: &Path) -> Vec<(String, bool)> {
        design_links(path).unwrap().into_iter().map(|d| (d.link, d.design)).collect()
    }

    #[test]
    fn component_links_and_drawing_sources_are_found_once() {
        let dir = folder("links");
        save(&dir.join("asm/top.sc"), &["../parts/a.sc", "../parts/b.step"], &[None, Some("../parts/a.sc"), Some("c.sc")]);
        let found = design_links(&dir.join("asm/top.sc")).unwrap();
        assert_eq!(
            found.iter().map(|d| (d.link.as_str(), d.design)).collect::<Vec<_>>(),
            [("../parts/a.sc", true), ("../parts/b.step", false), ("c.sc", true)]
        );
        assert_eq!(found[0].path, dir.join("parts/a.sc"));
        assert_eq!(found[2].path, dir.join("asm/c.sc"));
    }

    #[test]
    fn a_drawing_file_depends_on_the_designs_it_draws() {
        let dir = folder("drawing-file");
        let bytes = crate::write_drawing_container(&drawing("Sheet", &[Some("top.sc")])).unwrap();
        std::fs::write(dir.join("top.scdwg"), bytes).unwrap();
        assert_eq!(links(&dir.join("top.scdwg")), [("top.sc".to_string(), true)]);
        let map = BTreeMap::from([("top.sc".to_string(), "moved/top.sc".to_string())]);
        assert_eq!(rewrite_design_links(&dir.join("top.scdwg"), &map).unwrap(), 1);
        assert_eq!(links(&dir.join("top.scdwg")), [("moved/top.sc".to_string(), true)]);
    }

    #[test]
    fn dependencies_follow_designs_stop_at_cycles_and_at_the_limit() {
        let dir = folder("recursion");
        save(&dir.join("a.sc"), &["b.sc", "x.step"], &[]);
        save(&dir.join("b.sc"), &["c.sc"], &[]);
        save(&dir.join("c.sc"), &["a.sc", "b.sc"], &[]);
        let all = design_dependencies(&dir.join("a.sc"), 100).unwrap();
        let names: Vec<_> = all.iter().map(|d| d.link.as_str()).collect();
        assert_eq!(names, ["b.sc", "x.step", "c.sc"]);
        assert_eq!(design_dependencies(&dir.join("a.sc"), 2).unwrap().len(), 2);
        assert!(design_dependencies(&dir.join("a.sc"), 0).unwrap().is_empty());
    }

    #[test]
    fn a_rewrite_changes_only_the_links() {
        let dir = folder("rewrite");
        let path = dir.join("top.sc");
        let before = save(&path, &["old.sc", "keep.sc"], &[Some("old.sc"), None]);
        let map = BTreeMap::from([("old.sc".to_string(), "new/old.sc".to_string()), ("absent.sc".to_string(), "z.sc".to_string())]);
        assert_eq!(rewrite_design_links(&path, &map).unwrap(), 2);
        let after = crate::read_design(&std::fs::read(&path).unwrap()).unwrap();
        let mut expected = before;
        expected.links.get_mut(&1).unwrap().path = "new/old.sc".into();
        let mut d = (*expected.drawings[0]).clone();
        for source in d.sources.iter_mut().filter(|s| s.path.as_deref() == Some("old.sc")) {
            source.path = Some("new/old.sc".into());
        }
        expected.drawings[0] = Arc::new(d);
        let (a, e) = (after.to_json(), expected.to_json());
        let at = a.bytes().zip(e.bytes()).position(|(x, y)| x != y).unwrap_or(0);
        assert_eq!(
            a,
            e,
            "first difference at {at}: {:?} vs {:?}",
            &a[at.saturating_sub(80)..(at + 80).min(a.len())],
            &e[at.saturating_sub(80)..(at + 80).min(e.len())]
        );
        assert_eq!(after.format, expected.format);
        assert_eq!(links(&path), [("new/old.sc".to_string(), true), ("keep.sc".to_string(), true)]);
        let untouched = std::fs::read(&path).unwrap();
        assert_eq!(rewrite_design_links(&path, &map).unwrap(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), untouched, "nothing to change leaves the file alone");
    }

    #[test]
    fn garbage_and_missing_files_are_errors() {
        let dir = folder("hostile");
        std::fs::write(dir.join("junk.sc"), b"PK\x03\x04not a zip at all").unwrap();
        std::fs::write(dir.join("text.sc"), b"{ \"links\": 5 ").unwrap();
        std::fs::write(dir.join("empty.sc"), b"").unwrap();
        for name in ["junk.sc", "text.sc", "empty.sc", "missing.sc"] {
            let p = dir.join(name);
            assert!(design_links(&p).is_err(), "{name}");
            assert!(design_dependencies(&p, 10).is_err(), "{name}");
            assert!(rewrite_design_links(&p, &BTreeMap::new()).is_err(), "{name}");
        }
        assert!(design_links(&dir).is_err(), "a folder is not a design");
    }
}

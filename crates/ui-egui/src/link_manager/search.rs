//! Scan the chosen tree once for all selected names. Keep only verified paths
//! per link. Never follow directory aliases, including Windows junctions, outside the tree.
use super::{Session, matches};
use solidcraft_engine::io::vfs;
use std::{
    collections::HashMap,
    fs,
    path::PathBuf,
    sync::{Arc, Weak},
};

pub(super) struct Wanted {
    pub index: usize,
    pub component: u64,
    pub old: String,
    pub name: String,
}

#[derive(Default)]
pub(super) struct Report {
    pub pairs: Vec<(usize, String)>,
    pub missing: Vec<usize>,
    pub ambiguous: Vec<(usize, Vec<Arc<str>>)>,
    pub skipped: usize,
}

fn alias(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(super) fn find(s: &Session, root: &str, links: Vec<Wanted>, alive: Weak<()>) -> Report {
    let mut report = Report::default();
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, link) in links.iter().enumerate() {
        by_name.entry(matches::key(&link.name)).or_default().push(i);
    }
    let mut found = vec![Vec::new(); links.len()];
    let mut pending = vec![PathBuf::from(root)];
    while let Some(dir) = pending.pop() {
        if alive.strong_count() == 0 {
            return Report::default();
        }
        let Some(entries) = dir
            .to_str()
            .filter(|path| vfs::check_design_path(path, s.path.as_deref()).is_ok())
            .and_then(|_| fs::symlink_metadata(&dir).ok())
            .filter(|m| m.is_dir() && !alias(m))
            .and_then(|_| fs::read_dir(&dir).ok())
        else {
            report.skipped += 1;
            continue;
        };
        for item in entries {
            if alive.strong_count() == 0 {
                return Report::default();
            }
            let Ok(entry) = item else {
                report.skipped += 1;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                report.skipped += 1;
                continue;
            };
            if kind.is_symlink() {
                report.skipped += 1;
                continue;
            }
            if kind.is_dir() {
                pending.push(entry.path());
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(indices) = name.to_str().and_then(|n| by_name.get(&matches::key(n))) else { continue };
            let file = entry.path();
            let Some(path) = file.to_str() else {
                report.skipped += 1;
                continue;
            };
            if vfs::check_design_path(path, s.path.as_deref()).is_err() || !entry.metadata().is_ok_and(|m| m.is_file() && !alias(&m)) {
                report.skipped += 1;
                continue;
            }
            let path: Arc<str> = path.into();
            for &i in indices {
                if alive.strong_count() == 0 {
                    return Report::default();
                }
                let link = &links[i];
                if s.check_link_relocation(link.component, &link.old, &path).is_ok() {
                    found[i].push(Arc::clone(&path));
                }
            }
        }
    }
    for (link, paths) in links.into_iter().zip(found) {
        report.record(link.index, paths);
    }
    report
}

impl Report {
    /// Directory iteration and drop order must never decide which copy is used.
    pub(super) fn record(&mut self, index: usize, mut paths: Vec<Arc<str>>) {
        paths.sort_unstable();
        paths.dedup();
        match paths.as_slice() {
            [] => self.missing.push(index),
            [only] => self.pairs.push((index, only.to_string())),
            _ => self.ambiguous.push((index, paths)),
        }
    }
}

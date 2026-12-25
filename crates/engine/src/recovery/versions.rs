//! Opt-in desktop history for named designs. A version is a separate, editable
//! design. It never refers back to a live recovery entry or to another version.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::{Document, Session};

/// A file name is not an identity. Two projects may both contain "plate.sc".
pub fn folder(root: &Path, path: &str) -> PathBuf {
    let digest = Sha256::digest(path.as_bytes());
    root.join("versions").join(format!("{digest:x}"))
}

fn directories(root: &Path, path: &str) -> io::Result<PathBuf> {
    let dir = folder(root, path);
    for p in [root.join("versions"), dir.clone()] {
        match fs::create_dir(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && p.symlink_metadata()?.is_dir() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(dir)
}

/// Only our own names participate in rotation. Ignore unrelated files, folders and links.
fn sequence(name: &str) -> Option<u64> {
    let rest = name.strip_prefix("scv-")?;
    let (id, suffix) = rest.split_once('-')?;
    if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let stamp = suffix.strip_suffix("-Autosave.sc").or_else(|| suffix.strip_suffix("-Before-AI.sc"))?;
    let id = id.parse::<u64>().ok()?;
    (stamp == stamp_for(id)).then_some(id)
}

fn stamp_for(id: u64) -> String {
    crate::crash::utc(id / 1000).replace(':', "-")
}

fn publish(root: &Path, path: &str, count: u32, kind: &str, write: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let dir = directories(root, path)?;
    // Multiple windows can share this design. Serialise publication and rotation only.
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(".writer"))?;
    lock.lock()?;
    let mut previous = std::collections::BTreeSet::new();
    let keep = count.clamp(1, 32) as usize;
    let mut total = 0usize;
    for item in fs::read_dir(&dir)? {
        let item = item?;
        if let Some(id) = item.file_name().to_str().and_then(sequence)
            && item.file_type()?.is_file()
        {
            total += 1;
            previous.insert((id, item.path()));
            if previous.len() > keep {
                previous.pop_first();
            }
        }
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    let id = previous.last().map_or(now, |(last, _)| now.max(last + 1));
    let target = dir.join(format!("scv-{id:016}-{}-{kind}.sc", stamp_for(id)));
    write(&target)?;
    // Never evict a good copy for a failed write.
    if total >= keep
        && let Some(boundary) = previous.first()
    {
        if total == keep {
            fs::remove_file(&boundary.1)?;
        } else {
            // After a lowered limit or interrupted cleanup, still hold at most 32 names.
            for item in fs::read_dir(&dir)? {
                let item = item?;
                if let Some(id) = item.file_name().to_str().and_then(sequence)
                    && id <= boundary.0
                    && item.file_type()?.is_file()
                {
                    fs::remove_file(item.path())?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn timed(root: &Path, path: &str, count: u32, source: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    publish(root, path, count, "Autosave", |target| {
        if let Some(bytes) = bytes {
            return solidcraft_io::safe_write::create_atomic(target, bytes);
        }
        // The crash writer may already have the exact version we need. Stream its
        // file without allocating a second design-sized buffer or sharing a writable inode.
        copy_current(source, target)
    })
}

fn copy_current(source: &Path, target: &Path) -> io::Result<()> {
    let staging = target.with_extension("partial");
    let mut output = File::create_new(&staging)?;
    let result = File::open(source).and_then(|mut source| io::copy(&mut source, &mut output)).and_then(|_| output.sync_all());
    drop(output);
    let result = result.and_then(|_| fs::rename(&staging, target));
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}

/// The document is shared with the Assistant's existing undo boundary. No
/// evaluated bodies, meshes, history or compressed buffers wait in the queue.
pub struct BeforeEdit {
    doc: Arc<Document>,
    path: String,
    visibility: crate::Visibility,
    dimensions: crate::DimensionValues,
    linked: bool,
}

impl BeforeEdit {
    pub fn capture(s: &Session) -> Option<Self> {
        Some(Self {
            path: s.path.clone()?,
            doc: s.doc.clone(),
            visibility: s.visibility.clone(),
            dimensions: s.dimension_values.clone(),
            linked: s.linked_bodies,
        })
    }

    pub fn store(self, root: &Path, count: u32) -> io::Result<()> {
        let mut design = crate::as_saved(&self.doc, &self.visibility, &self.dimensions);
        if !self.linked {
            design.to_mut().linked_bodies_left_out = true;
        }
        let bytes = super::encode(&design, None, None).map_err(|e| io::Error::other(e.to_string()))?;
        publish(root, &self.path, count, "Before-AI", |target| solidcraft_io::safe_write::create_atomic(target, &bytes))
    }
}

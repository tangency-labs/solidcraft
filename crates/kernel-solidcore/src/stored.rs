//! Bodies whose record stays in the bytes a design file keeps until something reads it: a design
//! opened for viewing (#36919) holds the exact geometry of the parts someone works on, not of
//! every part and every step of its history.
//!
//! Two ways to the record. [`StoredCell::record`] decodes it and keeps it: the body's geometry is
//! *loaded* from then on, and [`StoredGeometry::loaded`] says so. [`StoredCell::lent`] decodes it
//! for one use, a display mesh or a body saved again, and lets it go after. Both decode the bytes
//! [`crate::decode_native_body`] would have, so an operation, a measurement or a pick reads
//! the numbers, faces and edges a design opened in full has.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use solidcore_record::brep::Brep;
pub use solidcraft_kernel_api::exchange::StoredGeometry;

use crate::body::RecordCell;
use crate::{Body, KernelError, Result};

/// How many records lent last are kept a while longer: making one part's display reads its record
/// several times over (its plan, its mesh, how it is placed).
const LENT_KEPT: usize = 4;

/// The records lent last, the newest at the end.
static LENT: Mutex<Vec<Arc<Brep>>> = Mutex::new(Vec::new());

/// A body's place in a design file's stored bodies.
pub(crate) struct StoredBytes {
    all: Arc<Vec<u8>>,
    start: usize,
    end: usize,
}

impl StoredBytes {
    fn get(&self) -> &[u8] {
        self.all.get(self.start..self.end).unwrap_or_default()
    }
}

/// What is asked of a body whether or not its geometry is loaded, read when it was opened.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Counts {
    pub(crate) faces: usize,
    pub(crate) edges: usize,
    pub(crate) vertices: usize,
    pub(crate) tolerance: f64,
    /// [`crate::placement::near_origin`] of the record.
    pub(crate) near_origin: bool,
    /// [`Body::retained_bytes`] once it is loaded.
    pub(crate) retained: usize,
}

/// A record left in its file's bytes ([`RecordCell::Stored`]).
pub(crate) struct StoredCell {
    bytes: StoredBytes,
    counts: Counts,
    kept: OnceLock<Kept>,
    lent: Mutex<Weak<Brep>>,
    decoded: AtomicU64,
}

struct Kept {
    record: Arc<Brep>,
    /// Why the bytes gave no record, when they did not.
    failure: Option<String>,
}

impl std::fmt::Debug for StoredCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCell").field("bytes", &self.bytes.get().len()).field("loaded", &self.loaded()).finish_non_exhaustive()
    }
}

impl StoredCell {
    fn decode(&self) -> Result<Arc<Brep>> {
        self.decoded.fetch_add(1, Ordering::Relaxed);
        let body = crate::native::decode_record_body(self.bytes.get(), Body::from_record_unheld)?;
        Ok(body.record.arc().clone())
    }

    /// The record, decoded the first time it is asked for and kept: the geometry is loaded. The
    /// bytes were decoded once when the design was opened, so they do not fail here short of
    /// memory; should they, the record is an empty one and every operation on the body is refused
    /// with why ([`StoredCell::failure`]), as for a held body that gives none.
    #[track_caller]
    pub(crate) fn record(&self) -> &Arc<Brep> {
        let at = std::panic::Location::caller();
        &self
            .kept
            .get_or_init(|| {
                log::debug!("exact geometry of a stored body loaded, read at {}:{}", at.file(), at.line());
                match self.lent() {
                    Ok(record) => Kept { record, failure: None },
                    Err(e) => {
                        let why = format!("its geometry can't be read from the design file ({e})");
                        log::error!("a stored body: {why}");
                        Kept { record: Arc::new(crate::body::empty_record()), failure: Some(why) }
                    }
                }
            })
            .record
    }

    /// The record for one use, not kept: the loaded one, one lent already, or decoded.
    pub(crate) fn lent(&self) -> Result<Arc<Brep>> {
        if let Some(kept) = self.kept.get().filter(|k| k.failure.is_none()) {
            return Ok(kept.record.clone());
        }
        let mut lent = self.lent.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(record) = lent.upgrade() {
            return Ok(record);
        }
        let record = self.decode()?;
        *lent = Arc::downgrade(&record);
        drop(lent);
        let mut recent = LENT.lock().unwrap_or_else(PoisonError::into_inner);
        if recent.len() >= LENT_KEPT {
            recent.remove(0);
        }
        recent.push(record.clone());
        Ok(record)
    }

    pub(crate) fn loaded(&self) -> bool {
        self.kept.get().is_some()
    }

    pub(crate) fn failure(&self) -> Option<&str> {
        self.kept.get().and_then(|k| k.failure.as_deref())
    }

    pub(crate) fn counts(&self) -> &Counts {
        &self.counts
    }
}

/// Lets go the records lent last, once a design's display is made.
pub fn forget_lent_records() {
    LENT.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The body [`crate::decode_native_body_with`] reads from `all[range]`, its record left in the
/// bytes. They are decoded once to check them, so what they hold is refused here as it is when a
/// design is opened in full. A body another kernel stored is read back at once.
pub fn open_stored_body(all: &Arc<Vec<u8>>, range: std::ops::Range<usize>, restore: &crate::RestoreHeld<'_>) -> Result<Body> {
    let bytes = all.get(range.clone()).ok_or_else(|| KernelError::Invalid("a stored body past the end of its file".into()))?;
    let mut body = crate::decode_native_body_with(bytes, restore)?;
    let RecordCell::Ready(record) = &body.record else { return Ok(body) };
    let counts = Counts {
        faces: record.faces.len(),
        edges: record.edges.len(),
        vertices: record.vertices.len(),
        tolerance: record.tolerance,
        near_origin: crate::placement::near_origin(record),
        retained: body.retained_bytes(),
    };
    let bytes = StoredBytes { all: all.clone(), start: range.start, end: range.end };
    let cell = StoredCell { bytes, counts, kept: OnceLock::new(), lent: Mutex::default(), decoded: AtomicU64::new(1) };
    body.record = RecordCell::Stored(Arc::new(cell));
    Ok(body)
}

impl Body {
    /// The cell of a body stored in its design file: its own, or for a copy placed and not moved
    /// yet its part's.
    fn stored_cell(&self) -> Option<&Arc<StoredCell>> {
        match &self.record {
            RecordCell::Stored(cell) => Some(cell),
            RecordCell::Moved(moved) => moved.stored_source(),
            RecordCell::Ready(_) | RecordCell::Held(_) => None,
        }
    }

    /// What this body holds of its exact geometry, when it was opened from a design file for
    /// viewing ([`open_stored_body`]). `None` for a body made since: its geometry is in memory.
    pub fn stored_geometry(&self) -> Option<StoredGeometry> {
        self.stored_cell().map(|cell| StoredGeometry {
            id: Arc::as_ptr(cell) as usize,
            loaded: cell.loaded(),
            stored_bytes: cell.bytes.get().len(),
            decoded: cell.decoded.load(Ordering::Relaxed),
        })
    }

    /// Loads this body's exact geometry, when it is not in memory yet.
    ///
    /// # Errors
    /// Its bytes give no record.
    pub fn load_geometry(&self) -> Result<()> {
        let Some(cell) = self.stored_cell() else { return Ok(()) };
        let _ = cell.record();
        cell.failure().map_or(Ok(()), |why| Err(KernelError::Failed(why.to_owned())))
    }

    /// [`Body::stored_geometry`] says the geometry is not in memory: reading the record loads it.
    pub(crate) fn reads_stored_geometry(&self) -> bool {
        self.stored_cell().is_some_and(|cell| !cell.loaded())
    }

    /// The counts of a body stored in its design file, no geometry read for them.
    pub(crate) fn stored_counts(&self) -> Option<&Counts> {
        self.stored_cell().map(|cell| cell.counts())
    }

    /// `read` of this body, its record lent to it where it is not loaded ([`Body::lent`]).
    pub(crate) fn reading<T>(&self, read: impl FnOnce(&Body) -> T) -> T {
        match self.lent() {
            Some(lent) => read(&lent),
            None => read(self),
        }
    }

    /// For a body whose geometry is not loaded: the same body with its record lent to it, for work
    /// that reads it once and must not load it. The kernel forms it makes go with it. `None` for
    /// any other body, and where the bytes give no record (reading the body says why then).
    pub(crate) fn lent(&self) -> Option<Body> {
        let cell = self.stored_cell().filter(|cell| !cell.loaded())?;
        let lent = cell.lent().ok()?;
        let record = match &self.record {
            RecordCell::Moved(m) if self.record.pending() => RecordCell::Moved(Arc::new(m.lent(lent))),
            RecordCell::Stored(_) => RecordCell::Ready(lent),
            _ => return None,
        };
        Some(Body { record, smlib: Arc::default(), ops: Arc::default(), outline: Arc::default(), ..self.clone() })
    }
}

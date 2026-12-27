//! The meshes made lately of B-rep records, kept for the next ask of the same record at the same
//! tolerance ([`Body::mesh`]).
//!
//! One feature meshes the body it works on several times at one tolerance: the command finds
//! its picks, the feature resolves its edges, the blend resolves them again and the next feature
//! starts from the result. Each ask planned and evaluated the whole body again, so the time grew
//! with the body however small the change (a fillet on a 60-feature plate meshed it seven
//! times). A mesh is a pure function of what [`Body::mesh`] reads: the record, the tolerance, the
//! body's size (the seam test's tolerance) and the lines its faces were split along on purpose
//! (the display edges it keeps sharp). An entry is found only when all four are the same, the
//! record and the split lines by identity, so the mesh given is the one meshing would make, to
//! the bit.
//!
//! Entries hold the record and the split lines weakly: the cache keeps neither alive, and a
//! dead one is never matched (its allocation stays while the weak reference does, so its address
//! cannot be reused). Few and small: at most [`MOST`] meshes and [`MOST_BYTES`] in all, the
//! oldest going first, and a mesh larger than a quarter of that is not kept.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcore_record::Vec3;
use solidcore_record::brep::Brep;
use solidcraft_geom::Mesh;

use crate::Result;
use crate::body::{Body, MeshTolerance};

/// Meshes kept at most.
const MOST: usize = 8;
/// Bytes of meshes kept at most.
const MOST_BYTES: usize = 96 << 20;

type Splits = Vec<Vec<Vec3>>;

struct Entry {
    record: Weak<Brep>,
    splits: Option<Weak<Splits>>,
    size: u64,
    tolerance: (u64, u64),
    mesh: Arc<Mesh>,
    bytes: usize,
    /// Whether the mesh has its display edges flagged ([`Body::flag_mesh_edges`]), as
    /// [`Body::mesh`] gives it, or only the triangles [`triangles`] reads.
    flagged: bool,
}

impl Entry {
    fn alive(&self) -> bool {
        self.record.strong_count() > 0 && self.splits.as_ref().is_none_or(|s| s.strong_count() > 0)
    }
}

/// The faces planned lately for the display, of any body: one operation changes a few faces of its
/// body, and the others are planned as they were ([`solidcore_tess::plan_reusing`]).
pub(crate) static FACES: solidcore_tess::FaceMemo = solidcore_tess::FaceMemo::new();

static RECENT: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());

/// What identifies a body's mesh at `t` ([`Body::mesh`]), borrowed from the body.
struct Key<'a> {
    record: &'a Arc<Brep>,
    splits: Option<&'a Arc<Splits>>,
    size: u64,
    tolerance: (u64, u64),
}

impl Key<'_> {
    fn finds(&self, e: &Entry) -> bool {
        e.size == self.size
            && e.tolerance == self.tolerance
            && std::ptr::eq(e.record.as_ptr(), Arc::as_ptr(self.record))
            && match (&e.splits, self.splits) {
                (None, None) => true,
                (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), Arc::as_ptr(b)),
                _ => false,
            }
    }
}

/// The heap a mesh holds, near enough to bound the cache.
pub(crate) fn bytes(m: &Mesh) -> usize {
    let v = std::mem::size_of::<Vec3>();
    (m.positions.len() + m.normals.len()) * v
        // a triangle's three indices and its face, one face per triangle
        + m.tri_face.len() * 16
        + m.edges.iter().map(|e| e.len() * v + 24).sum::<usize>()
        + m.edge_faces.iter().map(|f| f.len() * 4 + 24).sum::<usize>()
        + m.seams.len()
        + m.smooth_edges.len()
        + m.sharp_edges.len()
}

/// `body`'s mesh at `t`: the one kept for its record, size, split lines and `t` if there is one,
/// else `make`'s, kept. The lock is not held while `make` meshes, so bodies mesh in parallel; two
/// asks of one mesh at once may both make it (the same mesh), and one is kept.
pub(crate) fn mesh(body: &Body, t: &MeshTolerance, make: impl FnOnce() -> Result<Mesh>) -> Result<Arc<Mesh>> {
    kept_or_made(body, t, true, make)
}

/// `body`'s triangles at `t`, for a caller that reads only the triangles and the face of each
/// (areas, centroids): a mesh kept for the body at `t`, flagged or not, else `make`'s (the plan
/// evaluated without [`Body::flag_mesh_edges`]), kept as unflagged. Flagging sets only the
/// display edges' flags, so the triangles are those of [`mesh`] to the bit; a later [`mesh`]
/// of the body makes the flagged mesh and keeps it in this one's place.
pub(crate) fn triangles(body: &Body, t: &MeshTolerance, make: impl FnOnce() -> Result<Mesh>) -> Result<Arc<Mesh>> {
    kept_or_made(body, t, false, make)
}

/// [`mesh`] (`flagged`) or [`triangles`]: an entry found for the key that is flagged when
/// `flagged` asks for it, else `make`'s, kept with `flagged`.
fn kept_or_made(body: &Body, t: &MeshTolerance, flagged: bool, make: impl FnOnce() -> Result<Mesh>) -> Result<Arc<Mesh>> {
    let key = Key { record: body.record.arc(), splits: body.splits.as_ref(), size: body.size().to_bits(), tolerance: t.key() };
    let found =
        RECENT.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|e| key.finds(e) && (e.flagged || !flagged)).map(|e| e.mesh.clone());
    if let Some(m) = found {
        return Ok(m);
    }
    let made = Arc::new(make()?);
    let size = bytes(&made);
    if size > MOST_BYTES / 4 {
        return Ok(made);
    }
    let entry = Entry {
        record: Arc::downgrade(key.record),
        splits: key.splits.map(Arc::downgrade),
        size: key.size,
        tolerance: key.tolerance,
        mesh: made.clone(),
        bytes: size,
        flagged,
    };
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    // (a flagged mesh made beside one kept takes its place; an unflagged one never displaces a
    // flagged one, found first above unless another thread kept it meanwhile)
    if !flagged && recent.iter().any(|e| key.finds(e) && e.flagged) {
        return Ok(made);
    }
    recent.retain(|e| e.alive() && !key.finds(e));
    recent.push_back(entry);
    let mut total: usize = recent.iter().map(|e| e.bytes).sum();
    while recent.len() > MOST || total > MOST_BYTES {
        let Some(old) = recent.pop_front() else { break };
        total -= old.bytes;
    }
    Ok(made)
}

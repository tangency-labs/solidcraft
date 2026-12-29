//! A part of an import: its body as made once, which each of its instances places, and the
//! helpers that make one from scx's STEP build, from a kept scx record, or from a body solidcore
//! saved (read by `solidcraft_solidcore_compat`, the only way such a body comes in).

use std::collections::HashMap;

use scx_brep::FaceId;

use super::kept_json::KeptJson;
use super::{IDENTITY, M4};
use crate::body::Body;
use crate::scx::ScxBody;

/// A part read once, placed by each of its instances.
#[derive(Clone)]
pub(super) struct Part {
    pub body: Body,
    /// The shells are closed.
    pub closed: bool,
    /// Faces the file had.
    pub file_faces: usize,
    /// The file face of each body face.
    pub face_origin: Vec<u64>,
    /// No solid could be made of the whole part, and this is why: the body is what could be.
    pub refused: Option<String>,
}

/// The most threads an import uses (main #34537/#34241: on many-core servers the pool measured
/// its best at or below 32 threads and slower at 64 and more).
pub(super) const MOST_WORKERS: usize = 32;

/// Threads an import may use: one per core, up to [`MOST_WORKERS`]. Each converts, places, checks
/// or decodes one part at a time; the StealthchangerCAD import (1947 parts) peaked at about 12 GB
/// on 8 threads and on 32.
pub(super) fn workers() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_WORKERS))
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// The part's body where its instance goes: the very same body at the identity, else moved
/// there (a move keeps the body's ids, so its face indices and their file faces).
pub(super) fn placed(body: &Body, m: &M4) -> crate::Result<Body> {
    if *m == IDENTITY {
        return Ok(body.clone());
    }
    Ok(crate::ops::transform_matrix(body, *m)?.without_history())
}

/// The file face of each face of `brep`, in face-index order (live ids in id order), from the
/// file face each face id was made for; 0 for a face made of none.
pub(super) fn origins(brep: &scx_brep::Brep, made: impl IntoIterator<Item = (FaceId, u64)>) -> Vec<u64> {
    let of: HashMap<FaceId, u64> = made.into_iter().collect();
    brep.faces().map(|f| of.get(&f.id()).copied().unwrap_or(0)).collect()
}

/// Whether every edge of `brep` is used by two faces: a closed body.
pub(crate) fn closed(brep: &scx_brep::Brep) -> bool {
    brep.faces().next().is_some() && scx_stitch::open_edges(brep).is_empty()
}

/// The part of a body solidcore saved as its JSON record (`face_origin`: the file face of each
/// record face), opened by `solidcraft_solidcore_compat`, healed where its recorded raises allow.
pub(super) fn legacy_part(record: &KeptJson, face_origin: &[u64], sheet: bool) -> Result<Part, String> {
    let value = tree_of(record, 0).ok_or("the record is not a body record")?;
    let brep = solidcraft_solidcore_compat::record::Brep::from_value(&value).map_err(|e| format!("the record is invalid: {e}"))?;
    brep.validate().map_err(|e| format!("the record is invalid: {e}"))?;
    if face_origin.len() != brep.faces.len() {
        return Err(format!("{} face origins for {} faces", face_origin.len(), brep.faces.len()));
    }
    let opened = crate::scx::with_cx(|cx| solidcraft_solidcore_compat::open(&brep, solidcraft_solidcore_compat::Trust::Heal, cx))
        .map_err(|e| e.to_string())?;
    let made = opened.index.faces.iter().zip(face_origin).map(|(&f, &o)| (f, o));
    let face_origin = origins(&opened.body, made);
    let closed = !sheet && closed(&opened.body);
    let body = Body::of_scx(ScxBody::hold(opened.body));
    Ok(Part { body, closed, file_faces: face_origin.len(), face_origin, refused: None })
}

/// The part of a body kept as scx's text record (`face_origin`: the file face of each face, in
/// face-index order).
pub(super) fn scx_part(text: &str, face_origin: &[u64], sheet: bool) -> Result<Part, String> {
    let doc = scx_brep::Document::default();
    let brep = scx_record::read_text(text, &doc, scx_record::Limits::DEFAULT).map_err(|e| {
        // The version the text itself names (`SCXB 23 …`), as the reader's cause may turn on it.
        let version = text.split_ascii_whitespace().nth(1).filter(|v| v.len() <= 10 && v.bytes().all(|b| b.is_ascii_digit()));
        let version = version.map(|v| format!(" (record version {v})")).unwrap_or_default();
        format!("the record is invalid: {e}: {}{version}", e.cause)
    })?;
    let faces = brep.faces().count();
    if face_origin.len() != faces {
        return Err(format!("{} face origins for {faces} faces", face_origin.len()));
    }
    let closed = !sheet && closed(&brep);
    let body = Body::of_scx(ScxBody::hold(brep));
    Ok(Part { body, closed, file_faces: faces, face_origin: face_origin.to_vec(), refused: None })
}

/// Deepest nesting of a record's JSON followed (serde_json stops at 128 too).
const MAX_DEPTH: usize = 128;

/// A record's JSON as the value tree `solidcraft_solidcore_compat` reads: objects' keys in ascending order,
/// integers as integers and every other number a float, as solidcore wrote them.
fn tree_of(v: &KeptJson, depth: usize) -> Option<solidcraft_solidcore_compat::Value> {
    use solidcraft_solidcore_compat::Value as V;
    if depth > MAX_DEPTH {
        return None;
    }
    Some(match v {
        KeptJson::Null => V::Null,
        KeptJson::Bool(b) => V::Bool(*b),
        KeptJson::Number(n) => match (n.as_u64(), n.as_i64()) {
            (Some(u), _) => V::Unsigned(u),
            (None, Some(i)) => V::Negative(i),
            (None, None) => V::Float(n.as_f64().filter(|x| x.is_finite())?),
        },
        KeptJson::Text(s) => V::Text(s.clone()),
        KeptJson::Array(a) => V::Array(a.iter().map(|x| tree_of(x, depth + 1)).collect::<Option<_>>()?),
        KeptJson::Object(o) => {
            let mut entries: Vec<(String, V)> = o.iter().map(|(k, x)| Some((k.clone(), tree_of(x, depth + 1)?))).collect::<Option<_>>()?;
            entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
            V::Object(solidcraft_solidcore_compat::Object::new(entries)?)
        }
    })
}

/// A body's scx text record, as an import keeps it.
pub(super) fn scx_text(body: &Body) -> crate::Result<String> {
    scx_record::write_text(body.scx()?).map_err(|e| crate::KernelError::Failed(format!("keeping a body as a record: {e}")))
}

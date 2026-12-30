//! Is a body one valid solid? The kernel regression rig (`tests/kernel-cases`) asks this of every
//! result: the schema 4 record's structure and geometry (`Brep::validate`, `check_geometry`),
//! and SMLib's own check of the same record.

use cad_geom::plane_geom::PlaneGeom as _;

use crate::native::refuse_mesh;
use crate::{Body, brep_record};

pub use solidcraft_kernel_api::validation::{SmlibCheck, Validity};

/// Runs every validity check this build has on `body`.
pub fn validity(body: &Body) -> Validity {
    let record = refuse_mesh(body).and_then(|()| body.try_record()).map_err(|e| e.to_string());
    let checked = record.as_ref().map_err(Clone::clone).and_then(|r| {
        solidcore_ops::record_check::validate_built(r).map_err(|e| format!("structure: {e}"))?;
        solidcore_ops::record_check::agreement(r).map_err(|e| format!("geometry: {e}"))
    });
    Validity { record: checked, smlib: smlib_validity(body) }
}

/// The largest distance the shared check measures between points of `body`'s record that should
/// coincide (`solidcore_ops::record_check::largest_gap`: an edge's curve and its vertices, a
/// pcurve on its surface and its edge's curve, a vertex loop's vertex and its surface), in mm,
/// past the record's tolerances or within them: the comparison table's measured accuracy
/// (`docs/design/kernel-layer.md` §8). Read from the record, after the exchange for a body another
/// kernel holds. `Ok(None)` for a record with nothing to measure.
///
/// # Errors
/// The record cannot be made, or the check refuses it other than by a gap (a point it cannot
/// evaluate, a loop that runs the wrong way).
pub fn largest_gap(body: &Body) -> Result<Option<f64>, String> {
    refuse_mesh(body).map_err(|e| e.to_string())?;
    let record = body.try_record().map_err(|e| e.to_string())?;
    solidcore_ops::record_check::largest_gap(record).map(|g| g.map(|g| g.gap)).map_err(|e| e.to_string())
}

/// The first edge of `body` that runs through the inside of one of its faces
/// ([`solidcore_ops::Body::first_crossing`] on the body's record as SMLib imports it), with the
/// record's indices.
///
/// # Errors
/// The record cannot be made or imported; the test could not run.
pub fn crossing(body: &Body) -> Result<Option<solidcraft_kernel_api::validation::Crossing>, String> {
    let found = crossing_by(body, solidcore_ops::Body::first_crossing)?;
    Ok(found.map(|c| solidcraft_kernel_api::validation::Crossing { edge: c.edge, face: c.face, at: c.at }))
}

/// Whether an edge of the sheet `body` runs through the inside of one of its faces
/// ([`solidcore_ops::Body::first_sheet_crossing`]): [`crossing`] asks a solid's faces only, and
/// says nothing of a sheet's.
///
/// # Errors
/// As [`crossing`].
pub(crate) fn sheet_crossing(body: &Body) -> Result<bool, String> {
    Ok(crossing_by(body, solidcore_ops::Body::first_sheet_crossing)?.is_some())
}

/// The first crossing `find` names in `body`'s record as SMLib imports it.
fn crossing_by(
    body: &Body,
    find: fn(&solidcore_ops::Body, &solidcore_ops::Order) -> solidcore_ops::Result<Option<solidcore_ops::check::Crossing>>,
) -> Result<Option<solidcore_ops::check::Crossing>, String> {
    // a mesh body has no B-rep faces to cross
    if body.is_mesh() {
        return Ok(None);
    }
    let record = brep_record(body).map_err(|e| e.to_string())?;
    let (decoded, order) = solidcore_ops::Body::from_record(&record, true).map_err(|e| e.to_string())?;
    find(&decoded, &order).map_err(|e| e.to_string())
}

/// Whether `body` passes through itself at one of `count` planes between each two neighbours of
/// `planes` ([`solidcore_ops::Body::crosses_between`]), also where no edge runs through a face.
///
/// # Errors
/// The record cannot be made or imported; the body could not be cut.
pub(crate) fn crosses_between(body: &Body, planes: &[solidcore_record::Plane], count: u32) -> Result<bool, String> {
    let record = brep_record(body).map_err(|e| e.to_string())?;
    let (decoded, _) = solidcore_ops::Body::from_record(&record, true).map_err(|e| e.to_string())?;
    let planes: Vec<_> = planes.iter().map(|p| (p.origin.into(), p.normal().into())).collect();
    decoded.crosses_between(&planes, count).map_err(|e| e.to_string())
}

/// Whether the solid `body` passes through itself: an edge runs through a face it does not bound
/// ([`solidcore_ops::Body::first_crossing`]), or a cut across it shows its faces cross, between
/// `planes` or past them ([`solidcore_ops::Body::crosses_anywhere`], at up to `count` planes in
/// each gap). It runs under the stop of the work on this thread.
///
/// # Errors
/// [`crate::KernelError::Stopped`] when stopped; the record cannot be made or imported; the body
/// could not be cut.
pub(crate) fn passes_through_itself(body: &Body, planes: &[solidcore_record::Plane], count: u32) -> crate::Result<bool> {
    let record = brep_record(body)?;
    let planes: Vec<_> = planes.iter().map(|p| (p.origin.into(), p.normal().into())).collect();
    crate::watch::under_stop(|| -> solidcore_ops::Result<bool> {
        let (decoded, order) = solidcore_ops::Body::from_record(&record, true)?;
        Ok(decoded.first_crossing(&order)?.is_some() || decoded.crosses_anywhere(&planes, count)?)
    })
    .map_err(|e| crate::body::ops_failure("looking for where the solid passes through itself", e))
}

fn smlib_validity(body: &Body) -> Option<SmlibCheck> {
    let b = match crate::smlib_body(body) {
        Ok(b) => b,
        Err(e) => {
            let e = e.to_string();
            return Some(if e.contains("not supported yet") { SmlibCheck::NotSupported(e) } else { SmlibCheck::Invalid(e) });
        }
    };
    Some(match b.check(solidcraft_smlib::CheckLevel::All) {
        Ok(r) if r.is_valid() => SmlibCheck::Valid,
        Ok(r) => SmlibCheck::Invalid(format!("SMLib check: {r}")),
        Err(e) => SmlibCheck::Invalid(format!("SMLib check: {e}")),
    })
}

/// Where every kernel call that fails from now on leaves its inputs for replay
/// (`solidcraft_smlib::set_dump_dir`: the call and its B-reps, which `Brep::read` reads back);
/// `None` stops it.
pub fn smlib_dump_dir(dir: Option<&std::path::Path>) {
    solidcraft_smlib::set_dump_dir(dir);
}

/// The construction paths the blends tried since the last call, as JSON Lines
/// (`solidcore::attempts`; empty unless the feature `solidcore-attempts` is on), and a fresh log.
#[must_use]
pub fn blend_attempts_jsonl() -> String {
    solidcore_ops::attempts::take_jsonl()
}

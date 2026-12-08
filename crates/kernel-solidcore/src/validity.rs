//! Is a body one valid solid? The kernel regression rig (`tests/kernel-cases`) asks this of every
//! result: the schema 4 record's structure and geometry (`Brep::validate`, `check_geometry`),
//! and SMLib's own check of the same record.

use crate::Body;
use crate::native::brep_record_ref;

/// What the validity checks found for one body. `Err` holds why a check failed.
#[derive(Clone, Debug)]
pub struct Validity {
    /// The record: structure, then geometry against topology within tolerances.
    pub record: Result<(), String>,
    /// SMLib's `check(All)` of the record.
    pub smlib: Option<SmlibCheck>,
}

/// SMLib's verdict on a body.
#[derive(Clone, Debug)]
pub enum SmlibCheck {
    Valid,
    Invalid(String),
    /// The record can't be built in SMLib yet (a geometry kind the conversion doesn't take): no
    /// verdict, and no fault of the body's.
    NotSupported(String),
}

impl Validity {
    pub fn ok(&self) -> bool {
        self.record.is_ok() && !matches!(self.smlib, Some(SmlibCheck::Invalid(_)))
    }
}

/// Runs every validity check this build has on `body`.
pub fn validity(body: &Body) -> Validity {
    let record = brep_record_ref(body).map_err(|e| e.to_string());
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
    let record = brep_record_ref(body).map_err(|e| e.to_string())?;
    solidcore_ops::record_check::largest_gap(record).map(|g| g.map(|g| g.gap)).map_err(|e| e.to_string())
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

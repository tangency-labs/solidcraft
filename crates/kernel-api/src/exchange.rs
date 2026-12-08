//! File exchange helpers ([`Exchange`]) that the application's own writers use beside a kernel's
//! import and export: the text of a STEP string, and a record written as STEP. The records are
//! the body format (`solidcore_record::brep::Brep`). CADIR (cadmpeg's neutral CAD model) is not
//! part of the interface: foreign formats come in through the application's readers and cross to
//! the kernel as records (RFC 0021, `docs/rfcs/0021-cadmpeg-boundary.md`).

use solidcore_record::brep::Brep;

pub use solidcore_record::brep::Surface;

use crate::Backend;

/// Why a record could not be written as native STEP geometry.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StepRefused(pub String);

/// The exchange helpers of one kernel ([`crate::OpKind::Exchange`]).
pub trait Exchange: Backend {
    /// `text` as a STEP string literal: quoted, with its quotes and backslashes escaped and the
    /// characters outside STEP's basic set written as its escapes.
    fn step_string(&self, text: &str) -> String;
    /// A record's solids and sheets as STEP part 21, using parameter surfaces for faces selected
    /// by `use_form`, for exchange formats that cannot represent those analytic surface kinds.
    /// Non-finite geometry is refused.
    fn step_brep_with_forms(&self, record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused>;
}

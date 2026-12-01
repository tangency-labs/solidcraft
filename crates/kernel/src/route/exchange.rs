//! The router's exchange helpers ([`solidcraft_kernel_api::Exchange`]), and CADIR (cadmpeg's
//! neutral CAD model) read into records and written from them. CADIR is the application's reader
//! and writer, not part of the kernel interface (RFC 0021): its records cross to a kernel as any
//! record does. It is solidcore's today.

use cadmpeg_ir::document::{CadIr, Model};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, RegionId};
use solidcore_record::brep::{Brep, Surface};
use solidcraft_kernel_api::{Exchange, OpKind, StepRefused};

use super::{Which, which};
use crate::backend::Solidcore;

/// `text` as a STEP string literal, quoted and escaped.
pub fn step_string(text: &str) -> String {
    match which(OpKind::Exchange) {
        Which::Solidcore => Solidcore.step_string(text),
    }
}

/// A record as native STEP geometry, substituting parameter forms for selected analytic surfaces.
pub fn step_brep_with_forms(record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused> {
    match which(OpKind::Exchange) {
        Which::Solidcore => Solidcore.step_brep_with_forms(record, name, use_form),
    }
}

/// One body region of a CADIR model read into a record ([`read_cadir`]).
#[derive(Clone, Debug)]
pub struct CadirRead {
    /// The body's id in the model.
    pub body: String,
    /// Which of the body's regions this is, in its order (from 0).
    pub region: usize,
    /// The record, in the model's coordinates (no placement applied).
    pub brep: Brep,
    /// Each record face's face in the model, by its index in the model's faces, in the record's
    /// face order.
    pub face_origin: Vec<u64>,
    /// No shell bounds a region: a body of open shells only.
    pub sheet: bool,
    /// What was repaired or noted on the way, in words.
    pub notes: Vec<String>,
    /// Where the body's placement puts the record (column-major 4 x 4, millimetres), when it
    /// moves it.
    pub placement: Option<[[f64; 4]; 4]>,
    /// Why the region was refused whole, where it came in as an open surface of the faces that
    /// read; `None` where it read as given.
    pub opened: Option<String>,
}

/// A body region of a CADIR model that could not be read, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct CadirFailure {
    /// The body's id in the model.
    pub body: String,
    /// Which of the body's regions this is, in its order (from 0).
    pub region: usize,
    /// Why the region was not read, in words.
    pub message: String,
}

/// Every body region of a CADIR model: those read and those refused.
#[derive(Clone, Debug, Default)]
pub struct CadirBodies {
    /// The regions read into records, in the model's order.
    pub read: Vec<CadirRead>,
    /// The regions that could not be read.
    pub failures: Vec<CadirFailure>,
}

/// A record written into a CADIR model as one body ([`write_cadir`]).
#[derive(Clone, Debug)]
pub struct CadirWritten {
    /// The body.
    pub body: BodyId,
    /// Its regions, in the record's order.
    pub regions: Vec<RegionId>,
    /// Each record face's CADIR face, by the record's face index.
    pub faces: Vec<Option<FaceId>>,
    /// Each record edge's CADIR edge, by the record's edge index.
    pub edges: Vec<Option<EdgeId>>,
}

/// Why a record could not be written into CADIR ([`write_cadir`]): what CADIR cannot
/// hold or refuses, in the kernel's words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CadirRefused(pub String);

/// Every body region of `ir` read into a record, its pcurves without a closed form made as a STEP
/// import's are ([`crate::import_trims`]).
pub fn read_cadir(ir: &CadIr) -> CadirBodies {
    crate::backend::exchange::read_cadir(ir)
}

/// `record` appended to `model` as one body named `name`, its ids `<id_prefix>:<kind>#<key>`. A
/// record CADIR cannot hold is [`CadirRefused`] with the kernel's words.
pub fn write_cadir(model: &mut Model, record: &Brep, id_prefix: &str, name: Option<&str>) -> Result<CadirWritten, CadirRefused> {
    crate::backend::exchange::write_cadir(model, record, id_prefix, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_routed_exchange_is_solidcores() {
        for text in ["plain", "it's", "back\\slash", "Grüße"] {
            assert_eq!(step_string(text), solidcore_step::write::string(text));
        }
        let made = crate::box_solid(solidcore_record::Vec3::new(0.0, 0.0, 0.0), solidcore_record::Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let record = made.record();
        let mut routed = Model::default();
        let mut direct = Model::default();
        let w = write_cadir(&mut routed, record, "solidcraft:part-1", Some("box")).unwrap();
        let d = solidcore_cadir::write_body(&mut direct, record, "solidcraft:part-1", Some("box")).unwrap();
        assert_eq!(routed, direct);
        assert_eq!((&w.body, &w.regions, &w.faces, &w.edges), (&d.body, &d.regions, &d.faces, &d.edges));
        // a record CADIR refuses carries solidcore's words whole
        let mut bad = record.clone();
        bad.faces.clear();
        let words = solidcore_cadir::write_body(&mut Model::default(), &bad, "solidcraft:part-2", None).unwrap_err().to_string();
        assert_eq!(write_cadir(&mut Model::default(), &bad, "solidcraft:part-2", None).unwrap_err(), CadirRefused(words));
    }
}

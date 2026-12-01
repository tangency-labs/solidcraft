//! solidcore's exchange helpers ([`Exchange`]): each the solidcore call this crate's
//! `services::step` and `services::cadir` gave the application before the interface existed,
//! CADIR's results carried field for field.

use cadmpeg_ir::document::{CadIr, Model};
use solidcore_record::brep::{Brep, Surface};
use solidcraft_kernel_api::{Exchange, StepRefused};

use crate::route::{CadirBodies, CadirFailure, CadirRead, CadirRefused, CadirWritten};

use super::Solidcore;

impl Exchange for Solidcore {
    fn step_string(&self, text: &str) -> String {
        solidcore_step::write::string(text)
    }

    fn step_brep_with_forms(&self, record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused> {
        use solidcore_step::write::{GeomWriter, Writer, topology};
        let mut writer = Writer::new();
        topology::brep_with_forms(&mut GeomWriter::new(&mut writer), record, name, use_form).map_err(StepRefused)?;
        if writer.non_finite() != 0 {
            return Err(StepRefused("native B-rep contains non-finite geometry".into()));
        }
        Ok(writer.file("body.step", "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF"))
    }
}

/// solidcore's CADIR reader ([`crate::read_cadir`]).
pub(crate) fn read_cadir(ir: &CadIr) -> CadirBodies {
    let read = solidcore_cadir::read_bodies(ir, Some(crate::import_trims()));
    CadirBodies {
        read: read
            .read
            .into_iter()
            .map(|r| CadirRead {
                body: r.body,
                region: r.region,
                brep: r.solid.brep,
                face_origin: r.solid.face_origin,
                sheet: r.solid.sheet,
                notes: r.solid.notes,
                placement: r.placement,
                opened: r.opened,
            })
            .collect(),
        failures: read.failures.into_iter().map(|f| CadirFailure { body: f.body, region: f.region, message: f.message }).collect(),
    }
}

/// solidcore's CADIR writer ([`crate::write_cadir`]).
pub(crate) fn write_cadir(model: &mut Model, record: &Brep, id_prefix: &str, name: Option<&str>) -> Result<CadirWritten, CadirRefused> {
    let w = solidcore_cadir::write_body(model, record, id_prefix, name).map_err(|e| CadirRefused(e.to_string()))?;
    Ok(CadirWritten { body: w.body, regions: w.regions, faces: w.faces, edges: w.edges })
}

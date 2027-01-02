//! solidcore's exchange helpers ([`Exchange`]): each the solidcore call this crate's
//! `services::step` gave the application before the interface existed.

use solidcore_record::brep::{Brep, Surface};
use solidcraft_kernel_api::{Exchange, StepRefused};

use super::Solidcore;

impl Exchange for Solidcore {
    fn step_string(&self, text: &str) -> String {
        solidcore_step::write::string(text)
    }

    fn step_with_joining_accuracy(&self, step: String, mm: f64) -> String {
        solidcore_step::units::state_joining_accuracy(step, mm)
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

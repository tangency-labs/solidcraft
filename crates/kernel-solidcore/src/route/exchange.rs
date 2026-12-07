//! The router's exchange helpers ([`solidcraft_kernel_api::Exchange`]). CADIR (cadmpeg's neutral
//! CAD model) is not the kernel's: `crates/cadmpeg` reads and writes it through `solidcore-cadir`
//! (RFC 0021).

use solidcore_record::brep::{Brep, Surface};
use solidcraft_kernel_api::{Exchange, StepRefused};

use crate::backend::Solidcore;

/// `text` as a STEP string literal, quoted and escaped.
pub fn step_string(text: &str) -> String {
    Solidcore.step_string(text)
}

/// A record as native STEP geometry, substituting parameter forms for selected analytic surfaces.
pub fn step_brep_with_forms(record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused> {
    Solidcore.step_brep_with_forms(record, name, use_form)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_routed_exchange_is_solidcores() {
        for text in ["plain", "it's", "back\\slash", "Grüße"] {
            assert_eq!(step_string(text), solidcore_step::write::string(text));
        }
    }
}

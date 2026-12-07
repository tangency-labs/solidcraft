//! The router's exchange helpers ([`solidcraft_kernel_api::Exchange`]), as
//! `solidcraft_kernel::step_string` and `solidcraft_kernel::step_brep_with_forms`. CADIR
//! (cadmpeg's neutral CAD model) is not the kernel's: `crates/cadmpeg` reads and writes it
//! through `solidcore-cadir` (RFC 0021).

use solidcraft_kernel_api::record::brep::{Brep, Surface};
use solidcraft_kernel_api::{Exchange, OpKind, StepRefused};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// `text` as a STEP string literal, quoted and escaped.
#[must_use]
pub fn step_string(text: &str) -> String {
    match which(OpKind::Exchange) {
        Which::Solidcore => Solidcore.step_string(text),
    }
}

/// A record as native STEP geometry, substituting parameter forms for selected analytic surfaces.
///
/// # Errors
/// The kernel's refusal of a record it cannot write.
pub fn step_brep_with_forms(record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused> {
    match which(OpKind::Exchange) {
        Which::Solidcore => Solidcore.step_brep_with_forms(record, name, use_form),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The routed STEP string is solidcore's: quoted, a quote doubled, a backslash and a
    /// character outside ASCII escaped as STEP has them.
    #[test]
    fn the_routed_exchange_is_solidcores() {
        for text in ["plain", "it's", "back\\slash", "Grüße"] {
            assert_eq!(step_string(text), Solidcore.step_string(text));
        }
        assert_eq!(step_string("it's"), "'it''s'");
    }
}

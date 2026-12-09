//! The router's exchange helpers ([`solidcraft_kernel_api::Exchange`]), as
//! `solidcraft_kernel::step_string` and `solidcraft_kernel::step_brep_with_forms`, and the model
//! cache's read of a stored body, [`decode_native_body`], which hands a body another kernel stored
//! back to that kernel. CADIR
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

/// A body the model cache stored, read back from bounded untrusted bytes: solidcore's as it was
/// written, and one a registered kernel stored by that kernel again
/// ([`crate::held_kernel`]). A body of a kernel this run does not ask misses (the design replays).
///
/// # Errors
/// Bytes that are not a stored body, or a body no kernel here reads back.
pub fn decode_native_body(bytes: &[u8]) -> crate::Result<crate::Body> {
    solidcraft_kernel_solidcore::decode_native_body_with(bytes, &crate::held_kernel::restore)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body a registered kernel holds is stored in that kernel's form for the model cache and
    /// read back by that kernel, with no record made either way; a build without that kernel
    /// misses the cache (the design replays).
    #[test]
    fn a_registered_kernel_reads_back_the_bodies_it_stored() {
        use solidcraft_kernel_api::record::Vec3;
        use solidcraft_kernel_probe::{ProbeBox, ProbeKernel};
        let (bytes, back) = crate::held_kernel::with(std::sync::Arc::new(ProbeKernel), || {
            let boxed = crate::box_solid(Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0)).unwrap();
            assert!(boxed.held_body().is_some(), "the probe makes the box");
            let bytes = crate::encode_native_body(&boxed).unwrap();
            let back = decode_native_body(&bytes).unwrap();
            (bytes, back)
        });
        let probe = back.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).expect("the probe holds what it read back");
        let bounds = back.outline_bounds();
        assert_eq!((bounds.min, bounds.max), (Vec3::new(1.0, 2.0, 3.0), Vec3::new(4.0, 5.0, 6.0)));
        assert_eq!(probe.exports(), 0, "{:?}", crate::record_reads().sites);
        assert!(decode_native_body(&bytes).is_err(), "without the probe kernel the cache misses");
    }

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

//! The router's exchange helpers ([`solidcraft_kernel_api::Exchange`]), as
//! `solidcraft_kernel::step_string` and `solidcraft_kernel::step_brep_with_forms`, and the model
//! cache's read of a stored body, [`decode_native_body`], which hands a body another kernel stored
//! back to that kernel. CADIR
//! (cadmpeg's neutral CAD model) is not the kernel's: `crates/cadmpeg` reads and writes it
//! through `solidcore-cadir` (RFC 0021).

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Exchange;
use solidcraft_kernel_api::record::brep::{Brep, Surface};
use solidcraft_kernel_api::{OpKind, StepRefused};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// `text` as a STEP string literal, quoted and escaped; `None` where the build has no kernel to
/// write STEP (the stub build), so a caller keeps what it had rather than write a blank name.
#[must_use]
pub fn step_string(text: &str) -> Option<String> {
    match which(OpKind::Exchange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Some(Solidcore.step_string(text)),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = text;
            None
        }
    }
}

/// A record as native STEP geometry, substituting parameter forms for selected analytic surfaces.
///
/// # Errors
/// The kernel's refusal of a record it cannot write; always in the stub build.
pub fn step_brep_with_forms(record: &Brep, name: &str, use_form: fn(&Surface) -> bool) -> Result<String, StepRefused> {
    match which(OpKind::Exchange) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.step_brep_with_forms(record, name, use_form),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = (record, name, use_form);
            Err(StepRefused(format!("STEP export: {NO_KERNEL}")))
        }
    }
}

/// A body the model cache stored, read back from bounded untrusted bytes: solidcore's as it was
/// written, and one a registered kernel stored by that kernel again
/// ([`crate::held_kernel`]). A body of a kernel this run does not ask misses (the design replays).
///
/// The stub build reads no stored body back: every one misses, and the design replays.
///
/// # Errors
/// Bytes that are not a stored body, or a body no kernel here reads back (in the stub build,
/// every body).
pub fn decode_native_body(bytes: &[u8]) -> crate::Result<crate::Body> {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::decode_native_body_with(bytes, &crate::held_kernel::restore)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = bytes;
        Err(crate::KernelError::Failed(format!("reading a stored body: {NO_KERNEL}")))
    }
}

/// [`decode_native_body`] of `all[range]`, the body's record left in those bytes until something
/// reads its exact geometry ([`crate::Body::load_geometry`]): what a design opened for viewing
/// holds of the bodies its file keeps.
///
/// # Errors
/// As [`decode_native_body`], and a range past the bytes.
pub fn open_stored_body(all: &std::sync::Arc<Vec<u8>>, range: std::ops::Range<usize>) -> crate::Result<crate::Body> {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::open_stored_body(all, range, &crate::held_kernel::restore)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = (all, range);
        Err(crate::KernelError::Failed(format!("reading a stored body: {NO_KERNEL}")))
    }
}

/// The stub build has no kernel to write STEP.
#[cfg(all(test, not(feature = "solidcore")))]
mod stub_tests {
    use super::*;

    #[test]
    fn the_stub_writes_no_step() {
        assert_eq!(step_string("it's"), None, "the stub writes no STEP string, not a blank one");
        let empty = Brep {
            version: solidcraft_kernel_api::record::brep::VERSION,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
        };
        let refused = step_brep_with_forms(&empty, "part", |_| false);
        assert!(refused.is_err_and(|e| e.0.contains(NO_KERNEL)));
    }

    /// The stub reads no stored body back, and keeps no converted import: the model cache misses,
    /// the limits have no parser to tell, and an import store's run is the plain run.
    #[test]
    fn the_stub_reads_no_stored_body_and_keeps_no_import() {
        assert!(decode_native_body(b"anything").is_err_and(|e| e.to_string().contains(NO_KERNEL)));
        crate::set_step_max_bytes(1);
        crate::set_iges_max_bytes(1);
        assert!(crate::step_check_memory(usize::MAX).is_ok());
        struct Nothing;
        impl crate::ImportStore for Nothing {
            fn identity(&self) -> &str {
                "nothing"
            }
            fn read(&self, _key: &str) -> Option<Vec<u8>> {
                None
            }
            fn write(&self, _key: &str, _bytes: &[u8]) {}
        }
        assert_eq!(crate::with_import_store(std::sync::Arc::new(Nothing), || 7), 7);
        crate::set_import_store(None);
        crate::wait_for_kept_imports();
        crate::finish_kept_imports();
    }
}

#[cfg(all(test, feature = "solidcore"))]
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
            assert_eq!(step_string(text), Some(Solidcore.step_string(text)));
        }
        assert_eq!(step_string("it's").as_deref(), Some("'it''s'"));
    }
}

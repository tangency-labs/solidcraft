//! solidcore-cadir, this crate's one use of solidcore (RFC 0021 §3.2): CADIR read into B-rep
//! records and records written into CADIR. It sits behind the `cadir` feature, which every
//! shipped build turns on. Without it (the kernel stub build, docs/design/kernel-layer.md §3, the
//! acceptance test), every body of a file is refused with why, so its mesh comes in where the file
//! shows one, and nothing is written as an exact shape.

#[cfg(feature = "cadir")]
pub(crate) use solidcore_cadir::{Written, read_bodies, restate_stretched_ellipses, seat_vertices_on_poles};

/// `record` appended to `model` as one body named `name`, its ids `<id_prefix>:<kind>#<key>`
/// (`solidcore-cadir`'s writer). A record CADIR cannot hold is refused with solidcore's words.
#[cfg(feature = "cadir")]
pub(crate) fn write_body(
    model: &mut cadmpeg_ir::document::Topology,
    record: &solidcraft_kernel::api::record::brep::Brep,
    id_prefix: &str,
    name: Option<&str>,
) -> Result<Written, String> {
    solidcore_cadir::write_body(model, record, id_prefix, name).map_err(|e| e.to_string())
}

#[cfg(not(feature = "cadir"))]
pub(crate) use off::{Written, read_bodies, restate_stretched_ellipses, seat_vertices_on_poles, write_body};

/// The build without `cadir`: the shapes of solidcore-cadir's answers that this crate reads, and
/// answers that read nothing and write nothing.
#[cfg(not(feature = "cadir"))]
#[allow(dead_code)] // the read and written shapes are never made here
mod off {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{BodyId, FaceId};
    use solidcraft_kernel::api::record::brep::Brep;

    const WHY: &str = "reading and writing exact shapes through CADIR is not available in this build";

    pub(crate) struct Written {
        pub body: BodyId,
        pub faces: Vec<Option<FaceId>>,
    }

    pub(crate) struct Solid {
        pub brep: Brep,
        pub face_origin: Vec<u64>,
        pub sheet: bool,
        pub notes: Vec<String>,
    }

    pub(crate) struct Read {
        pub body: String,
        pub solid: Solid,
        pub placement: Option<[[f64; 4]; 4]>,
        pub opened: Option<String>,
    }

    pub(crate) struct Failure {
        pub body: String,
        pub message: String,
    }

    pub(crate) struct Bodies {
        pub read: Vec<Read>,
        pub failures: Vec<Failure>,
    }

    /// Every body refused, with why.
    pub(crate) fn read_bodies<T: ?Sized>(ir: &CadIr, _trims: Option<&T>) -> Bodies {
        let failures = ir.geometry.bodies.iter().map(|b| Failure { body: b.id.as_str().to_string(), message: WHY.into() }).collect();
        Bodies { read: Vec::new(), failures }
    }

    /// Nothing restated: the STEP writer leaves out the edges it has no form for, with a warning.
    pub(crate) fn restate_stretched_ellipses(_: &mut CadIr) {}

    /// Nothing moved: the STEP file states the points as the model has them.
    pub(crate) fn seat_vertices_on_poles(_: &mut CadIr) {}

    /// Nothing written: the caller writes the body's mesh, or says why it could not.
    pub(crate) fn write_body(_: &mut cadmpeg_ir::document::Topology, _: &Brep, _: &str, _: Option<&str>) -> Result<Written, String> {
        Err(WHY.into())
    }
}

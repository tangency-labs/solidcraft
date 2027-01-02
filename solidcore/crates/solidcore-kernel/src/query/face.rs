//! Face, shell and region queries, split by the owning port unit.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`,
//! `source/SMLib/src/SmShell.cpp`, `source/SMLib/src/SmRegion.cpp`,
//! `source/SM_API/src/SmApiCurves.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`p1`] | unit `query.face_p1` |
//! | [`p2`] | unit `query.face_p2` |
//! | [`p3`] | unit `query.face_p3` |
//! | [`p4`] | unit `query.face_p4` |
//!
//! Deviations: methods become functions over arena ids; see the unit modules.

pub(crate) mod bounds_memo;
pub(crate) mod outline_memo;
pub mod p1;
pub mod p2;
pub mod p3;
pub mod p4;
pub(crate) mod reach;

// Supported public paths; numbered modules are implementation partitions.
pub use bounds_memo::{key_of_face, key_of_faces, FacesKey};
pub use p1::{calculate_bounding_box, calculate_shell_bounding_box};

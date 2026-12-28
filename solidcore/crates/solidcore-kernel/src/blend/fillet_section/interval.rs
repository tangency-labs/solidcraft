//! Rounded interval arithmetic for the G^n section's certificate and the kernel's other proofs:
//! `cad-geom`'s [`Ivl`] and its rounding, re-exported here so the kernel and an application
//! compute certified bounds with one implementation.
//!
//! Fork: `sm_Ivl` and its helpers in `source/SMLib/src/SmFilletSection.cpp`
//! (tangency-labs/smlib@11ea2d9); see [`super`] for the table.

pub use cad_geom::interval::{
    atan2_enclosed, box3, cmax, cmin, round_down, round_up, sin_cos_certified, tan_certified, Ivl,
    ATAN2_ERR,
};

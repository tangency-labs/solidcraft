//! # solidcore
//!
//! A boundary-representation (B-rep) solid modeling kernel in safe Rust: a port of
//! NVIDIA's SMLib (`source/SMLib` and `source/SM_API` of
//! <https://github.com/NVIDIA-Omniverse/usd-brep>, commit `c9c5979`, Apache-2.0).
//!
//! Solids are exact: topology (shells, faces, loops, edges, vertices) is bound to
//! analytic and NURBS geometry. Every ported unit is checked side by side against the
//! upstream C++ through `solidcore-ffi`: identical topology and values within `1e-9`
//! relative.
//!
//! ## Design
//!
//! - **No global state.** All tolerances, the deterministic RNG and caches live in a
//!   [`Kernel`] value that is passed to operations (upstream's `SmContext`).
//! - **Arena topology.** A [`Brep`] owns flat arenas of records addressed by typed ids
//!   ([`FaceId`], [`EdgeId`], ...), never pointers.
//! - **Errors are values.** Every fallible operation returns [`Result`] with a
//!   [`SolidError`] naming the operation and entity involved; library code never panics
//!   on input-derived data.
//! - **Deterministic and portable.** No clock, no address-dependent ordering, no
//!   `unsafe`; builds for `wasm32-unknown-unknown`.
//!
//! ## Public paths
//!
//! Consumer entry points are explicitly re-exported from their named modules, for
//! example [`topology::brep::faces`], [`topology::face::uv_domain`] and
//! [`blend::fillet_law::FilletLaw`]. These paths are the supported API and
//! remain available when implementation partitions change. Numbered `p1`, `p2`,
//! etc. modules remain public for compatibility; prefer the named-module exports
//! for new code. A stable path does not imply that every algorithm branch is
//! implemented; operations retain their documented errors and limitations.
//!
//! ## Modules
//!
//! Foundation: [`math`], [`error`], [`kernel`], [`limits`], [`topology`], [`geom`]. Algorithm layers (filled
//! in as units are ported, see the port's unit plan): [`nurbs`], [`curve`],
//! [`surface`], [`intersect`], [`boolean`], [`blend`], [`offset`], [`heal`], [`mass`],
//! [`query`], [`sweep`], [`primitive`]; [`dogbone`], the reliefs a router cuts into inside corners.
#![forbid(unsafe_code)]

pub mod error;
pub mod kernel;
pub mod limits;
pub mod math;
pub mod topology;

pub mod attempts;
mod beside;
pub mod blend;
pub mod boolean;
pub mod curve;
pub mod eval;
pub mod geom;
pub mod heal;
pub mod intersect;
pub mod mass;
pub mod nurbs;
pub mod offset;
pub mod primitive;
pub mod prism;
pub mod profile;
pub mod query;
pub mod surface;
pub mod sweep;

pub use beside::{among_workers, count_apart, work_out_beside, works_alone, Beside};
pub use error::EntityRef;
pub use error::Result;
pub use error::SolidError;
pub use heal::face_props::Tri;
pub use kernel::Caches;
pub use kernel::CancelToken;
pub use kernel::Kernel;
pub use kernel::KernelOptions;
pub use kernel::Rng;
pub use kernel::Tolerances;
pub use math::Point2;
pub use math::Point3;
pub use math::Transform;
pub use math::Vec2;
pub use math::Vec3;
/// Work kept to one thread ([`solidcore_par::alone`]), for the crates that start threads of their own.
pub use solidcore_par::{alone_if, is_alone};
pub use topology::Brep;
pub use topology::BrepId;
pub use topology::EdgeId;
pub use topology::FaceId;
pub use topology::LoopId;
pub use topology::ShellId;
pub use topology::VertexId;

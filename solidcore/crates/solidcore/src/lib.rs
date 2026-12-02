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
//! [`blend::fillet_executive::FilletLaw`]. These paths are the supported API and
//! remain available when implementation partitions change. Numbered `p1`, `p2`,
//! etc. modules remain public for compatibility; prefer the named-module exports
//! for new code. A stable path does not imply that every algorithm branch is
//! implemented; operations retain their documented errors and limitations.
//!
//! ## Modules
//!
//! Foundation: [`math`], [`error`], [`kernel`], [`limits`], [`topology`], [`geom`]. Algorithm layers (filled
//! in as units are ported, see `plan/modules.toml`): [`nurbs`], [`curve`],
//! [`surface`], [`intersect`], [`boolean`], [`blend`], [`offset`], [`heal`], [`mass`],
//! [`query`], [`sweep`], [`primitive`]; [`dogbone`], the reliefs a router cuts into inside corners.
#![forbid(unsafe_code)]

pub mod error;
pub mod kernel;
pub mod limits;
pub mod math;
pub mod mesh_reconstruction;
pub mod topology;

pub mod blend;
pub mod boolean;
pub mod cam;
pub mod cell_grid;
pub mod curve;
pub mod deform;
pub mod develop;
pub mod dogbone;
pub mod eval;
pub mod faceted_exchange;
pub mod finger_joint;
pub mod gap_wedge;
pub mod geom;
pub mod heal;
pub mod hlr;
pub mod intersect;
pub mod line_split;
pub mod living_hinge;
pub mod mass;
pub mod mesh_reduce;
pub mod nurbs;
pub mod offset;
pub mod plate_contact;
pub mod primitive;
pub mod prism;
pub mod profile;
pub mod query;
pub mod surface;
pub mod sweep;
pub mod tab_slot;
pub mod teeth;
pub mod threads;
pub mod vertex_chamfer;
pub mod weld_symbol;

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
pub use topology::Brep;
pub use topology::BrepId;
pub use topology::EdgeId;
pub use topology::FaceId;
pub use topology::LoopId;
pub use topology::ShellId;
pub use topology::VertexId;

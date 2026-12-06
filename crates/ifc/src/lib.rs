//! IFC (ISO 16739) import and export: the building model an IFC file holds, and the mapping
//! between it and files in the ISO 10303-21 (STEP physical file) encoding, for the schema
//! versions IFC2X3, IFC4 and IFC4X3.
//!
//! ```text
//! IfcModel
//!   Project ── Site ── Building ── Storey ── Element ── Opening
//!   materials, layer sets, georeference          each with its GlobalId
//! ```
//!
//! The crate maps IFC records and calls the kernel adapter for source geometry. An element knows
//! its geometry only as the names of the bodies that show it ([`Element::geometry_refs`]);
//! [`bodies::build`] turns a file into the bodies to make (triangle meshes, and extrusions a
//! kernel can build as exact solids) and the tree of storeys and assemblies they lie in;
//! [`sweep`] gives such an extrusion and its openings as the sweeps a kernel builds them from.
//! Lengths are millimetres throughout.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
#![forbid(unsafe_code)]

mod advanced;
pub mod bodies;
pub mod catalog;
pub mod csg;
pub mod export;
mod faceted_exchange;
pub mod geometry;
pub mod georef;
pub mod ids;
pub mod import;
pub use faceted_exchange::mend;
pub mod model;
pub mod pierce;
pub mod pset;
pub mod pset_catalog;
pub mod quantities;
pub mod schema;
mod shapes;
pub mod step;
pub mod sweep;
pub mod watch;

pub use bodies::{Body, Built, Shape, Slot, build, build_watched};
pub use export::{ExportBrep, ExportElement, ExportInput, NativeBrep, export_ifc};
pub use geometry::{CIRCLE_SIDES, Extrusion, Mesh, Placement};
pub use georef::Georeference;
pub use ids::GlobalId;
pub use import::{ImportedElement, ImportedGeometry, ImportedModel, import_ifc, import_ifc_watched};
pub use model::{
    Building, ColdFormedProfile, Element, ElementClass, Holder, IfcModel, Layer, LayerSet, Look, Material, Opening, ProfileKind, ProjectInfo, Site,
    Storey,
};
pub use pset::{PValue, Property, PropertySet};
pub use quantities::{ElementQuantities, Quantity, QuantitySet, QuantityValue};
pub use schema::IfcVersion;
pub use watch::{CANCELLED, Unwatched, Watch};

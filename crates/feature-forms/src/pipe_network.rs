//! Settings and source records for editable network pipes.
use super::{Cage, Result, bad};
use cad_values::Vec3;
use std::collections::BTreeMap;

mod build;
mod source;
pub use build::{BuiltPipe, EndShape, PipeSettings, SegmentGeometry, SegmentOverride};
pub use source::{BranchSettings, Network, swept_path};

/// An already evaluated source curve. Keys are persistent CAD/sketch identities;
/// polyline samples describe its arc length, rather than editable cage vertices.
#[derive(Clone, Debug)]
pub struct PathEdge {
    pub key: String,
    pub points: Vec<Vec3>,
    /// The curve's own direction at its first and last point, where the caller can read it: the
    /// `directions` a flat end of a pipe hands to `PipeGeometry::sweep`.
    pub tangents: [Option<Vec3>; 2],
}
#[derive(Clone, Debug)]
pub struct Chain {
    pub key: String,
    pub edges: Vec<(usize, bool)>,
    pub nodes: [usize; 2],
    pub closed: bool,
}

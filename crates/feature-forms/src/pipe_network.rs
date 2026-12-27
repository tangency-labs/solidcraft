//! Settings and source records for editable network pipes.
use super::{Cage, Result, bad};
use solidcraft_values::Vec3;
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
}
#[derive(Clone, Debug)]
pub struct Chain {
    pub key: String,
    pub edges: Vec<(usize, bool)>,
    pub nodes: [usize; 2],
    pub closed: bool,
}

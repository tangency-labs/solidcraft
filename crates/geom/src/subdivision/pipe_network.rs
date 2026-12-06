//! Settings and source records for editable network pipes.
use super::{Cage, Result, bad};
use solidcore_record::Vec3;
use std::collections::BTreeMap;

mod build;
pub use build::{BuiltPipe, PipeSettings, SegmentGeometry, SegmentOverride};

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

//! Authoritative source kept by a Partdown container. Cloned with undo/redo snapshots.
//! These entries are written by IO, separately from the legacy JSON document.

use std::collections::BTreeMap;

/// Immutable bytes and identity of one independently versioned fit contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContractBinding {
    pub target: String,
    pub id: String,
    pub revision: String,
    pub sha256: String,
    pub bytes: Vec<u8>,
}

/// UTF-8 input to the Partdown reader. The keys in `modules` are logical import paths
/// relative to the root. They never authorize a host file read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PartSource {
    pub root: String,
    pub modules: BTreeMap<String, String>,
    /// Unmodified STEP, STL, SVG and DXF bytes addressed by archive-relative name.
    pub assets: BTreeMap<String, Vec<u8>>,
    pub contracts: Vec<ContractBinding>,
}

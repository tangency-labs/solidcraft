//! The router's body topology, as `solidcraft_kernel::topology`: kernel-api's walk into canonical
//! order and the topology it gives, in every build, and solidcore's renumbering of a held body's
//! history in the build with it.

pub use solidcraft_kernel_api::topology::{
    BodyTopology, Numbering, TopoEdge, TopoLoop, TopoUse, Topology, TopologyError, Uses, canonical, of_record, record_topology,
};
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::topology::renumber_history;

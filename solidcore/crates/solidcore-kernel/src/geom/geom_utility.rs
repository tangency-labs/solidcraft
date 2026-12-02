//! Free geometric utility functions (`smgu_*`): distances, segment, circle, plane,
//! sphere and ellipse intersections, best-fit shapes, small dense matrices and
//! curve continuity.
//!
//! Upstream: `source/SMLib/src/SmGeomUtility.cpp`, `source/SMLib/inc/SmGeomUtility.h`.
//! The file is split over several plan units (`geom.geom_utility_p1`, `_p2`, ...);
//! each lives in its own submodule.

pub mod p1;
pub mod p2;

// Supported public paths; numbered modules are implementation partitions.
pub use p1::{line_line_closest_point, line_plane_intersect, line_plane_point};
pub use p2::ContinuityType;

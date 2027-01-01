//! Unit tests of kernel modules that need `solidcore-sweep` to build what they test: the
//! kernel's own tests cannot name a crate above it.

mod brep_p5;
mod brep_p9;
mod brep_sheet;
mod brep_side_extend;
mod edgeuse_p3;
mod face_assert_tests;
mod p2_planar_path;
mod p3_construct;
mod p3_ruled;
mod p3_sweeps;
mod prism_measure;
mod proto_topology_p3;
mod query_curve_surface_gap;
mod surface_p2_issue_892_tests;
mod topology;
mod topology_intersector_curved_strip;

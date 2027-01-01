//! Core geometric value types and tolerance helpers: 2D/3D vectors, extents
//! (bounding boxes and intervals), pseudo boxes, transforms and the `SmTol`
//! tolerance policy.
//!
//! Upstream: `source/SMLib/{inc,src}/SmVector2d`, `SmVector3d`, `SmExtent*`,
//! `SmPseudoBox`, `SmTol`, `SmTransform`, `SmMatrix` and related `geom.*` units of
//! the port's unit plan.

pub mod a_object;
pub mod affine_fit;
pub mod analytic_contact;
pub mod analytic_sign;
pub mod assert_array;
pub mod attribute;
pub mod axial_section;
pub mod axial_turn;
pub mod axis2_placement;
pub mod certificates;
pub mod certified;
pub mod check_memo;
pub mod content;
pub mod context;
pub mod curve_sweep;
pub mod datum;
/// Planar endpoint incidence through a tolerance grid: cad-geom's, on its plain points.
pub use cad_geom::endpoint_incidence;
pub mod expansion;
pub mod extended_levels;
pub mod extent1d;
pub mod extent2d;
pub mod extent3d;
pub mod facing_trough;
pub mod footprint;
pub mod form_fill;
pub mod form_surface_replace;
pub mod geom_utility;
pub mod global_solver;
pub mod grid;
pub mod hash_table;
pub mod interval_vector;
pub mod krawczyk;
pub mod line_query;
pub mod local_solve1d;
pub mod local_solve_nd;
pub mod matrix;
pub mod mesh_edit;
pub mod nurbs_enclosure;
pub mod object;
pub mod ordered_solve;
pub mod parameter_line;
pub mod periodic_extent1d;
pub mod plane_height;
pub mod point_set;
pub mod polar_box;
pub mod polyline;
pub mod polynomial;
pub mod pseudo_box;
pub mod regularized_fit;
pub mod revolve_plane;
/// Outward-rounded gap bounds between rational rims: `solidcore-nurbs`, shared with the applications.
pub use solidcore_nurbs::rim_coincidence;
pub mod segment_band;
pub mod solution_array;
pub mod spline_interpolation;
pub mod spline_space;
pub mod step_matrix;
pub mod tol;
pub mod tools;
pub mod transform;
pub mod tree;
pub mod vector2d;
pub mod vector3d;

//! Placement maths shared by kernels and the applications on them: affine maps, points and
//! directions on plain numbers (`[f64; 3]`, the row-vector `[[f64; 4]; 4]` map), with no kernel's
//! types. It belongs to no kernel. solidcore's math (`Transform`, `Vec3`) calls it and re-exports
//! nothing of its own for these, so the kernel and an application that places things without a
//! kernel (the stub build, `docs/design/kernel-layer.md` §3) run one implementation.
//!
//! Every function keeps the arithmetic of the kernel code it came from, operation for operation
//! and in the same order, so its results are bit-identical; solidcore's tests pin that.
//!
//! It also thins a triangle mesh for drawing ([`simplify`], display levels of detail), which an
//! application with no kernel needs as much as one with a kernel, and finds the box, cylinder or
//! sphere that best stands in for a closed mesh ([`simple_shape`], a robot export's collisions).
//!
//! The statistics of parts that vary are here too, on plain numbers: normal probabilities
//! ([`normal_tail`]), processes and their repeatable draws ([`process_spread`]), means that move
//! ([`process_drift`]), values that vary together ([`correlation`], [`shared_spread`]), what a count
//! of failures proves ([`failure_limit`]) and the clearance a chain of toleranced lengths leaves
//! ([`tolerance_stack`]).
#![forbid(unsafe_code)]

pub mod aabb2;
pub mod about_line;
pub mod affine;
pub mod analytic;
pub mod annotation;
pub mod arc_bands;
pub mod arc_fit;
pub mod arc_plane;
pub mod arc_start;
pub mod axis_geom;
pub mod ball_corner;
pub mod ball_touch;
pub mod bands;
pub mod bend_clearance;
pub mod bend_corner;
pub mod bend_end;
pub mod bend_side;
mod bernstein;
pub mod beside_arc;
pub mod bezier;
pub mod blend_groups;
pub mod blended_curve;
pub mod box2;
pub mod box_parts;
pub mod box_vertex;
pub mod branch_foot;
pub mod buffer;
pub mod cable_split;
pub mod cage_limit;
pub mod cage_merge;
pub mod cage_profile;
pub mod cage_symmetry;
pub mod carried;
pub mod cell_pairs;
pub mod chain;
pub mod channel_cut;
pub mod channel_walls;
pub mod chord_step;
pub mod circle_points;
pub mod cleat_layout;
#[cfg(test)]
mod cleat_layout_tests;
pub mod close_points;
pub mod conic_segment;
pub mod constraint;
pub mod corner_section;
pub mod correlation;
pub mod cover;
pub mod crowned_face;
pub mod csg;
pub mod curve_joins;
pub mod curved;
pub mod cylinder;
pub mod det;
pub mod dimension;
pub mod dimension_snap;
pub mod dished_line;
pub mod disjoint;
pub mod drawing_break;
pub mod edge_ends;
pub mod edge_line;
pub mod edge_sides;
pub mod eigen;
pub mod ellipse_distance;
pub mod emboss_patch;
pub mod endpoint_incidence;
pub mod exact;
pub mod expected_measure;
pub mod export_mesh;
pub mod extrude;
pub mod facet_side;
pub mod facing;
pub mod failure_limit;
pub mod fair_chain;
pub mod fillet_reach;
pub mod film_rays;
pub mod flat_loop;
pub mod fold;
pub mod foot_channel;
pub mod foot_outline;
pub mod forms;
pub mod frame;
pub mod guide;
pub mod half_spaces;
pub mod hash;
pub mod heavier_glyph;
pub mod helix;
pub mod helix_hatch;
pub mod helix_mesh;
pub mod hermite;
pub mod hole_wall;
pub mod in_line;
pub mod interval;
pub mod isolated;
pub mod junction;
pub mod label_place;
pub mod lay_against;
pub mod lead_in;
pub mod leader_bend;
pub mod lean_geom;
pub mod lean_seam;
pub mod least;
pub mod least_width;
pub mod leg_angle;
pub mod line_pair;
pub mod line_turn;
pub mod linear_range;
pub mod loop_close;
pub mod loop_corner;
pub mod loop_flatten;
pub mod loop_lines;
pub mod loop_match;
pub mod mass;
pub mod mesh_facet;
pub mod mesh_qualification;
pub mod mesh_radius;
pub mod mirror_image;
pub mod mitre_box;
pub mod moved_end;
pub mod moved_profile;
pub mod narrow_bump;
pub mod near_points;
pub mod normal_frames;
pub mod normal_tail;
pub mod numbered;
pub mod offset_ends;
pub mod opposite_rounds;
pub mod outline_shapes;
pub mod outline_side;
pub mod over_face;
pub mod panel_drill;
pub mod paper_snap;
pub mod parted;
pub mod passing;
pub mod path;
pub mod path_corner;
pub mod placed_copy;
pub mod placement3;
pub mod placement_chain;
pub mod places;
pub mod planar;
pub mod planar_shapes;
pub mod plane_geom;
pub mod plate_layout;
#[cfg(test)]
mod plate_layout_tests;
pub mod plate_samples;
pub mod point_layout;
pub mod polyline;
pub mod process_drift;
pub mod process_spread;
pub mod profile;
pub mod profile_rounds;
pub mod random_shapes;
pub mod raster;
pub mod ray_frame;
pub mod retained_triangle;
pub mod ribbon;
pub mod rigid;
pub mod rigid_match;
pub mod rim_pairing;
#[cfg(test)]
mod rim_pairing_tests;
pub mod ring;
pub mod ring_passes;
pub mod ring_section;
pub mod rolling_circle;
pub mod round_corner;
pub mod round_dome;
pub mod round_form;
pub mod round_reach;
pub mod round_step;
pub mod round_toes;
pub mod rounded_line;
pub mod row_layout;
pub mod run;
pub mod runs_along;
pub mod scatter;
pub mod seam_bead;
pub mod seam_marks;
pub mod section_axes;
pub mod section_line;
pub mod section_path;
pub mod section_points;
pub mod segment_crossings;
pub mod shadow_strips;
pub mod shared_spread;
pub mod sheet_corner;
pub mod sheet_crossing;
pub mod sheet_gain;
pub mod sheet_round;
pub mod sheet_section;
pub mod sheet_side;
pub mod sheet_tear;
pub mod sheet_walls;
pub mod simple_region;
pub mod simple_shape;
pub mod simplify;
pub mod size_walls;
pub mod sketch;
pub mod slant;
pub mod space_points;
pub mod space_section;
#[cfg(test)]
mod space_section_tests;
pub mod split_curve;
pub mod spread;
pub mod spread_sum;
pub mod stepped_lines;
pub mod stock_surf;
pub mod strip;
pub mod surf;
pub mod symmetry;
pub mod tangent_draft;
pub mod taper;
#[cfg(test)]
mod test_rng;
pub mod thickness_ramp;
pub mod tolerance_stack;
pub mod torus_view;
pub mod touch;
pub mod track;
pub mod trial_counts;
pub mod tube_collar;
pub mod turned_wall;
#[cfg(test)]
mod unit_vec3_tests;
pub mod values;
pub mod vec_geom;
pub mod vector;
pub mod view_orientation;
pub mod view_part;
pub mod wide_ring;

/// The vector maths traits ([`vec_geom`]), for a glob import.
pub mod prelude {
    pub use crate::plane_geom::PlaneGeom as _;
    pub use crate::profile::{Loop2Geom as _, Region2Geom as _, Seg2Geom as _};
    pub use crate::vec_geom::Vec2Geom as _;
    pub use crate::vec_geom::Vec3Geom as _;
}

pub use aabb2::{Aabb2, EdgeSnap, Snapped};
pub use box2::Box2;
pub use values::{Aabb3, UnitVec3};

/// A computation refused for its input (numbers that are not finite, a map that cannot be
/// formed). Its words are the kernel's for the same refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid argument")
    }
}

impl std::error::Error for Refused {}

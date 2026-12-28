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
//! application with no kernel needs as much as one with a kernel.
#![forbid(unsafe_code)]

pub mod aabb2;
pub mod about_line;
pub mod affine;
pub mod annotation;
pub mod arc_fit;
pub mod ball_corner;
pub mod bend_corner;
pub mod bend_end;
pub mod bends;
pub mod beside_arc;
pub mod bezier;
pub mod blend_groups;
pub mod blended_curve;
pub mod box2;
pub mod box_vertex;
pub mod branch_foot;
pub mod cage_symmetry;
pub mod carried;
pub mod cell_pairs;
pub mod chain;
pub mod channel_cut;
pub mod channel_walls;
pub mod chord_step;
pub mod circle_points;
pub mod constraint;
pub mod corner_section;
pub mod crowned_face;
pub mod cylinder;
pub mod det;
pub mod dimension;
pub mod dished_line;
pub mod drawing_break;
pub mod eigen;
pub mod ellipse_distance;
pub mod emboss_patch;
pub mod endpoint_incidence;
pub mod exact;
pub mod extrude;
pub mod fair_chain;
pub mod fold;
pub mod foot_channel;
pub mod foot_outline;
pub mod forms;
pub mod frame;
pub mod hash;
pub mod helix;
pub mod interval;
pub mod leader_bend;
pub mod lean_geom;
pub mod lean_seam;
pub mod leg_angle;
pub mod line_turn;
pub mod loop_close;
pub mod loop_corner;
pub mod loop_flatten;
pub mod loop_lines;
pub mod mass;
pub mod mesh_qualification;
pub mod numbered;
pub mod outline_side;
pub mod over_face;
pub mod path;
pub mod placed_copy;
pub mod placement3;
pub mod places;
pub mod planar;
pub mod planar_shapes;
pub mod plane_geom;
pub mod plate_layout;
pub mod plate_samples;
pub mod point_layout;
pub mod polyline;
pub mod profile;
pub mod random_shapes;
pub mod ray_frame;
pub mod retained_triangle;
pub mod ribbon;
pub mod rigid;
pub mod ring;
pub mod ring_passes;
pub mod ring_section;
pub mod rolling_circle;
pub mod round_corner;
pub mod round_dome;
pub mod round_form;
pub mod round_toes;
pub mod rounded_line;
pub mod run;
pub mod seam_bead;
pub mod seam_marks;
pub mod section_axes;
pub mod section_path;
pub mod section_points;
pub mod sheet_side;
pub mod simple_region;
pub mod simplify;
pub mod sketch;
pub mod slant;
pub mod space_points;
pub mod space_section;
pub mod stock_surf;
pub mod strip;
pub mod surf;
pub mod symmetry;
pub mod taper;
pub mod torus_view;
pub mod track;
pub mod tube_collar;
pub mod turned_wall;
pub mod values;
pub mod vec_geom;
pub mod vector;
pub mod view_orientation;

#[cfg(test)]
mod plate_layout_tests;
#[cfg(test)]
mod space_section_tests;
#[cfg(test)]
mod unit_vec3_tests;

/// The vector maths traits ([`vec_geom`]), for a glob import.
pub mod prelude {
    pub use crate::plane_geom::PlaneGeom as _;
    pub use crate::profile::{Loop2Geom as _, Region2Geom as _, Seg2Geom as _};
    pub use crate::vec_geom::Vec2Geom as _;
    pub use crate::vec_geom::Vec3Geom as _;
}

pub use aabb2::Aabb2;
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

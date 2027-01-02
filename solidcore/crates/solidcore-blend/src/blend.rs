//! Blends: constant-radius fillets, chamfers, fillet removal on solid edges, and
//! defeaturing.
//!
//! Upstream: `SmFilletExecutive`, `SmFilletSolver`, `SmFilletStandardSolver`,
//! `SmFilletCustomSolver`, `SmFilletCorner`, `SmFilletGeom`, `SmFilletIntersector`,
//! `SmFilletRemoval`, `SmCurveFilletExecutive`, `SmFeatureExecutive` in `source/SMLib`, and
//! `SM_API/SmApiFillets`.

pub mod apex_cone;
pub mod ball_filled;
pub mod band_islands;
pub mod band_room;
pub mod blend_corner;
pub mod blend_refusal;
pub mod bore_cone;
pub use solidcore_kernel::blend::blend_setback;
pub mod carried_face;
pub mod chain_seams;
pub mod chain_touches;
pub mod chamfer_section;
pub mod chamfer_side;
pub mod closed_rim;
pub mod consume;
pub mod contact_crossings;
pub mod cut_apart;
pub use solidcore_kernel::blend::definition_check;
pub mod edge_support;
pub mod end_past_corner;
pub mod exact_round;
pub mod feature_executive;
pub mod fill_past_flat;
pub mod fill_past_rim;
pub mod fill_to_mitre;
pub mod fill_up_rise;
pub use solidcore_kernel::blend::fillet_classification;
pub use solidcore_kernel::blend::fillet_cliff_overflow;
pub mod fillet_corner;
pub mod fillet_custom_solver;
pub mod fillet_exact;
pub mod fillet_executive;
pub mod fillet_geom;
pub mod fillet_intersector;
pub mod fillet_outline;
pub use solidcore_kernel::blend::fillet_law;
pub use solidcore_kernel::blend::fillet_overflow;
pub mod fillet_removal;
pub use solidcore_kernel::blend::fillet_section;
pub mod fillet_solver;
pub mod fillet_standard_solver;
pub mod fillet_tangent_rollover;
pub mod fit_search;
pub mod flared_mouths;
pub use solidcore_kernel::blend::foot_blend;
pub mod foot_touching_rim;
pub use solidcore_kernel::blend::hcr;
pub mod identify_fillet;
pub use solidcore_kernel::blend::ids;
pub mod joint_corner;
pub mod law_corners;
pub mod open_holes;
pub mod open_limit;
pub mod paired_riser;
pub mod past_opening;
pub mod pinched_wall;
pub mod recess_rim;
pub mod ride_to_point;
pub mod rim_cone;
pub mod rim_round;
pub mod rim_run_out;
pub mod round_chain;
pub mod round_into_wall;
pub use solidcore_kernel::blend::round_room;
pub mod rounds_run_into;
pub mod run_on;
pub mod run_out;
pub mod seam_pieces;
mod shared_section;
pub mod short_piece;
pub mod straight_wedge;
pub mod strip_under_round;
mod tangent_seam;
pub mod touching_faces;
pub mod touching_sphere_rims;
pub mod wall_carried_down;
pub mod weld_bead;

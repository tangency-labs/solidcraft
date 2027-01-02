//! The viewport renderer the Craft apps share. View math: an orbit camera with perspective or
//! orthographic projection, screen ↔ world mapping and picking rays. The description of a picture
//! ([`Scene`]) and a small CPU rasterizer (z-buffer, shaded triangles, depth-tested lines) for
//! pictures without a GPU. Picking drawn lines: the drawn point nearest the pointer
//! ([`nearest_drawn_point`]). The opaque, clear-coat and metallic-flake shading models and the section hatch. The
//! grid's spacing and reach for a view ([`grid`]). It
//! draws the neutral display meshes (cad-mesh) and knows no app's geometry crate, GPU API or UI
//! toolkit: the GPU pipelines are `solidcraft-viewport-gpu`, the egui glue
//! `solidcraft-viewport-egui`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]

mod analysis;
pub mod app_icon;
pub mod arcball;
mod camera;
pub mod clear_coat;
pub mod flakes;
mod footprint;
pub mod grid;
pub mod hatch;
mod pick;
pub mod point_snap;
mod raster;
mod scene;
pub mod surface;
pub mod vec;
mod view_spec;

pub use analysis::AnalysisMode;
pub use analysis::SceneAnalysis;
pub use camera::Camera;
pub use camera::CameraAnim;
pub use camera::Captured;
pub use camera::FrameFace;
pub use camera::Mat4;
pub use camera::Quat;
pub use camera::StandardView;
pub use camera::UpAxis;
pub use camera::ViewAngles;
pub use camera::ViewFrame;
pub use camera::dial_enters_circle;
pub use camera::dial_turn;
pub use camera::ease_in_out;
pub use camera::frame_or_none;
pub use camera::max_abs;
pub use camera::nearest_axis;
pub use camera::render_origin;
pub use camera::serialize_captured;
pub use camera::shift_affine;
pub use camera::shift_placement;
pub use camera::shift_plane_offset;
pub use camera::stated_frame;
pub use footprint::Footprint;
pub use footprint::footprint;
pub use pick::DrawnPoint;
pub use pick::moved_past;
pub use pick::nearest_drawn_point;
pub use pick::nearest_on_screen_segment;
pub use raster::Canvas;
pub use raster::MeshVisibility;
pub use raster::mesh_visibility;
pub use raster::render;
pub use raster::render_picture;
pub use raster::render_png;
pub use raster::render_transparent;
pub use raster::shade;
pub use raster::unblend;
pub use scene::Cone;
pub use scene::EdgeSides;
pub use scene::MAX_SECTION_PLANES;
pub use scene::MIN_ALPHA;
pub use scene::Rgb;
pub use scene::SECTION_CAP;
pub use scene::SECTION_HATCH;
pub use scene::SECTION_HATCH_ANGLES;
pub use scene::SEE_THROUGH;
pub use scene::Scene;
pub use scene::SceneLine;
pub use scene::SceneMesh;
pub use scene::Turn;
pub use scene::glass_alpha;
pub use scene::png;
pub use scene::section_hatch;
pub use scene::section_hatch_line;
pub use scene::section_hatch_of;
pub use scene::section_plane_frame;
pub use view_spec::ViewSpec;

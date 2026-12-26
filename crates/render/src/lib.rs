//! SolidCraft's product rendering on top of the shared viewport renderer (`solidcraft-viewport`):
//! render jobs and their backends, the path tracer's materials, lighting, studio, film and
//! textures, and the model's bounds as the viewport's.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]

pub mod anisotropic_surface;
mod apng;
mod backend;
mod curve_display;
pub mod film;
mod gif;
pub mod glass_model;
pub mod job;
pub mod lighting;
pub mod mapping;
mod model_bounds;
pub mod optical_boundary;
mod product;
#[cfg(feature = "raytrace-cpu")]
pub mod raytrace;
pub mod screen_sheet;
pub mod see_through;
pub mod sheet_image;
mod silhouette;
pub mod stage;
pub mod studio;
pub mod surface_patterns;
pub mod texture_input;
pub mod texture_interpolation;
pub mod texture_lod;
pub mod texture_sampling;
pub mod transmission;
mod visual_style;

/// A picture file's header and EXIF orientation, which a drawing's image reads too.
pub use solidcraft_image_orientation as image_orientation;

pub use apng::ApngEncoder;
pub use apng::apng;
pub use backend::Availability;
pub use backend::BackendDescriptor;
pub use backend::BackendId;
pub use backend::ExecutorDescriptor;
pub use backend::ExecutorId;
pub use backend::MAX_RENDER_ID_BYTES;

/// The image executor that requires explicit, unsaved selection in render jobs.
pub const EXPERIMENTAL_WAVEFRONT_V2_ID: &str = "wavefront-v2-experimental";
pub use backend::RenderFeature;
pub use backend::RenderFormat;
pub use backend::RenderLimits;
pub use backend::RenderMode;
pub use backend::RenderOperation;
pub use backend::RenderPolicy;
pub use backend::RenderProfile;
pub use backend::RenderRequest;
pub use backend::ResolveError;
pub use backend::ResolvedRequest;
pub use backend::ScratchLayout;
pub use backend::builtin_backend;
pub use backend::resolve_request;
pub use curve_display::PixelCurveView;
pub use curve_display::SampledPath;
pub use curve_display::SamplingBudget;
pub use curve_display::SamplingQuality;
pub use curve_display::dash_phase;
pub use curve_display::sample_segment;
pub use curve_display::sample_segment_unclipped;
pub use curve_display::sample_segment_unclipped_within;
pub use gif::GifEncoder;
pub use gif::GifPalette;
pub use gif::GifPaletteBuilder;
pub use gif::delays as gif_delays;
pub use gif::gif;
pub use model_bounds::view_bounds;
pub use product::FaceAppearance;
pub use product::ProductMesh;
pub use product::ProductScene;
pub use silhouette::PreparedSilhouettes;
pub use silhouette::SilhouetteBuilder;
pub use silhouette::SilhouetteEdge;
pub use silhouette::SilhouetteView;
pub use visual_style::VisualStyle;

/// Shared compile-time input: `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/base_color.png`.
pub const SURF_001_BASE_COLOR: &[u8] = include_bytes!("../inputs/assets/render/starter/materials/exports/SURF-001/base_color.png");
/// Path for file-based readers of `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/base_color.png`.
pub const SURF_001_BASE_COLOR_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/assets/render/starter/materials/exports/SURF-001/base_color.png");
/// Shared compile-time input: `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/normal_open_gl.png`.
pub const SURF_001_NORMAL_OPEN_GL: &[u8] = include_bytes!("../inputs/assets/render/starter/materials/exports/SURF-001/normal_open_gl.png");
/// Path for file-based readers of `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/normal_open_gl.png`.
pub const SURF_001_NORMAL_OPEN_GL_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/assets/render/starter/materials/exports/SURF-001/normal_open_gl.png");
/// Shared compile-time input: `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/roughness.png`.
pub const SURF_001_ROUGHNESS: &[u8] = include_bytes!("../inputs/assets/render/starter/materials/exports/SURF-001/roughness.png");
/// Path for file-based readers of `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/roughness.png`.
pub const SURF_001_ROUGHNESS_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/assets/render/starter/materials/exports/SURF-001/roughness.png");
/// Shared compile-time input: `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/metallic.png`.
pub const SURF_001_METALLIC: &[u8] = include_bytes!("../inputs/assets/render/starter/materials/exports/SURF-001/metallic.png");
/// Path for file-based readers of `crates/render/inputs/assets/render/starter/materials/exports/SURF-001/metallic.png`.
pub const SURF_001_METALLIC_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/assets/render/starter/materials/exports/SURF-001/metallic.png");

pub mod denoise_guard;

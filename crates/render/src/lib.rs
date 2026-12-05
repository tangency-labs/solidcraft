//! SolidCraft's product rendering on top of the shared viewport renderer (`solidcraft-viewport`):
//! render jobs and their backends, the path tracer's materials, lighting, studio, film and
//! textures, and the model's bounds as the viewport's.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod anisotropic_surface;
mod apng;
mod backend;
mod curve_display;
pub mod film;
mod gif;
pub mod glass_model;
pub mod cad_wear;
pub mod job;
pub mod lighting;
pub mod mapping;
mod model_bounds;
pub mod optical_boundary;
mod product;
#[cfg(feature = "raytrace-cpu")]
pub mod raytrace;
pub mod screen_sheet;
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

pub use apng::ApngEncoder;
pub use apng::apng;
pub use backend::Availability;
pub use backend::BackendDescriptor;
pub use backend::BackendId;
pub use backend::ExecutorDescriptor;
pub use backend::ExecutorId;
pub use backend::MAX_RENDER_ID_BYTES;

/// Penumbra's canonical executor identity in registry and render job metadata.
pub const PENUMBRA_EXECUTOR_ID: &str = "penumbra";

/// Deprecated Rust symbol retained for source compatibility.
#[deprecated(note = "use PENUMBRA_EXECUTOR_ID")]
pub const EXPERIMENTAL_WAVEFRONT_V2_ID: &str = PENUMBRA_EXECUTOR_ID;

/// Legacy input spelling kept for scripts and saved-job launches.
pub const LEGACY_PENUMBRA_SELECTOR: &str = "wavefront_v2";

/// Accept both wire spellings, while reporting only the canonical executor ID.
pub fn is_penumbra_selector(s: Option<&str>) -> bool {
    matches!(s, Some(PENUMBRA_EXECUTOR_ID | LEGACY_PENUMBRA_SELECTOR))
}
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

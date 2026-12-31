//! The engine's own tests that need only its public API, moved out of src/ (each at the path it
//! had there). The modules mirror the library's, and each re-exports the library module of its
//! name, so a test's `use super::*` and `crate::` paths read as they did in src/.

#[allow(unused_imports)]
pub use solidcraft_engine::*;

pub(crate) mod boolean_regression_tests;
pub(crate) mod cmd;
pub(crate) mod construct_tests;
pub(crate) mod delete_face_tests;
pub(crate) mod derived_units_tests;
pub(crate) mod display_mesh_tests;
pub(crate) mod drawing_dimension_tests;
pub(crate) mod exact_tool_tests;
pub(crate) mod face_name_tests;
pub(crate) mod generator {
    #[allow(unused_imports)]
    pub use solidcraft_engine::generator::*;
    mod code_template_tests;
    mod script_tests;
    pub(crate) mod tests;
}
pub(crate) mod hole_face_tests;
pub(crate) mod hole_matrix_tests;
pub(crate) mod hole_reference_tests;
pub(crate) mod large_assembly_tests;
pub(crate) mod loft_sheet_tests;
pub(crate) mod measure_surface_tests;
pub(crate) mod midsurface_samples_tests;
pub(crate) mod naming_history_tests;
pub(crate) mod old_area_picks_tests;
pub(crate) mod openscad_tests;
pub(crate) mod panels {
    #[allow(unused_imports)]
    pub use solidcraft_engine::panels::*;
    mod tests;
}
pub(crate) mod offset_face_sheet_tests;
pub(crate) mod pattern_suppress_tests;
pub(crate) mod profile_curves_tests;
pub(crate) mod profile_fallback_tests;
pub(crate) mod profile_refs_tests;
pub(crate) mod schema;
pub(crate) mod sketch_edit_removed_tests;
pub(crate) mod split_face_tests;
pub(crate) mod view_bounds_tests;

/// A new session with `doc` open (a struct literal needs the session's private fields, which
/// these tests cannot name).
#[allow(clippy::field_reassign_with_default)]
pub(crate) fn session_with_doc(doc: std::sync::Arc<solidcraft_doc::Document>) -> Session {
    let mut s = crate::session();
    s.doc = doc;
    s
}

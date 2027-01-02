//! File formats. Designs use JSON or versioned containers (`.sc`; `.solidcraft` still opens); the authoritative
//! document rebuilds on load and optional display caches remain provisional. Bodies export
//! as STL (binary or ASCII), OBJ, STEP and 3MF, and assemblies as URDF ([`urdf()`]) and MJCF ([`mjcf()`]); STEP, IGES,
//! FreeCAD and Rhino files import as a base feature (see [`step_import_feature`]), 3MF and
//! STL files as mesh bodies (see [`mesh_import_feature`]), PLY, PCD, E57 and XYZ files as point
//! clouds (see [`read_point_cloud`]), and KiCad boards as a mesh substrate with referenced STEP
//! component models.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod airfoil;
pub mod at_work;
pub mod blend;
pub mod catalog;
mod design;
pub mod design_lock;
mod design_metadata;
mod dxf;
mod dxf3d;
mod dxf_out;
mod e57;
mod excellon;
pub mod export_stamp;
pub mod formats;
mod gerber;
mod gerber_area;
mod gerber_set;
mod glb;
pub use design::CacheStanding;
pub use design::DesignCompression;
pub use design::DesignContainerReader;
pub use design::DesignFile;
pub use design::DesignStampFacts;
pub use design::FileKind;
pub use design::ImportCache;
pub use design::KeptLink;
pub use design::LinkedComponent;
pub use design::MAX_FORM_DRAFT_BYTES;
pub use design::OpenPgpSignature;
pub use design::OpenPgpSigner;
pub use design::ProvenanceChain;
pub use design::ProvenanceRecord;
pub use design::ProvenanceReport;
pub use design::ProvenanceSave;
pub use design::ProvenanceSigner;
pub use design::ProvenanceStatus;
pub use design::ProvenanceSummary;
pub use design::SAVED_MODEL_LEVEL;
pub use design::SAVED_MODEL_LEVELS;
pub use design::SignatureSource;
pub use design::Signer;
pub use design::THUMBNAIL_SIZE;
pub use design::UnreadStale;
pub use design::design_content_sha256;
pub use design::design_link_paths_version;
pub use design::design_stamp_facts;
pub use design::design_stamp_facts_file;
pub use design::design_text;
pub use design::exceeds_expanded_limits;
pub use design::file_kind;
pub use design::has_design_provenance;
pub use design::has_form_recovery_draft;
pub use design::import_store_identity;
pub use design::inspect_design_links_and_content_sha256;
pub use design::is_design_container;
pub use design::large_file_text;
pub use design::max_model_records;
pub use design::read_container_bytes;
pub use design::read_design_file;
pub use design::read_design_file_once;
pub use design::read_design_file_to_open;
pub use design::read_design_file_to_show;
pub use design::read_design_for_rebuild;
pub use design::read_design_geometry;
pub use design::read_design_kept_links_bytes;
pub use design::read_design_link_paths;
pub use design::read_design_link_paths_bytes;
pub use design::read_design_link_paths_file;
pub use design::read_design_linked_components_file;
pub use design::read_design_preview;
pub use design::read_design_provenance;
pub use design::read_design_provenance_chain;
pub use design::read_design_provenance_chain_file;
pub use design::read_design_provenance_file;
pub use design::read_design_provenance_file_checked;
pub use design::read_design_provenance_summary_file;
pub use design::read_design_thumbnail;
pub use design::read_design_thumbnail_file;
pub use design::read_design_with_model;
pub use design::read_design_with_stale_model;
pub use design::read_drawing;
pub use design::read_drawing_file;
pub use design::read_recovery_container;
pub use design::saved_model_level;
pub use design::take_last_cache_partial;
pub use design::take_last_cache_refusal;
pub use design::with_saved_model_level;
pub use design::write_design_container;
pub use design::write_design_container_as_is;
pub use design::write_design_container_reusing;
pub use design::write_design_container_with_cache;
pub use design::write_design_container_with_compression;
pub use design::write_design_container_with_preview;
pub use design::write_design_container_with_provenance;
pub use design::write_design_container_with_thumbnail;
pub use design::write_drawing_container;
pub use design::write_recovery_container;
pub use design::write_recovery_container_reusing;
pub use design::written_design_provenance_chain;
pub use design::{DesignPreview, PreviewInstance};
pub use design::{read_kept_model, read_kept_on_solidcore, read_kept_on_solidcore_bytes, read_stale_model};
pub use formats::Format;
pub use glb::DEFAULT_COLOR as GLB_DEFAULT_COLOR;
pub use glb::GlbOptions;
pub use glb::MAX_GLB_BYTES;
pub use glb::export_glb;
mod legacy_dir;
pub mod library;
pub mod library_files;
pub mod limits;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../examples/linked_step/fixture.rs"]
mod linked_step_fixture;
pub mod markups;
pub mod mjcf;
#[cfg(test)]
mod mutate;
mod native_cad;
pub use native_cad::CadmpegOptions;
pub use native_cad::CouplingForm;
pub use native_cad::DecalPlan;
pub use native_cad::Exported;
pub use native_cad::FileJoint;
pub use native_cad::FileSide;
pub use native_cad::FileValue;
pub use native_cad::Hidden;
pub use native_cad::JointSetting;
pub use native_cad::NATIVE_CAD_EXTS;
pub use native_cad::NativeDesign;
pub use native_cad::OpticsPlan;
pub use native_cad::RecordsRead;
pub use native_cad::Simulation;
pub use native_cad::SurfaceMap;
pub use native_cad::SurfacePlan;
pub use native_cad::USD_EXTS;
pub use native_cad::WrittenJoint;
pub use native_cad::cad_extension;
pub use native_cad::cadmpeg_export;
pub use native_cad::cadmpeg_iges_records;
pub use native_cad::cadmpeg_step_records;
pub use native_cad::creo_unversioned;
pub use native_cad::detects_freecad;
pub use native_cad::is_creo_path;
pub use native_cad::is_freecad_path;
pub use native_cad::is_native_cad_path;
pub use native_cad::is_usd_path;
pub use native_cad::match_joints;
pub use native_cad::named_origin;
pub use native_cad::native_cad_design;
pub use native_cad::native_cad_history;
pub use native_cad::native_cad_records;
pub use native_cad::native_cad_shapeless_sketches;
pub use native_cad::native_cad_sketches;
pub use native_cad::native_cad_to_step;
pub use native_cad::read_usd;
pub use native_cad::read_usd_joints;
pub use native_cad::usd_from_design;
pub use native_cad::usd_joint_values;
pub use native_cad::usd_records;
pub use native_cad::{NativeHistory, NativeSketches};
pub use native_cad::{dialog_extensions, dialog_last_extensions, dialog_patterns};
pub mod paper;
mod pat;
mod pcd;
mod ply;
mod ply_complex;
pub use ply::ply_counts;
pub use ply::read_ply_mesh;
mod point_cloud;
pub use point_cloud::CloudFile;
pub use point_cloud::DEFAULT_MAX_POINTS;
pub use point_cloud::MAX_POINT_CLOUD_BYTES;
pub use point_cloud::is_ply_path;
pub use point_cloud::is_point_cloud_path;
pub use point_cloud::read_point_cloud;
mod polygon;
pub mod processes;
pub mod safe_write;
pub mod safe_zip;
pub mod sdf;
mod sketch2d;
pub mod step_links;
pub mod step_package;
mod step_pmi;
pub mod step_xml;
pub mod step_xml_pmi;
mod svg;
mod svg_out;
/// Explicit development-test seams; absent from ordinary production builds.
#[cfg(any(test, feature = "dxf-legacy-baseline-tests"))]
pub mod test_support {
    pub use crate::dxf_out::DxfEntity;
    pub use crate::dxf_out::DxfLayer;
    pub use crate::dxf_out::legacy_dxf_baseline;
}
mod threemf;
pub mod urdf;
pub mod vfs;

pub use airfoil::Airfoil;
pub use airfoil::AirfoilFormat;
pub use airfoil::MAX_AIRFOIL_BYTES;
pub use airfoil::MAX_AIRFOIL_POINTS;
pub use airfoil::read_airfoil;
pub use dxf::DxfLabel;
pub use dxf::DxfReadProfile;
pub use dxf::DxfWriteOptions;
pub use dxf::dxf_text_from_bytes;
pub use dxf::dxf_unit_note;
pub use dxf::read_dxf;
pub use dxf::read_dxf_counting;
pub use dxf::read_dxf_file;
pub use dxf::read_dxf_file_with_profile;
pub use dxf::read_dxf_labels;
pub use dxf::read_dxf_sketch_file;
pub use dxf::read_dxf_thinned;
pub use dxf::write_dxf;
pub use dxf::write_dxf_entities;
pub use dxf::write_dxf_opts;
pub use dxf_out::DXF_PROFILE_FORMAT;
pub use dxf_out::DXF_PROFILE_VERSION;
pub use dxf_out::DxfEntity;
pub use dxf_out::DxfEntityWeight;
pub use dxf_out::DxfExportProfile;
pub use dxf_out::DxfFile;
pub use dxf_out::DxfFileEntity;
pub use dxf_out::DxfFileLayer;
pub use dxf_out::DxfGeometryBounds;
pub use dxf_out::DxfLayer;
pub use dxf_out::DxfLayerId;
pub use dxf_out::DxfLinetype;
pub use dxf_out::DxfPath;
pub use dxf_out::DxfPathStyle;
pub use dxf_out::DxfRole;
pub use dxf_out::DxfRoleStyle;
pub use dxf_out::DxfShape;
pub use dxf_out::DxfSourceBlock;
pub use dxf_out::DxfStandardWeight;
pub use dxf_out::DxfTextHorizontalAlignment;
pub use dxf_out::DxfTextRecordKind;
pub use dxf_out::DxfTextSource;
pub use dxf_out::DxfTextVerticalAlignment;
pub use dxf_out::DxfVertex;
pub use dxf_out::MAX_DXF_PROFILE_BYTES;
pub use dxf_out::admit_path;
pub use dxf_out::loop_lwpolyline;
pub use dxf_out::loop_lwpolyline_scaled;
pub use dxf_out::path_shapes;
pub use dxf_out::write_dxf_drawing_units;
pub use dxf_out::write_dxf_file;
pub use dxf_out::write_dxf_file_as;
pub use dxf_out::write_dxf_file_with_text_bounds;
pub use dxf3d::{Entity3, Geom3, bounds_3d, flatten_closed_loops, layers_3d, place_entities, read_dxf_3d, read_dxf_3d_counting, spans_z};
pub use excellon::DrillArc;
pub use excellon::DrillHit;
pub use excellon::DrillSlot;
pub use excellon::Drills;
pub use excellon::read_excellon;
pub use gerber::GerberLayer;
pub use gerber::GerberOutline;
pub use gerber::read_gerber_drills;
pub use gerber::read_gerber_layer;
pub use gerber::read_gerber_outline;
pub use gerber_set::BOARD_EXTENSIONS;
pub use gerber_set::BoardJob;
pub use gerber_set::GerberSet;
pub use gerber_set::MAX_SET_FILES;
pub use gerber_set::SetFile;
pub use gerber_set::SetRole;
pub use gerber_set::classify_set;
pub use gerber_set::is_zip_path;
pub use gerber_set::read_drill_file;
pub use gerber_set::read_gerber_set;
pub use gerber_set::zip_entries;
pub use legacy_dir::APP_ID;
pub use legacy_dir::PREVIOUS_APP_IDS;
pub use legacy_dir::adopt_legacy_dir;
pub use legacy_dir::legacy_flatpak_paths;
pub use pat::PatImportOptions;
pub use pat::PatUnits;
pub use pat::read_pat;
pub use safe_write::backup_path;
pub use safe_write::write_atomic;
pub use sketch2d::Geom2;
pub use sketch2d::MAX_DRAWING_BYTES;
pub use step_pmi::PmiReport;
pub use svg::CurveWarning;
pub use svg::SVG_DEFAULT_DPI;
pub use svg::SvgDrawing;
pub use svg::SvgLeftOut;
pub use svg::decode_svg;
pub use svg::read_svg;
pub use svg::read_svg_drawing;
pub use svg::read_svg_drawing_at;
pub use svg::read_svg_with_fields;
pub use svg::svg_nothing_to_import;
pub use svg::svg_sheet;
pub use svg::svg_sheet_at;
pub use svg_out::SvgShape;
pub use svg_out::svg_unit;
pub use svg_out::write_svg;
mod gltf_in;
pub use gltf_in::GltfImport;
pub use gltf_in::Loader;
pub use gltf_in::MeshPlan;
pub use gltf_in::PlanPlace;
pub use gltf_in::glb_container;
pub use gltf_in::is_gltf_path;
pub use gltf_in::read_gltf;
mod kicad_in;
pub use kicad_in::DEFAULT_BOARD_COLOR;
pub use kicad_in::KicadBoard;
pub use kicad_in::KicadComponentBodies;
pub use kicad_in::KicadCopper;
pub use kicad_in::KicadDrill;
pub use kicad_in::KicadFootprint;
pub use kicad_in::KicadHoles;
pub use kicad_in::KicadImport;
pub use kicad_in::KicadLoader;
pub use kicad_in::KicadModel;
pub use kicad_in::KicadModelFile;
pub use kicad_in::KicadOptions;
pub use kicad_in::KicadPad;
pub use kicad_in::KicadRepresentation;
pub use kicad_in::KicadSolderMask;
pub use kicad_in::KicadStroke;
pub use kicad_in::KicadText;
pub use kicad_in::KicadVia;
pub use kicad_in::KicadZone;
pub use kicad_in::MAX_KICAD_BYTES;
pub use kicad_in::is_kicad_path;
pub use kicad_in::kicad_board_mesh;
pub use kicad_in::kicad_board_path;
pub use kicad_in::kicad_board_thickness;
pub use kicad_in::kicad_file_thickness;
pub use kicad_in::parse_kicad_board;
pub use kicad_in::parse_kicad_board_with;
pub use kicad_in::read_kicad;
mod obj;
pub use mjcf::{MjcfOptions, MjcfPackage, mjcf, mjcf_with};
pub use obj::read_obj;
pub use sdf::MeshUris;
pub use sdf::SdfDecal;
pub use sdf::SdfOptions;
pub use sdf::SdfPackage;
pub use sdf::sdf_model;
pub use sdf::sdf_robot;
pub use threemf::MAX_3MF_BYTES;
pub use threemf::MeshObject;
pub use threemf::PartsAs;
pub use threemf::model_xml;
pub use threemf::model_xml_parts;
pub use threemf::model_xml_parts_as;
pub use threemf::model_xml_with;
pub use threemf::read_3mf;
pub use threemf::weld;
pub use threemf::write_3mf;
pub use threemf::write_3mf_parts;
pub use threemf::write_3mf_parts_as;
pub use threemf::write_3mf_with;
pub use urdf::UrdfOptions;
pub use urdf::UrdfPackage;
pub use urdf::urdf;
mod vrml_in;
pub use vrml_in::MAX_VRML_BYTES;
pub use vrml_in::VrmlMesh;
pub use vrml_in::is_vrml_path;
pub use vrml_in::read_vrml;

use cad_values::Vec3;
use solidcraft_doc::{Document, Metadata, ModelState};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{MassProperties, Mesh, weld_distance};
use solidcraft_kernel::{Ap242Edition, CurveSet, LengthUnit, StepReadMode};

static SOURCE_COMMIT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Records the commit the running program was built from, for [`source_commit`] and the import
/// caches' key. Each program stamps it in its own build script and calls this when it starts, so
/// a new commit rebuilds the program, not this crate and every crate above it. The first call
/// wins.
pub fn set_source_commit(commit: &'static str) {
    let _ = SOURCE_COMMIT.set(commit);
}

/// The commit the running program was built from ([`set_source_commit`]): `"unknown"` without
/// Git, or in a program that never set it (a test or an example). Identifies committed source;
/// uncommitted changes are not marked.
pub fn source_commit() -> &'static str {
    source_commit_set().unwrap_or("unknown")
}

/// The commit [`set_source_commit`] recorded, if the program set one.
pub fn source_commit_set() -> Option<&'static str> {
    SOURCE_COMMIT.get().copied()
}

static EVALUATION_SOURCE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Records the digest of the source that computes models, for [`evaluation_source`] and the model
/// and import caches' key. Each program stamps it in its own build script and calls this when it
/// starts, so an edit to a modelling crate or the root manifest rebuilds the program, not this
/// crate and every crate above it. The first call wins.
pub fn set_evaluation_source(source: &'static str) {
    let _ = EVALUATION_SOURCE.set(source);
}

/// The evaluation source digest recorded by [`set_evaluation_source`]: `"unknown"` when no
/// program set one (a test, an example, or a build whose source could not be hashed).
pub fn evaluation_source() -> &'static str {
    EVALUATION_SOURCE.get().copied().unwrap_or("unknown")
}

/// Design file extension: new designs, autosaves and recovery files are written as `.sc`.
pub const DESIGN_EXT: &str = "sc";
/// A design saved as a part: the same design file as [`DESIGN_EXT`], byte for byte. The extension
/// is only a label and a starting template: a `.scprt` may hold anything a `.sc` holds, and renaming
/// one to `.sc` (or `.scasm`) loses nothing. Short and plain for the browsers' file pickers.
pub const PART_EXT: &str = "scprt";
/// A design saved as an assembly: the same design file as [`DESIGN_EXT`], as [`PART_EXT`] is.
pub const ASSEMBLY_EXT: &str = "scasm";
/// The design extensions of earlier releases, newest first. Compatibility shim
/// (docs/compatibility.md): such files still open everywhere a design opens, and Save keeps
/// writing an opened file under its own name; new designs are saved as [`DESIGN_EXT`].
pub const LEGACY_DESIGN_EXTS: [&str; 1] = ["solidcraft"];
/// The extensions a design is saved as today, the default first: what Save As offers.
pub const SAVED_DESIGN_EXTS: [&str; 3] = [DESIGN_EXT, PART_EXT, ASSEMBLY_EXT];
/// Every extension a design file may have, current first.
pub const DESIGN_EXTS: [&str; 4] = [DESIGN_EXT, PART_EXT, ASSEMBLY_EXT, LEGACY_DESIGN_EXTS[0]];

/// Is this extension (without the dot) one a design file may have (`sc` or a legacy one), any case?
pub fn is_design_ext(ext: &str) -> bool {
    DESIGN_EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x))
}

/// Whether writing something else at `path` would destroy a SolidCraft file: a design, drawing
/// or drawing template name, or a `.json` file that holds a design or a drawing, or that is there
/// but cannot be read to tell (too large, no permission).
pub fn holds_solidcraft_file(path: &str) -> bool {
    let Some(ext) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) else { return false };
    if is_design_ext(ext) || [DRAWING_EXT, TEMPLATE_EXT].iter().any(|d| ext.eq_ignore_ascii_case(d)) {
        return true;
    }
    ext.eq_ignore_ascii_case("json")
        && match vfs::read(path, limits::max_design_bytes()) {
            Ok(bytes) => read_design(&bytes).is_ok() || read_drawing(&bytes).is_ok(),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        }
}

/// Is this a design file name (`.sc`, a legacy extension, or plain `.json`), any case?
pub fn is_design_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| is_design_ext(e) || e.eq_ignore_ascii_case("json"))
}

/// Is this a design container file (`.sc` or a legacy extension, not plain JSON), any case?
pub fn is_design_container_path(path: &std::path::Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(is_design_ext)
}
/// Drawing file extension: a drawing is a file of its own beside the designs it draws. Short and
/// plain, as the browsers' file pickers take only ASCII letters, digits, `+` and `.`, up to 16 long.
pub const DRAWING_EXT: &str = "scdwg";

/// Is this a drawing file name (`.scdwg`, any case)?
pub fn is_drawing_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(DRAWING_EXT))
}

/// Drawing template file extension (`drawing.template.save`): a drawing container holding the
/// template's sheets. Short and plain for the browsers' file pickers, as [`DRAWING_EXT`].
pub const TEMPLATE_EXT: &str = "scdwgt";
/// Every container extension a template is read from: [`TEMPLATE_EXT`], and [`DRAWING_EXT`], as a
/// template is a drawing container without views (templates were saved as drawing files before).
/// Templates are only written as [`TEMPLATE_EXT`].
pub const TEMPLATE_EXTS: [&str; 2] = [TEMPLATE_EXT, DRAWING_EXT];

/// Is this a file name a template container is read from (`.scdwgt`, or a `.scdwg` drawing), any
/// case? A plain `.json` template is not a container and is not one.
pub fn is_template_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| TEMPLATE_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}
/// Largest design file read by default; the desktop app may raise it ([`limits`], #4086).
pub const MAX_DESIGN_BYTES: usize = 256 << 20;

#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("unsupported format `{0}` (use stl, obj, step, 3mf, glb, urdf or sc)")]
    Format(String),
    #[error("nothing to export: the design has no bodies")]
    Empty,
    #[error("{0}")]
    Invalid(String),
    /// Read as a design, a file that is none at all (not text, or text that is no JSON object):
    /// what the design reader said of it, which tells a user nothing about the file.
    #[error("{0}")]
    NotADesign(String),
    #[error(transparent)]
    Kernel(#[from] solidcraft_kernel::KernelError),
    #[error(transparent)]
    Doc(#[from] solidcraft_doc::DocError),
}

pub type Result<T> = std::result::Result<T, IoError>;

/// Largest STEP (or import) file read by default; the desktop app may raise it ([`limits`], #4086).
pub const MAX_STEP_BYTES: usize = 512 << 20;

/// Is this a CAD file read as an Import base feature: STEP (`.step` / `.stp`, or `.stpx` with an
/// assembly of them), IGES (`.igs` / `.iges`) or a format read through cadmpeg ([`is_native_cad_path`]), any case?
pub fn is_step_path(path: &str) -> bool {
    formats::target_of(path) == Some(formats::ImportTarget::Brep)
}

/// Is this a STEP file name, plain (`.step` / `.stp`) or packed ([`step_package`]: `.stpZ`,
/// `.stepZ`, `.step.gz`, `.stp.gz`), any case?
pub fn is_step_file_path(path: &str) -> bool {
    formats::import_for_path(path).is_some_and(|f| f.id == "step")
}

/// Is this an IGES file name (`.igs` / `.iges`, any case)?
pub fn is_iges_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("igs") || e.eq_ignore_ascii_case("iges"))
}

/// Is this a STEP XML path (`.stpx`, any case): an assembly whose parts are STEP files of their own?
pub fn is_step_xml_path(path: &str) -> bool {
    formats::import_for_path(path).is_some_and(|f| f.id == "step-xml")
}

/// What the bodies of an imported STEP file are named after. Files from different CAD systems
/// fill the solid's own name with different things (the part's name, the last feature's name,
/// nothing), so the caller chooses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepNames {
    /// Keep meaningful solid names; use a shared face label for `NONE`, otherwise replace
    /// placeholders with the nearest named product. In a file SolidWorks wrote, a name it made up
    /// from the body's last feature (`Chamfer8`) is a placeholder.
    #[default]
    Auto,
    /// The solid's own name in the file, else the name of the product that holds it.
    Solid,
    /// The name of the product (part) that holds the body, else the solid's name.
    Product,
    /// The name of the assembly occurrence (instance) that holds the body, else the product's
    /// name (a body of a root part has no occurrence), else the solid's.
    Instance,
}

impl StepNames {
    /// `auto`, `solid`, `product` or `instance` (any case); `None` for anything else.
    pub fn parse(s: &str) -> Option<StepNames> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(StepNames::Auto),
            "solid" => Some(StepNames::Solid),
            "product" => Some(StepNames::Product),
            "instance" => Some(StepNames::Instance),
            _ => None,
        }
    }
}

/// A name that says nothing about its body: empty, or the placeholder a file or the importer
/// gives to something it has no name for.
fn generic_name(n: &str) -> bool {
    let n = n.trim();
    n.is_empty()
        || translator_name(n)
        || n.starts_with('(')
        || n.eq_ignore_ascii_case("import")
        || n.eq_ignore_ascii_case("unnamed")
        || ["body", "solid", "shell"].iter().any(|prefix| {
            n.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                && n.get(prefix.len()..)
                    .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit() || c.is_ascii_whitespace() || matches!(c, '_' | '-' | '(' | ')')))
        })
}

/// A name an exporting program makes up for something it has no name for: Open CASCADE's
/// `Open CASCADE STEP translator 7.8 1`, or a label of its own tree (`=>[0:1:1:2]`).
pub fn translator_name(n: &str) -> bool {
    let n = n.trim();
    let lower = n.to_ascii_lowercase();
    // The words are a translator's label only as words of their own followed by its version
    // number or nothing: a "Two-step processor housing" is a part.
    let label = |words: &str| {
        lower.match_indices(words).any(|(i, _)| {
            let before = lower.get(..i).unwrap_or_default();
            let after = lower.get(i + words.len()..).unwrap_or_default().trim_start();
            (before.is_empty() || before.ends_with(' ')) && after.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ' ')
        })
    };
    label("step translator") || label("step processor") || n.starts_with("=>[")
}

/// Whether the header of the file `import` was read from names SolidWorks as the program that
/// wrote it. A file SolidCraft wrote is its own, whatever its description says.
pub fn written_by_solidworks(import: &solidcraft_kernel::StepImport) -> bool {
    !import.system.trim().starts_with("SolidCraft")
        && [&import.system, &import.preprocessor, &import.description].iter().any(|h| h.to_ascii_lowercase().contains("solidworks"))
}

/// The features SolidWorks names a body after when its user gave it no name: in small letters,
/// without the hyphens and spaces some of them are written with.
const SOLIDWORKS_FEATURES: &[&str] = &[
    "bossextrude",
    "bossthin",
    "chamfer",
    "cirpattern",
    "combine",
    "cutextrude",
    "cutloft",
    "cutrevolve",
    "cutsweep",
    "cutthin",
    "dome",
    "draft",
    "extrude",
    "fillet",
    "hole",
    "loft",
    "lpattern",
    "mirror",
    "pattern",
    "revolve",
    "rib",
    "scale",
    "shell",
    "split",
    "sweep",
    "thicken",
    "varfillet",
];

/// A name SolidWorks gives a body by itself: the last feature that made it and that feature's
/// number (`Chamfer8`, `Boss-Extrude1`), with the body's number behind it where one feature made
/// several (`LPattern1[2]`), or `Sharp Edges`. A feature word alone, or with more words, is a
/// name somebody chose (`Chamfer`, `Mirror bracket 2`).
fn solidworks_feature_name(n: &str) -> bool {
    let n = n.trim();
    let counted = n.strip_suffix(']').and_then(|n| n.rsplit_once('[')).filter(|(_, k)| !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()));
    let n = counted.map_or(n, |(n, _)| n);
    let word = n.trim_end_matches(|c: char| c.is_ascii_digit());
    let word_alone: String = word.chars().filter(|c| !matches!(c, '-' | ' ')).map(|c| c.to_ascii_lowercase()).collect();
    (word.len() < n.len() && SOLIDWORKS_FEATURES.contains(&word_alone.as_str())) || n.eq_ignore_ascii_case("sharp edges")
}

/// The name an imported body gets under the `names` choice; the solid's name when the chosen
/// one is missing or says nothing. `solidworks`: a name SolidWorks made up says nothing either.
fn choose_body_name(
    name: &str,
    common_face_name: Option<&String>,
    path: &[String],
    instance: Option<&String>,
    names: StepNames,
    solidworks: bool,
) -> String {
    let usable = |n: &&String| !generic_name(n);
    let chosen = match names {
        StepNames::Auto if name.trim().eq_ignore_ascii_case("none") => common_face_name.filter(usable),
        StepNames::Auto if !generic_name(name) && !(solidworks && solidworks_feature_name(name)) => None,
        StepNames::Auto => path.iter().rev().find(usable).or_else(|| instance.filter(usable)),
        StepNames::Solid => None,
        StepNames::Product => path.last().filter(usable),
        StepNames::Instance => instance.filter(usable).or(path.last().filter(usable)),
    };
    chosen.cloned().unwrap_or_else(|| name.to_string())
}

fn body_name(b: &solidcraft_kernel::ImportedBody, names: StepNames, solidworks: bool) -> String {
    choose_body_name(&b.name, b.common_face_name.as_ref(), &b.path, b.instance.as_ref(), names, solidworks)
}

/// The automatic names the bodies of a SolidWorks file had while its feature names counted as
/// names (before #8196), in one flat component or not; `None` for any other file. A link
/// finds its bodies by them: the part's name is the same for all its bodies.
pub fn names_with_solidworks_features(import: &solidcraft_kernel::StepImport, flat: bool) -> Option<Vec<String>> {
    if !written_by_solidworks(import) {
        return None;
    }
    let names: Vec<String> = import.bodies.iter().map(|b| body_name(b, StepNames::Auto, false)).collect();
    Some(if flat { flat_body_names(import, &names) } else { names })
}

/// [`body_name`] for a FreeCAD file's body, whose name is its object's label: automatic names keep
/// it even where it is a word they give up on elsewhere, as "Body" and "Body001" are the labels
/// FreeCAD's tree shows for the parts, and the names a rebuilt history gives them (#16160).
fn freecad_body_name(b: &solidcraft_kernel::ImportedBody, names: StepNames) -> String {
    if names == StepNames::Auto && !b.name.trim().is_empty() { b.name.clone() } else { body_name(b, names, false) }
}

/// The body names `records` produces under `names`, read directly from the stored metadata without
/// rebuilding any B-rep bodies.
pub fn records_body_names(records: &solidcraft_kernel::ImportRecords, names: StepNames) -> Vec<String> {
    records.bodies.iter().map(|b| choose_body_name(&b.name, None, &b.path, b.instance.as_ref(), names, false)).collect()
}

/// A name a flattened body should not keep: one [`generic_name`] gives up on, a name an exporting
/// translator makes up for a shape it has no name for (Open CASCADE writes `Open CASCADE STEP
/// translator 7.5 2.1.1` for each sub-shape), or a bare number (a library model's id).
fn placeholder_name(n: &str) -> bool {
    let n = n.trim();
    generic_name(n) || n.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '_' | ' '))
}

/// The names of a STEP file's bodies brought in flat (`file.insert_step`'s `flatten`), where no
/// component says which part a body belongs to any more. `chosen` holds the names the `names`
/// option chose, by body. Each body is named after the outermost named product it sits in below
/// the file's root (`R63: Terminal`): a body whose chosen name is a placeholder takes the nearest
/// named product's name instead (`Terminal`), and a body that is that product itself only its
/// name (`R63`). A body in no named product keeps its name, or its nearest product's. Names are
/// not made unique here: the Import feature numbers repeats, as for any import.
pub fn flat_body_names(imp: &solidcraft_kernel::StepImport, chosen: &[String]) -> Vec<String> {
    // One root product is the import itself (its component); several are parts of it.
    let below_root = usize::from(imp.report.single_root);
    imp.bodies
        .iter()
        .enumerate()
        .map(|(k, b)| {
            let named = |n: &&String| !placeholder_name(n);
            let own = chosen
                .get(k)
                .filter(named)
                .or_else(|| b.path.iter().rev().find(named))
                .or_else(|| b.instance.as_ref().filter(named))
                .or_else(|| chosen.get(k).filter(|n| !n.trim().is_empty()))
                .unwrap_or(&b.name)
                .trim();
            match b.path.iter().skip(below_root).find(named).map(|top| top.trim()) {
                Some(top) if top != own && !placeholder_name(own) => format!("{top}: {own}"),
                Some(top) => top.to_string(),
                None => own.to_string(),
            }
        })
        .collect()
}

/// A STEP file read as an import feature.
#[derive(Clone)]
pub struct StepFeature {
    /// Timeline name: the root product's name, else the file name.
    pub name: String,
    pub kind: solidcraft_doc::FeatureKind,
    /// Body names from the file, as [`StepNames`] chose them (automatic by default).
    pub body_names: Vec<String>,
    /// By body, whether the file marks it invisible: the design starts with it hidden.
    pub invisible: Vec<bool>,
    pub warnings: Vec<String>,
    /// The file as read. Hold it until the feature has been evaluated: the timeline then reuses
    /// it instead of reading the file again (it is freed with the last holder).
    pub import: std::sync::Arc<solidcraft_kernel::StepImport>,
}

/// Whether a text file's lines end in a carriage return alone, as classic Mac OS wrote them. The
/// file's first line end decides, so a file with line feeds reads as it always has.
pub(crate) fn carriage_return_ends_lines(bytes: &[u8]) -> bool {
    let first = bytes.iter().position(|b| matches!(b, b'\r' | b'\n'));
    first.is_some_and(|at| bytes.get(at) == Some(&b'\r') && bytes.get(at + 1) != Some(&b'\n'))
}

/// The lines of `bytes` without their line ends, as [`str::lines`] splits them; in a classic Mac
/// file a carriage return alone ends a line too. A carriage return and line feed is one line end.
pub(crate) fn byte_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mac = carriage_return_ends_lines(bytes);
    bytes.split_inclusive(|b| *b == b'\n').flat_map(move |piece| {
        let line = match piece.strip_suffix(b"\n") {
            Some(line) => line.strip_suffix(b"\r").unwrap_or(line),
            // The file's last line, which may end in a carriage return and no line feed.
            None if mac => piece.strip_suffix(b"\r").unwrap_or(piece),
            None => piece,
        };
        line.split(move |b| mac && *b == b'\r')
    })
}

/// [`byte_lines`] of a text. The cuts are at ASCII bytes, so every line is text too.
pub(crate) fn text_lines(text: &str) -> impl Iterator<Item = &str> {
    byte_lines(text.as_bytes()).map(|line| std::str::from_utf8(line).unwrap_or_default())
}

/// Bytes the encoding detector sees at most: the lines with 8-bit bytes in the strings that are
/// not UTF-8, which in a STEP file are names and descriptions.
const ENCODING_SAMPLE_BYTES: usize = 64 << 10;

/// STEP bytes as text. UTF-8 stays as it is. Some exporters write names in the system's
/// legacy encoding instead of Part 21 escapes (GBK from Chinese vendors, Shift_JIS from Japanese
/// ones), so a name reads `圆角` rather than U+FFFD noise (#2344). The syntax itself is ASCII in
/// every such encoding. The file is decoded string by string ([`step_pieces`]), and the legacy
/// encoding is detected from the strings that are not UTF-8. SolidWorks writes raw GBK and raw
/// UTF-8 strings into one file (#19750), so a UTF-8 string beside them stays UTF-8:
///
/// - Beside a single-byte encoding (windows-1252 and the like), every UTF-8 string does. Text in
///   such an encoding is seldom valid UTF-8 by chance (it takes pairs such as `Ã©`).
/// - Beside a double-byte encoding (GBK, Big5, Shift_JIS, EUC), short strings are often valid
///   UTF-8 by chance: 930 of the 6763 GB2312 characters are (a byte C2 to DF, then one 80 to BF).
///   And two Chinese characters in UTF-8 are valid GBK too more often than not. So only a UTF-8
///   string that the legacy encoding cannot read shows that the file mixes encodings. Without
///   one, every string reads in the legacy encoding, as before. With one, a string stays UTF-8
///   when it has a three-byte character, as CJK text in UTF-8 has and chance UTF-8 seldom has.
pub fn step_text(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut detector = chardetng::EncodingDetector::new();
    let mut fed = 0;
    let legacy_lines = step_pieces(bytes)
        .filter(|piece| std::str::from_utf8(piece).is_err())
        .flat_map(|piece| piece.split(|b| *b == b'\n'))
        .filter(|line| !line.is_ascii());
    for line in legacy_lines {
        if fed >= ENCODING_SAMPLE_BYTES {
            break;
        }
        let line = line.get(..line.len().min(ENCODING_SAMPLE_BYTES - fed)).unwrap_or_default();
        detector.feed(line, false);
        detector.feed(b"\n", false);
        fed += line.len() + 1;
    }
    detector.feed(&[], true);
    let encoding = detector.guess(None, false);
    let single_byte = encoding.is_single_byte();
    let mixed = single_byte
        || step_pieces(bytes).any(|piece| {
            !piece.is_ascii() && std::str::from_utf8(piece).is_ok() && encoding.decode_without_bom_handling_and_without_replacement(piece).is_none()
        });
    let reads_as_utf8 = |utf8: &str| utf8.is_ascii() || (mixed && (single_byte || utf8.chars().any(|c| c.len_utf8() == 3)));
    let mut text = String::with_capacity(bytes.len());
    for piece in step_pieces(bytes) {
        match std::str::from_utf8(piece) {
            Ok(utf8) if reads_as_utf8(utf8) => text.push_str(utf8),
            _ => text.push_str(&encoding.decode_without_bom_handling(piece).0),
        }
    }
    text
}

/// Guess from the same data columns the IGES parser joins. A code point may be split by a
/// card's sequence number and newline. Decoding the physical file would count those as text.
fn iges_encoding(bytes: &[u8]) -> &'static encoding_rs::Encoding {
    if std::str::from_utf8(bytes).is_ok() {
        return encoding_rs::UTF_8;
    }
    let mut detector = chardetng::EncodingDetector::new();
    let mut sample = 0;
    for line in bytes.split(|b| *b == b'\n') {
        let data = match line.get(72) {
            Some(b'G' | b'D') => &line[..72],
            Some(b'P') => &line[..64],
            Some(b'T') => break,
            _ => continue,
        };
        detector.feed(data, false);
        if !data.is_ascii() {
            sample += data.len();
        }
        if sample >= ENCODING_SAMPLE_BYTES {
            let guess = detector.guess(None, true);
            if guess != encoding_rs::UTF_8 {
                return guess;
            }
            // Keep validating UTF-8 in case a later name needs the legacy decoder.
            sample = 0;
        }
    }
    detector.feed(&[], true);
    detector.guess(None, true)
}

pub(crate) fn iges_decoder(bytes: &[u8]) -> impl Fn(&[u8]) -> String {
    let encoding = iges_encoding(bytes);
    move |value| encoding.decode_without_bom_handling(value).0.into_owned()
}

/// `bytes` cut so that each quoted string (with its quotes) and each `/* */` comment is a piece
/// of its own; the pieces put together are `bytes`. A `''` inside a string is a quote, and an
/// unclosed string or comment runs to the end. No byte of a GBK, GB18030, Big5, Shift_JIS, EUC or
/// UTF-8 character outside ASCII is `'`, `/` or `*`, so the cuts fall between characters. This
/// only cuts the bytes for decoding; the STEP reader parses the text.
fn step_pieces(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let find =
            |from: usize, pattern: &[u8]| rest.get(from..)?.windows(pattern.len()).position(|w| w == pattern).map(|at| from + at + pattern.len());
        let end = match rest {
            [] => return None,
            [b'\'', ..] => {
                let mut at = 1;
                loop {
                    match find(at, b"'") {
                        Some(next) if rest.get(next) == Some(&b'\'') => at = next + 1,
                        Some(next) => break next,
                        None => break rest.len(),
                    }
                }
            }
            [b'/', b'*', ..] => find(2, b"*/").unwrap_or(rest.len()),
            _ => (1..rest.len()).find(|&at| rest.get(at) == Some(&b'\'') || rest.get(at..at + 2) == Some(b"/*")).unwrap_or(rest.len()),
        };
        let (piece, after) = rest.split_at_checked(end).unwrap_or((rest, &[]));
        rest = after;
        Some(piece)
    })
}

/// Read STEP bytes (`file` is the source file name) into an Import base feature. The file is
/// read once here to fail early and collect names; the feature holds the STEP text.
pub fn step_import_feature(bytes: &[u8], file: &str) -> Result<StepFeature> {
    step_import_feature_named(bytes, file, StepNames::default())
}

/// Which reader turns a file's solids into SolidCraft's bodies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepReader {
    /// SolidCraft's own STEP reader (solidcore's), which keeps the STEP text. A FreeCAD or Rhino
    /// file is decoded by cadmpeg and restated as STEP by cadmpeg's STEP writer first, as before
    /// the records route.
    #[default]
    SolidCraft,
    /// cadmpeg's neutral model read straight into B-rep records, with no STEP text in between: a
    /// FreeCAD or Rhino file's solids, or a STEP file decoded by cadmpeg's STEP decoder (to
    /// compare with SolidCraft's reader). IGES is always SolidCraft's. The Preferences switch
    /// "Import with cadmpeg" (off by default) chooses it in the window.
    Cadmpeg,
}

impl StepReader {
    /// Whether this reader can select one body occurrence from this kind of file.
    pub fn supports_body_selection(self, file: &str) -> bool {
        self == Self::SolidCraft && is_step_path(file) && !is_iges_path(file) && !is_native_cad_path(file) && !is_step_xml_path(file)
    }

    /// `solidcraft` or `cadmpeg` (any case); `None` for anything else.
    pub fn parse(s: &str) -> Option<StepReader> {
        match s.trim().to_ascii_lowercase().as_str() {
            "solidcraft" => Some(StepReader::SolidCraft),
            "cadmpeg" => Some(StepReader::Cadmpeg),
            _ => None,
        }
    }
}

/// [`step_import_feature`], with the bodies named after `names`.
pub fn step_import_feature_named(bytes: &[u8], file: &str, names: StepNames) -> Result<StepFeature> {
    step_import_feature_read(bytes, file, names, StepReader::SolidCraft)
}

/// [`step_import_feature_named`], a STEP, IGES, FreeCAD or Rhino file read by `reader`.
pub fn step_import_feature_read(bytes: &[u8], file: &str, names: StepNames, reader: StepReader) -> Result<StepFeature> {
    step_import_feature_selection(bytes, file, names, reader, None, StepReadMode::default())
}

/// [`step_import_feature_read`] reading only the body occurrence `body_index` names, when one is
/// given (see [`solidcraft_kernel::step_import_selection_shared`]). Only a STEP file read by
/// SolidCraft's own reader can be selected from. `mode`: how STEP text is read, as a new import or as
/// one an older design holds.
pub fn step_import_feature_selection(
    bytes: &[u8],
    file: &str,
    names: StepNames,
    reader: StepReader,
    body_index: Option<usize>,
    mode: StepReadMode,
) -> Result<StepFeature> {
    if body_index.is_some() && !reader.supports_body_selection(file) {
        return Err(IoError::Invalid("`body_index` requires a STEP file and the SolidCraft reader".into()));
    }
    let _span = solidcraft_profile::span("import", "step_import_feature_named");
    // A name of no CAD format holds STEP text (a link keeps the name of the file it came from).
    if !is_step_path(file) {
        limits::check(limits::Kind::Step, bytes.len() as u64).map_err(IoError::Invalid)?;
        return step_text_import_feature(bytes, file, names, body_index, mode);
    }
    let options = formats::ReadOptions { names, reader, body_index, step_mode: mode, ..Default::default() };
    formats::read_brep(bytes, file, &options).map(|read| read.feature)
}

/// STEP bytes read by SolidCraft's own reader. STEP is 7-bit text with escapes; stray 8-bit bytes
/// are tolerated.
pub(crate) fn step_text_import_feature(
    bytes: &[u8],
    file: &str,
    names: StepNames,
    body_index: Option<usize>,
    mode: StepReadMode,
) -> Result<StepFeature> {
    restated_import_feature(step_text(bytes), Vec::new(), bytes, file, names, body_index, mode)
}

/// An Import feature that keeps `text`: a STEP file's own, or the STEP that `file` (`bytes`) was
/// restated as, with the `restated` warnings of that.
pub(crate) fn restated_import_feature(
    text: String,
    restated: Vec<String>,
    bytes: &[u8],
    file: &str,
    names: StepNames,
    body_index: Option<usize>,
    mode: StepReadMode,
) -> Result<StepFeature> {
    // The limit of a file being imported is the limit of its format, not the design file's
    // (#2721): the restated text is checked against the import limit, and the design file
    // limit applies to the design that is saved, which refuses it there.
    design::check_step_importable(&text)?;
    let imp = solidcraft_kernel::step_import_selection_shared_mode(&text, body_index, mode)?;
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Import".into());
    let freecad = is_native_cad_path(file) && detects_freecad(bytes);
    // Automatic names never keep a translator's: with no named product, the file's name.
    let solidworks = written_by_solidworks(&imp);
    let body_names: Vec<String> = imp
        .bodies
        .iter()
        .map(|b| {
            let n = if freecad { freecad_body_name(b, names) } else { body_name(b, names, solidworks) };
            if names == StepNames::Auto && translator_name(&n) { stem.clone() } else { n }
        })
        .collect();
    // A FreeCAD body's hidden intermediate shapes are not built (unless nothing else is).
    let hidden = native_cad::hidden_items(file, bytes, &text);
    let skip: Vec<u64> = imp.bodies.iter().zip(0u64..).filter(|(b, _)| hidden.contains(&b.source_item)).map(|(_, i)| i).collect();
    let skip = if skip.len() == imp.bodies.len() { Vec::new() } else { skip };
    // A body the STEP file itself marks invisible is still built, and starts hidden.
    let invisible: Vec<bool> = imp.bodies.iter().map(|b| b.hidden).collect();
    // The root product's name; else the only body's name; else the file name.
    let name = match (imp.tree.as_slice(), body_names.as_slice()) {
        _ if body_index.is_some() && !imp.report.single_root => stem,
        ([root], _) if !generic_name(&root.name) => root.name.clone(),
        (_, [only]) if !generic_name(only) => only.clone(),
        _ => stem,
    };
    let file_name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    Ok(StepFeature {
        name,
        body_names,
        invisible,
        kind: solidcraft_doc::FeatureKind::Import {
            file: file_name,
            step: text.into(),
            components: imp.tree.clone(),
            skip,
            records: None,
            body_index,
        },
        warnings: restated.into_iter().chain(imp.warnings.iter().cloned()).collect(),
        import: imp,
    })
}

/// What an OpenUSD file's import brings in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsdGeometry {
    /// Its meshes, as mesh bodies ([`read_usd`]): how OpenUSD files have always been read, and
    /// what most of them hold. A B-rep with no mesh is left out.
    #[default]
    Meshes,
    /// Its exact geometry where it has it ([`usd_records`]): each B-rep (a `BrepArray`'s solids
    /// and shells) a B-rep body of an Import feature, and each mesh with
    /// no B-rep beside it a mesh body of that feature.
    Exact,
}

impl UsdGeometry {
    /// `meshes` or `exact` (any case); `None` for anything else.
    pub fn parse(s: &str) -> Option<UsdGeometry> {
        match s.trim().to_ascii_lowercase().as_str() {
            "meshes" => Some(UsdGeometry::Meshes),
            "exact" => Some(UsdGeometry::Exact),
            _ => None,
        }
    }
}

/// An OpenUSD file (`file` is its name) read for its exact geometry ([`UsdGeometry::Exact`]) into
/// an Import feature keeping records, as a FreeCAD or Rhino file read by cadmpeg is, with the
/// bodies named after `names`; and whether the file says Y is up.
pub fn usd_import_feature(bytes: &[u8], file: &str, names: StepNames) -> Result<(StepFeature, bool)> {
    let _span = solidcraft_profile::span("import", "usd_import_feature");
    limits::check(limits::Kind::Step, bytes.len() as u64).map_err(IoError::Invalid)?;
    let (records, warnings, y_up) = usd_records(bytes, file).map_err(IoError::Invalid)?;
    let read = RecordsRead { records, warnings, freecad: false, preprocessor: String::new(), description: String::new() };
    Ok((records_import_feature(read, file, names)?, y_up))
}

/// A file read with [`StepReader::Cadmpeg`] (FreeCAD, Rhino or STEP) into an Import feature that
/// keeps the B-rep records cadmpeg's neutral model was read into (no STEP text). A FreeCAD body's
/// hidden intermediate shapes (each pad and pocket, the tool shapes, sketch faces, which FreeCAD
/// shows only through its body's own shape) are not built, unless nothing else is; a Rhino file's
/// hidden objects are its user's own choice, so they are built and start hidden. The format is
/// the one cadmpeg detects in the contents, not the file's name.
pub(crate) fn records_import_feature(read: RecordsRead, file: &str, names: StepNames) -> Result<StepFeature> {
    let RecordsRead { records, warnings: decode_warnings, freecad, preprocessor, description } = read;
    design::check_step_importable_bytes(solidcraft_kernel::records_digest(&records)?.bytes)?;
    let mut imp = solidcraft_kernel::records_import_shared(&records)?;
    // The rest of a STEP header, which the records do not keep, as a STEP import has it: with the
    // program (the records' `system`) it says whether the file has Y up. A copy, so the shared
    // import other reads of the same records find is not changed.
    if imp.preprocessor != preprocessor || imp.description != description {
        let mut own = (*imp).clone();
        (own.preprocessor, own.description) = (preprocessor, description);
        imp = std::sync::Arc::new(own);
    }
    // Not one body made of the records: no feature, as a STEP file with no solids is refused.
    if imp.bodies.is_empty() {
        let why = imp.warnings.last().map(|w| format!(" ({w})")).unwrap_or_default();
        return Err(IoError::Invalid(format!("{file}: no bodies could be made of this file{why}")));
    }
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Import".into());
    let solidworks = written_by_solidworks(&imp);
    let named = |b| if freecad { freecad_body_name(b, names) } else { body_name(b, names, solidworks) };
    let body_names: Vec<String> = imp.bodies.iter().map(named).collect();
    let skip: Vec<u64> = if freecad { imp.bodies.iter().zip(0u64..).filter(|(b, _)| b.hidden).map(|(_, i)| i).collect() } else { Vec::new() };
    let skip = if skip.len() == imp.bodies.len() { Vec::new() } else { skip };
    let invisible: Vec<bool> = imp.bodies.iter().map(|b| b.hidden).collect();
    // As a STEP import's: the root product's name; else the only body's name; else the file name.
    let name = match (imp.tree.as_slice(), body_names.as_slice()) {
        ([root], _) if !generic_name(&root.name) => root.name.clone(),
        (_, [only]) if !generic_name(only) => only.clone(),
        _ => stem,
    };
    let file_name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    // A part that came in as surfaces and an assumed unit come before what the decoder says, which
    // can be hundreds of notes: a caller that shows only the first warning shows one that matters.
    let main = |w: &String| {
        use solidcraft_kernel::IssueKind::{ImportedAsSurfaces, PositionUnitAssumed, UnitAssumed};
        imp.report.issues.iter().any(|i| matches!(i.kind, ImportedAsSurfaces | UnitAssumed | PositionUnitAssumed) && i.detail == *w)
    };
    let (first, rest): (Vec<String>, Vec<String>) = imp.warnings.iter().cloned().partition(main);
    let warnings = first.into_iter().chain(decode_warnings).chain(rest).collect();
    Ok(StepFeature {
        name,
        body_names,
        invisible,
        kind: solidcraft_doc::FeatureKind::Import {
            file: file_name,
            step: "".into(),
            components: imp.tree.clone(),
            skip,
            records: Some(solidcraft_kernel::SharedRecords::new(records)),
            body_index: None,
        },
        warnings,
        import: imp,
    })
}

/// Package SolidCraft's own evaluated B-rep bodies directly into an Import feature keeping native
/// B-rep records (no STEP export/re-import round-trip), matching [`step_import_feature`]'s naming,
/// size limits and shared-import caching.
pub fn native_records_import_feature(design_name: &str, bodies: &[solidcraft_kernel::NativeRecordBody<'_>], file: &str) -> Result<StepFeature> {
    let _span = solidcraft_profile::span("import", "native_records_import_feature");
    let (records, imp) = solidcraft_kernel::records_from_bodies(design_name, bodies)?;
    design::check_step_importable_bytes(solidcraft_kernel::records_digest(&records)?.bytes)?;
    if imp.bodies.is_empty() {
        return Err(IoError::Invalid(format!("{file}: no bodies could be made of this file")));
    }
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Import".into());
    let body_names: Vec<String> = imp.bodies.iter().map(|b| body_name(b, StepNames::default(), false)).collect();
    let invisible: Vec<bool> = imp.bodies.iter().map(|b| b.hidden).collect();
    let name = match (imp.tree.as_slice(), body_names.as_slice()) {
        ([root], _) if !generic_name(&root.name) => root.name.clone(),
        (_, [only]) if !generic_name(only) => only.clone(),
        _ => stem,
    };
    let file_name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    Ok(StepFeature {
        name,
        body_names,
        invisible,
        kind: solidcraft_doc::FeatureKind::Import {
            file: file_name,
            step: "".into(),
            components: imp.tree.clone(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        },
        warnings: imp.warnings.clone(),
        import: imp,
    })
}

/// Is this a mesh file we import (`.3mf`, `.stl`, `.obj`, `.glb`, `.gltf`, or OpenUSD's `.usd`,
/// `.usda`, `.usdc` and `.usdz`, any case)?
pub fn is_mesh_path(path: &str) -> bool {
    formats::target_of(path) == Some(formats::ImportTarget::Mesh)
}

/// A 3MF, STL, OBJ, glTF or OpenUSD file read as a mesh import feature.
pub struct MeshFeature {
    /// Timeline name: the only mesh's name, else the file name.
    pub name: String,
    pub kind: solidcraft_doc::FeatureKind,
    pub body_names: Vec<String>,
    pub warnings: Vec<String>,
}

/// Read 3MF, STL, OBJ, PLY or glTF bytes (the format from `file`'s extension) into a MeshImport
/// feature. A glTF file's bodies are all built where they are (see [`read_gltf`] for its node
/// tree), and it can't read buffers in other files.
pub fn mesh_import_feature(bytes: &[u8], file: &str) -> Result<MeshFeature> {
    mesh_import_feature_in(bytes, file, 1.0)
}

/// [`mesh_import_feature`] for a file whose coordinates are in a unit of `mm_per_unit`
/// millimetres (25.4 for inches). The scaling is made once, as the file is read: the feature
/// keeps the millimetre mesh and nothing of the unit. Only STL, OBJ and PLY files take a unit
/// other than millimetres; a 3MF or glTF file says its own.
pub fn mesh_import_feature_in(bytes: &[u8], file: &str, mm_per_unit: f64) -> Result<MeshFeature> {
    mesh_import_feature_in_prepared(bytes, file, mm_per_unit).map(|(feature, _)| feature)
}

/// Why the object `o`, in a unit of `mm_per_unit` millimetres and not yet scaled, can't be
/// imported at that unit: a coordinate that isn't finite, or one past the limit of a coordinate
/// ([`solidcraft_doc::point_cloud::MAX_COORD`]) once scaled. The message names the limit, how
/// far the file reaches in its own numbers and in millimetres at this unit, and the units it
/// would fit at (#34250). `None` when every coordinate fits.
fn mesh_out_of_range(o: &MeshObject, mm_per_unit: f64) -> Option<String> {
    use solidcraft_doc::point_cloud::{MAX_COORD, UNITS};
    // How far the file reaches from the origin in its own numbers.
    let mut reach = 0.0_f64;
    for v in o.positions.iter().flat_map(|p| [p.x, p.y, p.z]) {
        if !v.is_finite() {
            return Some(format!("mesh `{}` has a coordinate that is not a finite number", o.name));
        }
        reach = reach.max(v.abs());
    }
    let reach_mm = reach * mm_per_unit;
    if reach_mm <= MAX_COORD {
        return None;
    }
    let unit = UNITS.iter().find(|(_, mm)| *mm == mm_per_unit).map_or_else(|| format!("{mm_per_unit} mm per unit"), |(name, _)| (*name).to_string());
    // The fewest decimals that still print the reach past the limit: a reach a hair past it
    // rounds to the limit itself in whole millimetres. Shortest round-trip digits otherwise.
    let reach_text = if reach_mm.is_finite() {
        let digits = (0..=9)
            .map(|decimals| format!("{reach_mm:.decimals$}"))
            .find(|text| text.parse::<f64>().is_ok_and(|shown| shown > MAX_COORD))
            .unwrap_or_else(|| format!("{reach_mm}"));
        format!("{digits} mm")
    } else {
        "beyond any number".to_string()
    };
    let fits: Vec<&str> = UNITS.iter().filter(|(_, mm)| reach * mm <= MAX_COORD).map(|(name, _)| *name).collect();
    let way_forward = if fits.is_empty() {
        "no unit brings it within the limit; move it nearer the origin in the file".to_string()
    } else {
        format!("units that fit: {}", fits.join(", "))
    };
    Some(format!(
        "mesh `{}` reaches {reach} from the origin, which at {unit} is {reach_text}, past the limit of {MAX_COORD:.0} mm; {way_forward}",
        o.name
    ))
}

/// Read a mesh import and return the already validated mesh bodies, when the reader builds
/// them to validate the source. The command can reuse them on its first evaluation.
pub fn mesh_import_feature_in_prepared(
    bytes: &[u8],
    file: &str,
    mm_per_unit: f64,
) -> Result<(MeshFeature, Option<solidcraft_doc::PreparedMeshImport>)> {
    let _span = solidcraft_profile::span("import", "mesh_import_feature");
    let options = formats::ReadOptions { mm_per_unit, ..Default::default() };
    let mut no_files = |name: &str| Err(format!("`{name}` can't be read here"));
    let mut read = formats::read_mesh(bytes, file, &options, &mut no_files)?;
    read.import.flatten();
    Ok((read.import.feature, read.prepared))
}

/// A mesh file's name without its folders and extension, for what the file leaves unnamed.
pub(crate) fn mesh_stem(file: &str) -> String {
    let stem = std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().to_string());
    stem.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "Mesh".into())
}

/// The MeshImport feature of the `objects` read from `file`, scaled to millimetres, with the bodies
/// built to check them. `flat`: every triangle has corners of its own (STL).
pub(crate) fn mesh_objects_read(
    mut objects: Vec<MeshObject>,
    warnings: Vec<String>,
    file: &str,
    mm_per_unit: f64,
    flat: bool,
) -> Result<formats::Imported> {
    if mm_per_unit != 1.0 {
        for o in &mut objects {
            if let Some(message) = mesh_out_of_range(o, mm_per_unit) {
                return Err(IoError::Invalid(message));
            }
            for p in &mut o.positions {
                *p = *p * mm_per_unit;
            }
        }
    }
    let name = match objects.as_slice() {
        [only] if !only.name.trim().is_empty() => only.name.clone(),
        _ => mesh_stem(file),
    };
    // A mesh body keeps a colour but no opacity: a see-through one takes it as its appearance.
    let looks = if objects.iter().any(|o| o.transparency > 0.0) { objects.iter().map(see_through_look).collect() } else { Vec::new() };
    // Drop the decoded arrays before building a body from the packed arrays.
    let mut meshes: Vec<_> = objects
        .into_iter()
        .map(|object| solidcraft_doc::MeshData {
            name: object.name,
            positions: object.positions.into_iter().flat_map(<[f64; 3]>::from).collect(),
            triangles: object.triangles.into_iter().flatten().collect(),
            color: object.color,
            corner_normals: object.corner_normals.into_iter().flatten().flat_map(<[f64; 3]>::from).collect(),
            fan_diagonals: object.fan_diagonals.into_iter().flatten().collect(),
        })
        .collect();
    // Check every mesh now, so the command fails rather than the timeline.
    let prepared = match meshes.as_mut_slice() {
        [mesh] if flat => solidcraft_doc::PreparedMeshImport::build_indexed_flat(mesh),
        meshes => solidcraft_doc::PreparedMeshImport::build(meshes),
    }
    .map_err(|e| IoError::Invalid(e.to_string()))?;
    let file_name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let feature = MeshFeature {
        name,
        body_names: meshes.iter().map(|m| m.name.clone()).collect(),
        kind: solidcraft_doc::FeatureKind::MeshImport { file: file_name, meshes },
        warnings,
    };
    let import = GltfImport { feature, plan: MeshPlan::default(), looks };
    Ok(formats::Imported::Mesh(Box::new(formats::MeshRead { import, y_up: None, prepared: Some(prepared) })))
}

/// The appearance of a see-through object, or `None` for an opaque one.
fn see_through_look(o: &MeshObject) -> Option<solidcraft_doc::appearance::Look> {
    if o.transparency <= 0.0 {
        return None;
    }
    let color = o.color?.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    let opacity = f64::from(1.0 - o.transparency).clamp(0.0, 1.0);
    let name = solidcraft_doc::appearance::unnamed_colour(color, opacity);
    Some(solidcraft_doc::appearance::Look { name, ..solidcraft_doc::appearance::Look::custom(color, opacity) })
}

/// How closely an exported mesh follows curved faces: its chord tolerance as a share of each
/// body's size. Standard is what every mesh export used; Fine and Finest give the small round
/// features of a large part more sides (#4747). `Chord` gives every body one chord tolerance in
/// mm, so small parts are not meshed finer than the reader needs (a simulator's limit on
/// triangles per file, #20393).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum MeshQuality {
    #[default]
    Standard,
    Fine,
    Finest,
    /// The chord tolerance in mm, whatever the body's size; [`MeshQuality::from_chord`] checks it.
    Chord(f64),
}

/// The finest chord tolerance [`MeshQuality::Chord`] takes (mm): the floor the shares have too.
pub const MIN_CHORD: f64 = 1e-3;
/// The coarsest chord tolerance [`MeshQuality::Chord`] takes (mm): a metre, far past any facet
/// a reader would want, and a bound a hostile value cannot pass.
pub const MAX_CHORD: f64 = 1e3;

impl MeshQuality {
    /// By the name commands take: `standard`, `fine` or `finest`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "standard" => Some(Self::Standard),
            "fine" => Some(Self::Fine),
            "finest" => Some(Self::Finest),
            _ => None,
        }
    }

    /// A chord tolerance of `mm` for every body: `None` unless it is a number from
    /// [`MIN_CHORD`] to [`MAX_CHORD`].
    pub fn from_chord(mm: f64) -> Option<Self> {
        (MIN_CHORD..=MAX_CHORD).contains(&mm).then_some(Self::Chord(mm))
    }

    /// The chord tolerance for a body of size `size` (its box diagonal): a share of it (2e-4,
    /// 5e-5 or 1e-5), or `Chord`'s own, never finer than 1 µm.
    fn chord(self, size: f64) -> f64 {
        let chord = match self {
            Self::Standard => size * 2e-4,
            Self::Fine => size * 5e-5,
            Self::Finest => size * 1e-5,
            Self::Chord(mm) if mm.is_finite() => mm.min(MAX_CHORD),
            Self::Chord(_) => size * 2e-4,
        };
        chord.max(MIN_CHORD)
    }

    /// The mesh path's spec for a body of size `size`: this quality's chord
    /// ([`MeshQuality::chord`]), no size asked (the mesh path's default, a fifth of the body's
    /// extent, less where a face's curvature asks for less) and the default smallest angle
    /// ([`solidcraft_kernel::MESH_MIN_ANGLE`]).
    pub fn spec(self, size: f64) -> solidcraft_kernel::MeshSpec {
        solidcraft_kernel::MeshSpec::chord(self.chord(size))
    }
}

/// What a mesh export asks of the mesh path: its [`MeshQuality`], and how the faces on a plane are
/// meshed ([`solidcraft_kernel::PlanarFaces`]): shaped, as every export was, unless compact is
/// asked for, each flat face then from its boundary alone (a box is 12 triangles, #24520). Every
/// export function takes a [`MeshQuality`] alone too, for the shaped faces.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshOptions {
    pub quality: MeshQuality,
    pub planar: solidcraft_kernel::PlanarFaces,
    /// How the curved faces are meshed: shaped, or to the chord alone (#25950).
    pub curved: solidcraft_kernel::CurvedFaces,
}

impl MeshOptions {
    /// How the mesh meshes each kind of face.
    #[must_use]
    pub fn faces(&self) -> solidcraft_kernel::FaceModes {
        solidcraft_kernel::FaceModes { planar: self.planar, curved: self.curved }
    }
}

impl From<MeshQuality> for MeshOptions {
    fn from(quality: MeshQuality) -> Self {
        MeshOptions { quality, planar: solidcraft_kernel::PlanarFaces::default(), curved: solidcraft_kernel::CurvedFaces::default() }
    }
}

/// The export mesh of a body at standard quality ([`export_mesh_at`]).
pub fn export_mesh(b: &solidcraft_kernel::Body) -> Result<Mesh> {
    export_mesh_at(b, MeshQuality::Standard)
}

/// The export mesh of a body at `quality` ([`export_mesh_noted`]), its notes logged as warnings.
/// The exports themselves take [`export_mesh_noted`] and report the notes.
pub fn export_mesh_at(b: &solidcraft_kernel::Body, quality: impl Into<MeshOptions>) -> Result<Mesh> {
    let (mesh, notes) = export_mesh_noted(b, quality)?;
    for n in notes {
        log::warn!("export mesh: {n}");
    }
    Ok(mesh)
}

/// The export mesh of a body at `quality`: the mesh path ([`solidcraft_kernel::Body::export_mesh`],
/// to [`MeshQuality::spec`]), never the display's. Strict: a face it cannot mesh fails the
/// export, naming the face. With it, a note for each face left short of the smallest angle or
/// the chord tolerance (and each edge whose sampling stopped off it), for the export's warnings.
pub fn export_mesh_noted(b: &solidcraft_kernel::Body, quality: impl Into<MeshOptions>) -> Result<(Mesh, Vec<String>)> {
    export_mesh_sized(b, b.size(), quality.into())
}

/// [`export_mesh_noted`] with the chord taken from `size` rather than the body's own: placements
/// of one part ([`shared_placements`]) all take their first placement's, so they ask for the one
/// mesh (a rotated copy's box, and so its own size, is not the part's).
fn export_mesh_sized(b: &solidcraft_kernel::Body, size: f64, options: MeshOptions) -> Result<(Mesh, Vec<String>)> {
    #[cfg(test)]
    export_mesh_counter::hit();
    let spec = options.quality.spec(size);
    let (mesh, stats) = b.export_mesh_with(&spec, options.faces())?;
    Ok((mesh, mesh_notes(&stats, &spec)))
}

#[cfg(test)]
mod export_mesh_counter {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    thread_local! {
        static SCOPE: RefCell<Option<Arc<AtomicUsize>>> = const { RefCell::new(None) };
    }

    pub(super) struct Guard(Option<Arc<AtomicUsize>>);
    impl Drop for Guard {
        fn drop(&mut self) {
            SCOPE.with(|s| *s.borrow_mut() = self.0.take());
        }
    }

    pub(super) fn current() -> Option<Arc<AtomicUsize>> {
        SCOPE.with(|s| s.borrow().clone())
    }

    pub(super) fn enter(scope: Option<Arc<AtomicUsize>>) -> Guard {
        Guard(SCOPE.with(|s| std::mem::replace(&mut *s.borrow_mut(), scope)))
    }

    pub(super) fn hit() {
        SCOPE.with(|s| {
            if let Some(c) = s.borrow().as_ref() {
                c.fetch_add(1, Ordering::Relaxed);
            }
        });
    }

    pub(super) fn count<T>(f: impl FnOnce() -> T) -> (T, usize) {
        let c = Arc::new(AtomicUsize::new(0));
        let _guard = enter(Some(c.clone()));
        (f(), c.load(Ordering::Relaxed))
    }
}

/// A line for each face the mesh path left short of its shape or its tolerance, and each edge
/// whose sampling stopped off its chord tolerance: what an export reports as warnings, so a
/// mesh that falls short of its spec is never written silently. `spec` is the spec it was
/// meshed to.
fn mesh_notes(stats: &solidcraft_kernel::PlanStats, spec: &solidcraft_kernel::MeshSpec) -> Vec<String> {
    let mut notes = Vec::new();
    for u in &stats.unshaped {
        let limits = if u.limits.is_empty() {
            String::from("nothing stopped it")
        } else {
            u.limits.iter().map(|l| format!("{l:?}")).collect::<Vec<_>>().join(", ")
        };
        // A bound can stop the shaping (too many points, a side kept whole) after every
        // triangle already keeps the angle: that face is not short of it, and the line says so
        // first, as information (#31760).
        notes.push(if u.smallest_angle < spec.min_angle {
            format!("face {}: smallest angle {:.2}°, short of the {}° asked (stopped by: {limits})", u.face, u.smallest_angle, spec.min_angle)
        } else {
            format!(
                "face {}: reaches the {}° asked (smallest angle {:.2}°); its shaping stopped at a bound ({limits}), for information only",
                u.face, spec.min_angle, u.smallest_angle
            )
        });
    }
    for o in &stats.over_tolerance {
        let reason = if o.caps.is_empty() {
            String::from("its shared boundary was kept")
        } else {
            let caps = o.caps.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>().join(", ");
            format!("its refinement stopped at a bound ({caps})")
        };
        let how = if o.within {
            "still within it"
        } else if o.sag > o.tol {
            "past it"
        } else {
            "within it where measured"
        };
        notes.push(format!(
            "face {}: {reason}. Its triangles lie up to {:.3e} mm off the surface, {how} (chord tolerance {:.3e} mm{})",
            o.face,
            o.sag,
            o.tol,
            if o.unmeasured > 0 { format!(", {} middles unmeasured", o.unmeasured) } else { String::new() }
        ));
    }
    for e in stats.edges_capped.iter().filter(|e| !e.within) {
        notes.push(format!(
            "edge {}: its sampling stopped at a bound ({:?}); its chords lie up to {:.3e} mm off the curve, past the {:.3e} mm chord tolerance",
            e.edge, e.cap, e.sag, e.tol
        ));
    }
    notes
}

/// The display mesh of a body at `quality`'s chord ([`solidcraft_kernel::Body::mesh`]): for the
/// GLB export, a format for viewing, and the mass properties.
pub(crate) fn display_mesh_at(b: &solidcraft_kernel::Body, quality: MeshQuality) -> Result<Mesh> {
    Ok(b.mesh(&solidcraft_kernel::MeshTolerance::chord(quality.chord(b.size())))?)
}

/// The export's warning for a closed body whose welded mesh is not a clean closed surface: the
/// sides used by one triangle only (a hole) and those used by more than two (non-manifold, as
/// slicers report them: a defect, or parts of the body touching along an edge), with a vertex
/// of the first such side, so a mesh a slicer would refuse or repair is never written silently.
/// `as_f32`: the file stores its coordinates as `f32` (STL, plain 3MF), so vertices that round
/// to the same point are one, as a reader sees them. `None` when every side is used twice.
#[cfg(test)]
pub(crate) fn unsealed_note(positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool) -> Option<String> {
    mesh_topology_note(positions, triangles, as_f32, true).0
}

/// Count edges used once (`once`), edges used more than twice (`over`), edges shared by two
/// triangles whose boundary runs go the same way (`flipped`), and the lowest invalid edge at file
/// precision (`as_f32` merges vertices that round to the same `f32` coordinates).
fn mesh_topology_counts(positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool, require_closed: bool) -> (usize, usize, usize, Option<(u32, u32)>) {
    #[cfg(test)]
    topology_scope::bump_count_calls();
    use std::collections::HashMap;
    // The vertex each index is in the file: itself, or the first with the same f32 point.
    let canon: Vec<u32> = if as_f32 {
        let mut first: HashMap<[u32; 3], u32> = HashMap::with_capacity(positions.len());
        positions
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let key = [p.x as f32, p.y as f32, p.z as f32].map(|c| (c + 0.0).to_bits());
                *first.entry(key).or_insert(u32::try_from(i).unwrap_or(u32::MAX))
            })
            .collect()
    } else {
        (0..positions.len()).map(|i| u32::try_from(i).unwrap_or(u32::MAX)).collect()
    };
    let at = |i: u32| canon.get(i as usize).copied().unwrap_or(i);
    let mut uses: HashMap<(u32, u32), (u32, u32)> = HashMap::with_capacity(triangles.len() * 3 / 2);
    for t in triangles {
        let t = t.map(at);
        if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
            continue;
        }
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let counts = uses.entry((a.min(b), a.max(b))).or_insert((0, 0));
            if a < b {
                counts.0 += 1;
            } else {
                counts.1 += 1;
            }
        }
    }
    let (mut over, mut once, mut flipped, mut first) = (0usize, 0usize, 0usize, None::<(u32, u32)>);
    for (&side, &(fwd, bwd)) in &uses {
        let n = fwd + bwd;
        if fwd == 1 && bwd == 1 {
            continue;
        }
        if n > 2 {
            over += 1;
        } else if n == 1 {
            once += 1;
            if !require_closed {
                continue;
            }
        } else {
            flipped += 1;
        }
        // the lowest side, so the place named is the same from one run to the next
        if first.is_none_or(|f| side < f) {
            first = Some(side);
        }
    }
    (once, over, flipped, first)
}

/// Check incidence at the file's precision, returning both the human-readable defect note (if any)
/// and the raw edge counts so callers can reuse them without a second triangle pass. A sheet can
/// have edges used once along its boundary.
fn mesh_topology_note(positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool, require_closed: bool) -> (Option<String>, MeshTopologyCounts) {
    let (once, over, flipped, first) = mesh_topology_counts(positions, triangles, as_f32, require_closed);
    let counts = MeshTopologyCounts { has_tris: true, open_edges: once, non_manifold_edges: over, inverted_edges: flipped };
    let Some(p) = first.and_then(|f| positions.get(f.0 as usize)) else {
        return (None, counts);
    };
    // (to the micrometre, a hair below zero reading 0)
    let um = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
    let sides = |n: usize| if n == 1 { "1 side".to_string() } else { format!("{n} sides") };
    let mut what = Vec::new();
    if require_closed && once > 0 {
        what.push(format!("{} used by one triangle only (a hole)", sides(once)));
    }
    if over > 0 {
        what.push(format!("{} used by more than two triangles (non-manifold: a defect, or parts touching along an edge)", sides(over)));
    }
    if flipped > 0 {
        what.push(format!("{} shared by two triangles facing opposite ways (inverted winding)", sides(flipped)));
    }
    let problem = if require_closed { "is not a clean closed surface" } else { "has non-manifold edges" };
    let note = Some(format!(
        "the mesh written {problem}: {}; a vertex of the first is at ({}, {}, {}). Slicers will report or repair it",
        what.join("; "),
        um(p.x),
        um(p.y),
        um(p.z)
    ));
    (note, counts)
}

/// Per-body mesh closure counts at an export format's coordinate precision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyMeshTopology {
    /// Name of the exported body.
    pub body: String,
    /// True when the welded mesh has at least one surviving triangle and zero open, non-manifold,
    /// or inverted-winding edges.
    pub watertight: bool,
    /// Edges used by a single triangle (holes or unsealed sheet boundaries).
    pub open_edges: usize,
    /// Edges shared by more than two triangles (non-manifold).
    pub non_manifold_edges: usize,
    /// Edges shared by two triangles facing opposite ways (inverted winding).
    pub inverted_edges: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct MeshTopologyCounts {
    has_tris: bool,
    open_edges: usize,
    non_manifold_edges: usize,
    inverted_edges: usize,
}

/// Scoped per-body mesh topology collector populated directly by the mesh writers (`STL`, `OBJ`,
/// `3MF`, grouped exports) so `require_watertight` never tessellates or welds a body twice.
mod topology_scope {
    use std::cell::{Cell, RefCell};
    use std::sync::{Arc, Mutex};

    use super::{BodyMeshTopology, IoError, MeshTopologyCounts, Result, format_non_watertight_error};

    #[derive(Clone)]
    pub(crate) struct Scope {
        pub(crate) strict: bool,
        reports: Arc<Mutex<Vec<BodyMeshTopology>>>,
        #[cfg(test)]
        count_calls: Arc<std::sync::atomic::AtomicUsize>,
    }

    thread_local! {
        static CURRENT: RefCell<Option<Scope>> = const { RefCell::new(None) };
        static LAST_COUNTS: Cell<Option<MeshTopologyCounts>> = const { Cell::new(None) };
    }

    pub(crate) struct Guard(Option<Scope>);

    impl Drop for Guard {
        fn drop(&mut self) {
            LAST_COUNTS.with(|c| c.set(None));
            CURRENT.with(|slot| *slot.borrow_mut() = self.0.take());
        }
    }

    pub(crate) fn new(strict: bool) -> Scope {
        Scope {
            strict,
            reports: Arc::new(Mutex::new(Vec::new())),
            #[cfg(test)]
            count_calls: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    #[cfg(test)]
    pub(crate) fn bump_count_calls() {
        CURRENT.with(|slot| {
            if let Some(scope) = slot.borrow().as_ref() {
                scope.count_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn count_calls() -> usize {
        CURRENT.with(|slot| slot.borrow().as_ref().map_or(0, |s| s.count_calls.load(std::sync::atomic::Ordering::Relaxed)))
    }

    pub(crate) fn current() -> Option<Scope> {
        CURRENT.with(|slot| slot.borrow().clone())
    }

    pub(crate) fn enter(scope: Option<Scope>) -> Guard {
        LAST_COUNTS.with(|c| c.set(None));
        Guard(CURRENT.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), scope)))
    }

    pub(crate) fn active() -> bool {
        CURRENT.with(|slot| slot.borrow().is_some())
    }

    pub(crate) fn is_strict() -> bool {
        CURRENT.with(|slot| slot.borrow().as_ref().is_some_and(|s| s.strict))
    }

    pub(crate) fn set_last_counts(counts: Option<MeshTopologyCounts>) {
        LAST_COUNTS.with(|c| c.set(counts));
    }

    pub(crate) fn take_last_counts() -> Option<MeshTopologyCounts> {
        LAST_COUNTS.with(|c| c.replace(None))
    }

    pub(crate) fn push(report: BodyMeshTopology) {
        CURRENT.with(|slot| {
            if let Some(scope) = slot.borrow().as_ref()
                && let Ok(mut guard) = scope.reports.lock()
            {
                guard.push(report);
            }
        });
    }

    pub(crate) fn enforce_strict() -> Result<()> {
        let err = CURRENT.with(|slot| {
            let borrowed = slot.borrow();
            let scope = borrowed.as_ref()?;
            if !scope.strict {
                return None;
            }
            let guard = scope.reports.lock().ok()?;
            format_non_watertight_error(&guard)
        });
        if let Some(msg) = err {
            return Err(IoError::Invalid(msg));
        }
        Ok(())
    }

    pub(crate) fn take(scope: &Scope) -> Vec<BodyMeshTopology> {
        scope.reports.lock().map(|mut guard| std::mem::take(&mut *guard)).unwrap_or_default()
    }
}

/// Run a mesh export closure `f`, collecting per-body [`BodyMeshTopology`] directly from the
/// writer's welded meshes without re-tessellating or re-welding. When `strict` is `true`, each
/// writer also refuses non-watertight meshes before returning its encoded bytes.
pub fn collect_mesh_topology<T, E>(
    strict: bool,
    f: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<(T, Vec<BodyMeshTopology>), E> {
    let scope = topology_scope::new(strict);
    let _guard = topology_scope::enter(Some(scope.clone()));
    let value = f()?;
    Ok((value, topology_scope::take(&scope)))
}

/// Build a [`BodyMeshTopology`] report for a welded mesh when a [`collect_mesh_topology`] scope is
/// active. When `reuse_weld_counts` is `true` and the weld pass already ran `mesh_topology_counts`
/// at the exact written precision, its counts are reused directly without a second triangle pass.
pub(crate) fn body_topology_report(
    name: &str,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    as_f32: bool,
    reuse_weld_counts: bool,
) -> Option<BodyMeshTopology> {
    let cached = topology_scope::take_last_counts();
    if !topology_scope::active() {
        return None;
    }
    let counts = if reuse_weld_counts && let Some(c) = cached {
        c
    } else {
        let has_tris = has_surviving_facets(positions, triangles, as_f32);
        let (open_edges, non_manifold_edges, inverted_edges, _) = mesh_topology_counts(positions, triangles, as_f32, true);
        MeshTopologyCounts { has_tris, open_edges, non_manifold_edges, inverted_edges }
    };
    let watertight = counts.has_tris && counts.open_edges == 0 && counts.non_manifold_edges == 0 && counts.inverted_edges == 0;
    Some(BodyMeshTopology {
        body: name.to_string(),
        watertight,
        open_edges: counts.open_edges,
        non_manifold_edges: counts.non_manifold_edges,
        inverted_edges: counts.inverted_edges,
    })
}

/// Record a body's [`BodyMeshTopology`] into the active [`collect_mesh_topology`] scope (if any).
pub(crate) fn record_mesh_topology(report: Option<BodyMeshTopology>) {
    if let Some(report) = report {
        topology_scope::push(report);
    }
}

/// Enforce the active [`collect_mesh_topology`] scope's `strict` guard before returning encoded
/// mesh bytes to the caller.
pub(crate) fn finish_mesh_topology() -> Result<()> {
    topology_scope::enforce_strict()
}

/// Format a refusal message when one or more exported bodies in `reports` are not watertight.
#[must_use]
pub fn format_non_watertight_error(reports: &[BodyMeshTopology]) -> Option<String> {
    let mut bad = Vec::new();
    for r in reports {
        if r.watertight {
            continue;
        }
        let mut parts = Vec::new();
        if r.open_edges > 0 {
            parts.push(if r.open_edges == 1 { "1 open edge".to_string() } else { format!("{} open edges", r.open_edges) });
        }
        if r.non_manifold_edges > 0 {
            parts.push(if r.non_manifold_edges == 1 {
                "1 non-manifold edge".to_string()
            } else {
                format!("{} non-manifold edges", r.non_manifold_edges)
            });
        }
        if r.inverted_edges > 0 {
            parts.push(if r.inverted_edges == 1 { "1 inverted edge".to_string() } else { format!("{} inverted edges", r.inverted_edges) });
        }
        if parts.is_empty() {
            parts.push("no surviving triangles".to_string());
        }
        bad.push(format!("{} ({})", r.body, parts.join(", ")));
    }
    if bad.is_empty() { None } else { Some(format!("mesh is not watertight: {}", bad.join("; "))) }
}

/// Result of [`weld_closed_lines`]: welded vertices, triangles, preserved triangle tags, tracked
/// polylines, the weld distance used, and any topology defect warning.
type WeldedMesh = (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>, Vec<Vec<u32>>, f64, Option<String>);

/// Topology check required for a welded body mesh: `Some(true)` for a closed solid, `Some(false)`
/// for a single-face surface (no non-manifold edges, open boundary allowed), `None` otherwise.
fn topology_check(b: &solidcraft_kernel::Body) -> Option<bool> {
    let surface = b.is_surface();
    (!b.is_mesh() && (!surface || b.face_count() == 1)).then_some(!surface)
}

/// Whether at least one triangle survives serialization (`f32` quantization when `as_f32`).
pub(crate) fn has_surviving_facets(positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool) -> bool {
    if !as_f32 {
        return !triangles.is_empty();
    }
    let bits = |i: u32| -> Option<[u32; 3]> {
        let p = positions.get(i as usize)?;
        Some([p.x as f32, p.y as f32, p.z as f32].map(|c| (c + 0.0).to_bits()))
    };
    triangles.iter().any(|t| matches!((bits(t[0]), bits(t[1]), bits(t[2])), (Some(a), Some(b), Some(c)) if a != b && b != c && c != a))
}

/// What an export says of the welded mesh of body `name`: the defect `note` tells of, if any. A body
/// with no facet left in the file is told as skipped, as one that could not be meshed is, so that
/// the replies count it among the bodies left out.
fn welded_note(name: &str, note: Option<String>, positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool) -> Option<String> {
    if has_surviving_facets(positions, triangles, as_f32) {
        return note.map(|note| format!("{name}: {note}"));
    }
    let why = note.unwrap_or_else(|| "its mesh has no triangle to write".into());
    Some(format!("{name}: skipped: {why}"))
}

/// Triangle count stored in the 4-byte binary STL header field (0 if shorter than 84 bytes).
pub(crate) fn stl_binary_facet_count(bytes: &[u8]) -> u32 {
    bytes.get(80..84).and_then(|s| s.try_into().ok()).map_or(0, u32::from_le_bytes)
}

/// Scale `positions` to metres, run `f32`-precision exact welding/fold cancellation for `b`,
/// and report `(metres_mesh, has_surviving_f32_facets, closed_manifold_in_f32)`.
pub(crate) fn prepare_metres_stl(b: &solidcraft_kernel::Body, positions: &[Vec3], triangles: &[[u32; 3]]) -> (Mesh, bool, bool) {
    let in_metres: Vec<Vec3> = positions.iter().map(|p| *p * 1e-3).collect();
    let (pos, tris, _, _, _, _) = weld_closed_lines(&in_metres, triangles, &[], &[], 0.0, topology_check(b), true);
    let has_facets = has_surviving_facets(&pos, &tris, true);
    let closed_in_f32 = has_facets && mesh_topology_note(&pos, &tris, true, true).0.is_none();
    (Mesh { positions: pos, triangles: tris, ..Mesh::default() }, has_facets, closed_in_f32)
}

/// Retry smaller weld distances (down to exact `0.0` bit-equality, and if needed `f32`
/// quantization with exact `0.0` fold cancellation) when `original` fails topology checks.
#[allow(clippy::too_many_arguments)]
fn retry_smaller_welds(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tags: &[u32],
    lines: &[Vec<Vec3>],
    eps: f64,
    original: (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>, Vec<Vec<u32>>),
    require_closed: bool,
    as_f32: bool,
) -> WeldedMesh {
    if triangles.is_empty() {
        topology_scope::set_last_counts(Some(MeshTopologyCounts { has_tris: false, open_edges: 0, non_manifold_edges: 0, inverted_edges: 0 }));
        return (original.0, original.1, original.2, original.3, eps, None);
    }
    let defect = |pos: &[Vec3], tris: &[[u32; 3]], f32_prec: bool| -> (Option<String>, MeshTopologyCounts) {
        if !has_surviving_facets(pos, tris, f32_prec) {
            let msg = if f32_prec {
                "the mesh written lost every triangle at 32-bit float precision".to_string()
            } else {
                "welding collapsed every triangle".to_string()
            };
            return (Some(msg), MeshTopologyCounts { has_tris: false, open_edges: 0, non_manifold_edges: 0, inverted_edges: 0 });
        }
        mesh_topology_note(pos, tris, f32_prec, require_closed)
    };
    let (orig_note, orig_counts) = defect(&original.0, &original.1, as_f32);
    let Some(note) = orig_note else {
        topology_scope::set_last_counts(Some(orig_counts));
        return (original.0, original.1, original.2, original.3, eps, None);
    };
    let mut f64_clean = (as_f32 && defect(&original.0, &original.1, false).0.is_none())
        .then(|| (original.0.clone(), original.1.clone(), original.2.clone(), original.3.clone(), eps));
    for factor in [0.1, 0.01, 0.001, 0.0001, 1e-6, 0.0] {
        let distance = eps * factor;
        let candidate = threemf::weld_tagged_lines(positions, triangles, tags, distance, lines);
        if candidate.1.is_empty() {
            continue;
        }
        let (cand_note, cand_counts) = defect(&candidate.0, &candidate.1, as_f32);
        if cand_note.is_none() {
            topology_scope::set_last_counts(Some(cand_counts));
            return (candidate.0, candidate.1, candidate.2, candidate.3, distance, None);
        }
        if f64_clean.is_none() && as_f32 && defect(&candidate.0, &candidate.1, false).0.is_none() {
            f64_clean = Some((candidate.0, candidate.1, candidate.2, candidate.3, distance));
        }
    }
    if let Some((clean_pos, clean_tris, clean_tags, clean_paths, distance)) = f64_clean {
        // Sub-ULP slivers can close in f64 while snapping onto an opposite-winding fold in f32:
        // quantizing once and welding at 0.0 drops degenerate triangles and cancels those folds.
        let snap_f32 = |p: Vec3| {
            let [x, y, z] = p.to_f32().map(f64::from);
            Vec3::new(x, y, z)
        };
        let qpos: Vec<Vec3> = clean_pos.iter().copied().map(snap_f32).collect();
        let qlines: Vec<Vec<Vec3>> = clean_paths.iter().map(|path| path.iter().filter_map(|&v| qpos.get(v as usize).copied()).collect()).collect();
        let snapped = threemf::weld_tagged_lines(&qpos, &clean_tris, &clean_tags, 0.0, &qlines);
        let (snap_note, snap_counts) = defect(&snapped.0, &snapped.1, true);
        if snap_note.is_none() {
            topology_scope::set_last_counts(Some(snap_counts));
            return (snapped.0, snapped.1, snapped.2, snapped.3, distance, None);
        }
    }
    topology_scope::set_last_counts(Some(orig_counts));
    (original.0, original.1, original.2, original.3, eps, Some(note))
}

/// Weld a mesh at `eps`, stepping down to smaller distances if `require_closed` is `Some(...)` and
/// welding breaks topology.
fn weld_closed_lines(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    tags: &[u32],
    lines: &[Vec<Vec3>],
    eps: f64,
    require_closed: Option<bool>,
    as_f32: bool,
) -> WeldedMesh {
    topology_scope::set_last_counts(None);
    let original = threemf::weld_tagged_lines(positions, triangles, tags, eps, lines);
    match require_closed {
        Some(closed) => retry_smaller_welds(positions, triangles, tags, lines, eps, original, closed, as_f32),
        None => (original.0, original.1, original.2, original.3, eps, None),
    }
}

/// Weld (`positions`, `triangles`) for body `b`, preserving closure / manifoldness for solids and single-face sheets.
pub(crate) fn weld_body_mesh(
    b: &solidcraft_kernel::Body,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    as_f32: bool,
) -> (Vec<Vec3>, Vec<[u32; 3]>, Option<String>) {
    weld_body_mesh_at(b, positions, triangles, weld_eps(b), as_f32)
}

/// [`weld_body_mesh`] with an explicit weld tolerance `eps` (already in the coordinates' length unit).
pub(crate) fn weld_body_mesh_at(
    b: &solidcraft_kernel::Body,
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    eps: f64,
    as_f32: bool,
) -> (Vec<Vec3>, Vec<[u32; 3]>, Option<String>) {
    let (positions, triangles, _, _, _, note) = weld_closed_lines(positions, triangles, &[], &[], eps, topology_check(b), as_f32);
    (positions, triangles, note)
}

/// Distance within which an exported mesh's vertices are welded (STL, 3MF and OBJ alike).
pub(crate) fn weld_eps(b: &solidcraft_kernel::Body) -> f64 {
    weld_distance(b.size())
}

/// Unit-density mass properties about a closed body's centre for reports and robot exports.
/// Use the kernel's exact integral when available. Mesh bodies and bodies held by a kernel
/// without an inertia integral use their welded mesh.
pub fn inertia_properties(b: &solidcraft_kernel::Body) -> Result<Option<MassProperties>> {
    if let Some(inertia) = solidcraft_kernel::measure_inertia(b)? {
        // The same integration cached the volume and centroid.
        let m = solidcraft_kernel::measure_mass(b)?;
        return Ok(Some(MassProperties { volume: m.volume, centroid: m.centroid, inertia }));
    }
    mass_properties(b)
}

/// Unit-density [`MassProperties`] of the body's welded display mesh at standard quality.
/// Returns `None` when that mesh does not close.
pub fn mass_properties(b: &solidcraft_kernel::Body) -> Result<Option<MassProperties>> {
    let m = display_mesh_at(b, MeshQuality::Standard)?;
    let (positions, triangles, _) = weld_body_mesh(b, &m.positions, &m.triangles, false);
    Ok(Mesh { positions, triangles, ..Mesh::default() }.mass_properties())
}

/// Binary STL of several meshes (one solid), skipping triangles whose vertices collapse in `f32`.
pub fn stl_binary(meshes: &[Mesh], name: &str) -> Vec<u8> {
    let n: usize = meshes.iter().map(|m| m.triangles.len()).sum();
    let mut out = Vec::with_capacity(84 + n * 50);
    let mut header = format!("SolidCraft STL {name}").into_bytes();
    header.resize(80, b' ');
    out.extend_from_slice(&header);
    out.extend_from_slice(&0u32.to_le_bytes());
    let f32_bits = |v: Vec3| v.to_f32().map(|c| (c + 0.0).to_bits());
    let mut written = 0u32;
    for m in meshes {
        for t in &m.triangles {
            let Some([a, b, c]) = m.tri(t) else { continue };
            let (ka, kb, kc) = (f32_bits(a), f32_bits(b), f32_bits(c));
            if ka == kb || kb == kc || kc == ka {
                continue;
            }
            let nrm = (b - a).cross(c - a).normalized().unwrap_or_default();
            for v in [nrm, a, b, c] {
                for x in v.to_f32() {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
            written = written.saturating_add(1);
        }
    }
    if let Some(count) = out.get_mut(80..84) {
        count.copy_from_slice(&written.to_le_bytes());
    }
    out
}

/// [`stl_binary`] scaled to a target length unit (`mm_per_unit` millimetres per unit).
///
/// Normals come from the millimetre vertices before scaling so small facets keep their unit
/// normals in metres or feet, while `f32` vertex-collapse checks run on the scaled coordinates.
pub fn stl_binary_in(meshes: &[Mesh], name: &str, mm_per_unit: f64) -> Vec<u8> {
    if mm_per_unit == 1.0 {
        return stl_binary(meshes, name);
    }
    let n: usize = meshes.iter().map(|m| cad_geom::export_mesh::mesh_triangles(m).len()).sum();
    let mut out = Vec::with_capacity(84 + n * 50);
    let mut header = format!("SolidCraft STL {name}").into_bytes();
    header.resize(80, b' ');
    out.extend_from_slice(&header);
    out.extend_from_slice(&0u32.to_le_bytes());
    let f32_bits = |v: Vec3| v.to_f32().map(|c| (c + 0.0).to_bits());
    let mut written = 0u32;
    for m in meshes {
        for facet in cad_geom::export_mesh::scaled_mesh_facets(m, mm_per_unit) {
            let [a, b, c] = facet.vertices;
            let (ka, kb, kc) = (f32_bits(a), f32_bits(b), f32_bits(c));
            if ka == kb || kb == kc || kc == ka {
                continue;
            }
            for v in [facet.normal, a, b, c] {
                for x in v.to_f32() {
                    out.extend_from_slice(&x.to_le_bytes());
                }
            }
            out.extend_from_slice(&[0, 0]);
            written = written.saturating_add(1);
        }
    }
    if let Some(count) = out.get_mut(80..84) {
        count.copy_from_slice(&written.to_le_bytes());
    }
    out
}

/// ASCII STL.
pub fn stl_ascii(meshes: &[Mesh], name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_ascii_graphic()).collect();
    let mut s = format!("solid {name}\n");
    for m in meshes {
        for t in &m.triangles {
            if let Some(tri) = m.tri(t) {
                push_facet(&mut s, tri);
            }
        }
    }
    s += &format!("endsolid {name}\n");
    s
}

/// [`stl_ascii`] scaled to a target length unit (`mm_per_unit` millimetres per unit).
/// When `mm_per_unit == 1.0`, delegates directly to [`stl_ascii`] so output is byte-identical.
pub fn stl_ascii_in(meshes: &[Mesh], name: &str, mm_per_unit: f64) -> String {
    if mm_per_unit == 1.0 {
        return stl_ascii(meshes, name);
    }
    let name: String = name.chars().filter(|c| c.is_ascii_graphic()).collect();
    let mut s = format!("solid {name}\n");
    for m in meshes {
        for facet in cad_geom::export_mesh::scaled_mesh_facets(m, mm_per_unit) {
            push_scaled_facet(&mut s, &facet);
        }
    }
    s += &format!("endsolid {name}\n");
    s
}

/// One pre-scaled ASCII STL facet (unit normal + scaled vertices computed in `cad-geom`).
fn push_scaled_facet(s: &mut String, facet: &cad_geom::export_mesh::ScaledFacet) {
    use std::fmt::Write as _;
    let n = facet.normal;
    let _ = write!(s, "  facet normal {:e} {:e} {:e}\n    outer loop\n", n.x, n.y, n.z);
    for v in facet.vertices {
        let _ = writeln!(s, "      vertex {:e} {:e} {:e}", v.x, v.y, v.z);
    }
    *s += "    endloop\n  endfacet\n";
}

/// One ASCII STL facet. Written into the text rather than formatted apart and appended: the same
/// bytes, without a string made and dropped per line.
fn push_facet(s: &mut String, [a, b, c]: [Vec3; 3]) {
    use std::fmt::Write as _;
    let n = (b - a).cross(c - a).normalized().unwrap_or_default();
    let _ = write!(s, "  facet normal {:e} {:e} {:e}\n    outer loop\n", n.x, n.y, n.z);
    for v in [a, b, c] {
        let _ = writeln!(s, "      vertex {:e} {:e} {:e}", v.x, v.y, v.z);
    }
    *s += "    endloop\n  endfacet\n";
}

/// A name written after `solid` in an ASCII STL: every character that is not printable ASCII
/// (white space, control characters, anything beyond ASCII) becomes `_`, so the name is one
/// word; an empty name becomes `_`.
fn stl_solid_name(raw: &str) -> String {
    let name: String = raw.chars().map(|c| if c.is_ascii_graphic() { c } else { '_' }).collect();
    if name.is_empty() { "_".to_string() } else { name }
}

/// Validated region identifier for `solids: "named"` across Wavefront OBJ (`g <name>`), ASCII STL
/// (`solid <name>`), and OpenFOAM dictionary `word` identifiers: `[A-Za-z_][A-Za-z0-9_.-]*`.
pub fn named_group_token(label: &str) -> Result<String> {
    let trimmed = label.trim();
    if trimmed.is_empty() || label.chars().any(char::is_control) {
        return Err(IoError::Invalid("mesh face group name must not be empty or contain control characters".into()));
    }
    let mapped: String = trimmed.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '_' }).collect();
    let starts_ident = mapped.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    Ok(if starts_ident { mapped } else { format!("_{mapped}") })
}

/// Short unit symbol for a millimetre scale factor (`"mm"`, `"cm"`, `"m"`, `"in"`, `"ft"`).
fn unit_label(mm_per_unit: f64) -> String {
    solidcraft_doc::point_cloud::UNITS
        .iter()
        .find(|(_, mm)| (*mm - mm_per_unit).abs() <= 1e-12)
        .map_or_else(|| format!("{mm_per_unit} mm"), |(name, _)| (*name).to_string())
}

/// How a grouped ASCII STL or Wavefront OBJ export partitions triangles across solid/group blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshGrouping<'a> {
    /// One block per B-rep face (`solids: "face"`), using any label in `face_names` or else the
    /// persistent face reference, deduplicated with `_2`, `_3`, …
    Face { face_names: &'a FaceNames },
    /// One block per logical face group (`solids: "named"`), merging all faces across exported
    /// bodies that share a label.
    Named { face_names: &'a FaceNames, preferred_order: &'a [String], unnamed_solid: Option<&'a str>, require_named_faces: bool },
}

/// One solid/group block written by a grouped mesh export, before exact B-rep area enrichment.
#[derive(Clone, Debug, PartialEq)]
pub struct WrittenSolidGroup {
    /// Sanitized token written in `solid <name>` (ASCII STL) or `g <name>` (Wavefront OBJ).
    pub name: String,
    /// Original logical label before token sanitization.
    pub label: String,
    /// `true` when this group collected faces left unnamed under [`MeshGrouping::Named`].
    pub unnamed: bool,
    /// Count of B-rep faces (or mesh-body face slots) assigned to this group.
    pub faces: usize,
    /// Count of welded triangles written in this group.
    pub triangle_count: usize,
    /// Sum of welded triangle areas in squared output length units (`units²`).
    pub mesh_area: f64,
    /// Originating `(body_name, face_index)` pairs assigned to this group, in deterministic order.
    pub source_faces: Vec<(String, usize)>,
}

struct PreparedGroup {
    report: WrittenSolidGroup,
    facets: Vec<cad_geom::export_mesh::ScaledFacet>,
    /// Per-body `(body_index, triangles)` referencing that body's welded vertex buffer.
    body_triangles: Vec<(usize, Vec<[u32; 3]>)>,
}

struct PreparedGroupedMesh {
    /// Scaled welded vertex positions per successfully meshed body.
    body_positions: Vec<Vec<Vec3>>,
    /// Deduplicated 0-based welded vertex pairs `[u, v]` for B-rep / group-boundary feature edges per body.
    body_feature_edges: Vec<Vec<[u32; 2]>>,
    groups: Vec<PreparedGroup>,
    notes: Vec<String>,
}

struct BodyEdgeMeta {
    display_only: bool,
    seams: Vec<bool>,
    smooth_edges: Vec<bool>,
    sharp_edges: Vec<bool>,
    edge_faces: Vec<Vec<u32>>,
    paths: Vec<Vec<u32>>,
}

enum EdgeGroupMap<'a> {
    WholeBody,
    PerFace,
    ByTable(&'a [usize]),
}

/// Populate B-rep periodic-seam and G1-tangent smooth-edge flags on an export `mesh`.
/// [`solidcraft_kernel::Body::export_mesh_with`] leaves display edge flags unset; flagging here
/// only when `feature_edges` is requested keeps default exports untouched while excluding periodic
/// seams and internal G1 fillet rails from emitted `l` feature edges and preserving measured
/// sub-0.5° B-rep creases (`mesh.sharp_edges`).
fn flag_export_feature_edges(body: &solidcraft_kernel::Body, mesh: &mut Mesh) {
    if mesh.display_only_edges || body.is_mesh() {
        return;
    }
    body.flag_mesh_edges(mesh);
    let tangent = body.tangent_joins(mesh);
    let n = mesh.edges.len();
    let mut smooth_edges = Vec::with_capacity(n);
    let mut sharp_edges = Vec::with_capacity(n);
    for e in 0..n {
        let is_tangent = tangent.get(e).copied().unwrap_or(false);
        let is_sharp = !is_tangent && mesh.sharp_edges.get(e).copied().unwrap_or(false);
        let is_smooth = is_tangent || (!is_sharp && mesh.smooth_edges.get(e).copied().unwrap_or(false));
        smooth_edges.push(is_smooth);
        sharp_edges.push(is_sharp);
    }
    mesh.smooth_edges = smooth_edges;
    mesh.sharp_edges = sharp_edges;
}

/// Collect unique undirected 0-based vertex-pair segments `[u, v]` along the selected B-rep edges
/// of a body (`paths` are [`weld_closed_lines`]'s welded vertex paths for `mesh.edges`).
///
/// An edge is retained when it is not a display-only mesh outline and is either:
/// - a non-seam open sheet boundary (`edge_faces.len() == 1`),
/// - a boundary between two distinct exported face groups (`groups`), or
/// - a non-seam B-rep crease (`!seams[e] && (sharp_edges[e] || !smooth_edges[e])`).
fn collect_feature_edge_segments(
    display_only: bool,
    seams: &[bool],
    smooth_edges: &[bool],
    sharp_edges: &[bool],
    edge_faces: &[Vec<u32>],
    paths: &[Vec<u32>],
    groups: EdgeGroupMap<'_>,
) -> Vec<[u32; 2]> {
    if display_only {
        return Vec::new();
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut segments = Vec::new();
    for (e, path) in paths.iter().enumerate() {
        let is_seam = seams.get(e).copied().unwrap_or(false);
        let is_smooth = smooth_edges.get(e).copied().unwrap_or(false);
        let is_sharp = sharp_edges.get(e).copied().unwrap_or(false);
        let incident = edge_faces.get(e).map(Vec::as_slice).unwrap_or(&[]);
        let open_boundary = !is_seam && incident.len() == 1;
        let group_boundary = match groups {
            EdgeGroupMap::WholeBody => false,
            EdgeGroupMap::PerFace => !is_seam && incident.len() >= 2 && incident.iter().skip(1).any(|&f| Some(f) != incident.first().copied()),
            EdgeGroupMap::ByTable(table) => {
                if incident.len() >= 2 {
                    let first = incident.first().and_then(|&f| table.get(f as usize)).copied();
                    incident.iter().skip(1).any(|&f| table.get(f as usize).copied() != first)
                } else {
                    false
                }
            }
        };
        let sharp_brep_edge = !is_seam && (is_sharp || !is_smooth);
        if !(open_boundary || group_boundary || sharp_brep_edge) {
            continue;
        }
        for pair in path.windows(2) {
            let (Some(&u), Some(&v)) = (pair.first(), pair.get(1)) else { continue };
            if u != v && seen.insert((u.min(v), u.max(v))) {
                segments.push([u, v]);
            }
        }
    }
    segments
}

fn validate_mesh_face_names(sel: &[&solidcraft_doc::ModelBody], face_names: &FaceNames) -> Result<()> {
    if face_names.is_empty() {
        return Ok(());
    }
    let by_body: std::collections::BTreeMap<&str, &solidcraft_doc::ModelBody> = sel.iter().map(|b| (b.name.as_str(), *b)).collect();
    for (body, wanted) in face_names {
        let placed = *by_body.get(body.as_str()).ok_or_else(|| IoError::Invalid(format!("mesh face names: body `{body}` is outside the export")))?;
        let refs = solidcraft_doc::naming::face_names(placed);
        let mut seen = std::collections::BTreeSet::new();
        for reference in refs.iter() {
            if let Some(label) = wanted.get(reference)
                && (label.trim().is_empty() || label.chars().any(char::is_control) || reference.is_empty() || !seen.insert(reference.as_str()))
            {
                return Err(IoError::Invalid(format!("mesh face names: invalid name or ambiguous reference on `{body}`, face `{reference}`")));
            }
        }
        if let Some(missing) = wanted.keys().find(|key| !seen.contains(key.as_str())) {
            return Err(IoError::Invalid(format!("mesh face names: body `{body}` has no face `{missing}`")));
        }
    }
    Ok(())
}

fn prepare_grouped_mesh(
    state: &ModelState,
    bodies: &[String],
    grouping: &MeshGrouping<'_>,
    quality: MeshOptions,
    mm_per_unit: f64,
    feature_edges: bool,
) -> Result<PreparedGroupedMesh> {
    let sel = selected(state, bodies)?;
    match grouping {
        MeshGrouping::Face { face_names } => validate_mesh_face_names(&sel, face_names)?,
        MeshGrouping::Named { face_names, unnamed_solid, require_named_faces, .. } => {
            if *require_named_faces && unnamed_solid.is_some_and(|s| !s.trim().is_empty()) {
                return Err(IoError::Invalid("`require_named_faces` cannot be combined with `unnamed_solid`".into()));
            }
            validate_mesh_face_names(&sel, face_names)?;
        }
    }

    // Pre-validate `Named` assignments and token uniqueness before running tessellation.
    let named_plan = if let MeshGrouping::Named { face_names, preferred_order, unnamed_solid, require_named_faces } = grouping {
        let catch_all = match unnamed_solid.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let _ = named_group_token(raw)?;
                Some(raw.to_owned())
            }
            None => None,
        };
        let mut explicit_seen = std::collections::BTreeSet::new();
        let mut unnamed_order: Vec<String> = Vec::new();
        let mut per_body_assignments: Vec<Vec<(String, bool)>> = Vec::with_capacity(sel.len());
        for placed in &sel {
            let refs = solidcraft_doc::naming::face_names(placed);
            let slots = if placed.body.is_mesh() { 1 } else { placed.body.face_count().max(refs.len()).max(1) };
            let mut body_assign = Vec::with_capacity(slots);
            for face_idx in 0..slots {
                let explicit = refs.get(face_idx).and_then(|r| face_names.get(&placed.name).and_then(|m| m.get(r))).map(|s| s.trim().to_owned());
                if let Some(label) = explicit {
                    explicit_seen.insert(label.clone());
                    body_assign.push((label, false));
                } else if *require_named_faces {
                    let which = refs.get(face_idx).map_or_else(|| format!("face {face_idx}"), Clone::clone);
                    return Err(IoError::Invalid(format!(
                        "body `{}` has an unnamed face (`{which}`) and `require_named_faces` is true",
                        placed.name
                    )));
                } else {
                    let fallback = catch_all.clone().unwrap_or_else(|| placed.name.clone());
                    if !unnamed_order.contains(&fallback) {
                        unnamed_order.push(fallback.clone());
                    }
                    body_assign.push((fallback, true));
                }
            }
            per_body_assignments.push(body_assign);
        }

        let mut ordered_keys: Vec<(String, bool)> = Vec::new();
        for pref in *preferred_order {
            let trimmed = pref.trim();
            if explicit_seen.remove(trimmed) {
                ordered_keys.push((trimmed.to_owned(), false));
            }
        }
        for rest in explicit_seen {
            ordered_keys.push((rest, false));
        }
        for fallback in unnamed_order {
            ordered_keys.push((fallback, true));
        }

        let mut seen_tokens: std::collections::BTreeMap<String, (String, bool)> = std::collections::BTreeMap::new();
        let mut group_tokens = Vec::with_capacity(ordered_keys.len());
        let mut key_to_index: std::collections::BTreeMap<(String, bool), usize> = std::collections::BTreeMap::new();
        for (idx, (label, unnamed)) in ordered_keys.iter().enumerate() {
            let token = named_group_token(label)?;
            if let Some((prev_label, prev_unnamed)) = seen_tokens.insert(token.clone(), (label.clone(), *unnamed)) {
                if prev_unnamed != *unnamed {
                    let (named_lbl, unnamed_lbl) = if *unnamed { (&prev_label, label) } else { (label, &prev_label) };
                    return Err(IoError::Invalid(format!(
                        "named group `{named_lbl}` and unnamed group `{unnamed_lbl}` both map to group name `{token}`; choose a distinct `unnamed_solid` name"
                    )));
                }
                return Err(IoError::Invalid(format!("face group labels `{prev_label}` and `{label}` both map to group name `{token}`")));
            }
            group_tokens.push((token, label.clone(), *unnamed));
            key_to_index.insert((label.clone(), *unnamed), idx);
        }
        Some((group_tokens, key_to_index, per_body_assignments))
    } else {
        None
    };

    let (items, notes) = per_placed_body(&sel, MeshFailures::KeepSuccessfulBodies, |b, body| {
        let (mut m, mut n) = body_mesh(b, body, quality)?;
        if feature_edges {
            flag_export_feature_edges(&b.body, &mut m);
        }
        let raw_tris = cad_geom::export_mesh::mesh_triangles(&m);
        let raw_tri_faces = cad_geom::export_mesh::mesh_tri_faces(&m).to_vec();
        let count = u32::try_from(raw_tris.len()).map_err(|_| IoError::Invalid("mesh too large".into()))?;
        let source: Vec<u32> = (0..count).collect();
        let tracked_lines: &[Vec<Vec3>] = if feature_edges && !m.display_only_edges { &m.edges } else { &[] };
        let (positions, triangles, origin, paths, _, note) =
            weld_closed_lines(&m.positions, raw_tris, &source, tracked_lines, weld_eps(&b.body), topology_check(&b.body), false);
        let report = body_topology_report(&b.name, &positions, &triangles, false, true);
        n.extend(welded_note(&b.name, note, &positions, &triangles, false));
        let edge_meta = if feature_edges {
            BodyEdgeMeta {
                display_only: m.display_only_edges,
                seams: m.seams,
                smooth_edges: m.smooth_edges,
                sharp_edges: m.sharp_edges,
                edge_faces: m.edge_faces,
                paths,
            }
        } else {
            BodyEdgeMeta {
                display_only: true,
                seams: Vec::new(),
                smooth_edges: Vec::new(),
                sharp_edges: Vec::new(),
                edge_faces: Vec::new(),
                paths: Vec::new(),
            }
        };
        Ok(((positions, triangles, origin, raw_tri_faces, edge_meta, report), n))
    })?;
    for (_, (_, _, _, _, _, report)) in &items {
        record_mesh_topology(report.clone());
    }
    finish_mesh_topology()?;

    let mut body_positions = Vec::with_capacity(items.len());
    let mut body_feature_edges = Vec::with_capacity(items.len());
    if let Some((group_tokens, key_to_index, per_body_assignments)) = named_plan {
        let sel_index: std::collections::BTreeMap<&str, usize> = sel.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
        let group_count = group_tokens.len();
        let mut groups: Vec<PreparedGroup> = group_tokens
            .into_iter()
            .map(|(name, label, unnamed)| PreparedGroup {
                report: WrittenSolidGroup { name, label, unnamed, faces: 0, triangle_count: 0, mesh_area: 0.0, source_faces: Vec::new() },
                facets: Vec::new(),
                body_triangles: Vec::new(),
            })
            .collect();

        for (out_body_idx, (b, (positions, triangles, origin, raw_tri_faces, edge_meta, _))) in items.iter().enumerate() {
            body_positions.push(cad_geom::export_mesh::scaled_positions(positions, mm_per_unit));
            let Some(&orig_sel_idx) = sel_index.get(b.name.as_str()) else {
                body_feature_edges.push(Vec::new());
                continue;
            };
            let Some(assigns) = per_body_assignments.get(orig_sel_idx) else {
                body_feature_edges.push(Vec::new());
                continue;
            };
            let mut face_to_group = Vec::with_capacity(assigns.len());
            for (face_idx, key) in assigns.iter().enumerate() {
                let g_idx = key_to_index.get(key).copied().unwrap_or(0);
                face_to_group.push(g_idx);
                if let Some(g) = groups.get_mut(g_idx) {
                    g.report.faces += 1;
                    g.report.source_faces.push((b.name.clone(), face_idx));
                }
            }
            let segments = if feature_edges {
                collect_feature_edge_segments(
                    edge_meta.display_only,
                    &edge_meta.seams,
                    &edge_meta.smooth_edges,
                    &edge_meta.sharp_edges,
                    &edge_meta.edge_faces,
                    &edge_meta.paths,
                    EdgeGroupMap::ByTable(&face_to_group),
                )
            } else {
                Vec::new()
            };
            body_feature_edges.push(segments);
            let default_group = face_to_group.last().copied().unwrap_or(0);
            let partitioned = cad_geom::export_mesh::partition_welded_facets(
                positions,
                triangles,
                origin,
                raw_tri_faces,
                &face_to_group,
                default_group,
                group_count,
                mm_per_unit,
            );
            for (g_idx, bucket) in partitioned.into_iter().enumerate() {
                if bucket.indices.is_empty() {
                    continue;
                }
                if let Some(g) = groups.get_mut(g_idx) {
                    g.report.triangle_count += bucket.indices.len();
                    g.report.mesh_area += bucket.area;
                    g.facets.extend(bucket.facets);
                    g.body_triangles.push((out_body_idx, bucket.indices));
                }
            }
        }

        for g in &groups {
            if !g.report.unnamed && g.report.triangle_count == 0 {
                return Err(IoError::Invalid(format!("named group `{}` produced no triangles at the requested mesh tolerance", g.report.label)));
            }
        }
        groups.retain(|g| g.report.triangle_count > 0);
        return Ok(PreparedGroupedMesh { body_positions, body_feature_edges, groups, notes });
    }

    // `MeshGrouping::Face`: one block per active B-rep face, preserving `export_stl_face_solids` naming.
    let face_names = match grouping {
        MeshGrouping::Face { face_names } => *face_names,
        MeshGrouping::Named { .. } => return Err(IoError::Empty),
    };
    let several = items.len() > 1;
    let mut used = std::collections::HashSet::new();
    let mut groups = Vec::new();
    for (out_body_idx, (b, (positions, triangles, origin, raw_tri_faces, edge_meta, _))) in items.iter().enumerate() {
        body_positions.push(cad_geom::export_mesh::scaled_positions(positions, mm_per_unit));
        let segments = if feature_edges {
            collect_feature_edge_segments(
                edge_meta.display_only,
                &edge_meta.seams,
                &edge_meta.smooth_edges,
                &edge_meta.sharp_edges,
                &edge_meta.edge_faces,
                &edge_meta.paths,
                EdgeGroupMap::PerFace,
            )
        } else {
            Vec::new()
        };
        body_feature_edges.push(segments);
        let names = solidcraft_doc::naming::face_names(b);
        let mut active_faces = std::collections::BTreeSet::new();
        for &orig in origin {
            active_faces.insert(raw_tri_faces.get(orig as usize).copied().unwrap_or(0));
        }
        if active_faces.is_empty() {
            continue;
        }
        let max_face = active_faces.iter().next_back().copied().unwrap_or(0) as usize;
        let mut face_to_group = vec![active_faces.len(); max_face.saturating_add(1)];
        let ordered_faces: Vec<u32> = active_faces.into_iter().collect();
        for (local_idx, &f) in ordered_faces.iter().enumerate() {
            if let Some(slot) = face_to_group.get_mut(f as usize) {
                *slot = local_idx;
            }
        }
        let partitioned = cad_geom::export_mesh::partition_welded_facets(
            positions,
            triangles,
            origin,
            raw_tri_faces,
            &face_to_group,
            ordered_faces.len(),
            ordered_faces.len(),
            mm_per_unit,
        );
        for (&face, bucket) in ordered_faces.iter().zip(partitioned) {
            if bucket.indices.is_empty() {
                continue;
            }
            let persistent = names.get(face as usize).cloned().unwrap_or_else(|| format!("face{face}"));
            let custom = names.get(face as usize).and_then(|r| face_names.get(&b.name).and_then(|m| m.get(r))).map(|s| s.trim().to_owned());
            let base_label = custom.unwrap_or(persistent);
            let label = if several { format!("{}_{base_label}", b.name) } else { base_label };
            let wanted = stl_solid_name(&label);
            let mut name = wanted.clone();
            let mut n = 2usize;
            while !used.insert(name.clone()) {
                name = format!("{wanted}_{n}");
                n += 1;
            }
            groups.push(PreparedGroup {
                report: WrittenSolidGroup {
                    name,
                    label,
                    unnamed: false,
                    faces: 1,
                    triangle_count: bucket.indices.len(),
                    mesh_area: bucket.area,
                    source_faces: vec![(b.name.clone(), face as usize)],
                },
                facets: bucket.facets,
                body_triangles: vec![(out_body_idx, bucket.indices)],
            });
        }
    }
    Ok(PreparedGroupedMesh { body_positions, body_feature_edges, groups, notes })
}

/// ASCII STL partitioned into `solid <name> ... endsolid <name>` blocks according to `grouping`,
/// scaled to `mm_per_unit` millimetres per output unit, with per-group area summaries.
pub fn export_stl_grouped(
    state: &ModelState,
    bodies: &[String],
    grouping: &MeshGrouping<'_>,
    quality: impl Into<MeshOptions>,
    mm_per_unit: f64,
) -> Result<(Vec<u8>, Vec<WrittenSolidGroup>, Vec<String>)> {
    let prepared = prepare_grouped_mesh(state, bodies, grouping, quality.into(), mm_per_unit, false)?;
    let mut out = String::new();
    let mut reports = Vec::with_capacity(prepared.groups.len());
    for g in prepared.groups {
        out += &format!("solid {}\n", g.report.name);
        for facet in &g.facets {
            push_scaled_facet(&mut out, facet);
        }
        out += &format!("endsolid {}\n", g.report.name);
        reports.push(g.report);
    }
    Ok((out.into_bytes(), reports, prepared.notes))
}

/// Single-file Wavefront OBJ partitioned into `g <name>` face groups according to `grouping`,
/// sharing welded 1-based `v` indices across adjacent groups and omitting `mtllib`/`usemtl` lines
/// so downstream CFD/CAE readers treat every `g` block unambiguously as a patch.
pub fn export_obj_grouped(
    state: &ModelState,
    bodies: &[String],
    grouping: &MeshGrouping<'_>,
    quality: impl Into<MeshOptions>,
    mm_per_unit: f64,
) -> Result<(String, Vec<WrittenSolidGroup>, Vec<String>)> {
    let (out, reports, _, notes) = export_obj_grouped_with_edges(state, bodies, grouping, quality, mm_per_unit, false)?;
    Ok((out, reports, notes))
}

/// [`export_obj_grouped`], optionally appending exact non-seam B-rep and group-boundary feature
/// edges as Wavefront OBJ `l <v1> <v2>` line records referencing the shared 1-based `v` table.
/// Returns `(obj_text, solid_groups, feature_edge_count, warnings)`.
pub fn export_obj_grouped_with_edges(
    state: &ModelState,
    bodies: &[String],
    grouping: &MeshGrouping<'_>,
    quality: impl Into<MeshOptions>,
    mm_per_unit: f64,
    feature_edges: bool,
) -> Result<(String, Vec<WrittenSolidGroup>, usize, Vec<String>)> {
    use std::fmt::Write as _;
    let prepared = prepare_grouped_mesh(state, bodies, grouping, quality.into(), mm_per_unit, feature_edges)?;
    let mut out = format!("# SolidCraft OBJ export ({})\n", unit_label(mm_per_unit));
    let mut bases = Vec::with_capacity(prepared.body_positions.len());
    let mut vbase = 1usize;
    for positions in &prepared.body_positions {
        bases.push(vbase);
        for p in positions {
            let _ = writeln!(out, "v {} {} {}", p.x, p.y, p.z);
        }
        vbase += positions.len();
    }
    let mut reports = Vec::with_capacity(prepared.groups.len());
    for g in prepared.groups {
        let _ = writeln!(out, "g {}", g.report.name);
        for (body_idx, tris) in &g.body_triangles {
            let base = bases.get(*body_idx).copied().unwrap_or(1);
            for t in tris {
                let (a, b, c) = (t[0] as usize + base, t[1] as usize + base, t[2] as usize + base);
                let _ = writeln!(out, "f {a} {b} {c}");
            }
        }
        reports.push(g.report);
    }
    let mut edge_count = 0usize;
    if feature_edges && prepared.body_feature_edges.iter().any(|s| !s.is_empty()) {
        let _ = writeln!(out, "# Feature edges");
        for (body_idx, segments) in prepared.body_feature_edges.iter().enumerate() {
            let base = bases.get(body_idx).copied().unwrap_or(1);
            for seg in segments {
                let (a, b) = (seg[0] as usize + base, seg[1] as usize + base);
                let _ = writeln!(out, "l {a} {b}");
                edge_count += 1;
            }
        }
    }
    Ok((out, reports, edge_count, prepared.notes))
}

/// ASCII STL with one `solid <name>` ... `endsolid <name>` block per B-rep face of the given
/// bodies (all when `bodies` is empty), for meshers that make a patch of each solid. Meshed and
/// welded as [`export_with_parts_noted`] does for STL, so the triangles are those of the body
/// export, grouped by the face each came from.
///
/// A block is named by its face's persistent name ([`solidcraft_doc::naming::face_names`]) made
/// safe by [`stl_solid_name`]; with several bodies each name is led by the body's name and `_`.
/// A name already used in the file gets `_2`, `_3`, … after it, so names are unique and stable for
/// a given design. A face without triangles has no block. Returns the bytes and what meshing the
/// bodies reported.
pub fn export_stl_face_solids(state: &ModelState, bodies: &[String], quality: impl Into<MeshOptions>) -> Result<(Vec<u8>, Vec<String>)> {
    let empty = FaceNames::new();
    let (bytes, _, notes) = export_stl_grouped(state, bodies, &MeshGrouping::Face { face_names: &empty }, quality, 1.0)?;
    Ok((bytes, notes))
}

/// A body in an OBJ export: the name it is written with, its mesh and the colour it is shown
/// in.
pub struct ObjBody<'a> {
    /// The body's name, written in the `o` line.
    pub name: &'a str,
    /// The body's mesh.
    pub mesh: &'a Mesh,
    /// The colour of the body, when the design gives it one. The colours of its faces and its
    /// transparency are not carried.
    pub color: Option<[f32; 3]>,
}

/// The files of an OBJ export: the mesh file and the material library that goes with it.
pub struct ObjFiles {
    /// The mesh file.
    pub obj: String,
    /// The material library; empty when no body has a colour.
    pub mtl: String,
    /// [`export_obj`] only: what meshing the bodies reported ([`export_mesh_noted`]), each line
    /// led by its body's name.
    pub warnings: Vec<String>,
}

/// Wavefront OBJ, one object per body, without materials.
pub fn obj(meshes: &[(String, Mesh)]) -> String {
    let bodies: Vec<ObjBody<'_>> = meshes.iter().map(|(name, mesh)| ObjBody { name: name.as_str(), mesh, color: None }).collect();
    obj_files(&bodies, "").obj
}

/// Wavefront OBJ with the colours of the bodies: the mesh file and the material library that
/// goes with it. `mtl_name` is the name the `mtllib` line writes (the library's file name
/// beside the mesh file); an empty name writes no materials at all, as there is no library to
/// name.
///
/// Only the colour of the body travels: the colours of single faces and the transparency of a
/// body are left out, as a face colour needs material groups inside one object. A body without a
/// colour beside ones that have one is written in the default grey: OBJ keeps the last material
/// until another is named, so without its own it would show in the colour of the body before it.
///
/// Positions and normals are each written once per distinct value, so a face's vertices are
/// shared while the normals keep edges between faces sharp. Names are written as they are (OBJ
/// takes the rest of the line); the material of a body takes its name with the characters a
/// material name cannot hold replaced by an underscore.
pub fn obj_files(bodies: &[ObjBody<'_>], mtl_name: &str) -> ObjFiles {
    obj_files_checked(bodies, &[], mtl_name)
}

/// The material of the bodies without a colour. No body's own has this name: [`safe_name`] writes
/// no hyphen.
const OBJ_NO_COLOR: &str = "no-colour";

/// [`obj_files`], using each body's optional topology check when known from its B-rep.
fn obj_files_checked(bodies: &[ObjBody<'_>], checks: &[Option<bool>], mtl_name: &str) -> ObjFiles {
    obj_files_checked_in(bodies, checks, mtl_name, 1.0)
}

/// [`obj_files_checked`] scaled into `mm_per_unit` millimetres per output length unit.
pub(crate) fn obj_files_checked_in(bodies: &[ObjBody<'_>], checks: &[Option<bool>], mtl_name: &str, mm_per_unit: f64) -> ObjFiles {
    obj_files_checked_in_with_edges(bodies, checks, mtl_name, mm_per_unit, false).0
}

/// [`obj_files_checked_in`], optionally writing exact non-seam sharp B-rep edges as `l <v1> <v2>`
/// line records per body and returning `(files, feature_edge_count)`.
pub(crate) fn obj_files_checked_in_with_edges(
    bodies: &[ObjBody<'_>],
    checks: &[Option<bool>],
    mtl_name: &str,
    mm_per_unit: f64,
    feature_edges: bool,
) -> (ObjFiles, usize) {
    let materials = material_names(bodies);
    let mut obj = format!("# SolidCraft OBJ export ({})\n", unit_label(mm_per_unit));
    let mut mtl = String::new();
    let colored = materials.iter().any(|m| m.is_some());
    if colored {
        obj += &format!("mtllib {mtl_name}\n");
        mtl = String::from("# SolidCraft material library\n");
        if materials.iter().any(|m| m.is_none()) {
            mtl += &format!("newmtl {OBJ_NO_COLOR}\nKd {}\n", kd(GLB_DEFAULT_COLOR.map(|c| f32::from(c) / 255.0)));
        }
    }
    let mut warnings = Vec::new();
    let (mut vbase, mut nbase) = (1usize, 1usize);
    let mut total_edges = 0usize;
    for (i, b) in bodies.iter().enumerate() {
        let name: String = b.name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        obj += &format!("o {name}\n");
        if let (Some(material), Some(color)) = (materials.get(i).and_then(|m| m.as_deref()), b.color) {
            obj += &format!("usemtl {material}\n");
            mtl += &format!("newmtl {material}\nKd {}\n", kd(color));
        } else if colored {
            obj += &format!("usemtl {OBJ_NO_COLOR}\n");
        }
        let (text, vb, nb, edge_count, note) = mesh_text(b.name, b.mesh, checks.get(i).copied(), vbase, nbase, mm_per_unit, feature_edges);
        if let Some(note) = note {
            warnings.push(format!("{}: {note}", b.name));
        }
        obj += &text;
        vbase = vb;
        nbase = nb;
        total_edges += edge_count;
    }
    (ObjFiles { obj, mtl, warnings }, total_edges)
}

fn weld_obj_mesh(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    source: &[u32],
    lines: &[Vec<Vec3>],
    eps: f64,
) -> (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>, Vec<Vec<u32>>, f64) {
    let original = threemf::weld_tagged_lines(positions, triangles, source, eps, lines);
    if triangles.is_empty() {
        return (original.0, original.1, original.2, original.3, eps);
    }
    let (once, over, flipped, _) = mesh_topology_counts(&original.0, &original.1, false, true);
    if !original.1.is_empty() && once == 0 && over == 0 && flipped == 0 {
        return (original.0, original.1, original.2, original.3, eps);
    }
    let mut best_manifold = None;
    let mut best_nonempty = None;
    for factor in [0.1, 0.01, 0.001, 0.0001, 1e-6, 0.0] {
        let distance = eps * factor;
        let candidate = threemf::weld_tagged_lines(positions, triangles, source, distance, lines);
        if candidate.1.is_empty() {
            continue;
        }
        let (c_once, c_over, c_flipped, _) = mesh_topology_counts(&candidate.0, &candidate.1, false, true);
        if c_once == 0 && c_over == 0 && c_flipped == 0 {
            return (candidate.0, candidate.1, candidate.2, candidate.3, distance);
        }
        if (original.1.is_empty() || over > 0 || flipped > 0) && best_manifold.is_none() && c_over == 0 && c_flipped == 0 {
            best_manifold = Some((candidate.0, candidate.1, candidate.2, candidate.3, distance));
        } else if original.1.is_empty() && best_nonempty.is_none() {
            best_nonempty = Some((candidate.0, candidate.1, candidate.2, candidate.3, distance));
        }
    }
    best_manifold.or(best_nonempty).unwrap_or((original.0, original.1, original.2, original.3, eps))
}

/// The mesh of a body, welded as STL and 3MF are ([`weld`]: vertices closer than
/// [`weld_distance`] merged, and sides split where another face's vertex lies on them), so
/// neighbouring faces share their edge points and the file opens again as a closed solid
/// (#9074). Each corner keeps the normal it had ([`corner_normals`]), so edges between faces
/// stay sharp. Vertices and normals are each written once per distinct value. Returns the text,
/// the bases the next body carries on from, the count of feature-edge `l` segments written, and
/// any topology defect warning.
fn mesh_text(
    body_name: &str,
    mesh: &Mesh,
    check: Option<Option<bool>>,
    vbase: usize,
    nbase: usize,
    mm_per_unit: f64,
    feature_edges: bool,
) -> (String, usize, usize, usize, Option<String>) {
    use std::collections::HashMap;
    use std::fmt::Write as _;
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for p in &mesh.positions {
        bounds.add(*p);
    }
    let eps = weld_distance(bounds.diagonal());
    // Each welded triangle is tagged with the triangle it came from, for its normals.
    let raw_triangles = &mesh.triangles;
    let source: Vec<u32> = (0..raw_triangles.len()).map(|k| u32::try_from(k).unwrap_or(u32::MAX)).collect();
    let tracked_lines: &[Vec<Vec3>] = if feature_edges && !mesh.display_only_edges { &mesh.edges } else { &[] };
    let (positions, triangles, from, paths, used_eps, note) = match check {
        Some(req) => weld_closed_lines(&mesh.positions, raw_triangles, &source, tracked_lines, eps, req, false),
        None => {
            let (positions, triangles, from, paths, used_eps) = weld_obj_mesh(&mesh.positions, raw_triangles, &source, tracked_lines, eps);
            (positions, triangles, from, paths, used_eps, None)
        }
    };
    record_mesh_topology(body_topology_report(body_name, &positions, &triangles, false, check.is_some()));
    let mut s = String::new();
    for p in &positions {
        let sp = cad_geom::export_mesh::scale_point(*p, mm_per_unit);
        let _ = writeln!(s, "v {} {} {}", sp.x, sp.y, sp.z);
    }
    // `+ 0.0` turns -0 into 0, so both merge.
    let key = |n: Vec3| [n.x + 0.0, n.y + 0.0, n.z + 0.0].map(f64::to_bits);
    let mut nmap: HashMap<[u64; 3], usize> = HashMap::new();
    let mut faces = String::new();
    for (t, k) in triangles.iter().zip(&from) {
        let (a, b, c) = (t[0] as usize + vbase, t[1] as usize + vbase, t[2] as usize + vbase);
        let at = t.map(|i| positions.get(i as usize).copied());
        let normals = match (raw_triangles.get(*k as usize), at) {
            (Some(o), [Some(pa), Some(pb), Some(pc)]) => corner_normals(mesh, *o, [pa, pb, pc], used_eps),
            _ => None,
        };
        let Some(normals) = normals else {
            let _ = writeln!(faces, "f {a} {b} {c}");
            continue;
        };
        let [na, nb, nc] = normals.map(|n| {
            let next = nmap.len();
            nbase
                + *nmap.entry(key(n)).or_insert_with(|| {
                    let _ = writeln!(s, "vn {} {} {}", n.x, n.y, n.z);
                    next
                })
        });
        let _ = writeln!(faces, "f {a}//{na} {b}//{nb} {c}//{nc}");
    }
    s += &faces;
    let mut edge_count = 0usize;
    if feature_edges {
        let segments = collect_feature_edge_segments(
            mesh.display_only_edges,
            &mesh.seams,
            &mesh.smooth_edges,
            &mesh.sharp_edges,
            &mesh.edge_faces,
            &paths,
            EdgeGroupMap::WholeBody,
        );
        for seg in segments {
            let (a, b) = (seg[0] as usize + vbase, seg[1] as usize + vbase);
            let _ = writeln!(s, "l {a} {b}");
            edge_count += 1;
        }
    }
    (s, vbase + positions.len(), nbase + nmap.len(), edge_count, note)
}

/// The normals at the corners `at` of a welded piece of triangle `t` of `mesh` (the whole
/// triangle, or a piece of it split where another face's vertex lies on a side): a corner
/// within `eps` of one of `t`'s own corners takes that corner's normal; a point a side was split
/// at takes the normal between the side's ends. `None` when the mesh has no normals there.
fn corner_normals(mesh: &Mesh, t: [u32; 3], at: [Vec3; 3], eps: f64) -> Option<[Vec3; 3]> {
    let p = t.map(|i| mesh.positions.get(i as usize).copied());
    let n = t.map(|i| mesh.normals.get(i as usize).copied());
    let ([Some(p0), Some(p1), Some(p2)], [Some(n0), Some(n1), Some(n2)]) = (p, n) else { return None };
    let (p, n) = ([p0, p1, p2], [n0, n1, n2]);
    Some(at.map(|q| p.iter().zip(n).find(|(c, _)| c.dist(q) <= eps).map_or_else(|| normal_at(p, n, q), |(_, n)| n)))
}

/// The normal at `q` on the triangle with corners `p` and corner normals `n`: the corners'
/// normals weighted by where `q` lies (barycentric), of unit length. The first corner's when
/// the triangle has no area.
fn normal_at(p: [Vec3; 3], n: [Vec3; 3], q: Vec3) -> Vec3 {
    let [p0, p1, p2] = p;
    let [n0, n1, n2] = n;
    let (e1, e2, d) = (p1 - p0, p2 - p0, q - p0);
    let (d11, d12, d22, d1, d2) = (e1.dot(e1), e1.dot(e2), e2.dot(e2), d.dot(e1), d.dot(e2));
    let den = d11 * d22 - d12 * d12;
    if !(den.abs() > 0.0) {
        return n0;
    }
    let (v, w) = ((d22 * d1 - d12 * d2) / den, (d11 * d2 - d12 * d1) / den);
    (n0 * (1.0 - v - w) + n1 * v + n2 * w).normalized().unwrap_or(n0)
}

/// The material of each body: its name, safe to write in a material library and unique among
/// the bodies. A body without a colour has no material.
fn material_names(bodies: &[ObjBody<'_>]) -> Vec<Option<String>> {
    let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out: Vec<Option<String>> = Vec::with_capacity(bodies.len());
    for b in bodies {
        if b.color.is_none() {
            out.push(None);
            continue;
        }
        let base = safe_name(b.name);
        let base = if base.is_empty() { String::from("body") } else { base };
        let mut name = base.clone();
        let mut n = 2;
        while !taken.insert(name.clone()) {
            name = format!("{base}_{n}");
            n += 1;
        }
        out.push(Some(name));
    }
    out
}

/// A name a material library can hold: the body's name with every character that is not a
/// letter, a digit or an underscore replaced by one, and the name cut short when it is longer
/// than a material name needs to be.
fn safe_name(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).take(64).collect()
}

/// The diffuse colour of a material: three fractions between 0 and 1, as the OBJ convention
/// writes them.
fn kd(color: [f32; 3]) -> String {
    let [r, g, b] = color.map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 });
    format!("{r:.3} {g:.3} {b:.3}")
}

/// The bodies of a model an export takes (all when `bodies` is empty).
fn selected<'a>(state: &'a ModelState, bodies: &[String]) -> Result<Vec<&'a solidcraft_doc::ModelBody>> {
    let sel: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().filter(|b| bodies.is_empty() || bodies.contains(&b.name)).collect();
    if sel.is_empty() {
        return Err(IoError::Empty);
    }
    Ok(sel)
}

/// [`selected`] with `curves` to write beside the bodies: a design with curves and no body exports
/// too (#40200).
fn selected_beside<'a>(state: &'a ModelState, bodies: &[String], curves: &[CurveSet]) -> Result<Vec<&'a solidcraft_doc::ModelBody>> {
    match selected(state, bodies) {
        Err(IoError::Empty) if !curves.is_empty() => Ok(Vec::new()),
        found => found,
    }
}

/// How many mesh bodies a refusal of an all-mesh STEP or IGES export names before it counts the
/// rest (#25828): a design of a few hundred meshes named them all, thousands of characters, a
/// message too tall for the view's toast to show at all.
const NAMED_MESHES: usize = 3;

/// The bodies of `sel` that STEP or IGES (`format`) can write, with a note for each mesh body
/// left out (#24825): a mesh has no exact surfaces for those formats, so one mesh body no longer
/// stops the solids beside it, hidden or shown, from being written. Each note is led by the
/// body's name, as the mesh exports' skip notes are. When every body is a mesh there is nothing
/// to write: the error names them, the first [`NAMED_MESHES`] and a count of the rest, and says
/// how to make them solids. With curves to write beside the bodies (`curves`) there is something
/// to write then too, so the meshes are only noted.
fn exact_bodies<'a>(sel: &[&'a solidcraft_doc::ModelBody], format: &str, curves: bool) -> Result<(Vec<&'a solidcraft_doc::ModelBody>, Vec<String>)> {
    let named: Vec<(&solidcraft_doc::ModelBody, &str)> = sel.iter().map(|b| (*b, b.name.as_str())).collect();
    exact_bodies_named(&named, format, curves)
}

/// [`exact_bodies`] of bodies each named as the export names it: a body chosen where a component
/// is placed is named by its world name, once for each placement (#31156).
fn exact_bodies_named<'a>(
    sel: &[(&'a solidcraft_doc::ModelBody, &str)],
    format: &str,
    curves: bool,
) -> Result<(Vec<&'a solidcraft_doc::ModelBody>, Vec<String>)> {
    let (meshes, exact): (Vec<(&solidcraft_doc::ModelBody, &str)>, Vec<(&solidcraft_doc::ModelBody, &str)>) =
        sel.iter().copied().partition(|(b, _)| b.body.is_mesh());
    let exact: Vec<&solidcraft_doc::ModelBody> = exact.into_iter().map(|(b, _)| b).collect();
    if exact.is_empty() && !meshes.is_empty() && !curves {
        let n = meshes.len();
        let mut names: Vec<String> = meshes.iter().take(NAMED_MESHES).map(|(_, name)| format!("`{name}`")).collect();
        let what = if n == 1 {
            format!("{} is a mesh: convert it to a solid with Convert Mesh first, or export it as STL, OBJ or 3MF", names.concat())
        } else {
            let named = if n > NAMED_MESHES {
                format!("the {n} bodies to export are all meshes ({} and {} more)", names.join(", "), n - NAMED_MESHES)
            } else {
                let last = names.pop().unwrap_or_default();
                format!("{} and {last} are each a mesh", names.join(", "))
            };
            format!("{named}: convert them to solids with Convert Mesh first, or export them as STL, OBJ or 3MF")
        };
        return Err(IoError::Invalid(format!("{format} export writes solids and surfaces, and {what}")));
    }
    let notes = meshes
        .iter()
        .map(|(_, name)| format!("{name}: skipped: a mesh body is not written to {format}; convert it with Convert Mesh to include it"))
        .collect();
    Ok((exact, notes))
}

/// What a STEP file says of itself, with the same model in each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StepForm {
    /// The AP242 edition the file declares.
    pub edition: Ap242Edition,
    /// The unit the file states its lengths in.
    pub length_unit: LengthUnit,
}

/// An edge shorter than this (mm) gets a warning in a STEP export ([`tiny_edges_note`]).
/// Bodies whose edges went down to 0.0002 mm came out of OpenCascade's mesher with open edges
/// where the same bodies' 3MF was closed (#37033). A thousandth of a millimetre leaves a margin
/// over those, and is finer than printing or machining makes a detail on purpose.
const TINY_EDGE: f64 = 1e-3;

/// A warning, led by the body's `name`, when `body` has edges shorter than [`TINY_EDGE`]: how
/// many, the shortest, and what may go wrong with them. They are written as they are, exact, but
/// a program that meshes the STEP file itself (a slicer) may leave gaps beside them. `None` for
/// a body without any. An edge whose length cannot be measured is not counted.
fn tiny_edges_note(name: &str, body: &solidcraft_kernel::Body) -> Option<String> {
    // The straight line between an edge's ends is never longer than the edge, so only an edge
    // whose ends are this close needs its curve measured.
    let ends = body.edge_ends(TINY_EDGE).ok()?;
    let near = ends.iter().enumerate().filter(|(_, [a, b])| a.dist(*b) < TINY_EDGE);
    let lengths = near.filter_map(|(index, _)| {
        let edge = body.edge_exact(index)?;
        solidcraft_kernel::curves::arc_length(edge.parameters(), Some(edge.interval)).ok()
    });
    let tiny: Vec<f64> = lengths.filter(|length| *length < TINY_EDGE).collect();
    let shortest = tiny.iter().copied().reduce(f64::min)?;
    let count = match tiny.len() {
        1 => "1 edge is".to_string(),
        n => format!("{n} edges are"),
    };
    Some(format!(
        "{name}: {count} shorter than {TINY_EDGE} mm (the shortest is {shortest:.2e} mm): a slicer or another program that meshes the STEP file may leave gaps there; for 3D printing, export the body as 3MF"
    ))
}

/// [`tiny_edges_note`] of each body the products below `start` hold, `start`'s own included, in
/// product order: the bodies the writer puts in the file. A component no occurrence places is a
/// product nothing leads to, and gets none. A body in more than one product (a component with
/// posed arrangements) gets one.
fn tiny_edges_in_products(products: &[solidcraft_kernel::ExportProduct], start: usize) -> Vec<String> {
    let mut reached = std::collections::BTreeSet::new();
    let mut next = vec![start];
    while let Some(at) = next.pop() {
        if let Some(product) = products.get(at)
            && reached.insert(at)
        {
            next.extend(product.children.iter().map(|(child, _, _)| *child));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let bodies = reached.iter().filter_map(|at| products.get(*at)).flat_map(|p| &p.bodies);
    bodies.filter(|b| seen.insert(std::ptr::from_ref(b.body))).filter_map(|b| tiny_edges_note(&b.name, b.body)).collect()
}

/// Write each selected body (all when `bodies` is empty) as its own STEP product under one
/// assembly. Unlike [`step_assembly`], this takes placed bodies, so the occurrences need no
/// further transform. Mesh bodies are skipped with a note as for a flat STEP export.
/// A body that `folders` names is in a product for each of its folders.
pub fn export_step_products(
    state: &ModelState,
    bodies: &[String],
    name: &str,
    meta: &Metadata,
    folders: &Folders,
    form: StepForm,
) -> Result<(Vec<u8>, Vec<String>)> {
    export_step_products_with_curves(state, bodies, &[], name, meta, folders, form)
}

/// [`export_step_products`] with the curves of sketches, placed as the bodies are, in the top
/// product.
pub fn export_step_products_with_curves(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    name: &str,
    meta: &Metadata,
    folders: &Folders,
    form: StepForm,
) -> Result<(Vec<u8>, Vec<String>)> {
    step_in_folders(state, (bodies, curves), name, meta, folders, form, true)
}

/// The folders of placed bodies, by body name: the names from the top level down.
pub type Folders = std::collections::BTreeMap<String, Vec<String>>;

/// Write the selected bodies (all when `bodies` is empty) as the bodies of one STEP product, those
/// that `folders` names in a product for each of their folders. Otherwise as [`export_step_products`].
pub fn export_step_in_folders(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    name: &str,
    meta: &Metadata,
    folders: &Folders,
    form: StepForm,
) -> Result<(Vec<u8>, Vec<String>)> {
    step_in_folders(state, (bodies, curves), name, meta, folders, form, false)
}

fn step_in_folders(
    state: &ModelState,
    (bodies, curves): (&[String], &[CurveSet]),
    name: &str,
    meta: &Metadata,
    folders: &Folders,
    form: StepForm,
    product_each: bool,
) -> Result<(Vec<u8>, Vec<String>)> {
    use solidcraft_kernel::{ExportBody, ExportProduct};
    let (bodies, mut notes) = exact_bodies(&selected_beside(state, bodies, curves)?, "STEP", !curves.is_empty())?;
    let exchange: Vec<std::borrow::Cow<'_, solidcraft_kernel::Body>> =
        bodies.iter().map(|b| b.exchange_body()).collect::<std::result::Result<_, _>>()?;
    notes.extend(bodies.iter().zip(&exchange).filter_map(|(b, body)| tiny_edges_note(&b.name, body)));
    let unnumbered =
        |name: String| ExportProduct { part_number: String::new(), revision: String::new(), name, bodies: Vec::new(), children: Vec::new() };
    let mut products = vec![ExportProduct {
        part_number: meta.part_number().unwrap_or_default().into(),
        revision: meta.revision().unwrap_or_default().into(),
        ..unnumbered(name.to_string())
    }];
    let mut made = std::collections::HashMap::new();
    for (b, body) in bodies.iter().zip(&exchange) {
        let mut at = in_folders(&mut products, &mut made, 0, folders.get(&b.name).cloned().unwrap_or_default());
        if product_each {
            let own = products.len();
            products.push(unnumbered(b.name.clone()));
            if let Some(p) = products.get_mut(at) {
                p.children.push((own, solidcraft_doc::IDENTITY, b.name.clone()));
            }
            at = own;
        }
        if let Some(p) = products.get_mut(at) {
            p.bodies.push(ExportBody { name: b.name.clone(), body: body.as_ref(), color: b.body.color() });
        }
    }
    let header = solidcraft_kernel::StepHeader { edition: form.edition, length_unit: form.length_unit, ..step_header(format!("{name}.step"), meta) };
    Ok((solidcraft_kernel::step_export_products_with_curves(&products, &[curves.to_vec()], 0, &header)?.into_bytes(), notes))
}

/// Names for face-annotated STEP or grouped mesh export, by placed body name and persistent face reference.
pub type FaceNames = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>;

/// Names for flat STEP export by placed body name and persistent face reference.
pub type StepFaceNames = FaceNames;

/// Resolve face references on the exported bodies before writing anything. With `persistent`,
/// every face that `names` leaves out is named by its persistent name
/// ([`solidcraft_doc::naming::face_names`], what `model.faces` lists); `names` wins where it
/// names a face. With neither, the faces are unnamed. The file is written as `form` says.
pub fn export_named_step(
    state: &ModelState,
    bodies: &[String],
    names: &StepFaceNames,
    persistent: bool,
    name: &str,
    meta: &Metadata,
    form: StepForm,
) -> Result<(Vec<u8>, Vec<String>)> {
    export_named_step_with_curves(state, bodies, &[], names, persistent, name, meta, form)
}

/// [`export_named_step`] with the curves of sketches beside the bodies, placed as they are.
#[allow(clippy::too_many_arguments)]
pub fn export_named_step_with_curves(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    names: &StepFaceNames,
    persistent: bool,
    name: &str,
    meta: &Metadata,
    form: StepForm,
) -> Result<(Vec<u8>, Vec<String>)> {
    let names = (persistent || !names.is_empty()).then_some((names, persistent));
    let bodies = selected_beside(state, bodies, curves)?;
    export_step_bodies(&bodies, curves, name, meta, form, names, None).map(|(bytes, notes, _)| (bytes, notes))
}

/// A flat STEP export of the given bodies (all when `bodies` is empty) with the model annotations'
/// datums, geometric tolerances and dimensions, and the sketch dimensions `sketches`
/// ([`solidcraft_doc::Document::sketch_pmi`]), as AP242 semantic PMI (RFC 0025 S3), and face names when
/// `names` has any or `persistent` asks for them (as [`export_named_step`]), and `curves` beside
/// the bodies. What could not be written is listed in the report, never dropped silently.
#[allow(clippy::too_many_arguments)]
pub fn export_step_with_pmi(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    names: Option<&StepFaceNames>,
    persistent: bool,
    name: &str,
    meta: &Metadata,
    form: StepForm,
    annotations: &solidcraft_doc::annotations::Annotations,
    sketches: &[solidcraft_doc::sketch_pmi::SketchPmi],
    units: &str,
) -> Result<(Vec<u8>, Vec<String>, PmiReport)> {
    let none = StepFaceNames::new();
    let names = match names.filter(|n| !n.is_empty()) {
        Some(names) => Some((names, persistent)),
        None => persistent.then_some((&none, true)),
    };
    let bodies = selected_beside(state, bodies, curves)?;
    let (bytes, notes, report) = export_step_bodies(&bodies, curves, name, meta, form, names, Some((annotations, sketches, units)))?;
    Ok((bytes, notes, report.unwrap_or_default()))
}

/// What [`export_step_with_pmi`] says it left out, without writing the file: the same notes and
/// report, and the same refusal of a name in `names`. The kernel's writer does not run.
pub fn step_pmi_report(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    names: &StepFaceNames,
    annotations: &solidcraft_doc::annotations::Annotations,
    sketches: &[solidcraft_doc::sketch_pmi::SketchPmi],
    units: &str,
) -> Result<(Vec<String>, PmiReport)> {
    let (bodies, notes) = exact_bodies(&selected_beside(state, bodies, curves)?, "STEP", !curves.is_empty())?;
    named_faces(&bodies, names)?;
    Ok((notes, step_pmi::step_pmi(annotations, sketches, units, &bodies).1))
}

/// The faces of `bodies` that `names` names, by body and face index, each with its name. A body
/// outside the export, a face it does not have and a name that is empty or ambiguous are refused.
fn named_faces<'a>(bodies: &[&solidcraft_doc::ModelBody], names: &'a StepFaceNames) -> Result<std::collections::BTreeMap<(usize, usize), &'a str>> {
    let mut resolved = std::collections::BTreeMap::new();
    let by_body: std::collections::BTreeMap<_, _> = bodies.iter().enumerate().map(|(i, b)| (b.name.as_str(), i)).collect();
    for (body, wanted) in names {
        let index = *by_body.get(body.as_str()).ok_or_else(|| IoError::Invalid(format!("STEP face names: body {body} is outside the export")))?;
        let placed = bodies.get(index).ok_or(IoError::Empty)?;
        let refs = solidcraft_doc::naming::face_names(placed);
        let mut seen = std::collections::BTreeSet::new();
        for (face, reference) in refs.iter().enumerate() {
            if let Some(label) = wanted.get(reference) {
                if label.trim().is_empty() || label.chars().any(char::is_control) || reference.is_empty() || !seen.insert(reference) {
                    return Err(IoError::Invalid(format!("STEP face names: invalid name or ambiguous reference on {body}, face {reference}")));
                }
                resolved.insert((index, face), label.as_str());
            }
        }
        if let Some(missing) = wanted.keys().find(|key| !seen.contains(key)) {
            return Err(IoError::Invalid(format!("STEP face names: body {body} has no face {missing}")));
        }
    }
    Ok(resolved)
}

fn export_step_bodies(
    selected: &[&solidcraft_doc::ModelBody],
    curves: &[CurveSet],
    name: &str,
    meta: &Metadata,
    form: StepForm,
    names: Option<(&StepFaceNames, bool)>,
    pmi: Option<(&solidcraft_doc::annotations::Annotations, &[solidcraft_doc::sketch_pmi::SketchPmi], &str)>,
) -> Result<(Vec<u8>, Vec<String>, Option<PmiReport>)> {
    let (bodies, mut notes) = exact_bodies(selected, "STEP", !curves.is_empty())?;
    let header = solidcraft_kernel::StepHeader { edition: form.edition, length_unit: form.length_unit, ..step_header(format!("{name}.step"), meta) };
    let exchange: Vec<std::borrow::Cow<'_, solidcraft_kernel::Body>> =
        bodies.iter().map(|b| b.exchange_body()).collect::<std::result::Result<_, _>>()?;
    notes.extend(bodies.iter().zip(&exchange).filter_map(|(b, body)| tiny_edges_note(&b.name, body)));
    let exported: Vec<_> = bodies
        .iter()
        .zip(&exchange)
        .map(|(b, body)| solidcraft_kernel::ExportBody { name: b.name.clone(), body: body.as_ref(), color: b.body.color() })
        .collect();
    if names.is_none() && pmi.is_none() && curves.is_empty() {
        return Ok((solidcraft_kernel::step_export_bodies(&exported, &header)?.into_bytes(), notes, None));
    }
    let persistent = names.is_some_and(|(_, persistent)| persistent);
    let resolved = names.map(|(names, _)| named_faces(&bodies, names)).transpose()?.unwrap_or_default();
    let (pmi, report) = match pmi {
        Some((annotations, sketches, units)) => {
            let (pmi, report) = step_pmi::step_pmi(annotations, sketches, units, &bodies);
            (pmi, Some(report))
        }
        None => (solidcraft_kernel::StepPmi::default(), None),
    };
    let refs: Vec<_> = if persistent { bodies.iter().map(|b| solidcraft_doc::naming::face_names(b)).collect() } else { Vec::new() };
    let out = solidcraft_kernel::step_export_bodies_with_curves(
        &exported,
        curves,
        &header,
        |body, face| match resolved.get(&(body, face)) {
            Some(label) => (*label).to_owned(),
            None => refs.get(body).and_then(|names| names.get(face)).cloned().unwrap_or_default(),
        },
        &pmi,
    )?;
    for ((body, face), label) in resolved {
        if out.face_ids.get(body).and_then(|ids| ids.get(face)).copied().unwrap_or(0) == 0 {
            return Err(IoError::Invalid(format!("STEP face names: the face named {label} belongs to no exported shell")));
        }
    }
    Ok((out.text.into_bytes(), notes, report))
}

/// The OBJ export of the given bodies of a model (all when `bodies` is empty): the mesh file
/// and the material library beside it, with the colour of each body. `mtl_name` is the name
/// the `mtllib` line writes (the library's file name beside the mesh file).
pub fn export_obj(state: &ModelState, bodies: &[String], mtl_name: &str, quality: impl Into<MeshOptions>) -> Result<ObjFiles> {
    export_obj_in(state, bodies, mtl_name, quality, 1.0)
}

/// [`export_obj`] scaled into a target length unit (`mm_per_unit` millimetres per unit).
pub fn export_obj_in(state: &ModelState, bodies: &[String], mtl_name: &str, quality: impl Into<MeshOptions>, mm_per_unit: f64) -> Result<ObjFiles> {
    Ok(export_obj_in_with_edges(state, bodies, mtl_name, quality, mm_per_unit, false)?.0)
}

/// [`export_obj_in`], optionally writing exact non-seam sharp B-rep edges as `l <v1> <v2>` line
/// records and returning `(files, feature_edge_count)`.
pub fn export_obj_in_with_edges(
    state: &ModelState,
    bodies: &[String],
    mtl_name: &str,
    quality: impl Into<MeshOptions>,
    mm_per_unit: f64,
    feature_edges: bool,
) -> Result<(ObjFiles, usize)> {
    obj_export(&selected(state, bodies)?, mtl_name, quality.into(), mm_per_unit, feature_edges)
}

/// The OBJ export of the given bodies: the mesh file and the material library beside it.
fn obj_export(
    sel: &[&solidcraft_doc::ModelBody],
    mtl_name: &str,
    quality: MeshOptions,
    mm_per_unit: f64,
    feature_edges: bool,
) -> Result<(ObjFiles, usize)> {
    let (items, mut warnings) = per_placed_body(sel, MeshFailures::KeepSuccessfulBodies, |b, body| {
        let (mut m, notes) = body_mesh(b, body, quality)?;
        if feature_edges {
            flag_export_feature_edges(&b.body, &mut m);
        }
        Ok((m, notes))
    })?;
    let bodies: Vec<ObjBody<'_>> = items.iter().map(|(b, mesh)| ObjBody { name: b.name.as_str(), mesh, color: b.body.color() }).collect();
    let checks: Vec<Option<bool>> = items.iter().map(|(b, _)| topology_check(&b.body)).collect();
    let (mut files, edge_count) = obj_files_checked_in_with_edges(&bodies, &checks, mtl_name, mm_per_unit, feature_edges);
    finish_mesh_topology()?;
    warnings.append(&mut files.warnings);
    warnings.extend(obj_look_note(items.iter().map(|(b, _)| *b)));
    files.warnings = warnings;
    Ok((files, edge_count))
}

/// What an OBJ export says of looks its material library leaves out: it holds one colour for a
/// body, so a see-through setting and faces of another colour are lost. One note names the first
/// three bodies.
fn obj_look_note<'a>(bodies: impl Iterator<Item = &'a solidcraft_doc::ModelBody>) -> Option<String> {
    let loses = |b: &&solidcraft_doc::ModelBody| {
        b.body.paint().is_some_and(|p| {
            // The body's own opacity shows only where a face has no paint of its own. A face may
            // be named more than once, so each is counted once.
            let painted: std::collections::HashSet<usize> = p.faces.iter().map(|f| f.face).collect();
            (p.opacity < 1.0 && painted.len() < b.body.face_count())
                || p.faces.iter().any(|f| f.opacity < 1.0 || b.body.color().map(kd) != Some(kd(f.color)))
        })
    };
    let names: Vec<String> = bodies.filter(loses).map(|b| format!("`{}`", b.name.replace(": skipped: ", ": skipped:\u{a0}"))).collect();
    let (first, rest) = names.split_at(names.len().min(3));
    if first.is_empty() {
        return None;
    }
    let what = if names.len() == 1 { "1 body".to_string() } else { format!("{} bodies", names.len()) };
    let more = if rest.is_empty() { String::new() } else { format!(" and {} more", rest.len()) };
    Some(format!(
        "OBJ keeps one colour for each body and no transparency, so see-through settings and face colours are left out for {what}: {}{more}",
        first.join(", ")
    ))
}

/// A body's export mesh as [`shared_placements`] gives it: its part's mesh placed
/// ([`PartMesh::placed`]) for a placement of a part, else its own ([`export_mesh_sized`]), its
/// chord from `size`, with its notes, each led by the body's name. A mesh it cannot make is an
/// error led by the body's name too, so an export of several bodies says whose face it is.
fn body_mesh(b: &solidcraft_doc::ModelBody, (body, size, part): &Placed, quality: MeshOptions) -> Result<(Mesh, Vec<String>)> {
    #[cfg(test)]
    if test_unmeshable::is(&b.name) {
        return Err(IoError::Invalid(format!("{}: tessellation: face 7 (cylinder): boundary crosses itself", b.name)));
    }
    let named = |e: IoError| match e {
        IoError::Kernel(k) => IoError::Invalid(format!("{}: {k}", b.name)),
        other => other,
    };
    let placed = match part {
        Some((part, rel)) => part.placed(&quality.quality.spec(*size), quality.faces(), rel.as_ref()).map_err(named)?,
        None => None,
    };
    let (mesh, notes) = match placed {
        Some(placed) => placed,
        None => export_mesh_sized(body, *size, quality).map_err(named)?,
    };
    Ok((mesh, notes.into_iter().map(|n| format!("{}: {n}", b.name)).collect()))
}

/// A body of an export as it is meshed ([`shared_placements`]): the body, the size its chord is
/// taken from, and for a placement of a part or pattern copy, the part's meshes and the transform
/// relative to the group's first body (`None` returns the leader's mesh unmoved).
type Placed = (solidcraft_kernel::Body, f64, Option<(std::sync::Arc<PartMesh>, Option<solidcraft_doc::Mat>)>);

/// A part's export meshes (its first placement's body), made once for all its placements, by
/// spec: asked again, the same mesh without meshing again. The lock is held while meshing, so
/// placements asking for the mesh wait for that one mesh rather than make it too.
struct PartMesh {
    original: solidcraft_kernel::Body,
    made: std::sync::Mutex<Vec<((u64, Option<u64>, u64, solidcraft_kernel::FaceModes), std::sync::Arc<(Mesh, solidcraft_kernel::PlanStats)>)>>,
}

/// Meshes a [`PartMesh`] keeps at most (the oldest goes first).
const PART_MESHES: usize = 4;

impl PartMesh {
    fn new(original: solidcraft_kernel::Body) -> Self {
        PartMesh { original, made: std::sync::Mutex::new(Vec::new()) }
    }

    /// The part's mesh to `spec`, its faces as `faces` says
    /// ([`solidcraft_kernel::Body::export_mesh_with`]), made now or kept.
    fn mesh(
        &self,
        spec: &solidcraft_kernel::MeshSpec,
        faces: impl Into<solidcraft_kernel::FaceModes>,
    ) -> Result<std::sync::Arc<(Mesh, solidcraft_kernel::PlanStats)>> {
        let faces = faces.into();
        let make = || {
            #[cfg(test)]
            export_mesh_counter::hit();
            self.original.export_mesh_with(spec, faces).map(std::sync::Arc::new)
        };
        let Ok(mut made) = self.made.lock() else { return Ok(make()?) };
        let key = (spec.chord.to_bits(), spec.size.map(f64::to_bits), spec.min_angle.to_bits(), faces);
        if let Some((_, m)) = made.iter().find(|(k, _)| *k == key) {
            return Ok(m.clone());
        }
        let m = make()?;
        if made.len() >= PART_MESHES {
            made.remove(0);
        }
        made.push((key, m.clone()));
        Ok(m)
    }

    /// The part's mesh to `spec`, moved by `rel` ([`solidcraft_kernel::placed_mesh`]) when `Some`,
    /// or cloned verbatim when `None` (the unmoved leader of a body-pattern group); `None` when
    /// `rel` is no rotation and translation.
    fn placed(
        &self,
        spec: &solidcraft_kernel::MeshSpec,
        faces: impl Into<solidcraft_kernel::FaceModes>,
        rel: Option<&solidcraft_doc::Mat>,
    ) -> Result<Option<(Mesh, Vec<String>)>> {
        let made = self.mesh(spec, faces)?;
        Ok(match rel {
            None => Some((made.0.clone(), mesh_notes(&made.1, spec))),
            Some(rel) => solidcraft_kernel::placed_mesh(&made.0, rel).map(|m| (m, mesh_notes(&made.1, spec))),
        })
    }
}

/// The bodies of an export as they are meshed, each with the size its chord is taken from. Each
/// placement of a component's body (a world state's computed placement) shows the mesh of the
/// first placement of that body in `sel`, placed ([`PartMesh`], the first placement through it
/// too), and takes that placement's size: every placement of one
/// part asks for one spec, so the part is meshed once and its copies are those triangles, moved.
/// So do the copies a body pattern makes, with the body it copies (#29829); there the first one's
/// own mesh is written as it is.
/// The mesh path is not the same under a move to the bit: a copy's record is the part's moved,
/// rounded (a rational form's weighted points round as they move), and its shaping can take
/// other points for so small a difference; nor is a copy's own size its part's (a rotated box is
/// another box). The share's lock is held while its part is meshed, so the copies wait for that
/// one mesh rather than make it again; other parts are meshed on other threads meanwhile. Any
/// other body is meshed as it is at its own size, and so is a placement that is not its first
/// placement moved ([`placed_vertices_match`]).
fn shared_placements(sel: &[&solidcraft_doc::ModelBody]) -> Vec<Placed> {
    #[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
    enum Group {
        Component(String, u64),
        Pattern(usize),
    }
    type Leader = (std::sync::Arc<PartMesh>, solidcraft_doc::Mat, f64);
    let referenced: std::collections::HashSet<usize> = sel
        .iter()
        .filter(|b| (b.source_name.is_none() || b.source_key() == 0) && !b.sheet && !b.body.is_mesh())
        .filter_map(|b| b.placed_mesh_transform().map(|(id, _)| id))
        .collect();
    let mut leaders: std::collections::BTreeMap<Group, Leader> = std::collections::BTreeMap::new();
    sel.iter()
        .map(|b| {
            let own = (b.body.clone(), b.body.size(), None);
            let (group, mat, first_rel) = if let (Some(name), key) = (b.source_name.as_ref(), b.source_key())
                && key != 0
            {
                (Group::Component(name.clone(), key), *b.source_transform, Some(solidcraft_doc::IDENTITY))
            } else if !b.sheet
                && let Some((id, m)) = b.placed_mesh_transform()
            {
                (Group::Pattern(id), m, None)
            } else if !b.sheet && referenced.contains(&b.definition_solid_id()) {
                (Group::Pattern(b.definition_solid_id()), solidcraft_doc::IDENTITY, None)
            } else {
                return own;
            };
            if b.body.is_mesh() || b.body.topology().vertex_count() == 0 {
                return own;
            }
            match leaders.get(&group) {
                None => {
                    let share = std::sync::Arc::new(PartMesh::new(b.body.clone()));
                    let size = b.body.size();
                    leaders.insert(group, (share.clone(), mat, size));
                    (b.body.clone(), size, Some((share, first_rel)))
                }
                Some((share, first, size)) => {
                    let Some(rel) = solidcraft_doc::mat_inverse(first).map(|inv| solidcraft_doc::mat_mul(&mat, &inv)) else {
                        return own;
                    };
                    if !placed_vertices_match(&share.original, &b.body, &rel) {
                        return own;
                    }
                    (b.body.clone(), *size, Some((share.clone(), Some(rel))))
                }
            }
        })
        .collect()
}

/// `copy` is `original` moved by `m`: matching regions, shells (with face orientations), face
/// loops, edge vertices, parameter domains/intervals, at least one vertex (so the comparison says
/// something), every vertex of `copy` equal to `original`'s moved by `m` within the export's weld
/// distance ([`weld_distance`]), and every face surface and edge curve matching its twin after
/// `m` ([`same_face_surface`], [`same_curve`]): a solid with the same corners and a bowed or
/// reshaped side is not the leader moved. Unverified procedural kinds (`PlacedRevolution`, or
/// `Blend`/`Sweep` without a NURBS net) fail closed, and so does a body whose kernel does not give
/// one of these: it is exported on its own.
fn placed_vertices_match(original: &solidcraft_kernel::Body, copy: &solidcraft_kernel::Body, m: &solidcraft_doc::Mat) -> bool {
    let (a, b) = (original.topology(), copy.topology());
    let (faces, edges, vertices) = (b.face_count(), b.edge_count(), b.vertex_count());
    if vertices == 0 || a.face_count() != faces || a.edge_count() != edges || a.vertex_count() != vertices {
        return false;
    }
    if a.regions() != b.regions() || a.shells() != b.shells() {
        return false;
    }
    let eps = weld_distance(copy.size());
    let near_range = |x: [f64; 2], y: [f64; 2]| (x[0] - y[0]).abs() <= 1e-9 && (x[1] - y[1]).abs() <= 1e-9;
    let (mut ba, mut bb) = (solidcraft_geom::Aabb3::EMPTY, solidcraft_geom::Aabb3::EMPTY);
    for v in 0..vertices {
        let (Some(p), Some(q)) = (original.vertex_point(v), copy.vertex_point(v)) else { return false };
        let p = solidcraft_doc::apply_point(m, p);
        if !(p.dist(q) <= eps) {
            return false;
        }
        ba.add(p);
        bb.add(q);
    }
    ba.min.dist(bb.min) <= eps
        && ba.max.dist(bb.max) <= eps
        && (0..faces).all(|f| {
            a.face_loops(f) == b.face_loops(f)
                && matches!((original.face_domain(f), copy.face_domain(f)), (Some(x), Some(y)) if near_range(x[0], y[0]) && near_range(x[1], y[1]))
                && matches!((original.face_exact(f), copy.face_exact(f)), (Some(x), Some(y)) if same_face_surface(&x, &y, m, eps))
        })
        && (0..edges).all(|e| {
            let (Some(x), Some(y)) = (original.edge_exact(e), copy.edge_exact(e)) else { return false };
            a.edge_vertices(e) == b.edge_vertices(e)
                && near_range(x.interval, y.interval)
                && same_curve(&x.curve, &y.curve, m, eps)
                && match (&x.form, &y.form) {
                    (Some(x), Some(y)) => same_curve(x, y, m, eps),
                    (None, None) => true,
                    _ => false,
                }
        })
}

fn same_moved_point(p: [f64; 3], q: [f64; 3], m: &solidcraft_doc::Mat, eps: f64) -> bool {
    solidcraft_doc::apply_point(m, Vec3::new(p[0], p[1], p[2])).dist(Vec3::new(q[0], q[1], q[2])) <= eps
}

fn same_moved_vector(u: [f64; 3], v: [f64; 3], m: &solidcraft_doc::Mat) -> bool {
    let target = Vec3::new(v[0], v[1], v[2]);
    let len = target.dist(Vec3::ZERO);
    len.is_finite() && solidcraft_doc::apply_vector(m, Vec3::new(u[0], u[1], u[2])).dist(target) <= 1e-6 * len.max(1e-12)
}

fn same_moved_frame(
    a: &solidcraft_kernel::api::record::brep::Frame,
    b: &solidcraft_kernel::api::record::brep::Frame,
    m: &solidcraft_doc::Mat,
    eps: f64,
) -> bool {
    same_moved_point(a.origin, b.origin, m, eps) && same_moved_vector(a.x_axis, b.x_axis, m) && same_moved_vector(a.y_axis, b.y_axis, m)
}

fn same_moved_homogeneous(h: [f64; 4], k: [f64; 4], m: &solidcraft_doc::Mat, eps: f64) -> bool {
    let (wa, wb) = (h[3], k[3]);
    wa.is_finite()
        && wb.is_finite()
        && wa > 0.0
        && wb > 0.0
        && (wa - wb).abs() <= 1e-9 * wa.max(wb)
        && same_moved_point([h[0] / wa, h[1] / wa, h[2] / wa], [k[0] / wb, k[1] / wb, k[2] / wb], m, eps)
}

fn same_knots(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// `f` and `g` carry the same surface geometry after `m`, within `eps`. Procedural `Blend` and
/// `Sweep` faces are checked through their required NURBS nets (and fail closed when absent).
fn same_face_surface(f: &solidcraft_kernel::api::FaceExact, g: &solidcraft_kernel::api::FaceExact, m: &solidcraft_doc::Mat, eps: f64) -> bool {
    use solidcraft_kernel::api::record::brep::Surface as S;
    match (&f.surface, &g.surface) {
        (S::Blend { .. }, S::Blend { .. }) | (S::Sweep { .. }, S::Sweep { .. }) => {
            matches!((&f.form, &g.form), (Some(x), Some(y)) if same_surface(x, y, m, eps))
        }
        _ => {
            same_surface(&f.surface, &g.surface, m, eps)
                && match (&f.form, &g.form) {
                    (Some(x), Some(y)) => same_surface(x, y, m, eps),
                    (None, None) => true,
                    _ => false,
                }
        }
    }
}

/// `a` moved by `m` matches `b` within `eps`: every position, frame, radius, angle, knot vector
/// and control point. Variants whose full geometry is not compared here (`PlacedRevolution`, bare
/// `Blend`, bare `Sweep`) fail closed.
fn same_surface(
    a: &solidcraft_kernel::api::record::brep::Surface,
    b: &solidcraft_kernel::api::record::brep::Surface,
    m: &solidcraft_doc::Mat,
    eps: f64,
) -> bool {
    use solidcraft_kernel::api::record::brep::Surface as S;
    let near = |x: f64, y: f64| (x - y).abs() <= eps;
    match (a, b) {
        (S::Plane { origin: oa, u_axis: ua, v_axis: va }, S::Plane { origin: ob, u_axis: ub, v_axis: vb }) => {
            same_moved_point(*oa, *ob, m, eps) && same_moved_vector(*ua, *ub, m) && same_moved_vector(*va, *vb, m)
        }
        (S::PlaneThrough { origin: oa, u_point: ua, v_point: va }, S::PlaneThrough { origin: ob, u_point: ub, v_point: vb }) => {
            same_moved_point(*oa, *ob, m, eps) && same_moved_point(*ua, *ub, m, eps) && same_moved_point(*va, *vb, m, eps)
        }
        (S::Cylinder { frame: fa, radius: ra }, S::Cylinder { frame: fb, radius: rb })
        | (S::Sphere { frame: fa, radius: ra }, S::Sphere { frame: fb, radius: rb }) => same_moved_frame(fa, fb, m, eps) && near(*ra, *rb),
        (S::Cone { frame: fa, radius_at_origin: ra, half_angle: ha }, S::Cone { frame: fb, radius_at_origin: rb, half_angle: hb }) => {
            same_moved_frame(fa, fb, m, eps) && near(*ra, *rb) && (ha - hb).abs() <= 1e-9
        }
        (
            S::Torus { frame: fa, major_radius: ra, minor_radius: ma, tube_start: ta },
            S::Torus { frame: fb, major_radius: rb, minor_radius: mb, tube_start: tb },
        ) => same_moved_frame(fa, fb, m, eps) && near(*ra, *rb) && near(*ma, *mb) && (ta - tb).abs() <= 1e-9,
        (S::BallPatch { center: ca, radius: ra }, S::BallPatch { center: cb, radius: rb }) => same_moved_point(*ca, *cb, m, eps) && near(*ra, *rb),
        (S::Spline { u_knots: ua, v_knots: va, points: pa }, S::Spline { u_knots: ub, v_knots: vb, points: pb }) => {
            same_knots(ua, ub)
                && same_knots(va, vb)
                && pa.len() == pb.len()
                && pa.iter().zip(pb).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_moved_point(*p, *q, m, eps)))
        }
        (S::RationalSpline { u_knots: ua, v_knots: va, homogeneous: pa }, S::RationalSpline { u_knots: ub, v_knots: vb, homogeneous: pb }) => {
            same_knots(ua, ub)
                && same_knots(va, vb)
                && pa.len() == pb.len()
                && pa.iter().zip(pb).all(|(x, y)| x.len() == y.len() && x.iter().zip(y).all(|(h, k)| same_moved_homogeneous(*h, *k, m, eps)))
        }
        // Unverified procedural kinds (`PlacedRevolution`, bare `Blend`, bare `Sweep`) and
        // mismatched surface kinds fail closed.
        _ => false,
    }
}

/// [`same_surface`] for 3D curves.
fn same_curve(
    a: &solidcraft_kernel::api::record::brep::Curve,
    b: &solidcraft_kernel::api::record::brep::Curve,
    m: &solidcraft_doc::Mat,
    eps: f64,
) -> bool {
    use solidcraft_kernel::api::record::brep::Curve as C;
    let near = |x: f64, y: f64| (x - y).abs() <= eps;
    match (a, b) {
        (C::Line { start: sa, end: ea }, C::Line { start: sb, end: eb }) => same_moved_point(*sa, *sb, m, eps) && same_moved_point(*ea, *eb, m, eps),
        (C::Circle { frame: fa, radius: ra }, C::Circle { frame: fb, radius: rb }) => same_moved_frame(fa, fb, m, eps) && near(*ra, *rb),
        (C::Ellipse { frame: fa, radii: ra }, C::Ellipse { frame: fb, radii: rb }) => {
            same_moved_frame(fa, fb, m, eps) && near(ra[0], rb[0]) && near(ra[1], rb[1])
        }
        (C::Polyline { points: pa }, C::Polyline { points: pb }) => {
            pa.len() == pb.len() && pa.iter().zip(pb).all(|(p, q)| same_moved_point(*p, *q, m, eps))
        }
        (C::Spline { knots: ka, points: pa }, C::Spline { knots: kb, points: pb }) => {
            same_knots(ka, kb) && pa.len() == pb.len() && pa.iter().zip(pb).all(|(p, q)| same_moved_point(*p, *q, m, eps))
        }
        (C::RationalSpline { knots: ka, homogeneous: pa }, C::RationalSpline { knots: kb, homogeneous: pb }) => {
            same_knots(ka, kb) && pa.len() == pb.len() && pa.iter().zip(pb).all(|(h, k)| same_moved_homogeneous(*h, *k, m, eps))
        }
        (C::SurfaceIntersection { surfaces: sa, leader: la, tolerance: ta }, C::SurfaceIntersection { surfaces: sb, leader: lb, tolerance: tb }) => {
            (ta - tb).abs() <= 1e-9 && same_surface(&sa[0], &sb[0], m, eps) && same_surface(&sa[1], &sb[1], m, eps) && same_curve(la, lb, m, eps)
        }
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MeshFailures {
    KeepSuccessfulBodies,
    RequireAllSelected,
}

/// `f` for each body of an export and the body it is meshed as ([`shared_placements`]), on
/// threads (a body at a time each), the results in the order of the bodies. If a body fails to
/// mesh (e.g. an untessellatable sliver face), but other bodies in the export succeed,
/// best-effort callers skip it with a warning so the rest of the assembly can still be exported
/// (#18780). If all bodies fail (or only one body was selected and failed), the first error is
/// returned.
fn per_placed_body<'a, R: Send>(
    sel: &[&'a solidcraft_doc::ModelBody],
    failures: MeshFailures,
    f: impl Fn(&solidcraft_doc::ModelBody, &Placed) -> Result<(R, Vec<String>)> + Sync,
) -> Result<(Vec<(&'a solidcraft_doc::ModelBody, R)>, Vec<String>)> {
    let meshed = shared_placements(sel);
    let pairs: Vec<(&'a solidcraft_doc::ModelBody, &Placed)> = sel.iter().copied().zip(&meshed).collect();
    let (successful, notes, first_err) = mesh_bodies(&pairs, failures, f)?;
    if successful.is_empty() {
        return Err(first_err.unwrap_or(IoError::Empty));
    }
    Ok((successful.into_iter().filter_map(|(k, r)| Some((*sel.get(k)?, r))).collect(), notes))
}

/// The results of [`mesh_bodies`] by index, their notes, and the first failure.
type MeshedBodies<R> = (Vec<(usize, R)>, Vec<String>, Option<IoError>);

/// [`per_placed_body`] for bodies whose placements are known: `f` for each of `pairs`, the
/// results that succeeded each with its index in `pairs`.
fn mesh_bodies<R: Send>(
    pairs: &[(&solidcraft_doc::ModelBody, &Placed)],
    failures: MeshFailures,
    f: impl Fn(&solidcraft_doc::ModelBody, &Placed) -> Result<(R, Vec<String>)> + Sync,
) -> Result<MeshedBodies<R>> {
    let failures = if topology_scope::is_strict() { MeshFailures::RequireAllSelected } else { failures };
    let watch = solidcraft_kernel::watch::current();
    let cancelled = || watch.as_ref().is_some_and(|watch| watch.cancelled());
    let completed = std::sync::Mutex::new(0);
    if let Some(watch) = &watch {
        watch.progress("mesh_export", 0, pairs.len());
    }
    let topo_scope = topology_scope::current();
    #[cfg(test)]
    let counter_scope = export_mesh_counter::current();
    let thread_results = solidcraft_kernel::map_on_threads(pairs, EXPORT_THREADS, |(b, body)| {
        let _topo_guard = topology_scope::enter(topo_scope.clone());
        #[cfg(test)]
        let _counter_guard = export_mesh_counter::enter(counter_scope.clone());
        if cancelled() {
            return None;
        }
        let result = f(b, body);
        // In-flight bodies may finish on different threads. Publish the counts in order.
        if let Some(watch) = &watch
            && let Ok(mut done) = completed.lock()
        {
            *done += 1;
            watch.progress("mesh_export", *done, pairs.len());
        }
        Some(result)
    });
    if cancelled() {
        return Err(IoError::Invalid("mesh export cancelled".into()));
    }

    let mut successful = Vec::new();
    let mut notes = Vec::new();
    let mut first_err = None;

    for (k, (r, (b, _))) in thread_results.into_iter().zip(pairs).enumerate() {
        match r.flatten() {
            Some(Ok((val, item_notes))) => {
                successful.push((k, val));
                notes.extend(item_notes);
            }
            Some(Err(e)) => {
                if failures == MeshFailures::RequireAllSelected {
                    return Err(IoError::Invalid(format!("3MF export could not mesh selected body `{}`: {e}", b.name)));
                }
                notes.push(format!("{}: skipped: meshing failed ({e})", b.name));
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            None => {
                let e = IoError::Invalid(format!("body {}: meshing it failed", b.name));
                if failures == MeshFailures::RequireAllSelected {
                    return Err(e);
                }
                notes.push(format!("{}: skipped: meshing failed ({e})", b.name));
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }

    Ok((successful, notes, first_err))
}

/// The bodies of a 3MF export whose mesh another body of it writes, by index in `sel`: the other
/// placements of its part ([`shared_placements`]) that look the same, each with the motion that
/// brings that mesh to it (#34441). A part's mesh is written where it is placed nearest the
/// origin: a coordinate is rounded to the `f32` the file holds there, so no placement is moved
/// by more than the rounding of its own coordinates was.
fn mesh_copies(sel: &[&solidcraft_doc::ModelBody], meshed: &[Placed]) -> std::collections::BTreeMap<usize, threemf::MeshCopy> {
    use solidcraft_doc::{IDENTITY, Mat, mat_inverse, mat_mul};
    // Everything `mesh_object` reads of a body's look.
    let look = |b: &solidcraft_doc::ModelBody| -> Vec<u32> {
        let mut key = b.body.color().map_or(vec![0], |c| [1].into_iter().chain(c.map(f32::to_bits)).collect());
        if let Some(paint) = b.body.paint() {
            key.push(paint.opacity.to_bits());
            for f in &paint.faces {
                key.push(u32::try_from(f.face).unwrap_or(u32::MAX));
                key.extend(f.color.map(f32::to_bits));
                key.push(f.opacity.to_bits());
            }
        } else {
            key.push(1.0f32.to_bits());
        }
        key
    };
    type Placement<'a> = (usize, &'a PartMesh, Mat);
    let mut groups: std::collections::BTreeMap<(*const PartMesh, Vec<u32>), Vec<Placement<'_>>> = std::collections::BTreeMap::new();
    for (i, (b, (_, _, part))) in sel.iter().zip(meshed).enumerate() {
        if let Some((part, rel)) = part {
            groups.entry((std::sync::Arc::as_ptr(part), look(b))).or_default().push((i, part.as_ref(), rel.unwrap_or(IDENTITY)));
        }
    }
    let mut copies = std::collections::BTreeMap::new();
    for placements in groups.values().filter(|p| p.len() > 1) {
        let Some(bounds) = placements.first().and_then(|(_, part, _)| part.original.exact_bounds().ok()) else { continue };
        let (centre, half) = ((bounds.min + bounds.max) * 0.5, (bounds.max - bounds.min) * 0.5);
        // The largest coordinate of the part's box moved by `m`.
        let reach = |m: &Mat| {
            let c = solidcraft_doc::apply_point(m, centre);
            let h = |r: usize| m.iter().zip([half.x, half.y, half.z]).map(|(col, h)| col.get(r).map_or(0.0, |v| v.abs() * h)).sum::<f64>();
            (c.x.abs() + h(0)).max(c.y.abs() + h(1)).max(c.z.abs() + h(2))
        };
        // (the first of several as near)
        let Some((of, _, at)) = placements.iter().min_by(|a, b| reach(&a.2).total_cmp(&reach(&b.2))) else { continue };
        let Some(back) = mat_inverse(at) else { continue };
        for (i, _, m) in placements.iter().filter(|(i, _, _)| i != of) {
            if let Some(copy) = threemf::MeshCopy::new(*of, &mat_mul(m, &back)) {
                copies.insert(*i, copy);
            }
        }
    }
    copies
}

/// The objects of a 3MF, those that are another object's mesh moved, and the export's notes.
type ThreeMfObjects = (Vec<MeshObject>, std::collections::BTreeMap<usize, threemf::MeshCopy>, Vec<String>);

/// The 3MF objects of `sel`, in its order. With `share`, a part placed several times is meshed and
/// written once ([`mesh_copies`]). A copy of a mesh that failed or is not clean is meshed where it
/// is placed, as without `share`: rounded there it can come out clean, and a note names its own place.
fn threemf_objects(
    sel: &[&solidcraft_doc::ModelBody],
    failures: MeshFailures,
    tagged: bool,
    share: bool,
    quality: MeshOptions,
) -> Result<ThreeMfObjects> {
    use std::collections::{BTreeMap, HashMap};
    let meshed = shared_placements(sel);
    let mut copies = if share { mesh_copies(sel, &meshed) } else { BTreeMap::new() };
    // The bodies with a mesh of their own: each object with its notes, topology report, and whether it is clean.
    let mesh = |which: &[usize]| -> Result<MeshedBodies<(MeshObject, bool, Vec<String>, Option<BodyMeshTopology>)>> {
        let pairs: Vec<_> = which.iter().filter_map(|i| Some((*sel.get(*i)?, meshed.get(*i)?))).collect();
        let (done, notes, err) = mesh_bodies(&pairs, failures, |b, body| {
            let (object, clean, notes, report) = mesh_object(b, body, tagged, quality)?;
            Ok(((object, clean, notes.clone(), report), notes))
        })?;
        Ok((done.into_iter().filter_map(|(k, r)| Some((*which.get(k)?, r))).collect(), notes, err))
    };
    let own: Vec<usize> = (0..sel.len()).filter(|i| !copies.contains_key(i)).collect();
    let (mut made, mut notes, mut err) = mesh(&own)?;
    let clean: HashMap<usize, (String, Vec<String>, Option<BodyMeshTopology>)> = made
        .iter()
        .filter(|(_, (_, clean, _, _))| *clean)
        .map(|(i, (o, _, notes, report))| (*i, (format!("{}: ", o.name), notes.clone(), report.clone())))
        .collect();
    let alone: Vec<usize> = copies.iter().filter(|(_, c)| !clean.contains_key(&c.of)).map(|(i, _)| *i).collect();
    if !alone.is_empty() {
        copies.retain(|_, c| clean.contains_key(&c.of));
        let (more, more_notes, more_err) = mesh(&alone)?;
        made.extend(more);
        notes.extend(more_notes);
        err = err.or(more_err);
    }
    for (i, copy) in &copies {
        let (Some(b), Some((name, of_notes, of_report))) = (sel.get(*i), clean.get(&copy.of)) else { continue };
        // What meshing the part reported is true of each placement of it.
        notes.extend(of_notes.iter().filter_map(|n| Some(format!("{}: {}", b.name, n.strip_prefix(name.as_str())?))));
        let copy_report = of_report.as_ref().map(|r| BodyMeshTopology { body: b.name.clone(), ..r.clone() });
        made.push((*i, (MeshObject { name: b.name.clone(), ..MeshObject::default() }, true, Vec::new(), copy_report)));
    }
    if made.is_empty() {
        return Err(err.unwrap_or(IoError::Empty));
    }
    made.sort_by_key(|(i, _)| *i);
    for (_, (_, _, _, report)) in &made {
        record_mesh_topology(report.clone());
    }
    finish_mesh_topology()?;
    // A body that failed is left out, so the objects are numbered again.
    let at: HashMap<usize, usize> = made.iter().enumerate().map(|(k, (i, _))| (*i, k)).collect();
    let copies =
        copies.into_iter().filter_map(|(i, c)| Some((*at.get(&i)?, threemf::MeshCopy { of: *at.get(&c.of)?, transform: c.transform }))).collect();
    Ok((made.into_iter().map(|(_, (object, _, _, _))| object).collect(), copies, notes))
}

#[allow(dead_code)]
/// Results with their notes, as the results and every note in the results' order.
fn noted<R>(results: Vec<(R, Vec<String>)>) -> (Vec<R>, Vec<String>) {
    let mut notes = Vec::new();
    let out = results
        .into_iter()
        .map(|(r, n)| {
            notes.extend(n);
            r
        })
        .collect();
    (out, notes)
}

/// Export the given bodies of a model (all when `bodies` is empty) in a format.
pub fn export(state: &ModelState, bodies: &[String], format: Format, name: &str) -> Result<Vec<u8>> {
    export_with_metadata(state, bodies, format, name, &Metadata::default())
}

/// The STEP or IGES header of an export named `file_name`: the design's author, organization
/// and description (#1015).
fn step_header(file_name: String, meta: &Metadata) -> solidcraft_kernel::StepHeader {
    solidcraft_kernel::StepHeader {
        part_number: meta.part_number().unwrap_or_default().into(),
        revision: meta.revision().unwrap_or_default().into(),
        file_name,
        author: header_line(meta.author()),
        organization: header_line(meta.organization()),
        description: header_line(meta.description()),
        ..Default::default()
    }
}

/// A header field is one line: each run of white space (line breaks too) becomes one space.
fn header_line(text: Option<&str>) -> String {
    text.map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

/// 3MF model metadata from the design properties, by the names the 3MF core specification
/// gives them. Other tools' keys are never exported.
fn threemf_metadata(meta: &Metadata) -> Vec<(&'static str, &str)> {
    [("Title", meta.project()), ("Designer", meta.author()), ("Description", meta.description()), ("LicenseTerms", meta.license())]
        .into_iter()
        .filter_map(|(name, text)| Some((name, text?)))
        .collect()
}

/// [`export`], with the design properties `meta` in the formats that have a place for them:
/// STEP and IGES headers (author, organization; STEP also the description) and 3MF model
/// metadata (project as the title, author as the designer, description, licence).
pub fn export_with_metadata(state: &ModelState, bodies: &[String], format: Format, name: &str, meta: &Metadata) -> Result<Vec<u8>> {
    export_with_quality(state, bodies, format, name, meta, MeshQuality::Standard)
}

/// [`export_with_metadata`], meshing STL, OBJ and 3MF at `quality`.
///
/// The OBJ export of this function carries no materials: it writes one file, so it names no
/// material library it could not write. [`export_obj`] returns the mesh file and the material
/// library with the colours of the bodies.
pub fn export_with_quality(
    state: &ModelState,
    bodies: &[String],
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("io", "export_with_quality");
    export_with_parts(state, bodies, &[], format, name, meta, quality, None)
}

/// [`export_with_quality`], and in 3MF each of `parts` (a name and the names of its bodies)
/// written as one object with those bodies as its parts ([`model_xml_parts`], #8139).
/// Bodies of a part that are not exported are left out of it. Other formats have no parts.
/// A 3MF carries `thumbnail` (a PNG) as its package thumbnail; other formats have no place for it.
///
/// What meshing the bodies reported ([`export_mesh_noted`]) is logged as warnings;
/// [`export_with_parts_noted`] returns it for the export's reply.
#[allow(clippy::too_many_arguments)]
pub fn export_with_parts(
    state: &ModelState,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
    thumbnail: Option<&[u8]>,
) -> Result<Vec<u8>> {
    let (bytes, notes) = export_with_parts_noted(state, bodies, parts, format, name, meta, quality, thumbnail)?;
    for n in notes {
        log::warn!("export mesh: {n}");
    }
    Ok(bytes)
}

/// [`export_with_parts`], with what meshing the bodies reported (STL, OBJ and 3MF: each face
/// the mesh path left short of the smallest angle or the chord tolerance, led by its body's
/// name), for the export's warnings.
#[allow(clippy::too_many_arguments)]
pub fn export_with_parts_noted(
    state: &ModelState,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
    thumbnail: Option<&[u8]>,
) -> Result<(Vec<u8>, Vec<String>)> {
    export_with_parts_as_noted(state, bodies, parts, PartsAs::Components, format, name, meta, quality, thumbnail)
}

/// [`export_with_parts_noted`], with a 3MF's parts written as `parts_as` says
/// ([`model_xml_parts_as`]): [`PartsAs::OneMesh`] for a file a slicer is sent (#28199).
#[allow(clippy::too_many_arguments)]
pub fn export_with_parts_as_noted(
    state: &ModelState,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    parts_as: PartsAs,
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
    thumbnail: Option<&[u8]>,
) -> Result<(Vec<u8>, Vec<String>)> {
    export_with_parts_as_noted_in(state, bodies, parts, parts_as, format, name, meta, quality, 1.0, thumbnail)
}

/// [`export_with_parts_as_noted`] scaled into `mm_per_unit` millimetres per output length unit
/// for formats that take `units` (`STL`, `OBJ`).
#[allow(clippy::too_many_arguments)]
pub fn export_with_parts_as_noted_in(
    state: &ModelState,
    bodies: &[String],
    parts: &[(String, Vec<String>)],
    parts_as: PartsAs,
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
    mm_per_unit: f64,
    thumbnail: Option<&[u8]>,
) -> Result<(Vec<u8>, Vec<String>)> {
    let quality = quality.into();
    format.write(&formats::WriteRequest { state, bodies, curves: &[], parts, parts_as, name, meta, quality, mm_per_unit, thumbnail })
}

/// The bodies as STEP or IGES (`format`) with the curves of sketches beside them, placed as they
/// are, or instead of them where the design has no body (#40200); with what was left out.
///
/// # Errors
/// As [`export_with_parts_noted`], and for a format that takes no curves
/// (`takes("sketch_curves")`).
pub fn export_with_curves_noted(
    state: &ModelState,
    bodies: &[String],
    curves: &[CurveSet],
    format: Format,
    name: &str,
    meta: &Metadata,
    quality: impl Into<MeshOptions>,
) -> Result<(Vec<u8>, Vec<String>)> {
    if !curves.is_empty() && !format.takes("sketch_curves") {
        return Err(IoError::Invalid(format!("{} export writes no sketch curves", format.label())));
    }
    let (parts, parts_as, quality) = (&[], PartsAs::Components, quality.into());
    format.write(&formats::WriteRequest { state, bodies, curves, parts, parts_as, name, meta, quality, mm_per_unit: 1.0, thumbnail: None })
}

/// Most threads an export meshes its bodies on, as many as the model cache encodes them on.
pub(crate) const EXPORT_THREADS: usize = 16;

/// A body's tessellation welded as the tagged 3MF export welds its mesh (docs/formats/3mf-face-tags.md):
/// vertices within 10⁻⁶ of the body size merged, T-junctions split, counter-clockwise seen from
/// outside, each triangle with the B-rep face it lies on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaggedMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// The B-rep face (in the body's own face order) of each triangle.
    pub tri_faces: Vec<u32>,
    /// How many B-rep faces the body has (faces without triangles count too); every tag is below it.
    pub faces: u32,
}

/// [`TaggedMesh`] of a body at chord tolerance `tolerance` (mm, finite and above zero): at the
/// export's chord ([`MeshQuality::spec`]) the tagged 3MF export's own mesh.
pub fn tagged_mesh(body: &solidcraft_kernel::Body, tolerance: f64) -> Result<TaggedMesh> {
    Ok(tagged_mesh_with_edges(body, tolerance)?.0)
}

/// [`tagged_mesh`] with the body's B-rep edges, in its edge order: the welded vertices along
/// each, in order (empty for an edge the mesh does not hold), and the faces it bounds.
pub fn tagged_mesh_with_edges(body: &solidcraft_kernel::Body, tolerance: f64) -> Result<(TaggedMesh, Vec<Vec<u32>>, Vec<Vec<u32>>)> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(IoError::Invalid(format!("chord tolerance {tolerance} is not a positive number")));
    }
    // The mesh path the exports take ([`export_mesh_noted`]), so at the export's chord this is
    // the tagged 3MF's mesh.
    let (Mesh { positions, triangles, tri_face, edges, edge_faces, .. }, _) = body.export_mesh(&solidcraft_kernel::MeshSpec::chord(tolerance))?;
    // Weld with each triangle's own index as its tag: the pieces of a split triangle keep it,
    // and its face follows from it.
    let n = u32::try_from(triangles.len()).map_err(|_| IoError::Invalid("mesh too large".into()))?;
    let source: Vec<u32> = (0..n).collect();
    let (positions, triangles, origin, paths, _, _) =
        weld_closed_lines(&positions, &triangles, &source, &edges, weld_eps(body), topology_check(body), false);
    let tri_faces: Vec<u32> = origin.iter().map(|t| tri_face.get(*t as usize).copied().unwrap_or(0)).collect();
    let most = tri_faces.iter().max().map_or(0, |f| f.saturating_add(1));
    let faces = u32::try_from(body.face_count()).unwrap_or(u32::MAX).max(most);
    Ok((TaggedMesh { positions, triangles, tri_faces, faces }, paths, edge_faces))
}

/// Keep each triangle's source index through welding so its face and colour follow it.
type TaggedTriangles = (Vec<Vec3>, Vec<[u32; 3]>, Vec<u32>);

/// A finely sampled solid or single face can have separate edges closer than the usual weld
/// distance. If welding breaks topology, try smaller distances on the same triangles.
fn weld_for_3mf(b: &solidcraft_doc::ModelBody, m: &Mesh, tagged: bool, notes: &mut Vec<String>) -> Result<TaggedTriangles> {
    let n = u32::try_from(m.triangles.len()).map_err(|_| IoError::Invalid("mesh too large".into()))?;
    let source: Vec<u32> = (0..n).collect();
    let (positions, triangles, origin, _, _, note) =
        weld_closed_lines(&m.positions, &m.triangles, &source, &[], weld_eps(&b.body), topology_check(&b.body), !tagged);
    notes.extend(welded_note(&b.name, note, &positions, &triangles, !tagged));
    Ok((positions, triangles, origin))
}

/// A body as a 3MF mesh: welded watertight (T-junctions split), coloured, and with `tagged`
/// each triangle keeps the B-rep face it came from. Also whether welding left no defect to report,
/// the notes, and the optional topology report.
fn mesh_object(
    b: &solidcraft_doc::ModelBody,
    body: &Placed,
    tagged: bool,
    quality: MeshOptions,
) -> Result<(MeshObject, bool, Vec<String>, Option<BodyMeshTopology>)> {
    let (m, mut notes) = body_mesh(b, body, quality)?;
    // Faces with colours of their own tag their triangles.
    let paint = b.body.paint();
    let mut looks = Vec::new();
    let mut by_face = std::collections::HashMap::new();
    for f in paint.map(|p| p.faces.as_slice()).unwrap_or_default() {
        looks.push((f.color, 1.0 - f.opacity));
        by_face.insert(f.face, looks.len() as u32);
    }
    let meshing = notes.len();
    let (positions, triangles, origin) = weld_for_3mf(b, &m, tagged, &mut notes)?;
    let clean = notes.len() == meshing;
    let report = body_topology_report(&b.name, &positions, &triangles, !tagged, true);
    let face_of = |t: &u32| m.tri_face.get(*t as usize).copied().unwrap_or(0);
    let tri_looks =
        if looks.is_empty() { Vec::new() } else { origin.iter().map(|t| by_face.get(&(face_of(t) as usize)).copied().unwrap_or(0)).collect() };
    let (tri_faces, faces) = if tagged {
        let tri_faces: Vec<u32> = origin.iter().map(face_of).collect();
        let most = tri_faces.iter().max().map_or(0, |f| f.saturating_add(1));
        let faces = u32::try_from(b.body.face_count()).unwrap_or(u32::MAX).max(most);
        (tri_faces, faces)
    } else {
        (Vec::new(), 0)
    };
    let transparency = 1.0 - paint.map(|p| p.opacity).unwrap_or(1.0);
    let object = MeshObject {
        name: b.name.clone(),
        positions,
        triangles,
        color: b.body.color(),
        transparency,
        looks,
        tri_looks,
        tri_faces,
        faces,
        corner_normals: Vec::new(),
        // Export writes triangles; a fan diagonal is a reader's mark on a polygon's split.
        fan_diagonals: Vec::new(),
    };
    Ok((object, clean, notes, report))
}

/// Which product heads the STEP assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepAssemblyRoot {
    /// Keep the design and all its children.
    Design,
    /// Use the design's only child, when the design adds neither geometry nor a placement.
    Component,
    /// This component, in its own frame, wherever and however often it is placed: with everything
    /// placed inside it (`contents`), or its own bodies alone.
    Part { component: u64, contents: bool },
}

/// Options for writing a STEP assembly ([`step_assembly_with_options`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepAssemblyOptions {
    /// Keep the `:1`, `:2`, ... occurrence index suffix on exported STEP assembly occurrence names
    /// (default: `true`). `false` strips the trailing `:<n>` instance suffix to preserve clean base
    /// names for downstream CAE/EM tools (#31153).
    pub instance_suffix: bool,
    /// The edition and the length unit the file is written in.
    pub form: StepForm,
}

impl Default for StepAssemblyOptions {
    fn default() -> Self {
        Self { instance_suffix: true, form: StepForm::default() }
    }
}

/// Export name for an assembly occurrence: either its full occurrence name or, with
/// `instance_suffix == false`, the base name with a trailing `:<digits>` index suffix stripped
/// unless that exact string is the component's own name.
pub(crate) fn step_occurrence_name(doc: &Document, o: &solidcraft_doc::Occurrence, instance_suffix: bool) -> String {
    if instance_suffix {
        return o.name.clone();
    }
    if doc.components.iter().any(|c| c.id == o.component && c.name == o.name) {
        return o.name.clone();
    }
    if let Some((base, suffix)) = o.name.rsplit_once(':')
        && !base.is_empty()
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return base.to_string();
    }
    o.name.clone()
}

/// STEP assembly of a design with components: a product per component holding its bodies in
/// the component's own frame (`local` is the model before placing occurrences), and an
/// assembly occurrence per component occurrence. A body with an offset (an imported assembly's
/// part, built where the file placed it) is taken into its component's frame by that offset,
/// as the world placement does, so the occurrences above it place it only once.
///
/// Welds converted to bodies keep their folder: a product for each browser group that holds one
/// ([`in_folders`]). Other groups are the browser's alone.
///
/// Mesh bodies are left out with a note each, led by the body's name, as
/// [`export_with_parts_noted`] leaves them out of a STEP of bodies (#24825).
pub fn step_assembly(doc: &Document, local: &ModelState, name: &str) -> Result<(Vec<u8>, Vec<String>)> {
    step_assembly_with_options(doc, local, name, StepAssemblyOptions::default())
}

/// The product for the folders `path` under product `at`, each made once (`made`: by the product
/// it is in and its name).
fn in_folders(
    products: &mut Vec<solidcraft_kernel::ExportProduct<'_>>,
    made: &mut std::collections::HashMap<(usize, String), usize>,
    mut at: usize,
    path: Vec<String>,
) -> usize {
    for name in path {
        let there = made.get(&(at, name.clone())).copied();
        at = there.unwrap_or_else(|| {
            let folder = products.len();
            products.push(solidcraft_kernel::ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: name.clone(),
                bodies: Vec::new(),
                children: Vec::new(),
            });
            if let Some(p) = products.get_mut(at) {
                p.children.push((folder, solidcraft_doc::IDENTITY, name.clone()));
            }
            made.insert((at, name), folder);
            folder
        });
    }
    at
}

/// [`step_assembly`] with explicit export options.
pub fn step_assembly_with_options(doc: &Document, local: &ModelState, name: &str, options: StepAssemblyOptions) -> Result<(Vec<u8>, Vec<String>)> {
    step_assembly_from(doc, local, &ComponentCurves::new(), name, StepAssemblyRoot::Design, options)
}

/// The curves of sketches an assembly export writes, by the component they are in (0: the design
/// itself), in that component's own frame.
pub type ComponentCurves = std::collections::BTreeMap<u64, Vec<CurveSet>>;

/// As [`step_assembly_with_options`], optionally starting at the sole component of an otherwise
/// empty design. This removes just the wrapper around an inserted STEP file, never a level inside
/// that file. `curves` go into the products of their components, so the file has them at every
/// placement of the component.
pub fn step_assembly_from(
    doc: &Document,
    local: &ModelState,
    curves: &ComponentCurves,
    name: &str,
    root: StepAssemblyRoot,
    options: StepAssemblyOptions,
) -> Result<(Vec<u8>, Vec<String>)> {
    let _span = solidcraft_profile::span("io", "step_assembly");
    use solidcraft_kernel::{ExportBody, ExportProduct};
    let mut index: std::collections::HashMap<u64, usize> = std::collections::HashMap::new();
    index.insert(0, 0);
    let mut products = vec![ExportProduct {
        part_number: doc.metadata.part_number().unwrap_or_default().into(),
        revision: doc.metadata.revision().unwrap_or_default().into(),
        name: doc.name.clone(),
        bodies: Vec::new(),
        children: Vec::new(),
    }];
    for c in &doc.components {
        index.insert(c.id, products.len());
        products.push(ExportProduct {
            part_number: c.metadata.part_number().unwrap_or_default().into(),
            revision: c.metadata.revision().unwrap_or_default().into(),
            name: c.name.clone(),
            bodies: Vec::new(),
            children: Vec::new(),
        });
    }
    let framed = framed_bodies(doc, local)?;
    let owners = doc.model_body_components(local);
    // Check ownership before skipping meshes.
    if root == StepAssemblyRoot::Component && owners.contains(&0) {
        return Err(IoError::Invalid("`structure: component` needs a design with no bodies at the root".into()));
    }
    if root == StepAssemblyRoot::Component && curves.get(&0).is_some_and(|sets| !sets.is_empty()) {
        return Err(IoError::Invalid("`structure: component` needs a design with no sketch curves at the root".into()));
    }
    let filed = weld_components(doc, local, &owners);
    let mut folders = std::collections::HashMap::new();
    let all: Vec<&solidcraft_doc::ModelBody> = local.bodies.iter().collect();
    let (_, mut notes) = exact_bodies(&all, "STEP", curves.values().any(|sets| !sets.is_empty()))?;
    for ((b, framed), comp) in local.bodies.iter().zip(&framed).zip(&owners) {
        if b.body.is_mesh() {
            continue;
        }
        let Some(&at) = index.get(comp) else { continue };
        let at = in_folders(&mut products, &mut folders, at, doc.weld_body_group_path(b));
        let Some(p) = products.get_mut(at) else { continue };
        p.bodies.push(ExportBody { name: b.name.clone(), body: framed.as_ref().unwrap_or(&b.body), color: b.body.color() });
    }
    // An occurrence that has poses (`Assembly::poses`: a flexible occurrence of a linked
    // subassembly, or an occurrence kept for one that is flexible in its linked design) shows
    // the occurrences inside it where the poses say, and a product is one arrangement of its
    // children: such an occurrence gets products of its own.
    let mut posed = Posed::of(doc, &index, options.instance_suffix);
    for o in doc.active_occurrences() {
        if root == StepAssemblyRoot::Component && o.parent == 0 && o.transform != solidcraft_doc::IDENTITY {
            return Err(IoError::Invalid("`structure: component` needs a top-level occurrence without translation or rotation".into()));
        }
        let (Some(&parent), Some(&child)) = (index.get(&o.parent), index.get(&o.component)) else { continue };
        let child = if posed.poses.contains_key(&o.id) { posed.product(&mut products, o.component, &[o.id], 0)? } else { child };
        let path = if filed.contains(&o.component) { doc.group_path(o.parent, "components", &o.id.to_string()) } else { Vec::new() };
        let parent = in_folders(&mut products, &mut folders, parent, path);
        if let Some(p) = products.get_mut(parent) {
            p.children.push((child, step_placement(&o.transform), step_occurrence_name(doc, o, options.instance_suffix)));
        }
    }
    // Count placements, not component definitions. The resolved child also carries any
    // occurrence-specific poses. The writer emits only products reachable from this root.
    let start = match root {
        StepAssemblyRoot::Design => 0,
        StepAssemblyRoot::Component => match products.first().map(|p| p.children.as_slice()) {
            Some([(child, _, _)]) => *child,
            _ => return Err(IoError::Invalid("`structure: component` needs exactly one top-level occurrence".into())),
        },
        StepAssemblyRoot::Part { component, contents } => {
            let at = *index.get(&component).ok_or_else(|| IoError::Invalid(format!("the design has no component {component}")))?;
            if let Some(own) = products.get_mut(at).filter(|_| !contents) {
                own.children.clear();
            }
            at
        }
    };
    notes.extend(tiny_edges_in_products(&products, start));
    let mut header = solidcraft_kernel::StepHeader {
        edition: options.form.edition,
        length_unit: options.form.length_unit,
        ..step_header(format!("{name}.step"), &doc.metadata)
    };
    // A part's file says which part it is, and has the design's author.
    if let StepAssemblyRoot::Part { component, .. } = root
        && let Some(part) = doc.components.iter().find(|c| c.id == component)
    {
        header = solidcraft_kernel::StepHeader {
            author: header.author,
            organization: header.organization,
            edition: options.form.edition,
            length_unit: options.form.length_unit,
            ..step_header(header.file_name, &part.metadata)
        };
    }
    let mut sets = vec![Vec::new(); products.len()];
    let shared = index.iter().map(|(component, at)| (*component, *at));
    // A component's own arrangement of a posed occurrence holds what the component does.
    for (component, at) in shared.chain(posed.made.iter().map(|((component, _), at)| (*component, *at))) {
        if let (Some(set), Some(own)) = (sets.get_mut(at), curves.get(&component)) {
            set.clone_from(own);
        }
    }
    Ok((solidcraft_kernel::step_export_products_with_curves(&products, &sets, start, &header)?.into_bytes(), notes))
}

/// The components of `doc` that hold nothing but converted welds: they go in the welds' folder
/// themselves. `owners`: the component of each body of `local`.
fn weld_components(doc: &Document, local: &ModelState, owners: &[u64]) -> std::collections::HashSet<u64> {
    let copies: std::collections::HashSet<u64> = doc.weld_bodies.iter().map(|b| b.feature).collect();
    let owned = |copy: bool| -> std::collections::HashSet<u64> {
        local.bodies.iter().zip(owners).filter(|(b, _)| copies.contains(&b.feature) == copy).map(|(_, c)| *c).collect()
    };
    let others = owned(false);
    owned(true).into_iter().filter(|c| !others.contains(c)).collect()
}

/// Each body of the model before placing occurrences as a STEP assembly writes it, where that is
/// not the body itself: a closed surface body as a surface ([`solidcraft_doc::ModelBody::exchange_body`]),
/// and a body in its component's frame. Mesh bodies are none: the export leaves them out.
fn framed_bodies(doc: &Document, local: &ModelState) -> Result<Vec<Option<solidcraft_kernel::Body>>> {
    let framed = local
        .bodies
        .iter()
        .map(|b| {
            if b.body.is_mesh() {
                return Ok(None);
            }
            let base = b.exchange_body()?;
            match doc.model_body_offset(b) {
                Some(offset) if !solidcraft_doc::is_identity(offset) => solidcraft_kernel::transform_matrix(&base, *offset).map(Some),
                _ => match base {
                    std::borrow::Cow::Owned(body) => Ok(Some(body)),
                    std::borrow::Cow::Borrowed(_) => Ok(None),
                },
            }
        })
        .collect::<std::result::Result<Vec<_>, solidcraft_kernel::KernelError>>()?;
    Ok(framed)
}

/// A body chosen for a STEP export where it is placed: the occurrence ids from the design down
/// to the placement (empty for the design's own bodies), and the body's index in the model
/// before placing occurrences.
pub type ChosenBody = (Vec<u64>, usize);

/// The curves of sketches a STEP of chosen bodies writes beside them ([`step_assembly_of`]).
#[derive(Clone, Debug, Default)]
pub struct PlacedCurves {
    /// Each sketch's curves, in the frame of its component.
    sets: Vec<CurveSet>,
    /// Which of `sets` each placement has, by its occurrence ids as in [`ChosenBody`].
    at: std::collections::BTreeMap<Vec<u64>, Vec<usize>>,
}

impl PlacedCurves {
    /// Adds a sketch's curves, in the frame of its component, at the placements `at`.
    pub fn add(&mut self, set: CurveSet, at: Vec<Vec<u64>>) {
        if set.curves.is_empty() || at.is_empty() {
            return;
        }
        for path in at {
            self.at.entry(path).or_default().push(self.sets.len());
        }
        self.sets.push(set);
    }

    /// Whether no placement has curves.
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
    }
}

/// STEP assembly of the bodies `chosen` in a design with components (#31156): as
/// [`step_assembly`], with only the chosen bodies, and only the occurrences that hold one at
/// some depth, each with the name `options` gives it ([`StepAssemblyOptions`]). Placements that keep the same bodies
/// and children share one product, as every placement of a component shares one in
/// [`step_assembly`]; a placement that keeps other bodies of its component than another one
/// does gets a product of its own, with the component's name. Each occurrence is placed where
/// the world shows it ([`Document::posed_local`]).
///
/// `curves` go into the products of their placements alone. A placement with curves and no chosen
/// body is written as well, and placements share a product only where their curves are the same.
///
/// Converted welds keep their folder as in [`step_assembly`], but for a body chosen alone.
///
/// `chosen` gives each chosen body's name in the design (its world name). Mesh bodies are left
/// out with a note each, by that name, one for each placement chosen, as in [`step_assembly`].
/// Nothing chosen and no curves is [`IoError::Empty`], as for a STEP of bodies.
pub fn step_assembly_of(
    doc: &Document,
    local: &ModelState,
    name: &str,
    chosen: &std::collections::HashMap<ChosenBody, String>,
    curves: &PlacedCurves,
    options: StepAssemblyOptions,
) -> Result<(Vec<u8>, Vec<String>)> {
    let _span = solidcraft_profile::span("io", "step_assembly_of");
    use solidcraft_kernel::{ExportBody, ExportProduct};
    // (by world name, so the notes come in one order whatever the map's)
    let mut picked: Vec<(&solidcraft_doc::ModelBody, &str)> =
        chosen.iter().filter_map(|((_, i), world)| Some((local.bodies.get(*i)?, world.as_str()))).collect();
    picked.sort_by(|a, b| a.1.cmp(b.1));
    if picked.is_empty() && curves.is_empty() {
        return Err(IoError::Empty);
    }
    let (_, notes) = exact_bodies_named(&picked, "STEP", !curves.is_empty())?;
    let framed = framed_bodies(doc, local)?;
    let owners = doc.model_body_components(local);
    let mut children: std::collections::HashMap<u64, Vec<&solidcraft_doc::Occurrence>> = std::collections::HashMap::new();
    for o in doc.active_occurrences() {
        children.entry(o.parent).or_default().push(o);
    }
    let names: std::collections::HashMap<u64, &str> = doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    let mut chosen_tree = ChosenTree {
        doc,
        local,
        framed: &framed,
        owners: &owners,
        chosen,
        curves,
        children: &children,
        names: &names,
        products: vec![ExportProduct {
            name: doc.name.clone(),
            part_number: doc.metadata.part_number().unwrap_or_default().into(),
            revision: doc.metadata.revision().unwrap_or_default().into(),
            bodies: Vec::new(),
            children: Vec::new(),
        }],
        sets: vec![Vec::new()],
        made: std::collections::HashMap::new(),
        made_folders: std::collections::HashMap::new(),
        weld_components: if chosen.len() > 1 { weld_components(doc, local, &owners) } else { Default::default() },
        placements: 0,
        instance_suffix: options.instance_suffix,
    };
    let content = chosen_tree.content(0, &mut Vec::new(), 0)?;
    let own = chosen_tree.curve_sets(&content.curves);
    let (mut products, mut sets) = (chosen_tree.products, chosen_tree.sets);
    if let (Some(root), Some(set)) = (products.first_mut(), sets.first_mut()) {
        root.bodies = content.bodies.iter().filter_map(|i| chosen_tree_body(local, &framed, *i)).collect::<Vec<ExportBody<'_>>>();
        root.children = content.children;
        *set = own;
    }
    let header = solidcraft_kernel::StepHeader {
        edition: options.form.edition,
        length_unit: options.form.length_unit,
        ..step_header(format!("{name}.step"), &doc.metadata)
    };
    Ok((solidcraft_kernel::step_export_products_with_curves(&products, &sets, 0, &header)?.into_bytes(), notes))
}

/// A body of the model before placing occurrences as the STEP writer takes it: in its
/// component's frame ([`step_assembly`]). Mesh bodies are none: the export leaves them out.
fn chosen_tree_body<'a>(local: &'a ModelState, framed: &'a [Option<solidcraft_kernel::Body>], i: usize) -> Option<solidcraft_kernel::ExportBody<'a>> {
    let b = local.bodies.get(i)?;
    if b.body.is_mesh() {
        return None;
    }
    let body = framed.get(i).and_then(Option::as_ref).unwrap_or(&b.body);
    Some(solidcraft_kernel::ExportBody { name: b.name.clone(), body, color: b.body.color() })
}

/// What a placement keeps of its component.
struct ChosenContent {
    /// The chosen bodies, as indices in the model before placing.
    bodies: Vec<usize>,
    /// The curves, as indices in [`PlacedCurves::sets`].
    curves: Vec<usize>,
    /// The occurrences, as [`solidcraft_kernel::ExportProduct::children`] lists them.
    children: Vec<Child>,
}

/// What makes two placements one product: the component, the bodies, the curves and the children,
/// each child's placement by its bits ([`mat_bits`]).
type ChosenKey = (u64, Vec<usize>, Vec<usize>, Vec<ChildKey>);

/// A child of a product by its number, its placement's bits and its name.
type ChildKey = (usize, [u64; 16], String);

/// A child as [`solidcraft_kernel::ExportProduct::children`] lists it.
type Child = (usize, solidcraft_doc::Mat, String);

/// Items of a placement, each with the folders it is in there, from the top level down.
type Filed<T> = Vec<(std::collections::VecDeque<String>, T)>;

/// The walk [`step_assembly_of`] makes of a design's placements, keeping what was chosen.
struct ChosenTree<'d, 'a> {
    doc: &'d Document,
    local: &'a ModelState,
    framed: &'a [Option<solidcraft_kernel::Body>],
    owners: &'d [u64],
    chosen: &'d std::collections::HashMap<ChosenBody, String>,
    curves: &'d PlacedCurves,
    /// The active occurrences placed in each component.
    children: &'d std::collections::HashMap<u64, Vec<&'d solidcraft_doc::Occurrence>>,
    names: &'d std::collections::HashMap<u64, &'d str>,
    products: Vec<solidcraft_kernel::ExportProduct<'a>>,
    /// The curves of each of `products`.
    sets: Vec<Vec<CurveSet>>,
    /// The product made for each component with the same content, so placements that keep the
    /// same bodies, curves and children share it.
    made: std::collections::HashMap<ChosenKey, usize>,
    /// The product made for each folder with the same name and content.
    made_folders: std::collections::HashMap<(String, Vec<usize>, Vec<ChildKey>), usize>,
    /// The components that go in the welds' folder themselves ([`weld_components`]).
    weld_components: std::collections::HashSet<u64>,
    /// The placements walked so far, against [`solidcraft_doc::MAX_PLACEMENTS`].
    placements: usize,
    /// Whether exported occurrence names keep their `:n` instance suffix.
    instance_suffix: bool,
}

impl<'a> ChosenTree<'_, 'a> {
    /// What the placement `path` of `component` keeps: its chosen bodies, its curves, and each
    /// occurrence in it that keeps something, with the product made for that occurrence's
    /// component there.
    fn content(&mut self, component: u64, path: &mut Vec<u64>, depth: usize) -> Result<ChosenContent> {
        // (a body chosen alone is one plain part, in no folder)
        let folders = |i: usize| self.local.bodies.get(i).filter(|_| self.chosen.len() > 1).map(|b| self.doc.weld_body_group_path(b));
        let bodies: Filed<usize> = self
            .owners
            .iter()
            .enumerate()
            .filter(|(i, owner)| **owner == component && self.chosen.contains_key(&(path.clone(), *i)))
            .map(|(i, _)| (folders(i).unwrap_or_default().into(), i))
            .collect();
        let curves = self.curves.at.get(path.as_slice()).cloned().unwrap_or_default();
        let mut children = Vec::new();
        // (a leaf at the deepest placement the design allows is written: only deeper is refused)
        if depth > solidcraft_doc::MAX_PLACEMENT_DEPTH {
            return Err(IoError::Invalid("the design's components are placed too deep to write as a STEP assembly".into()));
        }
        let occurrences: Vec<&solidcraft_doc::Occurrence> = self.children.get(&component).cloned().unwrap_or_default();
        for o in occurrences {
            // An occurrence that leads back to itself places nothing more.
            if path.contains(&o.id) {
                continue;
            }
            self.placements += 1;
            if self.placements > solidcraft_doc::MAX_PLACEMENTS {
                return Err(IoError::Invalid("the design has more placements than a STEP assembly can hold".into()));
            }
            path.push(o.id);
            let placement = step_placement(&self.doc.posed_local(path, o));
            let kept = self.content(o.component, path, depth + 1)?;
            path.pop();
            if kept.bodies.is_empty() && kept.curves.is_empty() && kept.children.is_empty() {
                continue;
            }
            let child = self.product(o.component, kept);
            let filed = self.weld_components.contains(&o.component);
            let folders = if filed { self.doc.group_path(o.parent, "components", &o.id.to_string()) } else { Vec::new() };
            children.push((folders.into(), (child, placement, step_occurrence_name(self.doc, o, self.instance_suffix))));
        }
        let (bodies, children) = self.in_folders(bodies, children);
        Ok(ChosenContent { bodies, curves, children })
    }

    /// The `bodies` and `children` of a placement that are in no folder, with a child for each folder the
    /// others are in, the folders in it made the same way.
    fn in_folders(&mut self, bodies: Filed<usize>, children: Filed<Child>) -> (Vec<usize>, Vec<Child>) {
        let (mut own, mut kept) = (Vec::new(), Vec::new());
        let mut folders: std::collections::BTreeMap<String, (Filed<usize>, Filed<Child>)> = std::collections::BTreeMap::new();
        for (mut path, body) in bodies {
            match path.pop_front() {
                Some(name) => folders.entry(name).or_default().0.push((path, body)),
                None => own.push(body),
            }
        }
        for (mut path, child) in children {
            match path.pop_front() {
                Some(name) => folders.entry(name).or_default().1.push((path, child)),
                None => kept.push(child),
            }
        }
        for (name, (bodies, children)) in folders {
            let (bodies, children) = self.in_folders(bodies, children);
            let folder = self.folder(name.clone(), bodies, children);
            kept.push((folder, solidcraft_doc::IDENTITY, name));
        }
        (own, kept)
    }

    /// The product for the folder `name` holding `bodies` and `children`, one already made where it is the same.
    fn folder(&mut self, name: String, bodies: Vec<usize>, children: Vec<Child>) -> usize {
        let key = (name.clone(), bodies, child_keys(&children));
        if let Some(made) = self.made_folders.get(&key) {
            return *made;
        }
        let at = self.products.len();
        let bodies = key.1.iter().filter_map(|i| chosen_tree_body(self.local, self.framed, *i)).collect();
        self.products.push(solidcraft_kernel::ExportProduct { name, part_number: String::new(), revision: String::new(), bodies, children });
        self.sets.push(Vec::new());
        self.made_folders.insert(key, at);
        at
    }

    /// The curves a product keeps, as the writer takes them.
    fn curve_sets(&self, kept: &[usize]) -> Vec<CurveSet> {
        kept.iter().filter_map(|i| self.curves.sets.get(*i).cloned()).collect()
    }

    /// The product for `component` keeping `content`: one already made with the same content,
    /// else a new one with the component's name.
    fn product(&mut self, component: u64, ChosenContent { bodies, curves, children }: ChosenContent) -> usize {
        let key = (component, bodies.clone(), curves, child_keys(&children));
        if let Some(made) = self.made.get(&key) {
            return *made;
        }
        let sets = self.curve_sets(&key.2);
        let at = self.products.len();
        let name = self.names.get(&component).map(|n| n.to_string()).unwrap_or_default();
        // The component's part number and revision, as the whole design's export writes them.
        let meta = self.doc.components.iter().find(|c| c.id == component).map(|c| &c.metadata);
        let part_number = meta.and_then(|m| m.part_number()).unwrap_or_default().into();
        let revision = meta.and_then(|m| m.revision()).unwrap_or_default().into();
        let bodies = bodies.iter().filter_map(|i| chosen_tree_body(self.local, self.framed, *i)).collect();
        self.products.push(solidcraft_kernel::ExportProduct { name, part_number, revision, bodies, children });
        self.sets.push(sets);
        self.made.insert(key, at);
        at
    }
}

/// `children` as a product's key holds them.
fn child_keys(children: &[Child]) -> Vec<ChildKey> {
    children.iter().map(|(at, m, name)| (*at, mat_bits(m), name.clone())).collect()
}

/// A placement's numbers as bits, so two placements that are the same number for number are
/// one key.
fn mat_bits(m: &solidcraft_doc::Mat) -> [u64; 16] {
    let mut bits = [0; 16];
    for (slot, x) in bits.iter_mut().zip(m.iter().flatten()) {
        *slot = x.to_bits();
    }
    bits
}

/// An occurrence's placement as the STEP writer takes it: its rotation made exact
/// ([`solidcraft_doc::nearest_rotation`]) and its translation kept. The document takes a
/// rotation within [`solidcraft_doc::ROTATION_TOLERANCE`] of one (a design file's entries written
/// to a few decimals), the writer only one within float noise. An exact rotation is kept as it is.
fn step_placement(m: &solidcraft_doc::Mat) -> solidcraft_doc::Mat {
    let mut turn = *m;
    turn[3] = [0.0, 0.0, 0.0, 1.0];
    match solidcraft_doc::nearest_rotation(&turn) {
        Some(mut exact) => {
            exact[3] = m[3];
            exact
        }
        None => *m,
    }
}

/// The products that the posed occurrences of a design need for themselves in a STEP assembly.
struct Posed<'d> {
    doc: &'d Document,
    /// The product every occurrence of a component shares, by component.
    index: &'d std::collections::HashMap<u64, usize>,
    /// The occurrences placed in each component.
    children: std::collections::HashMap<u64, Vec<&'d solidcraft_doc::Occurrence>>,
    /// The occurrences that have poses, each with the inner occurrences it has them for.
    poses: std::collections::HashMap<u64, std::collections::HashSet<u64>>,
    /// The occurrences a pose says its copy is under (`PlacedPose::through`).
    under: std::collections::HashSet<u64>,
    /// Whether a component holds, at any depth, an occurrence a posed occurrence has a pose
    /// for: found once for each pair.
    holds: std::collections::HashMap<(u64, u64), bool>,
    /// Whether exported occurrence names keep their `:n` instance suffix.
    instance_suffix: bool,
    /// The product made for a component below the occurrences of a path that decide how it
    /// is arranged there.
    made: std::collections::HashMap<(u64, Vec<u64>), usize>,
}

impl<'d> Posed<'d> {
    /// What `doc`'s poses say, looked up once: the occurrences that have poses, with the inner
    /// occurrences they are for, and the occurrences a copy is under. The occurrences by parent are
    /// listed only when there is a pose, so a design without one pays for no more than this.
    fn of(doc: &'d Document, index: &'d std::collections::HashMap<u64, usize>, instance_suffix: bool) -> Self {
        let mut poses: std::collections::HashMap<u64, std::collections::HashSet<u64>> = std::collections::HashMap::new();
        let mut under = std::collections::HashSet::new();
        for pose in &doc.assembly.poses {
            poses.entry(pose.occurrence).or_default().insert(pose.inner);
            under.extend(pose.through.iter().copied());
        }
        let mut children: std::collections::HashMap<u64, Vec<&solidcraft_doc::Occurrence>> = std::collections::HashMap::new();
        if !poses.is_empty() {
            for o in &doc.occurrences {
                children.entry(o.parent).or_default().push(o);
            }
        }
        Posed { doc, index, children, poses, under, holds: Default::default(), instance_suffix, made: Default::default() }
    }

    /// Whether `component` holds, at any depth, an occurrence that `posed` has a pose for.
    /// `depth` ends a walk of occurrences that lead back to themselves, and is no part of what
    /// is remembered. It cuts an answer short only where a component lies `MAX_PLACEMENT_DEPTH`
    /// levels below `component`, so deeper than that below the design, and
    /// `step_export_products` refuses an assembly that deep: no file is written from a cut
    /// answer. Remembered for each depth, what one level of [`Self::product`] found below it
    /// would be looked for again at the next level.
    fn holds(&mut self, component: u64, posed: u64, depth: usize) -> bool {
        if let Some(known) = self.holds.get(&(component, posed)) {
            return *known;
        }
        let inner: Vec<(u64, u64)> = self.children.get(&component).into_iter().flatten().map(|x| (x.id, x.component)).collect();
        let has = |poses: &Self, id: u64| poses.poses.get(&posed).is_some_and(|mine| mine.contains(&id));
        let found =
            depth < solidcraft_doc::MAX_PLACEMENT_DEPTH && inner.iter().any(|(id, below)| has(self, *id) || self.holds(*below, posed, depth + 1));
        self.holds.insert((component, posed), found);
        found
    }

    /// The product for `component` at the end of `path`: occurrence ids from the outermost
    /// posed occurrence above it down to the occurrence that shows it. The product every
    /// occurrence shares when no occurrence of the path has a pose inside it, else one of its
    /// own with its children where the world shows them along that path
    /// ([`Document::posed_local`]), made once for the occurrences of the path that decide that.
    fn product<'a>(&mut self, products: &mut Vec<solidcraft_kernel::ExportProduct<'a>>, component: u64, path: &[u64], depth: usize) -> Result<usize> {
        let lost = || IoError::Invalid("the design's occurrences do not lead from one to the next".into());
        let shared = *self.index.get(&component).ok_or_else(lost)?;
        if depth > solidcraft_doc::MAX_PLACEMENT_DEPTH {
            return Ok(shared);
        }
        let posed: Vec<u64> = path.iter().copied().filter(|id| self.poses.contains_key(id)).collect();
        let matter: Vec<u64> = posed.into_iter().filter(|id| self.holds(component, *id, 0)).collect();
        if matter.is_empty() {
            return Ok(shared);
        }
        // What of the path decides the arrangement: the occurrences with poses inside this
        // component, and the ones a pose says its copy is under.
        let key: Vec<u64> = path.iter().copied().filter(|id| matter.contains(id) || self.under.contains(id)).collect();
        if let Some(made) = self.made.get(&(component, key.clone())) {
            return Ok(*made);
        }
        if products.len() >= solidcraft_doc::MAX_PLACEMENTS {
            return Err(IoError::Invalid(
                "the design has more posed arrangements than a STEP assembly can hold: make fewer occurrences flexible".into(),
            ));
        }
        let (name, bodies, part_number, revision) = {
            let plain = products.get(shared).ok_or_else(lost)?;
            let of =
                matter.first().and_then(|posed| self.doc.occurrences.iter().find(|o| o.id == *posed)).map(|o| o.name.as_str()).unwrap_or_default();
            let bodies = plain.bodies.iter().map(|b| solidcraft_kernel::ExportBody { name: b.name.clone(), body: b.body, color: b.color }).collect();
            (format!("{} ({of})", plain.name), bodies, plain.part_number.clone(), plain.revision.clone())
        };
        let at = products.len();
        products.push(solidcraft_kernel::ExportProduct { part_number, revision, name, bodies, children: Vec::new() });
        self.made.insert((component, key), at);
        let inner: Vec<&'d solidcraft_doc::Occurrence> = self.children.get(&component).cloned().unwrap_or_default();
        let mut children = Vec::with_capacity(inner.len());
        let mut below = path.to_vec();
        for x in inner {
            below.push(x.id);
            let local = self.doc.posed_local(&below, x);
            let child = self.product(products, x.component, &below, depth + 1)?;
            below.pop();
            children.push((child, step_placement(&local), step_occurrence_name(self.doc, x, self.instance_suffix)));
        }
        if let Some(product) = products.get_mut(at) {
            product.children = children;
        }
        Ok(at)
    }
}

/// Whether the bytes are an AutoCAD DWG: every DWG starts with its version (`AC1032`),
/// whatever the file is called (#9328).
pub(crate) fn is_dwg(bytes: &[u8]) -> bool {
    bytes.starts_with(b"AC1")
}

/// The bytes of a UTF-8 text file without the byte order mark an editor may have put in front.
pub(crate) fn without_byte_order_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Read a design file's bytes.
pub fn read_design(bytes: &[u8]) -> Result<Document> {
    let _span = solidcraft_profile::span("io", "read_design");
    limits::check(limits::Kind::Design, bytes.len() as u64).map_err(|e| IoError::Invalid(format!("design {e}")))?;
    if is_design_container(bytes) {
        return design::read(bytes);
    }
    if is_dwg(bytes) {
        return Err(IoError::Invalid(
            "this is a DWG file, which SolidCraft can't read: export the model as STEP and open that, or the drawing as DXF and use Insert DXF in a sketch".into(),
        ));
    }
    // A .json design saved by an editor that writes a byte order mark (Windows Notepad) opens as it
    // would without it; the mark is not part of the JSON.
    let bytes = without_byte_order_mark(bytes);
    let s = std::str::from_utf8(bytes).map_err(|_| IoError::NotADesign("design file is not UTF-8 JSON".into()))?;
    // Only a file that isn't a design pays for asking whether it is a drawing.
    Document::from_json(s).map_err(|e| match file_kind(bytes) {
        Ok(FileKind::Drawing) => IoError::Invalid(crate::design::DRAWING_NOT_A_DESIGN.into()),
        _ if !starts_as_json_object(s) => IoError::NotADesign(e.to_string()),
        _ => e.into(),
    })
}

/// Whether text begins as a JSON object does: a brace, then a key, the closing brace or the end.
/// A design cut short or damaged further on still does; a web page or an RTF document does not.
fn starts_as_json_object(text: &str) -> bool {
    text.trim_start().strip_prefix('{').is_some_and(|rest| matches!(rest.trim_start().chars().next(), None | Some('"' | '}')))
}

/// A design an importer plugin wrote from a file the user chose. It is already in memory, so the
/// limits for opening a design file (Preferences › General › Largest file to open) don't apply:
/// opening a big file the user picked is never refused for its size.
pub fn read_imported_design(bytes: &[u8]) -> Result<Document> {
    limits::reading_back(|| read_design(bytes))
}

/// What a refused JSON save says, so a caller can offer a container instead.
pub const JSON_CANT_CARRY: &str = "a .json design can't carry";

/// Plain JSON design file bytes. A design that holds binary data (plugin files) can't be one:
/// that data is kept only in a container, as its own parts, never as text. Saving such a design as
/// JSON is refused, naming what it holds, rather than leaving the data out.
pub fn write_design(doc: &Document) -> Result<Vec<u8>> {
    if let Some(why) = json_refusal(doc) {
        return Err(IoError::Invalid(why));
    }
    design::reopens(doc.to_json_checked()?.into_bytes())
}

/// Why `doc` can't be saved as plain JSON, if it can't: it holds binary data. It depends only on
/// the design, so a window can refuse before it starts a save.
pub fn json_refusal(doc: &Document) -> Option<String> {
    let binary = doc.binary_data();
    (!binary.is_empty()).then(|| format!("this design holds {} that {JSON_CANT_CARRY}: save it as a .{DESIGN_EXT} design", binary.join(" and ")))
}

/// Parse a binary or ASCII STL (used by tests and round-trip checks): triangles.
pub fn read_stl(bytes: &[u8]) -> Result<Vec<[[f32; 3]; 3]>> {
    read_stl_counting(bytes).map(|(tris, _)| tris)
}

/// What [`read_stl_counting`] could not read: facets with a coordinate that is missing, not a
/// number or beyond 1e9 are left out, so are ASCII facets that are not exactly three vertices or that
/// are never ended, and so are the triangles a binary file's header counts that the file does not hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StlLeftOut {
    /// Triangles read but unusable: a missing, non-finite or out-of-range coordinate (ASCII: also
    /// a facet that is not exactly three vertices, or that is never ended: another starts, or the
    /// file ends, before its `endfacet`).
    pub unusable: usize,
    /// Triangles a binary header counts that the file ends before.
    pub missing: usize,
}

impl StlLeftOut {
    /// The warnings an import shows for what was left out (none when nothing was).
    pub fn warnings(self) -> Vec<String> {
        let mut out = Vec::new();
        if self.unusable > 0 {
            out.push(format!(
                "{} STL triangle(s) were left out: a coordinate is missing, not a number or out of range, or the facet is not three vertices or is never ended",
                self.unusable
            ));
        }
        if self.missing > 0 {
            out.push(format!("the STL ends early: its header counts {} more triangle(s) than the file holds, and they are missing", self.missing));
        }
        out
    }
}

/// [`read_stl`], with a count of the triangles it could not use.
pub fn read_stl_counting(bytes: &[u8]) -> Result<(Vec<[[f32; 3]; 3]>, StlLeftOut)> {
    let mut left_out = StlLeftOut::default();
    // Binary when the size matches the triangle count in the header (some binary files start
    // with "solid" too); ASCII when the text has facets.
    let count = bytes.get(80..84).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let binary_size = count.is_some_and(|n| bytes.len() == 84 + n.saturating_mul(50));
    // A text file saved as UTF-16 (Notepad's "Unicode", a PowerShell redirect) starts with its byte
    // order mark: read it as the text it is.
    if !binary_size && (bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF])) {
        let big = bytes.starts_with(&[0xFE, 0xFF]);
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) });
        let text: String = char::decode_utf16(units).map(|c| c.unwrap_or('\u{FFFD}')).collect();
        // Only text that says it is an STL: a binary header may start with the same two bytes, and
        // spell `solid` after them.
        if text.trim_start().get(..5).is_some_and(|word| word.eq_ignore_ascii_case("solid")) && has_facet_line(text.as_bytes()) {
            return read_stl_counting(text.as_bytes());
        }
    }
    // A text file saved as "UTF-8 with BOM" (Windows Notepad) starts with the byte order mark,
    // which is not whitespace (#33776). The binary test above reads the file as it is.
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let head = String::from_utf8_lossy(text.get(..text.len().min(512)).unwrap_or_default()).to_string();
    // Keywords are lower case in the format and some writers use capitals (`SOLID`, `FACET NORMAL`).
    // A line that starts with `facet` is what makes it text: a binary header may say `solid facet`.
    let ascii = !binary_size && head.trim_start().get(..5).is_some_and(|word| word.eq_ignore_ascii_case("solid")) && has_facet_line(text);
    let mut tris = Vec::new();
    let ok = |v: &[f32; 3]| v.iter().all(|x| x.is_finite() && x.abs() < 1e9);
    if ascii {
        let s = String::from_utf8_lossy(text);
        let mut cur: Vec<[f32; 3]> = Vec::new();
        // A facet has started and its `endfacet` has not come: whether or not its vertices could be read.
        let mut open = false;
        for l in text_lines(&s) {
            let mut it = l.split_whitespace();
            match it.next().map(stl_keyword) {
                Some("vertex") => {
                    let v: Vec<f32> = it.filter_map(|x| x.parse().ok()).collect();
                    if let [x, y, z] = v[..] {
                        cur.push([x, y, z]);
                    }
                }
                // Each facet takes exactly its three vertices (a bad vertex drops the facet).
                Some("endfacet") => {
                    match cur[..] {
                        [a, b, c] if [a, b, c].iter().all(ok) => tris.push([a, b, c]),
                        _ => left_out.unusable += 1,
                    }
                    cur.clear();
                    open = false;
                }
                // A facet that starts again before it ended has lost its end and is left out; its
                // vertices stay in `cur`, so the facet that follows is left out with it, as the
                // reader has always read it (no triangle of a saved import changes).
                Some("facet") => {
                    if open {
                        left_out.unusable += 1;
                    }
                    open = true;
                }
                _ => {}
            }
            if tris.len() > MAX_STL_TRIANGLES {
                return Err(IoError::Invalid(format!("STL with more than {MAX_STL_TRIANGLES} triangles")));
            }
        }
        // The file ends inside a facet.
        if open {
            left_out.unusable += 1;
        }
        return Ok((tris, left_out));
    }
    let n = count.ok_or_else(|| {
        IoError::Invalid(format!(
            "the file is {} byte(s), too short for an STL: a binary STL has an 84 byte header, and an ASCII one starts with `solid` and holds `facet` lines",
            bytes.len()
        ))
    })?;
    // A wrong count in the header (some writers leave 0): use the triangles that are there.
    let room = bytes.len().saturating_sub(84) / 50;
    if n > room {
        left_out.missing = n - room;
    }
    let n = if n == 0 || n > room { room } else { n };
    if n == 0 {
        return Err(IoError::Invalid("STL has no triangles".into()));
    }
    if n > MAX_STL_TRIANGLES {
        return Err(IoError::Invalid(format!("STL with {n} triangles (limit {MAX_STL_TRIANGLES})")));
    }
    let f = |o: usize| bytes.get(o..o + 4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(f32::NAN);
    tris.reserve(n);
    for i in 0..n {
        // The facet normal (first 12 bytes) is ignored: winding gives the orientation.
        let o = 84 + i * 50 + 12;
        let v = |k: usize| [f(o + k * 12), f(o + k * 12 + 4), f(o + k * 12 + 8)];
        let t = [v(0), v(1), v(2)];
        if t.iter().all(ok) {
            tris.push(t);
        } else {
            left_out.unusable += 1;
        }
    }
    Ok((tris, left_out))
}

/// Whether some line of `text` starts with the word `facet`, in any case.
fn has_facet_line(text: &[u8]) -> bool {
    text.split(|b| matches!(b, b'\n' | b'\r')).any(|line| {
        let line = line.trim_ascii_start();
        line.get(..5).is_some_and(|word| word.eq_ignore_ascii_case(b"facet")) && line.get(5).is_none_or(u8::is_ascii_whitespace)
    })
}

/// An ASCII STL's keyword in the lower case the format writes it, whatever case the file uses.
fn stl_keyword(word: &str) -> &str {
    ["facet", "vertex", "endfacet"].into_iter().find(|keyword| word.eq_ignore_ascii_case(keyword)).unwrap_or(word)
}

/// Most triangles we read from one STL file.
pub const MAX_STL_TRIANGLES: usize = 20_000_000;

/// `secs` since 1970 as (year, month, day, hour, minute, second) in UTC: crash reports' stamps and
/// sheet PDFs' dates.
pub fn civil(secs: u64) -> (i64, i64, i64, u64, u64, u64) {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Tests: the name of a body that [`body_mesh`] fails on, as a body the kernel cannot tessellate does.
#[cfg(test)]
mod test_unmeshable {
    static NAME: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

    pub(super) fn set(name: Option<&str>) {
        if let Ok(mut n) = NAME.lock() {
            *n = name.map(str::to_string);
        }
    }

    pub(super) fn is(name: &str) -> bool {
        NAME.lock().is_ok_and(|n| n.as_deref() == Some(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use solidcraft_doc::{FeatureKind, Model, Operation, point_expr};

    #[test]
    fn blend_editable_cages_preserve_units_faces_creases_and_multiple_objects() {
        use solidcraft_feature_forms::{EdgeCrease, VertexCrease, primitives::Parameters};
        let mut cage = Parameters { segments: [1; 3], dimensions: [4., 6., 8.], ..Default::default() }.build().unwrap();
        let edge = [cage.faces[0][0], cage.faces[0][1]];
        cage.edge_creases.push(EdgeCrease { edge, sharpness: 2.5 });
        cage.vertex_creases.push(VertexCrease { vertex: 2, sharpness: 5.625 });
        let objects = vec![
            blend::Object { name: "Cage with creases".into(), cage: cage.clone(), levels: 3 },
            blend::Object { name: "Second".into(), cage, levels: 1 },
        ];
        let bytes = blend::write(&objects).unwrap();
        let check = |bytes: &[u8]| {
            let result = blend::read(bytes).unwrap();
            assert!(result.rejected.is_empty(), "{:?}", result.rejected);
            assert_eq!(result.objects.len(), 2);
            for (actual, expected) in result.objects.iter().zip(&objects) {
                assert_eq!(actual.name, expected.name);
                assert_eq!(actual.levels, expected.levels);
                assert_eq!(actual.cage.faces, expected.cage.faces);
                assert!(actual.cage.points.iter().zip(&expected.cage.points).all(|(a, b)| a.dist(*b) < 1e-5));
                assert!((actual.cage.edge_creases[0].sharpness - 2.5).abs() < 1e-5);
                assert!((actual.cage.vertex_creases[0].sharpness - 5.625).abs() < 1e-5);
            }
        };
        check(&bytes);
        let mut compressed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut compressed, &bytes).unwrap();
        check(&compressed.finish().unwrap());
        // The same SDNA/payload is legal in the classic 64-bit little-endian
        // container, whose block header has a different field order and width.
        let mut classic = b"BLENDER-v502".to_vec();
        let mut at = 17;
        while at < bytes.len() {
            let h = &bytes[at..at + 32];
            let n = u64::from_le_bytes(h[16..24].try_into().unwrap()) as usize;
            classic.extend(&h[..4]);
            classic.extend((n as u32).to_le_bytes());
            classic.extend(&h[8..16]);
            classic.extend(&h[4..8]);
            classic.extend(&h[24..28]);
            classic.extend(&bytes[at + 32..at + 32 + n]);
            at += 32 + n;
        }
        check(&classic);
    }

    #[test]
    fn blend_hostile_headers_layouts_pointers_and_truncation_are_errors() {
        let cage = solidcraft_feature_forms::primitives::Parameters { segments: [1; 3], ..Default::default() }.build().unwrap();
        let bytes = blend::write(&[blend::Object { name: "Hostile reference".into(), cage, levels: 2 }]).unwrap();
        for n in (0..bytes.len()).step_by(37) {
            assert!(blend::read(&bytes[..n]).is_err(), "truncated at {n}");
        }
        for n in [0usize, 7, 9, 16, 21, 33, 41] {
            let mut altered = bytes.clone();
            altered[n] = 255;
            let _ = blend::read(&altered);
        }
        assert!(blend::write(&[]).is_err());
        // Pseudorandom bounded mutation exercises unchecked offsets and SDNA
        // array counts in the normal test process, including overflow paths.
        let mut state = 17u64;
        for _ in 0..300 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let mut altered = bytes.clone();
            let n = state as usize % altered.len();
            altered[n] ^= (state >> 32) as u8;
            let _ = blend::read(&altered);
        }
    }

    /// What a flattened import treats as a placeholder: what `generic_name` gives up on, an
    /// exporting translator's own names and a library model's bare number; a part's name is kept.
    #[test]
    fn placeholder_names_are_the_ones_that_say_nothing_about_the_part() {
        for n in ["", "  ", "Body1", "Solid 2", "Open CASCADE STEP translator 7.5 2.51.1.1.1", "open cascade step translator 6.8 1.1", "7417113264"] {
            assert!(placeholder_name(n), "{n:?}");
        }
        for n in ["Terminal", "R63ARK FPV", "SM08B-GHS-TB", "Mid_Body", "0603 capacitor"] {
            assert!(!placeholder_name(n), "{n:?}");
        }
    }

    #[test]
    fn translator_names_are_labels_not_any_name_with_those_words() {
        for n in ["Open CASCADE STEP translator 7.8 1", "open cascade step translator 6.8 1.1", "Open CASCADE STEP translator", "=>[0:1:1:2]"] {
            assert!(translator_name(n), "{n:?}");
        }
        for n in [
            "Two-step processor housing",
            "Two step processor housing",
            "3-step translator bracket",
            "Footstep translator 2",
            "Two step processor 2 housing",
        ] {
            assert!(!translator_name(n), "{n:?}");
        }
    }

    fn model() -> (Document, Model) {
        let mut doc = Document::new("t");
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "10".into(),
                width: "20".into(),
                height: "30".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        (doc, m)
    }

    /// A binary STL of a cube's triangles.
    fn cube_stl(flip: &[usize], header: &[u8], count: Option<u32>, normals: [f32; 3]) -> Vec<u8> {
        let c = |i: usize| [(i & 1) as f32 * 10.0, ((i >> 1) & 1) as f32 * 10.0, ((i >> 2) & 1) as f32 * 10.0];
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut tris = Vec::new();
        for q in quads {
            tris.push([c(q[0]), c(q[1]), c(q[2])]);
            tris.push([c(q[0]), c(q[2]), c(q[3])]);
        }
        for &k in flip {
            tris[k].swap(1, 2);
        }
        let mut b = header.to_vec();
        b.resize(80, b' ');
        b.extend(count.unwrap_or(tris.len() as u32).to_le_bytes());
        for t in &tris {
            for x in normals.iter().chain(t.iter().flatten()) {
                b.extend(x.to_le_bytes());
            }
            b.extend([0, 0]);
        }
        b
    }

    fn mesh_volume(bytes: &[u8]) -> f64 {
        let f = mesh_import_feature(bytes, "x.stl").unwrap();
        let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = f.kind else { panic!() };
        let m = &meshes[0];
        let pos: Vec<Vec3> = m.positions.chunks(3).map(|c| Vec3::new(c[0], c[1], c[2])).collect();
        let tris: Vec<[u32; 3]> = m.triangles.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        solidcraft_kernel::measure(&solidcraft_kernel::mesh_body(&pos, &tris).unwrap()).unwrap().volume
    }

    /// A unit scales an STL's coordinates to millimetres once, as it is read (an inch cube of 10 is
    /// 254 mm across); the feature keeps nothing of the unit. A bad unit, a unit on a file that
    /// states its own, and a size beyond the limits are refused.
    #[test]
    fn stl_unit_scales_the_mesh_as_it_is_read() {
        let stl = cube_stl(&[], b"solid exported by something", None, [0.0; 3]);
        let volume = |mm: f64| {
            let f = mesh_import_feature_in(&stl, "x.stl", mm).unwrap();
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = f.kind else { panic!() };
            let m = &meshes[0];
            let pos: Vec<Vec3> = m.positions.chunks(3).map(|c| Vec3::new(c[0], c[1], c[2])).collect();
            let tris: Vec<[u32; 3]> = m.triangles.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
            solidcraft_kernel::measure(&solidcraft_kernel::mesh_body(&pos, &tris).unwrap()).unwrap().volume
        };
        assert!((volume(1.0) - 1000.0).abs() < 1e-6);
        assert!((volume(25.4) - 1000.0 * 25.4f64.det_powi(3)).abs() < 1e-3 * 25.4f64.det_powi(3));
        assert!(mesh_import_feature_in(&stl, "x.stl", 0.0).is_err());
        assert!(mesh_import_feature_in(&stl, "x.stl", f64::NAN).is_err());
        assert!(mesh_import_feature_in(&stl, "x.stl", 1e12).is_err());
        assert!(mesh_import_feature_in(&stl, "x.3mf", 25.4).is_err());
        assert!(mesh_import_feature_in(&stl, "x.glb", 25.4).is_err());
    }

    /// An STL's reply says what it left out, as an OBJ's and a PLY's do: triangles with a
    /// coordinate that is not a number or is beyond 1e9, an ASCII facet with an unreadable vertex
    /// or cut short, and the triangles a binary header counts that the file ends before. A header
    /// count of 0 (some writers leave it so) claims nothing.
    #[test]
    fn stl_import_says_which_triangles_it_left_out() {
        let warnings = |bytes: &[u8]| mesh_import_feature(bytes, "x.stl").unwrap().warnings;
        let clean = cube_stl(&[], b"", None, [0.0; 3]);
        assert!(warnings(&clean).is_empty());
        assert!(warnings(&cube_stl(&[], b"", Some(0), [0.0; 3])).is_empty(), "a header count of 0 claims nothing");
        // Triangle 0 has a NaN x, triangle 1 a coordinate of 1e10: facet bytes start 84 + 50 * k,
        // after the 12 bytes of its normal.
        let mut bad = clean.clone();
        bad[96..100].copy_from_slice(&f32::NAN.to_le_bytes());
        bad[146..150].copy_from_slice(&1e10_f32.to_le_bytes());
        let w = warnings(&bad);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("2 STL triangle(s)"), "{w:?}");
        assert_eq!(read_stl(&bad).unwrap().len(), 10);
        // A header that counts 12 over a file that holds 10.
        let w = warnings(&clean[..84 + 10 * 50]);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("counts 2 more triangle(s)"), "{w:?}");
        // ASCII: a vertex that is not a number, and a facet the file ends inside.
        let facet = |last: &str| format!("facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex {last}\n endloop\nendfacet\n");
        let text = format!("solid t\n{}{}{}facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n", facet("0 1 0"), facet("1 1 0"), facet("0 1 x"));
        let w = warnings(text.as_bytes());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("2 STL triangle(s)"), "{w:?}");
        assert_eq!(read_stl(text.as_bytes()).unwrap().len(), 2);
        // A facet that starts before the previous one ended runs into it: both are left out and
        // neither is imported, as the reader always read it (the good facet before it stays).
        let run_on = format!("solid t\n{}facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n{}", facet("0 1 0"), facet("0 1 0"));
        let w = warnings(run_on.as_bytes());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("2 STL triangle(s)"), "{w:?}");
        assert_eq!(read_stl(run_on.as_bytes()).unwrap().len(), 1, "the run-on facets import nothing");
    }

    /// A facet whose vertex lines cannot be read is still a facet that was started: a file that ends inside
    /// it, or starts the next one before it ended, left one out, and the warning says so. The facet that
    /// follows imports as before.
    #[test]
    fn an_ascii_facet_with_no_readable_vertex_that_is_never_ended_is_counted() {
        let warnings = |bytes: &[u8]| mesh_import_feature(bytes, "x.stl").unwrap().warnings;
        let facet = |last: &str| format!("facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex {last}\n endloop\nendfacet\n");
        // The file ends right after `outer loop`.
        let cut = format!("solid t\n{}facet normal 0 0 1\n outer loop\n", facet("0 1 0"));
        let w = warnings(cut.as_bytes());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("1 STL triangle(s)"), "{w:?}");
        assert_eq!(read_stl(cut.as_bytes()).unwrap().len(), 1);
    }

    #[test]
    fn an_ascii_facet_whose_vertices_cannot_be_read_is_counted_when_the_next_one_starts() {
        let warnings = |bytes: &[u8]| mesh_import_feature(bytes, "x.stl").unwrap().warnings;
        let facet = |last: &str| format!("facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex {last}\n endloop\nendfacet\n");
        let unread = format!("solid t\nfacet normal 0 0 1\n outer loop\n  vertex a b c\n{}", facet("0 1 0"));
        let w = warnings(unread.as_bytes());
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("1 STL triangle(s)"), "{w:?}");
        assert_eq!(read_stl(unread.as_bytes()).unwrap().len(), 1, "the facet after it imports as before");
    }

    /// Uppercase and mixed-case ASCII STL facets (`FACET NORMAL`, `Facet Normal`) count truncated,
    /// unreadable-vertex, and run-on facets into `StlLeftOut::unusable` identically to lowercase,
    /// while complete uppercase facets report no left-out triangles.
    #[test]
    fn uppercase_and_mixed_case_ascii_stl_facets_are_accounted_like_lowercase() {
        let facet = |last: &str| format!("facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex {last}\n endloop\nendfacet\n");
        let clean = format!("solid t\n{}{}endsolid t\n", facet("0 1 0"), facet("1 1 0"));
        let cut = format!("solid t\n{}facet normal 0 0 1\n outer loop\n", facet("0 1 0"));
        let unread = format!("solid t\nfacet normal 0 0 1\n outer loop\n  vertex a b c\n{}", facet("0 1 0"));
        let run_on = format!("solid t\n{}facet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n{}", facet("0 1 0"), facet("0 1 0"));

        for (label, lower, want_tris, want_unusable) in
            [("clean", clean, 2, 0), ("cut", cut, 1, 1), ("unread", unread, 1, 1), ("run_on", run_on, 1, 2)]
        {
            let (lower_tris, lower_left_out) = read_stl_counting(lower.as_bytes()).unwrap();
            assert_eq!(lower_tris.len(), want_tris, "{label} lower tris");
            assert_eq!(lower_left_out, StlLeftOut { unusable: want_unusable, missing: 0 }, "{label} lower left_out");
            let lower_warnings = mesh_import_feature(lower.as_bytes(), "x.stl").unwrap().warnings;

            let upper = lower.to_uppercase();
            let mixed = lower
                .replace("solid", "Solid")
                .replace("facet normal", "Facet Normal")
                .replace("outer loop", "Outer Loop")
                .replace("vertex", "Vertex")
                .replace("endloop", "EndLoop")
                .replace("endfacet", "EndFacet");

            for (case, text) in [("upper", upper), ("mixed", mixed)] {
                let (tris, left_out) = read_stl_counting(text.as_bytes()).unwrap();
                assert_eq!(tris, lower_tris, "{label} {case} tris");
                assert_eq!(left_out, lower_left_out, "{label} {case} left_out");
                let warnings = mesh_import_feature(text.as_bytes(), "x.stl").unwrap().warnings;
                assert_eq!(warnings, lower_warnings, "{label} {case} warnings");
                if want_unusable == 0 {
                    assert!(warnings.is_empty(), "{label} {case}: {warnings:?}");
                } else {
                    assert_eq!(warnings.len(), 1, "{label} {case}: {warnings:?}");
                    assert!(warnings[0].starts_with(&format!("{want_unusable} STL triangle(s) were left out")), "{label} {case}: {warnings:?}");
                }
            }
        }
    }

    /// The warning names every reason a triangle is left out, not only the coordinates.
    #[test]
    fn the_stl_warning_names_a_facet_that_is_not_three_vertices_or_is_never_ended() {
        let left_out = StlLeftOut { unusable: 2, missing: 0 };
        let w = left_out.warnings();
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("2 STL triangle(s) were left out") && w[0].contains("not three vertices or is never ended"), "{w:?}");
    }

    /// A mesh past the coordinate limit at its unit is refused with the limit, how far the file
    /// reaches (in its own numbers and in millimetres) and the units that fit, not only "out of
    /// range" (#34250). The same file imports in millimetres.
    #[test]
    fn mesh_out_of_range_at_a_unit_names_the_limit_the_reach_and_the_units_that_fit() {
        let obj = b"o part\nv 4000000 0 0\nv 4000010 0 0\nv 4000000 10 0\nv 4000000 0 10\nf 1 3 2\nf 1 2 4\nf 1 4 3\nf 2 3 4\n";
        let Err(e) = mesh_import_feature_in(obj, "far.obj", 1000.0) else { panic!("a reach of 4e9 mm imported") };
        assert_eq!(
            e.to_string(),
            "mesh `part` reaches 4000010 from the origin, which at m is 4000010000 mm, past the limit of 1000000000 mm; units that fit: mm, cm, in"
        );
        let Err(e) = mesh_import_feature_in(b"o big\nv 2e9 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\n", "big.obj", 10.0) else { panic!() };
        assert!(e.to_string().ends_with("no unit brings it within the limit; move it nearer the origin in the file"), "{e}");
        assert!(mesh_import_feature_in(obj, "far.obj", 1.0).is_ok());
        assert!(mesh_import_feature_in(obj, "far.obj", 25.4).is_ok());
        // A reach a hair past the limit prints past it, not rounded down to the limit itself:
        // 1000000.0001 m is 1000000000.0999999 mm in f64, shown with the one decimal it needs.
        let hair = b"o hair\nv 1000000.0001 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 3\n";
        let Err(e) = mesh_import_feature_in(hair, "hair.obj", 1000.0) else { panic!("a reach past 1e9 mm imported") };
        assert_eq!(
            e.to_string(),
            "mesh `hair` reaches 1000000.0001 from the origin, which at m is 1000000000.1 mm, past the limit of 1000000000 mm; units that fit: mm, cm, in, ft"
        );
    }

    /// An STL holding `triangles` as a binary file.
    fn stl_of(triangles: &[[[f32; 3]; 3]]) -> Vec<u8> {
        let mut bytes = vec![0u8; 80];
        bytes.extend((triangles.len() as u32).to_le_bytes());
        for triangle in triangles {
            bytes.extend([0u8; 12]);
            for vertex in triangle {
                for coordinate in vertex {
                    bytes.extend(coordinate.to_le_bytes());
                }
            }
            bytes.extend([0u8; 2]);
        }
        bytes
    }

    /// Every stored coordinate is the file's `f32` value widened to `f64` and multiplied by the
    /// unit's millimetres, exactly: no rounding through `f32`, and not scaled twice. The values
    /// are exact in `f32`, so the expected numbers carry no rounding of their own.
    #[test]
    fn stl_coordinates_are_the_widened_value_times_the_unit_exactly() {
        let (a, b, c, d) = ([0.5, -3.75, 1.25], [7.0, 0.25, -2.5], [-1.5, 4.0, 0.125], [2.0, 2.0, 9.5]);
        let triangles = [[a, b, c], [a, c, d], [a, d, b], [b, d, c]];
        let stl = stl_of(&triangles);
        for (unit, mm) in solidcraft_doc::point_cloud::UNITS {
            let feature = mesh_import_feature_in(&stl, "t.stl", mm).unwrap();
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = feature.kind else { panic!() };
            let want: Vec<f64> = triangles.iter().flatten().flatten().map(|v| f64::from(*v) * mm).collect();
            let mesh = &meshes[0];
            assert_eq!(mesh.positions.len(), 4 * 3, "{unit}");
            let actual: Vec<f64> = mesh
                .triangles
                .iter()
                .flat_map(|&vertex| {
                    let first = vertex as usize * 3;
                    mesh.positions[first..first + 3].iter().copied()
                })
                .collect();
            assert_eq!(actual, want, "{unit}");
        }
    }

    /// A PLY with faces, read as a mesh, takes a unit as an STL does: it states none either.
    #[test]
    fn ply_mesh_unit_scales_its_vertices_exactly() {
        let corners = [[0.5f32, -3.75, 1.25], [7.0, 0.25, -2.5], [-1.5, 4.0, 0.125], [2.0, 2.0, 9.5]];
        let mut ply = String::from("ply\nformat ascii 1.0\nelement vertex 4\nproperty float x\nproperty float y\nproperty float z\n");
        ply.push_str("element face 4\nproperty list uchar int vertex_indices\nend_header\n");
        for c in corners {
            ply.push_str(&format!("{} {} {}\n", c[0], c[1], c[2]));
        }
        ply.push_str("3 0 1 2\n3 0 2 3\n3 0 3 1\n3 1 3 2\n");
        let sorted = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v
        };
        for (unit, mm) in solidcraft_doc::point_cloud::UNITS {
            let feature = mesh_import_feature_in(ply.as_bytes(), "t.ply", mm).unwrap();
            let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = feature.kind else { panic!() };
            let want: Vec<f64> = corners.iter().flatten().map(|v| f64::from(*v) * mm).collect();
            assert_eq!(sorted(meshes[0].positions.to_vec()), sorted(want), "{unit}");
        }
    }

    /// STL quirks: a binary header starting with "solid", a zero triangle count, garbage
    /// normals, stray inverted facets and non-finite vertices.
    #[test]
    fn stl_quirks_read_cleanly() {
        let v = mesh_volume(&cube_stl(&[], b"solid exported by something", None, [0.0; 3]));
        assert!((v - 1000.0).abs() < 1e-6, "{v}");
        let v = mesh_volume(&cube_stl(&[], b"x", Some(0), [f32::NAN, 9.0, -7.0]));
        assert!((v - 1000.0).abs() < 1e-6, "{v}");
        let v = mesh_volume(&cube_stl(&[1, 4, 7], b"x", None, [1.0, 0.0, 0.0]));
        assert!((v - 1000.0).abs() < 1e-6, "flipped facets: {v}");
        let mut bad = cube_stl(&[], b"x", None, [0.0; 3]);
        bad[84 + 12..84 + 16].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert_eq!(read_stl(&bad).unwrap().len(), 11);
        // ASCII with a non-UTF-8 name and a facet with a bad vertex.
        let mut ascii = b"solid caf\xe9\n".to_vec();
        ascii.extend(b"facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\n");
        ascii.extend(b"facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex nan 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n");
        assert_eq!(read_stl(&ascii).unwrap().len(), 1);
        // The same text saved with a UTF-8 byte order mark (#33776), and with one before the
        // leading whitespace.
        for bom in [&b"\xEF\xBB\xBF"[..], b"\xEF\xBB\xBF \n"] {
            let marked = [bom, &ascii[..]].concat();
            assert_eq!(read_stl(&marked).unwrap().len(), 1);
        }
        for b in [&b""[..], b"solid", &[0u8; 83], &[0xff; 200], &cube_stl(&[], b"x", Some(u32::MAX), [0.0; 3])[..]] {
            let r = std::panic::catch_unwind(|| read_stl(b).map(|t| t.len()));
            assert!(r.is_ok());
        }
    }

    /// An ASCII STL whose lines end in a carriage return alone, as classic Mac OS wrote them, gives the
    /// triangles it gives with line feeds, and names the same facets as left out.
    #[test]
    fn ascii_stl_with_carriage_return_line_ends_is_read() {
        let lf = "solid t\nfacet normal 0 0 1\n outer loop\n  vertex 0 0 0\n  vertex 1 0 0\n  vertex 0 1 0\n endloop\nendfacet\n\
                  facet normal 0 0 1\n outer loop\n  vertex 0 0 1\n  vertex x 0 1\n  vertex 0 1 1\n endloop\nendfacet\nendsolid t\n";
        let want = read_stl_counting(lf.as_bytes()).unwrap();
        assert_eq!((want.0.len(), want.1), (1, StlLeftOut { unusable: 1, missing: 0 }));
        for end in ["\r\n", "\r"] {
            assert_eq!(read_stl_counting(lf.replace('\n', end).as_bytes()).unwrap(), want, "{end:?}");
        }
    }

    /// An ASCII STL is read whatever case its keywords are in and whether it is saved as UTF-8 or
    /// as UTF-16 (with its byte order mark), and a file too short to be an STL says how long it is.
    #[test]
    fn ascii_stl_in_capitals_or_utf16_is_read() {
        let facet =
            |a: &str, b: &str, c: &str| format!("facet normal 0 0 1\n outer loop\n  vertex {a}\n  vertex {b}\n  vertex {c}\n endloop\nendfacet\n");
        let lower = format!("solid t\n{}{}endsolid t\n", facet("0 0 0", "1 0 0", "0 1 0"), facet("0 0 1", "1 0 1", "0 1 1"));
        let want = read_stl(lower.as_bytes()).unwrap();
        assert_eq!(want.len(), 2);
        // Capitals, and a mixture of the two.
        assert_eq!(read_stl(lower.to_uppercase().as_bytes()).unwrap(), want);
        assert_eq!(read_stl(lower.replace("vertex", "Vertex").replace("solid", "Solid").as_bytes()).unwrap(), want);
        // UTF-16 in both byte orders, as Notepad and PowerShell write it.
        let little: Vec<u8> = [0xFEFF_u16].into_iter().chain(lower.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        let big: Vec<u8> = [0xFEFF_u16].into_iter().chain(lower.encode_utf16()).flat_map(u16::to_be_bytes).collect();
        assert_eq!(read_stl(&little).unwrap(), want);
        assert_eq!(read_stl(&big).unwrap(), want);
        // Through the import, with the volume of the cube it is.
        let mut cube = String::from("SOLID cube\n");
        for t in read_stl(&cube_stl(&[], b"x", None, [0.0; 3])).unwrap() {
            let v = |k: usize| format!("{} {} {}", t[k][0], t[k][1], t[k][2]);
            cube += &facet(&v(0), &v(1), &v(2)).to_uppercase();
        }
        assert!((mesh_volume(cube.as_bytes()) - 1000.0).abs() < 1e-6);
        // A binary file whose header starts with `SOLID`, or with the bytes of a byte order mark, is still binary.
        for header in [&b"SOLID exported by something"[..], b"\xFF\xFEbinary header"] {
            for count in [None, Some(0)] {
                assert!((mesh_volume(&cube_stl(&[], header, count, [0.0; 3])) - 1000.0).abs() < 1e-6);
            }
        }
        // So is one whose header says `solid facet` or starts with a byte order mark and spells `solid`, with a count
        // of 0: only a line that starts with `facet` makes a file text.
        let triangle = |header: &[u8]| {
            let mut file = header.to_vec();
            file.resize(80, 0);
            file.extend([0; 4 + 12]);
            for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
                file.extend(v.iter().flat_map(|x| x.to_le_bytes()));
            }
            file.extend([0; 2]);
            file
        };
        let utf16_solid: Vec<u8> = [0xFEFF_u16].into_iter().chain("solid".encode_utf16()).flat_map(u16::to_le_bytes).collect();
        for header in [&utf16_solid[..], b"SOLID facet normals", b"solid facet normals"] {
            assert_eq!(read_stl(&triangle(header)).unwrap().len(), 1, "{header:?}");
            assert!((mesh_volume(&cube_stl(&[], header, Some(0), [0.0; 3])) - 1000.0).abs() < 1e-6, "{header:?}");
        }
        // The text of a file too short to be an STL says its length.
        for (bytes, length) in
            [(&b""[..], "0 byte(s)"), (&b"solid"[..], "5 byte(s)"), (&b"solid x\nendsolid x\n"[..], "19 byte(s)"), (&utf16_solid[..], "12 byte(s)")]
        {
            let error = read_stl(bytes).unwrap_err().to_string();
            assert!(error.contains(length) && error.contains("too short for an STL"), "{error}");
        }
    }

    #[test]
    fn stl_round_trip_volume() {
        let (_, m) = model();
        let bytes = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        let tris = read_stl(&bytes).unwrap();
        let v: f64 = tris
            .iter()
            .map(|t| {
                let p = |k: usize| Vec3::new(t[k][0] as f64, t[k][1] as f64, t[k][2] as f64);
                p(0).dot(p(1).cross(p(2))) / 6.0
            })
            .sum();
        assert!((v - 6000.0).abs() < 1e-2, "{v}");
        let a = export(&m.state(), &[], Format::STL_ASCII, "t").unwrap();
        assert_eq!(read_stl(&a).unwrap().len(), tris.len());
        let o = String::from_utf8(export(&m.state(), &[], Format::OBJ, "t").unwrap()).unwrap();
        assert!(o.contains("o Body1") && o.contains("\nf "));
    }

    /// OBJ shares the vertices faces meet at and keeps the body name as written, spaces included.
    /// The 10 × 20 × 30 box is meshed on the mesh path, shaped to the smallest angle, so its
    /// faces take nodes inside them (it was 8 vertices and 12 triangles, two a face, on the
    /// display path). Whatever their number: the welded mesh is closed (every side in two
    /// triangles, run opposite ways) and a sphere's (f = 2v - 4), each triangle keeps the angle,
    /// its area and volume are the box's (its faces are flat, so exactly, to rounding), and it has
    /// one normal per face.
    #[test]
    fn obj_export_is_welded_and_keeps_names() {
        let (_, m) = model();
        let mut st = (*m.state()).clone();
        for b in &mut st.bodies {
            b.name = "Red Block".into();
        }
        let o = String::from_utf8(export(&st, &[], Format::OBJ, "t").unwrap()).unwrap();
        let count = |p: &str| o.lines().filter(|l| l.starts_with(p)).count();
        assert!(o.contains("\no Red Block\n"), "{o}");
        let (v, f) = (count("v "), count("f "));
        assert_eq!(count("vn "), 6, "{o}");
        assert_eq!(f, 2 * v - 4, "closed and of genus 0: {v} vertices, {f} triangles");
        let points: Vec<Vec3> = o
            .lines()
            .filter_map(|l| l.strip_prefix("v "))
            .map(|l| {
                let x: Vec<f64> = l.split(' ').map(|x| x.parse().unwrap()).collect();
                Vec3::new(x[0], x[1], x[2])
            })
            .collect();
        let tris: Vec<[usize; 3]> = o
            .lines()
            .filter_map(|l| l.strip_prefix("f "))
            .map(|l| {
                let ids: Vec<usize> = l.split(' ').map(|c| c.split('/').next().unwrap().parse().unwrap()).collect();
                [ids[0], ids[1], ids[2]]
            })
            .collect();
        assert!(tris.iter().flatten().all(|i| (1..=v).contains(i)));
        let mut sides = std::collections::BTreeMap::<(usize, usize), i32>::new();
        for t in &tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *sides.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
        assert!(sides.values().all(|n| *n == 0), "every side is run once each way");
        let corner = |a: Vec3, b: Vec3, c: Vec3| (b - a).cross(c - a).len().det_atan2((b - a).dot(c - a)).to_degrees();
        let (mut area, mut volume) = (0.0, 0.0);
        for t in &tris {
            let [a, b, c] = t.map(|i| points[i - 1]);
            let smallest = corner(a, b, c).min(corner(b, c, a)).min(corner(c, a, b));
            assert!(smallest >= solidcraft_kernel::MESH_MIN_ANGLE - 1e-6, "{smallest}°");
            area += (b - a).cross(c - a).len() / 2.0;
            volume += a.dot(b.cross(c)) / 6.0;
        }
        assert!((area - 2200.0).abs() < 1e-9 * 2200.0, "{area}");
        assert!((volume - 6000.0).abs() < 1e-9 * 6000.0, "{volume}");
    }

    /// The OBJ export carries the colours of the bodies: the mesh file names the material
    /// library beside it and every body with a colour gets a material in it.
    /// A chord in mm is the same for every body and taken only within its bounds (#20393); the
    /// shares follow the body's size, with the same 1 µm floor.
    #[test]
    fn a_chord_in_mm_is_the_same_for_every_size_and_bounded() {
        let c = MeshQuality::from_chord(0.05).unwrap();
        assert_eq!((c.chord(1.0), c.chord(1000.0)), (0.05, 0.05));
        assert_eq!((MeshQuality::Standard.chord(10.0), MeshQuality::Standard.chord(1.0)), (2e-3, MIN_CHORD));
        for bad in [0.0, -1.0, 0.0009, 1000.5, f64::NAN, f64::INFINITY] {
            assert!(MeshQuality::from_chord(bad).is_none(), "{bad}");
        }
        assert!(MeshQuality::from_chord(MIN_CHORD).is_some() && MeshQuality::from_chord(MAX_CHORD).is_some());
        // Built by hand past the check, a chord still stays within the bounds.
        assert_eq!(MeshQuality::Chord(f64::NAN).chord(10.0), 2e-3);
        assert_eq!(MeshQuality::Chord(-5.0).chord(10.0), MIN_CHORD);
        assert_eq!(MeshQuality::Chord(1e12).chord(10.0), MAX_CHORD);
    }

    #[test]
    fn obj_export_writes_the_colours_of_the_bodies() {
        let (_, m) = model();
        let mut st = (*m.state()).clone();
        st.bodies[0].body = st.bodies[0].body.clone().with_color(Some([208.0 / 255.0, 48.0 / 255.0, 48.0 / 255.0]));
        let files = export_obj(&st, &[], "part.mtl", MeshQuality::default()).unwrap();
        assert!(files.obj.contains("\nmtllib part.mtl\n"), "{}", files.obj);
        assert!(files.obj.contains("\nusemtl Body1\n"), "{}", files.obj);
        assert!(files.mtl.contains("\nnewmtl Body1\n"), "{}", files.mtl);
        assert!(files.mtl.contains("Kd 0.816 0.188 0.188"), "{}", files.mtl);
        assert!(!files.mtl.contains("no-colour"), "every body has a colour of its own: {}", files.mtl);
        // A material holds until the next `usemtl`: a body without a colour names one too, or it
        // would show in the red of the body before it. Without any colour there is no library.
        let mesh = m.state().bodies[0].mesh();
        let body = |name, color| ObjBody { name, mesh: &mesh, color };
        let files = obj_files(&[body("Red", Some([1.0, 0.0, 0.0])), body("Bare", None), body("Plain", None)], "part.mtl");
        let used: Vec<&str> = files.obj.lines().filter(|l| l.starts_with("o ") || l.starts_with("usemtl ")).collect();
        assert_eq!(used, ["o Red", "usemtl Red", "o Bare", "usemtl no-colour", "o Plain", "usemtl no-colour"]);
        assert_eq!(files.mtl, "# SolidCraft material library\nnewmtl no-colour\nKd 0.690 0.729 0.776\nnewmtl Red\nKd 1.000 0.000 0.000\n");
        let files = obj_files(&[body("Bare", None)], "part.mtl");
        assert!(files.mtl.is_empty() && !files.obj.contains("usemtl") && !files.obj.contains("mtllib"), "{}", files.obj);
        // The export that writes one file names no material library it cannot write.
        let o = String::from_utf8(export(&st, &[], Format::OBJ, "part").unwrap()).unwrap();
        assert!(!o.contains("mtllib"), "{o}");
    }

    #[test]
    fn obj_export_names_the_bodies_whose_looks_it_leaves_out() {
        use solidcraft_kernel::{FacePaint, Paint};
        let (_, m) = model();
        let mut st = (*m.state()).clone();
        let red = [1.0, 0.0, 0.0];
        let plain = st.bodies[0].body.clone().with_color(Some(red));
        let warnings = |st: &ModelState| export_obj(st, &[], "part.mtl", MeshQuality::default()).unwrap().warnings;
        let paint = |opacity, faces: Vec<([f32; 3], f32)>| {
            let faces = faces.into_iter().enumerate().map(|(face, (color, opacity))| FacePaint { face, color, opacity, name: None }).collect();
            Some(Paint { opacity, faces, name: None, layer: None })
        };
        // Nothing is lost: no paint, an opaque body, and a face painted the colour of its body.
        for look in [None, paint(1.0, Vec::new()), paint(1.0, vec![(red, 1.0)])] {
            st.bodies[0].body = plain.clone().with_paint(look);
            assert_eq!(warnings(&st), Vec::<String>::new());
        }
        // Lost: a see-through body, a see-through face, and a face of another colour.
        let name = &st.bodies[0].name.clone();
        let note = format!(
            "OBJ keeps one colour for each body and no transparency, so see-through settings and face colours are left out for 1 body: `{name}`"
        );
        for look in [paint(0.5, Vec::new()), paint(1.0, vec![(red, 0.5)]), paint(1.0, vec![([0.0, 0.0, 1.0], 1.0)])] {
            st.bodies[0].body = plain.clone().with_paint(look.clone());
            assert_eq!(warnings(&st), std::slice::from_ref(&note), "{look:?}");
        }
    }

    /// The design properties land in each format's own metadata (#1015): STEP and IGES headers,
    /// 3MF model metadata. Other tools' keys never leave the design file.
    #[test]
    fn exports_write_design_properties() {
        let (_, m) = model();
        let meta: Metadata = serde_json::from_value(serde_json::json!({
            "project": "ACME <enclosures>", "author": "Jane O'Brien", "organization": "ACME", "license": "CC-BY-4.0",
            "description": "Vented Gehäuse\nfor a Pi", "revision": 7, "com.acme.secret": {"token": "SECRET-VALUE"},
        }))
        .unwrap();
        let step = String::from_utf8(export_with_metadata(&m.state(), &[], Format::STEP, "t", &meta).unwrap()).unwrap();
        assert!(step.contains("FILE_DESCRIPTION(('Vented Geh\\X2\\00E4\\X0\\use for a Pi'),'2;1');"), "{}", &step[..300]);
        assert!(step.contains("FILE_NAME('t.step','',('Jane O''Brien'),('ACME'),"), "{}", &step[..300]);
        assert_eq!(step_import_feature(step.as_bytes(), "t.step").unwrap().body_names, ["t"], "still reads back");
        let iges = String::from_utf8(export_with_metadata(&m.state(), &[], Format::IGES, "t", &meta).unwrap()).unwrap();
        assert!(iges.contains("12HJane O'Brien") && iges.contains("4HACME"));
        let model_xml = |bytes: Vec<u8>| {
            use std::io::Read as _;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            let mut x = String::new();
            zip.by_name("3D/3dmodel.model").unwrap().read_to_string(&mut x).unwrap();
            x
        };
        let x = model_xml(export_with_metadata(&m.state(), &[], Format::THREE_MF, "t", &meta).unwrap());
        for want in [
            "<metadata name=\"Application\">SolidCraft</metadata>\n <metadata name=\"Title\">ACME &lt;enclosures&gt;</metadata>",
            "<metadata name=\"Designer\">Jane O&apos;Brien</metadata>",
            "<metadata name=\"Description\">Vented Gehäuse\nfor a Pi</metadata>",
            "<metadata name=\"LicenseTerms\">CC-BY-4.0</metadata>",
        ] {
            assert!(x.contains(want), "{want}\n{}", &x[..400]);
        }
        assert!(write_3mf_with(&[], &[("Title", "x")]).is_err(), "no objects is still an error");
        for out in [step.as_str(), iges.as_str(), x.as_str()] {
            assert!(!out.contains("SECRET-VALUE") && !out.contains("com.acme"));
        }
        // Without properties the files are as they always were.
        let plain = String::from_utf8(export(&m.state(), &[], Format::STEP, "t").unwrap()).unwrap();
        assert!(plain.contains("FILE_DESCRIPTION(('SolidCraft model'),'2;1');\nFILE_NAME('t.step','',(''),(''),"));
        assert!(!model_xml(export(&m.state(), &[], Format::THREE_MF, "t").unwrap()).contains("Title"));
    }

    #[test]
    fn a_3mf_weld_keeps_disjoint_ridges_on_a_finely_sampled_solid() -> Result<()> {
        let (_, model) = model();
        let state = model.state();
        let body = &state.bodies[0];
        for separation in [0.5, 0.0005] {
            let gap = separation * weld_eps(&body.body);
            let positions = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0., -gap, 0.], [1., -gap, 0.], [0., -1., 0.], [0., -1., -1.]]
                .map(|[x, y, z]| Vec3::new(x, y, z))
                .to_vec();
            let tetrahedron = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
            let triangles = tetrahedron.into_iter().chain(tetrahedron.map(|t| t.map(|i| i + 4))).collect();
            let mesh = Mesh { positions, triangles, ..Mesh::default() };
            let (v, t) = threemf::weld(&mesh.positions, &mesh.triangles, weld_eps(&body.body));
            assert!(unsealed_note(&v, &t, true).is_some(), "the usual weld joins the two separate ridges");
            for tagged in [false, true] {
                let mut notes = Vec::new();
                let (v, t, from) = weld_for_3mf(body, &mesh, tagged, &mut notes)?;
                assert!(notes.is_empty(), "separation {separation}, tagged {tagged}: {notes:?}");
                assert_eq!((v.len(), t.len()), (8, 8));
                assert!(unsealed_note(&v, &t, !tagged).is_none());
                assert_eq!(from, (0..8).collect::<Vec<_>>());
            }
        }
        Ok(())
    }

    #[test]
    fn a_3mf_weld_keeps_disjoint_edges_on_a_single_face() -> Result<()> {
        use solidcraft_kernel::api::record::{Plane, Seg2, Vec2};
        use solidcraft_kernel::extrude_sheet;

        let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1.0, 0.0) };
        let sheet = extrude_sheet(&Plane::XY, &[vec![line]], -2.0, 2.0)?;
        let body = solidcraft_doc::ModelBody::new("Sheet".into(), sheet, 1);
        assert!(body.body.is_surface() && body.body.face_count() == 1);

        // Each ridge has two triangles. Only the central edges lie within the usual weld
        // distance, so welding them together creates an edge with four incident triangles.
        let eps = weld_eps(&body.body);
        let gap = 0.5 * eps;
        let mesh = Mesh {
            positions: [[0., 0., 0.], [1., 0., 0.], [0.5, 0., 1.], [0.5, 0., -1.], [0., gap, 0.], [1., gap, 0.], [0.5, gap, 2.], [0.5, gap, -2.]]
                .map(|[x, y, z]| Vec3::new(x, y, z))
                .to_vec(),
            triangles: vec![[0, 1, 2], [1, 0, 3], [4, 5, 6], [5, 4, 7]],
            ..Mesh::default()
        };
        let (positions, triangles) = threemf::weld(&mesh.positions, &mesh.triangles, eps);
        assert!(unsealed_note(&positions, &triangles, false).unwrap().contains("1 side used by more than two triangles"));
        for tagged in [false, true] {
            let mut notes = Vec::new();
            let (positions, triangles, from) = weld_for_3mf(&body, &mesh, tagged, &mut notes)?;
            assert_eq!(positions, mesh.positions, "tagged={tagged}");
            assert_eq!(triangles, mesh.triangles, "tagged={tagged}");
            assert_eq!(from, [0, 1, 2, 3], "tagged={tagged}");
            assert!(notes.is_empty(), "{notes:?}");
        }
        Ok(())
    }

    /// #18780: in an export of multiple bodies, if one body fails to mesh, it is skipped with a
    /// warning note and the remaining valid bodies are exported.
    #[test]
    fn untessellated_body_is_skipped_with_warning_on_multi_body_export() -> Result<()> {
        let (_, m) = model();
        let valid_body = &m.state().bodies[0];
        let mut broken_model_body = valid_body.clone();
        broken_model_body.name = "BrokenSliver".into();

        let sel = [valid_body, &broken_model_body];
        let mesh = |b: &solidcraft_doc::ModelBody, body: &Placed| {
            if b.name == "BrokenSliver" {
                Err(IoError::Invalid("not supported yet: tessellation: face 0 (cylinder)".into()))
            } else {
                body_mesh(b, body, MeshQuality::default().into())
            }
        };
        let error = per_placed_body(&sel, MeshFailures::RequireAllSelected, mesh).unwrap_err().to_string();
        assert!(error.contains("BrokenSliver") && error.contains("face 0"), "{error}");
        let (items, notes) = per_placed_body(&sel, MeshFailures::KeepSuccessfulBodies, mesh)?;
        assert_eq!(items.len(), 1, "only the valid body is kept");
        assert_eq!(items[0].0.name, "Body1");
        assert!(
            notes.iter().any(|n| n.contains("BrokenSliver: skipped: meshing failed")),
            "warning note must be reported for skipped body: {notes:?}"
        );

        // However, if all bodies fail (or only the broken body is exported), it must return Err
        let only_broken = [&broken_model_body];
        let err_res = per_placed_body(&only_broken, MeshFailures::KeepSuccessfulBodies, |_b, _body| -> Result<(Mesh, Vec<String>)> {
            Err(IoError::Invalid("not supported yet: tessellation".into()))
        });
        assert!(err_res.is_err(), "single failing body must fail the export");
        Ok(())
    }

    /// A body that cannot be meshed does not stop the export: the file is written with the other
    /// bodies and the note names the one left out (#19215), in each mesh format.
    #[test]
    fn an_unmeshable_body_is_named_and_the_rest_is_still_written() {
        let (_, m) = model();
        let mut state = (*m.state()).clone();
        let mut broken = state.bodies[0].clone();
        broken.name = "BrokenSliver".into();
        state.bodies.push(broken);
        let alone = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        test_unmeshable::set(Some("BrokenSliver"));
        for format in [Format::STL_BINARY, Format::STL_ASCII, Format::OBJ, Format::THREE_MF, Format::THREE_MF_TAGGED] {
            let (bytes, notes) = export_with_parts_noted(&state, &[], &[], format, "t", &Metadata::default(), MeshQuality::default(), None)
                .unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert!(!bytes.is_empty(), "{format:?}");
            assert!(notes.iter().any(|n| n.starts_with("BrokenSliver: skipped: meshing failed") && n.contains("face 7")), "{format:?}: {notes:?}");
        }
        let (stl, _) =
            export_with_parts_noted(&state, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::default(), None).unwrap();
        assert_eq!(read_stl(&stl).unwrap().len(), read_stl(&alone).unwrap().len(), "only the body that meshed is in the file");

        // The placement whose mesh the part's others would place (#34441): it alone is left out,
        // and the others are written with a mesh each.
        let places = [0.0, 50.0, 100.0].map(|x| solidcraft_doc::rigid(Vec3::new(x, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
        let mut world = placed_part(pattern_plate_doc(1, 1, false), &places);
        world.bodies[0].name = "BrokenSliver".into();
        let (bytes, notes) =
            export_with_parts_noted(&world, &[], &[], Format::THREE_MF, "t", &Metadata::default(), MeshQuality::default(), None).unwrap();
        test_unmeshable::set(None);
        assert!(notes.len() == 1 && notes[0].starts_with("BrokenSliver: skipped: meshing failed"), "{notes:?}");
        let names: Vec<String> = read_3mf(&bytes).unwrap().0.into_iter().map(|o| o.name).collect();
        assert_eq!(names, [world.bodies[1].name.clone(), world.bodies[2].name.clone()]);
    }

    /// #29115 review: a direct caller of the IO exports gets `PlanarFaces::Compact` refused for
    /// STEP and IGES, which write exact geometry and would drop the option without a word. The
    /// same options still write STL, OBJ and 3MF, and the default still writes STEP and IGES.
    #[test]
    fn exact_formats_refuse_a_compact_mesh_option() {
        let (_, m) = model();
        let compact = MeshOptions { planar: solidcraft_kernel::PlanarFaces::Compact, ..MeshOptions::default() };
        for format in [Format::STEP, Format::IGES] {
            let e = export_with_quality(&m.state(), &[], format, "t", &Metadata::default(), compact).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains("`flat_faces: compact` is for STL, 3MF and OBJ"), "{format:?}: {e}");
            assert!(export_with_quality(&m.state(), &[], format, "t", &Metadata::default(), MeshOptions::default()).is_ok(), "{format:?}");
        }
        for format in [Format::STL_BINARY, Format::OBJ, Format::THREE_MF] {
            assert!(export_with_quality(&m.state(), &[], format, "t", &Metadata::default(), compact).is_ok(), "{format:?}");
        }
    }

    #[test]
    fn step_names_in_a_legacy_encoding() {
        // Exporters that write names in the system encoding instead of Part 21 escapes (#2344).
        let (_, m) = model();
        let step = export(&m.state(), &[], Format::STEP, "t").unwrap();
        let at = step.windows(7).position(|w| w == b"'Body1'").unwrap();
        for (encoding, name) in [(encoding_rs::GBK, "圆角20"), (encoding_rs::SHIFT_JIS, "ネジ穴の面取り"), (encoding_rs::WINDOWS_1252, "Gehäuse")]
        {
            let mut bytes = step[..at + 1].to_vec();
            bytes.extend_from_slice(&encoding.encode(name).0);
            bytes.extend_from_slice(&step[at + 6..]);
            assert!(std::str::from_utf8(&bytes).is_err(), "{name}: the test file is not UTF-8");
            assert_eq!(step_import_feature(&bytes, "t.step").unwrap().body_names, [name], "{}", encoding.name());
        }
        // UTF-8 names are read as they are.
        let mut bytes = step[..at + 1].to_vec();
        bytes.extend_from_slice("圆角".as_bytes());
        bytes.extend_from_slice(&step[at + 6..]);
        assert_eq!(step_import_feature(&bytes, "t.step").unwrap().body_names, ["圆角"]);
    }

    #[test]
    fn step_names_in_mixed_encodings() {
        // SolidWorks writes a solid's name as raw GBK bytes and some other strings as raw UTF-8 in
        // the same file, sometimes cut off inside a character (#19750). Each string is read in its
        // own encoding.
        let (_, m) = model();
        let step = export(&m.state(), &[], Format::STEP, "t").unwrap();
        // `step` with the first string of the first `entity` replaced by `with`.
        let with_name = |step: &[u8], entity: &str, with: &[u8]| {
            let open = format!("{entity}('");
            let start = step.windows(open.len()).position(|w| w == open.as_bytes()).unwrap() + open.len();
            let end = start + step[start..].iter().position(|b| *b == b'\'').unwrap();
            [&step[..start], with, &step[end..]].concat()
        };
        let solid = with_name(&step, "MANIFOLD_SOLID_BREP", &encoding_rs::GBK.encode("切除-拉伸3").0);
        assert_eq!(step_import_feature(&solid, "t.step").unwrap().body_names, ["切除-拉伸3"], "GBK alone");
        for (case, other) in [("a UTF-8 string", "未".as_bytes()), ("a cut-off UTF-8 string", b"\xe6\x9c".as_slice())] {
            let bytes = with_name(&solid, "PRODUCT_DEFINITION", other);
            assert_eq!(step_import_feature(&bytes, "t.step").unwrap().body_names, ["切除-拉伸3"], "GBK with {case}");
        }
        // The body name of `step` with the solid named `solid`, the product `product` and the
        // product definition `definition` (empty: as exported).
        let body = |solid: &[u8], product: &[u8], definition: &[u8]| {
            let mut bytes = with_name(&step, "MANIFOLD_SOLID_BREP", solid);
            for (entity, name) in [("PRODUCT", product), ("PRODUCT_DEFINITION", definition)] {
                if !name.is_empty() {
                    bytes = with_name(&bytes, entity, name);
                }
            }
            step_import_feature(&bytes, "t.step").unwrap().body_names
        };
        let (gbk, sjis) = (|s: &str| encoding_rs::GBK.encode(s).0.into_owned(), |s: &str| encoding_rs::SHIFT_JIS.encode(s).0.into_owned());
        // The UTF-8 string reads as UTF-8 beside the GBK one.
        assert_eq!(body("外壳 1".as_bytes(), &gbk("切除-拉伸3"), "未".as_bytes()), ["外壳 1"], "UTF-8 beside GBK");
        // 某 in GBK is C4 B3, also valid UTF-8 (ĳ), and stays 某 beside GBK, with or without UTF-8.
        assert_eq!(body(&gbk("某"), &gbk("切除-拉伸3"), b""), ["某"], "a GBK name that is also UTF-8");
        assert_eq!(body(&gbk("某"), &gbk("切除-拉伸3"), "未".as_bytes()), ["某"], "the same beside UTF-8");
        // These are also valid UTF-8 with a three-byte character (GBK E2 8B AA 42 is ⋪B, Shift_JIS
        // E6 84 8A 4B is 愊K). In a file with no other UTF-8 they read in the file's encoding.
        assert_eq!(body(&gbk("鈰狟"), &gbk("切除-拉伸3"), b""), ["鈰狟"], "GBK, three-byte UTF-8 by chance");
        assert_eq!(body(&sjis("諢階"), &sjis("ネジ穴の面取り"), b""), ["諢階"], "Shift_JIS, three-byte UTF-8 by chance");
        // Beside a single-byte encoding, UTF-8 reads as UTF-8.
        assert_eq!(body("Größe".as_bytes(), &encoding_rs::WINDOWS_1252.encode("Gehäuse").0, b""), ["Größe"], "UTF-8 beside windows-1252");
        // A piece longer than the detector's sample, with its legacy text after an ASCII start
        // (a long comment here; an IGES file without quotes is one such piece): the detector
        // sees the piece's lines with 8-bit bytes, not its start.
        let comment = [b"/* ".as_slice(), &vec![b'a'; ENCODING_SAMPLE_BYTES + 10], b"\n", &gbk("说明"), b" */\n"].concat();
        let solid = with_name(&step, "MANIFOLD_SOLID_BREP", &gbk("切除-拉伸3"));
        let at = solid.windows(5).position(|w| w == b"DATA;").unwrap();
        let bytes = [&solid[..at], &comment, &solid[at..]].concat();
        assert_eq!(step_import_feature(&bytes, "t.step").unwrap().body_names, ["切除-拉伸3"], "legacy text after a long ASCII start");
        // Strings and comments are pieces of their own; a doubled quote stays inside its string.
        let text: &[u8] = b"#1=A('it''s',/* a 'note' */'x');'open";
        let pieces: Vec<&[u8]> = step_pieces(text).collect();
        assert_eq!(pieces, [&b"#1=A("[..], b"'it''s'", b",", b"/* a 'note' */", b"'x'", b");", b"'open"]);
    }

    /// (#36380 review) With a solid per face too, a body whose triangles all go when they are welded (two
    /// that lie on each other, facing apart) is told as skipped, as in the plain STL: the reply counts it
    /// among the bodies left out and not in what the row takes. Before, only the weld's own note was told.
    #[test]
    fn a_body_left_without_triangles_is_told_as_skipped_with_a_solid_per_face() {
        let (_, m) = model();
        let mut state = (*m.state()).clone();
        let corners = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
        let mut folded = state.bodies[0].clone();
        folded.name = "Folded".into();
        folded.body = solidcraft_kernel::mesh_body(&corners, &[[0, 1, 2], [0, 2, 1]]).unwrap();
        state.bodies.push(folded);
        let (bytes, notes) = export_stl_face_solids(&state, &[], MeshQuality::Standard).unwrap();
        assert!(notes.iter().any(|n| n.starts_with("Folded: skipped: ")), "{notes:?}");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("solid ") && !text.contains("solid Folded"), "the other body alone is written");
    }

    /// A mesh body beside a solid (#24825): STEP and IGES write the solid and leave the mesh out
    /// with a note naming it; when every body asked for is a mesh, the refusal names them.
    #[test]
    fn step_and_iges_leave_out_mesh_bodies_and_name_them() {
        let (mut doc, mut m) = model();
        let stl = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        doc.add_feature(mesh_import_feature(&stl, "scan.stl").unwrap().kind, None).unwrap();
        m.evaluate(&doc);
        let st = m.state();
        let mesh = st.bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
        let solid = st.bodies.iter().find(|b| !b.body.is_mesh()).map(|b| b.name.clone()).unwrap();
        for (format, label) in [(Format::STEP, "STEP"), (Format::IGES, "IGES")] {
            let (bytes, notes) = export_with_parts_noted(&st, &[], &[], format, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
            assert!(!bytes.is_empty());
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].starts_with(&format!("{mesh}: skipped: ")) && notes[0].contains(label), "{notes:?}");
            let only = export(&st, std::slice::from_ref(&mesh), format, "t").unwrap_err().to_string();
            assert!(only.contains(&format!("`{mesh}`")) && only.contains("Convert Mesh"), "{only}");
        }
        let text = String::from_utf8(export(&st, &[], Format::STEP, "t").unwrap()).unwrap();
        assert!(text.contains("CLOSED_SHELL") && text.contains(&solid), "{solid}");

        let solid_body = st.bodies.iter().find(|b| b.name == solid).unwrap();
        let face = solidcraft_doc::naming::face_names(solid_body)[0].clone();
        let names = [(solid.clone(), [(face.clone(), "outer".to_string())].into())].into();
        let (bytes, notes) = export_named_step(&st, &[], &names, false, "t", &Metadata::default(), StepForm::default()).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap().matches("ADVANCED_FACE('outer',").count(), 1);
        assert!(matches!(notes.as_slice(), [note] if note.starts_with(&format!("{mesh}: skipped: "))));
        let names = [(mesh, [(face, "outer".to_string())].into())].into();
        assert!(export_named_step(&st, &[], &names, false, "t", &Metadata::default(), StepForm::default()).is_err());
    }

    /// A body with edges of 0.0002 mm gets one warning from every STEP export, which names it,
    /// counts the edges and gives the shortest (#37033): a slicer may mesh the file with gaps
    /// there. Ordinary bodies get none, those with a pole or a seam included, and
    /// a 3MF export never gives this one.
    #[test]
    fn step_exports_warn_about_tiny_edges() {
        let every_step = |doc: &Document, st: &ModelState| {
            let meta = Metadata::default();
            let flat = export_with_parts_noted(st, &[], &[], Format::STEP, "t", &meta, MeshQuality::Standard, None).unwrap().1;
            let named = export_named_step(st, &[], &StepFaceNames::new(), true, "t", &meta, StepForm::default()).unwrap().1;
            let products = export_step_products(st, &[], "t", &meta, &Folders::new(), StepForm::default()).unwrap().1;
            let assembly = step_assembly(doc, st, "t").unwrap().1;
            [flat, named, products, assembly]
        };
        let (mut doc, mut m) = model();
        for notes in every_step(&doc, &m.state()) {
            assert!(notes.is_empty(), "{notes:?}");
        }
        // A plate 0.0002 mm thick: its four upright edges are that long, the other eight 10 and 20 mm.
        let plate = FeatureKind::Box {
            corner: point_expr(Vec3::new(50.0, 0.0, 0.0)),
            length: "10".into(),
            width: "20".into(),
            height: "0.0002".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(plate, None).unwrap();
        m.evaluate(&doc);
        let st = m.state();
        assert_eq!(st.bodies.len(), 2);
        let name = &st.bodies[1].name;
        for notes in every_step(&doc, &st) {
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].starts_with(&format!("{name}: 4 edges are shorter than 0.001 mm (the shortest is 2.00e-4 mm)")), "{notes:?}");
        }
        let (_, notes) = export_with_parts_noted(&st, &[], &[], Format::THREE_MF, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
        assert!(!notes.iter().any(|n| n.contains("shorter than")), "{notes:?}");

        use solidcraft_kernel::{BoolOp, boolean, cylinder, sphere};
        let ball = sphere(Vec3::ZERO, 5.0).unwrap();
        let rod = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 20.0).unwrap();
        let both = boolean(&ball, &rod, BoolOp::Union).unwrap().unwrap();
        for (case, body) in [("ball", ball), ("rod", rod), ("ball on a rod", both)] {
            assert_eq!(tiny_edges_note(case, &body), None);
        }
    }

    /// A STEP assembly warns about tiny edges only on the bodies in the file: a body of a placed
    /// component gets one warning however often the component is placed, and none once no
    /// occurrence places it, when the file doesn't have it.
    #[test]
    fn a_step_assembly_warns_about_tiny_edges_only_on_placed_bodies() {
        let (mut doc, _) = model();
        let arm = doc.add_component(Some("Arm"), 0).unwrap();
        let shifted = solidcraft_doc::rigid(Vec3::new(40.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
        doc.add_occurrence(arm, 0, shifted).unwrap();
        let plate = FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "10".into(),
            width: "20".into(),
            height: "0.0002".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(plate, None).unwrap();
        let feature = doc.feature_mut(id).unwrap();
        feature.component = arm;
        feature.body_names = vec!["Foil".into()];
        let mut m = Model::new();
        m.evaluate(&doc);
        let st = m.state();
        let export = |doc: &Document| {
            let (bytes, notes) = step_assembly(doc, &st, "t").unwrap();
            (String::from_utf8(bytes).unwrap().matches("MANIFOLD_SOLID_BREP(").count(), notes)
        };
        let (solids, notes) = export(&doc);
        assert_eq!(solids, 2);
        assert!(matches!(notes.as_slice(), [note] if note.starts_with("Foil: 4 edges are shorter than")), "{notes:?}");
        doc.occurrences.clear();
        assert_eq!(export(&doc), (1, Vec::new()));
    }

    /// An IGES string holds ASCII only (#39408): the export says which body names it changed, and
    /// bodies whose names differ keep names that differ, a plain name before a changed one.
    #[test]
    fn iges_names_the_bodies_it_renames_and_keeps_different_names_different() {
        let (_, m) = model();
        let written = |names: &[&str]| {
            let mut st = (*m.state()).clone();
            let body = st.bodies[0].clone();
            st.bodies = names
                .iter()
                .map(|name| {
                    let mut b = body.clone();
                    b.name = (*name).to_string();
                    b
                })
                .collect();
            let (bytes, notes) =
                export_with_parts_noted(&st, &[], &[], Format::IGES, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
            assert!(bytes.is_ascii(), "{names:?}");
            // Each name property (406 form 15) in the file, its string as written.
            let data: String = String::from_utf8(bytes).unwrap().lines().filter(|l| l.as_bytes()[72] == b'P').map(|l| l[..64].trim_end()).collect();
            let in_file: Vec<String> =
                data.split(';').filter_map(|e| e.strip_prefix("406,1,")).map(|n| n.split_once('H').unwrap().1.to_string()).collect();
            (in_file, notes)
        };

        let (names, notes) = written(&["Gehäuse", "底板", "盖板"]);
        assert_eq!(names, ["Geh_use", "__", "__ (2)"]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        for part in ["3 body names", "`Gehäuse` as `Geh_use`", "`底板` as `__`", "`盖板` as `__ (2)`"] {
            assert!(notes[0].contains(part), "{part}: {notes:?}");
        }

        // A body that has the plain name keeps it, wherever it stands, and so does one that has
        // the numbered name.
        let (names, notes) = written(&["底板", "__ (2)", "__", "Lid"]);
        assert_eq!(names, ["__ (3)", "__ (2)", "__", "Lid"]);
        assert!(matches!(notes.as_slice(), [note] if note.contains("1 body name ") && note.contains("`底板` as `__ (3)`")), "{notes:?}");

        // Bodies that share a name still share it, and plain names are written without a note.
        assert_eq!(written(&["底板", "盖板", "底板"]).0, ["__", "__ (2)", "__"]);
        assert_eq!(written(&["Plate", "Plate", "Lid"]), (["Plate", "Plate", "Lid"].map(String::from).to_vec(), Vec::new()));

        // The engine lists a body as left out of the file by the `: skipped: ` in its note, so a
        // renamed body whose own name holds those words must not read as one, in any note.
        let (names, notes) = written(&["ä: skipped: a", "ö: skipped: skipped: b", "ü", "é", "底: skipped: c"]);
        assert_eq!(names[0], "_: skipped: a");
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes.iter().all(|n| !n.contains(": skipped: ")), "{notes:?}");

        // The first note stays short, and every renamed body is named once.
        let many = ["一", "二", "三", "四", "五"];
        let (names, notes) = written(&many);
        assert_eq!(names, ["_", "_ (2)", "_ (3)", "_ (4)", "_ (5)"]);
        assert!(notes[0].contains("5 body names") && notes[0].contains("and 2 more"), "{notes:?}");
        for name in many {
            assert_eq!(notes.iter().filter(|n| n.contains(&format!("`{name}`"))).count(), 1, "{name}: {notes:?}");
        }
    }

    /// An IGES colour has no transparency: the export says which see-through bodies it writes
    /// opaque, and says nothing of opaque ones.
    #[test]
    fn iges_says_which_see_through_bodies_it_writes_opaque() {
        let (_, m) = model();
        let notes = |paints: &[(&str, f32, Option<f32>)]| {
            let mut st = (*m.state()).clone();
            let body = st.bodies[0].clone();
            st.bodies = paints
                .iter()
                .map(|(name, opacity, face)| {
                    let mut b = body.clone();
                    b.name = (*name).to_string();
                    let faces = face.map(|o| solidcraft_kernel::FacePaint { face: 0, color: [1.0, 0.0, 0.0], opacity: o, name: None });
                    let paint = solidcraft_kernel::Paint { opacity: *opacity, faces: faces.into_iter().collect(), name: None, layer: None };
                    b.body = b.body.clone().with_paint(Some(paint));
                    b
                })
                .collect();
            export_with_parts_noted(&st, &[], &[], Format::IGES, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap().1
        };

        assert_eq!(notes(&[("Plate", 1.0, None), ("Lid", 1.0, Some(1.0))]), Vec::<String>::new());

        // A see-through box whose paint covers faces opaquely: a face named six times is one face.
        let covered = |faces: [usize; 6]| {
            let mut st = (*m.state()).clone();
            let faces = faces.map(|face| solidcraft_kernel::FacePaint { face, color: [1.0, 0.0, 0.0], opacity: 1.0, name: None });
            let paint = solidcraft_kernel::Paint { opacity: 0.4, faces: faces.into(), name: None, layer: None };
            st.bodies.truncate(1);
            st.bodies[0].body = st.bodies[0].body.clone().with_paint(Some(paint));
            export_with_parts_noted(&st, &[], &[], Format::IGES, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap().1
        };
        let said = covered([0; 6]);
        assert!(matches!(said.as_slice(), [note] if note.contains("1 body that is") && note.contains("is written opaque")), "{said:?}");
        assert_eq!(covered([0, 1, 2, 3, 4, 5]), Vec::<String>::new());

        let said = notes(&[("Glass", 0.4, None), ("Plate", 1.0, None), ("Pane", 1.0, Some(0.7))]);
        assert!(
            matches!(said.as_slice(), [note] if note.contains("2 bodies") && note.contains("are written opaque") && note.ends_with("`Glass`, `Pane`")),
            "{said:?}"
        );

        let said = notes(&[("A", 0.5, None), ("B", 0.5, None), ("C", 0.5, None), ("D: skipped: x", 0.5, None), ("E", 0.5, None)]);
        assert!(matches!(said.as_slice(), [note] if note.contains("5 bodies") && note.ends_with("`C` and 2 more")), "{said:?}");
        assert!(!said[0].contains(": skipped: "), "{said:?}");
    }

    /// A refusal of an all-mesh STEP or IGES export names the first three meshes and counts the
    /// rest (#25828): a few hundred mesh bodies made a message of thousands of characters.
    #[test]
    fn an_all_mesh_refusal_names_three_meshes_and_counts_the_rest() {
        let (mut doc, mut m) = model();
        let stl = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        for i in 0..5 {
            doc.add_feature(mesh_import_feature(&stl, &format!("scan{i}.stl")).unwrap().kind, None).unwrap();
        }
        m.evaluate(&doc);
        let st = m.state();
        let meshes: Vec<String> = st.bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
        assert_eq!(meshes.len(), 5, "{meshes:?}");
        for format in [Format::STEP, Format::IGES] {
            let five = export(&st, &meshes, format, "t").unwrap_err().to_string();
            assert!(five.contains("the 5 bodies to export are all meshes") && five.contains("and 2 more)"), "{five}");
            for (i, name) in meshes.iter().enumerate() {
                assert_eq!(five.contains(&format!("`{name}`")), i < 3, "{name}: {five}");
            }
            assert!(five.contains("convert them to solids with Convert Mesh first"), "{five}");
            let two = export(&st, &meshes[..2], format, "t").unwrap_err().to_string();
            assert!(two.contains(&format!("`{}` and `{}` are each a mesh: convert them", meshes[0], meshes[1])), "{two}");
        }
    }

    #[test]
    fn step_and_design() {
        let (doc, m) = model();
        let s = String::from_utf8(export(&m.state(), &[], Format::STEP, "t").unwrap()).unwrap();
        assert!(s.starts_with("ISO-10303-21;") && s.contains("CLOSED_SHELL"));
        let back = read_design(&write_design(&doc).unwrap()).unwrap();
        assert_eq!(back, doc);
        assert!(read_design(b"\xff\xfe").is_err());
        let dwg = read_design(b"AC1032\0\0\0\0\0\xff\xfe").unwrap_err().to_string();
        assert!(dwg.contains("this is a DWG file") && dwg.contains("STEP") && dwg.contains("DXF"), "{dwg}");
        assert!(matches!(export(&m.state(), &["nope".into()], Format::STEP, "t"), Err(IoError::Empty)));
        assert_eq!(Format::from_name("a.STP").unwrap(), Format::STEP);
        assert!(is_step_path("/x/Part.STEP") && is_step_path("a.stp") && !is_step_path("a.step.json") && !is_step_path("step"));
        let f = step_import_feature(s.as_bytes(), "/tmp/My Part.step").unwrap();
        // Named after the exported product (the export was called `t`).
        assert_eq!(f.name, "t");
        assert_eq!(f.body_names, ["t"]);
        assert_eq!(f.body_names.len(), 1);
        assert!(matches!(&f.kind, FeatureKind::Import { file, .. } if file == "My Part.step"));
        let mut imported = Document::new("Imported STEP round trip");
        imported.add_feature(f.kind, None).unwrap();
        let packaged = read_design(&write_design_container(&imported).unwrap()).unwrap();
        assert_eq!(packaged, imported);
        let mut rebuilt = Model::new();
        rebuilt.evaluate(&packaged);
        assert!(rebuilt.results.iter().all(|r| r.error.is_none()));
        let state = rebuilt.state();
        assert_eq!(state.bodies.len(), 1);
        assert!((solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume - 6000.0).abs() < 1e-6);
        assert!(step_import_feature(b"ISO-10303-21;", "x.step").is_err());
        assert!(step_import_feature(&[0xff, 0xfe, 0x00], "x.step").is_err());
        assert!(Format::from_name("a.dwg").is_err());
        // Compatibility shim: the legacy design extensions are still designs.
        assert!(Format::from_name("old.solvecraft").is_err(), "the pre-rename extension is no longer a name we know; its files open by content");
        assert_eq!(Format::from_name("older.solidcraft").unwrap(), Format::DESIGN);
        assert_eq!(Format::from_name("new.sc").unwrap(), Format::DESIGN);
        assert_eq!(Format::from_name("NEW.SC").unwrap(), Format::DESIGN);
        assert!(!is_design_path("/d/old.SOLVECRAFT") && is_design_path("older.solidcraft") && is_design_path("new.sc") && !is_design_path("a.step"));
        assert_eq!(DESIGN_EXT, "sc");
        assert_eq!(DESIGN_EXTS, ["sc", "scprt", "scasm", "solidcraft"], "the extensions saved today first, then every older one");
        // A part and an assembly file are design files under another name.
        for name in ["bracket.scprt", "FRAME.SCASM"] {
            assert!(is_design_path(name) && is_design_container_path(std::path::Path::new(name)), "{name}");
            assert_eq!(Format::from_name(name).unwrap(), Format::DESIGN, "{name}");
        }
        assert!(!is_design_path("bracket.scdwg") && is_drawing_path("bracket.scdwg"), "a drawing file is no design");
        assert!(read_stl(&[0u8; 10]).is_err());
        let mut fake = vec![0u8; 84];
        fake[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_stl(&fake).is_err());
    }

    /// #35269: a full-turn Surface Revolve (`stays_surface: true`, `ModelBody.sheet == true`)
    /// exports to STEP (flat, per-product, and assembly) as a `SHELL_BASED_SURFACE_MODEL` over a
    /// `CLOSED_SHELL` (never `MANIFOLD_SOLID_BREP`), reads back as a closed surface body with
    /// zero warnings and the exact spherical area, and exports to IGES without Type 186.
    #[test]
    fn a_closed_surface_revolve_exports_as_surface_in_step_and_iges_and_reimports_as_surface() {
        use cad_values::Vec2;
        use solidcraft_doc::sketch::Sketch;
        let mut doc = Document::new("BallSurface");
        let mut sk = Sketch::new();
        sk.add_arc(Vec2::new(0.0, 0.0), Vec2::new(0.0, -10.0), Vec2::new(0.0, 10.0), [None; 3], Some("a1")).unwrap();
        let sk_id = doc.add_feature(FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Origin { name: "XZ".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(
            FeatureKind::SurfaceRevolve {
                sketch: solidcraft_doc::SketchId(sk_id),
                profiles: None,
                curves: vec!["a1".into()],
                axis: solidcraft_doc::AxisRef::World { axis: "Z".into() },
                angle: "360".into(),
                angle2: None,
                symmetric: false,
                faced: true,
                stays_surface: true,
                whole_curves: true,
                omit_construction: false,
            },
            Some("Ball"),
        )
        .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        assert!(m.results.iter().all(|r| r.error.is_none()), "{:?}", m.results);
        let st = m.state();
        assert_eq!(st.bodies.len(), 1);
        let ball = &st.bodies[0];
        assert!(ball.is_surface() && ball.is_closed_sheet() && !ball.is_closed());

        let ball_name = ball.name.clone();
        let want_area = 4.0 * std::f64::consts::PI * 100.0;
        let check_step = |label: &str, bytes: &[u8]| {
            let text = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(!text.contains("MANIFOLD_SOLID_BREP("), "{label}: must not write MANIFOLD_SOLID_BREP:\n{text}");
            assert!(text.contains(&format!("SHELL_BASED_SURFACE_MODEL('{ball_name}',")), "{label}: missing SHELL_BASED_SURFACE_MODEL:\n{text}");
            assert!(text.contains("CLOSED_SHELL("), "{label}: missing CLOSED_SHELL:\n{text}");
            assert!(text.contains("MANIFOLD_SURFACE_SHAPE_REPRESENTATION("), "{label}: missing MANIFOLD_SURFACE_SHAPE_REPRESENTATION:\n{text}");
            assert!(!text.contains("OPEN_SHELL("), "{label}: must not write OPEN_SHELL:\n{text}");

            let f = step_import_feature(bytes, "ball.step").unwrap();
            assert!(f.warnings.is_empty(), "{label}: unexpected warnings: {:?}", f.warnings);
            let mut imported = Document::new("Reimport");
            imported.add_feature(f.kind, None).unwrap();
            let mut rebuilt = Model::new();
            rebuilt.evaluate(&imported);
            assert!(rebuilt.results.iter().all(|r| r.error.is_none()), "{label}: {:?}", rebuilt.results);
            let rst = rebuilt.state();
            assert_eq!(rst.bodies.len(), 1, "{label}");
            let rb = &rst.bodies[0];
            assert!(rb.is_surface() && rb.is_closed_sheet() && !rb.is_closed(), "{label}: re-imported body must be a closed surface");
            let area = solidcraft_kernel::measure(&rb.body).unwrap().area;
            assert!((area - want_area).abs() < 1e-4 * want_area, "{label}: area {area} vs {want_area}");

            // A second STEP export of the re-imported all-void closed surface stays a surface.
            let again = String::from_utf8(export(&rst, &[], Format::STEP, "ball2").unwrap()).unwrap();
            assert!(!again.contains("MANIFOLD_SOLID_BREP("), "{label} round2:\n{again}");
            assert!(again.contains("SHELL_BASED_SURFACE_MODEL(") && again.contains("CLOSED_SHELL("), "{label} round2:\n{again}");
        };

        let flat = export(&st, &[], Format::STEP, "ball").unwrap();
        check_step("flat", &flat);
        let (prods, _) = export_step_products(&st, &[], "ball", &doc.metadata, &Folders::new(), StepForm::default()).unwrap();
        check_step("products", &prods);
        let (asm, _) = step_assembly_with_options(&doc, &st, "ball", StepAssemblyOptions::default()).unwrap();
        check_step("assembly", &asm);

        let iges = String::from_utf8(export(&st, &[], Format::IGES, "ball").unwrap()).unwrap();
        assert!(!iges.contains("186,"), "IGES must not write 186 solid:\n{iges}");
        assert!(iges.contains("514,"), "IGES must write 514 shell:\n{iges}");
    }

    const LINKED_STEP: &[u8] = b"ISO-10303-21;
HEADER;FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));ENDSEC;
DATA;
#1=PRODUCT('A','Frame','',());
#2=PRODUCT_DEFINITION_FORMATION('01','',#1);
#3=PRODUCT_DEFINITION('design','',#2,$);
#4=PRODUCT('B','Pin','',());
#5=PRODUCT_DEFINITION_FORMATION('B2','',#4);
#6=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#5,$,(#7));
#7=DOCUMENT_FILE('parts/pin.step','',$,#8,'',$);
#8=DOCUMENT_TYPE('digital file');
#9=NEXT_ASSEMBLY_USAGE_OCCURRENCE('L','Left','',#3,#6,$);
#10=NEXT_ASSEMBLY_USAGE_OCCURRENCE('R','Right','',#3,#6,$);
ENDSEC;END-ISO-10303-21;";

    #[test]
    fn inspect_linked_step_before_any_part_is_available() {
        let assembly = step_links::inspect(LINKED_STEP, Default::default()).unwrap();
        assert!(assembly.warnings().is_empty());
        assert_eq!(assembly.structure().roots, [0]);
        assert_eq!(assembly.branch(0).unwrap(), 0..3);
        assert_eq!(assembly.branch(1).unwrap(), 1..2);
        assert!(assembly.branch(3).is_err());
        let rows = assembly.instances();
        assert_eq!(rows[1].definition, rows[2].definition);
        assert_ne!(rows[1].occurrence, rows[2].occurrence);
        assert_eq!(assembly.revision(rows[1].definition), Some("B2"));
        assert_eq!(assembly.documents(rows[1].definition).next().unwrap().path, "parts/pin.step");
        for limits in [
            step_links::Limits { bytes: LINKED_STEP.len() - 1, ..Default::default() },
            step_links::Limits { entities: 9, ..Default::default() },
            step_links::Limits { references: 3, ..Default::default() },
        ] {
            assert!(step_links::inspect(LINKED_STEP, limits).is_err());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_warns_and_uses_the_first_definition_in_each_file() {
        use step_links::{Geometry, inspect};

        let parent =
            std::str::from_utf8(LINKED_STEP).unwrap().replace("#8=DOCUMENT_TYPE", "#7=DOCUMENT_FILE('wrong.step','',$,#8,'',$);\n#8=DOCUMENT_TYPE");
        let assembly = inspect(parent.as_bytes(), Default::default()).unwrap();
        assert_eq!(assembly.documents(1).next().unwrap().path, "parts/pin.step");
        assert!(assembly.warnings().iter().any(|w| w.contains("#7") && w.contains("first definition")));

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        let pin = frame_step();
        let product = pin.lines().find(|line| line.contains("PRODUCT('','Frame',")).unwrap();
        let (id, _) = product.split_once('=').unwrap();
        let duplicate = product.replace("'Frame'", "'Wrong'");
        let pin = pin.replace(product, &format!("{product}\n{duplicate}"));
        std::fs::write(dir.path().join("parts/pin.step"), &pin).unwrap();
        let selected = assembly.load_branch(dir.path().to_str().unwrap(), 1).unwrap();
        let Some(Geometry::Loaded(feature)) = selected.geometry(1, 7) else { panic!("duplicate id prevented loading") };
        assert_eq!(feature.name, "Frame");
        assert!(feature.warnings.iter().any(|w| w.contains(id) && w.contains("first definition")), "{:?}", feature.warnings);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_saves_the_original_legacy_encoded_p21_snapshot() {
        use step_links::{Geometry, inspect};

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        let parent = std::str::from_utf8(LINKED_STEP).unwrap().replace("pin.step", "pin.P21");
        let assembly = inspect(parent.as_bytes(), Default::default()).unwrap();
        let path = dir.path().join("parts/pin.P21");
        // A windows-1252 product name, with the original CRLF line endings.
        let mut bytes = frame_step().replace('\n', "\r\n").into_bytes();
        let start = bytes.windows(7).position(|w| w == b"'Frame'").unwrap();
        bytes[start..start + 7].copy_from_slice(b"'Caf\xe9s'");
        assert!(std::str::from_utf8(&bytes).is_err());
        std::fs::write(&path, &bytes).unwrap();
        let selected = assembly.load_branch(dir.path().to_str().unwrap(), 0).unwrap();
        let Some(Geometry::Loaded(feature)) = selected.geometry(1, 7) else { panic!("missing P21 member") };
        let FeatureKind::Import { step, .. } = &feature.kind else { panic!("missing STEP import") };
        assert_ne!(step.as_bytes(), bytes);
        assert_eq!(selected.usage().member_reads, 1);
        std::fs::write(&path, b"changed after loading").unwrap();
        let destination = dir.path().join("selection");
        selected.save(&destination).unwrap();
        assert_eq!(std::fs::read(destination.join("parts/pin.P21")).unwrap(), bytes);
        assert_eq!(std::fs::read(destination.join("assembly.step")).unwrap(), parent.as_bytes());
        let manifest = std::fs::read(destination.join("selection.json")).unwrap();
        let restored = assembly.reopen_selection(destination.to_str().unwrap(), &manifest).unwrap();
        assert!(matches!(restored.geometry(1, 7), Some(Geometry::Loaded(_))));
        assert_eq!(restored.usage().member_reads, 1);
        std::fs::write(destination.join("parts/pin.P21"), step.as_bytes()).unwrap();
        assert!(assembly.reopen_selection(destination.to_str().unwrap(), &manifest).is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_charges_member_documents_once_without_following_them() {
        use step_links::{Geometry, Limits, inspect};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap();
        let pin = solidcraft_kernel::step_export(&[&block], "pin").unwrap();
        let (before, tail) = pin.split_once("PRODUCT_DEFINITION(").unwrap();
        let (params, after) = tail.split_once(");").unwrap();
        let pin = format!(
            "{before}PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS({params},(#90001,#90002));
#90001=DOCUMENT_FILE('inner.p21','',$,#90003,'',$);
#90002=DOCUMENT_FILE('other.step','',$,#90003,'',$);
#90003=DOCUMENT_TYPE('digital file');{after}"
        );
        std::fs::write(dir.path().join("parts/pin.step"), pin).unwrap();

        // The parent has three instances and one document. The shared member adds one instance and two documents.
        let limited = inspect(LINKED_STEP, Limits { references: 6, ..Default::default() }).unwrap();
        assert!(matches!(limited.load_branch(root, 0), Err(e) if e.to_string().contains("references")));
        let assembly = inspect(LINKED_STEP, Limits { references: 7, ..Default::default() }).unwrap();
        let selected = assembly.load_branch(root, 0).unwrap();
        assert_eq!(selected.usage().references, 7);
        assert_eq!(selected.usage().member_reads, 1);
        assert!(matches!(selected.geometry(1, 7), Some(Geometry::Loaded(_))));
        assert!(matches!(selected.geometry(2, 7), Some(Geometry::Loaded(_))));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_loads_only_the_selected_occurrences_and_charges_a_shared_part_once() {
        use solidcraft_kernel::api::record::step::product::{Frame, Transformation};
        use step_links::{Geometry, Limits, inspect};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let parts = dir.path().join("parts");
        std::fs::create_dir(&parts).unwrap();
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(2., 3., 4.)).unwrap();
        let pin = solidcraft_kernel::step_export(&[&block], "pin").unwrap();
        std::fs::write(parts.join("pin.step"), &pin).unwrap();
        // One 2 x 3 x 4 mm part. Its left occurrence is 3 cm from the origin.
        let parent = std::str::from_utf8(LINKED_STEP).unwrap().replace(
            "ENDSEC;END-ISO",
            "#11=SHAPE_REPRESENTATION('',(#13),$);
#12=SHAPE_REPRESENTATION('',(#14),#21);
#13=AXIS2_PLACEMENT_3D('',#15,$,$);
#14=AXIS2_PLACEMENT_3D('',#16,$,$);
#15=CARTESIAN_POINT('',(0.,0.,0.));
#16=CARTESIAN_POINT('',(3.,0.,0.));
#17=PRODUCT_DEFINITION_SHAPE('','',#9);
#18=ITEM_DEFINED_TRANSFORMATION('','',#13,#14);
#19=(REPRESENTATION_RELATIONSHIP('','',#11,#12)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#18)SHAPE_REPRESENTATION_RELATIONSHIP());
#20=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#19,#17);
#21=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#22))REPRESENTATION_CONTEXT('',''));
#22=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));
ENDSEC;END-ISO",
        );
        let bytes = parent.len() + pin.len();
        let assembly = inspect(parent.as_bytes(), Limits { bytes, ..Default::default() }).unwrap();
        let left = assembly.load_branch(root, 1).unwrap();
        assert!(matches!(left.geometry(1, 7), Some(Geometry::Loaded(_))));
        assert!(matches!(left.geometry(2, 7), Some(Geometry::Pending)));
        assert_eq!(left.excluded().collect::<Vec<_>>(), [0, 2]);
        let all = assembly.load_branch(root, 0).unwrap();
        let Some(Geometry::Loaded(first)) = all.geometry(1, 7) else { panic!("missing left pin") };
        let Some(Geometry::Loaded(second)) = all.geometry(2, 7) else { panic!("missing right pin") };
        assert!(std::sync::Arc::ptr_eq(&first, &second));
        let bounds = first.import.bodies[0].body.exact_bounds().unwrap();
        assert!((bounds.max.z - bounds.min.z - 4.0).abs() < 1e-8);
        let tree = assembly.structure();
        let link = &tree.links[tree.occurrences[0].placements[0]];
        let Some(Transformation::Items { item_2: Frame::Placement(at), .. }) = &link.transformation else { panic!("missing placement") };
        assert_eq!(at.origin, [30., 0., 0.]);
        assert!(tree.occurrences[1].placements.is_empty());

        for limits in [
            Limits { bytes: bytes - 1, ..Default::default() },
            Limits { entities: 22, ..Default::default() },
            Limits { geometry_bytes: 1, ..Default::default() },
        ] {
            let inventory = inspect(parent.as_bytes(), limits).unwrap();
            assert!(inventory.load_branch(root, 0).is_err());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_skips_unselected_documents_and_distinguishes_unavailable_parts() {
        use step_links::{Geometry, Limits, inspect};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let parent = std::str::from_utf8(LINKED_STEP).unwrap().replace(
            "ENDSEC;END-ISO",
            "#11=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('spare','',#5,$,(#12,#13));
#12=DOCUMENT_FILE('broken.stp','',$,#8,'',$);
#13=DOCUMENT_FILE('../outside.step','',$,#8,'',$);
ENDSEC;END-ISO",
        );
        std::fs::write(dir.path().join("broken.stp"), b"bad").unwrap();
        let assembly = inspect(parent.as_bytes(), Limits { bytes: parent.len(), ..Default::default() }).unwrap();
        let frame = assembly.load_branch(root, 0).unwrap();
        assert!(matches!(frame.geometry(1, 7), Some(Geometry::Missing)));
        assert!(matches!(frame.geometry(3, 12), Some(Geometry::Pending)));
        assert!(assembly.load_branch(root, 3).is_err(), "reading the spare would exceed the shared byte limit");
        let inventory = inspect(parent.as_bytes(), Limits::default()).unwrap();
        let spare = inventory.load_branch(root, 3).unwrap();
        assert!(matches!(spare.geometry(3, 12), Some(Geometry::Unreadable(_))));
        assert!(matches!(spare.geometry(3, 13), Some(Geometry::Unreadable(_))));
        assert_eq!(inventory.documents(2).map(|d| d.path.as_str()).collect::<Vec<_>>(), ["broken.stp", "../outside.step"]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_counts_depth_and_references_across_the_file_boundary() {
        use step_links::{Limits, inspect};
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        // Both files separately fit a depth of one. In the parent the frame is already a child.
        std::fs::write(dir.path().join("parts/pin.step"), frame_step()).unwrap();
        for (limits, resource) in
            [(Limits { depth: 1, ..Default::default() }, "depth"), (Limits { references: 4, ..Default::default() }, "references")]
        {
            let assembly = inspect(LINKED_STEP, limits).unwrap();
            let result = assembly.load_branch(dir.path().to_str().unwrap(), 1);
            assert!(matches!(result, Err(e) if e.to_string().contains(resource)));
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_step_does_not_follow_a_folder_link_outside_the_assembly() {
        use step_links::{Geometry, inspect};
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("parts")).unwrap();
        std::fs::write(outside.path().join("pin.step"), b"outside").unwrap();
        let inventory = inspect(LINKED_STEP, step_links::Limits { bytes: LINKED_STEP.len(), ..Default::default() }).unwrap();
        let branch = inventory.load_branch(dir.path().to_str().unwrap(), 0).unwrap();
        assert!(matches!(branch.geometry(1, 7), Some(Geometry::Unreadable(_))));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cancelling_a_linked_step_read_returns_no_partial_selection() {
        use solidcraft_kernel::watch;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        struct Stop(AtomicBool);
        impl watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed)
            }
            fn progress(&self, stage: &'static str, _: usize, _: usize) {
                if stage == "reading STEP member" {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        std::fs::write(dir.path().join("parts/pin.step"), [b' '; 20_000]).unwrap();
        let assembly = step_links::inspect(LINKED_STEP, Default::default()).unwrap();
        let result = watch::watching(Arc::new(Stop(AtomicBool::new(false))), || assembly.load_branch(dir.path().to_str().unwrap(), 0));
        assert!(matches!(result, Err(e) if e.to_string().contains("cancelled")));
        assert_eq!(assembly.branch(0).unwrap(), 0..3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_reopens_only_the_saved_occurrence_of_the_original_delivery() {
        use crate::linked_step_fixture::{member, parent};
        use solidcraft_kernel::api::record::step::product::{Frame, Transformation};
        use step_links::{Assembly, Geometry, inspect};

        fn position(assembly: &Assembly<'_>, row: usize) -> f64 {
            let tree = assembly.structure();
            let occurrence = &tree.occurrences[assembly.instances()[row].occurrence.unwrap()];
            let link = &tree.links[occurrence.placements[0]];
            let Some(Transformation::Items { item_2: Frame::Placement(at), .. }) = &link.transformation else { panic!("missing placement") };
            at.origin[0]
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let part = "parts/pin-000.step";
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        std::fs::write(dir.path().join(part), member(0, 64 * 1024).unwrap()).unwrap();
        let original = parent(1, 2, None).unwrap().replace("(10.,0.,0.)", "(80.,0.,0.)");
        let destination = dir.path().join("selection");
        let folder = destination.to_str().unwrap();
        inspect(original.as_bytes(), Default::default()).unwrap().load_branch(root, 2).unwrap().save(&destination).unwrap();

        let bytes = std::fs::read(destination.join("assembly.step")).unwrap();
        let manifest = std::fs::read(destination.join("selection.json")).unwrap();
        let inventory = inspect(&bytes, Default::default()).unwrap();
        let restored = inventory.reopen_selection(folder, &manifest).unwrap();
        assert_eq!([position(&inventory, 1), position(&inventory, 2)], [0., 80.]);
        assert_eq!(restored.excluded_paths().collect::<Vec<_>>(), [0]);
        assert!(matches!(restored.geometry(1, 1003), Some(Geometry::Pending)));
        assert!(matches!(restored.geometry(2, 1003), Some(Geometry::Loaded(_))));
        assert_eq!(restored.usage().member_reads, 1);

        // Swap occurrence ids and their references together. The same two
        // placements now occur in reverse order, with identical row counts.
        let reversed = original.replace("#10002", "#99999").replace("#10012", "#10002").replace("#99999", "#10012");
        let revised = inspect(reversed.as_bytes(), Default::default()).unwrap();
        assert_eq!(revised.instances().len(), inventory.instances().len());
        assert!(matches!(revised.reopen_selection(folder, &manifest), Err(e) if e.to_string().contains("stale")));
        assert_eq!([position(&revised, 1), position(&revised, 2)], [80., 0.]);

        // Another delivery has the same parent and filenames but different
        // part bytes. Copying its manifest alone must not select the first pin.
        let other = dir.path().join("other");
        let replacement = member(1, 64 * 1024).unwrap();
        std::fs::write(dir.path().join(part), &replacement).unwrap();
        inventory.load_branch(root, 1).unwrap().save(&other).unwrap();
        let foreign = std::fs::read(other.join("selection.json")).unwrap();
        assert!(matches!(inventory.reopen_selection(folder, &foreign), Err(e) if e.to_string().contains("stale")));
        std::fs::write(destination.join(part), replacement).unwrap();
        assert!(matches!(inventory.reopen_selection(folder, &manifest), Err(e) if e.to_string().contains("stale")));
        assert_eq!(inventory.branch(0).unwrap(), 0..3);
        assert_eq!(position(&inventory, 2), 80.);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_rejects_unverifiable_selections_before_loading_members() {
        use serde_json::json;
        use step_links::{Limits, inspect};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        std::fs::write(dir.path().join("parts/pin.step"), frame_step()).unwrap();
        let destination = dir.path().join("selection");
        inspect(LINKED_STEP, Limits::default()).unwrap().load_branch(root, 2).unwrap().save(&destination).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(destination.join("selection.json")).unwrap()).unwrap();
        // Any member read would hit the byte limit before checking its digest.
        let inventory = inspect(LINKED_STEP, Limits { bytes: LINKED_STEP.len(), ..Default::default() }).unwrap();
        let reject = |value: &serde_json::Value| {
            let result = inventory.reopen_selection(destination.to_str().unwrap(), &serde_json::to_vec(value).unwrap());
            assert!(matches!(result, Err(e) if e.to_string().contains("stale")), "{value}");
        };
        let mut legacy = manifest.clone();
        legacy.as_object_mut().unwrap().remove("version");
        legacy.as_object_mut().unwrap().remove("parent_sha256");
        legacy["documents"][0].as_object_mut().unwrap().remove("sha256");
        reject(&legacy);
        for (field, value) in [
            ("version", json!(2)),
            ("parent", json!("../assembly.step")),
            ("parent_sha256", json!("0".repeat(64))),
            ("excluded_rows", json!([1, 0])),
            ("excluded_rows", json!([0, 1, 3])),
            ("excluded_rows", json!([0, 1, 1])),
            ("excluded_rows", json!([1])),
            ("excluded_paths", json!([1])),
            ("documents", json!([])),
        ] {
            let mut bad = manifest.clone();
            bad[field] = value;
            reject(&bad);
        }
        for (field, value) in [("document", json!(8)), ("definition", json!(3)), ("sha256", json!(null)), ("path", json!("../pin.step"))] {
            let mut bad = manifest.clone();
            bad["documents"][0][field] = value;
            reject(&bad);
        }
        assert_eq!(inventory.branch(0).unwrap(), 0..3);

        // Even a matching fingerprint cannot authorize following a symlink.
        #[cfg(unix)]
        {
            std::fs::rename(destination.join("parts"), destination.join("saved-parts")).unwrap();
            std::os::unix::fs::symlink(dir.path().join("parts"), destination.join("parts")).unwrap();
            let fresh = inspect(LINKED_STEP, Limits::default()).unwrap();
            let result = fresh.reopen_selection(destination.to_str().unwrap(), &serde_json::to_vec(&manifest).unwrap());
            assert!(matches!(result, Err(e) if e.to_string().contains("stale")));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_multi_selection_keeps_missing_references_on_save() {
        use step_links::{Geometry, Limits, inspect};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        let pin = frame_step();
        std::fs::write(dir.path().join("parts/pin.step"), &pin).unwrap();
        let parent = std::str::from_utf8(LINKED_STEP).unwrap().replace(
            "ENDSEC;END-ISO",
            "#11=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('spare','',#5,$,(#12));
#12=DOCUMENT_FILE('parts/missing.step','',$,#8,'',$);
#13=NEXT_ASSEMBLY_USAGE_OCCURRENCE('S','Spare','',#3,#11,$);
ENDSEC;END-ISO",
        );
        let assembly = inspect(parent.as_bytes(), Limits { bytes: parent.len() + pin.len(), ..Default::default() }).unwrap();
        let selection = assembly.load_branches(root, &[3, 1, 1], None).unwrap();
        assert_eq!(selection.usage().member_reads, 1);
        assert_eq!(selection.usage().definitions_loaded, 1);
        assert_eq!(selection.usage().expanded_bytes, parent.len() + pin.len());
        assert!(matches!(selection.geometry(2, 7), Some(Geometry::Pending)));
        assert!(matches!(selection.geometry(3, 12), Some(Geometry::Missing)));
        let destination = dir.path().join("selection");
        selection.save(&destination).unwrap();
        assert!(selection.save(&destination).is_err());
        let saved = std::fs::read(destination.join("assembly.step")).unwrap();
        assert_eq!(saved, parent.as_bytes());
        assert_eq!(std::fs::read(destination.join("parts/pin.step")).unwrap(), pin.as_bytes());
        assert!(!destination.join("parts/missing.step").exists());
        let bytes = std::fs::read(destination.join("selection.json")).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest["excluded_rows"], serde_json::json!([0, 2]));
        assert_eq!(manifest["excluded_paths"], serde_json::json!([1]));
        assert_eq!(manifest["documents"][1]["state"], "missing");
        let reopened = inspect(&saved, Limits::default()).unwrap();
        assert_eq!(reopened.instances(), assembly.instances());
        assert_eq!(reopened.documents(2).next().unwrap().path, "parts/missing.step");
        let complete = reopened.load_branches(destination.to_str().unwrap(), &[1, 0, 2], None).unwrap();
        assert_eq!(complete.usage().definitions_loaded, 1);
        assert_eq!(complete.excluded().count(), 0);
        assert!(matches!(complete.geometry(3, 12), Some(Geometry::Missing)));
        std::fs::write(destination.join("parts/missing.step"), &pin).unwrap();
        let restored = reopened.reopen_selection(destination.to_str().unwrap(), &bytes).unwrap();
        assert_eq!(restored.excluded_paths().collect::<Vec<_>>(), [1]);
        assert!(matches!(restored.geometry(1, 7), Some(Geometry::Loaded(_))));
        assert!(matches!(restored.geometry(2, 7), Some(Geometry::Pending)));
        assert!(matches!(restored.geometry(3, 12), Some(Geometry::Missing)));
        assert_eq!(restored.usage().member_reads, 1);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_shares_reads_but_separates_revisions_representations_and_units() {
        use step_links::{Geometry, Limits, inspect};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::create_dir(dir.path().join("parts")).unwrap();
        std::fs::write(dir.path().join("parts/pin.step"), frame_step()).unwrap();
        let parent = std::str::from_utf8(LINKED_STEP).unwrap().replace(
            "ENDSEC;END-ISO",
            "#11=PRODUCT_DEFINITION_FORMATION('C','',#4);
#12=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#11,$,(#7));
#13=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#5,$,(#14,#15));
#14=DOCUMENT_FILE('./parts/pin.step','',$,#8,'',$);
#15=DOCUMENT_FILE('parts/alternative.step','',$,#8,'',$);
#16=PRODUCT_DEFINITION_SHAPE('','',#13);
#17=SHAPE_DEFINITION_REPRESENTATION(#16,#18);
#18=SHAPE_REPRESENTATION('alternate',(),#19);
#19=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#20))REPRESENTATION_CONTEXT('',''));
#20=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.CENTI.,.METRE.));
ENDSEC;END-ISO",
        );
        let assembly = inspect(parent.as_bytes(), Limits::default()).unwrap();
        assert_eq!(assembly.revision(2), Some("C"));
        let selected = assembly.load_branches(root, &[1, 2, 3, 4], Some(&[7, 14])).unwrap();
        assert_eq!(selected.usage().member_reads, 1, "one resolved file");
        assert_eq!(selected.usage().definitions_loaded, 3);
        assert!(matches!(selected.geometry(4, 15), Some(Geometry::Pending)));
        assert!(assembly.load_branches(root, &[1], Some(&[15])).is_err());
        assert!(assembly.load_branches(root, &[1, usize::MAX], None).is_err());
        let feature = |row, id| match selected.geometry(row, id) {
            Some(Geometry::Loaded(feature)) => feature,
            _ => panic!("missing selected pin"),
        };
        let left = feature(1, 7);
        assert!(std::sync::Arc::ptr_eq(&left, &feature(2, 7)));
        assert!(!std::sync::Arc::ptr_eq(&left, &feature(3, 7)));
        assert!(!std::sync::Arc::ptr_eq(&left, &feature(4, 14)));
        let destination = dir.path().join("selection");
        selected.save(&destination).unwrap();
        let manifest = std::fs::read(destination.join("selection.json")).unwrap();
        let restored = assembly.reopen_selection(destination.to_str().unwrap(), &manifest).unwrap();
        assert_eq!(restored.usage().member_reads, 1);
        assert_eq!(restored.usage().definitions_loaded, 3);
        assert!(matches!(restored.geometry(4, 15), Some(Geometry::Pending)));
    }

    #[test]
    fn cancelling_the_step_tree_walk_stops_before_geometry() {
        use solidcraft_kernel::watch;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        struct Stop(AtomicBool);
        impl watch::Watch for Stop {
            fn cancelled(&self) -> bool {
                self.0.load(Ordering::Relaxed)
            }
            fn progress(&self, stage: &'static str, _: usize, _: usize) {
                if stage == "expanding STEP assembly" {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
        }
        let result = watch::watching(Arc::new(Stop(AtomicBool::new(false))), || step_links::inspect(LINKED_STEP, Default::default()));
        assert!(matches!(result, Err(e) if e.to_string().contains("cancelled")));
        assert_eq!(step_links::inspect(LINKED_STEP, Default::default()).unwrap().instances().len(), 3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn linked_step_workload_selects_three_paths_but_reads_two_members() {
        use crate::linked_step_fixture::{member, parent};
        use solidcraft_kernel::api::record::step::product::{Frame, Transformation};
        use step_links::{Geometry, Limits, inspect};

        // Same generator as the manual workload. Only two small members
        // exist. Paths 0 and 4 share pin 0, path 9 uses pin 1.
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        let parts = dir.path().join("parts");
        std::fs::create_dir(&parts).unwrap();
        const SIZE: usize = 64 * 1024;
        for i in [0, 1] {
            let bytes = member(i, SIZE).unwrap();
            assert_eq!(bytes.len(), SIZE);
            std::fs::write(parts.join(format!("pin-{i:03}.step")), bytes).unwrap();
        }
        let bytes = parent(4, 10, None).unwrap();
        let inventory = inspect(bytes.as_bytes(), Limits::default()).unwrap();
        assert_eq!(inventory.instances().len(), 11);
        let paths: Vec<_> = inventory.paths().map(|(row, _)| row).collect();
        let selected = inventory.load_branches(root, &[paths[0], paths[4], paths[9]], None).unwrap();
        assert_eq!(selected.excluded_paths().collect::<Vec<_>>(), [1, 2, 3, 5, 6, 7, 8]);
        assert_eq!(selected.usage().member_bytes, 2 * SIZE);
        assert_eq!(selected.usage().member_reads, 2);
        assert_eq!(selected.usage().definitions_loaded, 2);
        assert_eq!(selected.usage().expanded_bytes, bytes.len() + 2 * SIZE);
        let Some(Geometry::Loaded(pin)) = selected.geometry(10, 1013) else { panic!("pin 1 not loaded") };
        let bounds = pin.import.bodies[0].body.exact_bounds().unwrap();
        assert!((bounds.max.z - bounds.min.z - 2.).abs() < 1e-8);
        let tree = inventory.structure();
        let link = &tree.links[tree.occurrences[9].placements[0]];
        let Some(Transformation::Items { item_2: Frame::Placement(at), .. }) = &link.transformation else { panic!("pin 1 not placed") };
        assert_eq!(at.origin, [90., 0., 0.]);
        assert!(matches!(selected.geometry(3, 1023), Some(Geometry::Pending)));

        let missing = parent(4, 10, Some(1)).unwrap();
        let inventory = inspect(missing.as_bytes(), Limits::default()).unwrap();
        let repeated = inventory.load_branch(root, 0).unwrap();
        assert_eq!(inventory.instances().len(), 11);
        assert_eq!((1..=10).filter(|row| matches!(repeated.geometry(*row, 1013), Some(Geometry::Missing))).count(), 3);
        assert_eq!(repeated.usage().member_reads, 1);
        let limited = inspect(bytes.as_bytes(), Limits { bytes: bytes.len() + 2 * SIZE - 1, ..Default::default() }).unwrap();
        assert!(limited.load_branches(root, &[1, 5, 10], None).is_err());
    }

    /// A frame holding a plate and two posts, whose solids carry the names of the last feature
    /// that made them, as some CAD systems write them; as STEP text.
    fn frame_step() -> String {
        use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};
        let plate = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let post = box_solid(Vec3::ZERO, Vec3::new(2.0, 2.0, 8.0)).unwrap();
        let at = |x: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, 0.0, 0.0, 1.0]];
        let part = |name: &str, label: &str, body| ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: name.into(),
            bodies: vec![ExportBody { name: label.into(), body, color: None }],
            children: Vec::new(),
        };
        let products = vec![
            ExportProduct {
                part_number: String::new(),
                revision: String::new(),
                name: "Frame".into(),
                bodies: Vec::new(),
                children: vec![(1, at(0.0), "Plate-1".into()), (2, at(20.0), "Post-1".into()), (2, at(30.0), "Post-2".into())],
            },
            part("Plate", "Cut-Extrude3", &plate),
            part("Post", "Boss-Extrude1", &post),
        ];
        step_export_products(&products, 0, &StepHeader::default()).unwrap()
    }

    /// Automatic names keep meaningful solid labels and replace placeholders with part names.
    /// Explicit choices still select the solid, product or occurrence.
    #[test]
    fn step_import_names_follow_the_choice() {
        let text = frame_step();
        let names = |text: &str, choice| step_import_feature_named(text.as_bytes(), "frame.step", choice).unwrap().body_names;
        assert_eq!(names(&text, StepNames::Solid), ["Cut-Extrude3", "Boss-Extrude1", "Boss-Extrude1"]);
        assert_eq!(names(&text, StepNames::Product), ["Plate", "Post", "Post"]);
        assert_eq!(names(&text, StepNames::Instance), ["Plate-1", "Post-1", "Post-2"]);
        // Meaningful solid names survive automatic naming, including SolidCraft exports.
        assert_eq!(step_import_feature(text.as_bytes(), "frame.step").unwrap().body_names, names(&text, StepNames::Solid));
        let generic = text.replace("'Cut-Extrude3'", "'Body1'").replace("'Boss-Extrude1'", "'Body 2 (3)'");
        assert_eq!(step_import_feature(generic.as_bytes(), "frame.step").unwrap().body_names, ["Plate", "Post", "Post"]);
        assert_eq!(names(&generic, StepNames::Solid), ["Body1", "Body 2 (3)", "Body 2 (3)"]);
        let named = generic.replace("'Body1'", "'Body housing'");
        assert_eq!(names(&named, StepNames::Auto), ["Body housing", "Post", "Post"]);
        // Some surface exports label only the faces, leaving their owning models `NONE`.
        let faces = text.replace("ADVANCED_FACE('',", "ADVANCED_FACE('Inspection surface',");
        assert_ne!(faces, text, "the fixture has named faces");
        assert_eq!(names(&faces, StepNames::Auto), ["Cut-Extrude3", "Boss-Extrude1", "Boss-Extrude1"]);
        let surfaces = faces.replace("'Cut-Extrude3'", "' nOnE '").replace("'Boss-Extrude1'", "'NONE'");
        assert_eq!(names(&surfaces, StepNames::Auto), ["Inspection surface", "Inspection surface", "Inspection surface"]);
        assert_eq!(names(&surfaces, StepNames::Solid), ["nOnE", "NONE", "NONE"]);
        assert_eq!(names(&surfaces, StepNames::Product), ["Plate", "Post", "Post"]);
        assert_eq!(names(&surfaces, StepNames::Instance), ["Plate-1", "Post-1", "Post-2"]);
        let mixed = surfaces.replacen("ADVANCED_FACE('Inspection surface',", "ADVANCED_FACE('Other surface',", 1);
        assert_eq!(names(&mixed, StepNames::Auto), ["nOnE", "Inspection surface", "Inspection surface"]);
        let missing = surfaces.replacen("ADVANCED_FACE('Inspection surface',", "ADVANCED_FACE('',", 1);
        assert_eq!(names(&missing, StepNames::Auto), ["nOnE", "Inspection surface", "Inspection surface"]);
        for label in ["Body1", " NoNe ", "  "] {
            let unnamed = surfaces.replace("ADVANCED_FACE('Inspection surface',", &format!("ADVANCED_FACE('{label}',"));
            assert_eq!(names(&unnamed, StepNames::Auto), ["nOnE", "NONE", "NONE"]);
        }
        let mut body = step_import_feature(mixed.as_bytes(), "frame.step").unwrap().import.bodies[0].clone();
        assert_eq!(body.common_face_name, None);
        body.path = vec!["Part".into()];
        body.instance = Some("Part-1".into());
        assert_eq!(body_name(&body, StepNames::Auto, false), "nOnE", "without a shared face name, preserve the source label");
        body.path.clear();
        assert_eq!(body_name(&body, StepNames::Auto, false), "nOnE", "an instance does not replace an unchanged source label");
        // The timeline entry is the root product's name whatever the bodies are called.
        for choice in [StepNames::Auto, StepNames::Solid, StepNames::Product, StepNames::Instance] {
            assert_eq!(step_import_feature_named(text.as_bytes(), "frame.step", choice).unwrap().name, "Frame");
        }
        // A product the file leaves unnamed says nothing: its bodies keep the solid's name.
        let unnamed = text.replace("PRODUCT('','Plate',", "PRODUCT('(unnamed)','(unnamed)',");
        assert_eq!(names(&unnamed, StepNames::Product), ["Cut-Extrude3", "Post", "Post"]);
        // A part file has no occurrence: the instance choice gives the product's name.
        let (_, m) = model();
        let part = String::from_utf8(export(&m.state(), &[], Format::STEP, "Bracket").unwrap()).unwrap();
        assert_eq!(names(&part, StepNames::Solid), ["Body1"]);
        assert_eq!(names(&part, StepNames::Product), ["Bracket"]);
        assert_eq!(names(&part, StepNames::Instance), ["Bracket"]);
        assert_eq!(names(&part, StepNames::Auto), ["Bracket"]);
        assert_eq!(StepNames::parse(" AuTo "), Some(StepNames::Auto));
        assert_eq!(StepNames::parse(" Product "), Some(StepNames::Product));
        assert_eq!(StepNames::parse("INSTANCE"), Some(StepNames::Instance));
        assert_eq!(StepNames::parse("label"), None);
    }

    /// The frame as SolidWorks would write it: automatic names pass over the last feature's name,
    /// whichever part of the header names the program, and keep a name somebody chose.
    #[test]
    fn a_solidworks_files_feature_names_give_way_to_the_parts() {
        let ours = frame_step();
        let text = ours.replace("'SolidCraft'", "'SolidWorks 2021'");
        assert_ne!(ours, text, "the header names the program");
        let names = |text: &str, choice| step_import_feature_named(text.as_bytes(), "frame.step", choice).unwrap().body_names;
        assert_eq!(names(&text, StepNames::Auto), ["Plate", "Post", "Post"]);
        assert_eq!(names(&text, StepNames::Solid), ["Cut-Extrude3", "Boss-Extrude1", "Boss-Extrude1"]);
        let before = |text: &str| names_with_solidworks_features(&step_import_feature(text.as_bytes(), "frame.step").unwrap().import, false);
        assert_eq!(before(&text), Some(names(&text, StepNames::Solid)));
        assert_eq!(before(&ours), None);
        // A name of the user's own stays.
        let chosen = text.replace("'Cut-Extrude3'", "'Mirror'").replace("'Boss-Extrude1'", "'Fillet gauge 5'");
        assert_eq!(names(&chosen, StepNames::Auto), ["Mirror", "Fillet gauge 5", "Fillet gauge 5"]);
        for name in ["Chamfer8", "Fillet1", "Sharp Edges", "Boss-Extrude1", "Cut-Extrude12", "LPattern1[2]", "CirPattern3", " mirror2 "] {
            assert!(solidworks_feature_name(name), "{name:?}");
        }
        for name in [
            "",
            "Chamfer",
            "8",
            "Shell",
            "Fillet gauge 5",
            "Bracket2",
            "Mirror bracket 2",
            "Fillet1 left",
            "LPattern[2]",
            "Fillet1[a]",
            "Fillet1[]",
            "]",
        ] {
            assert!(!solidworks_feature_name(name), "{name:?}");
        }
    }

    fn stl_volume(bytes: &[u8]) -> f64 {
        read_stl(bytes)
            .unwrap()
            .iter()
            .map(|t| {
                let p = |k: usize| Vec3::new(t[k][0] as f64, t[k][1] as f64, t[k][2] as f64);
                p(0).dot(p(1).cross(p(2))) / 6.0
            })
            .sum()
    }

    /// A filleted box, a cylinder and a torus: bodies whose faces are curved and meshed apart.
    fn curved_bodies() -> Model {
        let mut doc = Document::new("t");
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "40".into(),
                width: "30".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![solidcraft_doc::Position(Vec3::new(0.0, 0.0, 5.0))],
                radius: "4".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: true,
                edge_radii: Vec::new(),
                overflow: solidcraft_doc::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::new(80.0, 0.0, 0.0)),
                axis: solidcraft_doc::dir_expr(Vec3::Z),
                radius: "6".into(),
                height: "15".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Torus {
                center: point_expr(Vec3::new(0.0, 80.0, 0.0)),
                major: "12".into(),
                minor: "3".into(),
                operation: Operation::NewBody,
            },
            None,
        )
        .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        m
    }

    /// The smallest angle (degrees) of each triangle of an STL file.
    fn stl_smallest_angles(bytes: &[u8]) -> Vec<f64> {
        read_stl(bytes)
            .unwrap()
            .iter()
            .map(|t| {
                let p = |k: usize| Vec3::new(t[k][0] as f64, t[k][1] as f64, t[k][2] as f64);
                let corner = |a: Vec3, b: Vec3, c: Vec3| {
                    let (u, v) = (b - a, c - a);
                    u.cross(v).len().det_atan2(u.dot(v)).to_degrees()
                };
                let (a, b, c) = (p(0), p(1), p(2));
                corner(a, b, c).min(corner(b, c, a)).min(corner(c, a, b))
            })
            .collect()
    }

    /// The smallest angle the mesh export asks for: `MeshSpec::chord`'s default.
    const EXPORT_MIN_ANGLE: f64 = solidcraft_kernel::MESH_MIN_ANGLE;

    /// How far an STL corner's angle may move from the mesh's own when the coordinates are
    /// rounded to `f32` (a relative 6e-8 of each coordinate, on parts of 10 to 30 mm with sides
    /// of a tenth of a millimetre or more: under 1e-4 degrees).
    const F32_ANGLE_SLACK: f64 = 1e-3;

    /// A part's export mesh placed ([`PartMesh::placed`]) is its first placement's, moved: the
    /// same triangles, its points moved by the placement, the same notes, and the part meshed
    /// once for every placement.
    #[test]
    fn a_placed_copys_export_mesh_is_its_originals_moved() {
        let part = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
        let share = PartMesh::new(part.clone());
        let (angle, shift) = (0.7f64, Vec3::new(50.0, -20.0, 5.0));
        let (c, s) = (angle.det_cos(), angle.det_sin());
        let t = [[c, s, 0., 0.], [-s, c, 0., 0.], [0., 0., 1., 0.], [shift.x, shift.y, shift.z, 1.]];
        let spec = solidcraft_kernel::MeshSpec::chord(part.size() * 2e-4);
        let (original, stats) = part.export_mesh(&spec).unwrap();
        for _ in 0..2 {
            let (m, notes) = share.placed(&spec, solidcraft_kernel::PlanarFaces::Shaped, Some(&t)).unwrap().unwrap();
            assert_eq!(m.triangles, original.triangles);
            assert_eq!(m.tri_face, original.tri_face);
            assert_eq!(notes, mesh_notes(&stats, &spec));
            let placed = solidcraft_kernel::placed_mesh(&original, &t).unwrap();
            let far = m.positions.iter().zip(&placed.positions).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max);
            assert!(far < 1e-9, "{far}");
        }
        assert_eq!(share.made.lock().unwrap().len(), 1, "meshed once for both copies");
    }

    /// A part keeps its export meshes by spec: asked again, the same mesh without meshing again;
    /// another spec meshes anew.
    #[test]
    fn a_part_keeps_its_export_meshes_by_spec() {
        let kept = PartMesh::new(solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap());
        let (a, b) =
            (solidcraft_kernel::MeshSpec::chord(0.01), solidcraft_kernel::MeshSpec { min_angle: 20.0, ..solidcraft_kernel::MeshSpec::chord(0.01) });
        let first = kept.mesh(&a, solidcraft_kernel::PlanarFaces::Shaped).unwrap();
        let again = kept.mesh(&a, solidcraft_kernel::PlanarFaces::Shaped).unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &again));
        assert_eq!(kept.made.lock().unwrap().len(), 1, "one spec, one meshing");
        let _ = kept.mesh(&b, solidcraft_kernel::PlanarFaces::Shaped).unwrap();
        assert_eq!(kept.made.lock().unwrap().len(), 2);
    }

    /// A face left short of the angle is said to be short of it; one whose shaping a bound stopped
    /// after it reached the angle is said to reach it, for information. A mesh with nothing to
    /// report has no notes.
    #[test]
    fn notes_say_short_only_for_a_face_under_the_angle() {
        let spec = solidcraft_kernel::MeshSpec::chord(0.01);
        assert!(mesh_notes(&solidcraft_kernel::PlanStats::default(), &spec).is_empty());
        let unshaped = |face: usize, smallest_angle: f64| solidcraft_kernel::Unshaped {
            face,
            smallest_angle,
            limits: vec![solidcraft_kernel::ShapeLimit::Rounds],
        };
        let stats = solidcraft_kernel::PlanStats { unshaped: vec![unshaped(3, 18.5), unshaped(7, 27.25)], ..Default::default() };
        let notes = mesh_notes(&stats, &spec);
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("face 3: smallest angle 18.50°, short of the 25° asked"), "{}", notes[0]);
        assert!(!notes[1].contains("short"), "{}", notes[1]);
        // #31760: it says first that the face reaches the angle, and that the line is information.
        assert_eq!(notes[1], "face 7: reaches the 25° asked (smallest angle 27.25°); its shaping stopped at a bound (Rounds), for information only");
    }

    /// A closed mesh has no unsealed note; one missing a triangle (a hole) or with a fin on a side
    /// (three triangles on it) has one, counting each kind and naming where. Two vertices that
    /// round to one f32 point are one in a file that stores f32 (they would seal a side there).
    #[test]
    fn an_unsealed_mesh_is_noted_and_a_closed_one_is_not() {
        let p =
            vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 1.0, 1.0)];
        let tetra = vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        assert_eq!(unsealed_note(&p, &tetra, false), None);
        let note = unsealed_note(&p, &tetra[..3], false).unwrap();
        assert!(note.contains("3 sides used by one triangle only (a hole)") && !note.contains("more than two"), "{note}");
        let mut fin = tetra.clone();
        fin.push([1, 2, 4]);
        let note = unsealed_note(&p, &fin, false).unwrap();
        assert!(note.contains("1 side used by more than two triangles") && note.contains("2 sides used by one triangle only"), "{note}");
        // vertex 5 is vertex 3 moved less than an f32 step: one point in an f32 file
        let mut q = p.clone();
        q.push(Vec3::new(0.0, 0.0, 1.0 + 1e-12));
        let split = vec![[0, 2, 1], [0, 1, 3], [1, 2, 5], [2, 0, 5]];
        assert!(unsealed_note(&q, &split, false).is_some());
        assert_eq!(unsealed_note(&q, &split, true), None);
    }

    /// Closed bodies with curved faces (a cylinder's seam, a sphere's poles) and a box export as
    /// STL and 3MF with no unsealed note: no false alarm where faces are meshed apart.
    #[test]
    fn closed_bodies_export_with_no_unsealed_note() {
        let mut doc = Document::new("t");
        let mut add = |kind| {
            doc.add_feature(kind, None).unwrap();
        };
        add(FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "10".into(),
            width: "20".into(),
            height: "30".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        });
        add(FeatureKind::Cylinder {
            base: point_expr(Vec3::new(40.0, 0.0, 0.0)),
            axis: solidcraft_doc::dir_expr(Vec3::Z),
            radius: "6".into(),
            height: "15".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        });
        add(FeatureKind::Sphere { center: point_expr(Vec3::new(80.0, 0.0, 0.0)), radius: "7".into(), operation: Operation::NewBody });
        let mut m = Model::new();
        m.evaluate(&doc);
        assert_eq!(m.state().bodies.len(), 3);
        for format in [Format::STL_BINARY, Format::THREE_MF, Format::THREE_MF_TAGGED] {
            let (_, notes) = export_with_parts_noted(&m.state(), &[], &[], format, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
            assert!(notes.iter().all(|n| !n.contains("clean closed surface")), "{format:?}: {notes:?}");
        }
    }

    /// A 10 × 20 × 30 box exported as STL has no triangle sharper than the mesh export's smallest
    /// angle: every face goes through the mesh path (`solidcraft_kernel::services::tess::mesh`), planar ones too.
    /// On the display path (`Body::mesh`, before #15622) it was 12 triangles, two per face, 4 of
    /// them under 25° (the 10 × 30 faces' halves), the smallest 18.43° (atan(10/30)).
    #[test]
    fn a_box_exported_as_stl_has_no_triangle_under_the_smallest_angle() {
        let (_, m) = model();
        let bytes = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        let angles = stl_smallest_angles(&bytes);
        let smallest = angles.iter().copied().fold(f64::INFINITY, f64::min);
        let under = angles.iter().filter(|a| **a < EXPORT_MIN_ANGLE - F32_ANGLE_SLACK).count();
        assert!(under == 0, "{under} of {} triangles under {EXPORT_MIN_ANGLE}°, smallest {smallest}°", angles.len());
        assert!((stl_volume(&bytes) - 6000.0).abs() < 1e-2);
    }

    /// A cylinder (radius 6, height 15) exported as STL has no triangle sharper than the mesh
    /// export's smallest angle, its side and caps alike. On the display path (`Body::mesh`,
    /// before #15622) it was 4848 triangles, 4608 of them under 25°, the smallest 15.11°.
    #[test]
    fn a_cylinder_exported_as_stl_has_no_triangle_under_the_smallest_angle() {
        let mut doc = Document::new("t");
        doc.add_feature(
            FeatureKind::Cylinder {
                base: point_expr(Vec3::ZERO),
                axis: solidcraft_doc::dir_expr(Vec3::Z),
                radius: "6".into(),
                height: "15".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let bytes = export(&m.state(), &[], Format::STL_BINARY, "t").unwrap();
        let angles = stl_smallest_angles(&bytes);
        let smallest = angles.iter().copied().fold(f64::INFINITY, f64::min);
        let under = angles.iter().filter(|a| **a < EXPORT_MIN_ANGLE - F32_ANGLE_SLACK).count();
        assert!(under == 0, "{under} of {} triangles under {EXPORT_MIN_ANGLE}°, smallest {smallest}°", angles.len());
    }

    /// OBJ is welded as STL and 3MF are: a filleted box, a cylinder and a torus written as OBJ
    /// open again closed, with their STL export's volume, every face keeping its normals
    /// (#9074). Before, each face wrote its edge points again, a few ulps apart, and the file
    /// opened as an open mesh with no volume.
    #[test]
    fn obj_round_trip_of_curved_bodies_is_closed() {
        let m = curved_bodies();
        let st = m.state();
        let bytes = export(&st, &[], Format::OBJ, "t").unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.lines().filter(|l| l.starts_with("f ")).all(|l| l.matches("//").count() == 3), "every corner has a normal");
        let f = mesh_import_feature(&bytes, "parts.obj").unwrap();
        let mut d2 = Document::new("m");
        let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut m2 = Model::new();
        m2.evaluate(&d2);
        assert!(m2.result(id).unwrap().error.is_none());
        let st2 = m2.state();
        assert_eq!(st2.bodies.len(), 3);
        for (a, b) in st.bodies.iter().zip(&st2.bodies) {
            assert!(b.body.is_mesh() && b.body.is_closed_mesh(), "{} is not watertight", a.name);
            let v_stl = stl_volume(&export(&st, std::slice::from_ref(&a.name), Format::STL_BINARY, "t").unwrap());
            let v = solidcraft_kernel::measure(&b.body).unwrap().volume;
            assert!((v - v_stl).abs() <= 1e-6 * v_stl.abs(), "{}: {v} vs {v_stl}", a.name);
        }
    }

    /// Build → export 3MF → import → the same volume as the STL export, closed meshes, names.
    #[test]
    fn threemf_round_trip() {
        let m = curved_bodies();
        let st = m.state();
        assert_eq!(st.bodies.len(), 3);
        let bytes = export(&st, &[], Format::THREE_MF, "t").unwrap();
        let f = mesh_import_feature(&bytes, "/tmp/parts.3MF").unwrap();
        assert_eq!(f.body_names, st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
        let mut d2 = Document::new("m");
        let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut m2 = Model::new();
        m2.evaluate(&d2);
        assert!(m2.result(id).unwrap().error.is_none());
        let st2 = m2.state();
        assert_eq!(st2.bodies.len(), 3);
        for (a, b) in st.bodies.iter().zip(&st2.bodies) {
            assert_eq!(a.name, b.name);
            assert!(b.body.is_mesh() && b.body.is_closed_mesh(), "{} is not watertight", b.name);
            let v_stl = stl_volume(&export(&st, std::slice::from_ref(&a.name), Format::STL_BINARY, "t").unwrap());
            let v = solidcraft_kernel::measure(&b.body).unwrap().volume;
            assert!((v - v_stl).abs() <= 1e-6 * v_stl.abs(), "{}: {v} vs {v_stl}", a.name);
        }
        // Mesh bodies export again (3MF, STL, OBJ) but not as STEP.
        assert!(export(&st2, &[], Format::THREE_MF, "t").is_ok());
        assert!(export(&st2, &[], Format::STL_ASCII, "t").is_ok());
        assert!(export(&st2, &[], Format::OBJ, "t").is_ok());
        assert!(export(&st2, &[], Format::STEP, "t").is_err());
        // STL imports the same way.
        let stl = export(&st, &[], Format::STL_BINARY, "t").unwrap();
        let fs = mesh_import_feature(&stl, "all.stl").unwrap();
        assert_eq!(fs.name, "all");
        assert!(mesh_import_feature(b"PK", "x.3mf").is_err());
        assert!(mesh_import_feature(&[0u8; 84], "x.stl").is_err());
        assert!(is_mesh_path("a.3MF") && is_mesh_path("b.stl") && !is_mesh_path("c.step"));
    }

    /// The design `doc` with every feature in one component `Part`, placed at each of `places`.
    fn placed_part(mut doc: Document, places: &[solidcraft_doc::Mat]) -> ModelState {
        let part = doc.add_component(Some("Part"), 0).unwrap();
        for f in &mut doc.features {
            f.component = part;
        }
        doc.occurrences.iter_mut().find(|o| o.component == part).unwrap().transform = places[0];
        for m in &places[1..] {
            doc.add_occurrence(part, 0, *m).unwrap();
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let world = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
        assert_eq!(world.bodies.len(), places.len());
        world
    }

    fn model_part(package: &[u8]) -> String {
        use std::io::Read as _;
        let mut xml = String::new();
        zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap().by_name("3D/3dmodel.model").unwrap().read_to_string(&mut xml).unwrap();
        xml
    }

    /// #34441: a filleted, drilled plate placed four times is one mesh, and each placement reads
    /// back under its own name, closed, with the plate's volume, where its body is. The first
    /// placement is 9 m away, where an `f32` step is 1/1024 mm: the mesh is written where the
    /// plate is nearest the origin, so the others are as exact as with a mesh each. A placement in
    /// another colour, face tags and a file for a slicer keep a mesh per body.
    #[test]
    fn a_3mf_writes_a_part_once_and_places_it() {
        let at = |x: f64, y: f64, z: f64, axis: Vec3, angle: f64| solidcraft_doc::rigid(Vec3::new(x, y, z), Vec3::ZERO, axis, angle);
        let places = [
            at(9000.3, -20.0, 5.0, Vec3::Z, 0.7),
            at(0.0, 0.0, 0.0, Vec3::Z, 0.0),
            at(120.1, -30.0, 5.0, Vec3::new(0.2, 0.4, 1.0), 1.4),
            at(-90.0, 60.7, 0.0, Vec3::X, std::f64::consts::PI),
        ];
        let mut world = placed_part(pattern_plate_doc(1, 1, false), &places);
        let write = |world: &ModelState, format, parts_as| {
            let (bytes, notes) =
                export_with_parts_as_noted(world, &[], &[], parts_as, format, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
            assert_no_defect_notes(&notes, "placed plate");
            bytes
        };
        // The body of each object is where the design has it, to the rounding of an `f32` at its
        // own largest coordinate (one rounding per axis turned into another: at most three).
        let check = |world: &ModelState, bytes: &[u8]| {
            let (read, warnings) = read_3mf(bytes).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(read.iter().map(|o| &o.name).collect::<Vec<_>>(), world.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
            for (o, b) in read.iter().zip(&world.bodies) {
                assert_mesh_closed(&o.positions, &o.triangles, false, &o.name);
                let exact = b.body.exact_bounds().unwrap();
                let reach = [exact.min, exact.max].into_iter().flat_map(|p| [p.x, p.y, p.z]).fold(0.0, |a: f64, v| a.max(v.abs()));
                let step = 3.0 * reach * f64::from(f32::EPSILON) / 2.0 + 1e-9;
                let mut bounds = solidcraft_geom::Aabb3::EMPTY;
                o.positions.iter().for_each(|p| bounds.add(*p));
                // A turned plate can reach its box at the rounded edge, so the chord is allowed there.
                let chord = MeshQuality::Standard.chord(b.body.size());
                assert!(bounds.min.dist(exact.min) <= step + chord && bounds.max.dist(exact.max) <= step + chord, "{}: {bounds:?} {exact:?}", o.name);
                // The corners of the solid are vertices of the mesh.
                for v in &b.body.try_record().unwrap().vertices {
                    let v = Vec3::new(v.point[0], v.point[1], v.point[2]);
                    let off = o.positions.iter().map(|p| p.dist(v)).fold(f64::INFINITY, f64::min);
                    assert!(off <= step, "{}: a corner is {off} mm off, more than {step}", o.name);
                }
            }
            read
        };
        let bytes = write(&world, Format::THREE_MF, PartsAs::Components);
        let xml = model_part(&bytes);
        assert_eq!((xml.matches("<mesh>").count(), xml.matches("<component ").count(), xml.matches("<item ").count()), (1, 3, 4), "{}", &xml[..600]);
        let read = check(&world, &bytes);
        let volume = |o: &MeshObject| -> f64 {
            let p = |i: u32| o.positions[i as usize] - o.positions[0];
            o.triangles.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
        };
        for o in &read {
            // 30 x 20 x 10, less a hole of radius 3 and the corner a 2 mm fillet takes off 10 mm.
            let exact = 6000.0 - std::f64::consts::PI * 90.0 - (4.0 - std::f64::consts::PI) * 10.0;
            assert!((volume(o) - exact).abs() < 0.5, "{}: {}", o.name, volume(o));
        }

        // Imported, the four are four closed bodies.
        let f = mesh_import_feature(&bytes, "t.3mf").unwrap();
        let mut back = Document::new("back");
        back.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut model = Model::new();
        model.evaluate(&back);
        assert!(model.state().bodies.len() == 4 && model.state().bodies.iter().all(|b| b.body.is_closed_mesh()));

        // A mesh per body: face tags, and what a slicer is sent.
        for (format, parts_as) in [(Format::THREE_MF_TAGGED, PartsAs::Components), (Format::THREE_MF, PartsAs::OneMesh)] {
            let bytes = write(&world, format, parts_as);
            let xml = model_part(&bytes);
            assert_eq!((xml.matches("<mesh>").count(), xml.matches("<component").count()), (4, 0), "{format:?}");
            check(&world, &bytes);
        }

        // Another colour is another mesh; two of the same colour share one.
        for (k, color) in [(0, [1.0, 0.0, 0.0]), (1, [0.0, 0.0, 1.0]), (3, [1.0, 0.0, 0.0])] {
            world.bodies[k].body = world.bodies[k].body.clone().with_color(Some(color));
        }
        let bytes = write(&world, Format::THREE_MF, PartsAs::Components);
        assert_eq!(model_part(&bytes).matches("<mesh>").count(), 3);
        let colors: Vec<_> = check(&world, &bytes).iter().map(|o| o.color).collect();
        assert_eq!(colors, [Some([1.0, 0.0, 0.0]), Some([0.0, 0.0, 1.0]), None, Some([1.0, 0.0, 0.0])]);
    }

    /// #34441, the reported design: 1,000 placements of a 50 x 40 x 10 box are one mesh and
    /// 999 objects that place it, not 1,000 meshes, and read back as 1,000 boxes where they are
    /// placed.
    #[test]
    fn a_thousand_placements_of_a_box_are_one_mesh() {
        let mut doc = Document::new("boxes");
        let bx = serde_json::json!({
            "type": "box", "corner": [0.0, 0.0, 0.0], "length": "50", "width": "40", "height": "10", "operation": "new_body",
        });
        doc.add_feature(serde_json::from_value(bx).unwrap(), Some("Box")).unwrap();
        let corner = |k: usize| Vec3::new(60.0 * (k % 25) as f64, 50.0 * (k / 25) as f64, 0.0);
        let places: Vec<_> = (0..1000).map(|k| solidcraft_doc::rigid(corner(k), Vec3::ZERO, Vec3::Z, 0.0)).collect();
        let world = placed_part(doc, &places);
        let write = |parts_as| {
            let made =
                export_with_parts_as_noted(&world, &[], &[], parts_as, Format::THREE_MF, "t", &Metadata::default(), MeshQuality::Standard, None);
            made.unwrap().0
        };
        let (bytes, each) = (write(PartsAs::Components), write(PartsAs::OneMesh));
        let (xml, each_xml) = (model_part(&bytes), model_part(&each));
        println!("model XML {} bytes (a mesh each: {}), package {} (a mesh each: {})", xml.len(), each_xml.len(), bytes.len(), each.len());
        assert_eq!((xml.matches("<mesh>").count(), each_xml.matches("<mesh>").count()), (1, 1000));
        assert_eq!((xml.matches("<triangle ").count() * 1000, xml.matches("<item ").count()), (each_xml.matches("<triangle ").count(), 1000));
        let (read, warnings) = read_3mf(&bytes).unwrap();
        assert!(warnings.is_empty() && read.len() == 1000, "{} {warnings:?}", read.len());
        for (k, (o, b)) in read.iter().zip(&world.bodies).enumerate() {
            let mut bounds = solidcraft_geom::Aabb3::EMPTY;
            o.positions.iter().for_each(|p| bounds.add(*p));
            assert_eq!((&o.name, bounds.min, bounds.max), (&b.name, corner(k), corner(k) + Vec3::new(50.0, 40.0, 10.0)));
        }
    }

    /// Face-tagged 3MF: every triangle carries its B-rep face, every coordinate is the
    /// tessellation's own `f64`, the bytes are deterministic, and the package stays plain 3MF.
    #[test]
    fn tagged_threemf_carries_faces_exactly() {
        use std::io::Read;
        let mut doc = Document::new("t");
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(0.1, -0.3, 1.0 / 3.0)),
                length: "40".into(),
                width: "30".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        doc.add_feature(
            FeatureKind::Fillet {
                faces: Vec::new(),
                edges: vec![solidcraft_doc::Position(Vec3::new(0.1, -0.3, 5.0 + 1.0 / 3.0))],
                radius: "4".into(),
                body: None,
                style: Default::default(),
                fit: Default::default(),
                corner: Default::default(),
                setbacks: Vec::new(),
                turn: Default::default(),
                tangent_chain: true,
                edge_radii: Vec::new(),
                overflow: solidcraft_doc::FilletOverflow::RollPast,
                saved_radii: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut m = Model::new();
        m.evaluate(&doc);
        let st = m.state();
        let body = &st.bodies[0].body;
        let faces = body.face_count();
        assert_eq!(faces, 7);
        let bytes = export(&st, &[], Format::THREE_MF_TAGGED, "t").unwrap();
        assert_eq!(bytes, export(&st, &[], Format::THREE_MF_TAGGED, "t").unwrap(), "deterministic bytes");
        assert_eq!(Format::from_name("3mf-tagged").unwrap(), Format::THREE_MF_TAGGED);
        assert_eq!(Format::from_name("part.3mf").unwrap(), Format::THREE_MF);

        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        let mut xml = String::new();
        zip.by_name("3D/3dmodel.model").unwrap().read_to_string(&mut xml).unwrap();
        assert!(xml.contains(&format!("xmlns:ft=\"{}\"", threemf::FACE_TAGS_NS)), "{}", &xml[..400]);
        assert!(xml.contains(&format!("ft:faces=\"{faces}\"")));
        let tris: Vec<&str> = xml.lines().filter(|l| l.trim_start().starts_with("<triangle ")).collect();
        assert!(!tris.is_empty() && tris.iter().all(|l| l.contains(" ft:face=\"")));
        let mut seen: Vec<usize> =
            tris.iter().map(|l| l.split("ft:face=\"").nth(1).and_then(|r| r.split('"').next()).unwrap().parse().unwrap()).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen, (0..faces).collect::<Vec<_>>(), "every face is tagged");
        // Coordinates are the tessellation's own values, bit for bit.
        let exact: std::collections::HashSet<u64> =
            export_mesh(body).unwrap().positions.iter().flat_map(|p| [p.x, p.y, p.z]).map(|v| (v + 0.0).to_bits()).collect();
        let attr = |l: &str, k: &str| l.split(&format!(" {k}=\"")).nth(1).and_then(|r| r.split('"').next()).unwrap().parse::<f64>().unwrap();
        for l in xml.lines().filter(|l| l.trim_start().starts_with("<vertex ")) {
            for k in ["x", "y", "z"] {
                assert!(exact.contains(&attr(l, k).to_bits()), "{l}");
            }
        }
        // Any 3MF reader opens it: SolidCraft's own ignores the tags and gets a closed mesh.
        let f = mesh_import_feature(&bytes, "tagged.3mf").unwrap();
        let mut d2 = Document::new("m");
        let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut m2 = Model::new();
        m2.evaluate(&d2);
        assert!(m2.result(id).unwrap().error.is_none());
        assert!(m2.state().bodies[0].body.is_closed_mesh());
        // The plain export is unchanged: no tags.
        let plain = export(&st, &[], Format::THREE_MF, "t").unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(plain.as_slice())).unwrap();
        let mut xml = String::new();
        zip.by_name("3D/3dmodel.model").unwrap().read_to_string(&mut xml).unwrap();
        assert!(!xml.contains("ft:"));
    }

    /// #20804: `stl_binary` skips triangles whose corners collapse onto the same point in `f32`
    /// and writes the count of surviving triangles into the header.
    #[test]
    fn stl_binary_skips_f32_degenerate_triangles_and_counts_written() {
        let mesh = Mesh {
            positions: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(100.0, 0.0, 0.0),
                Vec3::new(100.0 + 1e-9, 0.0, 0.0),
                Vec3::new(100.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [3, 4, 5]],
            ..Mesh::default()
        };
        let bytes = stl_binary(&[mesh], "degen");
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap());
        assert_eq!(count, 1);
        assert_eq!(bytes.len(), 84 + 50);
    }

    /// #20804: STL, OBJ, and `weld_body_mesh` fall back to finer weld distances (down to `0.0`
    /// exact bit-equality) when spatial welding collapses thin gaps or creates `f32` folds, and
    /// cancel `f32`-snapped opposite-winding folds without leaving non-manifold edges.
    #[test]
    fn exports_preserve_closure_across_thin_gaps_and_f32_folds() {
        let (_, model) = model();
        let body = &model.state().bodies[0];

        // (a) Disjoint tetrahedra separated by `1e-7 * weld_eps` (narrower than `0.0001 * eps`,
        // so only exact `0.0` welding keeps them closed and manifold).
        let gap = 1e-7 * weld_eps(&body.body);
        let positions = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0., -gap, 0.], [1., -gap, 0.], [0., -1., 0.], [0., -1., -1.]]
            .map(|[x, y, z]| Vec3::new(x, y, z))
            .to_vec();
        let tetrahedron = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        let triangles: Vec<[u32; 3]> = tetrahedron.into_iter().chain(tetrahedron.map(|t| t.map(|i| i + 4))).collect();
        let thin_gap_mesh = Mesh { positions, triangles, ..Mesh::default() };
        for as_f32 in [false, true] {
            let (v, t, note) = weld_body_mesh(&body.body, &thin_gap_mesh.positions, &thin_gap_mesh.triangles, as_f32);
            assert!(note.is_none(), "as_f32={as_f32}: {note:?}");
            assert_eq!((v.len(), t.len()), (8, 8));
            assert!(unsealed_note(&v, &t, as_f32).is_none());
        }
        let obj_text = obj(&[("B".into(), thin_gap_mesh)]);
        assert_eq!(obj_text.lines().filter(|l| l.starts_with("v ")).count(), 8);
        assert_eq!(obj_text.lines().filter(|l| l.starts_with("f ")).count(), 8);

        // (b) Closed polyhedron in `f64` with a `1e-7`-thick flange at `x = 30.0` (sub-ULP in
        // `f32`): closed in `f64`, non-manifold (4 triangles on one edge) when naively cast to
        // `f32`, and cleaned to a closed manifold box once `f32` folds cancel.
        let (x0, x1, x2) = (20.0, 30.0 - 1e-7, 30.0);
        let y_slice = |y: f64| {
            [
                Vec3::new(x0, y, 0.0),  // 0: bottom-left
                Vec3::new(x2, y, 0.0),  // 1: bottom-right
                Vec3::new(x2, y, 10.0), // 2: mid-right
                Vec3::new(x2, y, 15.0), // 3: flange top-right
                Vec3::new(x1, y, 15.0), // 4: flange top-left
                Vec3::new(x1, y, 10.0), // 5: flange base-left
                Vec3::new(x0, y, 10.0), // 6: top-left
            ]
        };
        let mut p = Vec::new();
        p.extend_from_slice(&y_slice(0.0));
        p.extend_from_slice(&y_slice(10.0));
        let mut t = vec![
            // y = 0 cap (outward -Y)
            [0, 1, 2],
            [0, 2, 5],
            [0, 5, 6],
            [2, 3, 4],
            [2, 4, 5],
            // y = 10 cap (outward +Y)
            [7, 9, 8],
            [7, 12, 9],
            [7, 13, 12],
            [9, 11, 10],
            [9, 12, 11],
        ];
        for e in 0..7 {
            let next = (e + 1) % 7;
            let (a, b, a2, b2) = (e as u32, next as u32, (e + 7) as u32, (next + 7) as u32);
            if e == 4 {
                // Match diagonal orientation on the opposite flange wall so `f32` snap cancels both triangles.
                t.push([a, b2, b]);
                t.push([a, a2, b2]);
            } else {
                t.push([a, a2, b]);
                t.push([a2, b2, b]);
            }
        }
        let fold_mesh = Mesh { positions: p, triangles: t, ..Mesh::default() };
        assert!(unsealed_note(&fold_mesh.positions, &fold_mesh.triangles, false).is_none());
        assert!(unsealed_note(&fold_mesh.positions, &fold_mesh.triangles, true).is_some());
        let (v, t, note) = weld_body_mesh(&body.body, &fold_mesh.positions, &fold_mesh.triangles, true);
        assert!(note.is_none(), "{note:?}");
        assert!(!t.is_empty());
        assert!(unsealed_note(&v, &t, true).is_none());

        // (c) Inverted triangle orientation on an otherwise 2-regular closed mesh is caught.
        let flipped_tri_pos = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        let flipped_tri = vec![[0, 1, 2], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        let note = unsealed_note(&flipped_tri_pos, &flipped_tri, false).expect("flipped triangle noted");
        assert!(note.contains("inverted winding"), "{note}");

        // (d) Outward tetrahedron smaller than `eps` recovers via smaller retry tolerances
        // instead of accepting an empty weld.
        let small_pos = vec![Vec3::ZERO, Vec3::new(0.005, 0.0, 0.0), Vec3::new(0.0, 0.005, 0.0), Vec3::new(0.0, 0.0, 0.005)];
        let outward_tet = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        let (wv, wt, _, _, used_eps, note) = weld_closed_lines(&small_pos, &outward_tet, &[], &[], 0.01, Some(true), false);
        assert!(note.is_none(), "{note:?}");
        assert_eq!((wv.len(), wt.len()), (4, 4));
        assert!(used_eps < 0.01);

        // (e) Imported 0.01 mm closed tetrahedron near (1e6, 1e6, 1e6) fails binary STL when all
        // triangles collapse in `f32`, while ASCII STL still succeeds in full `f64`.
        let base = Vec3::new(1e6, 1e6, 1e6);
        let tiny_pos = [base, base + Vec3::new(0.01, 0.0, 0.0), base + Vec3::new(0.0, 0.01, 0.0), base + Vec3::new(0.0, 0.0, 0.01)];
        let mut obj_tet = String::new();
        for p in tiny_pos {
            obj_tet += &format!("v {} {} {}\n", p.x, p.y, p.z);
        }
        for t in outward_tet {
            obj_tet += &format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1);
        }
        let imp = mesh_import_feature(obj_tet.as_bytes(), "tiny.obj").unwrap();
        let mut imp_doc = Document::new("tiny");
        let imp_id = imp_doc.add_feature(imp.kind, Some(&imp.name)).unwrap();
        let mut imp_model = Model::new();
        imp_model.evaluate(&imp_doc);
        assert!(imp_model.result(imp_id).unwrap().error.is_none());
        let imp_state = imp_model.state();
        assert!(matches!(
            export_with_parts_noted(&imp_state, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None),
            Err(IoError::Invalid(_))
        ));
        let (ascii_stl, _) =
            export_with_parts_noted(&imp_state, &[], &[], Format::STL_ASCII, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
        assert_eq!(read_stl(&ascii_stl).unwrap().len(), 4);

        // (f) Unresolved solid topology defects are reported by both OBJ export routes.
        let open_tet = Mesh { positions: flipped_tri_pos, triangles: flipped_tri[..3].to_vec(), ..Mesh::default() };
        let obj_checked = obj_files_checked(&[ObjBody { name: "OpenSolid", mesh: &open_tet, color: None }], &[Some(true)], "");
        assert_eq!(obj_checked.warnings.len(), 1);
        assert!(obj_checked.warnings[0].contains("OpenSolid"), "{:?}", obj_checked.warnings);
    }

    fn thin_crescent_solid() -> solidcraft_kernel::Body {
        use solidcraft_kernel::api::BoolOp;
        use solidcraft_kernel::api::record::{Loop2, Plane, Region2, Seg2, Vec2};
        use solidcraft_kernel::{boolean, box_solid, extrude, revolve, transform_matrix};

        let (a, through, c) = (Vec2::new(30.0, 15.0), Vec2::new(28.5355551, 18.5355551), Vec2::new(25.0, 20.0));
        let ([ux, uy], radius, mag) =
            solidcraft_kernel::planar::three_point_circle([a.x, a.y], [c.x, c.y], [through.x, through.y]).expect("arc circle");
        let center = Vec2::new(ux, uy);
        let start = (a.y - center.y).det_atan2(a.x - center.x);
        let sweep = if (through.x - a.x) * (c.y - a.y) - (through.y - a.y) * (c.x - a.x) >= 0.0 { mag } else { -mag };

        let profile = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(30.0, 0.0) },
                    Seg2::Line { a: Vec2::new(30.0, 0.0), b: a },
                    Seg2::Arc { center, radius, start, sweep },
                    Seg2::Line { a: c, b: Vec2::new(0.0, 20.0) },
                    Seg2::Line { a: Vec2::new(0.0, 20.0), b: Vec2::new(0.0, 0.0) },
                ],
            },
            holes: Vec::new(),
        };
        let block = extrude(&Plane::YZ, &[profile], 0.0, 91.0).unwrap().pop().unwrap();
        let cutter = box_solid(Vec3::new(15.0, 22.0, 17.0), Vec3::new(25.0, 35.0, 25.0)).unwrap();
        let cone_plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let cone_region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(5.0, 0.0), Vec2::new(0.0, 3.0)]), holes: Vec::new() };
        let cone_base = revolve(&cone_plane, &[cone_region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().pop().unwrap();
        let cone1 =
            transform_matrix(&cone_base, [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0], [15.0, 25.0, 15.0, 1.0]]).unwrap();
        let cutter = boolean(&cutter, &cone1, BoolOp::Cut).unwrap().unwrap();
        let cone2 =
            transform_matrix(&cone_base, [[0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [25.0, 25.0, 15.0, 1.0]]).unwrap();
        let cutter = boolean(&cutter, &cone2, BoolOp::Cut).unwrap().unwrap();
        let solid = boolean(&block, &cutter, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(solid.face_count(), 15);
        solid
    }

    fn assert_stl_closed(bytes: &[u8], label: &str) {
        let tris = read_stl(bytes).unwrap();
        assert!(!tris.is_empty(), "{label}: empty STL");
        let mut edges: std::collections::HashMap<([u32; 3], [u32; 3]), (usize, i32)> = std::collections::HashMap::with_capacity(tris.len() * 3 / 2);
        for t in &tris {
            let k = t.map(|v| v.map(|c| (c + 0.0).to_bits()));
            assert!(k[0] != k[1] && k[1] != k[2] && k[2] != k[0], "{label}: degenerate f32 triangle {t:?}");
            for (u, v) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
                let (key, dir) = if u <= v { ((u, v), 1) } else { ((v, u), -1) };
                let entry = edges.entry(key).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += dir;
            }
        }
        let bad = edges.values().filter(|&&(uses, net)| uses != 2 || net != 0).count();
        assert_eq!(bad, 0, "{label}: {bad} open, non-manifold, or inverted edges");
    }

    fn assert_mesh_closed(positions: &[Vec3], triangles: &[[u32; 3]], as_f32: bool, label: &str) {
        assert!(!triangles.is_empty(), "{label}: empty mesh");
        let (once, over, flipped, _) = mesh_topology_counts(positions, triangles, as_f32, true);
        assert_eq!((once, over, flipped), (0, 0, 0), "{label}: once={once} over={over} flipped={flipped}");
    }

    fn assert_no_defect_notes(notes: &[String], label: &str) {
        assert!(
            notes.iter().all(|n| !n.contains("clean closed surface") && !n.contains("non-manifold") && !n.contains("inverted winding")),
            "{label}: {notes:?}"
        );
    }

    /// #20804: a valid solid with a very thin planar crescent (`lens.json`) exports closed STL and
    /// valid mass properties at `Standard` quality without folds or defects.
    #[test]
    fn thin_crescent_solid_exports_closed_stl_standard() {
        let solid = thin_crescent_solid();
        let mut st = (*model().1.state()).clone();
        st.bodies[0].body = solid.clone();

        let (stl, notes) =
            export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
        assert_no_defect_notes(&notes, "standard-stl");
        assert_stl_closed(&stl, "standard-stl");
        assert!(inertia_properties(&solid).unwrap().is_some());
        assert!(mass_properties(&solid).unwrap().is_some());
    }

    /// #20804: a valid solid with a very thin planar crescent (`lens.json`) exports closed 3MF at
    /// `Standard` quality and re-imports as a closed mesh.
    #[test]
    fn thin_crescent_solid_exports_closed_3mf_standard() {
        let solid = thin_crescent_solid();
        let mut st = (*model().1.state()).clone();
        st.bodies[0].body = solid;

        let (bytes, notes) =
            export_with_parts_noted(&st, &[], &[], Format::THREE_MF, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
        assert_no_defect_notes(&notes, "standard-3mf");
        let (raw_objs, raw_notes) = read_3mf(&bytes).unwrap();
        assert!(raw_notes.is_empty(), "{raw_notes:?}");
        assert_eq!(raw_objs.len(), 1);
        assert_mesh_closed(&raw_objs[0].positions, &raw_objs[0].triangles, true, "standard-3mf-raw");
        let f = mesh_import_feature(&bytes, "thin.3mf").unwrap();
        let mut d2 = Document::new("m");
        let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut m2 = Model::new();
        m2.evaluate(&d2);
        assert!(m2.result(id).unwrap().error.is_none());
        assert!(m2.state().bodies[0].body.is_closed_mesh());
    }

    /// #20804: a valid solid with a very thin planar crescent (`lens.json`) exports closed OBJ at
    /// `Standard` quality and re-imports as a closed mesh.
    #[test]
    fn thin_crescent_solid_exports_closed_obj_standard() {
        let solid = thin_crescent_solid();
        let mut st = (*model().1.state()).clone();
        st.bodies[0].body = solid;

        let (obj_bytes, notes) = export_with_parts_noted(&st, &[], &[], Format::OBJ, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap();
        assert_no_defect_notes(&notes, "standard-obj");
        let (raw_objs, raw_notes) = read_obj(&obj_bytes, "t", &mut |_| Err(String::new())).unwrap();
        assert!(raw_notes.is_empty(), "{raw_notes:?}");
        assert_eq!(raw_objs.len(), 1);
        assert_mesh_closed(&raw_objs[0].positions, &raw_objs[0].triangles, false, "standard-obj-raw");
        let f = mesh_import_feature(&obj_bytes, "thin.obj").unwrap();
        let mut d2 = Document::new("m");
        let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
        let mut m2 = Model::new();
        m2.evaluate(&d2);
        assert!(m2.result(id).unwrap().error.is_none());
        assert!(m2.state().bodies[0].body.is_closed_mesh());
    }

    /// #20804: the same thin planar crescent solid exports closed with zero `solidcore-tess`
    /// boundary refusals or `f32` folds at chord `0.0061` (exterior slit) and chord `0.012`
    /// (pinched crescent tip lobe) to STL and 3MF.
    #[test]
    fn thin_crescent_solid_exports_closed_at_exterior_slit_chord() {
        let solid = thin_crescent_solid();
        let mut st = (*model().1.state()).clone();
        st.bodies[0].body = solid;

        for (chord, label) in [(0.0061, "chord-0.0061"), (0.012, "chord-0.012")] {
            let (stl, notes) =
                export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Chord(chord), None).unwrap();
            assert_no_defect_notes(&notes, &format!("{label}-stl"));
            assert_stl_closed(&stl, &format!("{label}-stl"));

            let (tmf, notes) =
                export_with_parts_noted(&st, &[], &[], Format::THREE_MF, "t", &Metadata::default(), MeshQuality::Chord(chord), None).unwrap();
            assert_no_defect_notes(&notes, &format!("{label}-3mf"));
            let (raw_objs, raw_notes) = read_3mf(&tmf).unwrap();
            assert!(raw_notes.is_empty(), "{label}: {raw_notes:?}");
            assert_eq!(raw_objs.len(), 1);
            assert_mesh_closed(&raw_objs[0].positions, &raw_objs[0].triangles, true, &format!("{label}-3mf-raw"));
            let f = mesh_import_feature(&tmf, "thin.3mf").unwrap();
            let mut d2 = Document::new("m");
            let id = d2.add_feature(f.kind, Some(&f.name)).unwrap();
            let mut m2 = Model::new();
            m2.evaluate(&d2);
            assert!(m2.result(id).unwrap().error.is_none());
            assert!(m2.state().bodies[0].body.is_closed_mesh(), "{label}-3mf not closed on re-import");
        }
    }

    fn pattern_plate_doc(count1: usize, count2: usize, join: bool) -> Document {
        let mut doc = Document::new("pattern plate export");
        let bx: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "30",
            "width": "20",
            "height": "10",
            "operation": "new_body",
        }))
        .unwrap();
        let bid = doc.add_feature(bx, Some("Plate")).unwrap();
        doc.feature_mut(bid).unwrap().body_names = vec!["Plate".into()];
        let fillet: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "fillet",
            "edges": [[30.0, 0.0, 5.0]],
            "radius": "2 mm",
            "body": "Plate",
        }))
        .unwrap();
        doc.add_feature(fillet, None).unwrap();
        let cut: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "cylinder",
            "base": [10.0, 10.0, -2.0],
            "axis": [0.0, 0.0, 1.0],
            "radius": "3",
            "height": "14",
            "operation": "cut",
        }))
        .unwrap();
        doc.add_feature(cut, None).unwrap();
        if count1 > 1 || count2 > 1 {
            let pat: FeatureKind = serde_json::from_value(serde_json::json!({
                "type": "pattern",
                "features": [],
                "bodies": ["Plate"],
                "join": join,
                "pattern": {
                    "type": "rectangular",
                    "dir1": [1.0, 0.0, 0.0],
                    "count1": count1.to_string(),
                    // Joined copies touch: apart, they would stay separate bodies.
                    "spacing1": if join { "30 mm" } else { "50 mm" },
                    "dir2": [0.0, 1.0, 0.0],
                    "count2": count2.to_string(),
                    "spacing2": "40 mm",
                }
            }))
            .unwrap();
            doc.add_feature(pat, None).unwrap();
        }
        doc
    }

    /// #29829: 1 mesh for 6 copies across STL (binary/ASCII/face-solids), OBJ, and 3MF
    /// (plain/tagged); origin & non-pattern design byte-identical to direct meshing; excluding the
    /// origin still meshes once from the first copy; copy surface deviation stays within chord.
    #[test]
    fn body_pattern_exports_mesh_once_keep_origin_byte_identical_and_stay_within_chord() {
        let doc = pattern_plate_doc(3, 2, false);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let st = model.state();
        assert_eq!(st.bodies.len(), 6);

        let solo_doc = pattern_plate_doc(1, 1, false);
        let mut solo_model = Model::new();
        solo_model.evaluate(&solo_doc);
        let solo_st = solo_model.state();

        // Direct mesh reference (main behavior without pattern sharing).
        let solo_body = &solo_st.bodies[0].body;
        let (direct_m, _) = export_mesh_sized(solo_body, solo_body.size(), MeshQuality::Standard.into()).unwrap();
        let (direct_pos, direct_tris, _) = weld_body_mesh(solo_body, &direct_m.positions, &direct_m.triangles, true);
        let direct_stl = stl_binary(&[Mesh { positions: direct_pos, triangles: direct_tris, ..Mesh::default() }], "t");

        let ((solo_stl, solo_notes), solo_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&solo_st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(solo_meshes, 1);
        assert_no_defect_notes(&solo_notes, "solo");
        assert_eq!(solo_stl, direct_stl, "unpatterned design STL must be byte-identical to direct meshing");
        let solo_tris = stl_binary_facet_count(&solo_stl) as usize;
        assert_stl_closed(&solo_stl, "solo");

        let ((only_origin_stl, _), only_origin_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &["Plate".into()], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(only_origin_meshes, 1);
        assert_eq!(only_origin_stl, direct_stl, "origin alone must be byte-identical to direct meshing");

        // Full 6-body export: 1 mesh total, closed, 6x facets, and the origin's facets in the
        // multi-body STL match `direct_stl` byte-for-byte.
        let ((stl, notes), stl_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(stl_meshes, 1, "rectangular body pattern shares one mesh across all 6 bodies");
        assert_no_defect_notes(&notes, "pat-6-stl");
        assert_eq!(stl_binary_facet_count(&stl) as usize, 6 * solo_tris);
        assert_eq!(&stl[84..84 + solo_tris * 50], &direct_stl[84..], "origin records preserved byte-for-byte in multi-body STL");
        assert_stl_closed(&stl, "pat-6-stl");

        let ((stla, stla_notes), stla_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &[], &[], Format::STL_ASCII, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(stla_meshes, 1);
        assert_no_defect_notes(&stla_notes, "pat-6-stla");
        assert_eq!(read_stl(&stla).unwrap().len(), 6 * solo_tris);

        let ((face_stla, face_notes), face_meshes) = export_mesh_counter::count(|| export_stl_face_solids(&st, &[], MeshQuality::Standard).unwrap());
        assert_eq!(face_meshes, 1);
        assert_no_defect_notes(&face_notes, "pat-6-face-stla");
        assert_eq!(read_stl(&face_stla).unwrap().len(), 6 * solo_tris);

        // Selection excluding the origin: first selected copy becomes leader -> still 1 mesh.
        let subset = vec!["Plate (2)".to_string(), "Plate (3)".to_string(), "Plate (4)".to_string()];
        let ((sub_stl, sub_notes), sub_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &subset, &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(sub_meshes, 1, "selecting only copies (origin excluded) still meshes once");
        assert_no_defect_notes(&sub_notes, "pat-subset");
        // The leader is meshed where it stands, so its triangles are its own, not the origin's.
        let ((leader_stl, _), _) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &subset[..1], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(stl_binary_facet_count(&sub_stl), 3 * stl_binary_facet_count(&leader_stl));
        assert_stl_closed(&sub_stl, "pat-subset");

        // OBJ & 3MF (plain and tagged) also share 1 mesh via `per_placed_body`.
        let ((obj_bytes, obj_notes), obj_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &[], &[], Format::OBJ, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(obj_meshes, 1);
        assert_no_defect_notes(&obj_notes, "pat-6-obj");
        let (objs, _) = read_obj(&obj_bytes, "t", &mut |_| Err(String::new())).unwrap();
        assert_eq!(objs.len(), 6);
        for o in &objs {
            assert_eq!(o.triangles.len(), solo_tris);
            assert_mesh_closed(&o.positions, &o.triangles, false, &o.name);
        }

        for fmt in [Format::THREE_MF, Format::THREE_MF_TAGGED] {
            let ((tmf, tmf_notes), tmf_meshes) = export_mesh_counter::count(|| {
                export_with_parts_noted(&st, &[], &[], fmt, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
            });
            assert_eq!(tmf_meshes, 1, "{fmt:?}");
            assert_no_defect_notes(&tmf_notes, &format!("{fmt:?}"));
            let (raw_objs, _) = read_3mf(&tmf).unwrap();
            assert_eq!(raw_objs.len(), 6);
            for o in &raw_objs {
                assert_eq!(o.triangles.len(), solo_tris);
                assert_mesh_closed(&o.positions, &o.triangles, true, &o.name);
            }
        }

        // Vertices and triangle centroids of a moved copy lie within requested chord tolerance of
        // that copy's exact B-rep surfaces.
        let copy6 = st.body("Plate (6)").unwrap();
        let all_sel: Vec<&solidcraft_doc::ModelBody> = st.bodies.iter().collect();
        let placed = shared_placements(&all_sel);
        let placed_copy6 = placed.iter().zip(&all_sel).find(|(_, b)| b.name == copy6.name).unwrap().0;
        let (copy6_mesh, _) = body_mesh(copy6, placed_copy6, MeshQuality::Standard.into()).unwrap();
        let faces: Vec<usize> = (0..copy6.body.face_count()).collect();
        let chord = MeshQuality::Standard.chord(copy6.body.size());
        for p in copy6_mesh.positions.iter().step_by(8) {
            let d = solidcraft_kernel::point_closest(*p, &copy6.body, solidcraft_kernel::Members::Faces(&faces)).unwrap().unwrap().distance;
            assert!(d <= chord + 1e-6, "copy vertex off B-rep surface by {d} > chord {chord}");
        }
        for t in copy6_mesh.triangles.iter().step_by(16) {
            let c = solidcraft_kernel::datum::centroid(&[
                copy6_mesh.positions[t[0] as usize],
                copy6_mesh.positions[t[1] as usize],
                copy6_mesh.positions[t[2] as usize],
            ])
            .unwrap();
            let d = solidcraft_kernel::point_closest(c, &copy6.body, solidcraft_kernel::Members::Faces(&faces)).unwrap().unwrap().distance;
            assert!(d <= chord + 1e-5, "copy centroid off B-rep surface by {d} > chord {chord}");
        }
    }

    /// #29829: Component assemblies (no body patterns) must export BYTE-FOR-BYTE identically to `main`
    /// (meshing from the first placed occurrence, NOT the unplaced definition body).
    #[test]
    fn component_assembly_without_patterns_is_byte_identical_to_main() {
        let mut doc = Document::new("component assembly main parity");
        let arm = doc.add_component(Some("Arm"), 0).unwrap();
        doc.occurrences.iter_mut().find(|o| o.component == arm).unwrap().transform =
            solidcraft_doc::rigid(Vec3::new(40.0, 20.0, 10.0), Vec3::ZERO, Vec3::Z, 0.7);
        let bx: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "30",
            "width": "20",
            "height": "10",
            "operation": "new_body",
        }))
        .unwrap();
        let bid = doc.add_feature(bx, Some("Bracket")).unwrap();
        doc.feature_mut(bid).unwrap().body_names = vec!["Bracket".into()];
        doc.feature_mut(bid).unwrap().component = arm;
        let fillet: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "fillet",
            "edges": [[30.0, 0.0, 5.0]],
            "radius": "2 mm",
            "body": "Bracket",
        }))
        .unwrap();
        let fid = doc.add_feature(fillet, None).unwrap();
        doc.feature_mut(fid).unwrap().component = arm;
        let cut: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "cylinder",
            "base": [10.0, 10.0, -2.0],
            "axis": [0.0, 0.0, 1.0],
            "radius": "3",
            "height": "14",
            "operation": "cut",
        }))
        .unwrap();
        let cid = doc.add_feature(cut, None).unwrap();
        doc.feature_mut(cid).unwrap().component = arm;
        doc.add_occurrence(arm, 0, solidcraft_doc::rigid(Vec3::new(120.0, -30.0, 5.0), Vec3::ZERO, Vec3::new(0.2, 0.4, 1.0), 1.4)).unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let world = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
        assert_eq!(world.bodies.len(), 2);

        let ((stl, notes), meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&world, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(meshes, 1);
        assert_no_defect_notes(&notes, "comp-asm");
        assert_stl_closed(&stl, "comp-asm");

        // Build `main`'s exact reference using occ1's placed body as leader (matching
        // `(source_name, source_key)` with `placed_mesh(..., &IDENTITY)` and `placed_mesh(..., &rel)`).
        let occ1 = &world.bodies[0];
        let occ2 = &world.bodies[1];
        let rel = solidcraft_doc::mat_mul(&occ2.source_transform, &solidcraft_doc::mat_inverse(&occ1.source_transform).unwrap());
        let spec = MeshQuality::Standard.spec(occ1.body.size());
        let (occ1_mesh, _) = occ1.body.export_mesh_with(&spec, solidcraft_kernel::PlanarFaces::Shaped).unwrap();
        let m1 = solidcraft_kernel::placed_mesh(&occ1_mesh, &solidcraft_doc::IDENTITY).unwrap();
        let m2 = solidcraft_kernel::placed_mesh(&occ1_mesh, &rel).unwrap();
        let (p1, t1, _) = weld_body_mesh(&occ1.body, &m1.positions, &m1.triangles, true);
        let (p2, t2, _) = weld_body_mesh(&occ2.body, &m2.positions, &m2.triangles, true);
        let expected_stl =
            stl_binary(&[Mesh { positions: p1, triangles: t1, ..Mesh::default() }, Mesh { positions: p2, triangles: t2, ..Mesh::default() }], "t");
        assert_eq!(stl, expected_stl, "component assembly STL must match main byte-for-byte");
    }

    /// #29829 review: a copy replaced by a solid with the leader's corners, counts and box but a
    /// bowed side is not the leader moved: it is meshed on its own, so it exports its own side. The
    /// same solid with a straight side still shares the leader's mesh.
    #[test]
    fn a_replaced_copy_with_a_bowed_side_is_not_meshed_as_the_leader() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
        let mut doc = Document::new("bowed copy");
        let bx: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "30",
            "width": "20",
            "height": "10",
            "operation": "new_body",
        }))
        .unwrap();
        let bid = doc.add_feature(bx, Some("Plate")).unwrap();
        doc.feature_mut(bid).unwrap().body_names = vec!["Plate".into()];
        let pat: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "pattern",
            "features": [],
            "bodies": ["Plate"],
            "join": false,
            "pattern": {
                "type": "rectangular",
                "dir1": [1.0, 0.0, 0.0],
                "count1": "2",
                "spacing1": "50 mm",
                "dir2": [0.0, 1.0, 0.0],
                "count2": "1",
                "spacing2": "40 mm",
            }
        }))
        .unwrap();
        doc.add_feature(pat, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let st = (*model.state()).clone();
        assert_eq!(st.bodies.len(), 2);

        // A 30 x 20 x 10 prism from `x0`; its far side is straight, or bowed in by about 6 mm
        // between the same two corners (an arc of radius 15 * sqrt 2 about a point 15 mm beyond).
        let prism = |x0: f64, bowed: bool| {
            let (a, b) = (Vec2::new(x0, 0.0), Vec2::new(x0 + 30.0, 0.0));
            let (c, d) = (Vec2::new(x0 + 30.0, 20.0), Vec2::new(x0, 20.0));
            let far = if bowed {
                Seg2::Arc {
                    center: Vec2::new(x0 + 15.0, 35.0),
                    radius: 15.0 * std::f64::consts::SQRT_2,
                    start: -std::f64::consts::FRAC_PI_4,
                    sweep: -std::f64::consts::FRAC_PI_2,
                }
            } else {
                Seg2::Line { a: c, b: d }
            };
            let outer = Loop2 { segs: vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, far, Seg2::Line { a: d, b: a }] };
            solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 10.0).unwrap().pop().unwrap()
        };
        let counts = |body: &solidcraft_kernel::Body| {
            let r = body.try_record().unwrap();
            (r.faces.len(), r.edges.len(), r.vertices.len())
        };
        assert_eq!(counts(&prism(0.0, false)), counts(&prism(50.0, true)), "the bowed solid must pass the counts, or the test proves nothing");

        let export = |bowed: bool| {
            let mut st = st.clone();
            st.bodies[0].body = prism(0.0, false);
            st.bodies[1].body = prism(50.0, bowed);
            export_mesh_counter::count(|| {
                export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
            })
        };
        let ((straight_stl, _), straight_meshes) = export(false);
        assert_eq!(straight_meshes, 1, "the same solid moved shares the leader's mesh");
        let ((bowed_stl, _), bowed_meshes) = export(true);
        assert_eq!(bowed_meshes, 2, "a bowed side is not the leader moved: the copy is meshed on its own");
        assert!(
            stl_binary_facet_count(&bowed_stl) > stl_binary_facet_count(&straight_stl),
            "the bowed copy exports its curved side, not the leader's plane"
        );
    }

    /// #29829 review: a copy with the same spline surface kind, counts, corners and knots but
    /// moved control points is not the leader moved; the same spline moved still shares one mesh.
    #[test]
    fn a_replaced_copy_with_moved_spline_controls_is_not_meshed_as_the_leader() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
        let doc = pattern_plate_doc(2, 1, false);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let base_st = (*model.state()).clone();
        assert_eq!(base_st.bodies.len(), 2);

        let spline_prism = |x0: f64, ctrl_y: f64| {
            let (a, b) = (Vec2::new(x0, 0.0), Vec2::new(x0 + 30.0, 0.0));
            let (c, d) = (Vec2::new(x0 + 30.0, 20.0), Vec2::new(x0, 20.0));
            let far = Seg2::Cubic { p0: c, p1: Vec2::new(x0 + 20.0, ctrl_y), p2: Vec2::new(x0 + 10.0, ctrl_y), p3: d };
            let outer = Loop2 { segs: vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, far, Seg2::Line { a: d, b: a }] };
            solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 10.0).unwrap().pop().unwrap()
        };
        let counts = |body: &solidcraft_kernel::Body| {
            let r = body.try_record().unwrap();
            (r.faces.len(), r.edges.len(), r.vertices.len())
        };
        assert_eq!(
            counts(&spline_prism(0.0, 14.0)),
            counts(&spline_prism(50.0, 26.0)),
            "both spline solids must share counts, or the test proves nothing"
        );

        let export = |copy_ctrl_y: f64| {
            let mut st = base_st.clone();
            st.bodies[0].body = spline_prism(0.0, 14.0);
            st.bodies[1].body = spline_prism(50.0, copy_ctrl_y);
            export_mesh_counter::count(|| {
                export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
            })
        };
        let (_, same_meshes) = export(14.0);
        assert_eq!(same_meshes, 1, "the same spline solid moved shares the leader's mesh");
        let ((diff_stl, _), diff_meshes) = export(26.0);
        assert_eq!(diff_meshes, 2, "moved spline control points are not the leader moved: the copy is meshed on its own");
        let copy_max_y = read_stl(&diff_stl).unwrap().into_iter().flatten().filter(|p| p[0] > 40.0).map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(copy_max_y > 22.0, "the reshaped spline copy exports its outward side (max_y = {copy_max_y})");
    }

    /// #29829 review: an outward arc with the leader's corners, counts and radius (only the
    /// cylinder/circle frame flipped across `y = 20`) is not the leader moved; the same inward
    /// arc moved still shares one mesh.
    #[test]
    fn a_replaced_copy_with_flipped_arc_side_is_not_meshed_as_the_leader() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
        let doc = pattern_plate_doc(2, 1, false);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let base_st = (*model.state()).clone();
        assert_eq!(base_st.bodies.len(), 2);

        let arc_prism = |x0: f64, outward: bool| {
            let (a, b) = (Vec2::new(x0, 0.0), Vec2::new(x0 + 30.0, 0.0));
            let (c, d) = (Vec2::new(x0 + 30.0, 20.0), Vec2::new(x0, 20.0));
            let radius = 15.0 * std::f64::consts::SQRT_2;
            let far = if outward {
                Seg2::Arc { center: Vec2::new(x0 + 15.0, 5.0), radius, start: std::f64::consts::FRAC_PI_4, sweep: std::f64::consts::FRAC_PI_2 }
            } else {
                Seg2::Arc { center: Vec2::new(x0 + 15.0, 35.0), radius, start: -std::f64::consts::FRAC_PI_4, sweep: -std::f64::consts::FRAC_PI_2 }
            };
            let outer = Loop2 { segs: vec![Seg2::Line { a, b }, Seg2::Line { a: b, b: c }, far, Seg2::Line { a: d, b: a }] };
            solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer, holes: Vec::new() }], 0.0, 10.0).unwrap().pop().unwrap()
        };
        let counts = |body: &solidcraft_kernel::Body| {
            let r = body.try_record().unwrap();
            (r.faces.len(), r.edges.len(), r.vertices.len())
        };
        assert_eq!(
            counts(&arc_prism(0.0, false)),
            counts(&arc_prism(50.0, true)),
            "inward and outward arc solids must share counts, or the test proves nothing"
        );

        let export = |outward: bool| {
            let mut st = base_st.clone();
            st.bodies[0].body = arc_prism(0.0, false);
            st.bodies[1].body = arc_prism(50.0, outward);
            export_mesh_counter::count(|| {
                export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
            })
        };
        let (_, same_meshes) = export(false);
        assert_eq!(same_meshes, 1, "the same inward arc solid moved shares the leader's mesh");
        let ((flipped_stl, _), flipped_meshes) = export(true);
        assert_eq!(flipped_meshes, 2, "an outward arc with the same radius is not the leader moved: the copy is meshed on its own");
        let copy_max_y =
            read_stl(&flipped_stl).unwrap().into_iter().flatten().filter(|p| p[0] > 40.0).map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(copy_max_y > 24.0, "the outward arc copy exports its outward side (max_y = {copy_max_y})");
    }

    /// A body whose kernel gives its topology and exact geometry and never its record, for
    /// [`copies_are_compared_without_their_records`]: `body`'s own answers, with or without its
    /// faces' parameter boxes.
    #[cfg(feature = "solidcore")]
    #[derive(Debug)]
    struct NoRecord {
        body: solidcraft_kernel::Body,
        boxes: bool,
    }

    #[cfg(feature = "solidcore")]
    #[derive(Debug)]
    struct ExactCurve(solidcraft_kernel::api::EdgeExact);

    #[cfg(feature = "solidcore")]
    impl solidcraft_kernel::api::HeldCurve for ExactCurve {
        fn interval(&self) -> [f64; 2] {
            self.0.interval
        }
        fn point(&self, _: f64) -> Option<[f64; 3]> {
            None
        }
        fn tangent(&self, _: f64) -> Option<[f64; 3]> {
            None
        }
        fn exact(&self) -> Option<solidcraft_kernel::api::EdgeExact> {
            Some(self.0.clone())
        }
    }

    #[cfg(feature = "solidcore")]
    impl solidcraft_kernel::api::HeldBody for NoRecord {
        fn backend(&self) -> solidcraft_kernel::api::BackendId {
            solidcraft_kernel::api::BackendId("no record")
        }
        fn export(&self) -> std::result::Result<solidcraft_kernel::api::Exported, solidcraft_kernel::api::BackendError> {
            Err(solidcraft_kernel::api::BackendError::Unsupported("no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<solidcraft_kernel::api::HeldTopology, solidcraft_kernel::api::BackendError>> {
            Some(Ok(solidcraft_kernel::api::topology::of_record(self.body.record())))
        }
        fn vertex_point(&self, vertex: u64) -> Option<std::result::Result<[f64; 3], solidcraft_kernel::api::BackendError>> {
            self.body.vertex_point(vertex as usize).map(|p| Ok([p.x, p.y, p.z]))
        }
        fn edge_curve(
            &self,
            edge: u64,
        ) -> Option<std::result::Result<Box<dyn solidcraft_kernel::api::HeldCurve>, solidcraft_kernel::api::BackendError>> {
            self.body.edge_exact(edge as usize).map(|e| Ok(Box::new(ExactCurve(e)) as Box<dyn solidcraft_kernel::api::HeldCurve>))
        }
        fn face_exact(&self, face: u64) -> Option<std::result::Result<solidcraft_kernel::api::FaceExact, solidcraft_kernel::api::BackendError>> {
            self.body.face_exact(face as usize).map(Ok)
        }
        fn face_domain(&self, face: u64) -> Option<std::result::Result<[[f64; 2]; 2], solidcraft_kernel::api::BackendError>> {
            if !self.boxes {
                return Some(Err(solidcraft_kernel::api::BackendError::Unsupported("no boxes".into())));
            }
            self.body.face_domain(face as usize).map(Ok)
        }
    }

    /// Whether a body is another one moved is told from what their kernel gives, with no record: a
    /// 30 x 20 x 10 plate with a bore and a round that grows from 2 to 3 mm, turned 0.4 rad and
    /// moved, matches with that move and no other, held as solid alike; the same plate with the
    /// round grown the other way does not, and nor does a body whose kernel gives no parameter
    /// boxes.
    #[cfg(feature = "solidcore")]
    #[test]
    fn copies_are_compared_without_their_records() {
        let plate = |from: f64, to: f64| {
            let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
            let rod = solidcraft_kernel::cylinder(Vec3::new(15.0, 10.0, -1.0), Vec3::Z, 3.0, 12.0).unwrap();
            let bored = solidcraft_kernel::boolean(&block, &rod, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
            solidcraft_kernel::fillet_variable(&bored, Vec3::new(0.0, 0.0, 10.0), Vec3::new(30.0, 0.0, 10.0), from, to).unwrap()
        };
        let (by, turn) = (Vec3::new(100.0, 50.0, 7.0), 0.4);
        let moved = |b: &solidcraft_kernel::Body| solidcraft_kernel::transform(b, by, Vec3::ZERO, Vec3::Z, turn).unwrap();
        let m = solidcraft_doc::rigid(by, Vec3::ZERO, Vec3::Z, turn);
        let hold =
            |body: &solidcraft_kernel::Body, boxes: bool| solidcraft_kernel::Body::held(std::sync::Arc::new(NoRecord { body: body.clone(), boxes }));
        let (original, other) = (plate(2.0, 3.0), plate(3.0, 2.0));
        let copy = moved(&original);
        assert!(placed_vertices_match(&original, &copy, &m), "solid");
        assert!(!placed_vertices_match(&original, &moved(&other), &m), "solid, the round the other way");
        let (held, held_copy) = (hold(&original, true), hold(&copy, true));
        assert!(placed_vertices_match(&held, &held_copy, &m), "held");
        assert!(!placed_vertices_match(&held, &held_copy, &solidcraft_doc::IDENTITY), "held, another move");
        assert!(!placed_vertices_match(&held, &hold(&moved(&other), true), &m), "held, the round the other way");
        assert!(!placed_vertices_match(&held, &hold(&original, true), &m), "held, not moved");
        for b in [&held, &held_copy] {
            assert_eq!(b.held_record_reads(), Some((false, 0)), "no record is made");
        }
        assert!(!placed_vertices_match(&hold(&original, false), &hold(&copy, false), &m), "no parameter boxes");
    }

    /// #29829: Edited, moved, joined, mirror, scale, stale-body, mesh, and sheet cases stay
    /// isolated; multi-occurrence component with body pattern matches main (never regresses);
    /// different MeshOptions produce distinct meshes.
    #[test]
    fn body_pattern_stl_isolates_edits_mirrors_specs_and_multi_occurrence_components() {
        // 1. Copy moved & origin edited after pattern.
        let mut doc = pattern_plate_doc(3, 1, false);
        let move_copy: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "move",
            "bodies": ["Plate (2)"],
            "translate": ["0", "25", "0"],
            "copy": false,
        }))
        .unwrap();
        doc.add_feature(move_copy, None).unwrap();
        let extra_cut: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "cylinder",
            "base": [18.0, 10.0, -2.0],
            "axis": [0.0, 0.0, 1.0],
            "radius": "2.5",
            "height": "14",
            "operation": "cut",
        }))
        .unwrap();
        doc.add_feature(extra_cut, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let st = model.state();
        assert_eq!(st.bodies.len(), 3);
        let ((stl, notes), meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(meshes, 3, "edited origin, moved copy, and untouched copy each mesh separately");
        assert_no_defect_notes(&notes, "edited");
        assert_stl_closed(&stl, "edited");

        // 2. Direct in-place body replacement (`lay_on_print_faces` / stale link) caught by `placed_vertices_match`.
        let p3 = pattern_plate_doc(3, 1, false);
        let mut m3 = Model::new();
        m3.evaluate(&p3);
        let mut st_stale = (*m3.state()).clone();
        st_stale.bodies[1].body = solidcraft_kernel::box_solid(Vec3::new(0.0, 80.0, 0.0), Vec3::new(5.0, 85.0, 5.0)).unwrap();
        let ((stale_stl, _), stale_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&st_stale, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(stale_meshes, 2, "origin + Plate (3) share 1 mesh; replaced Plate (2) fails vertex check");
        assert_stl_closed(&stale_stl, "stale");

        // 3. Joined pattern, mirror, scale, sheet flag, mesh bodies stay independent.
        let jdoc = pattern_plate_doc(2, 1, true);
        let mut jm = Model::new();
        jm.evaluate(&jdoc);
        let jst = jm.state();
        assert_eq!(jst.bodies.len(), 1);
        let ((_, _), jmeshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&jst, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(jmeshes, 1);

        let mut mdoc = pattern_plate_doc(1, 1, false);
        let mir: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "mirror",
            "features": [],
            "plane": { "type": "offset", "base": { "type": "origin", "name": "YZ" }, "distance": "-10 mm" },
            "bodies": ["Plate"],
            "combine": false,
        }))
        .unwrap();
        mdoc.add_feature(mir, None).unwrap();
        let mut mm = Model::new();
        mm.evaluate(&mdoc);
        assert!(mm.results.iter().all(|r| r.error.is_none()), "{:?}", mm.results);
        let ((mir_stl, _), mir_meshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&mm.state(), &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(mir_meshes, 2, "mirror copy never shares with source");
        assert_stl_closed(&mir_stl, "mirror");

        // 4. Two distinct MeshOptions specifications never reuse across specs.
        let full_st = m3.state();
        let ((stl_std, _), m_std) = export_mesh_counter::count(|| {
            export_with_parts_noted(&full_st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        let ((stl_fine, _), m_fine) = export_mesh_counter::count(|| {
            export_with_parts_noted(&full_st, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Fine, None).unwrap()
        });
        assert_eq!((m_std, m_fine), (1, 1));
        assert!(stl_binary_facet_count(&stl_fine) > stl_binary_facet_count(&stl_std));

        // 5. Component containing 1 plate + 9 copies placed 4 times (40 bodies) behaves identically to `main` (10 meshes, never regresses).
        let mut rdoc = Document::new("rack component");
        let rack = rdoc.add_component(Some("Rack"), 0).unwrap();
        let bid = rdoc
            .add_feature(
                serde_json::from_value(serde_json::json!({
                    "type": "box",
                    "corner": [0.0, 0.0, 0.0],
                    "length": "30",
                    "width": "20",
                    "height": "10",
                    "operation": "new_body",
                }))
                .unwrap(),
                Some("Plate"),
            )
            .unwrap();
        rdoc.feature_mut(bid).unwrap().body_names = vec!["Plate".into()];
        rdoc.feature_mut(bid).unwrap().component = rack;
        let pid = rdoc
            .add_feature(
                serde_json::from_value(serde_json::json!({
                    "type": "pattern",
                    "features": [],
                    "bodies": ["Plate"],
                    "join": false,
                    "pattern": {
                        "type": "rectangular",
                        "dir1": [1.0, 0.0, 0.0],
                        "count1": "5",
                        "spacing1": "50 mm",
                        "dir2": [0.0, 1.0, 0.0],
                        "count2": "2",
                        "spacing2": "40 mm",
                    }
                }))
                .unwrap(),
                None,
            )
            .unwrap();
        rdoc.feature_mut(pid).unwrap().component = rack;
        for k in 1..4 {
            rdoc.add_occurrence(
                rack,
                0,
                solidcraft_doc::rigid(Vec3::new(0.0, 120.0 * k as f64, 20.0 * k as f64), Vec3::ZERO, Vec3::Z, 0.4 * k as f64),
            )
            .unwrap();
        }
        let mut rm = Model::new();
        rm.evaluate(&rdoc);
        assert!(rm.results.iter().all(|r| r.error.is_none()), "{:?}", rm.results);
        let rworld = solidcraft_doc::world_state(&rdoc, &rm.state()).unwrap();
        assert_eq!(rworld.bodies.len(), 40);
        let ((rstl, _), rmeshes) = export_mesh_counter::count(|| {
            export_with_parts_noted(&rworld, &[], &[], Format::STL_BINARY, "t", &Metadata::default(), MeshQuality::Standard, None).unwrap()
        });
        assert_eq!(rmeshes, 10, "component pattern occurrences share per definition just like main");
        assert_stl_closed(&rstl, "rack-40");
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn grouped_obj_and_stl_scale_to_metres_share_vertices_and_enforce_token_collisions() {
        let mut doc = Document::new("cavity");
        let bx: FeatureKind = serde_json::from_value(serde_json::json!({
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "100",
            "width": "200",
            "height": "300",
            "operation": "new_body",
        }))
        .unwrap();
        let bid = doc.add_feature(bx, Some("Channel")).unwrap();
        doc.feature_mut(bid).unwrap().body_names = vec!["Channel".into()];
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = solidcraft_doc::world_state(&doc, &model.state()).unwrap();
        let placed = state.body("Channel").unwrap();
        let refs = solidcraft_doc::naming::face_names(placed);
        assert_eq!(refs.len(), 6);

        // Identify the two 200x300 mm faces (+X and -X, exact area 60_000 mm^2).
        let x_faces: Vec<String> =
            (0..6).filter(|&idx| (placed.body.face_area(idx).unwrap().unwrap() - 60_000.0).abs() < 1e-6).map(|idx| refs[idx].clone()).collect();
        assert_eq!(x_faces.len(), 2);

        let mut face_map = std::collections::BTreeMap::new();
        face_map.insert(x_faces[0].clone(), "inlet".to_string());
        face_map.insert(x_faces[1].clone(), "outlet".to_string());
        let mut face_names = FaceNames::new();
        face_names.insert("Channel".to_string(), face_map);

        let order = vec!["inlet".to_string(), "outlet".to_string()];
        let grouping =
            MeshGrouping::Named { face_names: &face_names, preferred_order: &order, unnamed_solid: Some("walls"), require_named_faces: false };
        let opts = MeshOptions { planar: solidcraft_kernel::PlanarFaces::Compact, ..MeshOptions::default() };

        let (obj_text, obj_groups, obj_notes) = export_obj_grouped(&state, &[], &grouping, opts, 1000.0).unwrap();
        assert!(obj_notes.is_empty(), "{obj_notes:?}");
        assert!(obj_text.starts_with("# SolidCraft OBJ export (m)\n"), "{obj_text}");
        assert!(!obj_text.contains("mtllib") && !obj_text.contains("usemtl"), "{obj_text}");

        let v_lines: Vec<&str> = obj_text.lines().filter(|l| l.starts_with("v ")).collect();
        let g_lines: Vec<&str> = obj_text.lines().filter(|l| l.starts_with("g ")).collect();
        let f_lines: Vec<&str> = obj_text.lines().filter(|l| l.starts_with("f ")).collect();
        assert_eq!(v_lines.len(), 8, "compact welded box shares 8 unique vertices across all groups");
        assert_eq!(g_lines, vec!["g inlet", "g outlet", "g walls"]);
        assert_eq!(f_lines.len(), 12);

        // Check meter bounding box [0, 0.1] x [0, 0.2] x [0, 0.3].
        let mut bounds = solidcraft_geom::Aabb3::EMPTY;
        for line in &v_lines {
            let coords: Vec<f64> = line.split_whitespace().skip(1).map(|t| t.parse().unwrap()).collect();
            bounds.add(Vec3::new(coords[0], coords[1], coords[2]));
        }
        assert!((bounds.min - Vec3::ZERO).len() < 1e-15);
        assert!((bounds.max - Vec3::new(0.1, 0.2, 0.3)).len() < 1e-15);

        assert_eq!(obj_groups.len(), 3);
        assert_eq!(obj_groups[0].name, "inlet");
        assert!(!obj_groups[0].unnamed && obj_groups[0].faces == 1 && obj_groups[0].triangle_count == 2);
        assert!((obj_groups[0].mesh_area - 0.06).abs() < 1e-15);
        assert_eq!(obj_groups[1].name, "outlet");
        assert!(!obj_groups[1].unnamed && obj_groups[1].faces == 1 && obj_groups[1].triangle_count == 2);
        assert!((obj_groups[1].mesh_area - 0.06).abs() < 1e-15);
        assert_eq!(obj_groups[2].name, "walls");
        assert!(obj_groups[2].unnamed && obj_groups[2].faces == 4 && obj_groups[2].triangle_count == 8);
        assert!((obj_groups[2].mesh_area - 0.10).abs() < 1e-15);

        // ASCII STL produces the exact same group names and areas.
        let (stl_bytes, stl_groups, _) = export_stl_grouped(&state, &[], &grouping, opts, 1000.0).unwrap();
        assert_eq!(stl_groups, obj_groups);
        let stl_text = String::from_utf8(stl_bytes).unwrap();
        assert!(stl_text.contains("solid inlet\n") && stl_text.contains("endsolid walls\n"));

        // `require_named_faces` refuses unnamed faces, and token collisions fail fast without `_2`.
        let strict = MeshGrouping::Named { face_names: &face_names, preferred_order: &order, unnamed_solid: None, require_named_faces: true };
        assert!(export_obj_grouped(&state, &[], &strict, opts, 1000.0).is_err());

        let mut collide_map = std::collections::BTreeMap::new();
        collide_map.insert(x_faces[0].clone(), "port 1".to_string());
        collide_map.insert(x_faces[1].clone(), "port_1".to_string());
        let mut collide_names = FaceNames::new();
        collide_names.insert("Channel".to_string(), collide_map);
        let colliding =
            MeshGrouping::Named { face_names: &collide_names, preferred_order: &[], unnamed_solid: Some("walls"), require_named_faces: false };
        let err = export_obj_grouped(&state, &[], &colliding, opts, 1000.0).unwrap_err().to_string();
        assert!(err.contains("port_1"), "{err}");

        // `feature_edges: true` on the compact box writes all 12 sharp B-rep edges as `l` segments
        // indexing the shared 8-vertex `v` table, while a standalone cylinder writes its 2 circular
        // rim loops and excludes its internal periodic cylindrical seam.
        let (edge_obj, _, box_edges, _) = export_obj_grouped_with_edges(&state, &[], &grouping, opts, 1000.0, true).unwrap();
        let l_lines: Vec<&str> = edge_obj.lines().filter(|l| l.starts_with("l ")).collect();
        assert_eq!(box_edges, 12, "compact box has 12 sharp B-rep edge segments: {edge_obj}");
        assert_eq!(l_lines.len(), 12);
        for line in &l_lines {
            let ids: Vec<usize> = line.split_whitespace().skip(1).map(|t| t.parse().unwrap()).collect();
            assert_eq!(ids.len(), 2);
            assert!((1..=8).contains(&ids[0]) && (1..=8).contains(&ids[1]) && ids[0] != ids[1]);
        }

        let mut cyl_doc = Document::new("cyl");
        cyl_doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: point_expr(Vec3::ZERO),
                    axis: solidcraft_doc::dir_expr(Vec3::Z),
                    radius: "25".into(),
                    height: "100".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        let mut cyl_model = Model::new();
        cyl_model.evaluate(&cyl_doc);
        let cyl_state = cyl_model.state();
        let (cyl_files, cyl_edges) = export_obj_in_with_edges(&cyl_state, &[], "", opts, 1000.0, true).unwrap();
        assert!(cyl_edges > 0);
        let cyl_verts: Vec<Vec3> = cyl_files
            .obj
            .lines()
            .filter_map(|l| l.strip_prefix("v "))
            .map(|l| {
                let c: Vec<f64> = l.split_whitespace().map(|t| t.parse().unwrap()).collect();
                Vec3::new(c[0], c[1], c[2])
            })
            .collect();
        // Every feature-edge segment on a right cylinder lies entirely on z = 0 or z = 0.1 m;
        // any periodic axial seam segment would connect z = 0 to z = 0.1 m.
        for line in cyl_files.obj.lines().filter_map(|l| l.strip_prefix("l ")) {
            let ids: Vec<usize> = line.split_whitespace().map(|t| t.parse().unwrap()).collect();
            let (za, zb) = (cyl_verts[ids[0] - 1].z, cyl_verts[ids[1] - 1].z);
            assert!((za - zb).abs() < 1e-12, "axial periodic seam leaked into feature edges: z=({za}, {zb})");
        }

        // A measured shallow (< 0.5°) B-rep crease has both `smooth_edges` (display threshold) and
        // `sharp_edges` set; it must still be emitted, while smooth non-sharp joins and seams stay out.
        let shallow_segments = collect_feature_edge_segments(
            false,
            &[false, false, true],
            &[true, true, false],
            &[true, false, true],
            &[vec![0, 1], vec![0, 1], vec![0]],
            &[vec![0, 1], vec![1, 2], vec![2, 3]],
            EdgeGroupMap::WholeBody,
        );
        assert_eq!(shallow_segments, vec![[0, 1]]);
    }

    #[test]
    fn binary_stl_in_metres_keeps_unit_normal_for_hundredths_of_a_millimetre_triangle() {
        let tiny = Mesh {
            positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.02, 0.0, 0.0), Vec3::new(0.0, 0.02, 0.0)],
            triangles: vec![[0, 1, 2]],
            ..Mesh::default()
        };
        let bytes = stl_binary_in(std::slice::from_ref(&tiny), "Tiny", 1000.0);
        assert_eq!(stl_binary_facet_count(&bytes), 1);
        let read_f32 = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let normal = [read_f32(84), read_f32(88), read_f32(92)];
        assert_eq!(normal, [0.0, 0.0, 1.0], "normal comes from millimetre vertices before metre scaling");
        let v1 = [read_f32(108), read_f32(112), read_f32(116)];
        let v2 = [read_f32(120), read_f32(124), read_f32(128)];
        assert_eq!(v1, [2.0e-5_f32, 0.0, 0.0]);
        assert_eq!(v2, [0.0, 2.0e-5_f32, 0.0]);

        // Also exercise the Format::STL_BINARY writer end-to-end on a mesh body holding that triangle.
        let mesh_body = solidcraft_kernel::Body::from_packed_mesh_with_fan_diagonals(
            &[[0.0, 0.0, 0.0], [0.02, 0.0, 0.0], [0.0, 0.02, 0.0]],
            &[[0, 1, 2]],
            &[],
            &[],
        )
        .unwrap();
        let body = solidcraft_doc::ModelBody::new("Tiny".into(), mesh_body, 1);
        let mut state = ModelState::default();
        state.bodies.push(body);
        let meta = Metadata::default();
        let req = formats::WriteRequest {
            state: &state,
            bodies: &[],
            curves: &[],
            parts: &[],
            parts_as: PartsAs::default(),
            name: "Tiny",
            meta: &meta,
            quality: MeshOptions::default(),
            mm_per_unit: 1000.0,
            thumbnail: None,
        };
        let (written, notes) = formats::Format::STL_BINARY.write(&req).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(stl_binary_facet_count(&written), 1);
        let written_normal = [
            f32::from_le_bytes(written[84..88].try_into().unwrap()),
            f32::from_le_bytes(written[88..92].try_into().unwrap()),
            f32::from_le_bytes(written[92..96].try_into().unwrap()),
        ];
        assert_eq!(written_normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn collect_mesh_topology_reuses_writer_pass_and_refuses_open_sheet() {
        let mut doc = Document::new("watertight_check");
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::ZERO),
                length: "20".into(),
                width: "20".into(),
                height: "20".into(),
                operation: Operation::NewBody,
                centred: false,
                turn: None,
            },
            None,
        )
        .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let state = model.state();

        // Single-pass check: collecting topology during STL export tessellates the body only once
        // and reuses the weld pass's topology counts without a second triangle pass.
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let _counter = export_mesh_counter::enter(Some(hits.clone()));
        let ((bytes, count_calls), closed) = collect_mesh_topology(true, || {
            let bytes = export(&state, &[], Format::STL_BINARY, "box")?;
            Ok::<_, IoError>((bytes, topology_scope::count_calls()))
        })
        .unwrap();
        assert!(!bytes.is_empty());
        assert_eq!(hits.load(std::sync::atomic::Ordering::Relaxed), 1, "must not tessellate a second time");
        assert_eq!(count_calls, 1, "must not run a second topology-count pass");
        assert_eq!(closed.len(), 1);
        assert!(closed[0].watertight);
        assert_eq!((closed[0].open_edges, closed[0].non_manifold_edges, closed[0].inverted_edges), (0, 0, 0));
        assert!(format_non_watertight_error(&closed).is_none());

        // Defective solid also reuses the counts computed by `retry_smaller_welds` without recounting.
        let open_pos = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];
        let open_tris = vec![[0, 1, 2]];
        let ((), defective_reports) = collect_mesh_topology(false, || -> Result<()> {
            let (p, t, _, _, _, note) = weld_closed_lines(&open_pos, &open_tris, &[], &[], 1e-4, Some(true), false);
            assert!(note.is_some());
            let before = topology_scope::count_calls();
            let report = body_topology_report("DefectiveSolid", &p, &t, false, true);
            assert_eq!(topology_scope::count_calls(), before, "body_topology_report must reuse weld counts for defective solids");
            record_mesh_topology(report);
            Ok(())
        })
        .unwrap();
        assert_eq!(defective_reports.len(), 1);
        assert!(!defective_reports[0].watertight);
        assert_eq!(defective_reports[0].open_edges, 3);

        // Single open triangle mesh body has 3 open edges: report-only returns counts, strict refuses.
        let open_mesh = solidcraft_kernel::Body::from_packed_mesh_with_fan_diagonals(
            &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
            &[[0, 1, 2]],
            &[],
            &[],
        )
        .unwrap();
        let mut open_state = ModelState::default();
        open_state.bodies.push(solidcraft_doc::ModelBody::new("OpenTri".into(), open_mesh, 1));
        let (_, open) = collect_mesh_topology(false, || export(&open_state, &[], Format::STL_BINARY, "open")).unwrap();
        assert_eq!(open.len(), 1);
        assert!(!open[0].watertight);
        assert_eq!(open[0].open_edges, 3);
        let err = collect_mesh_topology(true, || export(&open_state, &[], Format::STL_BINARY, "open")).unwrap_err().to_string();
        assert!(err.contains("OpenTri") && err.contains("3 open edges"), "{err}");

        // Inverted-winding shared edge and zero-triangle formatting are also reported accurately.
        let mixed = vec![
            BodyMeshTopology { body: "Flipped".into(), watertight: false, open_edges: 1, non_manifold_edges: 2, inverted_edges: 1 },
            BodyMeshTopology { body: "Collapsed".into(), watertight: false, open_edges: 0, non_manifold_edges: 0, inverted_edges: 0 },
        ];
        let mixed_err = format_non_watertight_error(&mixed).unwrap();
        assert_eq!(
            mixed_err,
            "mesh is not watertight: Flipped (1 open edge, 2 non-manifold edges, 1 inverted edge); Collapsed (no surviving triangles)"
        );
    }
}

/// Shared compile-time input: `crates/io/src/native_cad/fixtures/bracket.FCStd`.
pub const BRACKET_FCSTD: &[u8] = include_bytes!("native_cad/fixtures/bracket.FCStd");
/// Path for file-based readers of `crates/io/src/native_cad/fixtures/bracket.FCStd`.
pub const BRACKET_FCSTD_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/native_cad/fixtures/bracket.FCStd");

/// The bracket's file with two drawing views of its Body ([`with_drawing_views`]).
#[cfg(any(test, feature = "test-support"))]
pub fn bracket_with_drawing_views() -> Vec<u8> {
    with_drawing_views(BRACKET_FCSTD, "Bracket")
}

/// The FreeCAD file `bytes` with two drawing views of its object `of` added, one placed by a
/// projection group's item.
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
pub fn with_drawing_views(bytes: &[u8], of: &str) -> Vec<u8> {
    with_objects(bytes, &[("TechDraw::DrawViewPart", "View"), ("TechDraw::DrawProjGroupItem", "Item")], "Source", of)
}

/// The FreeCAD file `bytes` with `objects` (type and name) added, each naming its object `of` in a
/// list of links called `property`.
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
pub fn with_objects(bytes: &[u8], objects: &[(&str, &str)], property: &str, of: &str) -> Vec<u8> {
    let declared: String = objects.iter().zip(9001..).map(|((t, n), id)| format!(r#"<Object type="{t}" name="{n}" id="{id}" />"#)).collect();
    let data: String = objects
        .iter()
        .map(|(_, n)| {
            format!(
                r#"<Object name="{n}"><Properties Count="1" TransientCount="0"><Property name="{property}" type="App::PropertyLinkList"><LinkList count="1"><Link value="{of}"/></LinkList></Property></Properties></Object>"#
            )
        })
        .collect();
    let depends: String = objects.iter().map(|(_, n)| format!(r#"<ObjectDeps Name="{n}" Count="1"><Dep Name="{of}"/></ObjectDeps>"#)).collect();
    with_document_xml(bytes, |xml| {
        // Each list says how many objects it holds.
        let counted = |xml: String, list: &str| {
            let at = xml.find(list).unwrap() + list.len();
            let end = at + xml[at..].find('"').unwrap();
            let count = xml[at..end].parse::<usize>().unwrap() + objects.len();
            format!("{}{count}{}", &xml[..at], &xml[end..])
        };
        counted(counted(xml, r#"<Objects Count=""#), r#"<ObjectData Count=""#)
            // The dependencies are listed in the objects' order, before the first of them.
            .replacen("<Object type=", &format!("{depends}<Object type="), 1)
            .replace("</Objects>", &format!("{declared}</Objects>"))
            .replace("</ObjectData>", &format!("{data}</ObjectData>"))
    })
}

/// The FreeCAD file `bytes`, saved without a window, with the `Visibility` of its objects `own` set,
/// and saved with one, whose views show or hide the objects `views`, unless there are none.
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
pub fn with_visibility(bytes: &[u8], own: &[(&str, bool)], views: &[(&str, bool)]) -> Vec<u8> {
    use std::io::Write;

    let bytes = with_document_xml(bytes, |mut xml| {
        for (name, shown) in own {
            let mut at = xml.find("<ObjectData").unwrap();
            for step in [&format!(r#"<Object name="{name}""#), r#"<Property name="Visibility""#, r#"<Bool value=""#] {
                at += xml[at..].find(step).unwrap() + step.len();
            }
            let end = at + xml[at..].find('"').unwrap();
            xml.replace_range(at..end, &shown.to_string());
        }
        xml
    });
    if views.is_empty() {
        return bytes;
    }
    let data: String = views
        .iter()
        .map(|(name, shown)| {
            format!(
                r#"<ViewProvider name="{name}" expanded="0"><Properties Count="1" TransientCount="0"><Property name="Visibility" type="App::PropertyBool"><Bool value="{shown}"/></Property></Properties></ViewProvider>"#
            )
        })
        .collect();
    let mut out = zip::ZipWriter::new_append(std::io::Cursor::new(bytes)).unwrap();
    out.start_file("GuiDocument.xml", zip::write::SimpleFileOptions::default()).unwrap();
    let count = views.len();
    write!(
        out,
        r#"<?xml version="1.0" encoding="utf-8"?><Document SchemaVersion="1"><ViewProviderData Count="{count}">{data}</ViewProviderData></Document>"#
    )
    .unwrap();
    out.finish().unwrap().into_inner()
}

/// The FreeCAD file `bytes` with its Document.xml changed by `edit`.
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::unwrap_used)]
pub fn with_document_xml(bytes: &[u8], edit: impl FnOnce(String) -> String) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};

    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut document = String::new();
    source.by_name("Document.xml").unwrap().read_to_string(&mut document).unwrap();
    let document = edit(document);
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let entry = source.by_index(i).unwrap();
        if entry.name().unwrap() != "Document.xml" {
            out.raw_copy_file(entry).unwrap();
            continue;
        }
        out.start_file("Document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(document.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}
